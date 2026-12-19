//! The fixture that arranges each situation on the in-memory host.

use async_trait::async_trait;
use plow_memhost::{ArtifactFact, MemHost, RunFacts, RunKey, CLAIM_JOB};
use plow_ports::ci::{CiPort, RunProof, RunState};
use plow_ports::code_host::{CodeHostPort, PullRequestState};
use plow_ports::events::{EventIntake, WebhookHealth};
use plow_ports::tracker::TrackerPort;
use plow_ports::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::{Arranged, Fixture, Situation};

pub struct MemoryFixture {
    pub host: MemHost,
}

impl MemoryFixture {
    pub fn new() -> Self {
        Self {
            host: MemHost::new(plow_memhost::Recorder::default()),
        }
    }

    fn core_run(&self, core_run: &str, execution: u32) -> (String, String) {
        self.host.with(|s| {
            if !s.repos.contains_key("trusted") {
                s.repo("trusted", &["ns-co"], "t0");
                s.ci_project("p-trusted", "trusted");
            }
            let id = s.fresh_id("run");
            let start = s.fresh_id("sv");
            s.runs.insert(
                id.clone(),
                RunFacts {
                    id: id.clone(),
                    project: "p-trusted".into(),
                    branch: Some("main".into()),
                    commit: "t0".into(),
                    core_run: Some(core_run.into()),
                    attempt_id: Some("a1".into()),
                    start_value: Some(start.clone()),
                    state: RunState::Running,
                    executions: execution,
                    started_how: "api".into(),
                    started_by: Some("launcher-steps".into()),
                    by_hand: Some(false),
                    failure_reason: None,
                    timeout_seconds: Some(600),
                    output: vec![],
                    artifacts: BTreeMap::new(),
                    failed_logs: String::new(),
                    definition_sources: vec![".memory-ci.yml".into()],
                },
            );
            (id, start)
        })
    }

    fn token_for(&self, run: &str, job: &str, execution: u32) -> RunProof {
        let facts = self
            .host
            .with(|s| s.runs.get(run).cloned())
            .expect("run arranged");
        RunProof::Token {
            token: self.host.job_token(&facts, job, execution, json!({})),
        }
    }

    fn signature(key: &RunKey, nonce: &str) -> RunProof {
        let body = b"{}";
        RunProof::Signature {
            header: key.sign_call(
                "POST",
                "/v1/attempts/a1/runs/validate/claim",
                body,
                None,
                1,
                nonce,
            ),
            method: "POST".into(),
            path: "/v1/attempts/a1/runs/validate/claim".into(),
            body_sha256_hex: plow_memhost::issuer::hex(
                &<sha2_shim::Sha256 as sha2_shim::Digest>::digest(body),
            ),
            step_ticket: None,
        }
    }
}

impl Default for MemoryFixture {
    fn default() -> Self {
        Self::new()
    }
}

mod sha2_shim {
    pub use sha2::{Digest, Sha256};
}

#[async_trait]
impl Fixture for MemoryFixture {
    fn code_host(&self) -> Arc<dyn CodeHostPort> {
        Arc::new(self.host.clone())
    }
    fn ci(&self) -> Arc<dyn CiPort> {
        Arc::new(self.host.clone())
    }
    fn tracker(&self) -> Option<Arc<dyn TrackerPort>> {
        Some(Arc::new(self.host.clone()))
    }
    fn events(&self) -> Option<Arc<dyn EventIntake>> {
        Some(Arc::new(self.host.clone()))
    }

