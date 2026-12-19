//! Opaque references and the shared vocabulary of the ports.

use serde::{Deserialize, Serialize};

/// An opaque reference: the adapter that gave it and the host's stable id. Rendered as
/// `<adapter>:<id>`, such as `memory:4711` (openapi.yaml's repository ids).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HostRef {
    pub adapter: String,
    pub id: String,
}

impl HostRef {
    pub fn new(adapter: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            adapter: adapter.into(),
            id: id.into(),
        }
    }

    /// Parses `<adapter>:<id>`. The id may itself hold colons.
    pub fn parse(s: &str) -> Option<Self> {
        let (adapter, id) = s.split_once(':')?;
        if adapter.is_empty() || id.is_empty() {
            return None;
        }
        Some(Self::new(adapter, id))
    }

    pub fn render(&self) -> String {
        format!("{}:{}", self.adapter, self.id)
    }
}

pub type RepoRef = HostRef;
pub type NamespaceRef = HostRef;
pub type ActorRef = HostRef;
pub type CommentRef = HostRef;
pub type ThreadRef = HostRef;
pub type RunRef = HostRef;
pub type JobRef = HostRef;
pub type IssueRef = HostRef;
pub type CiProjectRef = HostRef;

/// A pull request: its repository's reference with the host's number in that repository.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PullRequestRef {
    pub repository: RepoRef,
    pub number: String,
}

pub type Sha = String;

/// An actor's kind, from the host's account type or the company layer's list, never a name.
/// Unknown is `Bot`; `Service` counts as a bot wherever a requirement excludes a bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    Person,
    Bot,
    Service,
}

/// One ladder of permission levels for every host (PLOW-PORT-CODE-HOST).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionLevel {
    None,
    Read,
    Triage,
    Write,
    Maintain,
    Admin,
}
