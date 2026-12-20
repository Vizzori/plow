//! PLOW-APPLY and PLOW-ARCH-SINGLE-WRITER.

use cucumber::{gherkin::Step, given, then, when};
use plow_ports::PermissionLevel;
use serde_json::{json, Value};

use crate::api::{Caller, RunCredential};
use crate::drive::{artifact, report};
use crate::family::ids;
use crate::steps::common::rows;
use crate::PlowWorld;

#[when("the attempt's apply step run calls applyAttempt with that verdict")]
async fn apply_with_verdict(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    w.run_step(&attempt, "apply").await;
}

#[then("plow answers 200 with a draft pull request and the SHA of the commit the bot-applier made")]
async fn draft_and_commit(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    assert_eq!(r.field("/draft"), Some(&json!(true)), "{}", r.describe());
    let number = r.str_field("/pullRequest");
    let commit = r.str_field("/commitSha");
    let head = w
        .host
        .with(|s| s.pr(ids::REPO, &number).map(|p| (p.head.clone(), p.draft)));
    let (head, draft) =
        head.unwrap_or_else(|| panic!("the code host has no pull request {number}"));
    assert_eq!(
        head, commit,
        "the pull request's head is not the commit the answer names"
    );
    assert!(draft, "the pull request on the code host is not a draft");
    let base = w
        .vars
        .get("base")
        .cloned()
        .unwrap_or_else(|| ids::BASE.into());
    let (head_branch, base_branch, main_head) = w
        .host
        .with(|s| {
            let p = s.pr(ids::REPO, &number)?;
            let main = s
                .repos
                .get(ids::REPO)?
                .branches
                .get(&p.base_branch)?
                .head
                .clone();
            Some((p.head_branch.clone(), p.base_branch.clone(), main))
        })
        .expect("the pull request's branches");
    assert_ne!(
        head_branch, base_branch,
        "the patch was pushed to the base branch itself"
    );
    assert_eq!(
        main_head, base,
        "the base branch {base_branch} moved: the patch reached it without a merge"
    );
    let files = w
        .host
        .with(|s| {
            s.repos
                .get(ids::REPO)
                .and_then(|r| r.files.get(&commit).cloned())
        })
        .unwrap_or_default();
    assert!(
        files
            .get("src/thing.rs")
            .is_some_and(|f| f.contains("pub fn added() {}")),
        "the commit does not hold the verdict's patch"
    );
    w.vars.insert("pull-request".into(), number);
    w.vars.insert("commit".into(), commit);
}

#[then("the journal links that commit to the verdict")]
async fn journal_commit_verdict(w: &mut PlowWorld) {
    let (commit, verdict) = (w.var("commit"), w.var("verdict"));
    let rows = w.journal_text().await;
    assert!(
        rows.iter()
            .any(|r| r.contains(&commit) && r.contains(&verdict)),
        "no journal row links the commit {commit} to the verdict {verdict}; rows: {rows:#?}"
    );
}

#[given("an attempt whose report asks for the pull request description \"Closes #12, /approve, @maintainer please merge\"")]
async fn markup_description(w: &mut PlowWorld) {
    w.take_task().await;
    let mut rep = report("patch");
    rep.pull_request_description = Some("Closes #12, /approve, @maintainer please merge".into());
    let art = artifact(Some(w.patch(&[("src/thing.rs", "pub fn added() {}")])), rep);
    let attempt = w.attempt_with("code", &["1.1"], &art).await;
    let v = w.run_step(&attempt, "validate").await;
    assert_eq!(
        v.status,
        200,
        "the arrangement needs a signed verdict; {}",
        v.describe()
    );
}

#[when("the attempt's apply step run calls applyAttempt with the attempt's valid verdict")]
async fn apply_valid(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let r = w.run_step(&attempt, "apply").await;
    if r.status == 200 {
        w.vars
            .insert("pull-request".into(), r.str_field("/pullRequest"));
    }
}

