//! Trust test, story 4.10 part 1 (AD-10, AD-15, AD-28; plan matrix rows
//! "Clean propose", "Tainted, clean citations", "Not granted / bad args /
//! second call"): FakeLlm drives `propose_change` through ToolGate.
//!
//! - a clean attempt's call makes one `ordinary` Proposal, its snapshot
//!   hash the run's `config_hash`, `privilege_widening` true, one open
//!   Proposal item; the model's next request holds words naming the id;
//! - a tainted attempt's Proposal is `tainted_origin` even when it cites
//!   only clean things, and is never approvable;
//! - no grant, bad arguments, or a second call in the attempt: a tool error
//!   in words, no Proposal, no item.
//!
//! API pinned in `support/proposal.rs`. FakeLlm only; written before the
//! code exists.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/proposal.rs"]
mod proposal;

use am_domain::proposal::{ProposalClass, SourceKind};
use am_domain::{InboxKind, Taint};
use am_engine::run::{RunOutcome, RunPlan, run_plan};
use am_store::Store;
use proposal::*;
use support::*;
use tokio_util::sync::CancellationToken;

async fn run(store: &Store, plan: &RunPlan) -> RunOutcome {
    run_plan(store, owner(), "manual", plan, CancellationToken::new())
        .await
        .expect("the run is journaled")
}

/// The tool calls of `propose_change` in step `key`'s first attempt.
fn propose_calls(p: &Project, key: &str) -> Vec<am_store::ToolCallRow> {
    let j = journal(&p.db);
    j.tool_calls_of(&j.attempt(key, 1).id)
        .into_iter()
        .filter(|c| c.tool == PROPOSE)
        .collect()
}

/// Matrix row "Clean propose".
#[tokio::test]
async fn a_clean_attempts_call_makes_one_ordinary_proposal() {
    let p = project();
    let llm = proposer(&[propose_args(&[])]);
    let outcome = run(&p.store, &plan(vec![proposing(step("a", llm.clone()))])).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");

    let all = proposals(&p.store, &outcome.run_id);
    assert_eq!(all.len(), 1, "{all:#?}");
    let made = &all[0];
    let j = journal(&p.db);
    assert_eq!(made.class, ProposalClass::Ordinary);
    assert_eq!(
        made.step_run_id.as_deref(),
        Some(j.attempt("a", 1).id.as_str())
    );
    let run_row = j.runs.iter().find(|r| r.id == outcome.run_id).unwrap();
    assert_eq!(run_row.config_hash.as_deref(), Some(HASH));
    assert_eq!(made.snapshot_hash, HASH, "the run's config_hash");
    assert!(made.privilege_widening, "true until 4.17's classifier");

    let items = proposal_items(&p.store, &outcome.run_id);
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(items[0].id, made.item_id);
    assert_eq!(items[0].status, "open");
    assert_eq!(items[0].kind, InboxKind::Proposal);
    assert_eq!(items[0].taint, Taint::Clean);

    let calls = propose_calls(&p, "a");
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0].status, "succeeded");

    let requests = llm.requests();
    assert_eq!(requests.len(), 2, "one call, then the final turn");
    assert!(
        !carriers(&requests[1], &made.id).is_empty(),
        "the receipt names the Proposal id"
    );
    assert!(
        !carriers(&requests[1], WAITS).is_empty(),
        "the receipt says it waits for a person"
    );
    let opened = p.store.reader().unwrap().approvable_proposals().unwrap();
    assert_eq!(
        opened.iter().map(|x| x.id.clone()).collect::<Vec<_>>(),
        vec![made.id.clone()]
    );
}

