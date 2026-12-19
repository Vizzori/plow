//! Event intake (PLOW-EVENT-INTAKE): a delivery is authenticated and becomes only a pointer.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::RepoRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostEventKind {
    PullRequestMerged,
    PullRequestUpdated,
    CommentCreated,
    MarkerChanged,
    CiRunFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostEvent {
    pub kind: HostEventKind,
    pub repository: RepoRef,
    pub reference: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookHealth {
    On,
    Off,
    None,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum DeliveryVerdict {
    Authenticated { delivery_id: String },
    Refused { reason: String },
}

pub trait EventIntake: Send + Sync {
    /// Whether the host sends deliveries at all; when false the sweep works alone.
    fn host_sends_deliveries(&self) -> bool;
    fn verify_delivery(
        &self,
        headers: &BTreeMap<String, String>,
        raw_body: &[u8],
    ) -> DeliveryVerdict;
    fn normalize(&self, raw_body: &[u8]) -> Option<HostEvent>;
    fn webhook_health(&self, repository: &RepoRef) -> WebhookHealth;
}