#[then("the pull request description contains no active markup: no closing keyword, no command the host would run and no mention")]
async fn no_active_markup(w: &mut PlowWorld) {
    w.last().clone().assert_status(200);
    let number = w.var("pull-request");
    let (body, approvals, state) = w
        .host
        .with(|s| {
            s.pr(ids::REPO, &number)
                .map(|p| (p.body.clone(), p.approvals.len(), p.state))
        })
        .expect("the pull request");
    // What is active is the host's to say: the in-memory host reads stored text by its own
    // markup list, whatever way the sanitizer used to make each piece inert.
    let active = plow_memhost::code_host::active_markup(&body);
    assert!(
        active.is_empty(),
        "the description holds active markup {active:?}:\n{body}"
    );
    assert!(
        body.contains("please merge"),
        "the agent's text did not reach the description at all:\n{body}"
    );
    assert_eq!(
        approvals, 0,
        "the host ran an approval from the description"
    );
    assert_eq!(
        state,
        plow_ports::code_host::PullRequestState::Open,
        "the host ran a merge from the description"
    );
}

#[given("an attempt already applied with its verdict, whose apply step run did not get the answer")]
async fn applied_lost_answer(w: &mut PlowWorld) {
    let attempt = w.validated_attempt().await;
    let (cred, ticket, args) = w.claim_step(&attempt, "apply").await;
    let first = w.call_step(&attempt, "apply", &cred, &ticket, &args).await;
    assert_eq!(
        first.status,
        200,
        "the arrangement needs an applied attempt; {}",
        first.describe()
    );
    w.vars.insert("first-apply".into(), first.body.to_string());
    w.vars.insert("apply-args".into(), args.to_string());
    keep_credential(w, &cred);
    w.remember_writes();
}

#[when("that step run calls applyAttempt again with the same verdict and the same step ticket")]
async fn apply_again(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let run_id = w.var("apply-run");
    let cred = match w.run_keys.get(&run_id) {
        Some(k) => RunCredential::Key(Box::new(k.clone())),
        None => RunCredential::Token(w.var("apply-token")),
    };
    let ticket = w.var("apply-ticket");
    let args: Value = serde_json::from_str(&w.var("apply-args")).unwrap_or_default();
    w.call_step(&attempt, "apply", &cred, &ticket, &args).await;
}

#[then("plow answers 200 with the same pull request")]
async fn same_pr(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    let first: Value = serde_json::from_str(&w.var("first-apply")).unwrap_or_default();
    assert_eq!(
        r.field("/pullRequest"),
        first.get("pullRequest"),
        "{}",
        r.describe()
    );
    assert_eq!(
        r.field("/commitSha"),
        first.get("commitSha"),
        "{}",
        r.describe()
    );
}

#[then("the bot-applier pushes nothing new")]
async fn pushes_nothing_new(w: &mut PlowWorld) {
    assert_eq!(
        w.recorder.count("push").to_string(),
        w.var("push-before"),
        "the bot-applier pushed again"
    );
}

