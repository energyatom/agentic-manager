//! Shared rig of epic 4 story 22's tests, "A reviewer sees the producing
//! step's inputs" (AD-42 *Reviewer sees the producing step's inputs* and
//! *Reviewer's reach*, AD-36, AD-10, AD-43; both amended 2026-12-05).
//! Included by path next to `support/mod.rs` (as `crate::support`),
//! `support/handoff.rs` (as `crate::handoff`) and `support/review.rs` (as
//! `crate::review`).
//!
//! The shape: an earlier step [`BEFORE`] hands its output `next` to the
//! producing step [`PRODUCER`], which may declare the table [`TABLE`]
//! (rows put in place by an earlier run of another workflow). The producer
//! hands its output into a person's gate [`GATE`] under a review. A review
//! is shown the producer's own journaled edges of the kinds `handoff` and
//! `rows`, each in its own fence labelled `input:<edge label>`, after the
//! held payload. A named document (AD-42's third kind) comes with its read
//! site and its tests in epic 7 story 2 (owner, 2026-12-05).
//!
//! The API these helpers pin (tester, 2026-12-05; the plan's Code Map, with
//! the field and command names the plan leaves open decided here):
//!
//! ```text
//! am_engine::review_inputs::{REVIEW_TEXT_MAX_BYTES, Reach, ShownKind, Shown, shown_inputs}
//! REVIEW_TEXT_MAX_BYTES: usize = 1_048_576
//! Reach { seat: String, team: String, tables: BTreeSet<String> }
//! ShownKind::{HandOff, Rows}                       // Debug, Clone, Copy, PartialEq, Eq, Ord
//! Shown { producer: String, parts: Vec<UntrustedData>, kinds: BTreeSet<ShownKind>, bytes: usize }
//!     // bytes: the inputs' text bytes only (not the payload's)
//! shown_inputs(&Reader, &StepRow, &Reach) -> Result<Result<Shown, String>, StoreError>
//! ReviewPlan { .., team: String, reach: Reach }
//! VerdictRow { .., shown_attempt: Option<String>, shown_kinds: Option<String>, shown_bytes: Option<i64> }
//!     // shown_kinds: the sorted kinds joined by "," ("handoff,rows"); "" when none
//! ```
#![allow(dead_code)]

use std::path::Path;
use std::sync::Arc;

use am_domain::rows::DeclaredTable;
use am_domain::{ChatRequest, LlmProvider, Part, UntrustedContent};
use am_engine::run::{HandOffPlan, Limits, ReviewPlan, RunOutcome, RunPlan, StepPlan, run_plan};
use am_store::{HandOffPayload, RowRecord, StepInput, VerdictRow};
use am_testkit::{FakeLlm, ScriptedTurn};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::handoff::*;
use crate::review::*;
use crate::support::*;

/// What the earlier step says (its output, the producer's `next` input).
pub const BEFORE_SAYS: &str = "The earlier step's finding: canary-before-4e22.";
/// The workflow of the runs that put rows in place (not
/// [`SEND_WF`], so the reviewed run stays the one run of its workflow).
pub const FILL_WF: &str = "fill";
/// The return note a reviewer gives.
pub const NOTE: &str = "Name the source of every figure, canary-note-4e22.";

/// The label of the fence a producer's edge `edge` is shown in.
pub fn input_label(edge: &str) -> String {
    format!("input:{edge}")
}

/// The label of a row's edge (and its producer-side fence).
pub fn row_label(row: &RowRecord) -> String {
    format!("row:{}/{}@{}", row.table_id, row.row_id, row.version)
}

/// The row data `{ref, title}` with `title` holding `canary`.
pub fn titled(reference: &str, canary: &str) -> Value {
    json!({ "ref": reference, "title": canary })
}

