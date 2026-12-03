use chrono::{Duration as ChronoDuration, Utc};
use rand::Rng;
use relay_core::{
    sanitize_error_text, ChannelConfig, DeliveryError, DeliveryStatus, ProviderKind, PushProvider,
};
use relay_providers::HttpWebhookProvider;
use relay_storage::{ClaimedDelivery, CredentialStore, RelayStorage};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;

const MAX_ATTEMPTS: u32 = 5;
const BACKOFF_SECS: [u64; 4] = [5, 30, 120, 600];
const GLOBAL_CONCURRENCY: usize = 4;
const LEASE_SECS: i64 = 45;

#[derive(Default)]
struct ChannelRateWindow {
    timestamps: VecDeque<Instant>,
}

impl ChannelRateWindow {
    fn try_acquire(&mut self, kind: ProviderKind, custom_per_min: Option<u32>) -> Option<Duration> {
        let now = Instant::now();
        while let Some(&front) = self.timestamps.front() {
            if now.duration_since(front) >= Duration::from_secs(60) {
                self.timestamps.pop_front();
            } else {
                break;
            }
        }

        let per_min_limit = custom_per_min.unwrap_or(match kind {
            ProviderKind::Lark | ProviderKind::Feishu => 60,
            ProviderKind::WeCom => 10,
            ProviderKind::GenericWebhook => 60,
        }) as usize;

        if self.timestamps.len() >= per_min_limit {
            if let Some(&oldest) = self.timestamps.front() {
                let wait = Duration::from_secs(60).saturating_sub(now.duration_since(oldest));
                return Some(wait.max(Duration::from_millis(200)));
            }
        }

        if matches!(kind, ProviderKind::Lark | ProviderKind::Feishu) {
            let last_sec_count = self
                .timestamps
                .iter()
                .rev()
                .take_while(|&&t| now.duration_since(t) < Duration::from_secs(1))
                .count();
            if last_sec_count >= 2 {
                return Some(Duration::from_millis(550));
            }
        }

        self.timestamps.push_back(now);
        None
    }
}

pub struct Dispatcher {
    storage: Arc<RelayStorage>,
    credentials: Arc<dyn CredentialStore>,
    paused: Arc<AtomicBool>,
    wake: Arc<Notify>,
    global_sem: Arc<Semaphore>,
    in_flight_channels: Arc<Mutex<HashSet<String>>>,
    rate_windows: Arc<Mutex<HashMap<String, ChannelRateWindow>>>,
}

