use async_trait::async_trait;
use chrono::{DateTime, Utc};
use relay_core::{
    build_event_id, content_fingerprint, CollectorError, CollectorHealth, CollectorStatus,
    EventSink, NotificationCollector, NotificationEvent, Platform,
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct WindowsCollectorConfig {
    pub device_id: String,
    pub source_epoch: String,
    pub poll_interval_secs: u64,
}

impl WindowsCollectorConfig {
    pub fn default_for_device(device_id: impl Into<String>) -> Self {
        Self {
            device_id: device_id.into(),
            source_epoch: "windows-winrt-v1".to_string(),
            poll_interval_secs: 2,
        }
    }
}

/// Raw Toast snapshot extracted from WinRT UserNotificationListener.
#[derive(Debug, Clone)]
pub struct RawWindowsToast {
    pub native_id: u32,
    pub aumid: Option<String>,
    pub display_name: Option<String>,
    pub title: String,
    pub body_lines: Vec<String>,
    pub created_at: DateTime<Utc>,
}

/// Normalize a WinRT Toast into the shared NotificationEvent contract.
pub fn normalize_winrt_toast(
    raw: &RawWindowsToast,
    device_id: &str,
    source_epoch: &str,
    observed_at: DateTime<Utc>,
) -> NotificationEvent {
    let app_id = raw
        .aumid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown.winrt.app")
        .to_string();
    let app_name = raw
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&app_id)
        .to_string();
    let body = if raw.body_lines.is_empty() {
        None
    } else {
        Some(raw.body_lines.join("\n"))
    };
    let native_id = raw.native_id.to_string();
    let fp = content_fingerprint(&raw.title, None, body.as_deref());
    let event_id = build_event_id(
        Platform::Windows,
        device_id,
        source_epoch,
        Some(&native_id),
        raw.created_at.timestamp_millis(),
        &fp,
    );

    NotificationEvent {
        schema_version: 1,
        event_id,
        platform: Platform::Windows,
        device_id: device_id.to_string(),
        source_epoch: source_epoch.to_string(),
        native_id: Some(native_id),
        app_id,
        app_name,
        title: raw.title.clone(),
        subtitle: None,
        body,
        occurred_at: raw.created_at,
        observed_at,
    }
}

pub struct WindowsCollector {
    #[allow(dead_code)]
    config: WindowsCollectorConfig,
}

impl WindowsCollector {
    pub fn new(config: WindowsCollectorConfig) -> Self {
        Self { config }
    }
}

#[async_trait]
impl NotificationCollector for WindowsCollector {
    async fn health(&self) -> Result<CollectorHealth, CollectorError> {
        #[cfg(target_os = "windows")]
        {
            platform_winrt::probe_health(env!("CARGO_PKG_VERSION"))
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(CollectorHealth {
                platform: Platform::Windows,
                collector_version: env!("CARGO_PKG_VERSION").to_string(),
                status: CollectorStatus::Unsupported,
                os_version: std::env::consts::OS.to_string(),
                desktop_env: None,
                detail: "Windows WinRT UserNotificationListener is only available on Windows 10/11 (real-device MSIX verification pending)."
                    .to_string(),
                guidance: Some(
                    "Build and run on Windows 11 x64 with Package Identity / userNotificationListener capability."
                        .to_string(),
                ),
            })
        }
    }

    async fn start(
        &self,
        sink: Arc<dyn EventSink>,
        cancel: CancellationToken,
    ) -> Result<(), CollectorError> {
        #[cfg(target_os = "windows")]
        {
            platform_winrt::run_listener(&self.config, sink, cancel).await
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (sink, cancel);
            Err(CollectorError::Unsupported(
                "Windows collector cannot run on non-Windows host".to_string(),
            ))
        }
    }
}

