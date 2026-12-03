use async_trait::async_trait;
use chrono::{Duration as ChronoDuration, Utc};
use relay_collector_linux::{LinuxCollector, LinuxCollectorConfig};
use relay_collector_macos::{discover_installed_macos_apps, MacosCollector, MacosCollectorConfig};
use relay_collector_windows::{WindowsCollector, WindowsCollectorConfig};
use relay_core::{
    AppAllowlistEntry, AppSettings, ChannelConfig, CollectorBatch, CollectorError,
    CollectorHealth, CollectorStatus, Credential, DeliveryError, DeliveryHistoryEntry,
    DeliveryReceipt, DiagnosticItem, DiagnosticReport, DiscoveredApp, EventSink, InstalledApp,
    NotificationCollector, NotificationEvent, Platform, ProviderKind, PushProvider, Rule,
    RulePreviewResult, RuntimeStatus, SinkAck, StorageError,
};
use relay_dispatcher::Dispatcher;
use relay_providers::{validate_webhook_url, HttpWebhookProvider};
use relay_rules::{evaluate_event, preview_rule};
use relay_storage::{
    CredentialStore, DiscoveredAppInput, EnqueueDelivery, OsKeyringStore, RelayStorage,
    SessionMemoryCredentialStore,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelSaveInput {
    pub id: Option<String>,
    pub provider_kind: ProviderKind,
    pub label: String,
    pub enabled: bool,
    pub webhook_url: Option<String>,
    pub signing_secret: Option<String>,
    pub auth_header_name: Option<String>,
    pub auth_header_value: Option<String>,
    pub allow_insecure_loopback: bool,
    pub custom_headers: BTreeMap<String, String>,
    pub rate_limit_per_min: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelView {
    pub id: String,
    pub provider_kind: ProviderKind,
    pub label: String,
    pub enabled: bool,
    pub target_host: String,
    pub allow_insecure_loopback: bool,
    pub has_signing_secret: bool,
    pub has_auth_header: bool,
    pub custom_headers: BTreeMap<String, String>,
    pub rate_limit_per_min: Option<u32>,
}

/// Sanitized configuration snapshot for export/diagnostics (never includes webhook URLs, secrets, or notification content).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SanitizedConfigExport {
    pub schema_version: u16,
    pub exported_at: chrono::DateTime<Utc>,
    pub settings: AppSettings,
    pub allowlist: Vec<AppAllowlistEntry>,
    pub channels: Vec<ChannelView>,
    pub rules: Vec<Rule>,
}

struct RuntimeEventSink {
    storage: Arc<RelayStorage>,
    paused: Arc<AtomicBool>,
    dispatcher: Arc<Dispatcher>,
}

#[async_trait]
impl EventSink for RuntimeEventSink {
    async fn emit_batch(&self, batch: CollectorBatch) -> Result<SinkAck, CollectorError> {
        if self.paused.load(Ordering::Relaxed) {
            // Do not persist notification payloads or enqueue deliveries while paused.
            // Still commit cursor so resume doesn't replay notifications from paused period.
            self.storage
                .commit_batch_and_cursor(batch.next_cursor.as_ref(), &[], &[], &[], 0, 0, 1000)
                .map_err(|e| CollectorError::SinkFailed(e.to_string()))?;
            return Ok(SinkAck {
                received: batch.events.len(),
                enqueued: 0,
                deduplicated: 0,
                dropped_by_policy: batch.events.len(),
            });
        }

        let settings = self
            .storage
            .get_settings()
            .map_err(|e| CollectorError::SinkFailed(e.to_string()))?;
        let allowlist = self
            .storage
            .list_allowlist()
            .map_err(|e| CollectorError::SinkFailed(e.to_string()))?;
        let channels = self
            .storage
            .list_channels()
            .map_err(|e| CollectorError::SinkFailed(e.to_string()))?;
        let rules = self
            .storage
            .list_rules()
            .map_err(|e| CollectorError::SinkFailed(e.to_string()))?;

        let now = Utc::now();
        let expires_at = now + ChronoDuration::hours(settings.outbox_ttl_hours.max(1) as i64);

        let mut discovered = Vec::with_capacity(batch.events.len());
        let mut seen_events = Vec::with_capacity(batch.events.len());
        let mut deliveries = Vec::new();
        let mut allowed_delta = 0u64;
        let mut blocked_delta = 0u64;

        for ev in &batch.events {
            discovered.push(DiscoveredAppInput {
                app_id: ev.app_id.clone(),
                platform: ev.platform,
                display_name: ev.app_name.clone(),
                seen_at: ev.observed_at,
            });
            seen_events.push((ev.event_id.clone(), ev.observed_at, expires_at));

            let eval = evaluate_event(ev, &allowlist, &channels, &rules, &settings);
            if eval.deliveries.is_empty() {
                blocked_delta += 1;
            } else {
                allowed_delta += 1;
                for planned in eval.deliveries {
                    deliveries.push(EnqueueDelivery {
                        delivery_id: planned.delivery_id,
                        event_id: ev.event_id.clone(),
                        channel_id: planned.channel_id,
                        payload: planned.payload,
                        expires_at,
                    });
                }
            }
        }

        let received = batch.events.len();
        let commit = self
            .storage
            .commit_batch_and_cursor(
                batch.next_cursor.as_ref(),
                &discovered,
                &seen_events,
                &deliveries,
                allowed_delta,
                blocked_delta,
                settings.max_pending_deliveries,
            )
            .map_err(|e| CollectorError::SinkFailed(e.to_string()))?;

        if commit.enqueued > 0 {
            self.dispatcher.notify_new_work();
        }

        Ok(SinkAck {
            received,
            enqueued: commit.enqueued,
            deduplicated: commit.deduplicated,
            dropped_by_policy: blocked_delta as usize + commit.dropped_backpressure,
        })
    }
}

struct ActiveTasks {
    cancel: CancellationToken,
    collector_handle: Option<JoinHandle<()>>,
    dispatcher_handle: JoinHandle<()>,
}

pub struct RelayRuntime {
    storage: Arc<RelayStorage>,
    credentials: Arc<dyn CredentialStore>,
    session_only_mode: bool,
    paused: Arc<AtomicBool>,
    dispatcher: Arc<Dispatcher>,
    active: Mutex<Option<ActiveTasks>>,
    macos_db_override: Option<PathBuf>,
}

impl RelayRuntime {
    /// Open runtime using OS keyring when available, or explicit session-only memory store if unavailable.
    pub fn open(db_path: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let keyring = OsKeyringStore;
        let (credentials, session_only_mode, master_key): (Arc<dyn CredentialStore>, bool, [u8; 32]) =
            match keyring.get_or_create_master_key() {
                Ok(key) => (Arc::new(keyring), false, key),
                Err(_) => {
                    let mem = SessionMemoryCredentialStore::new();
                    let key = mem.get_or_create_master_key()?;
                    (Arc::new(mem), true, key)
                }
            };
        let storage = Arc::new(RelayStorage::open(db_path.into(), master_key)?);
        let paused = Arc::new(AtomicBool::new(false));
        let dispatcher = Arc::new(Dispatcher::new(
            storage.clone(),
            credentials.clone(),
            paused.clone(),
        ));
        Ok(Self {
            storage,
            credentials,
            session_only_mode,
            paused,
            dispatcher,
            active: Mutex::new(None),
            macos_db_override: None,
        })
    }

    pub fn open_for_tests(
        storage: Arc<RelayStorage>,
        credentials: Arc<dyn CredentialStore>,
        macos_db_override: Option<PathBuf>,
    ) -> Self {
        let session_only_mode = !credentials.is_persistent();
        let paused = Arc::new(AtomicBool::new(false));
        let dispatcher = Arc::new(Dispatcher::new(
            storage.clone(),
            credentials.clone(),
            paused.clone(),
        ));
        Self {
            storage,
            credentials,
            session_only_mode,
            paused,
            dispatcher,
            active: Mutex::new(None),
            macos_db_override,
        }
    }

    fn build_collector(&self) -> Arc<dyn NotificationCollector> {
        let poll_secs = self
            .storage
            .get_settings()
            .map(|s| s.poll_interval_secs.clamp(1, 60))
            .unwrap_or(3);
        match Platform::current() {
            Platform::Macos => {
                let mut cfg = MacosCollectorConfig::default_for_device("local-desktop");
                cfg.poll_interval = std::time::Duration::from_secs(poll_secs);
                if let Some(p) = &self.macos_db_override {
                    cfg.db_path = p.clone();
                }
                cfg.initial_cursor = self.storage.load_cursor("macos-usernoted").ok().flatten();
                Arc::new(MacosCollector::new(cfg))
            }
            Platform::Windows => {
                let mut cfg = WindowsCollectorConfig::default_for_device("local-desktop");
                cfg.poll_interval_secs = poll_secs;
                Arc::new(WindowsCollector::new(cfg))
            }
            Platform::Linux => Arc::new(LinuxCollector::new(
                LinuxCollectorConfig::default_for_device("local-desktop"),
            )),
        }
    }

    pub async fn start(&self) -> Result<(), CollectorError> {
        {
            let guard = self.active.lock().unwrap();
            if guard.is_some() {
                return Err(CollectorError::AlreadyRunning);
            }
        }

        if let Ok(settings) = self.storage.get_settings() {
            let _ = self
                .storage
                .prune_expired_metadata(settings.history_retention_days);
        }

        let collector = self.build_collector();
        let health = collector.health().await?;
        let cancel = CancellationToken::new();

        let dispatcher = self.dispatcher.clone();
        let d_cancel = cancel.clone();
        let dispatcher_handle = tokio::spawn(async move {
            dispatcher.run(d_cancel).await;
        });

        let collector_handle = if health.status == CollectorStatus::Ready {
            let sink: Arc<dyn EventSink> = Arc::new(RuntimeEventSink {
                storage: self.storage.clone(),
                paused: self.paused.clone(),
                dispatcher: self.dispatcher.clone(),
            });
            let c_cancel = cancel.clone();
            Some(tokio::spawn(async move {
                let _ = collector.start(sink, c_cancel).await;
            }))
        } else {
            None
        };

        let mut guard = self.active.lock().unwrap();
        *guard = Some(ActiveTasks {
            cancel,
            collector_handle,
            dispatcher_handle,
        });
        Ok(())
    }

    pub async fn shutdown(&self) {
        let tasks = self.active.lock().unwrap().take();
        if let Some(t) = tasks {
            t.cancel.cancel();
            if let Some(ch) = t.collector_handle {
                let _ = ch.await;
            }
            let _ = t.dispatcher_handle.await;
        }
    }

    /// Re-probe collector permissions/settings and restart collector & dispatcher cleanly.
    pub async fn restart_collector(&self) -> Result<RuntimeStatus, CollectorError> {
        self.shutdown().await;
        self.start().await?;
        Ok(self.get_runtime_status().await)
    }

    pub fn list_installed_apps(&self) -> Vec<InstalledApp> {
        match Platform::current() {
            Platform::Macos => discover_installed_macos_apps(),
            _ => Vec::new(),
        }
    }

    pub async fn get_runtime_status(&self) -> RuntimeStatus {
        let collector = self.build_collector();
        let collector_health = collector.health().await.unwrap_or_else(|e| CollectorHealth {
            platform: Platform::current(),
            collector_version: env!("CARGO_PKG_VERSION").to_string(),
            status: CollectorStatus::Unavailable,
            os_version: std::env::consts::OS.to_string(),
            desktop_env: None,
            detail: e.to_string(),
            guidance: None,
        });
        let running = self.active.lock().unwrap().is_some();
        let stats = self.storage.runtime_stats().unwrap_or_default();
        RuntimeStatus {
            running,
            paused: self.paused.load(Ordering::Relaxed),
            credential_store_available: self.credentials.is_available(),
            session_only_mode: self.session_only_mode,
            collector_health,
            stats,
        }
    }

    pub fn set_paused(&self, paused: bool) -> Result<bool, StorageError> {
        self.paused.store(paused, Ordering::Relaxed);
        if paused {
            let _ = self
                .storage
                .cancel_pending_deliveries("cancelled by user pause");
        } else {
            self.dispatcher.notify_new_work();
        }
        Ok(paused)
    }

    pub fn list_discovered_apps(&self) -> Result<Vec<DiscoveredApp>, StorageError> {
        self.storage.list_discovered_apps()
    }

    pub fn list_allowlist(&self) -> Result<Vec<AppAllowlistEntry>, StorageError> {
        self.storage.list_allowlist()
    }

    pub fn set_app_allowed(
        &self,
        app_id: &str,
        platform: Platform,
        display_name: &str,
        enabled: bool,
    ) -> Result<(), StorageError> {
        self.storage
            .set_app_allowed(app_id, platform, display_name, enabled)
    }

    pub fn list_channels(&self) -> Result<Vec<ChannelView>, StorageError> {
        let channels = self.storage.list_channels()?;
        Ok(channels
            .into_iter()
            .map(|c| {
                let cred = self.credentials.get_credential(&c.credential_ref).ok();
                ChannelView {
                    id: c.id,
                    provider_kind: c.provider_kind,
                    label: c.label,
                    enabled: c.enabled,
                    target_host: c.target_host,
                    allow_insecure_loopback: c.allow_insecure_loopback,
                    has_signing_secret: cred
                        .as_ref()
                        .and_then(|cr| cr.signing_secret.as_ref())
                        .is_some(),
                    has_auth_header: cred
                        .as_ref()
                        .and_then(|cr| cr.auth_header_value.as_ref())
                        .is_some(),
                    custom_headers: c.custom_headers,
                    rate_limit_per_min: c.rate_limit_per_min,
                }
            })
            .collect())
    }

    pub fn save_channel(&self, input: ChannelSaveInput) -> Result<ChannelView, StorageError> {
        let id = input
            .id
            .unwrap_or_else(|| format!("ch-{}", uuid_short()));
        let cred_ref = format!("channel-{id}");

        let existing_cred = self.credentials.get_credential(&cred_ref).ok();
        let webhook_url = match input.webhook_url.filter(|s| !s.trim().is_empty()) {
            Some(url) => url,
            None => existing_cred
                .as_ref()
                .map(|c| c.webhook_url.clone())
                .ok_or_else(|| StorageError::Validation("webhook URL is required".to_string()))?,
        };

        let parsed = validate_webhook_url(
            input.provider_kind,
            &webhook_url,
            input.allow_insecure_loopback,
        )
        .map_err(|e| StorageError::Validation(e.to_string()))?;
        let target_host = parsed.host_str().unwrap_or("unknown").to_string();

        let signing_secret = input
            .signing_secret
            .filter(|s| !s.is_empty())
            .or_else(|| existing_cred.as_ref().and_then(|c| c.signing_secret.clone()));
        let auth_header_name = input
            .auth_header_name
            .filter(|s| !s.is_empty())
            .or_else(|| existing_cred.as_ref().and_then(|c| c.auth_header_name.clone()));
        let auth_header_value = input
            .auth_header_value
            .filter(|s| !s.is_empty())
            .or_else(|| existing_cred.as_ref().and_then(|c| c.auth_header_value.clone()));

        let cred = Credential {
            webhook_url,
            signing_secret: signing_secret.clone(),
            auth_header_name,
            auth_header_value: auth_header_value.clone(),
        };
        self.credentials.set_credential(&cred_ref, &cred)?;

        let cfg = ChannelConfig {
            id: id.clone(),
            provider_kind: input.provider_kind,
            label: input.label.clone(),
            enabled: input.enabled,
            credential_ref: cred_ref,
            target_host: target_host.clone(),
            allow_insecure_loopback: input.allow_insecure_loopback,
            custom_headers: input.custom_headers,
            rate_limit_per_min: input.rate_limit_per_min,
        };
        self.storage.save_channel(&cfg)?;

        Ok(ChannelView {
            id,
            provider_kind: cfg.provider_kind,
            label: cfg.label,
            enabled: cfg.enabled,
            target_host,
            allow_insecure_loopback: cfg.allow_insecure_loopback,
            has_signing_secret: signing_secret.is_some(),
            has_auth_header: auth_header_value.is_some(),
            custom_headers: cfg.custom_headers,
            rate_limit_per_min: cfg.rate_limit_per_min,
        })
    }

    pub fn set_channel_enabled(&self, channel_id: &str, enabled: bool) -> Result<(), StorageError> {
        self.storage.set_channel_enabled(channel_id, enabled)
    }

    pub async fn test_channel(&self, channel_id: &str) -> Result<DeliveryReceipt, DeliveryError> {
        let channel = self
            .storage
            .list_channels()
            .map_err(|e| DeliveryError::InvalidConfig(e.to_string()))?
            .into_iter()
            .find(|c| c.id == channel_id)
            .ok_or_else(|| DeliveryError::InvalidConfig("channel not found".to_string()))?;

        let cred = self
            .credentials
            .get_credential(&channel.credential_ref)
            .map_err(|e| DeliveryError::InvalidConfig(e.to_string()))?;

        let provider = HttpWebhookProvider::new(
            channel.provider_kind,
            channel.allow_insecure_loopback,
            channel.custom_headers,
        )?;
        provider.test(&cred).await
    }

    pub fn delete_channel(&self, channel_id: &str) -> Result<(), StorageError> {
        let cred_ref = format!("channel-{channel_id}");
        let _ = self.credentials.delete_credential(&cred_ref);
        self.storage.delete_channel(channel_id)
    }

    pub fn list_rules(&self) -> Result<Vec<Rule>, StorageError> {
        self.storage.list_rules()
    }

    pub fn save_rule(&self, rule: &Rule) -> Result<(), StorageError> {
        self.storage.save_rule(rule)
    }

    pub fn set_rule_enabled(&self, rule_id: &str, enabled: bool) -> Result<(), StorageError> {
        self.storage.set_rule_enabled(rule_id, enabled)
    }

    pub fn delete_rule(&self, rule_id: &str) -> Result<(), StorageError> {
        self.storage.delete_rule(rule_id)
    }

    pub fn export_sanitized_config(&self) -> Result<SanitizedConfigExport, StorageError> {
        Ok(SanitizedConfigExport {
            schema_version: 1,
            exported_at: Utc::now(),
            settings: self.storage.get_settings()?,
            allowlist: self.storage.list_allowlist()?,
            channels: self.list_channels()?,
            rules: self.storage.list_rules()?,
        })
    }

    pub fn preview_rule(&self, sample_event: &NotificationEvent) -> Result<RulePreviewResult, StorageError> {
        let allowlist = self.storage.list_allowlist()?;
        let channels = self.storage.list_channels()?;
        let rules = self.storage.list_rules()?;
        let settings = self.storage.get_settings()?;
        Ok(preview_rule(sample_event, &allowlist, &channels, &rules, &settings))
    }

    pub fn list_delivery_history(&self, limit: usize) -> Result<Vec<DeliveryHistoryEntry>, StorageError> {
        self.storage.list_delivery_history(limit)
    }

    pub fn clear_history(&self) -> Result<(), StorageError> {
        self.storage.clear_history()
    }

    pub fn get_settings(&self) -> Result<AppSettings, StorageError> {
        self.storage.get_settings()
    }

    pub fn update_settings(&self, settings: &AppSettings) -> Result<(), StorageError> {
        self.storage.save_settings(settings)
    }

    pub async fn run_diagnostics(&self) -> DiagnosticReport {
        let status = self.get_runtime_status().await;
        let items = vec![
            DiagnosticItem {
                check: "collector_permission".to_string(),
                ok: status.collector_health.status == CollectorStatus::Ready,
                message: status.collector_health.detail.clone(),
            },
            DiagnosticItem {
                check: "credential_store".to_string(),
                ok: status.credential_store_available && !status.session_only_mode,
                message: if status.session_only_mode {
                    "Session-only in-memory credential mode active (OS keyring unavailable)".to_string()
                } else {
                    "OS credential store available".to_string()
                },
            },
            DiagnosticItem {
                check: "allowlist_configured".to_string(),
                ok: self
                    .storage
                    .list_allowlist()
                    .map(|l| l.iter().any(|a| a.enabled))
                    .unwrap_or(false),
                message: "Default-deny allowlist requires at least one explicitly enabled app".to_string(),
            },
        ];

        DiagnosticReport {
            generated_at: Utc::now(),
            collector: status.collector_health,
            items,
        }
    }
}

fn uuid_short() -> String {
    let ts = Utc::now().timestamp_millis();
    format!("{ts:x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_core::{PayloadPolicy, RuleConditions};

    #[tokio::test]
    async fn runtime_filters_unallowed_and_enqueues_allowed_and_masks_channel_secrets() {
        let creds = Arc::new(SessionMemoryCredentialStore::new());
        let key = creds.get_or_create_master_key().unwrap();
        let storage = Arc::new(RelayStorage::open_in_memory(key).unwrap());
        let runtime = RelayRuntime::open_for_tests(storage.clone(), creds, None);

        let saved = runtime
            .save_channel(ChannelSaveInput {
                id: Some("ch-lark".to_string()),
                provider_kind: ProviderKind::Lark,
                label: "Dev Group".to_string(),
                enabled: true,
                webhook_url: Some("https://open.larksuite.com/open-apis/bot/v2/hook/secret-token-xyz".to_string()),
                signing_secret: Some("sign-secret".to_string()),
                auth_header_name: None,
                auth_header_value: None,
                allow_insecure_loopback: false,
                custom_headers: BTreeMap::new(),
                rate_limit_per_min: None,
            })
            .unwrap();
        assert_eq!(saved.target_host, "open.larksuite.com");
        assert!(saved.has_signing_secret);

        runtime
            .save_rule(&Rule {
                id: "rule-1".to_string(),
                name: "Agent".to_string(),
                enabled: true,
                priority: 100,
                app_ids: vec!["com.example.agent".to_string()],
                conditions: RuleConditions::default(),
                channel_ids: vec!["ch-lark".to_string()],
                payload_policy: PayloadPolicy::TitleOnly,
            })
            .unwrap();

        let sink = RuntimeEventSink {
            storage: storage.clone(),
            paused: runtime.paused.clone(),
            dispatcher: runtime.dispatcher.clone(),
        };

        let now = Utc::now();
        let ev = NotificationEvent {
            schema_version: 1,
            event_id: "ev-rt-1".to_string(),
            platform: Platform::Macos,
            device_id: "d1".to_string(),
            source_epoch: "ep1".to_string(),
            native_id: Some("1".to_string()),
            app_id: "com.example.agent".to_string(),
            app_name: "Agent".to_string(),
            title: "Build finished".to_string(),
            subtitle: None,
            body: Some("Secret body".to_string()),
            occurred_at: now,
            observed_at: now,
        };

        // Not allowed yet -> 0 enqueued
        let ack1 = sink
            .emit_batch(CollectorBatch {
                events: vec![ev.clone()],
                next_cursor: None,
            })
            .await
            .unwrap();
        assert_eq!(ack1.enqueued, 0);
        assert_eq!(ack1.dropped_by_policy, 1);

        // Allow app and emit second event -> enqueued
        runtime
            .set_app_allowed("com.example.agent", Platform::Macos, "Agent", true)
            .unwrap();
        let mut ev2 = ev.clone();
        ev2.event_id = "ev-rt-2".to_string();
        let ack2 = sink
            .emit_batch(CollectorBatch {
                events: vec![ev2],
                next_cursor: None,
            })
            .await
            .unwrap();
        assert_eq!(ack2.enqueued, 1);

        // Channel listing never returns raw URL or secret
        let views = runtime.list_channels().unwrap();
        let json_view = serde_json::to_string(&views[0]).unwrap_or_default();
        assert!(!json_view.contains("secret-token-xyz"));
        assert!(!json_view.contains("sign-secret"));

        // Manual allowlist entry is immediately visible in list_discovered_apps
        runtime
            .set_app_allowed("com.manual.app", Platform::Macos, "Manual App", true)
            .unwrap();
        let discovered = runtime.list_discovered_apps().unwrap();
        assert!(discovered.iter().any(|a| a.app_id == "com.manual.app" && a.allowed));

        // Channel and rule toggles + sanitized export leak zero secrets
        runtime.set_channel_enabled("ch-lark", false).unwrap();
        assert!(!runtime.list_channels().unwrap()[0].enabled);
        runtime.set_rule_enabled("rule-1", false).unwrap();
        assert!(!runtime.list_rules().unwrap()[0].enabled);

        let exported = serde_json::to_string(&runtime.export_sanitized_config().unwrap()).unwrap();
        assert!(!exported.contains("secret-token-xyz"));
        assert!(!exported.contains("sign-secret"));
    }
}
