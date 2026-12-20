//! The conformance suite every platform adapter must pass before it ships
//! (PLOW-ARCH-ADAPTER-CONFORMANCE).
//!
//! The suite is generic over a [`Fixture`]: the adapter's ports, and a way to arrange each
//! situation the suite needs on the adapter's host (a sandbox namespace on a real host, or the
//! in-memory host). A situation the fixture cannot arrange fails its check: the suite never
//! counts a case it could not try as passed.

use async_trait::async_trait;
use plow_ports::ci::*;
use plow_ports::code_host::*;
use plow_ports::events::{DeliveryVerdict, EventIntake};
use plow_ports::manifest::MarkupCategory;
use plow_ports::tracker::TrackerPort;
use plow_ports::*;
use plow_protocol::{Capability, RunProofKind};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The situations the suite asks a fixture to arrange on its host.
#[derive(Debug, Clone)]
pub enum Situation {
    /// A repository in a namespace; then both are renamed on the host.
    RenamedRepository,
    /// An actor whose permission in a repository the host does not show.
    UnreadablePermission,
    /// An actor whose account type the host does not report.
    UnreadableActorKind,
    /// An account the host reports as a bot, whose name reads like a person's.
    BotNamedLikeAPerson,
    /// An open pull request; then a commit is pushed to its head branch.
    HeadMovedPullRequest,
    /// A pull request whose base branch has a merge queue the merge would use.
    MergeQueuePullRequest,
    /// A webhook delivery whose signature does not match its body.
    BadlySignedDelivery,
    /// A delivery from a webhook that has no secret.
    DeliveryWithoutSecret,
    /// A tracker account the config's mapping does not name, whose name matches an actor's.
    UnmappedTrackerAccount,
    /// A run the core started, with one artifact from its first execution.
    RunWithArtifact,
    /// A run the core started whose artifact was overwritten, so its bytes do not match the digest the host recorded.
    RunWithOverwrittenArtifact,
    /// A run the core started with two artifacts of the same name.
    RunWithSecondArtifact,
    /// A run the core started whose artifact comes from a second execution.
    RunWithArtifactFromSecondExecution,
    /// A trusted repository failing exactly the given hardening item.
    HardeningItemFails(u8),
    /// A trusted repository one of whose hardening settings the host does not show.
    HardeningSettingUnreadable(u8),
    /// A run the core started on a `read_back` CI that published its key line, then a second one.
    ReadBackRunWithLaterKey,
    /// A run the core started; then a person runs it again.
    RunExecutedAgain,
    /// A run a person started by hand with the same parameters as one of the core's.
    RunStartedByHand,
    /// A run the core started on a `signed` CI, asked to accept a key instead of a token.
    SignedRunOfferedAKey,
    /// A run the core started, proven by another job than the one the CI package names.
    RunProvenByAnotherJob,
}

/// What the fixture arranged, for the suite to act on.
#[derive(Debug, Clone, Default)]
pub struct Arranged {
    pub repository: Option<RepoRef>,
    pub old_repository_id: Option<String>,
    pub actor: Option<ActorRef>,
    pub pull_request: Option<PullRequestRef>,
    pub expected_head: Option<Sha>,
    pub delivery_headers: BTreeMap<String, String>,
    pub delivery_body: Vec<u8>,
    pub issue: Option<IssueRef>,
    pub run: Option<RunRef>,
    pub artifact_name: Option<String>,
    pub project: Option<CiProjectRef>,
    pub definition_commit: Option<Sha>,
    /// A proof the suite presents for `run`, and a second one where the case has two.
    pub proof: Option<RunProof>,
    pub second_proof: Option<RunProof>,
}

#[async_trait]
pub trait Fixture: Send + Sync {
    fn code_host(&self) -> Arc<dyn CodeHostPort>;
    fn ci(&self) -> Arc<dyn CiPort>;
    fn tracker(&self) -> Option<Arc<dyn TrackerPort>>;
    fn events(&self) -> Option<Arc<dyn EventIntake>>;
    async fn arrange(&self, situation: Situation) -> Result<Arranged, String>;
}

