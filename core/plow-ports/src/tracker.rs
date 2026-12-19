//! The tracker port (PLOW-PORT-TRACKER).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::manifest::MarkupList;
use crate::{ActorRef, IssueRef, PortResult, RepoRef};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueSnapshot {
    pub issue: IssueRef,
    pub body: String,
    pub attachments: Vec<String>,
    pub hash: String,
    /// When the body or an attachment last changed; `None` when the tracker cannot tell.
    pub changed_at: Option<String>,
    /// The author as a code host actor; `None` when the tracker account maps to none.
    pub author: Option<ActorRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartSignal {
    /// Who started the task, as a code host actor; `None` when the account maps to none.
    pub actor: Option<ActorRef>,
    pub how: String,
    pub at: String,
}

#[async_trait]
pub trait TrackerPort: Send + Sync {
    fn markup_list(&self) -> Option<MarkupList>;
    fn sanitize(&self, text: &str) -> Option<String>;
    async fn read_issue_snapshot(&self, issue: &IssueRef) -> PortResult<IssueSnapshot>;
    async fn read_start_signal(&self, issue: &IssueRef) -> PortResult<Option<StartSignal>>;
    async fn open_issue(
        &self,
        repository: &RepoRef,
        title: &str,
        body: &str,
    ) -> PortResult<IssueRef>;
}
