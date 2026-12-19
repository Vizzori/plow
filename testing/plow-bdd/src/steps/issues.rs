//! Helpers for tasks taken from an issue, comments that carry `/plow` commands, and the files an
//! attempt's inputs name. Shared by batch 2 onwards.

use plow_ports::code_host::CommentKind;
use serde_json::{json, Value};

use crate::api::{Caller, Response};
use crate::family::{self, ids};
use crate::PlowWorld;

impl PlowWorld {
    /// The intake body for an issue of the in-memory tracker.
    pub fn issue_intake_body(&self, issue: &str) -> Value {
        let sha = self
            .vars
            .get("base")
            .cloned()
            .unwrap_or_else(|| ids::BASE.into());
        json!({
            "source": "issue",
            "change": format!("memory:{issue}"),
            "repository": format!("memory:{}", ids::REPO),
            "sha": sha,
        })
    }

    /// A task taken from a fresh issue that `starter` marked, at a new base with `profile`.
    pub async fn issue_task(&mut self, profile: &str, starter: &str) -> Response {
        let sha = self.host.with(|s| s.fresh_id("b"));
        self.host.with(|s| {
            s.commit(
                ids::REPO,
                "main",
                &sha,
                &[(".plow/profiles/default.yaml", profile)],
            )
        });
        self.vars.insert("base".into(), sha);
        let issue = self.host.with(|s| s.fresh_id("is"));
        self.issue(&issue, Some(starter));
        self.vars.insert("issue".into(), issue.clone());
        let body = self.issue_intake_body(&issue);
        let caller = self.team_ci(json!({}));
        let r = self.intake(body, caller).await;
        assert_eq!(
            r.status,
            201,
            "the arrangement needs a task from the issue; {}",
            r.describe()
        );
        self.vars.insert("task".into(), r.str_field("/id"));
        r
    }

    /// A task from an issue that waits for a person because its budget is spent: the task's
    /// budget is 0, so its first createAttempt is refused for the budget (PLOW-BUDGETS).
    pub async fn waiting_issue_task(&mut self) {
        self.issue_task(&family::profile_with(0, 4, 0, ""), ids::REQUESTER)
            .await;
        let r = self.create_attempt("code", &["1"], json!({})).await;
        assert_eq!(
            r.status,
            422,
            "the arrangement needs a task that waits for money; {}",
            r.describe()
        );
        let t = self.get_task().await;
        assert_eq!(
            t.field("/state"),
            Some(&json!("waiting_for_person")),
            "the arrangement needs a waiting task; {}",
            t.describe()
        );
    }

    /// A comment on the task's issue, which the code host serves as the tracker.
    pub fn comment_on_issue(&self, author: &str, body: &str) -> String {
        let issue = self.var("issue");
        self.host.with(|s| {
            let id = s.fresh_id("cm");
            let seq = s.next_id;
            s.comments.insert(
                id.clone(),
                plow_memhost::CommentFact {
                    id: id.clone(),
                    repo: ids::REPO.into(),
                    on: format!("issue:{issue}"),
                    author: author.into(),
                    body: body.into(),
                    kind: CommentKind::Issue,
                    edited: false,
                    seq,
                },
            );
            id
        })
    }

    /// A comment on the task's pull request.
    pub fn comment_on_pull_request(&self, author: &str, body: &str, kind: CommentKind) -> String {
        let number = self.var("pull-request");
        self.host.with(|s| {
            let id = s.fresh_id("cm");
            let seq = s.next_id;
            s.comments.insert(
                id.clone(),
                plow_memhost::CommentFact {
                    id: id.clone(),
                    repo: ids::REPO.into(),
                    on: format!("pr:{number}"),
                    author: author.into(),
                    body: body.into(),
                    kind,
                    edited: false,
                    seq,
                },
            );
            id
        })
    }

    /// The driver hands the core a comment through postCommand; the core reads it from the host.
    pub async fn post_comment_command(&mut self, comment: &str) -> Response {
        let task = self.var("task");
        let caller = self.team_ci(json!({}));
        self.call(
            "POST",
            &format!("/v1/tasks/{task}/commands"),
            Some(json!({ "repository": format!("memory:{}", ids::REPO), "comment": format!("memory:{comment}") })),
            caller,
        )
        .await
    }

    /// Downloads a file an answer names (`FileRef.href`), from the inputs server, with the
    /// attempt ticket, and checks its digest.
    pub async fn download_input(&mut self, file_ref: &Value, ticket: &str) -> String {
        let href = file_ref
            .get("href")
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("the file has no href: {file_ref}"));
        let base = self.inputs_url().await.unwrap_or_else(|e| panic!("{e:#}"));
        let url = if href.starts_with("http") {
            href.to_string()
        } else {
            format!("{base}{href}")
        };
        let resp = self
            .http
            .get(&url)
            .bearer_auth(ticket)
            .send()
            .await
            .unwrap_or_else(|e| panic!("downloading {url}: {e}"));
        assert_eq!(resp.status().as_u16(), 200, "downloading {url}");
        let bytes = resp.bytes().await.unwrap_or_default();
        if let Some(d) = file_ref.get("digest").and_then(Value::as_str) {
            let mine = format!("sha256:{}", crate::drive::sha256_hex(&bytes));
            assert!(
                d == mine || d == mine.trim_start_matches("sha256:"),
                "the file's bytes do not match its digest {d}"
            );
        }
        String::from_utf8_lossy(&bytes).to_string()
    }

    /// Every file the attempt's inputs name, downloaded, by field.
    pub async fn download_all_inputs(
        &mut self,
        inputs: &Value,
        ticket: &str,
    ) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for f in ["bundle", "brief", "plan", "ciLogs", "sourceSnapshot"] {
            if let Some(r) = inputs.get(f) {
                let text = self.download_input(r, ticket).await;
                out.push((f.to_string(), text));
            }
        }
        out
    }

    /// An attempt's run claims its ticket and its VM fetches its inputs; gives the answer.
    pub async fn receive_inputs(&mut self, attempt: &str) -> (Response, String) {
        let ticket = self.claim_attempt_ticket(attempt).await;
        let r = self
            .call_inputs(attempt, Caller::Ticket(ticket.clone()))
            .await;
        (r, ticket)
    }
}