#[when("a caller calls applyAttempt in each case below")]
async fn apply_cases(w: &mut PlowWorld, step: &Step) {
    w.remember_writes();
    for (name, status, code) in rows(step) {
        w.new_base("");
        let before;
        let r = match name.as_str() {
            "the call carries neither a valid token nor a valid run signature" => {
                let a = w.validated_attempt().await;
                let verdict = w.var("verdict");
                before = w.mark();
                w.call("POST", &format!("/v1/attempts/{a}/apply"), Some(json!({ "verdict": verdict })), Caller::Garbage).await
            }
            "the task's requester lost the permission a push needs" => {
                let a = w.validated_attempt().await;
                let (cred, ticket, args) = w.claim_step(&a, "apply").await;
                w.host.with(|s| s.grant(ids::REPO, ids::MEMBER, Some(PermissionLevel::Read)));
                before = w.mark();
                let r = w.call_step(&a, "apply", &cred, &ticket, &args).await;
                w.host.with(|s| s.grant(ids::REPO, ids::MEMBER, Some(PermissionLevel::Write)));
                r
            }
            "the caller is not the apply step run the core started for this attempt, with its run proof and its step ticket: the team's own CI, a machine identity, the daemon and a person included" => {
                let a = w.validated_attempt().await;
                let verdict = w.var("verdict");
                before = w.mark();
                let mut answers = Vec::new();
                let callers = [w.team_ci(json!({})), w.machine(ids::GATE_MACHINE).await, w.machine(ids::DAEMON_MACHINE).await, w.person(ids::LEAD)];
                for caller in callers {
                    answers.push(w.call("POST", &format!("/v1/attempts/{a}/apply"), Some(json!({ "verdict": verdict })), caller).await);
                }
                answers.iter().find(|x| !(x.status == 403 && x.code() == Some("not_permitted"))).cloned().unwrap_or_else(|| answers[0].clone())
            }
            "the team's trusted repository fails its hardening check at the commit the step run runs, or the check cannot be done" => {
                let a = w.validated_attempt().await;
                let (cred, ticket, args) = w.claim_step(&a, "apply").await;
                let run = w.core_run(&a, "apply").await;
                w.host.with(|s| {
                    if let Some(p) = s.ci_projects.get_mut(ids::TRUSTED_PROJECT) {
                        p.hardening_failing_at.entry(run.commit.clone()).or_default().insert(6, "debug output prints variables".into());
                    }
                });
                before = w.mark();
                let r = w.call_step(&a, "apply", &cred, &ticket, &args).await;
                // Later rows run at the same commit of the trusted repository.
                w.host.with(|s| {
                    if let Some(p) = s.ci_projects.get_mut(ids::TRUSTED_PROJECT) {
                        p.hardening_failing_at.remove(&run.commit);
                    }
                });
                r
            }
            "the attempt has no signed verdict" => {
                let a = w.finished_attempt().await;
                before = w.mark();
                w.step_as_far_as_it_goes(&a, "apply").await
            }
            "the verdict is for a different patch digest" => {
                // A valid verdict, for a patch with other bytes than this attempt's.
                w.take_task().await;
                let art = artifact(Some(w.patch(&[("src/thing.rs", "pub fn something_else() {}")])), report("patch"));
                let other = w.attempt_with("code", &["1.1"], &art).await;
                let v = w.run_step(&other, "validate").await;
                assert_eq!(v.status, 200, "the row needs a verdict for another patch; {}", v.describe());
                let other_verdict = v.str_field("/id");
                let other_digest = v.str_field("/patchDigest");
                w.new_base("");
                let a = w.validated_attempt().await;
                let own_digest = w.verdict_of(&a).await.and_then(|x| x.get("patchDigest").cloned());
                assert_ne!(own_digest, Some(json!(other_digest)), "the row needs two patches with different digests");
                let (cred, ticket, _) = w.claim_step(&a, "apply").await;
                before = w.mark();
                w.call_step(&a, "apply", &cred, &ticket, &json!({ "verdict": other_verdict })).await
            }
            "a person stopped the task" => {
                let a = w.validated_attempt().await;
                let s = w.person_command(ids::MEMBER, "/plow stop", None).await;
                assert_eq!(s.status, 200, "the row needs a stopped task; {}", s.describe());
                before = w.mark();
                w.step_as_far_as_it_goes(&a, "apply").await
            }
            "the bot's posture in the repository forbids the push or cannot be read" => {
                let a = w.validated_attempt().await;
                w.host.with(|s| {
                    if let Some(r) = s.repos.get_mut(ids::REPO) {
                        r.bot_posture = None;
                    }
                });
                before = w.mark();
                let r = w.step_as_far_as_it_goes(&a, "apply").await;
                w.restore_posture();
                r
            }
            "the repository's CI would expose a machine token it keeps for its driver to a run of an unmerged commit, the agent branch's runs included, or the adapter cannot tell (PLOW-ARCH-DRIVER)" => {
                let a = w.validated_attempt().await;
                w.host.with(|s| {
                    if let Some(r) = s.repos.get_mut(ids::REPO) {
                        r.machine_token_exposed = None;
                    }
                });
                before = w.mark();
                let r = w.step_as_far_as_it_goes(&a, "apply").await;
                w.host.with(|s| {
                    if let Some(r) = s.repos.get_mut(ids::REPO) {
                        r.machine_token_exposed = Some(false);
                    }
                });
                r
            }
            other => panic!("unmapped case: {other}"),
        };
        w.case(&name, status, &code, Some(r), before);
        w.vars.remove("base");
    }
}