#[cfg(target_os = "windows")]
mod platform_winrt {
    use super::*;
    use chrono::TimeZone;
    use relay_core::CollectorBatch;
    use std::collections::HashSet;
    use std::time::Duration;
    use windows::UI::Notifications::Management::{
        UserNotificationListener, UserNotificationListenerAccessStatus,
    };
    use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};

    pub fn probe_health(collector_version: &str) -> Result<CollectorHealth, CollectorError> {
        let listener = UserNotificationListener::Current().map_err(|e| {
            CollectorError::Unavailable(format!("UserNotificationListener::Current failed: {e}"))
        })?;
        let access = listener
            .GetAccessStatus()
            .map_err(|e| CollectorError::Unavailable(format!("GetAccessStatus failed: {e}")))?;

        let (status, detail, guidance) = match access {
            UserNotificationListenerAccessStatus::Allowed => (
                CollectorStatus::Ready,
                "WinRT UserNotificationListener access allowed".to_string(),
                None,
            ),
            UserNotificationListenerAccessStatus::Denied => (
                CollectorStatus::PermissionDenied,
                "WinRT UserNotificationListener access denied".to_string(),
                Some("Enable Notification access in Windows Settings -> Privacy & security -> Notifications.".to_string()),
            ),
            _ => (
                CollectorStatus::PermissionDenied,
                "WinRT UserNotificationListener access unspecified (requires UI-thread RequestAccessAsync and Package Identity)".to_string(),
                Some("Verify MSIX/Package Identity manifest declares userNotificationListener capability.".to_string()),
            ),
        };

        Ok(CollectorHealth {
            platform: Platform::Windows,
            collector_version: collector_version.to_string(),
            status,
            os_version: "Windows".to_string(),
            desktop_env: Some("WinRT".to_string()),
            detail,
            guidance,
        })
    }

    pub async fn run_listener(
        config: &WindowsCollectorConfig,
        sink: Arc<dyn EventSink>,
        cancel: CancellationToken,
    ) -> Result<(), CollectorError> {
        let listener = UserNotificationListener::Current().map_err(|e| {
            CollectorError::Unavailable(format!("UserNotificationListener::Current failed: {e}"))
        })?;
        if listener.GetAccessStatus().ok() != Some(UserNotificationListenerAccessStatus::Allowed) {
            return Err(CollectorError::PermissionDenied(
                "UserNotificationListener access not granted".to_string(),
            ));
        }

        // Establish baseline without flooding existing notifications.
        let mut seen_ids: HashSet<u32> = read_current_toasts(&listener)?
            .into_iter()
            .map(|t| t.native_id)
            .collect();

        let mut interval = tokio::time::interval(Duration::from_secs(config.poll_interval_secs.max(1)));
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = interval.tick() => {
                    if listener.GetAccessStatus().ok() != Some(UserNotificationListenerAccessStatus::Allowed) {
                        return Err(CollectorError::PermissionDenied("UserNotificationListener access revoked".to_string()));
                    }
                    let observed_at = Utc::now();
                    let snapshot = read_current_toasts(&listener)?;
                    let mut events = Vec::new();
                    let mut next_seen = HashSet::with_capacity(snapshot.len());
                    for toast in snapshot {
                        next_seen.insert(toast.native_id);
                        if seen_ids.insert(toast.native_id) {
                            events.push(normalize_winrt_toast(
                                &toast,
                                &config.device_id,
                                &config.source_epoch,
                                observed_at,
                            ));
                        }
                    }
                    seen_ids = next_seen;
                    if !events.is_empty() {
                        sink.emit_batch(CollectorBatch { events, next_cursor: None }).await?;
                    }
                }
            }
        }
        Ok(())
    }

    fn read_current_toasts(
        listener: &UserNotificationListener,
    ) -> Result<Vec<RawWindowsToast>, CollectorError> {
        let op = listener
            .GetNotificationsAsync(NotificationKinds::Toast)
            .map_err(|e| CollectorError::Unavailable(format!("GetNotificationsAsync failed: {e}")))?;
        let list = op
            .get()
            .map_err(|e| CollectorError::Unavailable(format!("GetNotificationsAsync get failed: {e}")))?;
        let mut out = Vec::new();
        let count = list.Size().unwrap_or(0);
        for idx in 0..count {
            let Ok(notif) = list.GetAt(idx) else { continue };
            let native_id = notif.Id().unwrap_or(0);
            let app_info = notif.AppInfo().ok();
            let aumid = app_info.as_ref().and_then(|a| a.AppUserModelId().ok()).map(|s| s.to_string());
            let display_name = app_info
                .as_ref()
                .and_then(|a| a.DisplayInfo().ok())
                .and_then(|d| d.DisplayName().ok())
                .map(|s| s.to_string());

            let mut lines = Vec::new();
            if let Ok(visual) = notif.Notification().and_then(|n| n.Visual()) {
                if let Ok(binding_name) = KnownNotificationBindings::ToastGeneric() {
                    if let Ok(binding) = visual.GetBinding(&binding_name) {
                        if let Ok(elems) = binding.GetTextElements() {
                            let n_elems = elems.Size().unwrap_or(0);
                            for t_idx in 0..n_elems {
                                if let Ok(el) = elems.GetAt(t_idx) {
                                    if let Ok(txt) = el.Text() {
                                        lines.push(txt.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let title = lines.first().cloned().unwrap_or_default();
            let body_lines = if lines.len() > 1 { lines[1..].to_vec() } else { Vec::new() };
            let created_at = notif
                .CreationTime()
                .ok()
                .and_then(|dt| {
                    // Windows FILETIME (100ns intervals since 1601-01-01)
                    let unix_100ns = dt.UniversalTime - 116_444_736_000_000_000;
                    let secs = unix_100ns.div_euclid(10_000_000);
                    let nanos = (unix_100ns.rem_euclid(10_000_000) * 100) as u32;
                    Utc.timestamp_opt(secs, nanos).single()
                })
                .unwrap_or_else(Utc::now);

            out.push(RawWindowsToast {
                native_id,
                aumid,
                display_name,
                title,
                body_lines,
                created_at,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_winrt_toast_with_aumid_and_multiline_body() {
        let now = Utc::now();
        let toast = RawWindowsToast {
            native_id: 99,
            aumid: Some("Microsoft.VisualStudioCode".to_string()),
            display_name: Some("VS Code".to_string()),
            title: "Build finished ✅".to_string(),
            body_lines: vec!["Line 1".to_string(), "Line 2".to_string()],
            created_at: now,
        };
        let ev = normalize_winrt_toast(&toast, "win-dev", "win-epoch-1", now);
        assert_eq!(ev.platform, Platform::Windows);
        assert_eq!(ev.app_id, "Microsoft.VisualStudioCode");
        assert_eq!(ev.app_name, "VS Code");
        assert_eq!(ev.body.as_deref(), Some("Line 1\nLine 2"));
        assert_eq!(ev.native_id.as_deref(), Some("99"));
    }

    #[test]
    fn falls_back_safely_when_aumid_missing() {
        let now = Utc::now();
        let toast = RawWindowsToast {
            native_id: 1,
            aumid: None,
            display_name: None,
            title: "Hello".to_string(),
            body_lines: vec![],
            created_at: now,
        };
        let ev = normalize_winrt_toast(&toast, "win-dev", "win-epoch-1", now);
        assert_eq!(ev.app_id, "unknown.winrt.app");
        assert_eq!(ev.body, None);
    }
}
