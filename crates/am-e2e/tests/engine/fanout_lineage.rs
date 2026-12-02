//! Epic 3 story 14, lineage edges of a fan-in (AD-43, AD-27, AD-40; D17;
//! plan F31): lineage is computed from `step_inputs`, so the fan-in's start
//! journals one `branch_output` input per finished branch (from that branch
//! attempt, labelled `branch:<seat>`, with its taint) and one
//! `branch_missing` input per missing branch (from its latest attempt, with
//! the same label); each branch journals the shared `step_output` input of
//! the step before the fan-out.
//!
//! The rig is `support/fanout.rs`. FakeLlm only. Written before the run
//! graph exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/fanout.rs"]
mod fanout;

use std::sync::Arc;

use am_domain::{LlmProvider, Taint};
use am_engine::run::{BranchFailure, JoinWait};
use fanout::*;
use support::*;

/// F31 (D17): `continue` at a quorum of 2 with `seat-two` failing: the
/// fan-in's inputs are `branch_output` from
/// `seat-one`'s and `seat-three`'s attempts and `branch_missing` from
/// `seat-two`'s, each labelled `branch:<seat>` and carrying its producer's
/// committed taint; each branch's one input is `step_output` from `first`.
/// Nothing is stored twice: no input carries a text.
#[tokio::test(start_paused = true)]
async fn the_fan_in_journals_one_branch_output_edge_per_finished_branch_and_one_missing_edge_per_missing_branch()
 {
    let p = project();
    let models: [Arc<dyn LlmProvider>; 3] =
        [answers(&says(SEATS[0])), fails(), answers(&says(SEATS[2]))];
    let plan = three(
        models,
        join_of(&SEATS, JoinWait::Quorum, 2, BranchFailure::Continue),
        answers(GATHERED),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let first = j.attempt(FIRST, 1);
    for seat in SEATS {
        let b = branch_row(&j, seat);
        let inputs = j.inputs_of(&b.id);
        assert_eq!(inputs.len(), 1, "{seat}: {inputs:#?}");
        assert_eq!(inputs[0].kind, "step_output");
        assert_eq!(inputs[0].from_step_run.as_deref(), Some(first.id.as_str()));
    }
    let g = gather_row(&j);
    let inputs = j.inputs_of(&g.id);
    let mut shape: Vec<(String, String, Option<String>)> = inputs
        .iter()
        .map(|i| (i.kind.clone(), i.label.clone(), i.from_step_run.clone()))
        .collect();
    shape.sort_by(|a, b| a.1.cmp(&b.1));
    let id = |seat: &str| Some(branch_row(&j, seat).id);
    let mut want = vec![
        (
            "branch_output".to_string(),
            format!("branch:{}", SEATS[0]),
            id(SEATS[0]),
        ),
        (
            "branch_missing".to_string(),
            format!("branch:{}", SEATS[1]),
            id(SEATS[1]),
        ),
        (
            "branch_output".to_string(),
            format!("branch:{}", SEATS[2]),
            id(SEATS[2]),
        ),
    ];
    want.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(shape, want, "{inputs:#?}");
    for i in &inputs {
        assert_eq!(i.taint, Taint::Clean, "{i:?}");
        assert_eq!(i.from_item, None);
        assert_eq!(i.from_row, None);
    }
}