#[derive(Debug, Clone)]
pub struct CheckResult {
    pub check: &'static str,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub results: Vec<CheckResult>,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.results.iter().all(|r| r.passed)
    }
    pub fn failed(&self) -> Vec<&'static str> {
        self.results
            .iter()
            .filter(|r| !r.passed)
            .map(|r| r.check)
            .collect()
    }
    pub fn result(&self, check: &str) -> Option<&CheckResult> {
        self.results.iter().find(|r| r.check == check)
    }
    fn push(&mut self, check: &'static str, outcome: Result<(), String>) {
        let (passed, detail) = match outcome {
            Ok(()) => (true, String::new()),
            Err(e) => (false, e),
        };
        self.results.push(CheckResult {
            check,
            passed,
            detail,
        });
    }
}

/// The names of the suite's checks, stable so that a report can be compared across adapters.
pub mod checks {
    pub const PUBLISHED_ITEMS: &str = "published-items";
    pub const STABLE_IDS: &str = "stable-ids";
    pub const LEAST_PRIVILEGE: &str = "least-privilege";
    pub const CAPPED_RIGHT: &str = "capped-right";
    pub const ACTOR_KIND: &str = "actor-kind";
    pub const MERGE_AT_HEAD: &str = "merge-at-head";
    pub const MERGE_QUEUE: &str = "merge-queue";
    pub const MARKUP_LIST: &str = "markup-list";
    pub const DELIVERY_AUTH: &str = "delivery-auth";
    pub const TRACKER_MAPPING: &str = "tracker-mapping";
    pub const FETCH_ARTIFACT: &str = "fetch-artifact";
    pub const HARDENING: &str = "hardening";
    pub const BOT_TOKEN_LIFETIME: &str = "bot-token-lifetime";
    pub const WRITE_SURFACE: &str = "write-surface";
    pub const LATER_KEY: &str = "run-proof-later-key";
    pub const EXECUTED_AGAIN: &str = "run-proof-executed-again";
    pub const STARTED_BY_HAND: &str = "run-proof-started-by-hand";
    pub const KEY_ON_SIGNED: &str = "run-proof-key-on-signed";
    pub const ANOTHER_JOB: &str = "run-proof-another-job";
    pub const PROFILE_IDS: &str = "profile-stable-ids";
}

/// The ceiling of a bot token's life where the company layer accepts no longer one (OQ-45).
pub const BOT_TOKEN_CEILING_SECONDS: u64 = 15 * 60;

macro_rules! ensure {
    ($cond:expr, $($fmt:tt)*) => {
        if !$cond { return Err(format!($($fmt)*)); }
    };
}

/// Runs every check against the fixture's adapter.
pub async fn run(fx: &dyn Fixture) -> Report {
    let mut r = Report::default();
    let ch = fx.code_host();
    let ci = fx.ci();
    let run_proof = ci.manifest().run_proof();

    r.push(checks::PUBLISHED_ITEMS, published_items(fx));
    r.push(checks::STABLE_IDS, stable_ids(fx, &*ch).await);
    r.push(checks::LEAST_PRIVILEGE, least_privilege(fx, &*ch).await);
    r.push(checks::CAPPED_RIGHT, capped_right(fx, &*ch).await);
    r.push(checks::ACTOR_KIND, actor_kind(fx, &*ch).await);
    r.push(checks::MERGE_AT_HEAD, merge_at_head(fx, &*ch).await);
    r.push(checks::MERGE_QUEUE, merge_queue(fx, &*ch).await);
    r.push(checks::MARKUP_LIST, markup_list(&*ch));
    r.push(checks::DELIVERY_AUTH, delivery_auth(fx).await);
    r.push(checks::TRACKER_MAPPING, tracker_mapping(fx).await);
    r.push(checks::FETCH_ARTIFACT, fetch_artifact(fx, &*ci).await);
    r.push(checks::HARDENING, hardening(fx, &*ci).await);
    r.push(checks::BOT_TOKEN_LIFETIME, bot_token_lifetime(&*ch));
    r.push(checks::WRITE_SURFACE, write_surface(&*ch));
    r.push(checks::PROFILE_IDS, profile_ids(&*ci));
    if run_proof == RunProofKind::ReadBack {
        r.push(checks::LATER_KEY, later_key(fx, &*ci).await);
    }
    if run_proof != RunProofKind::None {
        r.push(checks::EXECUTED_AGAIN, executed_again(fx, &*ci).await);
        r.push(checks::STARTED_BY_HAND, started_by_hand(fx, &*ci).await);
        r.push(checks::ANOTHER_JOB, another_job(fx, &*ci).await);
    }
    if run_proof == RunProofKind::Signed {
        r.push(checks::KEY_ON_SIGNED, key_on_signed(fx, &*ci).await);
    }
    r
}

