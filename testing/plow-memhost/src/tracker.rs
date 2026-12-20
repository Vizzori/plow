//! The in-memory host's tracker port. It maps a tracker account onto a code host actor only by
//! the company layer's mapping, by stable id, never by a name (PLOW-PORT-TRACKER).

use async_trait::async_trait;
use plow_ports::manifest::MarkupList;
use plow_ports::tracker::*;
use plow_ports::*;
use serde_json::json;

use crate::code_host::neutralize;
use crate::{IssueFact, MemHost};

impl MemHost {
    fn map_account(&self, account: &str) -> Option<ActorRef> {
        self.with(|s| {
            if !s.tracker_separate {
                return Some(MemHost::r(account));
            }
            match s.tracker_mapping.get(account) {
                Some(v) if v.len() == 1 => Some(MemHost::r(&v[0])),
                _ => None,
            }
        })
    }
}

#[async_trait]
impl TrackerPort for MemHost {
    fn markup_list(&self) -> Option<MarkupList> {
        self.with(|s| s.tracker_markup_list.clone())
    }
    fn sanitize(&self, text: &str) -> Option<String> {
        self.with(|s| s.tracker_markup_list.clone())
            .map(|l| neutralize(&l, text))
    }

    async fn read_issue_snapshot(&self, issue: &IssueRef) -> PortResult<IssueSnapshot> {
        self.record(
            "tracker",
            "readIssueSnapshot",
            json!({"issue": issue.render()}),
        );
        let fact = self.with(|s| {
            if s.outage.tracker {
                return Err(PortError::Unavailable("tracker down".into()));
            }
            s.issues
                .get(&issue.id)
                .cloned()
                .ok_or_else(|| PortError::Refused("no issue".into()))
        })?;
        use sha2::Digest;
        let hash = format!(
            "sha256:{}",
            crate::issuer::hex(&sha2::Sha256::digest(format!(
                "{}\n{}",
                fact.body,
                fact.attachments.join("\n")
            )))
        );
        Ok(IssueSnapshot {
            issue: issue.clone(),
            body: fact.body.clone(),
            attachments: fact.attachments.clone(),
            hash,
            changed_at: fact.changed_at.clone(),
            author: self.map_account(&fact.author_account),
        })
    }

    async fn read_start_signal(&self, issue: &IssueRef) -> PortResult<Option<StartSignal>> {
        self.record(
            "tracker",
            "readStartSignal",
            json!({"issue": issue.render()}),
        );
        let fact = self.with(|s| {
            if s.outage.tracker {
                return Err(PortError::Unavailable("tracker down".into()));
            }
            s.issues
                .get(&issue.id)
                .cloned()
                .ok_or_else(|| PortError::Refused("no issue".into()))
        })?;
        Ok(fact.start_account.as_ref().map(|a| StartSignal {
            actor: self.map_account(a),
            how: "marker".into(),
            at: fact.start_at.clone(),
        }))
    }

    async fn open_issue(
        &self,
        repository: &RepoRef,
        title: &str,
        body: &str,
    ) -> PortResult<IssueRef> {
        self.record(
            "tracker",
            "openIssue",
            json!({"repository": repository.render(), "title": title, "body": body}),
        );
        self.with(|s| {
            if s.outage.tracker {
                return Err(PortError::Unavailable("tracker down".into()));
            }
            let id = s.fresh_id("is");
            let bot = s.bot_account.clone();
            s.issues.insert(
                id.clone(),
                IssueFact {
                    id: id.clone(),
                    repo: repository.id.clone(),
                    body: body.into(),
                    attachments: vec![],
                    changed_at: None,
                    author_account: bot,
                    start_account: None,
                    start_at: String::new(),
                    open: true,
                    title: title.into(),
                },
            );
            Ok(MemHost::r(&id))
        })
    }
}