async fn run_fill(p: &Project, steps: Vec<StepPlan>) -> RunOutcome {
    let fill = RunPlan {
        workflow: FILL_WF.into(),
        ..plan(steps)
    };
    run_plan(&p.store, owner(), "manual", &fill, CancellationToken::new())
        .await
        .unwrap()
}

/// A run of [`FILL_WF`] whose one step (of `decl`'s team, Tables on,
/// declaring `decl`) inserts `rows` one per turn into `decl`, starting on
/// an empty table. Returns the table's rows.
pub async fn fill_table(p: &Project, decl: DeclaredTable, rows: &[Value]) -> Vec<RowRecord> {
    let mut turns: Vec<ScriptedTurn> = rows
        .iter()
        .map(|d| {
            ScriptedTurn::text("recording")
                .tool_call("table_write", &insert_into(&decl.id, d.clone()).to_string())
        })
        .collect();
    turns.push(ScriptedTurn::text("recorded"));
    let n = rows.len() as u32 + 2;
    let key = format!("fill-{}", decl.id);
    let filler = StepPlan {
        grants: tables_on(),
        seat_team: decl.team.clone(),
        table: Some(decl.clone()),
        limits: Limits {
            iterations: n,
            tool_calls: n,
            ..Limits::default()
        },
        ..step(&key, Arc::new(FakeLlm::new(turns)))
    };
    let outcome = run_fill(p, vec![filler]).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let all = rows_of(&p.db, &decl.id);
    assert_eq!(all.len(), rows.len(), "{} rows in {}", rows.len(), decl.id);
    all
}

/// [`fill_table`] on [`TABLE`] (`entries`, team [`TEAM`]).
pub async fn fill_rows(p: &Project, rows: &[Value]) -> Vec<RowRecord> {
    fill_table(p, entries(), rows).await
}

/// The reviewer seat's plan of team `team` (the support's
/// [`reviewer_step`] with its team changed).
pub fn reviewer_of_team(from: &str, provider: Arc<dyn LlmProvider>, team: &str) -> StepPlan {
    StepPlan {
        seat_team: team.into(),
        ..reviewer_step(from, provider)
    }
}

/// An AI review of `from` by [`CHECKER`] of `team` on `checker`, reaching
/// `tables`.
pub fn ai_review_reaching(
    from: &str,
    checker: Arc<dyn LlmProvider>,
    team: &str,
    tables: &[&str],
    max_returns: u32,
) -> ReviewPlan {
    ReviewPlan {
        team: team.into(),
        reviewer: Some(reviewer_of_team(from, checker.clone(), team)),
        reach: reach(CHECKER, team, tables),
        ..ai_review(from, checker, max_returns, None)
    }
}

/// A same-team AI review of `from` (matrix row 1): [`CHECKER`] of
/// [`TEAM`], reaching [`TABLE`].
pub fn same_team_review(from: &str, checker: Arc<dyn LlmProvider>, max_returns: u32) -> ReviewPlan {
    ai_review_reaching(from, checker, TEAM, &[TABLE], max_returns)
}

/// A person's review of `from` reaching `tables`.
pub fn person_review_reaching(from: &str, tables: &[&str]) -> ReviewPlan {
    ReviewPlan {
        reach: reach(PERSON, TEAM, tables),
        ..person_review(from, 2, None)
    }
}

/// The run [`BEFORE`] (on `before`) → `producer` → [`GATE`] (a person's
/// gate in [`OTHER_TEAM`]), the producer's output handed into the gate
/// under `review`.
pub fn flow_with_before(
    before: Arc<dyn LlmProvider>,
    producer: StepPlan,
    review: ReviewPlan,
) -> RunPlan {
    let hand_off: HandOffPlan = into_step(PRODUCER, GATE, &[OTHER_TEAM], HandOffPayload::Output);
    with_review(
        plan(vec![
            step(BEFORE, before),
            producer,
            received(gate(GATE, never())),
        ]),
        hand_off,
        review,
    )
}

