use crate::error::{CollectorError, DeliveryError};
use crate::model::{
    CollectorCursor, CollectorHealth, Credential, DeliveryPayload, DeliveryReceipt,
    NotificationEvent, ProviderKind,
};
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

/// Batch of normalized events optionally paired with an updated collector cursor
/// so storage can commit both atomically in one transaction.
#[derive(Debug, Clone)]
pub struct CollectorBatch {
    pub events: Vec<NotificationEvent>,
    pub next_cursor: Option<CollectorCursor>,
}

/// Acknowledgement from runtime/storage after a batch is safely committed or filtered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SinkAck {
    pub received: usize,
    pub enqueued: usize,
    pub deduplicated: usize,
    pub dropped_by_policy: usize,
}

/// Bounded persistent sink interface with explicit backpressure & commit acknowledgement.
#[async_trait]
pub trait EventSink: Send + Sync {
    async fn emit_batch(&self, batch: CollectorBatch) -> Result<SinkAck, CollectorError>;
}

/// Platform-specific notification collector interface.
#[async_trait]
pub trait NotificationCollector: Send + Sync {
    async fn health(&self) -> Result<CollectorHealth, CollectorError>;
    async fn start(
        &self,
        sink: std::sync::Arc<dyn EventSink>,
        cancel: CancellationToken,
    ) -> Result<(), CollectorError>;
}

/// Webhook provider interface.
#[async_trait]
pub trait PushProvider: Send + Sync {
    fn kind(&self) -> ProviderKind;
    async fn send(
        &self,
        payload: &DeliveryPayload,
        credential: &Credential,
    ) -> Result<DeliveryReceipt, DeliveryError>;
    async fn test(&self, credential: &Credential) -> Result<DeliveryReceipt, DeliveryError>;
}
