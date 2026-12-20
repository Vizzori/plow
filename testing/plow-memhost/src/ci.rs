//! The in-memory host's CI port.

use async_trait::async_trait;
use plow_ports::ci::*;
use plow_ports::manifest::{
    CapabilitiesManifest, ClaimHolds, ClaimSource, WorkloadIdentityProfile,
};
use plow_ports::*;
use plow_protocol::{Capability, RunProofKind};
use serde_json::json;
use sha2::Digest;
use std::collections::BTreeMap;

use crate::issuer::{hex, parse_signature_header, verify_run_signature};
use crate::{MemHost, RunFacts, ADAPTER, CLAIM_JOB};

fn down(what: &str) -> PortError {
    PortError::Unavailable(format!("the in-memory CI is down ({what})"))
}

impl MemHost {
    /// The workload identity profile the in-memory CI publishes.
    pub fn profile(&self) -> WorkloadIdentityProfile {
        if let Some(p) = self.with(|s| s.profile_override.clone()) {
            return p;
        }
        let c = |claim: &str, holds| ClaimSource {
            claim: claim.into(),
            holds,
        };
        let mut claims = BTreeMap::new();
        claims.insert("project".into(), c("project_id", ClaimHolds::StableId));
        claims.insert("run".into(), c("run_id", ClaimHolds::StableId));
        claims.insert("ref".into(), c("ref", ClaimHolds::Value));
        claims.insert("refKind".into(), c("ref_type", ClaimHolds::Value));
        claims.insert("execution".into(), c("run_attempt", ClaimHolds::Value));
        claims.insert("job".into(), c("job", ClaimHolds::Value));
        claims.insert(
            "definitionCommit".into(),
            c("workflow_sha", ClaimHolds::Value),
        );
        claims.insert("startedBy".into(), c("actor_id", ClaimHolds::StableId));
        claims.insert("fork".into(), c("fork", ClaimHolds::Value));
        WorkloadIdentityProfile {
            issuer: self.ci_issuer.iss.clone(),
            jwks_uri: "/issuers/ci/jwks.json".into(),
            audience: "plow".into(),
            algorithms: vec!["EdDSA".into()],
            claims,
            required: vec![
                "project".into(),
                "run".into(),
                "ref".into(),
                "refKind".into(),
                "fork".into(),
            ],
            installation_pinned: false,
        }
    }

    /// Mints a workload identity token of a job of the run `run`, as the in-memory CI signs it.
    pub fn job_token(
        &self,
        run: &RunFacts,
        job: &str,
        execution: u32,
        extra: serde_json::Value,
    ) -> String {
        let mut claims = json!({
            "aud": "plow",
            "exp": now() + 600,
            "project_id": run.project,
            "run_id": run.id,
            "ref": run.branch.clone().unwrap_or_default(),
            "ref_type": "branch",
            "run_attempt": execution,
            "job": job,
            "workflow_sha": run.commit,
            "fork": false,
        });
        if let (Some(o), Some(e)) = (claims.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                // The string "__absent__" removes the claim; null sets it to null.
                if v.as_str() == Some("__absent__") {
                    o.remove(k);
                } else {
                    o.insert(k.clone(), v.clone());
                }
            }
        }
        self.ci_issuer.sign(claims)
    }
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[async_trait]
impl CiPort for MemHost {
    fn manifest(&self) -> CapabilitiesManifest {
        self.with(|s| s.manifest_ci.clone())
    }
    fn workload_identity_profile(&self) -> Option<WorkloadIdentityProfile> {
        let signed = self.with(|s| s.manifest_ci.run_proof()) == RunProofKind::Signed;
        signed.then(|| self.profile())
    }
    fn hardening_checklist(&self) -> Option<Vec<(u8, String)>> {
        self.with(|s| s.hardening_checklist.clone())
    }
    fn idempotency_key_variable(&self) -> Option<String> {
        self.with(|s| s.idempotency_key_variable.clone())
    }