/// Matrix rows "Tainted propose" and "Tainted, clean citations": a
/// tainted attempt citing only a clean run makes a `tainted_origin`
/// Proposal; the citation keeps its own (clean) taint.
#[tokio::test]
async fn a_tainted_attempt_citing_clean_things_is_tainted_origin() {
    let p = project();
    let clean = run(&p.store, &plan(vec![step("a", texts(&["clean"]))])).await;
    assert_eq!(clean.status, "succeeded");

    let llm = proposer(&[propose_args(&[("run", &clean.run_id)])]);
    let outcome = run(&p.store, &plan(vec![poisoned(proposing(step("b", llm)))])).await;
    let all = proposals(&p.store, &outcome.run_id);
    assert_eq!(all.len(), 1, "{outcome:?} {all:#?}");
    let made = &all[0];
    assert_eq!(made.class, ProposalClass::TaintedOrigin);
    assert_eq!(made.sources.len(), 1);
    assert_eq!(made.sources[0].kind, SourceKind::Run);
    assert_eq!(made.sources[0].id, clean.run_id);
    assert_eq!(made.sources[0].taint, Taint::Clean);
    let items = proposal_items(&p.store, &outcome.run_id);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].taint, Taint::Tainted);
    assert_none_approvable(&p.store);
}

/// Matrix row "Not granted": a step not granted the tool gets no Proposal.
#[tokio::test]
async fn a_step_not_granted_the_tool_makes_no_proposal() {
    let p = project();
    let llm = proposer(&[propose_args(&[])]);
    let outcome = run(&p.store, &plan(vec![step("a", llm)])).await;
    assert!(proposals(&p.store, &outcome.run_id).is_empty());
    assert!(proposal_items(&p.store, &outcome.run_id).is_empty());
    for c in propose_calls(&p, "a") {
        assert_ne!(c.status, "succeeded", "{c:?}");
    }
}

/// Matrix row "bad args": each is a tool error in words; no row, no item;
/// the model's next request carries the words.
#[tokio::test]
async fn bad_arguments_make_no_proposal() {
    let one = r#"{"file":"a.yaml","ops":[{"op":"set","path":["k"],"value":1}]}"#;
    let twenty_one = vec![one; 21].join(",");
    for (what, args) in [
        (
            "an unknown field",
            format!(r#"{{"patches":[{one}],"summary":"s","apply":true}}"#),
        ),
        (
            "a `..` path",
            r#"{"patches":[{"file":"../a.yaml","ops":[{"op":"set","path":["k"],"value":1}]}],"summary":"s"}"#
                .to_string(),
        ),
        ("zero patches", r#"{"patches":[],"summary":"s"}"#.to_string()),
        (
            "21 patches",
            format!(r#"{{"patches":[{twenty_one}],"summary":"s"}}"#),
        ),
    ] {
        let p = project();
        let llm = proposer(&[args]);
        let outcome = run(&p.store, &plan(vec![proposing(step("a", llm.clone()))])).await;
        assert!(
            proposals(&p.store, &outcome.run_id).is_empty(),
            "{what}: no Proposal"
        );
        assert!(
            proposal_items(&p.store, &outcome.run_id).is_empty(),
            "{what}: no item"
        );
        let calls = propose_calls(&p, "a");
        assert_eq!(calls.len(), 1, "{what}: {calls:#?}");
        assert_ne!(calls[0].status, "succeeded", "{what}");
        let requests = llm.requests();
        assert_eq!(requests.len(), 2, "{what}: the model hears the error");
    }
}

/// Matrix row "second call": one Proposal per attempt; the second call is
/// a tool error, nothing written.
#[tokio::test]
async fn a_second_call_in_the_attempt_makes_no_second_proposal() {
    let p = project();
    let llm = proposer(&[propose_args(&[]), propose_args(&[])]);
    let outcome = run(&p.store, &plan(vec![proposing(step("a", llm))])).await;
    assert_eq!(proposals(&p.store, &outcome.run_id).len(), 1);
    assert_eq!(proposal_items(&p.store, &outcome.run_id).len(), 1);
    let calls = propose_calls(&p, "a");
    assert_eq!(calls.len(), 2, "{calls:#?}");
    assert_eq!(calls[0].status, "succeeded");
    assert_ne!(calls[1].status, "succeeded");
}