impl Dispatcher {
    pub fn new(
        storage: Arc<RelayStorage>,
        credentials: Arc<dyn CredentialStore>,
        paused: Arc<AtomicBool>,
    ) -> Self {
        Self {
            storage,
            credentials,
            paused,
            wake: Arc::new(Notify::new()),
            global_sem: Arc::new(Semaphore::new(GLOBAL_CONCURRENCY)),
            in_flight_channels: Arc::new(Mutex::new(HashSet::new())),
            rate_windows: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn notify_new_work(&self) {
        self.wake.notify_one();
    }

    /// Run one dispatch pass (useful both for background loop and deterministic tests).
    pub async fn dispatch_once(&self) -> usize {
        if self.paused.load(Ordering::Relaxed) {
            return 0;
        }
        let Ok(claimed) = self.storage.claim_due_deliveries(16, LEASE_SECS) else {
            return 0;
        };
        if claimed.is_empty() {
            return 0;
        }

        let channels_map: HashMap<String, ChannelConfig> = self
            .storage
            .list_channels()
            .unwrap_or_default()
            .into_iter()
            .map(|c| (c.id.clone(), c))
            .collect();
        let allowed_apps: HashSet<String> = self
            .storage
            .list_allowlist()
            .unwrap_or_default()
            .into_iter()
            .filter(|a| a.enabled)
            .map(|a| a.app_id)
            .collect();

        let mut handles = Vec::new();
        for item in claimed {
            // Per-channel concurrency = 1: skip claiming another slot if channel already active,
            // returning item cleanly to RetryWait in 1s so slow channel never stalls others.
            {
                let mut active = self.in_flight_channels.lock().unwrap();
                if !active.insert(item.channel_id.clone()) {
                    let _ = self.storage.mark_delivery_result(
                        &item.delivery_id,
                        &item.channel_id,
                        &item.channel_id,
                        &item.payload.app_id,
                        item.attempt_count.saturating_sub(1),
                        DeliveryStatus::RetryWait,
                        Some(Utc::now() + ChronoDuration::seconds(1)),
                        Some("channel busy"),
                    );
                    continue;
                }
            }

            let permit = match self.global_sem.clone().acquire_owned().await {
                Ok(p) => p,
                Err(_) => break,
            };

            let channel_opt = channels_map.get(&item.channel_id).cloned();
            let app_still_allowed = allowed_apps.contains(&item.payload.app_id);
            let storage = self.storage.clone();
            let credentials = self.credentials.clone();
            let paused = self.paused.clone();
            let in_flight = self.in_flight_channels.clone();
            let rate_windows = self.rate_windows.clone();

            handles.push(tokio::spawn(async move {
                let _permit = permit;
                let channel_id = item.channel_id.clone();
                let res = process_delivery(
                    item,
                    channel_opt,
                    app_still_allowed,
                    paused,
                    storage,
                    credentials,
                    rate_windows,
                )
                .await;
                in_flight.lock().unwrap().remove(&channel_id);
                res
            }));
        }

        let mut processed = 0usize;
        for h in handles {
            if h.await.unwrap_or(false) {
                processed += 1;
            }
        }
        processed
    }

    pub async fn run(self: Arc<Self>, cancel: CancellationToken) {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = self.wake.notified() => {
                    while self.dispatch_once().await > 0 && !cancel.is_cancelled() {}
                }
                _ = tick.tick() => {
                    let _ = self.dispatch_once().await;
                }
            }
        }
    }
}