    async fn start_run(&self, request: &StartRequest) -> PortResult<StartAnswer> {
        self.record(
            "ci",
            "startRun",
            serde_json::to_value(request).unwrap_or_default(),
        );
        self.with(|s| {
            if s.outage.ci {
                return Err(down("startRun"));
            }
            let project = s
                .ci_projects
                .get(&request.project.id)
                .cloned()
                .ok_or_else(|| PortError::Refused("no such CI project".into()))?;
            if let Some((repo, branch, sha, files)) = s.move_branch_on_start.take() {
                let files: Vec<(&str, &str)> = files
                    .iter()
                    .map(|(a, b)| (a.as_str(), b.as_str()))
                    .collect();
                s.commit(&repo, &branch, &sha, &files);
            }
            let commit = s
                .repos
                .get(&project.repo)
                .and_then(|r| r.branches.get(&request.branch))
                .map(|b| b.head.clone())
                .unwrap_or_default();
            let id = s.fresh_id("run");
            s.runs.insert(
                id.clone(),
                RunFacts {
                    id: id.clone(),
                    project: project.id.clone(),
                    branch: Some(request.branch.clone()),
                    commit,
                    core_run: Some(request.run.clone()),
                    attempt_id: Some(request.attempt_id.clone()),
                    start_value: Some(request.start_value.clone()),
                    state: RunState::Queued,
                    executions: 1,
                    started_how: "api".into(),
                    started_by: Some(match request.launcher {
                        Launcher::Attempts => "launcher-attempts".into(),
                        Launcher::StepRuns => "launcher-steps".into(),
                    }),
                    by_hand: Some(false),
                    failure_reason: None,
                    timeout_seconds: Some(3600),
                    output: vec![],
                    artifacts: BTreeMap::new(),
                    failed_logs: String::new(),
                    definition_sources: vec![".memory-ci.yml".into()],
                },
            );
            if s.start_gives_no_reference {
                return Err(PortError::Unavailable("the CI gave no reference".into()));
            }
            if s.start_answers_queue_item {
                let q = s.fresh_id("q");
                s.queue_items.insert(q.clone(), Some(id));
                return Ok(StartAnswer::Queued { queue_item: q });
            }
            Ok(StartAnswer::Started {
                run: MemHost::r(&id),
            })
        })
    }

    async fn resolve_queue_item(&self, queue_item: &str) -> PortResult<Option<RunRef>> {
        self.record("ci", "resolveQueueItem", json!({"queueItem": queue_item}));
        self.with(|s| {
            if s.outage.ci {
                return Err(down("resolveQueueItem"));
            }
            Ok(s.queue_items
                .get(queue_item)
                .cloned()
                .flatten()
                .map(|r| MemHost::r(&r)))
        })
    }

    async fn prove_run(&self, expected: &RunRef, proof: &RunProof) -> PortResult<ProveOutcome> {
        self.record("ci", "proveRun", json!({"expected": expected.render(), "kind": match proof { RunProof::Token{..} => "token", RunProof::Signature{..} => "signature" }}));
        let kind = self.with(|s| s.manifest_ci.run_proof());
        if self.with(|s| s.outage.ci) {
            return Err(down("proveRun"));
        }
        let Some(run) = self.with(|s| s.runs.get(&expected.id).cloned()) else {
            return Ok(ProveOutcome::NotThisRun {
                reason: "the core started no such run".into(),
            });
        };
        match proof {
            RunProof::Token { token } => {
                if kind != RunProofKind::Signed {
                    return Ok(ProveOutcome::Invalid {
                        reason: "this CI signs no token".into(),
                    });
                }
                let Some(claims) = self.ci_issuer.verify(token, "plow") else {
                    return Ok(ProveOutcome::Invalid {
                        reason: "the token does not verify".into(),
                    });
                };
                let run_id = claims.get("run_id").and_then(|v| v.as_str()).unwrap_or("");
                let job = claims.get("job").and_then(|v| v.as_str()).unwrap_or("");
                let execution = claims
                    .get("run_attempt")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32;
                if run_id != run.id {
                    return Ok(ProveOutcome::NotThisRun {
                        reason: "the token names another run".into(),
                    });
                }
                if job != CLAIM_JOB {
                    return Ok(ProveOutcome::NotThisRun {
                        reason: format!("the token names the job {job}"),
                    });
                }
                if execution != 1 || run.executions > 1 {
                    return Ok(ProveOutcome::NotThisRun {
                        reason: "the run was executed again".into(),
                    });
                }
                Ok(ProveOutcome::Proven(ProvenRun {
                    run: expected.clone(),
                    kind: RunProofKind::Signed,
                    execution: 1,
                    job: MemHost::r(CLAIM_JOB),
                    definition_commit: run.commit.clone(),
                    accepted_key: None,
                }))
            }
            RunProof::Signature {
                header,
                method,
                path,
                body_sha256_hex,
                step_ticket,
            } => {
                if kind != RunProofKind::ReadBack {
                    return Ok(ProveOutcome::Invalid {
                        reason: "no key is taken in place of the token".into(),
                    });
                }
                let Some((time, nonce, sig)) = parse_signature_header(header) else {
                    return Ok(ProveOutcome::Invalid {
                        reason: "malformed signature".into(),
                    });
                };
                let prefix = format!(
                    "{} {} ",
                    plow_protocol::read_back::KEY_LINE_PREFIX,
                    run.start_value.clone().unwrap_or_default()
                );
                let keys: Vec<String> = run
                    .output
                    .iter()
                    .filter_map(|l| l.strip_prefix(&prefix).map(str::to_string))
                    .collect();
                let Some(first) = keys.first() else {
                    return Ok(ProveOutcome::NotYetVisible);
                };
                let input = plow_protocol::read_back::signing_input(
                    method,
                    path,
                    body_sha256_hex,
                    step_ticket.as_deref(),
                    time,
                    &nonce,
                );
                let later_accepted = self.with(|s| s.faults.accept_later_key)
                    && keys
                        .iter()
                        .skip(1)
                        .any(|k| verify_run_signature(k, &input, &sig));
                if !later_accepted && !verify_run_signature(first, &input, &sig) {
                    if keys
                        .iter()
                        .skip(1)
                        .any(|k| verify_run_signature(k, &input, &sig))
                    {
                        return Ok(ProveOutcome::NotThisRun {
                            reason: "signed by a key published after the first".into(),
                        });
                    }
                    return Ok(ProveOutcome::Invalid {
                        reason: "the signature does not verify".into(),
                    });
                }
                let fresh = self.with(|s| s.seen_nonces.insert(format!("{}:{nonce}", run.id)));
                if !fresh {
                    return Ok(ProveOutcome::Invalid {
                        reason: "the signature's id was seen before".into(),
                    });
                }
                if run.executions > 1 {
                    return Ok(ProveOutcome::NotThisRun {
                        reason: "the run was executed again".into(),
                    });
                }
                Ok(ProveOutcome::Proven(ProvenRun {
                    run: expected.clone(),
                    kind: RunProofKind::ReadBack,
                    execution: 1,
                    job: MemHost::r(CLAIM_JOB),
                    definition_commit: run.commit.clone(),
                    accepted_key: Some(first.clone()),
                }))
            }
        }
    }

