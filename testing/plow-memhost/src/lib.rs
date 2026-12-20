//! The in-memory host.
//!
//! One fake that serves the code host port, the CI port, the tracker port and event intake, and
//! can give each kind of run proof, so that plow's core, the rig and the conformance suite run
//! with no vendor (PLOW-ARCH-ADAPTER-CONFORMANCE). A test arranges and inspects every host fact
//! through [`MemHost::with`]; the core reaches the same state over HTTP through
//! [`server::router`], operation by operation.
//!
//! Every call the core makes is written to a [`Recorder`] shared with the other fakes, so that a
//! test can assert what reached the host, and in which order.

pub mod ci;
pub mod code_host;
pub mod events;
pub mod issuer;
pub mod patch;
pub mod recorder;
pub mod server;
pub mod state;
pub mod tracker;

use std::sync::{Arc, Mutex};

pub use issuer::{Issuer, RunKey};
pub use recorder::{Call, Recorder};
pub use state::*;

/// The adapter id the in-memory host tags its references with.
pub const ADAPTER: &str = "memory";

/// The name of the one job the CI package lays out to claim a run (PLOW-RUN-PROOF).
pub const CLAIM_JOB: &str = "plow-claim";

#[derive(Clone)]
pub struct MemHost {
    state: Arc<Mutex<HostState>>,
    pub recorder: Recorder,
    pub ci_issuer: Issuer,
}

impl MemHost {
    pub fn new(recorder: Recorder) -> Self {
        Self {
            state: Arc::new(Mutex::new(HostState::default())),
            recorder,
            ci_issuer: Issuer::new("https://ci.memory.test"),
        }
    }

    /// Reads or changes the host's state.
    pub fn with<R>(&self, f: impl FnOnce(&mut HostState) -> R) -> R {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }

    pub(crate) fn record(&self, port: &str, operation: &str, args: serde_json::Value) {
        self.recorder.record("memhost", port, operation, args);
    }

    pub fn r(id: &str) -> plow_ports::HostRef {
        plow_ports::HostRef::new(ADAPTER, id)
    }
}