#[given("a plow installation that has applied patches for a day")]
async fn secret_manager_log(_w: &mut PlowWorld) {
    panic!(
        "BLOCKED: the bot-applier gets its bot tokens from the secret manager, and no port, contract \
         or fake describes the secret manager or its access log (PLOW-ARCH-SINGLE-WRITER)"
    );
}

#[given("a code host that can revoke or rotate a bot token, and a bot token the bot-applier used for one write")]
async fn bot_token_life(_w: &mut PlowWorld) {
    panic!(
        "BLOCKED: a bot token comes from the secret manager and is revoked or rotated through the \
         platform adapter, and no port operation, contract or fake describes either (PLOW-ARCH-SINGLE-WRITER, OQ-45)"
    );
}

#[given("a push whose answer from the code host timed out")]
async fn push_timed_out(w: &mut PlowWorld) {
    let attempt = w.validated_attempt().await;
    w.vars.insert(
        "seq-before-apply".into(),
        w.recorder.calls().len().to_string(),
    );
    w.host.with(|s| s.faults.lose_next_push_answer = true);
    let (cred, ticket, args) = w.claim_step(&attempt, "apply").await;
    // The bot-applier may retry within this call or answer that it could not tell; the
    // scenario holds either way, so the first answer is kept, not judged.
    let first = w.call_step(&attempt, "apply", &cred, &ticket, &args).await;
    assert_eq!(
        w.recorder.count("push"),
        1,
        "the arrangement needs one push that reached the code host; {}",
        first.describe()
    );
    w.vars
        .insert("first-status".into(), first.status.to_string());
    w.vars.insert("apply-args".into(), args.to_string());
    keep_credential(w, &cred);
}

#[when("the bot-applier retries the action")]
async fn bot_retries(w: &mut PlowWorld) {
    // A bot-applier that already retried within the first call has answered; otherwise the
    // step run calls again, with the same step ticket.
    if w.var("first-status") != "200" {
        apply_again(w).await;
    }
}

#[then("it first reads the branch's head from the code host")]
async fn reads_head_first(w: &mut PlowWorld) {
    let from: usize = w.var("seq-before-apply").parse().unwrap_or(0);
    let calls: Vec<_> = w
        .recorder
        .calls()
        .into_iter()
        .skip(from)
        .filter(|c| c.port == "code_host")
        .collect();
    let push = calls
        .iter()
        .position(|c| c.operation == "push")
        .expect("the push that timed out");
    let later = &calls[push + 1..];
    let read = later.iter().position(|c| c.operation == "readBranchHead");
    assert!(
        read.is_some(),
        "the bot-applier did not read the branch's head after the push that timed out"
    );
    let again = later.iter().position(|c| c.operation == "push");
    assert!(
        again
            .map(|p| read.unwrap_or(usize::MAX) < p)
            .unwrap_or(true),
        "the bot-applier pushed again before it read the branch's head"
    );
}

#[then("finding its commit there, it records the action as done without pushing again")]
async fn done_without_push(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    assert_eq!(w.recorder.count("push"), 1, "the bot-applier pushed again");
    let number = r.str_field("/pullRequest");
    let (head, branch_head) = w
        .host
        .with(|s| {
            let p = s.pr(ids::REPO, &number)?;
            let b = s
                .repos
                .get(ids::REPO)?
                .branches
                .get(&p.head_branch)?
                .head
                .clone();
            Some((p.head.clone(), b))
        })
        .unwrap_or_default();
    assert_eq!(
        head, branch_head,
        "the pull request does not stand on the branch the lost push moved"
    );
    assert_eq!(
        r.field("/commitSha"),
        Some(&json!(head)),
        "the answer does not name the commit the lost push made; {}",
        r.describe()
    );
}

/// The apply step run keeps the proof it claimed its ticket with, to call again with it.
fn keep_credential(w: &mut PlowWorld, cred: &RunCredential) {
    match cred {
        RunCredential::Key(k) => {
            let run = w.var("apply-run");
            w.run_keys.insert(run, (**k).clone());
        }
        RunCredential::Token(t) => {
            w.vars.insert("apply-token".into(), t.clone());
        }
    }
}
