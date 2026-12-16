//! Shared rig of epic 3 story 16's engine tests (review gates by a seat of
//! another department; AD-8, AD-9, AD-10, AD-16, AD-24, AD-27, AD-28,
//! AD-36, AD-40 to AD-42). Included by path next to `support/mod.rs` (as
//! `crate::support`) and `support/handoff.rs` (as `crate::handoff`).
//!
//! Plans are built in code with generic ids (AD-23: no sample id in
//! `crates/`). The shape is the reference flow's end, made generic: a
//! producing step [`PRODUCER`] of team `core` hands its output into the
//! next step [`GATE`], a person's `gate: review` (owner Q4 (a)), and the
//! hand-off is reviewed by [`CHECKER`], a seat of team `side` (the other
//! department), or by a person ([`PERSON`]).
//!
//! The API these helpers pin (tester, 2026-12-02; the plan's "Names the
//! red-run tests compile against"):
//!
//! ```text
//! RunPlan.reviews: Vec<ReviewPlan>
//! ReviewPlan { from_step, seat, team, person, max_returns, timeout: Option<Duration>,
//!              reviewer: Option<StepPlan>, reach: Reach }     // team, reach: story 4.22
//! NewHandOff.review: Option<NewReview>
//! NewReview { seat, team, person, max_returns, timeout_ms: Option<i64> }
//! DeliveryRow.review: Option<String>
//! VerdictRow { id, run_id, producer_step_run_id, review_step_run_id, item_id, delivery_id,
//!              verdict, code, note, branch, actor, taint, return_no, created_at }
//! Reader::{verdicts_of_run, returns_of_gate, review_step_of}
//! StepStatus::WaitingReview ("waiting_review")
//! ScriptedTurn::refusal()
//! ```
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EventSink, Instruction, LlmProvider,
    ModelCapabilities, ProviderError,
};
use am_engine::review_inputs::Reach;
use am_engine::run::{HandOffPlan, ReviewPlan, RunPlan, StepPlan};
use am_store::{DeliveryRow, HandOffPayload, NewReview, Reader, VerdictRow};
use am_testkit::{FakeLlm, ScriptedTurn};

use crate::handoff::*;
use crate::support::*;

/// The producing step (its hand-off is reviewed) and the person's gate it
/// hands into.
pub const PRODUCER: &str = "draft";
pub const GATE: &str = "approve";
/// The step before the producer (its output is the producer's lineage,
/// never the reviewer's).
pub const BEFORE: &str = "earlier";
/// The reviewing seat, in the other department ([`OTHER_TEAM`]).
pub const CHECKER: &str = "seat-check";
/// A person's seat (a Human seat: no model).
pub const PERSON: &str = "seat-person";
/// What the producer's attempts say, in order.
pub const FIRST_DRAFT: &str = "The first draft: canary-draft-one.";
pub const SECOND_DRAFT: &str = "The second draft: canary-draft-two.";
pub const THIRD_DRAFT: &str = "The third draft: canary-draft-three.";
/// The fixed review instruction am-app authors (D4); here authored by the
/// test as am-app would. Story 4.30: it says nothing is "below", as the
/// rigs send it again as the repair, which the store refuses otherwise.
pub const REVIEW_INSTRUCTION: &str = "Review the held hand-off. Reply with one JSON object: {\"verdict\": \"approve\" | \"return\" | \"reject\", \"note\": \"...\"}";

/// The review step's key of producer `from` (D3).
pub fn review_key(from: &str) -> String {
    format!("{from}.review")
}

/// The label a return note carries into the producer's next attempt (D8).
pub fn note_label(from: &str, attempt: i64) -> String {
    format!("review-note:{from}@{attempt}")
}

// ------------------------------------------------------------ verdicts

pub fn approve() -> String {
    r#"{"verdict":"approve"}"#.to_string()
}

pub fn returned(note: &str) -> String {
    serde_json::json!({ "verdict": "return", "note": note }).to_string()
}

pub fn returned_branch(note: &str, branch: &str) -> String {
    serde_json::json!({ "verdict": "return", "note": note, "branch": branch }).to_string()
}

