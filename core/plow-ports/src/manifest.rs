//! The capabilities manifest (`plow/capabilities`) and the other items every adapter publishes
//! beside its code (PLOW-CAPABILITIES, PLOW-ARCH-ADAPTER-CONFORMANCE).

use plow_protocol::{Capability, RunProofKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::PermissionLevel;

/// One capability as a manifest declares it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityEntry {
    pub capability: Capability,
    pub present: bool,
    /// The host versions it holds for; empty means every version the manifest names.
    #[serde(default)]
    pub host_versions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CapabilitiesManifest {
    pub schema: String,
    pub adapter: String,
    pub host_versions: Vec<String>,
    pub capabilities: Vec<CapabilityEntry>,
    /// The kind of run proof the CI gives, for a CI adapter. Absent means `none`.
    pub run_proof: Option<RunProofKind>,
    /// The longest life the adapter leaves a bot token, in seconds (OQ-45).
    pub bot_token_max_lifetime_seconds: Option<u64>,
    /// Whether the host gives a project no stable id, so its reference carries a fingerprint.
    pub project_ids_unstable: bool,
    /// Rights of a CI job's credential that no setting turns off (OQ-48).
    #[serde(default)]
    pub irremovable_job_rights: Vec<String>,
}

impl CapabilitiesManifest {
    /// A capability counts as missing unless the manifest names it as present (PLOW-CAPABILITIES).
    pub fn has(&self, capability: Capability) -> bool {
        self.capabilities
            .iter()
            .any(|c| c.capability == capability && c.present)
    }

    /// The run proof kind; a manifest that names none gives `none`.
    pub fn run_proof(&self) -> RunProofKind {
        self.run_proof.unwrap_or(RunProofKind::None)
    }
}

/// How an adapter maps its host's roles onto the permission ladder; a level it leaves unused
/// maps from no role.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PermissionMapping {
    pub roles: BTreeMap<String, PermissionLevel>,
    pub unused_levels: Vec<PermissionLevel>,
}

/// The categories of active markup the published list must cover at least
/// (PLOW-APPLY, PLOW-ARCH-ADAPTER-CONFORMANCE).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkupCategory {
    Command,
    Mention,
    SuggestionBlock,
    ClosingKeyword,
    CommitTrailer,
    StateTitlePrefix,
    CiSkip,
    TimeTracking,
}

/// One item of an adapter's list of its host's active markup, with an example the suite feeds
/// to the sanitizer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkupItem {
    pub category: MarkupCategory,
    pub description: String,
    pub example: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MarkupList {
    pub items: Vec<MarkupItem>,
    /// Categories the host does not have at all.
    pub absent_on_host: Vec<MarkupCategory>,
}

/// A host operation the bot-applier can call through the adapter. The closed list is the
/// adapter's write surface (PLOW-ARCH-SINGLE-WRITER, PLOW-ARCH-NO-APPROVAL).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteOperation {
    pub name: String,
    pub approves: bool,
    pub changes_approval_policy: bool,
    pub changes_branch_protection: bool,
    pub changes_permission: bool,
}

/// A workload identity profile, by plow's schema `plow/workload-identity-profile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadIdentityProfile {
    pub issuer: String,
    pub jwks_uri: String,
    pub audience: String,
    pub algorithms: Vec<String>,
    /// The claim map: a field of plow's (`run`, `project`, `ref`, `refKind`, `execution`,
    /// `job`, `definitionCommit`, `startedBy`, `fork`) onto the token's claim.
    pub claims: BTreeMap<String, ClaimSource>,
    pub required: Vec<String>,
    /// Whether the issuer and its key set depend on the installation.
    pub installation_pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimSource {
    pub claim: String,
    /// What the claim holds: a stable id, or a path. A path never fills an id.
    pub holds: ClaimHolds,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimHolds {
    StableId,
    Path,
    SubjectFromPaths,
    Value,
}
