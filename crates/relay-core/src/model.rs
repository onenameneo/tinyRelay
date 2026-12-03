use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Supported desktop platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Macos,
    Windows,
    Linux,
}

impl Platform {
    pub fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::Macos
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(target_os = "linux")]
        {
            Self::Linux
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            Self::Linux
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Macos => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
        }
    }
}

/// Canonical normalized desktop notification event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationEvent {
    pub schema_version: u16,
    pub event_id: String,
    pub platform: Platform,
    pub device_id: String,
    pub source_epoch: String,
    pub native_id: Option<String>,
    pub app_id: String,
    pub app_name: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub body: Option<String>,
    pub occurred_at: DateTime<Utc>,
    pub observed_at: DateTime<Utc>,
}

/// Collector operational status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectorStatus {
    Ready,
    PermissionDenied,
    Unsupported,
    Unavailable,
}

/// Collector diagnostic report returned by `health()` and `relay doctor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectorHealth {
    pub platform: Platform,
    pub collector_version: String,
    pub status: CollectorStatus,
    pub os_version: String,
    pub desktop_env: Option<String>,
    pub detail: String,
    pub guidance: Option<String>,
}

/// Persisted cursor state for resumable polling collectors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectorCursor {
    pub collector_id: String,
    pub source_epoch: String,
    pub last_rec_id: Option<i64>,
    pub last_delivered_at_unix_ms: Option<i64>,
    pub updated_at: DateTime<Utc>,
}

/// Supported notification push providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Lark,
    Feishu,
    WeCom,
    GenericWebhook,
}

/// Content exposure policy for forwarded notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayloadPolicy {
    TitleOnly,
    RedactedBody,
    FullBody,
}

impl Default for PayloadPolicy {
    fn default() -> Self {
        Self::TitleOnly
    }
}

/// Global allowlist record (empty allowlist = deny all).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppAllowlistEntry {
    pub app_id: String,
    pub platform: Platform,
    pub display_name: String,
    pub enabled: bool,
    pub updated_at: DateTime<Utc>,
}

/// Discovered application metadata (no notification content).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredApp {
    pub app_id: String,
    pub platform: Platform,
    pub display_name: String,
    pub last_seen_at: DateTime<Utc>,
    pub allowed: bool,
}

/// Locally installed application metadata discovered from OS app bundles (read-only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledApp {
    pub app_id: String,
    pub display_name: String,
    pub platform: Platform,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_data_url: Option<String>,
}

/// Channel configuration (secrets live in CredentialStore, never here).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelConfig {
    pub id: String,
    pub provider_kind: ProviderKind,
    pub label: String,
    pub enabled: bool,
    pub credential_ref: String,
    pub target_host: String,
    pub allow_insecure_loopback: bool,
    pub custom_headers: BTreeMap<String, String>,
    pub rate_limit_per_min: Option<u32>,
}

/// Secret material retrieved strictly at delivery/test time.
#[derive(Clone)]
pub struct Credential {
    pub webhook_url: String,
    pub signing_secret: Option<String>,
    pub auth_header_name: Option<String>,
    pub auth_header_value: Option<String>,
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credential")
            .field("webhook_url", &"<redacted>")
            .field("signing_secret", &self.signing_secret.as_ref().map(|_| "<redacted>"))
            .field("auth_header_name", &self.auth_header_name)
            .field("auth_header_value", &self.auth_header_value.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Local time window condition (HH:MM in 24h local time, supports crossing midnight).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeWindow {
    pub start_hhmm: String,
    pub end_hhmm: String,
    pub utc_offset_minutes: i32,
}

/// Deterministic match conditions for a forwarding rule (AND semantics).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleConditions {
    #[serde(default)]
    pub title_contains_any: Vec<String>,
    #[serde(default)]
    pub body_contains_any: Vec<String>,
    #[serde(default)]
    pub title_equals: Option<String>,
    #[serde(default)]
    pub regex_pattern: Option<String>,
    #[serde(default)]
    pub time_window: Option<TimeWindow>,
    #[serde(default)]
    pub require_away: bool,
}

/// Forwarding rule definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub priority: i32,
    pub app_ids: Vec<String>,
    pub conditions: RuleConditions,
    pub channel_ids: Vec<String>,
    pub payload_policy: PayloadPolicy,
}

/// Sanitized & policy-filtered payload persisted encrypted in outbox and sent to providers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryPayload {
    pub schema_version: u16,
    pub event_id: String,
    pub delivery_id: String,
    pub platform: Platform,
    pub device_label: String,
    pub app_id: String,
    pub app_name: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub body: Option<String>,
    pub occurred_at: DateTime<Utc>,
}

/// Provider delivery receipt (never contains raw secret or body).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryReceipt {
    pub provider_kind: ProviderKind,
    pub status_code: u16,
    pub remote_code: Option<String>,
    pub accepted_at: DateTime<Utc>,
}

/// Outbox delivery state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    Pending,
    Sending,
    RetryWait,
    Succeeded,
    Failed,
    Cancelled,
    Expired,
}

/// Delivery record metadata (payload is stored encrypted separately or scrubbed after terminal state).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryRecord {
    pub id: String,
    pub event_id: String,
    pub channel_id: String,
    pub status: DeliveryStatus,
    pub attempt_count: u32,
    pub next_attempt_at: DateTime<Utc>,
    pub lease_until: Option<DateTime<Utc>>,
    pub expires_at: DateTime<Utc>,
    pub sanitized_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Metadata-only delivery audit entry (no notification body).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryHistoryEntry {
    pub delivery_id: String,
    pub channel_id: String,
    pub channel_label: String,
    pub app_id: String,
    pub result: DeliveryStatus,
    pub attempts: u32,
    pub timestamp: DateTime<Utc>,
    pub sanitized_error: Option<String>,
}

/// Simulation preview output for rule testing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulePreviewResult {
    pub allowed_by_global_allowlist: bool,
    pub matched_rule_ids: Vec<String>,
    pub target_channel_ids: Vec<String>,
    pub effective_policy: PayloadPolicy,
    pub preview_payload: Option<DeliveryPayload>,
    pub block_reason: Option<String>,
}

fn default_language() -> String {
    "zh-CN".to_string()
}

/// Application settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub device_label: String,
    pub poll_interval_secs: u64,
    pub max_payload_policy: PayloadPolicy,
    pub redact_sensitive_patterns: bool,
    pub history_retention_days: u32,
    pub outbox_ttl_hours: u32,
    pub max_pending_deliveries: usize,
    pub autostart_enabled: bool,
    pub away_mode_active: bool,
    #[serde(default = "default_language")]
    pub language: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            device_label: "My Mac".to_string(),
            poll_interval_secs: 3,
            max_payload_policy: PayloadPolicy::RedactedBody,
            redact_sensitive_patterns: true,
            history_retention_days: 7,
            outbox_ttl_hours: 24,
            max_pending_deliveries: 1000,
            autostart_enabled: false,
            away_mode_active: false,
            language: default_language(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeStats {
    pub allowed_today: u64,
    pub blocked_today: u64,
    pub succeeded_today: u64,
    pub failed_today: u64,
    pub dropped_backpressure: u64,
    pub pending_outbox: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeStatus {
    pub running: bool,
    pub paused: bool,
    pub credential_store_available: bool,
    pub session_only_mode: bool,
    pub collector_health: CollectorHealth,
    pub stats: RuntimeStats,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticItem {
    pub check: String,
    pub ok: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticReport {
    pub generated_at: DateTime<Utc>,
    pub collector: CollectorHealth,
    pub items: Vec<DiagnosticItem>,
}
