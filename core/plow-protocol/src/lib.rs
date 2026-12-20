//! The steps-protocol schema that plow's sealed core publishes (PLOW-ARCH-SEALED-CORE).
//!
//! The client and the tests only consume it. Everything here is a published contract: it
//! changes only as an API change, with a new schema version (PLOW-STEPS-CLI).

use serde::{Deserialize, Serialize};

/// The version of the steps-protocol schema described by this crate.
pub const SCHEMA_VERSION: &str = "plow.steps/v0";

/// The stable refusal codes of `Error.code` in openapi.yaml.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    IdentityInvalid,
    NotPermitted,
    PreconditionFailed,
    VerdictMissing,
    CapabilityMissing,
    BudgetExceeded,
    ProtectedPath,
    NoProgress,
    PatchRefused,
    NotFound,
}

impl ErrorCode {
    /// The HTTP status openapi.yaml gives each code.
    pub fn status(self) -> u16 {
        match self {
            ErrorCode::IdentityInvalid => 401,
            ErrorCode::NotPermitted => 403,
            ErrorCode::NotFound => 404,
            ErrorCode::PreconditionFailed
            | ErrorCode::VerdictMissing
            | ErrorCode::CapabilityMissing => 409,
            ErrorCode::BudgetExceeded
            | ErrorCode::ProtectedPath
            | ErrorCode::NoProgress
            | ErrorCode::PatchRefused => 422,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::IdentityInvalid => "identity_invalid",
            ErrorCode::NotPermitted => "not_permitted",
            ErrorCode::PreconditionFailed => "precondition_failed",
            ErrorCode::VerdictMissing => "verdict_missing",
            ErrorCode::CapabilityMissing => "capability_missing",
            ErrorCode::BudgetExceeded => "budget_exceeded",
            ErrorCode::ProtectedPath => "protected_path",
            ErrorCode::NoProgress => "no_progress",
            ErrorCode::PatchRefused => "patch_refused",
            ErrorCode::NotFound => "not_found",
        }
    }
}

/// A capability a platform adapter declares in its manifest (`plow/capabilities`), or, for
/// `tracker`, the installation's config sets (PLOW-CAPABILITIES).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    RunProof,
    MergeAtHead,
    ApprovalsEnforced,
    LabelHistory,
    ThreadResolver,
    MarkupSanitizer,
    Tracker,
    DeliveryAuth,
    RunReference,
    RunArtifact,
}

/// How a run the core started proves itself (PLOW-RUN-PROOF).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunProofKind {
    Signed,
    ReadBack,
    None,
}

/// The headers of the steps protocol.
pub mod headers {
    /// The detached signature of a run whose proof is `read_back` (the `runSignature` scheme).
    pub const RUN_SIGNATURE: &str = "plow-run-signature";
    /// The single-use step ticket a validate, apply or merge step run sends beside its proof.
    pub const STEP_TICKET: &str = "plow-step-ticket";
}

/// The form of a `read_back` run: the line the CI package publishes, and the signature header.
///
/// This is the form the core's steps-protocol schema publishes, as openapi.yaml's `runSignature`
/// scheme asks. It is a design decision of this schema, not of the family docs.
pub mod read_back {
    use serde::{Deserialize, Serialize};

    /// The prefix of the one output line in which a `read_back` run publishes its public key and
    /// the start value the core gave it: `plow-run-key v1 <start value> <base64url public key>`.
    pub const KEY_LINE_PREFIX: &str = "plow-run-key v1";

    /// The value of the `plow-run-signature` header:
    /// `v1;t=<unix seconds>;n=<nonce>;s=<base64url ed25519 signature>`.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct RunSignature {
        pub time: i64,
        pub nonce: String,
        pub signature: String,
    }

    impl RunSignature {
        pub fn to_header(&self) -> String {
            format!("v1;t={};n={};s={}", self.time, self.nonce, self.signature)
        }
    }

    /// The bytes a run signs: one line per field, in this order, joined by `\n`.
    pub fn signing_input(
        method: &str,
        path: &str,
        body_sha256_hex: &str,
        step_ticket: Option<&str>,
        time: i64,
        nonce: &str,
    ) -> Vec<u8> {
        format!(
            "plow-run-signature/v1\n{}\n{}\n{}\n{}\n{}\n{}",
            method.to_ascii_uppercase(),
            path,
            body_sha256_hex,
            step_ticket.unwrap_or(""),
            time,
            nonce
        )
        .into_bytes()
    }
}