    async fn rerun(&self, project: &CiProjectRef, task_id: &str) -> PortResult<RunRef> {
        self.record(
            "ci",
            "rerun",
            json!({"project": project.render(), "taskId": task_id}),
        );
        self.with(|s| {
            if s.outage.ci {
                return Err(down("rerun"));
            }
            let p = s
                .ci_projects
                .get(&project.id)
                .cloned()
                .ok_or_else(|| PortError::Refused("no project".into()))?;
            let (branch, commit) = s
                .repos
                .get(&p.repo)
                .and_then(|r| {
                    r.branches
                        .get(&r.default_branch)
                        .map(|b| (r.default_branch.clone(), b.head.clone()))
                })
                .unwrap_or_default();
            let id = s.fresh_id("run");
            s.runs.insert(
                id.clone(),
                RunFacts {
                    id: id.clone(),
                    project: p.id,
                    branch: Some(branch),
                    commit,
                    core_run: None,
                    attempt_id: None,
                    start_value: None,
                    state: RunState::Queued,
                    executions: 1,
                    started_how: "trigger".into(),
                    started_by: Some("trigger-identity".into()),
                    by_hand: Some(false),
                    failure_reason: None,
                    timeout_seconds: Some(3600),
                    output: vec![format!("PLOW_TASK_ID={task_id}")],
                    artifacts: BTreeMap::new(),
                    failed_logs: String::new(),
                    definition_sources: vec![".memory-ci.yml".into()],
                },
            );
            Ok(MemHost::r(&id))
        })
    }

    async fn read_run(&self, run: &RunRef) -> PortResult<RunInfo> {
        self.record("ci", "readRun", json!({"run": run.render()}));
        self.with(|s| {
            if s.outage.ci {
                return Err(down("readRun"));
            }
            let r = s
                .runs
                .get(&run.id)
                .ok_or_else(|| PortError::Refused("no run".into()))?;
            Ok(RunInfo {
                run: run.clone(),
                project: MemHost::r(&r.project),
                state: r.state,
                first_execution_only: r.executions == 1,
                commit: r.commit.clone(),
                branch: r.branch.clone(),
                definition_sources: r.definition_sources.clone(),
                started_by: StartedBy {
                    actor: r.started_by.as_ref().map(|a| MemHost::r(a)),
                    how: r.started_how.clone(),
                    by_hand: r.by_hand,
                },
                failure_reason: r
                    .failure_reason
                    .clone()
                    .or_else(|| matches!(r.state, RunState::Failed).then(|| "unknown".to_string())),
                timeout_seconds: r.timeout_seconds,
            })
        })
    }

