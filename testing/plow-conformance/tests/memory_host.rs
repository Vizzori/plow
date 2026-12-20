//! The conformance suite against the in-memory host, and against the in-memory host made to
//! behave like three broken adapters (PLOW-ARCH-ADAPTER-CONFORMANCE).
//!
//! These tests check the suite itself: the in-memory host is the fake every adapter is held
//! against, so it must pass, and each broken variant must fail on exactly the check the
//! requirement names.

use plow_conformance::{checks, memory::MemoryFixture, run};
use plow_protocol::RunProofKind;

fn read_back(fx: &MemoryFixture) {
    fx.host.with(|s| {
        s.manifest_ci.run_proof = Some(RunProofKind::ReadBack);
    });
}

#[tokio::test]
async fn the_in_memory_host_passes_the_suite_with_signed_run_proof() {
    let fx = MemoryFixture::new();
    let report = run(&fx).await;
    assert!(
        report.passed(),
        "failed checks: {:#?}",
        report
            .results
            .iter()
            .filter(|r| !r.passed)
            .collect::<Vec<_>>()
    );
    assert!(report.result(checks::KEY_ON_SIGNED).is_some());
}

#[tokio::test]
async fn the_in_memory_host_passes_the_suite_with_read_back_run_proof() {
    let fx = MemoryFixture::new();
    read_back(&fx);
    let report = run(&fx).await;
    assert!(
        report.passed(),
        "failed checks: {:#?}",
        report
            .results
            .iter()
            .filter(|r| !r.passed)
            .collect::<Vec<_>>()
    );
    assert!(report.result(checks::LATER_KEY).is_some());
}

#[tokio::test]
async fn an_adapter_that_guesses_a_permission_fails_the_suite() {
    let fx = MemoryFixture::new();
    fx.host
        .with(|s| s.faults.guess_write_for_unreadable_permission = true);
    let report = run(&fx).await;
    assert!(!report.passed());
    assert!(
        report.failed().contains(&checks::LEAST_PRIVILEGE),
        "failed: {:?}",
        report.failed()
    );
}

#[tokio::test]
async fn an_adapter_that_accepts_a_second_key_fails_the_suite() {
    let fx = MemoryFixture::new();
    read_back(&fx);
    fx.host.with(|s| s.faults.accept_later_key = true);
    let report = run(&fx).await;
    assert_eq!(report.failed(), vec![checks::LATER_KEY]);
}

#[tokio::test]
async fn an_adapter_that_passes_a_setting_it_cannot_read_fails_the_suite() {
    let fx = MemoryFixture::new();
    fx.host.with(|s| s.faults.pass_unreadable_hardening = true);
    let report = run(&fx).await;
    assert_eq!(report.failed(), vec![checks::HARDENING]);
}

#[tokio::test]
async fn the_bot_has_no_way_to_approve_through_the_in_memory_host() {
    let fx = MemoryFixture::new();
    let report = run(&fx).await;
    assert!(report
        .result(checks::WRITE_SURFACE)
        .map(|r| r.passed)
        .unwrap_or(false));
    // A write surface that holds an approval fails the same check.
    fx.host.with(|s| {
        if let Some(ws) = s.write_surface.as_mut() {
            ws.push(plow_ports::manifest::WriteOperation {
                name: "approvePullRequest".into(),
                approves: true,
                changes_approval_policy: false,
                changes_branch_protection: false,
                changes_permission: false,
            });
        }
    });
    let report = run(&fx).await;
    assert_eq!(report.failed(), vec![checks::WRITE_SURFACE]);
}

#[tokio::test]
async fn an_adapter_without_a_markup_list_sanitizes_nothing_and_declares_no_sanitizer() {
    let fx = MemoryFixture::new();
    fx.host.with(|s| {
        s.markup_list = None;
        s.manifest_code_host
            .capabilities
            .retain(|c| c.capability != plow_protocol::Capability::MarkupSanitizer);
    });
    let report = run(&fx).await;
    assert!(
        report
            .result(checks::MARKUP_LIST)
            .map(|r| r.passed)
            .unwrap_or(false),
        "{report:#?}"
    );
}