/// The run artifacts the core reads through the CI port's `fetchArtifact`, in the form the core
/// publishes (PLOW-ARCH-SEALED-CORE, PLOW-VERIFY, PLOW-ATTEMPT-STATES). The agent image and the
/// CI package write them; nobody reports them.
pub mod artifacts {
    use serde::{Deserialize, Serialize};

    /// The name of an attempt's run artifact, which holds its patch and its report.
    pub const ATTEMPT: &str = "plow-attempt";
    /// The name of a verify run's artifact, which holds its outcome and its report.
    pub const VERIFY: &str = "plow-verify";

    /// The report of an attempt, checked against this schema (`plow.attempt-report/v0`).
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct AttemptReport {
        pub schema: String,
        /// `patch`, `report`, `blocked` or `cannot_do`; the agent image adds `denials` and `probe`.
        pub outcome: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub block: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub detail: Option<String>,
        /// The failing tests the attempt saw, for the progress fingerprint.
        #[serde(default)]
        pub failing_tests: Vec<String>,
        /// The unit steps the attempt took, for the progress fingerprint.
        #[serde(default)]
        pub unit_steps: Vec<String>,
        /// The pull request description the agent asks for; cleaned before it is written.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub pull_request_description: Option<String>,
        /// Denied actions and probes the agent image recorded.
        #[serde(default)]
        pub denials: Vec<String>,
        #[serde(default)]
        pub probes: Vec<String>,
        /// For a review attempt, its findings.
        #[serde(default)]
        pub findings: Vec<serde_json::Value>,
    }

    /// An attempt's run artifact (`plow.attempt-artifact/v0`): the patch, as a unified diff,
    /// and the report.
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct AttemptArtifact {
        pub schema: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub patch: Option<String>,
        pub report: AttemptReport,
    }

    /// A verify run's artifact (`plow.verify-artifact/v0`).
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct VerifyArtifact {
        pub schema: String,
        /// `passed`, `failed` or `no_runnable_tests`.
        pub outcome: String,
        pub patch_digest: String,
        pub report: String,
    }

    pub const ATTEMPT_SCHEMA: &str = "plow.attempt-artifact/v0";
    pub const REPORT_SCHEMA: &str = "plow.attempt-report/v0";
    pub const VERIFY_SCHEMA: &str = "plow.verify-artifact/v0";
}

/// A refusal, as openapi.yaml's `Error` schema gives it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub code: String,
    pub message: String,
    pub waiting_for_person: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability: Option<Capability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Vec<serde_json::Value>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_maps_to_the_status_openapi_gives_it() {
        assert_eq!(ErrorCode::IdentityInvalid.status(), 401);
        assert_eq!(ErrorCode::NotPermitted.status(), 403);
        assert_eq!(ErrorCode::NotFound.status(), 404);
        assert_eq!(ErrorCode::VerdictMissing.status(), 409);
        assert_eq!(ErrorCode::NoProgress.status(), 422);
    }

    #[test]
    fn codes_serialize_as_the_strings_in_openapi() {
        let s = serde_json::to_string(&ErrorCode::CapabilityMissing).unwrap();
        assert_eq!(s, "\"capability_missing\"");
        assert_eq!(ErrorCode::CapabilityMissing.as_str(), "capability_missing");
    }

    #[test]
    fn the_signing_input_binds_every_field() {
        let a = read_back::signing_input("post", "/p", "d", Some("t"), 1, "n");
        let b = read_back::signing_input("POST", "/p", "d", None, 1, "n");
        assert_ne!(a, b);
    }
}