async fn process_delivery(
    item: ClaimedDelivery,
    channel_opt: Option<ChannelConfig>,
    app_still_allowed: bool,
    paused: Arc<AtomicBool>,
    storage: Arc<RelayStorage>,
    credentials: Arc<dyn CredentialStore>,
    rate_windows: Arc<Mutex<HashMap<String, ChannelRateWindow>>>,
) -> bool {
    let channel_label = channel_opt
        .as_ref()
        .map(|c| c.label.clone())
        .unwrap_or_else(|| item.channel_id.clone());

    if paused.load(Ordering::Relaxed) {
        let _ = storage.mark_delivery_result(
            &item.delivery_id,
            &item.channel_id,
            &channel_label,
            &item.payload.app_id,
            item.attempt_count,
            DeliveryStatus::Cancelled,
            None,
            Some("cancelled while paused"),
        );
        return false;
    }

    if !app_still_allowed {
        let _ = storage.mark_delivery_result(
            &item.delivery_id,
            &item.channel_id,
            &channel_label,
            &item.payload.app_id,
            item.attempt_count,
            DeliveryStatus::Cancelled,
            None,
            Some("app removed from allowlist"),
        );
        return false;
    }

    let Some(channel) = channel_opt else {
        let _ = storage.mark_delivery_result(
            &item.delivery_id,
            &item.channel_id,
            &channel_label,
            &item.payload.app_id,
            item.attempt_count,
            DeliveryStatus::Cancelled,
            None,
            Some("channel missing"),
        );
        return false;
    };

    if !channel.enabled {
        let _ = storage.mark_delivery_result(
            &item.delivery_id,
            &item.channel_id,
            &channel.label,
            &item.payload.app_id,
            item.attempt_count,
            DeliveryStatus::Cancelled,
            None,
            Some("channel disabled"),
        );
        return false;
    }

    let delay_opt = {
        let mut windows = rate_windows.lock().unwrap();
        windows
            .entry(channel.id.clone())
            .or_default()
            .try_acquire(channel.provider_kind, channel.rate_limit_per_min)
    };
    if let Some(wait) = delay_opt {
        let next_at = Utc::now() + ChronoDuration::milliseconds(wait.as_millis() as i64);
        let _ = storage.mark_delivery_result(
            &item.delivery_id,
            &item.channel_id,
            &channel.label,
            &item.payload.app_id,
            item.attempt_count.saturating_sub(1),
            DeliveryStatus::RetryWait,
            Some(next_at),
            Some("local rate limit"),
        );
        return false;
    }

    let credential = match credentials.get_credential(&channel.credential_ref) {
        Ok(c) => c,
        Err(err) => {
            let clean = sanitize_error_text(&err.to_string());
            let _ = storage.mark_delivery_result(
                &item.delivery_id,
                &item.channel_id,
                &channel.label,
                &item.payload.app_id,
                item.attempt_count,
                DeliveryStatus::Failed,
                None,
                Some(&clean),
            );
            return false;
        }
    };

    let provider = match HttpWebhookProvider::new(
        channel.provider_kind,
        channel.allow_insecure_loopback,
        channel.custom_headers.clone(),
    ) {
        Ok(p) => p,
        Err(err) => {
            let clean = sanitize_error_text(&err.to_string());
            let _ = storage.mark_delivery_result(
                &item.delivery_id,
                &item.channel_id,
                &channel.label,
                &item.payload.app_id,
                item.attempt_count,
                DeliveryStatus::Failed,
                None,
                Some(&clean),
            );
            return false;
        }
    };

    match provider.send(&item.payload, &credential).await {
        Ok(_) => {
            let _ = storage.mark_delivery_result(
                &item.delivery_id,
                &item.channel_id,
                &channel.label,
                &item.payload.app_id,
                item.attempt_count,
                DeliveryStatus::Succeeded,
                None,
                None,
            );
            true
        }
        Err(err) => {
            let clean = sanitize_error_text(&err.to_string());
            if err.is_retryable() && item.attempt_count < MAX_ATTEMPTS {
                let wait_secs = compute_retry_delay_secs(item.attempt_count, &err);
                let next_at = Utc::now() + ChronoDuration::seconds(wait_secs as i64);
                let _ = storage.mark_delivery_result(
                    &item.delivery_id,
                    &item.channel_id,
                    &channel.label,
                    &item.payload.app_id,
                    item.attempt_count,
                    DeliveryStatus::RetryWait,
                    Some(next_at),
                    Some(&clean),
                );
            } else {
                let _ = storage.mark_delivery_result(
                    &item.delivery_id,
                    &item.channel_id,
                    &channel.label,
                    &item.payload.app_id,
                    item.attempt_count,
                    DeliveryStatus::Failed,
                    None,
                    Some(&clean),
                );
            }
            false
        }
    }
}

