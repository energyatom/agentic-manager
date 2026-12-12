//! Story 4.25 (AD-19 *Per-call limit*, AD-40, AD-42): an AI review's call
//! ends at its `timeout`, the reviewer's wall clock or its Account's limit,
//! whichever is first, each named; a branch's call ends at its Account's
//! limit and its run-log line says so.
//!
//! FakeLlm on paused tokio time. Written before the limits exist.
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/fanout.rs"]
mod fanout;

#[path = "support/review.rs"]
mod review;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use am_domain::InboxKind;
use am_engine::run::{RunOutcome, RunPlan, run_plan};
use am_store::Reader;
use am_testkit::{FakeLlm, ScriptedTurn};
use review::*;
use support::*;
use tokio_util::sync::CancellationToken;

/// The testkit's fake Account.
const ACCOUNT: &str = "fake";

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

fn limited(base: RunPlan, account: &str, limit: u64) -> RunPlan {
    RunPlan {
        call_limits: BTreeMap::from([(account.to_string(), secs(limit))]),
        ..base
    }
}

fn audit(db: &Path) -> String {
    let mut out = Vec::new();
    Reader::open(db)
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    String::from_utf8(out).unwrap()
}

async fn drive(p: &Project, plan: &RunPlan) -> (RunOutcome, Duration) {
    let began = tokio::time::Instant::now();
    let out = run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .expect("the run is journaled");
    (out, began.elapsed())
}

/// The run-log lines of every call, and the Failure items' bodies.
fn said(db: &Path, run: &str) -> (Vec<String>, String) {
    let reader = Reader::open(db).unwrap();
    let lines = reader
        .calls_for_run(run)
        .unwrap()
        .into_iter()
        .filter_map(|c| c.left_words.map(|w| am_store::person_words(&w).to_string()))
        .collect();
    let failures = reader
        .inbox_items(run)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .map(|i| i.body.words().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    (lines, failures)
}

fn reviewed_flow(timeout: Option<Duration>) -> RunPlan {
    let checker = Arc::new(FakeLlm::new(vec![ScriptedTurn::hang()]));
    gated_flow(drafts(), ai_review(PRODUCER, checker, 2, timeout))
}

/// The review's `timeout` (1 minute) is shorter than the Account's 10
/// minutes: it ends the call and is the one named.
#[tokio::test(start_paused = true)]
async fn a_shorter_review_timeout_ends_the_call_and_is_named() {
    let p = project();
    let plan = limited(reviewed_flow(Some(secs(60))), ACCOUNT, 600);

    let (out, took) = drive(&p, &plan).await;

    assert!(took >= secs(60) && took < secs(66), "{took:?}");
    let (lines, failures) = said(&p.db, &out.run_id);
    assert!(
        lines
            .iter()
            .any(|l| l.ends_with("was cut off at the review's timeout of 1m.")),
        "{lines:#?}"
    );
    assert!(failures.contains("its timeout of 1m"), "{failures}");
    assert!(!failures.contains("call limit"), "{failures}");
    assert!(
        audit(&p.db).contains("the review's timeout of 1m"),
        "the audit names it"
    );
}

/// No review `timeout`: the reviewer's wall clock (10 minutes) ends a call
/// whose Account allows 20, and is named.
#[tokio::test(start_paused = true)]
async fn the_reviewers_wall_clock_is_named_when_it_ends_the_review() {
    let p = project();
    let plan = limited(reviewed_flow(None), ACCOUNT, 1200);

    let (out, took) = drive(&p, &plan).await;

    assert!(took >= secs(600) && took < secs(606), "{took:?}");
    let named = "wall_clock cap of 10m (limits.wall_clock)";
    let (lines, failures) = said(&p.db, &out.run_id);
    assert!(lines.iter().any(|l| l.contains(named)), "{lines:#?}");
    assert!(failures.contains(named), "{failures}");
    assert!(!failures.contains("its time ran out"), "{failures}");
    assert!(
        out.reason.clone().unwrap_or_default().contains(named),
        "{out:?}"
    );
}

/// The Account's limit (30 seconds) ends the reviewer's call first.
#[tokio::test(start_paused = true)]
async fn the_accounts_limit_ends_a_reviewers_call_and_is_named() {
    let p = project();
    let plan = limited(reviewed_flow(Some(secs(300))), ACCOUNT, 30);

    let (out, took) = drive(&p, &plan).await;

    assert!(took >= secs(30) && took < secs(36), "{took:?}");
    let named = "timed out at this Account's call limit of 30 seconds";
    let (lines, failures) = said(&p.db, &out.run_id);
    assert!(lines.iter().any(|l| l.contains(named)), "{lines:#?}");
    assert!(failures.contains(named), "{failures}");
}

/// A branch cut at its Account's limit, or at its wall clock: the run log
/// and the audit name it (a branch raises no item of its own, 3.14 D6).
#[tokio::test(start_paused = true)]
async fn a_branchs_cut_call_names_the_limit_in_the_run_log_and_the_audit() {
    // Both end before the join's own 60 s timeout, which is not a call limit.
    for (limit, wall, named) in [
        (
            30,
            600,
            "timed out at this Account's call limit of 30 seconds",
        ),
        (1200, 45, "wall_clock cap of 45s (limits.wall_clock)"),
    ] {
        let p = project();
        let mut base = fanout::three(
            [fanout::answers("a"), fanout::answers("b"), fanout::hangs()],
            fanout::all(&fanout::SEATS),
            fanout::answers(fanout::GATHERED),
        );
        base.fan_outs[0].branches[2].limits.wall_clock = secs(wall);
        // `support/fanout.rs` gives each branch an Account of its own.
        let account = format!("fake-{}", fanout::SEATS[2]);
        let plan = limited(base, &account, limit);

        let (out, _) = drive(&p, &plan).await;

        assert_eq!(out.status, "failed", "{out:?}");
        let (lines, _) = said(&p.db, &out.run_id);
        assert!(
            lines.iter().any(|l| l.contains(named)),
            "{limit}: {lines:#?}"
        );
        assert!(audit(&p.db).contains(named), "{limit}");
    }
}

/// Review round 1 (AD-19): the engine itself goes on from a gate only on the
/// Accounts file the run pinned, with `resume`'s words.
#[tokio::test]
async fn a_gate_waiting_run_does_not_continue_on_another_accounts_file() {
    let p = project();
    let pinned = |sha: &str| RunPlan {
        accounts_sha256: Some(sha.repeat(64)),
        ..plan(vec![
            step("draft", drafts()),
            gate("approve", drafts()),
            step("publish", drafts()),
        ])
    };
    let (out, _) = drive(&p, &pinned("a")).await;
    assert_eq!(out.status, "waiting_human", "{out:?}");

    let refused = am_engine::run::continue_run(
        &p.store,
        &out.run_id,
        &pinned("b"),
        CancellationToken::new(),
    )
    .await
    .expect_err("another Accounts file");

    let words = refused.to_string();
    assert!(
        words.contains("this Mac's Accounts file is not the one run")
            && words.contains(&"a".repeat(64))
            && words.contains(&"b".repeat(64)),
        "{words}"
    );
}
