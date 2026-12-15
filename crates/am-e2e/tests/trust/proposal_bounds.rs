//! Trust test, story 4.33a (DR-369, creation half; owner, 2026-12-15:
//! size bounds at creation too): a `propose_change` call over a bound is a
//! tool error in words the model is shown, and nothing is written: no
//! Proposal, no item, the call `failed`. The bounds: 50 ops in a patch,
//! 200 in all, 64 KiB per value, 256 KiB for all patches, 256 bytes per
//! path segment, no file path component starting with `.`.
//!
//! API pinned in `support/proposal.rs`. FakeLlm only; written before the
//! code.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/proposal.rs"]
mod proposal;

use am_engine::run::run_plan;
use proposal::*;
use serde_json::{Value, json};
use support::*;
use tokio_util::sync::CancellationToken;

fn with_patches(patches: Value) -> String {
    json!({"patches": patches, "summary": "A bounded change."}).to_string()
}

fn over_bounds() -> Vec<(&'static str, String)> {
    let op = |i: usize| json!({"op": "set", "path": ["k", format!("v{i}")], "value": i});
    let ops = |n: usize| (0..n).map(op).collect::<Vec<_>>();
    vec![
        (
            "ops per patch",
            with_patches(json!([{"file": "seats/a.yaml", "ops": ops(51)}])),
        ),
        (
            "value size",
            with_patches(
                json!([{"file": "seats/a.yaml", "ops": [{"op": "set", "path": ["k"], "value": "x".repeat(65_537)}]}]),
            ),
        ),
        (
            "segment size",
            with_patches(
                json!([{"file": "seats/a.yaml", "ops": [{"op": "set", "path": ["s".repeat(257)], "value": 1}]}]),
            ),
        ),
        (
            "dot component",
            with_patches(
                json!([{"file": ".git/config", "ops": [{"op": "set", "path": ["core"], "value": 1}]}]),
            ),
        ),
    ]
}

#[tokio::test]
async fn an_over_bound_call_is_a_tool_error_and_writes_nothing() {
    for (what, args) in over_bounds() {
        let p = project();
        let llm = proposer(&[args]);
        let outcome = run_plan(
            &p.store,
            owner(),
            "manual",
            &plan(vec![proposing(step("a", llm.clone()))]),
            CancellationToken::new(),
        )
        .await
        .expect("the run is journaled");
        assert_eq!(
            outcome.status, "succeeded",
            "{what}: the step goes on: {outcome:?}"
        );
        assert!(proposals(&p.store, &outcome.run_id).is_empty(), "{what}");
        assert!(
            proposal_items(&p.store, &outcome.run_id).is_empty(),
            "{what}"
        );
        let j = journal(&p.db);
        let calls: Vec<_> = j
            .tool_calls_of(&j.attempt("a", 1).id)
            .into_iter()
            .filter(|c| c.tool == PROPOSE)
            .collect();
        assert_eq!(calls.len(), 1, "{what}");
        assert_eq!(calls[0].status, "failed", "{what}");
        let requests = llm.requests();
        assert_eq!(requests.len(), 2, "{what}: the model is told, then answers");
        let told = requests[1]
            .messages
            .iter()
            .flat_map(|m| m.parts.iter())
            .map(part_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(told.contains("not recorded"), "{what}: {told}");
    }
}
