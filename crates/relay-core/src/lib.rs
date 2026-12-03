pub mod error;
pub mod model;
pub mod sanitize;
pub mod traits;

pub use error::{CollectorError, DeliveryError, StorageError};
pub use model::{
    AppAllowlistEntry, AppSettings, ChannelConfig, CollectorCursor, CollectorHealth,
    CollectorStatus, Credential, DeliveryHistoryEntry, DeliveryPayload, DeliveryReceipt,
    DeliveryRecord, DeliveryStatus, DiagnosticItem, DiagnosticReport, DiscoveredApp,
    InstalledApp, NotificationEvent, PayloadPolicy, Platform, ProviderKind, Rule, RuleConditions,
    RulePreviewResult, RuntimeStats, RuntimeStatus, TimeWindow,
};
pub use sanitize::{
    build_event_id, content_fingerprint, is_relay_self_notification, sanitize_error_text,
    truncate_utf8,
};
pub use traits::{
    CollectorBatch, EventSink, NotificationCollector, PushProvider, SinkAck,
};
