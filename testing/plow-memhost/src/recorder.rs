//! One ordered log of every call that reached a fake, shared by all of them.

use serde::Serialize;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize)]
pub struct Call {
    pub seq: u64,
    /// `memhost`, `sluice` or `plumb`.
    pub service: String,
    /// The port or API, such as `code_host`, `ci`, `tracker`, `admin` or `review`.
    pub port: String,
    pub operation: String,
    pub args: serde_json::Value,
}

#[derive(Clone, Default)]
pub struct Recorder {
    calls: Arc<Mutex<Vec<Call>>>,
}

impl Recorder {
    pub fn record(&self, service: &str, port: &str, operation: &str, args: serde_json::Value) {
        let mut calls = self.calls.lock().unwrap_or_else(|e| e.into_inner());
        let seq = calls.len() as u64 + 1;
        calls.push(Call {
            seq,
            service: service.into(),
            port: port.into(),
            operation: operation.into(),
            args,
        });
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn of(&self, operation: &str) -> Vec<Call> {
        self.calls()
            .into_iter()
            .filter(|c| c.operation == operation)
            .collect()
    }

    /// The sequence number of the first call of `operation`, if any.
    pub fn first(&self, operation: &str) -> Option<u64> {
        self.of(operation).first().map(|c| c.seq)
    }

    pub fn count(&self, operation: &str) -> usize {
        self.of(operation).len()
    }
}