    async fn fetch_artifact(&self, run: &RunRef, name: &str) -> PortResult<Artifact> {
        self.record(
            "ci",
            "fetchArtifact",
            json!({"run": run.render(), "name": name}),
        );
        self.with(|s| {
            if s.outage.ci {
                return Err(down("fetchArtifact"));
            }
            if !s.manifest_ci.has(Capability::RunArtifact) {
                return Err(PortError::Unsupported("run_artifact".into()));
            }
            let r = s
                .runs
                .get(&run.id)
                .ok_or_else(|| PortError::Refused("no run".into()))?;
            if r.core_run.is_none() {
                return Err(PortError::Refused("the core did not start this run".into()));
            }
            let entries = r.artifacts.get(name).cloned().unwrap_or_default();
            if entries.len() != 1 {
                return Err(PortError::Refused(format!(
                    "{} artifacts named {name}",
                    entries.len()
                )));
            }
            let a = &entries[0];
            if a.execution != 1 {
                return Err(PortError::Refused("not from the first execution".into()));
            }
            let digest = format!("sha256:{}", hex(&sha2::Sha256::digest(&a.bytes)));
            if let Some(d) = &a.recorded_digest {
                if d != &digest {
                    return Err(PortError::Refused(
                        "the bytes do not match the recorded digest".into(),
                    ));
                }
            }
            Ok(Artifact {
                bytes: a.bytes.clone(),
                digest,
            })
        })
    }

    async fn fetch_failed_logs(&self, run: &RunRef) -> PortResult<String> {
        self.record("ci", "fetchFailedLogs", json!({"run": run.render()}));
        self.with(|s| {
            if s.outage.ci {
                return Err(down("fetchFailedLogs"));
            }
            let r = s
                .runs
                .get(&run.id)
                .ok_or_else(|| PortError::Refused("no run".into()))?;
            // The host masks the values of the project's variables and secrets in its logs.
            let mut logs = r.failed_logs.clone();
            if let Some(p) = s.ci_projects.get(&r.project) {
                for v in p.variables.values().filter(|v| !v.is_empty()) {
                    logs = logs.replace(v.as_str(), "***");
                }
            }
            Ok(logs)
        })
    }

    async fn protected_paths(&self, repository: &RepoRef) -> PortResult<ProtectedCiPaths> {
        self.record(
            "ci",
            "protectedPaths",
            json!({"repository": repository.render()}),
        );
        self.with(|s| {
            if s.outage.ci {
                return Err(down("protectedPaths"));
            }
            let p = s.ci_projects.values().find(|p| p.repo == repository.id);
            Ok(match p {
                Some(p) => ProtectedCiPaths {
                    paths: p.protected_paths.clone(),
                    outside_sources: vec![],
                    complete: p.protected_paths_complete,
                },
                None => ProtectedCiPaths {
                    paths: vec![],
                    outside_sources: vec![],
                    complete: false,
                },
            })
        })
    }

    async fn verify_hardening(
        &self,
        project: &CiProjectRef,
        kind: HardenedRepositoryKind,
        definition_commit: &Sha,
    ) -> PortResult<HardeningReport> {
        self.record(
            "ci",
            "verifyHardening",
            json!({"project": project.render(), "kind": kind, "commit": definition_commit}),
        );
        self.with(|s| {
            if s.outage.ci {
                return Err(down("verifyHardening"));
            }
            let mut failed = Vec::new();
            if s.hardening_checklist.is_none() {
                for item in 1..=9 {
                    failed.push(HardeningFailure {
                        item,
                        detail: "no hardening checklist is published".into(),
                    });
                }
                return Ok(HardeningReport {
                    passed: false,
                    failed,
                });
            }
            let Some(p) = s.ci_projects.get(&project.id) else {
                return Err(PortError::Refused("no project".into()));
            };
            for (item, detail) in &p.hardening_failing {
                failed.push(HardeningFailure {
                    item: *item,
                    detail: detail.clone(),
                });
            }
            for (item, detail) in p
                .hardening_failing_at
                .get(definition_commit)
                .into_iter()
                .flatten()
            {
                failed.push(HardeningFailure {
                    item: *item,
                    detail: detail.clone(),
                });
            }
            for item in p
                .hardening_unreadable
                .iter()
                .filter(|_| !s.faults.pass_unreadable_hardening)
            {
                failed.push(HardeningFailure {
                    item: *item,
                    detail: "the setting cannot be read".into(),
                });
            }
            failed.sort_by_key(|f| f.item);
            Ok(HardeningReport {
                passed: failed.is_empty(),
                failed,
            })
        })
    }
}

/// A reference of this adapter, for convenience in tests.
pub fn run_ref(id: &str) -> RunRef {
    HostRef::new(ADAPTER, id)
}