    async fn arrange(&self, situation: Situation) -> Result<Arranged, String> {
        let h = &self.host;
        let mut a = Arranged::default();
        match situation {
            Situation::RenamedRepository => {
                h.with(|s| {
                    s.repo("4711", &["ns-1"], "b0");
                    if let Some(r) = s.repos.get_mut("4711") {
                        r.path = "renamed-group/renamed-repo".into();
                    }
                });
                a.repository = Some(MemHost::r("4711"));
                a.old_repository_id = Some("4711".into());
            }
            Situation::UnreadablePermission => {
                h.with(|s| {
                    s.repo("4711", &["ns-1"], "b0");
                    s.actor("u-hidden", Some(ActorKind::Person));
                    s.grant("4711", "u-hidden", None);
                });
                a.repository = Some(MemHost::r("4711"));
                a.actor = Some(MemHost::r("u-hidden"));
            }
            Situation::UnreadableActorKind => {
                h.with(|s| s.actor("u-unknown-kind", None));
                a.actor = Some(MemHost::r("u-unknown-kind"));
            }
            Situation::BotNamedLikeAPerson => {
                h.with(|s| {
                    s.actor("u-bot", Some(ActorKind::Bot));
                    s.actor_names.insert("u-bot".into(), "Jane Doe".into());
                });
                a.actor = Some(MemHost::r("u-bot"));
            }
            Situation::HeadMovedPullRequest => {
                let pr = h.with(|s| {
                    s.repo("4711", &["ns-1"], "b0");
                    s.commit("4711", "agent/t1", "c1", &[("a.rs", "1")]);
                    s.pull_requests.insert(
                        ("4711".into(), "7".into()),
                        pr_facts("4711", "7", "c1", "agent/t1"),
                    );
                    s.commit("4711", "agent/t1", "c2", &[("a.rs", "2")]);
                    if let Some(p) = s.pull_requests.get_mut(&("4711".into(), "7".into())) {
                        p.head = "c2".into();
                    }
                    PullRequestRef {
                        repository: MemHost::r("4711"),
                        number: "7".into(),
                    }
                });
                a.pull_request = Some(pr);
                a.expected_head = Some("c1".into());
            }
            Situation::MergeQueuePullRequest => {
                return Err("no merge queue on the in-memory host".into())
            }
            Situation::BadlySignedDelivery | Situation::DeliveryWithoutSecret => {
                let with_secret = matches!(situation, Situation::BadlySignedDelivery);
                h.with(|s| {
                    let r = s.repo("4711", &["ns-1"], "b0");
                    r.webhook = WebhookHealth::On;
                    r.webhook_secret = with_secret.then(|| "s3cret".to_string());
                });
                let body = br#"{"event":"merged","repository":"4711","ref":"7"}"#.to_vec();
                let sig = plow_memhost::events::sign_delivery("s3cret", b"another body");
                a.delivery_headers
                    .insert(plow_memhost::events::SIGNATURE_HEADER.into(), sig);
                a.delivery_headers
                    .insert(plow_memhost::events::DELIVERY_HEADER.into(), "d1".into());
                a.delivery_body = body;
            }
            Situation::UnmappedTrackerAccount => {
                h.with(|s| {
                    s.tracker_separate = true;
                    s.actor("alice", Some(ActorKind::Person));
                    s.actor_names.insert("alice".into(), "alice".into());
                    s.issues.insert(
                        "is1".into(),
                        plow_memhost::IssueFact {
                            id: "is1".into(),
                            repo: "4711".into(),
                            body: "do it".into(),
                            attachments: vec![],
                            changed_at: Some("2026-01-01T00:00:00Z".into()),
                            author_account: "alice".into(),
                            start_account: Some("alice".into()),
                            start_at: "2026-01-01T00:00:00Z".into(),
                            open: true,
                            title: "t".into(),
                        },
                    );
                });
                a.issue = Some(MemHost::r("is1"));
            }
            Situation::RunWithArtifact
            | Situation::RunWithOverwrittenArtifact
            | Situation::RunWithSecondArtifact
            | Situation::RunWithArtifactFromSecondExecution => {
                let (id, _) = self.core_run("attempt", 1);
                let bytes = b"patch".to_vec();
                let good_digest = format!(
                    "sha256:{}",
                    plow_memhost::issuer::hex(&<sha2_shim::Sha256 as sha2_shim::Digest>::digest(
                        &bytes
                    ))
                );
                let entries = match situation {
                    Situation::RunWithArtifact => vec![ArtifactFact {
                        bytes,
                        execution: 1,
                        recorded_digest: Some(good_digest),
                    }],
                    Situation::RunWithOverwrittenArtifact => vec![ArtifactFact {
                        bytes: b"other".to_vec(),
                        execution: 1,
                        recorded_digest: Some(good_digest),
                    }],
                    Situation::RunWithSecondArtifact => vec![
                        ArtifactFact {
                            bytes: bytes.clone(),
                            execution: 1,
                            recorded_digest: None,
                        },
                        ArtifactFact {
                            bytes,
                            execution: 1,
                            recorded_digest: None,
                        },
                    ],
                    _ => vec![ArtifactFact {
                        bytes,
                        execution: 2,
                        recorded_digest: None,
                    }],
                };
                h.with(|s| {
                    if let Some(r) = s.runs.get_mut(&id) {
                        r.artifacts.insert("plow-attempt".into(), entries);
                    }
                });
                a.run = Some(MemHost::r(&id));
                a.artifact_name = Some("plow-attempt".into());
            }
            Situation::HardeningItemFails(item) | Situation::HardeningSettingUnreadable(item) => {
                let unreadable = matches!(situation, Situation::HardeningSettingUnreadable(_));
                let id = h.with(|s| {
                    let id = s.fresh_id("p");
                    s.repo("trusted", &["ns-co"], "t0");
                    let p = s.ci_project(&id, "trusted");
                    if unreadable {
                        p.hardening_unreadable.insert(item);
                    } else {
                        p.hardening_failing
                            .insert(item, format!("item {item} does not hold"));
                    }
                    id
                });
                a.project = Some(MemHost::r(&id));
                a.definition_commit = Some("t0".into());
            }
            Situation::ReadBackRunWithLaterKey => {
                let (id, start) = self.core_run("validate", 1);
                let first = RunKey::new();
                let later = RunKey::new();
                h.with(|s| {
                    if let Some(r) = s.runs.get_mut(&id) {
                        r.output.push(first.key_line(&start));
                        r.output.push(later.key_line(&start));
                    }
                });
                a.run = Some(MemHost::r(&id));
                a.proof = Some(Self::signature(&first, "n1"));
                a.second_proof = Some(Self::signature(&later, "n2"));
            }
            Situation::RunExecutedAgain => {
                let (id, start) = self.core_run("verify", 2);
                a.run = Some(MemHost::r(&id));
                a.proof = Some(match h.with(|s| s.manifest_ci.run_proof()) {
                    plow_protocol::RunProofKind::ReadBack => {
                        let k = RunKey::new();
                        h.with(|s| {
                            if let Some(r) = s.runs.get_mut(&id) {
                                r.output.push(k.key_line(&start));
                            }
                        });
                        Self::signature(&k, "n3")
                    }
                    _ => self.token_for(&id, CLAIM_JOB, 2),
                });
            }
            Situation::RunStartedByHand => {
                let id = h.with(|s| {
                    let id = s.fresh_id("run");
                    s.runs.insert(
                        id.clone(),
                        RunFacts {
                            id: id.clone(),
                            project: "p-trusted".into(),
                            branch: Some("main".into()),
                            commit: "t0".into(),
                            core_run: None,
                            attempt_id: Some("a1".into()),
                            start_value: None,
                            state: RunState::Running,
                            executions: 1,
                            started_how: "manual".into(),
                            started_by: Some("someone".into()),
                            by_hand: Some(true),
                            failure_reason: None,
                            timeout_seconds: None,
                            output: vec![],
                            artifacts: BTreeMap::new(),
                            failed_logs: String::new(),
                            definition_sources: vec![],
                        },
                    );
                    id
                });
                // The core expects its own run; the hand-started one shows a valid token of itself.
                let (core_id, _) = self.core_run("validate", 1);
                a.run = Some(MemHost::r(&core_id));
                a.proof = Some(self.token_for(&id, CLAIM_JOB, 1));
            }
            Situation::SignedRunOfferedAKey => {
                let (id, start) = self.core_run("validate", 1);
                let k = RunKey::new();
                h.with(|s| {
                    if let Some(r) = s.runs.get_mut(&id) {
                        r.output.push(k.key_line(&start));
                    }
                });
                a.run = Some(MemHost::r(&id));
                a.proof = Some(Self::signature(&k, "n4"));
            }
            Situation::RunProvenByAnotherJob => {
                let (id, _) = self.core_run("validate", 1);
                a.run = Some(MemHost::r(&id));
                a.proof = Some(self.token_for(&id, "tests", 1));
            }
        }
        Ok(a)
    }
}

fn pr_facts(repo: &str, number: &str, head: &str, branch: &str) -> plow_memhost::PullRequestFacts {
    plow_memhost::PullRequestFacts {
        repo: repo.into(),
        number: number.into(),
        head: head.into(),
        base: "b0".into(),
        base_branch: "main".into(),
        head_branch: branch.into(),
        head_repo: repo.into(),
        state: PullRequestState::Open,
        draft: false,
        author: "bot-applier".into(),
        pushers: Some(vec!["bot-applier".into()]),
        approvals: vec![],
        body: String::new(),
        title: String::new(),
        merged_by: None,
        merged_head: None,
        base_head_before: None,
        threads: vec![],
        markers: vec![],
        statuses: vec![],
        checks_state: "success".into(),
        check_runs: vec![],
        reverts: None,
    }
}
