//! Shared rig of story 4.10's Proposal trust tests (part 1). Needs
//! `../engine/support/mod.rs` as `crate::support`.
//!
//! The API these tests pin (tester, 2026-12-15; the plan's Code Map):
//!
//! ```text
//! tool name "propose_change" (am_engine::toolgate::PROPOSE_CHANGE): offered to a step
//!     granted it; `run_plan` / `run_plan_with_tools` attach the store's ProposalWriter
//!     with the plan's `config_hash` (tooling_for, both branches)
//! the model's receipt: untrusted engine words naming the Proposal id and
//!     "waits for a person"
//! am_store::Reader::proposals(run_id) -> Result<Vec<ProposalRow>, StoreError>
//! am_store::Reader::approvable_proposals() -> Result<Vec<ProposalRow>, StoreError>
//! am_store::ProposalRow { id, item_id, run_id, step_run_id, class: ProposalClass,
//!     privilege_widening: bool, sources: Vec<ProposalSource { kind, id, taint }>,
//!     snapshot_hash: String, .. }
//! ```
#![allow(dead_code)]

use std::sync::Arc;

use am_domain::InboxKind;
use am_engine::run::StepPlan;
use am_store::{InboxItemRow, ProposalRow, Store};
use am_testkit::{FakeLlm, ScriptedTurn};
use serde_json::{Value, json};

/// The tool's name.
pub const PROPOSE: &str = "propose_change";
/// What the model says once its call is answered.
pub const PROPOSED: &str = "I proposed a change.";
/// The receipt's words.
pub const WAITS: &str = "waits for a person";

/// `step` granted `propose_change` (besides its own grants).
pub fn proposing(step: StepPlan) -> StepPlan {
    let mut grants = step.grants.clone();
    grants.insert(PROPOSE.into());
    StepPlan { grants, ..step }
}

/// Good arguments citing `sources` (`(kind, id)`).
pub fn propose_args(sources: &[(&str, &str)]) -> String {
    let sources: Vec<Value> = sources
        .iter()
        .map(|(k, id)| json!({"kind": k, "id": id}))
        .collect();
    json!({
        "patches": [{"file": "seats/a-seat.yaml", "ops": [
            {"op": "set", "path": ["limits", "max_turns"], "value": 3}
        ]}],
        "summary": "Raise the turn cap to three.",
        "sources": sources,
    })
    .to_string()
}

/// A model that calls `propose_change` with each of `args`, one per turn,
/// then says [`PROPOSED`].
pub fn proposer(args: &[String]) -> Arc<FakeLlm> {
    let mut turns: Vec<ScriptedTurn> = args
        .iter()
        .map(|a| ScriptedTurn::text("").tool_call(PROPOSE, a))
        .collect();
    turns.push(ScriptedTurn::text(PROPOSED));
    Arc::new(FakeLlm::new(turns))
}

/// The run's Proposals.
pub fn proposals(store: &Store, run: &str) -> Vec<ProposalRow> {
    store.reader().unwrap().proposals(run).unwrap()
}

/// The run's Proposal items.
pub fn proposal_items(store: &Store, run: &str) -> Vec<InboxItemRow> {
    store
        .reader()
        .unwrap()
        .inbox_items(run)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == InboxKind::Proposal)
        .collect()
}

/// No Proposal anywhere in the store is approvable.
pub fn assert_none_approvable(store: &Store) {
    let open = store.reader().unwrap().approvable_proposals().unwrap();
    assert!(open.is_empty(), "approvable: {open:#?}");
}