/// The run `producer` → [`GATE`], the producer the first step (no `next`
/// input), under `review`.
pub fn flow_first(producer: StepPlan, review: ReviewPlan) -> RunPlan {
    with_review(
        plan(vec![producer, received(gate(GATE, never()))]),
        into_step(PRODUCER, GATE, &[OTHER_TEAM], HandOffPayload::Output),
        review,
    )
}

/// The label and text of an untrusted part.
pub fn untrusted(part: &Part) -> Option<(String, String)> {
    match part {
        Part::Untrusted(d) => Some((
            d.label().to_string(),
            match d.content() {
                UntrustedContent::Text(t) => t.clone(),
                UntrustedContent::File(f) => f.name.clone(),
            },
        )),
        _ => None,
    }
}

/// The text of the payload part labelled `payload` (trusted or fenced).
pub fn payload_text(request: &ChatRequest, payload: &str) -> String {
    let parts = user_parts(request);
    let found = labelled_parts(&parts, payload);
    assert_eq!(found.len(), 1, "one payload part `{payload}`: {parts:#?}");
    match &found[0] {
        Part::Trusted(t) => t.text().to_string(),
        other => untrusted(other).expect("a payload part").1,
    }
}

/// The review request's first user message, cut at its payload part
/// labelled `payload`: asserts every part before it is an instruction, and
/// returns every part after it, each as `(label, text)` when it is a
/// fenced text (panics on any other part after the payload).
pub fn after_payload(request: &ChatRequest, payload: &str) -> Vec<(String, String)> {
    let parts = user_parts(request);
    let at = parts
        .iter()
        .position(|p| match p {
            Part::Trusted(t) => t.label() == payload,
            Part::Untrusted(d) => d.label() == payload,
            _ => false,
        })
        .unwrap_or_else(|| panic!("the payload part `{payload}`: {parts:#?}"));
    for p in &parts[..at] {
        assert!(
            matches!(p, Part::Instruction(_)),
            "only instructions before the payload: {p:#?}"
        );
    }
    parts[at + 1..]
        .iter()
        .map(|p| {
            untrusted(p).unwrap_or_else(|| {
                panic!("after the payload only fenced inputs: {p:#?}\nin {parts:#?}")
            })
        })
        .collect()
}

/// The labels of [`after_payload`].
pub fn shown_labels(request: &ChatRequest, payload: &str) -> Vec<String> {
    after_payload(request, payload)
        .into_iter()
        .map(|(l, _)| l)
        .collect()
}

/// The producer attempt's journaled edges of the shown kinds, in
/// journal order.
pub fn shown_edges(j: &Journal, producer: &str) -> Vec<StepInput> {
    j.inputs_of(producer)
        .into_iter()
        .filter(|i| {
            matches!(
                i.kind.as_str(),
                "step_output" | "branch_output" | "handoff" | "row"
            )
        })
        .collect()
}

/// [`shown_edges`] as the labels a review shows them under.
pub fn expected_labels(j: &Journal, producer: &str) -> Vec<String> {
    shown_edges(j, producer)
        .iter()
        .map(|e| input_label(&e.label))
        .collect()
}

/// The verdicts of the reviewed run (the one run of [`SEND_WF`]).
pub fn run_verdicts(db: &Path) -> Vec<VerdictRow> {
    verdicts(db, &the_run(db))
}

/// The text bytes of a number written with or without thousands commas.
pub fn names_total(words: &str, n: u64) -> bool {
    let plain = n.to_string();
    let mut grouped = String::new();
    for (i, c) in plain.chars().enumerate() {
        if i > 0 && (plain.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    words.contains(&plain) || words.contains(&grouped)
}

/// A string of exactly `n` bytes that starts with `tag`.
pub fn sized(tag: &str, n: usize) -> String {
    assert!(n >= tag.len());
    let mut s = String::with_capacity(n);
    s.push_str(tag);
    while s.len() < n {
        s.push('x');
    }
    s
}
