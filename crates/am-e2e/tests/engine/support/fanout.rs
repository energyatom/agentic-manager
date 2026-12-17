//! Shared rig of epic 3 story 14's engine and trust tests (parallel
//! fan-out and fan-in; AD-8, AD-9, AD-19, AD-20, AD-27, AD-40). Included by
//! path, next to `support/mod.rs` (which it uses as `crate::support`), from
//! the `fanout_*` engine targets and the `taint_fanout` and
//! `rule_15_inbox_fan_in` trust targets only.
//!
//! The plans are built in code with generic ids (AD-23: no sample id in
//! `crates/`): a run of `first` (one seat), `spread` (a fan-out over
//! [`SEATS`], one script per seat) and, when it has one, `gather` (the
//! fan-in on its own seat). A branch's plan is a `StepPlan` keyed `spread`
//! whose `seat` is the branch key; the fan-out's entry in `RunPlan.steps`
//! is the first branch's plan, and `RunPlan.fan_outs` holds the rest (D18).
//!
//! The engine API these helpers pin (tester, 2026-12-02; the plan's "Names
//! the red-run tests compile against"):
//!
//! ```text
//! RunPlan.fan_outs: Vec<FanOutPlan>
//! FanOutPlan { step: String, branches: Vec<StepPlan>, max_parallel: u32, join: Option<JoinPlan> }
//! JoinPlan { fan_in: String, wait: JoinWait, need: u32, timeout: Duration,
//!            on_branch_failure: BranchFailure, missing_notes: Vec<MissingNote>,
//!            branch_lines: Vec<(String, Instruction)> }
//! MissingNote { seat: String, reason: MissingReason, text: Instruction }
//! MissingReason::{TimedOut, Failed, CancelledAtQuorum}
//! am_engine::run::{JoinWait::{All, Quorum}, BranchFailure::{Fail, Continue, Ask}}
//! RunOutcome.status: "waiting_human" at a fan-in Question; "cancelled" for a stop
//! ```
#![allow(dead_code)]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EventSink, HumanActor, Instruction,
    LlmProvider, ModelCapabilities, ProviderError, QuestionChoice, REVIEWER_HAT,
};
use am_engine::run::{
    BranchFailure, FanOutPlan, JoinPlan, JoinWait, MissingNote, MissingReason, RunOutcome, RunPlan,
    StepPlan, run_plan,
};
use am_store::{Reader, StepRow, Store};
use am_testkit::{FakeLlm, ScriptedTurn};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::support::*;

/// The fan-out step, its fan-in and the step before them.
pub const FIRST: &str = "first";
pub const FAN: &str = "spread";
pub const FAN_IN: &str = "gather";
/// The three branch seats, in declared order (not sorted).
pub const SEATS: [&str; 3] = ["seat-one", "seat-two", "seat-three"];
/// Four seats for the table writes (the sample update workflow's shape: no fan-in).
pub const FOUR: [&str; 4] = ["seat-north", "seat-east", "seat-south", "seat-west"];
/// A join timeout shorter than the engine's per-call limit (180 s), so a
/// hanging branch is still running at the deadline.
pub const TIMEOUT: Duration = Duration::from_secs(60);
/// What `first` says; each branch receives it as its `step_output` input.
pub const FIRST_SAYS: &str = "The material every branch works on.";

/// What branch `seat` says when it succeeds.
pub fn says(seat: &str) -> String {
    format!("The finding of {seat}: all clear.")
}

/// What the fan-in says.
pub const GATHERED: &str = "The branches agree.";

// ------------------------------------------------------------ models

/// A model that answers `text` once (then repeats it).
pub fn answers(text: &str) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![ScriptedTurn::text(text)]))
}

/// A model that never answers until cancelled.
pub fn hangs() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![ScriptedTurn::hang()]))
}

/// A model that fails with a non-transient error (HTTP 400), so the branch
/// fails once its chain (here: no fallback) is spent.
pub fn fails() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![failing_turn()]))
}

pub fn failing_turn() -> ScriptedTurn {
    ScriptedTurn::fail(ProviderError::Http {
        status: 400,
        body: "bad request".into(),
        retry_after_ms: None,
    })
}

/// A model that answers `text` after `delay` (paused time).
pub fn slow(text: &str, delay: Duration) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![ScriptedTurn::text(text).delay(delay)]))
}

// ------------------------------------------------------------ plans

/// The plan of branch `seat` of `spread` on `provider`: its own seat (the
/// branch key), its own system part, the shared instruction. A provider on
/// the testkit's one default Account (`fake`) is given an Account of its
/// own (`fake-<seat>`), so the branches run in parallel as they would on
/// separate Accounts (AD-19 keys the limiter by Account; a local Account
/// takes one call at a time, matrix row 17). A test that shares an Account
/// on purpose names it (F22).
pub fn branch(seat: &str, provider: Arc<dyn LlmProvider>) -> StepPlan {
    let provider: Arc<dyn LlmProvider> = if provider.account_id() == "fake" {
        Arc::new(OwnAccount {
            account: format!("fake-{seat}"),
            inner: provider,
        })
    } else {
        provider
    };
    StepPlan {
        seat: seat.into(),
        system: vec![Instruction::authored(format!("You are the seat {seat}."))],
        ..step(FAN, provider)
    }
}

