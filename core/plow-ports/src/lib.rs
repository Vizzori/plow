//! The ports of plow's core (PLOW-PORTS, decision 0015).
//!
//! The core reaches a code host, a CI system and an issue tracker only through these traits,
//! each served by a platform adapter, and takes a webhook only through an adapter's event
//! intake. Every reference here is opaque: it carries its adapter and the host's stable id,
//! never a path or a display name alone.
//!
//! This crate is the design skeleton the tests need: the operations the requirements name, with
//! the facts each gives. Adapters implement them; the conformance suite checks them
//! (PLOW-ARCH-ADAPTER-CONFORMANCE).

pub mod ci;
pub mod code_host;
pub mod events;
pub mod manifest;
pub mod refs;
pub mod tracker;

pub use ci::CiPort;
pub use code_host::CodeHostPort;
pub use events::EventIntake;
pub use manifest::CapabilitiesManifest;
pub use refs::*;
pub use tracker::TrackerPort;

/// Why a port operation gave no answer. Every caller refuses on either (decision 0011): a step
/// that needs an answer it did not get fails closed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
#[serde(tag = "error", content = "detail", rename_all = "snake_case")]
pub enum PortError {
    /// The host did not answer, or answered in a way the adapter cannot read.
    #[error("the host did not answer: {0}")]
    Unavailable(String),
    /// The host refused the operation, with its reason.
    #[error("the host refused: {0}")]
    Refused(String),
    /// The adapter does not offer this operation; its manifest says so.
    #[error("the adapter does not offer this operation: {0}")]
    Unsupported(String),
}

pub type PortResult<T> = Result<T, PortError>;