fn compute_retry_delay_secs(attempt_count: u32, err: &DeliveryError) -> u64 {
    if let Some(ra) = err.retry_after_secs() {
        return ra.clamp(1, 600);
    }
    let idx = (attempt_count.saturating_sub(1) as usize).min(BACKOFF_SECS.len() - 1);
    let base = BACKOFF_SECS[idx] as f64;
    let jitter: f64 = rand::thread_rng().gen_range(0.8..=1.2);
    (base * jitter).round().max(1.0) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_core::{Credential, DeliveryPayload, Platform};
    use relay_storage::{EnqueueDelivery, SessionMemoryCredentialStore};
    use serde_json::json;
    use std::collections::BTreeMap;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn dispatches_delivery_successfully_and_records_history() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/hook"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code": 0})))
            .mount(&server)
            .await;

        let creds = Arc::new(SessionMemoryCredentialStore::new());
        let key = creds.get_or_create_master_key().unwrap();
        let storage = Arc::new(RelayStorage::open_in_memory(key).unwrap());

        storage
            .set_app_allowed("com.example.agent", Platform::Macos, "Agent", true)
            .unwrap();
        storage
            .save_channel(&ChannelConfig {
                id: "ch-1".to_string(),
                provider_kind: ProviderKind::Lark,
                label: "Lark Test".to_string(),
                enabled: true,
                credential_ref: "cred-1".to_string(),
                target_host: "127.0.0.1".to_string(),
                allow_insecure_loopback: true,
                custom_headers: BTreeMap::new(),
                rate_limit_per_min: None,
            })
            .unwrap();
        creds
            .set_credential(
                "cred-1",
                &Credential {
                    webhook_url: format!("{}/hook", server.uri()),
                    signing_secret: None,
                    auth_header_name: None,
                    auth_header_value: None,
                },
            )
            .unwrap();

        let now = Utc::now();
        storage
            .commit_batch_and_cursor(
                None,
                &[],
                &[("ev-1".to_string(), now, now + ChronoDuration::hours(1))],
                &[EnqueueDelivery {
                    delivery_id: "del-1".to_string(),
                    event_id: "ev-1".to_string(),
                    channel_id: "ch-1".to_string(),
                    payload: DeliveryPayload {
                        schema_version: 1,
                        event_id: "ev-1".to_string(),
                        delivery_id: "del-1".to_string(),
                        platform: Platform::Macos,
                        device_label: "Mac".to_string(),
                        app_id: "com.example.agent".to_string(),
                        app_name: "Agent".to_string(),
                        title: "Done".to_string(),
                        subtitle: None,
                        body: None,
                        occurred_at: now,
                    },
                    expires_at: now + ChronoDuration::hours(1),
                }],
                1,
                0,
                1000,
            )
            .unwrap();

        let dispatcher = Dispatcher::new(storage.clone(), creds, Arc::new(AtomicBool::new(false)));
        let count = dispatcher.dispatch_once().await;
        assert_eq!(count, 1);

        let history = storage.list_delivery_history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].result, DeliveryStatus::Succeeded);
    }

    #[tokio::test]
    async fn cancels_pending_delivery_when_app_revoked_before_dispatch() {
        let creds = Arc::new(SessionMemoryCredentialStore::new());
        let key = creds.get_or_create_master_key().unwrap();
        let storage = Arc::new(RelayStorage::open_in_memory(key).unwrap());
        // App NOT allowed in allowlist
        storage
            .save_channel(&ChannelConfig {
                id: "ch-1".to_string(),
                provider_kind: ProviderKind::GenericWebhook,
                label: "Webhook".to_string(),
                enabled: true,
                credential_ref: "cred-1".to_string(),
                target_host: "127.0.0.1".to_string(),
                allow_insecure_loopback: true,
                custom_headers: BTreeMap::new(),
                rate_limit_per_min: None,
            })
            .unwrap();

        let now = Utc::now();
        storage
            .commit_batch_and_cursor(
                None,
                &[],
                &[("ev-2".to_string(), now, now + ChronoDuration::hours(1))],
                &[EnqueueDelivery {
                    delivery_id: "del-2".to_string(),
                    event_id: "ev-2".to_string(),
                    channel_id: "ch-1".to_string(),
                    payload: DeliveryPayload {
                        schema_version: 1,
                        event_id: "ev-2".to_string(),
                        delivery_id: "del-2".to_string(),
                        platform: Platform::Macos,
                        device_label: "Mac".to_string(),
                        app_id: "com.revoked.app".to_string(),
                        app_name: "Revoked".to_string(),
                        title: "Should cancel".to_string(),
                        subtitle: None,
                        body: None,
                        occurred_at: now,
                    },
                    expires_at: now + ChronoDuration::hours(1),
                }],
                1,
                0,
                1000,
            )
            .unwrap();

        let dispatcher = Dispatcher::new(storage.clone(), creds, Arc::new(AtomicBool::new(false)));
        assert_eq!(dispatcher.dispatch_once().await, 0);
        let history = storage.list_delivery_history(10).unwrap();
        assert_eq!(history[0].result, DeliveryStatus::Cancelled);
    }
}