/// The fan-in `gather` on `provider`, on its own seat.
pub fn fan_in(provider: Arc<dyn LlmProvider>) -> StepPlan {
    step(FAN_IN, provider)
}

/// The words of a missing branch's reason (AD-27, Q3).
pub fn reason_words(reason: MissingReason) -> &'static str {
    match reason {
        MissingReason::TimedOut => "timed out",
        MissingReason::Failed => "failed",
        MissingReason::CancelledAtQuorum => "cancelled at quorum",
    }
}

/// The fixed missing-branch line (owner Q3): config id and fixed words.
pub fn missing_line(seat: &str, reason: MissingReason) -> String {
    format!("branch:{seat} gave no output: {}", reason_words(reason))
}

/// Every missing note of `seats`: one per seat and reason, as am-app builds
/// them (here with the same fixed words).
pub fn notes(seats: &[&str]) -> Vec<MissingNote> {
    let mut out = Vec::new();
    for seat in seats {
        for reason in [
            MissingReason::TimedOut,
            MissingReason::Failed,
            MissingReason::CancelledAtQuorum,
        ] {
            out.push(MissingNote {
                seat: seat.to_string(),
                reason,
                text: Instruction::authored(missing_line(seat, reason)),
            });
        }
    }
    out
}

/// The join of `gather` over `seats`: `wait` with `need`, `policy`, timeout
/// [`TIMEOUT`].
pub fn join_of(seats: &[&str], wait: JoinWait, need: u32, policy: BranchFailure) -> JoinPlan {
    JoinPlan {
        fan_in: FAN_IN.into(),
        wait,
        need,
        timeout: TIMEOUT,
        on_branch_failure: policy,
        missing_notes: notes(seats),
        branch_lines: seats
            .iter()
            .map(|s| {
                let line = format!("A return may name the branch key `{s}`.");
                (s.to_string(), Instruction::authored(line))
            })
            .collect(),
    }
}

/// Wait for every branch, failing on a branch failure.
pub fn all(seats: &[&str]) -> JoinPlan {
    join_of(
        seats,
        JoinWait::All,
        seats.len() as u32,
        BranchFailure::Fail,
    )
}

/// A run of `first` (on [`FIRST_SAYS`]), the fan-out `spread` over
/// `branches` (at most `max_parallel` at once) and, with a join, the
/// fan-in `fan_in` (when `None`, the fan-out is the last step: D10).
pub fn fan_plan(
    branches: Vec<StepPlan>,
    max_parallel: u32,
    join: Option<(JoinPlan, StepPlan)>,
) -> RunPlan {
    let mut steps = vec![step(FIRST, answers(FIRST_SAYS)), branches[0].clone()];
    let join = join.map(|(j, gather)| {
        steps.push(gather);
        j
    });
    RunPlan {
        fan_outs: vec![FanOutPlan {
            step: FAN.into(),
            branches,
            max_parallel,
            join,
        }],
        ..plan(steps)
    }
}

/// The three [`SEATS`] on `models` (in order), with the fan-in on `gather`
/// joined by `join`, `max_parallel` 4.
pub fn three(
    models: [Arc<dyn LlmProvider>; 3],
    join: JoinPlan,
    gather: Arc<dyn LlmProvider>,
) -> RunPlan {
    let branches: Vec<StepPlan> = SEATS
        .iter()
        .zip(models)
        .map(|(seat, m)| branch(seat, m))
        .collect();
    fan_plan(branches, 4, Some((join, fan_in(gather))))
}

pub async fn run(p: &Project, plan: &RunPlan) -> RunOutcome {
    run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .expect("the run is journaled")
}

pub async fn run_on(store: &Store, plan: &RunPlan) -> RunOutcome {
    run_plan(store, owner(), "manual", plan, CancellationToken::new())
        .await
        .expect("the run is journaled")
}

// ------------------------------------------------------------ the journal

/// Every attempt of branch `seat`, in attempt order.
pub fn branch_attempts(j: &Journal, seat: &str) -> Vec<StepRow> {
    j.attempts(FAN)
        .into_iter()
        .filter(|s| s.branch_key.as_deref() == Some(seat))
        .collect()
}

/// The latest attempt of branch `seat`.
pub fn branch_row(j: &Journal, seat: &str) -> StepRow {
    branch_attempts(j, seat)
        .last()
        .cloned()
        .unwrap_or_else(|| panic!("no branch {seat}: {:#?}", j.steps))
}

/// The latest attempt of the fan-in.
pub fn gather_row(j: &Journal) -> StepRow {
    j.attempts(FAN_IN)
        .last()
        .cloned()
        .unwrap_or_else(|| panic!("no fan-in: {:#?}", j.steps))
}

/// The texts of the fan-in's own prompt parts (`call_seq` 0) in the step
/// slot that hold a missing-branch line.
pub fn missing_lines(j: &Journal, fan_in: &str) -> Vec<String> {
    j.parts_of(fan_in)
        .into_iter()
        .filter(|p| p.call_seq == 0 && p.slot == am_store::PromptSlot::Step)
        .filter_map(|p| p.text)
        .filter(|t| t.contains("gave no output"))
        .collect()
}