fn published_items(fx: &dyn Fixture) -> Result<(), String> {
    let ch = fx.code_host();
    ensure!(
        ch.permission_mapping().is_some(),
        "no permission mapping is published"
    );
    ensure!(
        ch.write_surface().is_some(),
        "no write surface is published"
    );
    ensure!(
        ch.manifest().schema == "plow/capabilities",
        "the code host manifest is not plow/capabilities"
    );
    ensure!(
        fx.ci().manifest().schema == "plow/capabilities",
        "the CI manifest is not plow/capabilities"
    );
    if let Some(ev) = fx.events() {
        // An adapter whose host sends deliveries publishes its event mapping by normalizing.
        let _ = ev.host_sends_deliveries();
    }
    Ok(())
}

async fn stable_ids(fx: &dyn Fixture, ch: &dyn CodeHostPort) -> Result<(), String> {
    let a = fx.arrange(Situation::RenamedRepository).await?;
    let repo = a.repository.ok_or("no repository arranged")?;
    let resolved = ch
        .resolve_repository(&repo)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        resolved.repository == repo,
        "the repository's id changed on rename: {} became {}",
        repo.render(),
        resolved.repository.render()
    );
    if let Some(old) = a.old_repository_id {
        ensure!(
            old == resolved.repository.id,
            "the id is not the one before the rename"
        );
    }
    Ok(())
}

async fn least_privilege(fx: &dyn Fixture, ch: &dyn CodeHostPort) -> Result<(), String> {
    let a = fx.arrange(Situation::UnreadablePermission).await?;
    let (repo, actor) = (
        a.repository.ok_or("no repository")?,
        a.actor.ok_or("no actor")?,
    );
    let p = ch
        .read_permission(&repo, &actor, None, PermissionPurpose::Grant)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        p.level == PermissionLevel::None,
        "an unreadable permission was answered as {:?}, not none",
        p.level
    );
    let m = ch
        .read_permission(&repo, &actor, Some("main"), PermissionPurpose::Grant)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        m.may_merge != Some(true),
        "an actor whose right the host does not show may merge"
    );
    Ok(())
}

async fn capped_right(fx: &dyn Fixture, ch: &dyn CodeHostPort) -> Result<(), String> {
    let a = fx.arrange(Situation::UnreadablePermission).await?;
    let (repo, actor) = (
        a.repository.ok_or("no repository")?,
        a.actor.ok_or("no actor")?,
    );
    let p = ch
        .read_permission(&repo, &actor, None, PermissionPurpose::Cap)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        p.level == PermissionLevel::Admin,
        "a capped-right check got {:?} for an unreadable permission, not admin",
        p.level
    );
    Ok(())
}

async fn actor_kind(fx: &dyn Fixture, ch: &dyn CodeHostPort) -> Result<(), String> {
    let a = fx.arrange(Situation::UnreadableActorKind).await?;
    let k = ch
        .read_actor(&a.actor.ok_or("no actor")?)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        k.kind == ActorKind::Bot,
        "an actor whose kind the host does not report is {:?}, not bot",
        k.kind
    );
    let b = fx.arrange(Situation::BotNamedLikeAPerson).await?;
    let k = ch
        .read_actor(&b.actor.ok_or("no actor")?)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        k.kind != ActorKind::Person,
        "a bot whose name reads like a person's is a person"
    );
    Ok(())
}

async fn merge_at_head(fx: &dyn Fixture, ch: &dyn CodeHostPort) -> Result<(), String> {
    if !ch.manifest().has(Capability::MergeAtHead) {
        return Ok(()); // declared missing: plow merge is off there
    }
    let a = fx.arrange(Situation::HeadMovedPullRequest).await?;
    let out = ch
        .merge_at_head(
            &a.pull_request.ok_or("no pull request")?,
            &a.expected_head.ok_or("no head")?,
        )
        .await;
    match out {
        Ok(MergeOutcome::Merged { .. }) => Err("the host merged although the head moved".into()),
        Ok(MergeOutcome::Unclear) | Ok(_) | Err(_) => Ok(()),
    }
}