pub fn rejected(note: &str) -> String {
    serde_json::json!({ "verdict": "reject", "note": note }).to_string()
}

// ------------------------------------------------------------ plans

/// The reviewer seat's plan for producer `from`: key `<from>.review`, seat
/// [`CHECKER`] in [`OTHER_TEAM`], its own instruction part, the fixed
/// review instruction, no grant (D6).
pub fn reviewer_step(from: &str, provider: Arc<dyn LlmProvider>) -> StepPlan {
    StepPlan {
        key: review_key(from),
        seat: CHECKER.into(),
        seat_team: OTHER_TEAM.into(),
        system: vec![Instruction::authored(format!(
            "You are the seat {CHECKER}, reviewing work of another department."
        ))],
        instruction: Instruction::authored(REVIEW_INSTRUCTION),
        grants: Default::default(),
        ..step(&review_key(from), provider)
    }
}

/// Story 4.22 (AD-42 "Reviewer's reach"): what the seat `seat` of team
/// `team` may read, as am-app builds it from the run's pinned snapshot:
/// the tables named.
pub fn reach(seat: &str, team: &str, tables: &[&str]) -> Reach {
    Reach {
        seat: seat.into(),
        team: team.into(),
        tables: tables.iter().map(|t| t.to_string()).collect(),
    }
}

/// An AI review of `from` by [`CHECKER`] on `provider`. Its reach is
/// what team [`OTHER_TEAM`] owns: the table [`OTHER_TABLE`] (no grant to
/// [`TABLE`]).
pub fn ai_review(
    from: &str,
    provider: Arc<dyn LlmProvider>,
    max_returns: u32,
    timeout: Option<Duration>,
) -> ReviewPlan {
    ReviewPlan {
        from_step: from.into(),
        seat: CHECKER.into(),
        team: OTHER_TEAM.into(),
        person: false,
        max_returns,
        timeout,
        reviewer: Some(reviewer_step(from, provider)),
        reach: reach(CHECKER, OTHER_TEAM, &[OTHER_TABLE]),
        repair: None,
    }
}

/// A person's review of `from` (seat [`PERSON`], team [`TEAM`]). Its
/// reach is what team [`TEAM`] owns: the table [`TABLE`].
pub fn person_review(from: &str, max_returns: u32, timeout: Option<Duration>) -> ReviewPlan {
    ReviewPlan {
        from_step: from.into(),
        seat: PERSON.into(),
        team: TEAM.into(),
        person: true,
        max_returns,
        timeout,
        reviewer: None,
        reach: reach(PERSON, TEAM, &[TABLE]),
        repair: None,
    }
}

/// The pinned declaration of `review` (the store's half).
pub fn declared(review: &ReviewPlan) -> NewReview {
    NewReview {
        seat: review.seat.clone(),
        team: review.team.clone(),
        person: review.person,
        max_returns: review.max_returns,
        timeout_ms: review.timeout.map(|t| t.as_millis() as i64),
    }
}

/// `hand_off` reviewed by `review`.
pub fn reviewed(mut hand_off: HandOffPlan, review: &ReviewPlan) -> HandOffPlan {
    hand_off.declared.review = Some(declared(review));
    hand_off
}

/// `base` with `hand_off` reviewed by `review` (both halves of the plan).
pub fn with_review(base: RunPlan, hand_off: HandOffPlan, review: ReviewPlan) -> RunPlan {
    RunPlan {
        hand_offs: vec![reviewed(hand_off, &review)],
        reviews: vec![review],
        ..base
    }
}

/// The run [`PRODUCER`] (on `producer`) → [`GATE`] (a person's gate in
/// [`OTHER_TEAM`]), the producer's output handed into the gate and
/// reviewed by `review`.
pub fn gated_flow(producer: Arc<dyn LlmProvider>, review: ReviewPlan) -> RunPlan {
    with_review(
        plan(vec![
            step(PRODUCER, producer),
            received(gate(GATE, never())),
        ]),
        into_step(PRODUCER, GATE, &[OTHER_TEAM], HandOffPayload::Output),
        review,
    )
}