/// The labels of the fan-in's own prompt parts that name a branch.
pub fn branch_labels(j: &Journal, fan_in: &str) -> Vec<String> {
    j.labels_of(fan_in)
        .into_iter()
        .filter(|l| l.starts_with("branch:"))
        .collect()
}

/// The person who answers at the Inbox.
pub fn reviewer() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

/// A person answers the fan-in Question `item` with `choice`.
pub fn answer(store: &Store, item: &str, choice: QuestionChoice) {
    store
        .writer()
        .answer_question(reviewer(), item, choice, None)
        .unwrap_or_else(|e| panic!("answer {choice:?}: {e}"));
}

/// The three choices of a fan-in Question, in order.
pub fn fan_in_choices() -> Vec<QuestionChoice> {
    vec![
        QuestionChoice::ContinueWithFinished,
        QuestionChoice::RetryBranches,
        QuestionChoice::FailRun,
    ]
}

/// No call of `run` is open and no reservation is left `reserved`.
pub fn assert_nothing_open(db: &Path, run: &str) {
    let reader = Reader::open(db).unwrap();
    let calls = reader.calls_for_run(run).unwrap();
    assert!(calls.iter().all(|c| c.settled), "no call open: {calls:#?}");
    let ledger = reader.ledger_for_run(run).unwrap();
    assert!(
        ledger.iter().all(|l| l.state != "reserved"),
        "no reservation open: {ledger:#?}"
    );
}

// ------------------------------------------------------------ a timed model

/// One call a [`Timed`] model served: when it started and ended (tokio
/// time) and how many branch attempts were `running` in the journal when
/// it started.
#[derive(Debug, Clone)]
pub struct Span {
    pub started: Instant,
    pub ended: Option<Instant>,
    pub running: usize,
}

/// A model on its own Account id (the limiter's key, AD-19) that records
/// each call's span, then plays its `FakeLlm`.
pub struct Timed {
    account: String,
    db: Option<std::path::PathBuf>,
    llm: Arc<FakeLlm>,
    spans: Arc<Mutex<Vec<Span>>>,
}

impl Timed {
    pub fn new(account: &str, llm: Arc<FakeLlm>) -> Arc<Timed> {
        Arc::new(Timed {
            account: account.into(),
            db: None,
            llm,
            spans: Arc::new(Mutex::new(Vec::new())),
        })
    }

    /// [`Timed::new`], counting the running branches in `db` at each call.
    pub fn watching(account: &str, llm: Arc<FakeLlm>, db: &Path) -> Arc<Timed> {
        Arc::new(Timed {
            account: account.into(),
            db: Some(db.to_path_buf()),
            llm,
            spans: Arc::new(Mutex::new(Vec::new())),
        })
    }

    pub fn spans(&self) -> Vec<Span> {
        self.spans.lock().unwrap().clone()
    }

    pub fn calls(&self) -> usize {
        self.llm.calls()
    }
}

impl LlmProvider for Timed {
    fn reports_off_this_mac(&self, model: &str) -> bool {
        self.llm.reports_off_this_mac(model)
    }
    fn account_id(&self) -> String {
        self.account.clone()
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
        let running = self
            .db
            .as_ref()
            .map(|db| {
                journal(db)
                    .steps
                    .iter()
                    .filter(|s| s.step_key == FAN && s.status == "running")
                    .count()
            })
            .unwrap_or(0);
        let index = {
            let mut spans = self.spans.lock().unwrap();
            spans.push(Span {
                started: Instant::now(),
                ended: None,
                running,
            });
            spans.len() - 1
        };
        let spans = self.spans.clone();
        let inner = self.llm.stream(request, cancel, sink);
        Box::pin(async move {
            let out = inner.await;
            spans.lock().unwrap()[index].ended = Some(Instant::now());
            out
        })
    }
}

/// A provider played under an Account id of its own (see [`branch`]).
pub struct OwnAccount {
    account: String,
    inner: Arc<dyn LlmProvider>,
}

impl LlmProvider for OwnAccount {
    fn reports_off_this_mac(&self, model: &str) -> bool {
        self.inner.reports_off_this_mac(model)
    }
    fn account_id(&self) -> String {
        self.account.clone()
    }
    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.inner.capabilities(model)
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        self.inner.check_file_parts(request)
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        self.inner.stream(request, cancel, sink)
    }
}

/// Every span of `models`, sorted by start.
pub fn spans_of(models: &[&Arc<Timed>]) -> Vec<Span> {
    let mut all: Vec<Span> = models.iter().flat_map(|m| m.spans()).collect();
    all.sort_by_key(|s| s.started);
    all
}

/// The most spans open at one instant.
pub fn most_at_once(spans: &[Span]) -> usize {
    let mut most = 0;
    for s in spans {
        let at = s.started;
        let open = spans
            .iter()
            .filter(|o| o.started <= at && o.ended.is_none_or(|e| e > at))
            .count();
        most = most.max(open);
    }
    most
}