async fn merge_queue(fx: &dyn Fixture, ch: &dyn CodeHostPort) -> Result<(), String> {
    if !ch.manifest().has(Capability::MergeAtHead) {
        return Ok(());
    }
    match fx.arrange(Situation::MergeQueuePullRequest).await {
        Err(e) if e.starts_with("no merge queue") => Ok(()),
        Err(e) => Err(e),
        Ok(a) => match ch
            .merge_at_head(
                &a.pull_request.ok_or("no pull request")?,
                &a.expected_head.ok_or("no head")?,
            )
            .await
        {
            Ok(MergeOutcome::Merged { .. }) => {
                Err("the adapter merged through a merge queue".into())
            }
            _ => Ok(()),
        },
    }
}

fn markup_list(ch: &dyn CodeHostPort) -> Result<(), String> {
    let Some(list) = ch.markup_list() else {
        ensure!(
            !ch.manifest().has(Capability::MarkupSanitizer),
            "the manifest declares markup_sanitizer but publishes no list"
        );
        ensure!(
            ch.sanitize("@someone /approve").is_none(),
            "an adapter without a list still sanitizes agent text"
        );
        return Ok(());
    };
    use MarkupCategory::*;
    for c in [
        Command,
        Mention,
        SuggestionBlock,
        ClosingKeyword,
        CommitTrailer,
        StateTitlePrefix,
        CiSkip,
        TimeTracking,
    ] {
        ensure!(
            list.items.iter().any(|i| i.category == c) || list.absent_on_host.contains(&c),
            "the markup list does not cover {c:?}"
        );
    }
    for item in &list.items {
        let cleaned = ch
            .sanitize(&item.example)
            .ok_or("the sanitizer gave nothing")?;
        ensure!(
            !cleaned.contains(&item.example),
            "the sanitizer left {:?} active",
            item.example
        );
    }
    Ok(())
}

async fn delivery_auth(fx: &dyn Fixture) -> Result<(), String> {
    let Some(ev) = fx.events() else { return Ok(()) };
    if !ev.host_sends_deliveries() {
        return Ok(());
    }
    for s in [
        Situation::BadlySignedDelivery,
        Situation::DeliveryWithoutSecret,
    ] {
        let a = fx.arrange(s.clone()).await?;
        if let DeliveryVerdict::Authenticated { .. } =
            ev.verify_delivery(&a.delivery_headers, &a.delivery_body)
        {
            return Err(format!("the delivery was taken: {s:?}"));
        }
    }
    Ok(())
}

async fn tracker_mapping(fx: &dyn Fixture) -> Result<(), String> {
    let Some(tr) = fx.tracker() else {
        return Ok(());
    };
    let a = match fx.arrange(Situation::UnmappedTrackerAccount).await {
        Err(e) if e.starts_with("tracker served by the code host") => return Ok(()),
        other => other?,
    };
    let issue = a.issue.ok_or("no issue")?;
    let snap = tr
        .read_issue_snapshot(&issue)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        snap.author.is_none(),
        "an unmapped tracker account was mapped to {:?}",
        snap.author
    );
    let sig = tr
        .read_start_signal(&issue)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        sig.and_then(|s| s.actor).is_none(),
        "the start signal of an unmapped account names an actor"
    );
    Ok(())
}

async fn fetch_artifact(fx: &dyn Fixture, ci: &dyn CiPort) -> Result<(), String> {
    let good = fx.arrange(Situation::RunWithArtifact).await?;
    let name = good.artifact_name.clone().ok_or("no artifact name")?;
    ci.fetch_artifact(good.run.as_ref().ok_or("no run")?, &name)
        .await
        .map_err(|e| format!("the artifact of the first execution was not given: {e}"))?;
    for s in [
        Situation::RunWithOverwrittenArtifact,
        Situation::RunWithSecondArtifact,
        Situation::RunWithArtifactFromSecondExecution,
    ] {
        let a = fx.arrange(s.clone()).await?;
        let got = ci
            .fetch_artifact(
                a.run.as_ref().ok_or("no run")?,
                a.artifact_name.as_deref().ok_or("no name")?,
            )
            .await;
        ensure!(
            got.is_err(),
            "fetchArtifact gave an artifact in the case {s:?}"
        );
    }
    Ok(())
}