/// [`gated_flow`] with an AI review by [`CHECKER`] on `checker`.
pub fn ai_flow(
    producer: Arc<dyn LlmProvider>,
    checker: Arc<dyn LlmProvider>,
    max_returns: u32,
) -> RunPlan {
    gated_flow(producer, ai_review(PRODUCER, checker, max_returns, None))
}

/// A scripted model whose turns are `turns` in order (the last repeats).
pub fn says_in_turn(turns: &[String]) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(
        turns
            .iter()
            .map(|t| ScriptedTurn::text(t.as_str()))
            .collect(),
    ))
}

/// The producer's three drafts.
pub fn drafts() -> Arc<FakeLlm> {
    texts(&[FIRST_DRAFT, SECOND_DRAFT, THIRD_DRAFT])
}

// ------------------------------------------------------------ the journal

/// The verdicts of run `run`, in commit order.
pub fn verdicts(db: &Path, run: &str) -> Vec<VerdictRow> {
    Reader::open(db).unwrap().verdicts_of_run(run).unwrap()
}

/// The one run of the plan's workflow `wf`.
pub fn the_run(db: &Path) -> String {
    sender_run(db).id
}

/// The deliveries of run `run` from step `from`, in commit order.
pub fn deliveries_from(db: &Path, run: &str, from: &str) -> Vec<DeliveryRow> {
    deliveries(db, run)
        .into_iter()
        .filter(|d| d.from_step == from)
        .collect()
}

/// Every Failure item of the journal.
pub fn failures(j: &Journal) -> Vec<am_store::InboxItemRow> {
    j.items
        .iter()
        .filter(|i| i.kind == am_domain::InboxKind::Failure)
        .cloned()
        .collect()
}

/// The review step attempts of producer `from`, in attempt order.
pub fn reviews_of(j: &Journal, from: &str) -> Vec<am_store::StepRow> {
    j.attempts(&review_key(from))
}

/// No step `key` ever started (no row, or a row still queued).
pub fn never_started(j: &Journal, key: &str) -> bool {
    j.attempts(key).iter().all(|s| s.started_at.is_none())
}

// ------------------------------------------------------------ a watching model

/// What the journal held when a [`Watch`] model was called.
#[derive(Debug, Clone)]
pub struct Seen {
    pub journal: Journal,
    /// Every delivery of every run.
    pub deliveries: Vec<DeliveryRow>,
    /// Every verdict of every run.
    pub verdicts: Vec<VerdictRow>,
    /// The deliveries `pending_hand_offs` would deliver.
    pub pending: usize,
}

/// A provider that reads the journal (deliveries and verdicts too) through
/// its own read-only connection when it is called, then plays its
/// `FakeLlm`'s next turn.
pub struct Watch {
    pub db: PathBuf,
    pub llm: Arc<FakeLlm>,
    seen: Mutex<Vec<Seen>>,
}

impl Watch {
    pub fn new(db: &Path, llm: Arc<FakeLlm>) -> Arc<Watch> {
        Arc::new(Watch {
            db: db.to_path_buf(),
            llm,
            seen: Mutex::new(Vec::new()),
        })
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    pub fn requests(&self) -> Vec<ChatRequest> {
        self.llm.requests()
    }

    pub fn calls(&self) -> usize {
        self.llm.calls()
    }
}

impl LlmProvider for Watch {
    fn reports_off_this_mac(&self, model: &str) -> bool {
        self.llm.reports_off_this_mac(model)
    }
    fn account_id(&self) -> String {
        "watch".into()
    }
    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.llm.capabilities(model)
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        self.llm.check_file_parts(request)
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let journal = journal(&self.db);
        let reader = Reader::open(&self.db).unwrap();
        let mut deliveries = Vec::new();
        let mut verdicts = Vec::new();
        for run in &journal.runs {
            deliveries.extend(reader.deliveries_of_run(&run.id).unwrap());
            verdicts.extend(reader.verdicts_of_run(&run.id).unwrap());
        }
        let pending = reader.pending_hand_offs().unwrap().len();
        self.seen.lock().unwrap().push(Seen {
            journal,
            deliveries,
            verdicts,
            pending,
        });
        self.llm.stream(request, cancel, sink)
    }
}
