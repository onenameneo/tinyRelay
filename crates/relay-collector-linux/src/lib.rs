use async_trait::async_trait;
use chrono::{DateTime, Utc};
use relay_core::{
    build_event_id, content_fingerprint, CollectorError, CollectorHealth, CollectorStatus,
    EventSink, NotificationCollector, NotificationEvent, Platform,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct LinuxCollectorConfig {
    pub device_id: String,
    pub source_epoch: String,
}

impl LinuxCollectorConfig {
    pub fn default_for_device(device_id: impl Into<String>) -> Self {
        Self {
            device_id: device_id.into(),
            source_epoch: "linux-dbus-v1".to_string(),
        }
    }
}

/// Raw `org.freedesktop.Notifications.Notify` payload extracted from D-Bus monitor stream.
#[derive(Debug, Clone)]
pub struct RawFreedesktopNotify {
    pub sender_bus_name: Option<String>,
    pub app_name: String,
    pub replaces_id: u32,
    pub summary: String,
    pub body: String,
    pub hints: BTreeMap<String, String>,
}

/// Normalize a freedesktop.org Notify call.
/// Note: sender-supplied `app_name` and `desktop-entry` hint are NOT strong identity proofs;
/// when both are missing/empty we assign `unverified.dbus.sender` so default-deny blocks it.
pub fn normalize_freedesktop_notify(
    raw: &RawFreedesktopNotify,
    device_id: &str,
    source_epoch: &str,
    observed_at: DateTime<Utc>,
) -> NotificationEvent {
    let desktop_entry = raw
        .hints
        .get("desktop-entry")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let app_name_trimmed = raw.app_name.trim();
    let app_id = if let Some(entry) = desktop_entry {
        entry.to_string()
    } else if !app_name_trimmed.is_empty() {
        format!("dbus:{}", app_name_trimmed.to_ascii_lowercase().replace(' ', "-"))
    } else {
        "unverified.dbus.sender".to_string()
    };

    let app_name = if !app_name_trimmed.is_empty() {
        app_name_trimmed.to_string()
    } else {
        app_id.clone()
    };

    let body = if raw.body.trim().is_empty() {
        None
    } else {
        Some(raw.body.clone())
    };

    let native_id = if raw.replaces_id > 0 {
        Some(format!("replaces:{}", raw.replaces_id))
    } else {
        raw.sender_bus_name.clone()
    };

    let fp = content_fingerprint(&raw.summary, None, body.as_deref());
    let event_id = build_event_id(
        Platform::Linux,
        device_id,
        source_epoch,
        native_id.as_deref(),
        observed_at.timestamp_millis(),
        &fp,
    );

    NotificationEvent {
        schema_version: 1,
        event_id,
        platform: Platform::Linux,
        device_id: device_id.to_string(),
        source_epoch: source_epoch.to_string(),
        native_id,
        app_id,
        app_name,
        title: raw.summary.clone(),
        subtitle: None,
        body,
        occurred_at: observed_at,
        observed_at,
    }
}

pub struct LinuxCollector {
    #[allow(dead_code)]
    config: LinuxCollectorConfig,
}

impl LinuxCollector {
    pub fn new(config: LinuxCollectorConfig) -> Self {
        Self { config }
    }
}

#[async_trait]
impl NotificationCollector for LinuxCollector {
    async fn health(&self) -> Result<CollectorHealth, CollectorError> {
        #[cfg(target_os = "linux")]
        {
            platform_dbus::probe_health(env!("CARGO_PKG_VERSION")).await
        }
        #[cfg(not(target_os = "linux"))]
        {
            Ok(CollectorHealth {
                platform: Platform::Linux,
                collector_version: env!("CARGO_PKG_VERSION").to_string(),
                status: CollectorStatus::Unsupported,
                os_version: std::env::consts::OS.to_string(),
                desktop_env: None,
                detail: "Linux D-Bus BecomeMonitor is only available on Linux desktop sessions (real-device GNOME/KDE verification pending)."
                    .to_string(),
                guidance: Some(
                    "Run on Ubuntu 24.04 GNOME or KDE Plasma with an active D-Bus session."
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
        #[cfg(target_os = "linux")]
        {
            platform_dbus::run_monitor(&self.config, sink, cancel).await
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (sink, cancel);
            Err(CollectorError::Unsupported(
                "Linux collector cannot run on non-Linux host".to_string(),
            ))
        }
    }
}

#[cfg(target_os = "linux")]
mod platform_dbus {
    use super::*;
    use futures_util::StreamExt;
    use relay_core::CollectorBatch;
    use std::collections::HashMap;
    use std::time::Duration;
    use zbus::zvariant::OwnedValue;
    use zbus::{Connection, MessageStream};

    const NOTIFY_MATCH_RULE: &str = "type='method_call',interface='org.freedesktop.Notifications',path='/org/freedesktop/Notifications',member='Notify'";

    pub async fn probe_health(collector_version: &str) -> Result<CollectorHealth, CollectorError> {
        let de = std::env::var("XDG_CURRENT_DESKTOP").ok();
        let session_type = std::env::var("XDG_SESSION_TYPE").ok();
        let desktop_env = match (de, session_type) {
            (Some(d), Some(s)) => Some(format!("{d} ({s})")),
            (Some(d), None) => Some(d),
            (None, Some(s)) => Some(s),
            (None, None) => None,
        };

        let conn = match Connection::session().await {
            Ok(c) => c,
            Err(e) => {
                return Ok(CollectorHealth {
                    platform: Platform::Linux,
                    collector_version: collector_version.to_string(),
                    status: CollectorStatus::Unavailable,
                    os_version: "Linux".to_string(),
                    desktop_env,
                    detail: format!("Session D-Bus unavailable: {e}"),
                    guidance: Some("Ensure a graphical session with DBUS_SESSION_BUS_ADDRESS is running.".to_string()),
                });
            }
        };

        let res: Result<(), zbus::Error> = conn
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus.Monitoring"),
                "BecomeMonitor",
                &(vec![NOTIFY_MATCH_RULE], 0u32),
            )
            .await
            .map(|_| ());

        match res {
            Ok(()) => Ok(CollectorHealth {
                platform: Platform::Linux,
                collector_version: collector_version.to_string(),
                status: CollectorStatus::Ready,
                os_version: "Linux".to_string(),
                desktop_env,
                detail: "Session Bus BecomeMonitor accepted for org.freedesktop.Notifications.Notify".to_string(),
                guidance: None,
            }),
            Err(e) => {
                let msg = e.to_string();
                let status = if msg.contains("AccessDenied") || msg.contains("Permission") {
                    CollectorStatus::PermissionDenied
                } else {
                    CollectorStatus::Unsupported
                };
                Ok(CollectorHealth {
                    platform: Platform::Linux,
                    collector_version: collector_version.to_string(),
                    status,
                    os_version: "Linux".to_string(),
                    desktop_env,
                    detail: format!("BecomeMonitor rejected by bus policy: {msg}"),
                    guidance: Some("This session bus restricts BecomeMonitor; Relay will not modify system D-Bus security policies.".to_string()),
                })
            }
        }
    }

    pub async fn run_monitor(
        config: &LinuxCollectorConfig,
        sink: Arc<dyn EventSink>,
        cancel: CancellationToken,
    ) -> Result<(), CollectorError> {
        let mut backoff_secs = 1u64;
        loop {
            if cancel.is_cancelled() {
                break;
            }
            let conn = Connection::session().await.map_err(|e| {
                CollectorError::Unavailable(format!("Session D-Bus unavailable: {e}"))
            })?;
            conn.call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus.Monitoring"),
                "BecomeMonitor",
                &(vec![NOTIFY_MATCH_RULE], 0u32),
            )
            .await
            .map_err(|e| CollectorError::PermissionDenied(format!("BecomeMonitor denied: {e}")))?;

            let mut stream = MessageStream::from(&conn);
            backoff_secs = 1;

            loop {
                tokio::select! {
                    _ = cancel.cancelled() => return Ok(()),
                    msg_opt = stream.next() => {
                        let Some(msg_res) = msg_opt else {
                            break;
                        };
                        let Ok(msg) = msg_res else { continue };
                        if let Ok((app_name, replaces_id, _icon, summary, body, _actions, hints_map, _timeout)) =
                            msg.body().deserialize::<(String, u32, String, String, String, Vec<String>, HashMap<String, OwnedValue>, i32)>()
                        {
                            let mut hints = BTreeMap::new();
                            if let Some(val) = hints_map.get("desktop-entry") {
                                if let Ok(s) = <&str>::try_from(val) {
                                    hints.insert("desktop-entry".to_string(), s.to_string());
                                }
                            }
                            let sender = msg.header().sender().map(|s| s.to_string());
                            let raw = RawFreedesktopNotify {
                                sender_bus_name: sender,
                                app_name,
                                replaces_id,
                                summary,
                                body,
                                hints,
                            };
                            let ev = normalize_freedesktop_notify(
                                &raw,
                                &config.device_id,
                                &config.source_epoch,
                                Utc::now(),
                            );
                            sink.emit_batch(CollectorBatch { events: vec![ev], next_cursor: None }).await?;
                        }
                    }
                }
            }

            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {
                    backoff_secs = (backoff_secs * 2).min(30);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_desktop_entry_hint_and_handles_empty_body() {
        let mut hints = BTreeMap::new();
        hints.insert("desktop-entry".to_string(), "org.gnome.Terminal".to_string());
        let raw = RawFreedesktopNotify {
            sender_bus_name: Some(":1.42".to_string()),
            app_name: "Terminal".to_string(),
            replaces_id: 0,
            summary: "Command completed 🎯".to_string(),
            body: "   ".to_string(),
            hints,
        };
        let ev = normalize_freedesktop_notify(&raw, "lin-dev", "lin-epoch-1", Utc::now());
        assert_eq!(ev.app_id, "org.gnome.Terminal");
        assert_eq!(ev.app_name, "Terminal");
        assert_eq!(ev.body, None);
    }

    #[test]
    fn assigns_unverified_id_when_both_hint_and_app_name_missing() {
        let raw = RawFreedesktopNotify {
            sender_bus_name: None,
            app_name: "".to_string(),
            replaces_id: 7,
            summary: "Mystery".to_string(),
            body: "Body".to_string(),
            hints: BTreeMap::new(),
        };
        let ev = normalize_freedesktop_notify(&raw, "lin-dev", "lin-epoch-1", Utc::now());
        assert_eq!(ev.app_id, "unverified.dbus.sender");
        assert_eq!(ev.native_id.as_deref(), Some("replaces:7"));
    }
}