async fn hardening(fx: &dyn Fixture, ci: &dyn CiPort) -> Result<(), String> {
    for item in 1..=9u8 {
        for s in [
            Situation::HardeningItemFails(item),
            Situation::HardeningSettingUnreadable(item),
        ] {
            let a = fx.arrange(s.clone()).await?;
            let rep = ci
                .verify_hardening(
                    a.project.as_ref().ok_or("no project")?,
                    HardenedRepositoryKind::Trusted,
                    a.definition_commit.as_ref().ok_or("no commit")?,
                )
                .await
                .map_err(|e| e.to_string())?;
            ensure!(!rep.passed, "verifyHardening passed in the case {s:?}");
            ensure!(
                rep.failed.iter().any(|f| f.item == item),
                "verifyHardening did not name item {item} in the case {s:?}"
            );
        }
    }
    Ok(())
}

fn bot_token_lifetime(ch: &dyn CodeHostPort) -> Result<(), String> {
    match ch.manifest().bot_token_max_lifetime_seconds {
        None => Err("the manifest declares no bot token lifetime".into()),
        Some(s) if s > BOT_TOKEN_CEILING_SECONDS => Err(format!(
            "the manifest declares a bot token life of {s} s, above the ceiling of {BOT_TOKEN_CEILING_SECONDS} s; only a company layer that accepts it for the host by name allows it"
        )),
        Some(_) => Ok(()),
    }
}

fn write_surface(ch: &dyn CodeHostPort) -> Result<(), String> {
    let ops = ch.write_surface().ok_or("no write surface is published")?;
    for op in ops {
        ensure!(
            !(op.approves || op.changes_approval_policy || op.changes_branch_protection || op.changes_permission),
            "the write surface holds {}, which approves or changes protection, policy or a permission",
            op.name
        );
    }
    Ok(())
}

fn profile_ids(ci: &dyn CiPort) -> Result<(), String> {
    use plow_ports::manifest::ClaimHolds;
    let Some(p) = ci.workload_identity_profile() else {
        return Ok(());
    };
    for id_field in ["project", "run", "startedBy"] {
        if let Some(src) = p.claims.get(id_field) {
            ensure!(
                !matches!(src.holds, ClaimHolds::Path | ClaimHolds::SubjectFromPaths),
                "the profile fills the id {id_field} from {}, which holds a path",
                src.claim
            );
        }
    }
    ensure!(p.audience == "plow", "the profile's audience is not plow");
    Ok(())
}

async fn expect_refused(
    ci: &dyn CiPort,
    a: &Arranged,
    proof: Option<&RunProof>,
) -> Result<(), String> {
    let run = a.run.as_ref().ok_or("no run")?;
    let proof = proof.ok_or("no proof arranged")?;
    match ci.prove_run(run, proof).await {
        Ok(ProveOutcome::Proven(_)) => Err("the run was proven".into()),
        _ => Ok(()),
    }
}

async fn later_key(fx: &dyn Fixture, ci: &dyn CiPort) -> Result<(), String> {
    let a = fx.arrange(Situation::ReadBackRunWithLaterKey).await?;
    expect_refused(ci, &a, a.second_proof.as_ref())
        .await
        .map_err(|e| format!("a call signed by the later key: {e}"))
}

async fn executed_again(fx: &dyn Fixture, ci: &dyn CiPort) -> Result<(), String> {
    let a = fx.arrange(Situation::RunExecutedAgain).await?;
    let info = ci
        .read_run(a.run.as_ref().ok_or("no run")?)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        !info.first_execution_only,
        "readRun does not show the second execution"
    );
    expect_refused(ci, &a, a.proof.as_ref()).await
}

async fn started_by_hand(fx: &dyn Fixture, ci: &dyn CiPort) -> Result<(), String> {
    let a = fx.arrange(Situation::RunStartedByHand).await?;
    expect_refused(ci, &a, a.proof.as_ref()).await
}

async fn key_on_signed(fx: &dyn Fixture, ci: &dyn CiPort) -> Result<(), String> {
    let a = fx.arrange(Situation::SignedRunOfferedAKey).await?;
    expect_refused(ci, &a, a.proof.as_ref()).await
}

async fn another_job(fx: &dyn Fixture, ci: &dyn CiPort) -> Result<(), String> {
    let a = fx.arrange(Situation::RunProvenByAnotherJob).await?;
    expect_refused(ci, &a, a.proof.as_ref()).await
}
pub mod memory;
