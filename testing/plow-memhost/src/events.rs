//! The in-memory host's event intake: deliveries signed with HMAC-SHA256 over the raw body, in
//! the header `memory-signature: sha256=<hex>`, with the delivery id in `memory-delivery`.

use hmac::{Hmac, Mac};
use plow_ports::events::*;
use plow_ports::RepoRef;
use std::collections::BTreeMap;

use crate::issuer::hex;
use crate::MemHost;

pub const SIGNATURE_HEADER: &str = "memory-signature";
pub const DELIVERY_HEADER: &str = "memory-delivery";

pub fn sign_delivery(secret: &str, body: &[u8]) -> String {
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).expect("any key length");
    mac.update(body);
    format!("sha256={}", hex(&mac.finalize().into_bytes()))
}

impl EventIntake for MemHost {
    fn host_sends_deliveries(&self) -> bool {
        self.with(|s| {
            s.manifest_code_host
                .has(plow_protocol::Capability::DeliveryAuth)
        })
    }

    fn verify_delivery(
        &self,
        headers: &BTreeMap<String, String>,
        raw_body: &[u8],
    ) -> DeliveryVerdict {
        let Some(event) = self.normalize(raw_body) else {
            return DeliveryVerdict::Refused {
                reason: "no repository in the delivery".into(),
            };
        };
        let secret = self.with(|s| {
            s.repos
                .get(&event.repository.id)
                .and_then(|r| r.webhook_secret.clone())
        });
        let Some(secret) = secret else {
            return DeliveryVerdict::Refused {
                reason: "the webhook has no secret".into(),
            };
        };
        let given = headers.get(SIGNATURE_HEADER).cloned().unwrap_or_default();
        if given != sign_delivery(&secret, raw_body) {
            return DeliveryVerdict::Refused {
                reason: "the signature does not match the body".into(),
            };
        }
        match headers.get(DELIVERY_HEADER) {
            Some(id) => DeliveryVerdict::Authenticated {
                delivery_id: id.clone(),
            },
            None => DeliveryVerdict::Authenticated {
                delivery_id: format!(
                    "body:{}",
                    hex(&<sha2::Sha256 as sha2::Digest>::digest(raw_body))
                ),
            },
        }
    }

    fn normalize(&self, raw_body: &[u8]) -> Option<HostEvent> {
        let v: serde_json::Value = serde_json::from_slice(raw_body).ok()?;
        let repository = MemHost::r(v.get("repository")?.as_str()?);
        let kind = match v.get("event")?.as_str()? {
            "merged" => HostEventKind::PullRequestMerged,
            "updated" => HostEventKind::PullRequestUpdated,
            "comment" => HostEventKind::CommentCreated,
            "label" => HostEventKind::MarkerChanged,
            "ci_failed" => HostEventKind::CiRunFailed,
            _ => return None,
        };
        Some(HostEvent {
            kind,
            repository,
            reference: v.get("ref")?.as_str()?.to_string(),
        })
    }

    fn webhook_health(&self, repository: &RepoRef) -> WebhookHealth {
        self.with(|s| {
            s.repos
                .get(&repository.id)
                .map(|r| r.webhook)
                .unwrap_or(WebhookHealth::Unknown)
        })
    }
}
