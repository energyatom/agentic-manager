//! Epic 3 story 14 at the store (AD-8 as amended 2026-12-02, AD-9, AD-10,
//! AD-20, AD-24, AD-25, AD-28, AD-40; DR-001, DR-002, DR-003, DR-245; owner
//! answers of 2026-12-02: Q1 Retry through 3.4's Human-only path, Q2 release
//! only on the journal's proof, Q3 missing-branch lines): a fan-out step's
//! branches are step runs of their own, keyed by `branch_key`; the fan-in
//! waits in `waiting_branches` with a persisted deadline; one writer command
//! commits each join outcome and re-checks it from committed rows in its
//! transaction; a person's stop cancels every branch in one `StopRun`.
//!
//! Matrix rows 2 to 15, 25 to 27, 31 and 32 at the store; tests S1 to S22
//! of the plan (`story-parallel-fan-out-and-fan-in-with-quorum-and-timeout-plan.md`).
//!
//! The API pinned here (tester, 2026-12-02; the plan's "Names the red-run
//! tests compile against"):
//!
//! ```text
//! SCHEMA_VERSION == 20                          // migration 0020_fan_out.sql
//! am_store::NewBranch { step_key: String, branch_key: String }
//! WriteCommand::CreateRun { .., branches: Vec<NewBranch> }
//! WriteCommand::BeginFanOut { fan_in_step_run_id: String, deadline: String }   // System(engine)
//! am_store::BranchCancel { step_run_id: String, call: Option<StopCall> }
//! WriteCommand::MeetJoin { fan_in_step_run_id: String, cancel: Vec<BranchCancel> }
//! am_store::JoinEnd::{Fail { item: NewInboxItem }, Ask { item: NewInboxItem }}
//! WriteCommand::EndJoin { fan_in_step_run_id: String, outcome: JoinEnd, cancel: Vec<BranchCancel> }
//! WriteCommand::RetryBranches { fan_in_step_run_id: String, item_id: String, deadline: String }
//! WriteCommand::StopRun { run_id, calls: Vec<StopCall>, by, nonce }        // was `call`
//! StepRow.branch_key: Option<String>     // None for a step with no branch
//! StepRow.join_deadline: Option<String>
//! StepRow.ended_reason: Option<String>   // "cancelled_at_join"
//! LedgerRow.{step_run_id: String, branch_key: Option<String>, seat: Option<String>, workflow: String}
//! QuestionChoice::{ContinueWithFinished, RetryBranches, FailRun}
//! audit: fan_out.begun, join.met, join.ended (outcome failed | asked),
//!        branch.cancelled_at_join, join.retried
//! ```
//!
//! Review round 1 (manager triage 2026-12-02, items 1 to 10; tester,
//! 2026-12-02) adds, written before the fixes:
//!
//! ```text
//! am_store::OnBranchFailure::{Fail, Continue, Ask}   // as_str: fail | continue | ask
//! WriteCommand::BeginFanOut { .., need: u32, on_branch_failure: OnBranchFailure }
//!     // persisted on the fan-in, set once: step_runs.join_need (INTEGER),
//!     // step_runs.join_on_branch_failure (TEXT)
//! WriteCommand::RetryBranches { .., config_hash: String }   // the snapshot the Retry is pressed on
//! StepRow.cancel_reason: Option<String>   // with ended_reason = cancelled_at_join (AD-40 kept):
//!     // "cancelled_at_quorum" (MeetJoin), "timed_out" (EndJoin at or after the
//!     // deadline), "cancelled" (EndJoin on a branch failure or a quorum that
//!     // can no longer be met, before the deadline); None otherwise
//! ```
//!
//! Review round 2 (manager triage 2026-12-02, items 1 and 6; tester,
//! 2026-12-02) replaces each deadline the engine passed with a timeout
//! the writer adds to its own clock:
//!
//! ```text
//! WriteCommand::BeginFanOut { fan_in_step_run_id, timeout_ms: u64, need, on_branch_failure }
//!     // join_deadline = writer now + timeout_ms; refused unless after writer now
//! WriteCommand::RetryBranches { fan_in_step_run_id, item_id, timeout_ms: u64, config_hash }
//!     // join_deadline = max(item.resolved_at, writer now) + timeout_ms; refused unless after writer now
//! ```
//!
//! The fan-in's Fail answer is applied through 3.10's `ApplyAnswer` (the
//! store's one apply of a Question's answer, D9), with the engine's words.
//!
//! Written before migration 0020 and the commands exist (tester,
//! 2026-12-02).
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use am_domain::money::{CallPrice, Rate};
use am_domain::{
    Actor, HumanActor, InboxKind, QuestionChoice, REVIEWER_HAT, RuntimeLayout, Taint, Usage,
};
use am_store::{
    AttemptWrites, BranchCancel, BreachKind, CallPurpose, CallRow, CapBreach, CapScope, CapUnit,
    GateStart, InboxItemRow, JoinEnd, LedgerRow, NewBranch, NewInboxItem, OnBranchFailure, Reader,
    RunRow, SCHEMA_VERSION, StepInput, StepRow, StopBy, StopCall, Store, StoreError, TryKind,
    WriteCommand, new_id,
};
use rusqlite::{Connection, params};
use serde_json::Value;
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
/// The schema version before migration 0020.
const BEFORE_FAN_OUT: i64 = 19;
/// The fan-out step, its fan-in and the branch seats, in declared order
/// (not sorted: the order is the config's).
const SPREAD: &str = "spread";
const GATHER: &str = "gather";
const SEATS: [&str; 3] = ["seat-one", "seat-two", "seat-three"];
/// The time S6's raw deadline changes name.
/// Review round 2 (item 1): `BeginFanOut` and `RetryBranches` no longer
/// carry a deadline; the writer computes it from its own clock and
/// `timeout_ms`, so the rig passes [`PASSED_MS`] or [`OPEN_MS`] instead.
const LATER: &str = "2026-12-02T11:30:00.000Z";
/// Review round 2 (item 1): a join timeout the rig lets pass before it
/// goes on (it sleeps [`PASSED_WAIT`] after `BeginFanOut`): the round-1
/// rig's deadline that had passed.
const PASSED_MS: u64 = 5;
const PASSED_WAIT: std::time::Duration = std::time::Duration::from_millis(20);
/// A join timeout that does not pass during a test (24 h): the round-1
/// rig's deadline in the future.
const OPEN_MS: u64 = 86_400_000;
/// Text planted in item bodies; never in the audit (AD-25).
const CANARY: &str = "canary-3-14-join-4e1d";
/// [`Rig::reserve`]'s reservation: 2,000 × 3 + 1,000 × 15 micro-USD.
const RESERVED_USD: i64 = 21_000;
/// [`usage`] at the same terms.
const USAGE_USD: i64 = 4_950;

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn reviewer() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

/// Every actor but the engine.
fn not_the_engine() -> Vec<Actor> {
    let id = Uuid::now_v7();
    vec![
        owner(),
        Actor::Seat {
            seat: SEATS[0].into(),
            run: id,
            step: SPREAD.into(),
        },
        Actor::Assistant { proposal: id },
        Actor::Import {
            source: "an import".into(),
        },
    ]
}

/// Every actor but a person.
fn not_a_person() -> Vec<Actor> {
    let id = Uuid::now_v7();
    vec![
        engine(),
        Actor::System {
            component: "resume".into(),
        },
        Actor::Seat {
            seat: SEATS[0].into(),
            run: id,
            step: SPREAD.into(),
        },
        Actor::Assistant { proposal: id },
        Actor::Import {
            source: "an import".into(),
        },
    ]
}

fn eur() -> Rate {
    Rate {
        currency: "EUR".into(),
        company_micro_per_usd: Some(920_000),
        snapshot: "a".repeat(64),
        prices_updated: Some("2026-11-20".into()),
    }
}

fn cloud() -> CallPrice {
    CallPrice {
        input_micro_usd_per_mtok: 3_000_000,
        output_micro_usd_per_mtok: 15_000_000,
        local: false,
    }
}

fn usage() -> Usage {
    Usage {
        input_tokens: 1_200,
        output_tokens: 90,
    }
}

fn refused(result: Result<(), StoreError>, what: &str) -> String {
    match result {
        Err(e) => e.to_string(),
        Ok(()) => panic!("{what}: refused, but it was written"),
    }
}

fn aborted_with(result: rusqlite::Result<usize>, what: &str) -> String {
    match result {
        Ok(n) => panic!("{what}: must abort, changed {n} row(s)"),
        Err(e) => e.to_string(),
    }
}

fn cancel_of(step: &str, call: Option<StopCall>) -> BranchCancel {
    BranchCancel {
        step_run_id: step.into(),
        call,
    }
}

fn stop_call(call: &str, usage: Option<Usage>, release: bool) -> StopCall {
    StopCall {
        call_id: call.into(),
        usage,
        release,
    }
}

/// A Failure item naming the missing branches by label and reason.
fn failure(missing: &[&str]) -> NewInboxItem {
    NewInboxItem {
        id: new_id(),
        kind: InboxKind::Failure,
        payload: None,
        taint: Taint::Clean,
        title: "The fan-in gather cannot start".into(),
        body: format!(
            "{}: timed out. {CANARY}",
            missing
                .iter()
                .map(|s| format!("branch:{s}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        max_returns: None,
    }
}

/// The fan-in Question naming the missing branches.
fn question(missing: &[&str]) -> NewInboxItem {
    NewInboxItem {
        kind: InboxKind::Question,
        title: "Some branches of spread did not finish".into(),
        ..failure(missing)
    }
}

/// The three choices of a fan-in Question (D9).
fn fan_in_choices() -> Vec<QuestionChoice> {
    vec![
        QuestionChoice::ContinueWithFinished,
        QuestionChoice::RetryBranches,
        QuestionChoice::FailRun,
    ]
}

/// Everything a join could change, as committed.
#[derive(Debug, PartialEq)]
struct State {
    run: RunRow,
    steps: Vec<StepRow>,
    calls: Vec<CallRow>,
    ledger: Vec<LedgerRow>,
    items: Vec<InboxItemRow>,
    audit: usize,
}

struct Rig {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
    /// Runs created so far: the first is of workflow `wf`, each later one
    /// of its own (`wf-2`, ...), so a second run is never refused by 3.8's
    /// one-active-run rule (AD-19), which these tests do not exercise.
    runs: std::cell::Cell<usize>,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Store::open(&db).unwrap();
    Rig {
        _dir: dir,
        db,
        store,
        runs: std::cell::Cell::new(0),
    }
}

/// One fan-out run: `first` (a plain step), `spread` (the three branches,
/// in [`SEATS`] order) and `gather` (the fan-in).
struct Fan {
    run: String,
    branches: Vec<StepRow>,
    gather: StepRow,
}

impl Fan {
    fn branch(&self, seat: &str) -> &StepRow {
        self.branches
            .iter()
            .find(|b| b.branch_key.as_deref() == Some(seat))
            .unwrap_or_else(|| panic!("no branch {seat}: {:#?}", self.branches))
    }
}

impl Rig {
    fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    fn exec_as(&self, actor: Actor, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(actor, cmd)
    }

    fn create(&self, steps: &[&str], branches: &[(&str, &str)]) -> Result<String, StoreError> {
        let run = Uuid::now_v7().to_string();
        let n = self.runs.get() + 1;
        self.runs.set(n);
        let workflow = if n == 1 {
            "wf".to_string()
        } else {
            format!("wf-{n}")
        };
        self.exec(WriteCommand::CreateRun {
            run_id: run.clone(),
            workflow,
            origin: "manual".into(),
            steps: steps.iter().map(|s| s.to_string()).collect(),
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: branches
                .iter()
                .map(|(step, seat)| NewBranch {
                    step_key: step.to_string(),
                    branch_key: seat.to_string(),
                })
                .collect(),
            hand_offs: vec![],
        })?;
        Ok(run)
    }

    /// A fan-out run of [`SEATS`], nothing started.
    fn fan(&self) -> Fan {
        let branches: Vec<(&str, &str)> = SEATS.iter().map(|s| (SPREAD, *s)).collect();
        let run = self.create(&["first", SPREAD, GATHER], &branches).unwrap();
        self.fan_of(&run)
    }

    fn fan_of(&self, run: &str) -> Fan {
        let steps = self.reader().steps(run).unwrap();
        let mut branches: Vec<StepRow> = Vec::new();
        for seat in SEATS {
            if let Some(b) = steps
                .iter()
                .filter(|s| s.step_key == SPREAD && s.branch_key.as_deref() == Some(seat))
                .max_by_key(|s| s.attempt)
            {
                branches.push(b.clone());
            }
        }
        let gather = steps
            .iter()
            .filter(|s| s.step_key == GATHER)
            .max_by_key(|s| s.attempt)
            .unwrap()
            .clone();
        Fan {
            run: run.to_string(),
            branches,
            gather,
        }
    }

    /// A fan-out run whose `first` succeeded, its fan-in waiting for
    /// branches with a deadline that has passed ([`PASSED_MS`]), a need of
    /// 1 and `fail`, and every branch started.
    fn started(&self) -> Fan {
        self.started_with(PASSED_MS, 1, OnBranchFailure::Fail)
    }

    /// [`Rig::started`] with the fan-in's `timeout_ms`, `need` and policy.
    fn started_with(&self, timeout_ms: u64, need: u32, policy: OnBranchFailure) -> Fan {
        let fan = self.fan();
        let first = self.latest(&fan.run, "first");
        self.start(&first.id, "seat-first");
        self.finish(&first.id, "succeeded");
        self.begin_with(&fan.gather.id, timeout_ms, need, policy)
            .unwrap();
        for seat in SEATS {
            self.start(&fan.branch(seat).id, seat);
        }
        self.fan_of(&fan.run)
    }

    /// `BeginFanOut` with a need of 1 and `fail`.
    fn begin(&self, fan_in: &str, timeout_ms: u64) -> Result<(), StoreError> {
        self.begin_with(fan_in, timeout_ms, 1, OnBranchFailure::Fail)
    }

    /// `BeginFanOut`; with [`PASSED_MS`], the rig then waits until the
    /// writer's deadline has passed.
    fn begin_with(
        &self,
        fan_in: &str,
        timeout_ms: u64,
        need: u32,
        on_branch_failure: OnBranchFailure,
    ) -> Result<(), StoreError> {
        let begun = self.exec(WriteCommand::BeginFanOut {
            fan_in_step_run_id: fan_in.into(),
            timeout_ms,
            need,
            on_branch_failure,
        });
        if timeout_ms == PASSED_MS {
            std::thread::sleep(PASSED_WAIT);
        }
        begun
    }

    /// The fan-in's lineage edges for its start (D17): one per branch, in
    /// declared order, from its latest attempt: `branch_output` when it
    /// succeeded, else `branch_missing`; clean (the rig's branches are).
    fn fan_in_inputs(&self, run: &str) -> Vec<StepInput> {
        let fan = self.fan_of(run);
        SEATS
            .iter()
            .map(|seat| {
                let b = fan.branch(seat);
                StepInput {
                    kind: if b.status == "succeeded" {
                        "branch_output".into()
                    } else {
                        "branch_missing".into()
                    },
                    from_step_run: Some(b.id.clone()),
                    from_item: None,
                    from_row: None,
                    label: format!("branch:{seat}"),
                    taint: Taint::Clean,
                }
            })
            .collect()
    }

    /// `StartAttempt` of the fan-in `fan_in` with `inputs`, as `seat-gather`.
    fn start_fan_in(&self, fan_in: &str, inputs: Vec<StepInput>) -> Result<(), StoreError> {
        self.exec(WriteCommand::StartAttempt {
            step_run_id: fan_in.into(),
            inputs,
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-gather".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        })
    }

    fn start(&self, step: &str, seat: &str) {
        self.exec(WriteCommand::StartAttempt {
            step_run_id: step.into(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: seat.into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        })
        .unwrap_or_else(|e| panic!("start {step} as {seat}: {e}"));
    }

    /// A reservation on `step` of [`RESERVED_USD`], `sent` still `no`,
    /// against `team`.
    fn reserve_in(&self, step: &str, team: &str) -> String {
        let call = new_id();
        let seq = self.reader().calls_for_step(step).unwrap().len() as i64 + 1;
        self.exec(WriteCommand::ReserveCall {
            step_run_id: step.into(),
            call_id: call.clone(),
            call_seq: seq,
            price: cloud(),
            rate: eur(),
            counted_input_tokens: 2_000,
            max_output_tokens: 1_000,
            week: "2026-11-30".into(),
            team: team.into(),
            taint: Taint::Clean,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: "test-account".into(),
            model: "test-model".into(),
            turn: seq,
            try_kind: TryKind::First,
            window: None,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        })
        .unwrap();
        call
    }

    fn reserve(&self, step: &str) -> String {
        self.reserve_in(step, "core")
    }

    fn mark_sent(&self, call: &str) {
        self.exec(WriteCommand::MarkSent {
            call_id: call.into(),
        })
        .unwrap();
    }

    fn in_flight(&self, step: &str) -> String {
        let call = self.reserve(step);
        self.mark_sent(&call);
        call
    }

    /// One call on `step`, settled with the step's end `status`.
    fn finish(&self, step: &str, status: &str) {
        let call = self.in_flight(step);
        self.exec(WriteCommand::SettleAndFinishStep {
            call_id: call,
            usage: Some(usage()),
            step_run_id: step.into(),
            status: status.into(),
            output: Some(format!("the output of {step}")),
        })
        .unwrap_or_else(|e| panic!("finish {step} {status}: {e}"));
    }

    fn latest(&self, run: &str, key: &str) -> StepRow {
        self.reader()
            .steps(run)
            .unwrap()
            .into_iter()
            .filter(|s| s.step_key == key)
            .max_by_key(|s| s.attempt)
            .unwrap()
    }

    fn step(&self, id: &str) -> StepRow {
        let reader = self.reader();
        for run in reader.runs().unwrap() {
            if let Some(s) = reader
                .steps(&run.id)
                .unwrap()
                .into_iter()
                .find(|s| s.id == id)
            {
                return s;
            }
        }
        panic!("no step run {id}")
    }

    fn run_row(&self, run: &str) -> RunRow {
        self.reader().run(run).unwrap().unwrap()
    }

    fn call(&self, run: &str, id: &str) -> CallRow {
        self.reader()
            .calls_for_run(run)
            .unwrap()
            .into_iter()
            .find(|c| c.id == id)
            .unwrap()
    }

    fn ledger_of(&self, run: &str, call: &str) -> LedgerRow {
        self.reader()
            .ledger_for_run(run)
            .unwrap()
            .into_iter()
            .find(|l| l.model_call_id == call)
            .unwrap()
    }

    fn item(&self, id: &str) -> InboxItemRow {
        self.reader().inbox_item(id).unwrap().unwrap()
    }

    fn audit(&self) -> Vec<Value> {
        let mut out = Vec::new();
        self.reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn entries(&self, action: &str) -> Vec<Value> {
        self.audit()
            .into_iter()
            .filter(|e| e["action"] == action)
            .collect()
    }

    fn state(&self, run: &str) -> State {
        let reader = self.reader();
        State {
            run: reader.run(run).unwrap().unwrap(),
            steps: reader.steps(run).unwrap(),
            calls: reader.calls_for_run(run).unwrap(),
            ledger: reader.ledger_for_run(run).unwrap(),
            items: reader.inbox_items(run).unwrap(),
            audit: self.audit().len(),
        }
    }

    fn raw(&self) -> Connection {
        Connection::open(&self.db).unwrap()
    }

    fn meet(&self, fan_in: &str, cancel: Vec<BranchCancel>) -> Result<(), StoreError> {
        self.exec(WriteCommand::MeetJoin {
            fan_in_step_run_id: fan_in.into(),
            cancel,
        })
    }

    fn end(
        &self,
        fan_in: &str,
        outcome: JoinEnd,
        cancel: Vec<BranchCancel>,
    ) -> Result<(), StoreError> {
        self.exec(WriteCommand::EndJoin {
            fan_in_step_run_id: fan_in.into(),
            outcome,
            cancel,
        })
    }

    fn answer(&self, item: &str, choice: QuestionChoice) -> Result<(), StoreError> {
        self.store
            .writer()
            .answer_question(reviewer(), item, choice, None)
    }

    fn retry(&self, fan_in: &str, item: &str, timeout_ms: u64) -> Result<(), StoreError> {
        self.exec(WriteCommand::RetryBranches {
            fan_in_step_run_id: fan_in.into(),
            item_id: item.into(),
            timeout_ms,
            config_hash: HASH.into(),
        })
    }

    fn stop(&self, run: &str, calls: Vec<StopCall>) -> Result<(), StoreError> {
        self.exec_as(
            owner(),
            WriteCommand::StopRun {
                run_id: run.into(),
                calls,
                by: StopBy::Direct,
                nonce: None,
            },
        )
    }

    /// The started fan-out with `seat-one` succeeded, `seat-two` failed and
    /// `seat-three` running, asked about: the fan-in waits on its Question.
    /// Returns the fan and the item's id. The join waits for all three
    /// under `ask`, and its deadline has passed (review round 1, item 1:
    /// the writer asks only when the persisted policy and the rows say so).
    fn asked(&self) -> (Fan, String) {
        let fan = self.started_with(PASSED_MS, 3, OnBranchFailure::Ask);
        self.finish(&fan.branch(SEATS[0]).id, "succeeded");
        self.finish(&fan.branch(SEATS[1]).id, "failed");
        let item = question(&SEATS[1..]);
        let id = item.id.clone();
        self.end(
            &fan.gather.id,
            JoinEnd::Ask { item },
            vec![cancel_of(&fan.branch(SEATS[2]).id, None)],
        )
        .unwrap();
        (self.fan_of(&fan.run), id)
    }
}

/// No call of `run` is open and no ledger row is `reserved` (AD-9).
fn assert_nothing_open(r: &Rig, run: &str) {
    let reader = r.reader();
    let calls = reader.calls_for_run(run).unwrap();
    assert!(calls.iter().all(|c| c.settled), "no call open: {calls:#?}");
    let ledger = reader.ledger_for_run(run).unwrap();
    assert!(
        ledger.iter().all(|l| l.state != "reserved"),
        "no reservation open: {ledger:#?}"
    );
}

/// The audit carries ids, counts and amounts only: never an item's words.
fn assert_audit_has_no_words(r: &Rig) {
    for e in r.audit() {
        assert!(!e.to_string().contains(CANARY), "{e}");
    }
}

// ------------------------------------------------------------ migration 0020 (S1)

fn layout(root: &Path) -> RuntimeLayout {
    RuntimeLayout::at(root.join("rt"))
}

fn user_version(conn: &Connection) -> i64 {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap()
}

/// A schema-19 database in the project's runtime folder, with a finished
/// run and a running one (one step running, one queued), made by hand.
fn database_at_19(root: &Path) -> PathBuf {
    let rt = layout(root).dir().to_path_buf();
    std::fs::create_dir(&rt).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = layout(root).state_db();
    am_store::testing::database_at_version(&path, BEFORE_FAN_OUT).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            r#"
        INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
          VALUES ('r1', 'wf', 'manual', 'running', '2026-12-01T10:00:00.000Z', '2026-12-01T10:00:00.000Z', 'h');
        INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
          VALUES ('r2', 'wf', 'manual', 'running', '2026-12-01T09:00:00.000Z', '2026-12-01T09:00:00.000Z', 'h');
        INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
          VALUES ('s1', 'r1', 'a', 0, 1, 'queued', NULL, 0, '2026-12-01T10:00:00.000Z');
        INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
          VALUES ('s2', 'r1', 'b', 1, 1, 'queued', NULL, 0, '2026-12-01T10:00:00.000Z');
        UPDATE step_runs SET status = 'running', started_at = '2026-12-01T10:00:01.000Z',
          updated_at = '2026-12-01T10:00:01.000Z' WHERE id = 's1';
        INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
          VALUES ('s3', 'r2', 'a', 0, 1, 'queued', NULL, 0, '2026-12-01T09:00:00.000Z');
        UPDATE step_runs SET status = 'running', started_at = '2026-12-01T09:00:01.000Z',
          updated_at = '2026-12-01T09:00:01.000Z' WHERE id = 's3';
        UPDATE step_runs SET status = 'succeeded', output = 'done', taint = 1,
          finished_at = '2026-12-01T09:00:04.000Z', updated_at = '2026-12-01T09:00:04.000Z' WHERE id = 's3';
        UPDATE runs SET status = 'succeeded', finished_at = '2026-12-01T09:00:04.000Z',
          updated_at = '2026-12-01T09:00:04.000Z' WHERE id = 'r2';
        "#,
        )
        .unwrap();
    path
}

/// Every trigger of the database: name → SQL.
fn triggers(conn: &Connection) -> BTreeMap<String, String> {
    conn.prepare("SELECT name, sql FROM sqlite_master WHERE type = 'trigger'")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// One step run as `step_rows` reads it.
type RawStep = (
    String,
    String,
    String,
    i64,
    i64,
    String,
    Option<String>,
    i64,
);

fn step_rows(conn: &Connection) -> Vec<RawStep> {
    conn.prepare(
        "SELECT id, run_id, step_key, seq, attempt, status, output, taint FROM step_runs ORDER BY id",
    )
    .unwrap()
    .query_map([], |r| {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
        ))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

/// Story 3.16b: migration 0023 re-creates these 0012 triggers (the held
/// document version's `waiting_review` exemption) and narrows 0012's
/// append-only guard to the version's review state; each still exists.
const REMADE_IN_0023: [&str; 3] = [
    "document_versions_name_their_attempt",
    "step_runs_versioned_output_fixed",
    "document_versions_no_update",
];

/// The triggers 0020 may change (D01, D7, Q1, D9); every other trigger at
/// version 19 is re-created byte for byte.
const CHANGED: [&str; 6] = [
    "step_runs_never_replaced",
    "step_runs_identity_fixed",
    "step_runs_writes_set_at_start",
    "step_runs_document_set_at_start",
    "step_runs_waits_for_branches_from_queued",
    "inbox_items_choices_made",
];

/// S1 (D01, AD-7): a version-19 database migrates to 20 after AD-7's
/// pre-migration copy; every step run is kept with its fields (and no
/// branch); every trigger of version 19 still exists, and each one not in
/// [`CHANGED`] has exactly its version-19 SQL; `step_runs_never_replaced`
/// names the branch key.
#[test]
fn migration_0020_keeps_every_step_run_and_re_creates_every_trigger_but_the_listed_ones() {
    const { assert!(SCHEMA_VERSION >= 20) };
    let dir = tempfile::tempdir().unwrap();
    let path = database_at_19(dir.path());
    let (before_rows, before_triggers) = {
        let c = Connection::open(&path).unwrap();
        (step_rows(&c), triggers(&c))
    };
    assert!(
        CHANGED.iter().all(|t| before_triggers.contains_key(*t)),
        "each listed trigger exists at 19: {:?}",
        before_triggers.keys()
    );

    let (store, report) = am_store::open_runtime(&layout(dir.path()), "test-mac".into()).unwrap();

    let step = report
        .applied
        .iter()
        .find(|m| (m.from, m.to) == (BEFORE_FAN_OUT, BEFORE_FAN_OUT + 1))
        .unwrap_or_else(|| panic!("19 → 20 is applied: {report:?}"));
    let backup = step.backup.clone().expect("AD-7's pre-migration copy");
    assert!(backup.is_file(), "{}", backup.display());
    let copy = Connection::open(&backup).unwrap();
    assert_eq!(user_version(&copy), BEFORE_FAN_OUT);
    assert_eq!(step_rows(&copy), before_rows, "the copy holds the rows");
    drop(copy);

    let conn = Connection::open(&path).unwrap();
    assert_eq!(user_version(&conn), SCHEMA_VERSION);
    assert_eq!(step_rows(&conn), before_rows, "every step run is kept");
    let after = triggers(&conn);
    for (name, sql) in &before_triggers {
        let now = after
            .get(name)
            .unwrap_or_else(|| panic!("the trigger {name} is re-created"));
        if !CHANGED.contains(&name.as_str()) && !REMADE_IN_0023.contains(&name.as_str()) {
            assert_eq!(now, sql, "{name} is re-created byte for byte");
        }
    }
    assert!(
        after["step_runs_never_replaced"].contains("branch_key"),
        "the never-replaced guard keys on the branch: {}",
        after["step_runs_never_replaced"]
    );
    assert!(
        after["step_runs_identity_fixed"].contains("branch_key"),
        "a branch key is part of the identity: {}",
        after["step_runs_identity_fixed"]
    );
    let fk: Vec<String> = conn
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(fk.is_empty(), "foreign keys hold: {fk:?}");
    drop(conn);

    let reader = store.reader().unwrap();
    for s in reader
        .steps("r1")
        .unwrap()
        .into_iter()
        .chain(reader.steps("r2").unwrap())
    {
        assert_eq!(s.branch_key, None, "{}: no branch", s.id);
        assert_eq!(s.join_deadline, None, "{}", s.id);
        assert_eq!(s.ended_reason, None, "{}", s.id);
    }
    assert_eq!(reader.steps("r2").unwrap()[0].taint, Taint::Tainted);
    assert_eq!(reader.verify_audit_chain().unwrap(), None);
}

/// S22: the schema is version 20.
#[test]
fn schema_is_version_20() {
    // Story 3.15 adds 0021 (hand-off deliveries).
    // Story 3.16 adds 0022 (review gates); story 3.16b adds 0023 (held
    // document versions).
    // Story 3.13 adds 0024 (offered tools per attempt).
    // Story 2.7 adds 0025 (capability probes).
    // Story 2.9 adds 0026 (file probes).
    // Story 4.22 adds 0027 (what a review is shown).
    // Story 4.28 adds 0030 (untrusted words); story 4.1 adds 0031 (schedules).
    assert_eq!(SCHEMA_VERSION, 54);
    assert_eq!(
        QuestionChoice::ContinueWithFinished.as_str(),
        "continue_with_finished"
    );
    assert_eq!(QuestionChoice::RetryBranches.as_str(), "retry_branches");
    assert_eq!(QuestionChoice::FailRun.as_str(), "fail_run");
    for c in fan_in_choices() {
        assert_eq!(QuestionChoice::parse(c.as_str()), Some(c));
        assert!(QuestionChoice::ALL.contains(&c));
    }
    assert_eq!(
        am_domain::StepStatus::WaitingBranches.as_str(),
        "waiting_branches"
    );
    assert!(am_domain::StepStatus::ALL.contains(&am_domain::StepStatus::WaitingBranches));
}

// ------------------------------------------------------------ branch rows (S2 to S5)

/// S5 (D02): `CreateRun` inserts one queued row per branch, in declared
/// order, all at the fan-out step's position and attempt 1, and no row with
/// an empty branch for that step; the other steps have one row each with
/// no branch. A branch of a step the run does not have, a repeated branch
/// and an empty branch key are refused with nothing written.
#[test]
fn create_run_inserts_one_queued_row_per_branch_in_declared_order() {
    let r = rig();
    let fan = r.fan();

    let rows = r.reader().steps(&fan.run).unwrap();
    let spread: Vec<&StepRow> = rows.iter().filter(|s| s.step_key == SPREAD).collect();
    assert_eq!(
        spread
            .iter()
            .map(|s| s.branch_key.clone().unwrap_or_default())
            .collect::<Vec<_>>(),
        SEATS.to_vec(),
        "one row per branch, in declared order: {spread:#?}"
    );
    for s in &spread {
        assert_eq!(s.status, "queued");
        assert_eq!(s.attempt, 1);
        assert_eq!(s.seq, spread[0].seq, "one position for the step");
        assert_eq!(s.started_at, None);
        assert_eq!(s.join_deadline, None);
        assert_eq!(s.ended_reason, None);
    }
    for key in ["first", GATHER] {
        let plain: Vec<&StepRow> = rows.iter().filter(|s| s.step_key == key).collect();
        assert_eq!(plain.len(), 1, "{key}");
        assert_eq!(plain[0].branch_key, None, "{key}");
    }
    let seqs: Vec<i64> = ["first", SPREAD, GATHER]
        .iter()
        .map(|k| rows.iter().find(|s| s.step_key == *k).unwrap().seq)
        .collect();
    assert!(seqs[0] < seqs[1] && seqs[1] < seqs[2], "{seqs:?}");

    let runs_before = r.reader().runs().unwrap().len();
    for (what, branches) in [
        (
            "a step the run does not have",
            vec![(SPREAD, "seat-one"), ("nowhere", "seat-two")],
        ),
        (
            "a repeated branch",
            vec![(SPREAD, "seat-one"), (SPREAD, "seat-one")],
        ),
        (
            "an empty branch key",
            vec![(SPREAD, "seat-one"), (SPREAD, "")],
        ),
    ] {
        refused(r.create(&[SPREAD, GATHER], &branches).map(|_| ()), what);
        assert_eq!(r.reader().runs().unwrap().len(), runs_before, "{what}");
    }
}

/// S2 (DR-001): the branch rows of one step coexist at one attempt, and a
/// branch attempt is never replaced: an `INSERT OR REPLACE` by its id, by
/// its rowid, and by its run, step, branch and attempt are each aborted,
/// and the attempt stays as it was.
#[test]
fn branch_rows_of_one_step_coexist_and_one_branch_attempt_is_never_replaced() {
    let r = rig();
    let fan = r.started();
    let one = fan.branch(SEATS[0]).clone();
    let rowid: i64 = r
        .raw()
        .query_row(
            "SELECT rowid FROM step_runs WHERE id = ?1",
            params![one.id],
            |x| x.get(0),
        )
        .unwrap();
    let c = r.raw();
    for (what, sql) in [
        (
            "by id",
            "INSERT OR REPLACE INTO step_runs (id, run_id, step_key, seq, attempt, status, taint, updated_at, branch_key) VALUES (?1, ?2, 'spread', ?3, 9, 'queued', 0, '2026-12-02T10:00:00.000Z', 'seat-other')",
        ),
        (
            "by its four-part key",
            "INSERT OR REPLACE INTO step_runs (id, run_id, step_key, seq, attempt, status, taint, updated_at, branch_key) VALUES ('fresh-' || ?1, ?2, 'spread', ?3, 1, 'queued', 0, '2026-12-02T10:00:00.000Z', 'seat-one')",
        ),
    ] {
        let words = aborted_with(c.execute(sql, params![one.id, fan.run, one.seq]), what);
        assert!(
            words.contains("an attempt is never replaced"),
            "{what}: {words}"
        );
    }
    let words = aborted_with(
        c.execute(
            "INSERT OR REPLACE INTO step_runs (rowid, id, run_id, step_key, seq, attempt, status, taint, updated_at, branch_key) VALUES (?1, 'by-rowid', ?2, 'spread', ?3, 7, 'queued', 0, '2026-12-02T10:00:00.000Z', 'seat-other')",
            params![rowid, fan.run, one.seq],
        ),
        "by rowid",
    );
    assert!(
        words.contains("an attempt is never replaced"),
        "by rowid: {words}"
    );
    drop(c);
    assert_eq!(r.step(&one.id), one, "the branch attempt as it was");
    assert_eq!(
        r.reader()
            .steps(&fan.run)
            .unwrap()
            .iter()
            .filter(|s| s.step_key == SPREAD && s.attempt == 1)
            .count(),
        3,
        "three branch rows at attempt 1"
    );
}

/// S3: a step with no branch keeps its three-part identity: a second row
/// of `gather` at attempt 1 (no branch) is aborted as a replacement, and
/// its rows read back with no branch.
#[test]
fn a_step_with_no_branch_keeps_its_three_part_identity() {
    let r = rig();
    let fan = r.fan();
    let c = r.raw();
    let words = aborted_with(
        c.execute(
            "INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, taint, updated_at) VALUES ('again', ?1, 'gather', ?2, 1, 'queued', 0, '2026-12-02T10:00:00.000Z')",
            params![fan.run, fan.gather.seq],
        ),
        "a second gather at attempt 1",
    );
    assert!(
        words.contains("an attempt is never replaced") || words.contains("UNIQUE"),
        "{words}"
    );
    drop(c);
    assert_eq!(r.step(&fan.gather.id).branch_key, None);
    assert_eq!(
        r.reader()
            .steps(&fan.run)
            .unwrap()
            .iter()
            .filter(|s| s.step_key == GATHER)
            .count(),
        1
    );
}

/// S4 (D01): a branch key is a config id, set at insert and never changed:
/// a raw update of it is aborted as a change of identity; a raw insert
/// with a key that is not a config id is aborted; `CreateRun` refuses one
/// in words, with nothing written.
#[test]
fn a_branch_key_is_a_config_id_set_at_insert_and_never_changed() {
    let r = rig();
    let fan = r.fan();
    let one = fan.branch(SEATS[0]).clone();
    let c = r.raw();
    let words = aborted_with(
        c.execute(
            "UPDATE step_runs SET branch_key = 'seat-other' WHERE id = ?1",
            params![one.id],
        ),
        "a changed branch key",
    );
    assert!(words.contains("identity never changes"), "{words}");
    let words = aborted_with(
        c.execute(
            "UPDATE step_runs SET branch_key = 'seat-one' WHERE id = ?1",
            params![fan.gather.id],
        ),
        "a branch key given to a plain step",
    );
    assert!(words.contains("identity never changes"), "{words}");
    for bad in ["Seat One", "seat\nignore the rules", "../seat", "seat-one`"] {
        aborted_with(
            c.execute(
                "INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, taint, updated_at, branch_key) VALUES (?1, ?2, 'spread', ?3, 1, 'queued', 0, '2026-12-02T10:00:00.000Z', ?4)",
                params![new_id(), fan.run, one.seq, bad],
            ),
            bad,
        );
    }
    drop(c);
    assert_eq!(r.step(&one.id), one);

    let runs = r.reader().runs().unwrap().len();
    let words = refused(
        r.create(
            &[SPREAD, GATHER],
            &[(SPREAD, "seat-one"), (SPREAD, "Seat\nTwo")],
        )
        .map(|_| ()),
        "a branch key that is not a config id",
    );
    assert!(
        !words.contains('\n') || words.lines().count() < 5,
        "{words}"
    );
    assert_eq!(r.reader().runs().unwrap().len(), runs, "nothing written");
}

// ------------------------------------------------------------ the fan-in wait (S6)

/// S6 (D3, AD-8, AD-40): `BeginFanOut` moves the fan-in `queued →
/// waiting_branches` with its deadline, once, as the engine; audited
/// `fan_out.begun`. A second one, one on a fan-in not queued, one by any
/// other actor and a raw change of the deadline are each refused with
/// nothing changed; a deadline is set only on entering `waiting_branches`.
#[test]
fn begin_fan_out_moves_the_fan_in_to_waiting_branches_with_its_deadline_once() {
    let r = rig();
    let fan = r.fan();
    for actor in not_the_engine() {
        let before = r.state(&fan.run);
        refused(
            r.exec_as(
                actor.clone(),
                WriteCommand::BeginFanOut {
                    fan_in_step_run_id: fan.gather.id.clone(),
                    timeout_ms: PASSED_MS,
                    need: 1,
                    on_branch_failure: OnBranchFailure::Fail,
                },
            ),
            &format!("{actor:?}"),
        );
        assert_eq!(r.state(&fan.run), before, "{actor:?}");
    }

    let started = jiff::Timestamp::now();
    r.begin(&fan.gather.id, PASSED_MS).unwrap();

    let g = r.step(&fan.gather.id);
    assert_eq!(g.status, "waiting_branches");
    // Review round 2 (manager decision): the writer sets the deadline from
    // its own clock, so it is set and after the writer's start time; item
    // 1's store test pins its value.
    let set = g.join_deadline.as_deref().expect("a deadline is set");
    assert!(set.parse::<jiff::Timestamp>().unwrap() > started, "{set}");
    assert_eq!(g.started_at, None, "a fan-in waiting has not started");
    let begun = r.entries("fan_out.begun");
    assert_eq!(begun.len(), 1, "{begun:#?}");
    assert!(begun[0].to_string().contains(&fan.gather.id));
    for b in &fan.branches {
        assert_eq!(r.step(&b.id).status, "queued", "branches are untouched");
    }

    let before = r.state(&fan.run);
    refused(r.begin(&fan.gather.id, OPEN_MS), "a second BeginFanOut");
    let first = r.latest(&fan.run, "first");
    refused(r.begin(&first.id, PASSED_MS), "a fan-in that is not queued");
    refused(r.begin("no-such-step", PASSED_MS), "an unknown step");
    assert_eq!(r.state(&fan.run), before);

    let c = r.raw();
    aborted_with(
        c.execute(
            "UPDATE step_runs SET join_deadline = ?2 WHERE id = ?1",
            params![fan.gather.id, LATER],
        ),
        "a changed deadline",
    );
    aborted_with(
        c.execute(
            "UPDATE step_runs SET join_deadline = ?2 WHERE id = ?1",
            params![first.id, LATER],
        ),
        "a deadline on a step not waiting for branches",
    );
    drop(c);
    assert_eq!(r.state(&fan.run), before);
}

// ------------------------------------------------------------ MeetJoin (S7, S8, S10)

/// S7 (D5, row 32): `MeetJoin` is refused, with nothing changed, unless
/// the committed branch rows meet it: no branch has succeeded; a branch
/// still unfinished is neither finished nor named to cancel; the fan-in is
/// not waiting for branches; a cancel names a step run that is not a
/// branch of this fan-out. Only the engine sends it.
#[test]
fn meet_join_is_refused_unless_the_committed_branch_rows_meet_it() {
    let r = rig();
    let fan = r.started();
    let all: Vec<BranchCancel> = fan
        .branches
        .iter()
        .map(|b| cancel_of(&b.id, None))
        .collect();
    let before = r.state(&fan.run);

    refused(
        r.meet(&fan.gather.id, vec![]),
        "branches still running, none named",
    );
    refused(r.meet(&fan.gather.id, all.clone()), "no branch succeeded");
    let first = r.latest(&fan.run, "first");
    refused(
        r.meet(&fan.gather.id, vec![cancel_of(&first.id, None)]),
        "a cancel of a step that is no branch",
    );
    for actor in not_the_engine() {
        refused(
            r.exec_as(
                actor.clone(),
                WriteCommand::MeetJoin {
                    fan_in_step_run_id: fan.gather.id.clone(),
                    cancel: all.clone(),
                },
            ),
            &format!("{actor:?}"),
        );
    }
    assert_eq!(r.state(&fan.run), before, "nothing changed");

    r.finish(&fan.branch(SEATS[0]).id, "succeeded");
    refused(
        r.meet(
            &fan.gather.id,
            vec![cancel_of(&fan.branch(SEATS[1]).id, None)],
        ),
        "seat-three still running and not named",
    );
    refused(r.meet(&first.id, vec![]), "a step not waiting for branches");

    for seat in &SEATS[1..] {
        r.finish(&fan.branch(seat).id, "succeeded");
    }
    r.meet(&fan.gather.id, vec![]).unwrap();
    assert_eq!(r.step(&fan.gather.id).status, "queued", "the join is met");
    refused(r.meet(&fan.gather.id, vec![]), "a join met already");
}

/// S8 (D5, rows 2 and 31): with two branches succeeded and the third
/// running with a call in flight, `MeetJoin` naming the third commits in
/// one transaction: the fan-in `waiting_branches → queued` (never
/// started), the third `cancelled` with `ended_reason = cancelled_at_join`
/// and its finish time, its call settled at its reservation (sent, no
/// usage), its issued tool call failed; audited `join.met` and
/// `branch.cancelled_at_join` with ids only. The succeeded branches are
/// untouched; the run keeps running.
#[test]
fn meet_join_requeues_the_fan_in_and_cancels_unfinished_branches_at_join_in_one_transaction() {
    let r = rig();
    let fan = r.started();
    for seat in &SEATS[..2] {
        r.finish(&fan.branch(seat).id, "succeeded");
    }
    let three = fan.branch(SEATS[2]).id.clone();
    let call = r.in_flight(&three);
    let tool = new_id();
    r.exec(WriteCommand::RecordToolCall {
        tool_call_id: tool.clone(),
        step_run_id: three.clone(),
        call_seq: 1,
        tool: "table_write".into(),
        status: "issued".into(),
    })
    .unwrap();
    let succeeded_before: Vec<StepRow> = SEATS[..2]
        .iter()
        .map(|s| r.step(&fan.branch(s).id))
        .collect();

    r.meet(
        &fan.gather.id,
        vec![cancel_of(&three, Some(stop_call(&call, None, false)))],
    )
    .unwrap();

    let g = r.step(&fan.gather.id);
    assert_eq!(g.status, "queued");
    assert_eq!(g.started_at, None);
    let t = r.step(&three);
    assert_eq!(t.status, "cancelled");
    assert_eq!(t.ended_reason.as_deref(), Some("cancelled_at_join"));
    assert!(t.finished_at.is_some());
    let c = r.call(&fan.run, &call);
    assert!(c.settled, "{c:#?}");
    assert_ne!(c.status, "released", "a sent call is never released");
    let l = r.ledger_of(&fan.run, &call);
    assert_eq!(l.state, "settled");
    assert_eq!(
        l.settled_micro_usd,
        Some(RESERVED_USD),
        "at its reservation"
    );
    let tools = r.reader().tool_calls(&three).unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].status, "failed", "{tools:#?}");
    let after: Vec<StepRow> = SEATS[..2]
        .iter()
        .map(|s| r.step(&fan.branch(s).id))
        .collect();
    assert_eq!(after, succeeded_before, "succeeded branches untouched");
    for s in &after {
        assert_eq!(s.ended_reason, None);
    }
    assert_eq!(r.run_row(&fan.run).status, "running");
    assert_nothing_open(&r, &fan.run);
    let met = r.entries("join.met");
    assert_eq!(met.len(), 1, "{met:#?}");
    assert!(met[0].to_string().contains(&fan.gather.id));
    let cancelled = r.entries("branch.cancelled_at_join");
    assert_eq!(cancelled.len(), 1, "{cancelled:#?}");
    assert!(cancelled[0].to_string().contains(&three));
    assert!(matches!(met[0]["actor"].to_string(), a if a.contains("engine")));
    assert_eq!(r.reader().verify_audit_chain().unwrap(), None);
}

/// S10 (row 32): a branch that committed `succeeded` before the join is
/// never cancelled: a `MeetJoin` or `EndJoin` naming it is refused with
/// nothing changed, and it stays `succeeded`; the same command naming only
/// the branches still unfinished goes through.
#[test]
fn a_branch_that_succeeded_before_the_join_committed_is_never_cancelled() {
    let r = rig();
    let fan = r.started();
    r.finish(&fan.branch(SEATS[0]).id, "succeeded");
    r.finish(&fan.branch(SEATS[1]).id, "succeeded");
    let raced = fan.branch(SEATS[1]).id.clone();
    let three = fan.branch(SEATS[2]).id.clone();
    let before = r.state(&fan.run);

    refused(
        r.meet(
            &fan.gather.id,
            vec![cancel_of(&raced, None), cancel_of(&three, None)],
        ),
        "MeetJoin naming a succeeded branch",
    );
    refused(
        r.end(
            &fan.gather.id,
            JoinEnd::Fail {
                item: failure(&[SEATS[1], SEATS[2]]),
            },
            vec![cancel_of(&raced, None), cancel_of(&three, None)],
        ),
        "EndJoin naming a succeeded branch",
    );
    assert_eq!(r.state(&fan.run), before, "nothing changed");
    assert_eq!(r.step(&raced).status, "succeeded");

    r.meet(&fan.gather.id, vec![cancel_of(&three, None)])
        .unwrap();
    assert_eq!(r.step(&raced).status, "succeeded");
    assert_eq!(r.step(&raced).ended_reason, None);
    assert_eq!(
        r.step(&three).ended_reason.as_deref(),
        Some("cancelled_at_join")
    );
}

/// S9 (owner Q2; AD-9 and AD-20 as amended): a join cancel releases a call
/// at zero only when its `sent` mark is `no`; a release of a sent call is
/// refused with nothing changed; a sent call settles from the usage the
/// provider reported, else at its reservation; an open call the cancel does
/// not name settles at its reservation (lost). No reservation is left open.
#[test]
fn a_join_cancel_releases_only_a_call_whose_sent_mark_is_no_and_settles_every_other_at_its_reservation()
 {
    let r = rig();
    let fan = r.started();
    r.finish(&fan.branch(SEATS[0]).id, "succeeded");
    let two = fan.branch(SEATS[1]).id.clone();
    let three = fan.branch(SEATS[2]).id.clone();
    let never_sent = r.reserve(&two);
    let sent = r.in_flight(&three);
    assert_eq!(r.call(&fan.run, &never_sent).sent.as_deref(), Some("no"));

    let before = r.state(&fan.run);
    refused(
        r.meet(
            &fan.gather.id,
            vec![
                cancel_of(&two, Some(stop_call(&never_sent, None, true))),
                cancel_of(&three, Some(stop_call(&sent, None, true))),
            ],
        ),
        "a release of a sent call",
    );
    assert_eq!(r.state(&fan.run), before, "nothing changed");

    r.meet(
        &fan.gather.id,
        vec![
            cancel_of(&two, Some(stop_call(&never_sent, None, true))),
            cancel_of(&three, Some(stop_call(&sent, Some(usage()), false))),
        ],
    )
    .unwrap();

    let released = r.call(&fan.run, &never_sent);
    assert_eq!(released.status, "released");
    let l = r.ledger_of(&fan.run, &never_sent);
    assert_eq!(l.settled_micro_usd, Some(0));
    assert_eq!(l.settled_micro_company, Some(0));
    assert_eq!(
        l.reserved_micro_usd, RESERVED_USD,
        "the reservation is kept"
    );
    let settled = r.call(&fan.run, &sent);
    assert_ne!(settled.status, "released");
    assert_eq!(
        r.ledger_of(&fan.run, &sent).settled_micro_usd,
        Some(USAGE_USD)
    );
    assert_eq!(r.entries("model_call.released").len(), 1);
    assert_nothing_open(&r, &fan.run);

    // An open call the cancel does not name: lost, at its reservation.
    let r = rig();
    let fan = r.started();
    r.finish(&fan.branch(SEATS[0]).id, "succeeded");
    r.finish(&fan.branch(SEATS[1]).id, "succeeded");
    let three = fan.branch(SEATS[2]).id.clone();
    let unnamed = r.in_flight(&three);
    r.meet(&fan.gather.id, vec![cancel_of(&three, None)])
        .unwrap();
    let c = r.call(&fan.run, &unnamed);
    assert!(c.settled);
    assert_ne!(c.status, "released");
    assert_eq!(
        r.ledger_of(&fan.run, &unnamed).settled_micro_usd,
        Some(RESERVED_USD)
    );
    assert_nothing_open(&r, &fan.run);
}

// ------------------------------------------------------------ EndJoin (S11, S12)

/// S11 (D5, rows 3, 4, 6 and 8): `EndJoin` with `Fail` cancels the
/// unfinished branches at the join, fails the fan-in (`waiting_branches →
/// failed`) and the run, and raises one Failure item on the fan-in naming
/// the missing branches, in one transaction; audited `join.ended` with
/// outcome `failed`, never the item's words. Only the engine sends it.
#[test]
fn end_join_fails_the_fan_in_and_the_run_with_one_failure_item_naming_the_missing_branches() {
    let r = rig();
    let fan = r.started();
    let cancel: Vec<BranchCancel> = fan
        .branches
        .iter()
        .map(|b| cancel_of(&b.id, None))
        .collect();
    for actor in not_the_engine() {
        let before = r.state(&fan.run);
        refused(
            r.exec_as(
                actor.clone(),
                WriteCommand::EndJoin {
                    fan_in_step_run_id: fan.gather.id.clone(),
                    outcome: JoinEnd::Fail {
                        item: failure(&SEATS),
                    },
                    cancel: cancel.clone(),
                },
            ),
            &format!("{actor:?}"),
        );
        assert_eq!(r.state(&fan.run), before);
    }
    let item = failure(&SEATS);
    let id = item.id.clone();

    r.end(&fan.gather.id, JoinEnd::Fail { item }, cancel)
        .unwrap();

    let g = r.step(&fan.gather.id);
    assert_eq!(g.status, "failed");
    assert!(g.finished_at.is_some());
    for b in &fan.branches {
        let s = r.step(&b.id);
        assert_eq!(s.status, "cancelled");
        assert_eq!(s.ended_reason.as_deref(), Some("cancelled_at_join"));
    }
    let run = r.run_row(&fan.run);
    assert_eq!(run.status, "failed");
    assert!(run.finished_at.is_some());
    let items = r.reader().inbox_items(&fan.run).unwrap();
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(items[0].id, id);
    assert_eq!(items[0].kind, InboxKind::Failure);
    assert_eq!(
        items[0].step_run_id.as_deref(),
        Some(fan.gather.id.as_str()),
        "raised on the fan-in"
    );
    for seat in SEATS {
        assert!(
            items[0].body.words().contains(&format!("branch:{seat}")),
            "{}",
            items[0].body.words()
        );
    }
    let ended = r.entries("join.ended");
    assert_eq!(ended.len(), 1, "{ended:#?}");
    assert!(ended[0].to_string().contains("failed"), "{}", ended[0]);
    assert_nothing_open(&r, &fan.run);
    assert_audit_has_no_words(&r);

    // An item that is not a Failure is refused for Fail.
    let r = rig();
    let fan = r.started();
    let before = r.state(&fan.run);
    refused(
        r.end(
            &fan.gather.id,
            JoinEnd::Fail {
                item: question(&SEATS),
            },
            fan.branches
                .iter()
                .map(|b| cancel_of(&b.id, None))
                .collect(),
        ),
        "a Fail with a Question",
    );
    assert_eq!(r.state(&fan.run), before);
}

/// S12 (D9, rows 5 and 9): `EndJoin` with `Ask` cancels the unfinished
/// branches at the join and moves the fan-in `waiting_branches →
/// waiting_human` with one Question on it offering exactly
/// `continue_with_finished`, `retry_branches` and `fail_run`; the run keeps
/// running; audited `join.ended` with outcome `asked`. A Review, a Failure
/// or a Draft for Ask is refused with nothing changed.
#[test]
fn end_join_ask_raises_one_question_offering_continue_retry_and_fail() {
    let r = rig();
    let fan = r.started_with(PASSED_MS, 1, OnBranchFailure::Ask);
    let cancel: Vec<BranchCancel> = fan
        .branches
        .iter()
        .map(|b| cancel_of(&b.id, None))
        .collect();
    for kind in [InboxKind::Review, InboxKind::Failure, InboxKind::Draft] {
        let before = r.state(&fan.run);
        refused(
            r.end(
                &fan.gather.id,
                JoinEnd::Ask {
                    item: NewInboxItem {
                        kind,
                        ..question(&SEATS)
                    },
                },
                cancel.clone(),
            ),
            &format!("{kind:?}"),
        );
        assert_eq!(r.state(&fan.run), before);
    }
    let item = question(&SEATS);
    let id = item.id.clone();

    r.end(&fan.gather.id, JoinEnd::Ask { item }, cancel)
        .unwrap();

    let g = r.step(&fan.gather.id);
    assert_eq!(g.status, "waiting_human");
    assert_eq!(g.started_at, None, "the fan-in never started");
    for b in &fan.branches {
        assert_eq!(
            r.step(&b.id).ended_reason.as_deref(),
            Some("cancelled_at_join")
        );
    }
    assert_eq!(r.run_row(&fan.run).status, "running");
    let q = r.item(&id);
    assert_eq!(q.kind, InboxKind::Question);
    assert_eq!(q.status, "open");
    assert_eq!(q.step_run_id.as_deref(), Some(fan.gather.id.as_str()));
    assert_eq!(q.choices, fan_in_choices());
    let ended = r.entries("join.ended");
    assert_eq!(ended.len(), 1);
    assert!(ended[0].to_string().contains("asked"), "{}", ended[0]);
    assert_audit_has_no_words(&r);
    assert!(
        !r.reader()
            .interrupted_runs()
            .unwrap()
            .iter()
            .any(|x| x.id == fan.run),
        "a run waiting on its fan-in Question waits on a person"
    );
}

// ------------------------------------------------------------ answers (S13 to S17)

/// S13 (D7, DR-002; row 10): a person's Continue moves the fan-in that
/// never started `waiting_human → running`, and it then journals its start,
/// inputs and writes once with `StartAttempt`. A started attempt answered
/// back to `running` (an overflow Question's Use fallback) is still refused
/// its writes, and a second start of the fan-in is refused.
#[test]
fn a_continue_answer_lets_only_a_never_started_fan_in_journal_its_writes() {
    let r = rig();
    let (fan, item) = r.asked();

    r.answer(&item, QuestionChoice::ContinueWithFinished)
        .unwrap();

    let g = r.step(&fan.gather.id);
    assert_eq!(g.status, "running");
    assert_eq!(g.started_at, None);
    let q = r.item(&item);
    assert_eq!(q.status, "resolved");
    assert_eq!(q.choice, Some(QuestionChoice::ContinueWithFinished));

    r.exec(WriteCommand::StartAttempt {
        step_run_id: fan.gather.id.clone(),
        inputs: r.fan_in_inputs(&fan.run),
        taint: Taint::Clean,
        prompt: vec![],
        writes: AttemptWrites {
            seat: "seat-gather".into(),
            table: None,
            document: Some("summary-note".into()),
        },
        started_at: am_store::now(),
    })
    .unwrap();
    let g = r.step(&fan.gather.id);
    assert_eq!(g.status, "running");
    assert!(g.started_at.is_some());
    assert_eq!(
        r.reader().attempt_writes(&fan.gather.id).unwrap(),
        Some(AttemptWrites {
            seat: "seat-gather".into(),
            table: None,
            document: Some("summary-note".into()),
        })
    );
    let before = r.state(&fan.run);
    refused(
        r.exec(WriteCommand::StartAttempt {
            step_run_id: fan.gather.id.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-other".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        }),
        "a second start",
    );
    assert_eq!(r.state(&fan.run), before);

    // A started attempt, back to running by a person, journals no writes.
    let c = r.raw();
    let words = aborted_with(
        c.execute(
            "UPDATE step_runs SET seat = 'seat-other' WHERE id = ?1",
            params![fan.gather.id],
        ),
        "writes on a started attempt",
    );
    assert!(
        words.contains("writes are set only when it starts"),
        "{words}"
    );
    let first = r.latest(&fan.run, "first");
    aborted_with(
        c.execute(
            "UPDATE step_runs SET writes_document = 'other-note' WHERE id = ?1",
            params![first.id],
        ),
        "a document on a finished attempt",
    );
}

/// S14 (owner Q1, D8; rows 11 and 12): a person's Retry leaves the fan-in
/// waiting; the engine's `RetryBranches` then queues attempt 2 of only the
/// failed and the cancelled-at-join branches (same branch key), never the
/// succeeded one, and moves the fan-in `waiting_human → waiting_branches`
/// with the new deadline, in one transaction; audited `join.retried`. A
/// second `RetryBranches` is refused; so is a second Ask on that fan-in
/// attempt (one Retry per fan-in attempt), while a Fail ends it.
#[test]
fn a_retry_answer_queues_only_the_failed_and_cancelled_branches_and_waits_again_with_a_new_deadline()
 {
    let r = rig();
    let (fan, item) = r.asked();
    let before_answer = r.state(&fan.run);
    refused(r.retry(&fan.gather.id, &item, OPEN_MS), "an open Question");
    assert_eq!(r.state(&fan.run), before_answer);

    r.answer(&item, QuestionChoice::RetryBranches).unwrap();
    assert_eq!(
        r.step(&fan.gather.id).status,
        "waiting_human",
        "the answer is not applied yet"
    );

    let first = r
        .step(&fan.gather.id)
        .join_deadline
        .expect("the first deadline");
    r.retry(&fan.gather.id, &item, OPEN_MS).unwrap();

    let rows = r.reader().steps(&fan.run).unwrap();
    let attempts_of = |seat: &str| -> Vec<StepRow> {
        let mut v: Vec<StepRow> = rows
            .iter()
            .filter(|s| s.step_key == SPREAD && s.branch_key.as_deref() == Some(seat))
            .cloned()
            .collect();
        v.sort_by_key(|s| s.attempt);
        v
    };
    assert_eq!(
        attempts_of(SEATS[0]).len(),
        1,
        "the succeeded branch is never re-run"
    );
    for seat in &SEATS[1..] {
        let a = attempts_of(seat);
        assert_eq!(a.len(), 2, "{seat}: {a:#?}");
        assert_eq!(a[1].status, "queued");
        assert_eq!(a[1].attempt, 2);
        assert_eq!(a[1].branch_key.as_deref(), Some(*seat));
        assert_eq!(a[1].seq, a[0].seq);
        assert_eq!(a[1].started_at, None);
    }
    let g = r.step(&fan.gather.id);
    assert_eq!(g.status, "waiting_branches");
    // Review round 2 (manager decision): a new deadline, later than the first.
    let again = g.join_deadline.as_deref().expect("a new deadline");
    assert!(
        again.parse::<jiff::Timestamp>().unwrap() > first.parse::<jiff::Timestamp>().unwrap(),
        "{again} after {first}"
    );
    assert_eq!(g.attempt, 1, "the same fan-in attempt");
    assert_eq!(r.entries("join.retried").len(), 1);

    let before = r.state(&fan.run);
    refused(r.retry(&fan.gather.id, &item, OPEN_MS), "a second Retry");
    assert_eq!(r.state(&fan.run), before);

    // The retried branches run; seat-two fails again.
    let fan = r.fan_of(&fan.run);
    r.start(&fan.branch(SEATS[1]).id, SEATS[1]);
    r.start(&fan.branch(SEATS[2]).id, SEATS[2]);
    r.finish(&fan.branch(SEATS[2]).id, "succeeded");
    r.finish(&fan.branch(SEATS[1]).id, "failed");
    let before = r.state(&fan.run);
    refused(
        r.end(
            &fan.gather.id,
            JoinEnd::Ask {
                item: question(&[SEATS[1]]),
            },
            vec![],
        ),
        "a second Question on one fan-in attempt",
    );
    assert_eq!(r.state(&fan.run), before);
    r.end(
        &fan.gather.id,
        JoinEnd::Fail {
            item: failure(&[SEATS[1]]),
        },
        vec![],
    )
    .unwrap();
    assert_eq!(r.step(&fan.gather.id).status, "failed");
    assert_eq!(r.run_row(&fan.run).status, "failed");
}

/// S15 (owner Q1; AD-8 as amended): no attempt goes back to
/// `waiting_branches` but a never-started fan-in on Retry. Raw moves into
/// `waiting_branches` from `running`, `succeeded`, `failed`, `cancelled`,
/// `looped_back` and a started `waiting_human` are each aborted, and the
/// attempt stays as it was; a never-started `waiting_human` goes through.
#[test]
fn no_attempt_goes_back_to_waiting_branches_but_a_never_started_fan_in_on_retry() {
    let r = rig();
    let c = r.raw();
    let fresh = |status: &str, started: bool| -> String {
        let run = r.create(&["s"], &[]).unwrap();
        let id = r.latest(&run, "s").id;
        if started {
            c.execute(
                "UPDATE step_runs SET started_at = '2026-12-02T10:00:00.000Z' WHERE id = ?1",
                params![id],
            )
            .unwrap();
        }
        c.execute(
            "UPDATE step_runs SET status = ?2 WHERE id = ?1",
            params![id, status],
        )
        .unwrap_or_else(|e| panic!("setting up {status}: {e}"));
        id
    };
    for (status, started) in [
        ("running", true),
        ("succeeded", true),
        ("failed", true),
        ("cancelled", true),
        ("looped_back", true),
        ("waiting_human", true),
    ] {
        let id = fresh(status, started);
        let before = r.step(&id);
        let words = aborted_with(
            c.execute(
                "UPDATE step_runs SET status = 'waiting_branches' WHERE id = ?1",
                params![id],
            ),
            status,
        );
        assert!(words.contains("waits for branches"), "{status}: {words}");
        assert_eq!(r.step(&id), before, "{status}");
    }
    let id = fresh("waiting_human", false);
    let moved = c.execute(
        "UPDATE step_runs SET status = 'waiting_branches' WHERE id = ?1",
        params![id],
    );
    assert_eq!(
        moved.as_ref().ok(),
        Some(&1),
        "a never-started fan-in on Retry: {moved:?}"
    );
}

/// S16 (row 13): a person's Fail, applied by the engine, fails the fan-in
/// and the run; the item records the choice.
#[test]
fn a_fail_answer_fails_the_fan_in_and_the_run() {
    let r = rig();
    let (fan, item) = r.asked();

    r.answer(&item, QuestionChoice::FailRun).unwrap();
    r.exec(WriteCommand::ApplyAnswer {
        item_id: item.clone(),
        words: Some("You chose to fail the run at the fan-in gather.".into()),
    })
    .unwrap();

    assert_eq!(r.step(&fan.gather.id).status, "failed");
    assert_eq!(r.run_row(&fan.run).status, "failed");
    let q = r.item(&item);
    assert_eq!(q.choice, Some(QuestionChoice::FailRun));
    assert_eq!(q.status, "resolved");
    let rows = r.reader().steps(&fan.run).unwrap();
    assert_eq!(
        rows.iter().filter(|s| s.step_key == SPREAD).count(),
        3,
        "no branch is re-run"
    );
    refused(
        r.retry(&fan.gather.id, &item, OPEN_MS),
        "a Retry after a Fail",
    );
}

/// S17 (D8, D9; row 14): a fan-in Question is answered only by a person.
/// `answer_question` takes a person by type; a resolver row forged as
/// another actor (triggers dropped, as an attacker with the file would) is
/// refused at `RetryBranches` and at `ApplyAnswer`; `RetryBranches` from
/// any actor but the engine is refused. Nothing changes.
#[test]
fn a_fan_in_question_is_answered_only_by_a_person() {
    for forged in [
        r#"{"kind":"system","component":"engine"}"#,
        r#"{"kind":"seat","seat":"seat-one","run":"0190a6f2-0000-7000-8000-000000000000","step":"spread"}"#,
        r#"{"kind":"assistant","proposal":"0190a6f2-0000-7000-8000-000000000000"}"#,
        r#"{"kind":"import","source":"an import"}"#,
    ] {
        let r = rig();
        let (fan, item) = r.asked();
        r.answer(&item, QuestionChoice::RetryBranches).unwrap();
        let c = r.raw();
        let names: Vec<String> = c
            .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'inbox_items'")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for t in names {
            c.execute(&format!("DROP TRIGGER \"{t}\""), []).unwrap();
        }
        c.execute(
            "UPDATE inbox_items SET resolved_by = ?2 WHERE id = ?1",
            params![item, forged],
        )
        .unwrap();
        drop(c);
        let before = r.state(&fan.run);
        refused(r.retry(&fan.gather.id, &item, OPEN_MS), forged);
        refused(
            r.exec(WriteCommand::ApplyAnswer {
                item_id: item.clone(),
                words: Some("fail".into()),
            }),
            forged,
        );
        assert_eq!(r.state(&fan.run), before, "{forged}");
    }

    let r = rig();
    let (fan, item) = r.asked();
    r.answer(&item, QuestionChoice::RetryBranches).unwrap();
    for actor in not_a_person().into_iter().filter(|a| *a != engine()) {
        let before = r.state(&fan.run);
        refused(
            r.exec_as(
                actor.clone(),
                WriteCommand::RetryBranches {
                    fan_in_step_run_id: fan.gather.id.clone(),
                    item_id: item.clone(),
                    timeout_ms: OPEN_MS,
                    config_hash: HASH.into(),
                },
            ),
            &format!("{actor:?}"),
        );
        assert_eq!(r.state(&fan.run), before, "{actor:?}");
    }
    let words = refused(
        r.answer(&item, QuestionChoice::ContinueWithFinished),
        "a second answer",
    );
    assert!(!words.is_empty());
}

// ------------------------------------------------------------ stop (S18, S19)

/// S18 (DR-245, D14; rows 25 and 27): one `StopRun` with a branch's call
/// in flight (usage reported), another's reserved and never sent, and a
/// third branch still queued: the first settles from its usage, the second
/// is released at zero, the running branches and the waiting fan-in become
/// `cancelled` (no `cancelled_at_join`), the queued branch stays queued
/// under the cancelled run, and no reservation is left open; audited as
/// the person. A release of a sent call is refused with nothing changed.
#[test]
fn stop_run_cancels_every_running_branch_and_the_waiting_fan_in_and_settles_each_call_by_the_rule()
{
    let r = rig();
    let fan = r.fan();
    let first = r.latest(&fan.run, "first");
    r.start(&first.id, "seat-first");
    r.finish(&first.id, "succeeded");
    r.begin(&fan.gather.id, PASSED_MS).unwrap();
    let one = fan.branch(SEATS[0]).id.clone();
    let two = fan.branch(SEATS[1]).id.clone();
    let three = fan.branch(SEATS[2]).id.clone();
    r.start(&one, SEATS[0]);
    r.start(&two, SEATS[1]);
    let streaming = r.in_flight(&one);
    let never_sent = r.reserve(&two);

    let before = r.state(&fan.run);
    refused(
        r.stop(&fan.run, vec![stop_call(&streaming, None, true)]),
        "a release of a sent call",
    );
    assert_eq!(r.state(&fan.run), before);

    r.stop(
        &fan.run,
        vec![
            stop_call(&streaming, Some(usage()), false),
            stop_call(&never_sent, None, true),
        ],
    )
    .unwrap();

    assert_eq!(r.run_row(&fan.run).status, "cancelled");
    for id in [&one, &two] {
        let s = r.step(id);
        assert_eq!(s.status, "cancelled", "{id}");
        assert_eq!(s.ended_reason, None, "a stop is not a join");
    }
    assert_eq!(
        r.step(&three).status,
        "queued",
        "a queued branch stays queued"
    );
    assert_eq!(r.step(&three).started_at, None);
    assert_eq!(r.step(&fan.gather.id).status, "cancelled");
    assert_eq!(
        r.ledger_of(&fan.run, &streaming).settled_micro_usd,
        Some(USAGE_USD)
    );
    assert_eq!(r.call(&fan.run, &never_sent).status, "released");
    assert_eq!(
        r.ledger_of(&fan.run, &never_sent).settled_micro_usd,
        Some(0)
    );
    assert_nothing_open(&r, &fan.run);
    let cancelled = r.entries("run.cancelled");
    assert_eq!(cancelled.len(), 1);
    assert!(
        cancelled[0]["actor"]
            .to_string()
            .contains("\"person\":\"owner\"")
    );
    assert!(r.entries("branch.cancelled_at_join").is_empty());
}

/// S19 (DR-245, D14; row 26): a stop closes the fan-in's Question
/// `run_cancelled`, whether it is open or answered and not applied (a
/// Continue: the fan-in `running`, never started); the fan-in and the run
/// are `cancelled`; a later Retry or start of the fan-in is refused.
#[test]
fn stop_run_closes_an_open_or_answered_unapplied_fan_in_question_run_cancelled() {
    for answered in [
        None,
        Some(QuestionChoice::ContinueWithFinished),
        Some(QuestionChoice::RetryBranches),
    ] {
        let r = rig();
        let (fan, item) = r.asked();
        if let Some(choice) = answered {
            r.answer(&item, choice).unwrap();
        }

        r.stop(&fan.run, vec![]).unwrap();

        let q = r.item(&item);
        assert_eq!(
            q.closed.as_deref(),
            Some("run_cancelled"),
            "{answered:?}: {q:#?}"
        );
        assert!(q.closed_at.is_some());
        assert_eq!(r.step(&fan.gather.id).status, "cancelled", "{answered:?}");
        assert_eq!(r.run_row(&fan.run).status, "cancelled");
        assert_eq!(r.entries("inbox.closed").len(), 1, "{answered:?}");
        let before = r.state(&fan.run);
        refused(
            r.retry(&fan.gather.id, &item, OPEN_MS),
            "a Retry after the stop",
        );
        refused(
            r.exec(WriteCommand::StartAttempt {
                step_run_id: fan.gather.id.clone(),
                inputs: vec![],
                taint: Taint::Clean,
                prompt: vec![],
                writes: AttemptWrites {
                    seat: "seat-gather".into(),
                    table: None,
                    document: None,
                },
                started_at: am_store::now(),
            }),
            "a start after the stop",
        );
        assert_eq!(r.state(&fan.run), before);
    }
}

// ------------------------------------------------------------ money and resume (S20, S21)

/// S20 (AD-9, AD-40; D11 of 3.7): each branch call's reservation is one
/// `ReserveCall` naming its branch attempt: the ledger row carries the
/// branch's own step scope (its step run and branch key), its seat, its
/// team, the shared run and workflow and the week. Two branches' rows are
/// told apart by step run and seat.
#[test]
fn a_branch_reservation_names_its_own_step_scope_and_the_shared_run_seat_workflow_and_company_scopes()
 {
    let r = rig();
    let fan = r.started();
    let one = fan.branch(SEATS[0]).id.clone();
    let two = fan.branch(SEATS[1]).id.clone();
    let audit_before = r.audit().len();

    let c1 = r.reserve_in(&one, "core");
    let c2 = r.reserve_in(&two, "side");

    let l1 = r.ledger_of(&fan.run, &c1);
    assert_eq!(l1.step_run_id, one);
    assert_eq!(l1.branch_key.as_deref(), Some(SEATS[0]));
    assert_eq!(l1.seat.as_deref(), Some(SEATS[0]));
    assert_eq!(l1.team.as_deref(), Some("core"));
    assert_eq!(l1.workflow, "wf");
    assert_eq!(l1.week.as_deref(), Some("2026-11-30"));
    assert_eq!(l1.state, "reserved");
    assert_eq!(l1.reserved_micro_usd, RESERVED_USD);
    let l2 = r.ledger_of(&fan.run, &c2);
    assert_eq!(l2.step_run_id, two);
    assert_eq!(l2.branch_key.as_deref(), Some(SEATS[1]));
    assert_eq!(l2.seat.as_deref(), Some(SEATS[1]));
    assert_eq!(l2.team.as_deref(), Some("side"));
    assert_eq!(l2.workflow, "wf");
    // The rig's `first` already holds one settled call of its own; the two
    // branch calls add exactly two rows, each on its branch.
    let ledger = r.reader().ledger_for_run(&fan.run).unwrap();
    assert_eq!(ledger.len(), 3, "first's call and one per branch call");
    assert_eq!(
        ledger.iter().filter(|l| l.branch_key.is_some()).count(),
        2,
        "one reservation row per branch call"
    );
    let reserved: Vec<Value> = r
        .entries("model_call.reserved")
        .into_iter()
        .filter(|e| e["target"] == c1.as_str() || e["target"] == c2.as_str())
        .collect();
    assert_eq!(reserved.len(), 2, "one reservation each");
    assert_eq!(
        r.audit().len(),
        audit_before + 2,
        "one entry per writer transaction"
    );
    let first = r.latest(&fan.run, "first");
    let plain = r.reader().ledger_for_run(&fan.run).unwrap();
    assert!(
        plain
            .iter()
            .all(|l| l.step_run_id != first.id || l.branch_key.is_none())
    );
}

/// S21 (D14, AD-8): `interrupted_runs` takes a run whose fan-in waits for
/// branches (no person is awaited) and leaves a run whose fan-in waits on
/// its Question (a person is).
#[test]
fn interrupted_runs_holds_a_run_waiting_for_branches_and_not_one_waiting_on_its_fan_in_question() {
    let r = rig();
    let waiting_branches = r.started();
    let (asked, _) = r.asked();

    let interrupted: Vec<String> = r
        .reader()
        .interrupted_runs()
        .unwrap()
        .into_iter()
        .map(|run| run.id)
        .collect();

    assert!(
        interrupted.contains(&waiting_branches.run),
        "{interrupted:?}"
    );
    assert!(!interrupted.contains(&asked.run), "{interrupted:?}");
    assert_eq!(
        r.step(&waiting_branches.gather.id).status,
        "waiting_branches"
    );
}

// ============================================================ review round 1
//
// Manager triage 2026-12-02, items 1 to 10 (the plan's "Round 1"): each
// test below was written before its fix and seen failing (the plan's
// "Round 1 red run"). Item 11 is a register edit, with no test.

/// Item 1 (D5, AD-40): the need and the policy `BeginFanOut` persisted.
fn join_of(r: &Rig, fan_in: &str) -> (Option<i64>, Option<String>) {
    r.raw()
        .query_row(
            "SELECT join_need, join_on_branch_failure FROM step_runs WHERE id = ?1",
            params![fan_in],
            |x| Ok((x.get(0)?, x.get(1)?)),
        )
        .unwrap()
}

/// Item 1 (D5, AD-40): `BeginFanOut` persists the join's need and
/// `on_branch_failure` on the fan-in with its deadline, set once: a raw
/// change of either, or either on a step that is no waiting fan-in, is
/// aborted; a need of 0 or above the branch count is refused with nothing
/// changed.
#[test]
fn begin_fan_out_persists_the_join_need_and_policy_once() {
    let r = rig();
    let fan = r.fan();
    let before = r.state(&fan.run);
    refused(
        r.begin_with(&fan.gather.id, PASSED_MS, 0, OnBranchFailure::Continue),
        "a need of 0",
    );
    refused(
        r.begin_with(&fan.gather.id, PASSED_MS, 4, OnBranchFailure::Continue),
        "a need above the three branches",
    );
    assert_eq!(r.state(&fan.run), before, "nothing changed");

    r.begin_with(&fan.gather.id, PASSED_MS, 2, OnBranchFailure::Continue)
        .unwrap();

    assert_eq!(
        join_of(&r, &fan.gather.id),
        (Some(2), Some("continue".to_string()))
    );
    for (policy, word) in [
        (OnBranchFailure::Fail, "fail"),
        (OnBranchFailure::Continue, "continue"),
        (OnBranchFailure::Ask, "ask"),
    ] {
        assert_eq!(policy.as_str(), word);
    }
    let first = r.latest(&fan.run, "first");
    assert_eq!(
        join_of(&r, &first.id),
        (None, None),
        "a plain step has none"
    );
    let before = r.state(&fan.run);
    let c = r.raw();
    aborted_with(
        c.execute(
            "UPDATE step_runs SET join_need = 1 WHERE id = ?1",
            params![fan.gather.id],
        ),
        "a changed need",
    );
    aborted_with(
        c.execute(
            "UPDATE step_runs SET join_on_branch_failure = 'ask' WHERE id = ?1",
            params![fan.gather.id],
        ),
        "a changed policy",
    );
    aborted_with(
        c.execute(
            "UPDATE step_runs SET join_need = 1, join_on_branch_failure = 'fail' WHERE id = ?1",
            params![first.id],
        ),
        "a join on a step that is no waiting fan-in",
    );
    drop(c);
    assert_eq!(r.state(&fan.run), before);
    assert_eq!(
        join_of(&r, &fan.gather.id),
        (Some(2), Some("continue".to_string()))
    );
}

/// Item 1 (D5, AD-40; matrix row 6): `MeetJoin` is refused while fewer
/// branches succeeded than the persisted need: under `wait: all` (need 3)
/// with one branch failed and two succeeded, nothing changes; the same rows
/// under a quorum of 2 meet the join.
#[test]
fn meet_join_is_refused_while_fewer_branches_succeeded_than_the_persisted_need() {
    let r = rig();
    let fan = r.started_with(OPEN_MS, 3, OnBranchFailure::Fail);
    r.finish(&fan.branch(SEATS[0]).id, "succeeded");
    r.finish(&fan.branch(SEATS[1]).id, "failed");
    r.finish(&fan.branch(SEATS[2]).id, "succeeded");
    let before = r.state(&fan.run);

    let words = refused(
        r.meet(&fan.gather.id, vec![]),
        "two of the three branches the join waits for",
    );

    assert!(!words.is_empty());
    assert_eq!(r.state(&fan.run), before, "nothing changed");
    assert_eq!(r.step(&fan.gather.id).status, "waiting_branches");
    assert!(r.entries("join.met").is_empty());

    let r = rig();
    let fan = r.started_with(OPEN_MS, 2, OnBranchFailure::Continue);
    r.finish(&fan.branch(SEATS[0]).id, "succeeded");
    r.finish(&fan.branch(SEATS[1]).id, "failed");
    r.finish(&fan.branch(SEATS[2]).id, "succeeded");
    r.meet(&fan.gather.id, vec![]).unwrap();
    assert_eq!(r.step(&fan.gather.id).status, "queued", "met at 2 of 2");
}

/// Item 1 (D5, D6; matrix rows 2 and 32): `EndJoin` is refused, with
/// nothing changed, when the committed rows already meet the join: a
/// quorum of 2 with two branches succeeded and the third running is met,
/// so neither a Fail nor an Ask ends it unmet.
#[test]
fn end_join_is_refused_when_the_committed_rows_already_meet_the_join() {
    for policy in [OnBranchFailure::Continue, OnBranchFailure::Ask] {
        let r = rig();
        let fan = r.started_with(PASSED_MS, 2, policy);
        r.finish(&fan.branch(SEATS[0]).id, "succeeded");
        r.finish(&fan.branch(SEATS[1]).id, "succeeded");
        let three = fan.branch(SEATS[2]).id.clone();
        let before = r.state(&fan.run);

        refused(
            r.end(
                &fan.gather.id,
                JoinEnd::Fail {
                    item: failure(&[SEATS[2]]),
                },
                vec![cancel_of(&three, None)],
            ),
            &format!("{policy:?}: a Fail on a met quorum"),
        );
        refused(
            r.end(
                &fan.gather.id,
                JoinEnd::Ask {
                    item: question(&[SEATS[2]]),
                },
                vec![cancel_of(&three, None)],
            ),
            &format!("{policy:?}: an Ask on a met quorum"),
        );

        assert_eq!(r.state(&fan.run), before, "{policy:?}: nothing changed");
        assert_eq!(r.step(&three).status, "running", "{policy:?}");
        assert_eq!(r.run_row(&fan.run).status, "running", "{policy:?}");
    }
}

/// Item 1 (D5, D6; matrix rows 3 to 5, 30): a timeout ends a join only
/// once its persisted deadline has passed: with every branch still running
/// (none failed) and the deadline ahead, `EndJoin` Fail (under `fail` and
/// `continue`) and Ask (under `ask`) are refused with nothing changed; the
/// same commands go through once the deadline has passed.
#[test]
fn a_timeout_end_join_before_the_persisted_deadline_is_refused() {
    for (policy, ask) in [
        (OnBranchFailure::Fail, false),
        (OnBranchFailure::Continue, false),
        (OnBranchFailure::Ask, true),
    ] {
        let need = if policy == OnBranchFailure::Continue {
            2
        } else {
            3
        };
        let outcome = |r: &Rig, fan: &Fan| -> Result<(), StoreError> {
            let cancel: Vec<BranchCancel> = fan
                .branches
                .iter()
                .map(|b| cancel_of(&b.id, None))
                .collect();
            let outcome = if ask {
                JoinEnd::Ask {
                    item: question(&SEATS),
                }
            } else {
                JoinEnd::Fail {
                    item: failure(&SEATS),
                }
            };
            r.end(&fan.gather.id, outcome, cancel)
        };

        let r = rig();
        let fan = r.started_with(OPEN_MS, need, policy);
        let before = r.state(&fan.run);
        refused(
            outcome(&r, &fan),
            &format!("{policy:?}: a timeout before the deadline"),
        );
        assert_eq!(r.state(&fan.run), before, "{policy:?}: nothing changed");
        for b in &fan.branches {
            assert_eq!(r.step(&b.id).status, "running", "{policy:?}");
        }

        let r = rig();
        let fan = r.started_with(PASSED_MS, need, policy);
        outcome(&r, &fan).unwrap_or_else(|e| panic!("{policy:?}: after the deadline: {e}"));
    }
}

/// Item 1 (D6): `EndJoin`'s outcome must be the one the persisted policy
/// and the committed rows give: an Ask is refused under `fail` (a branch
/// failed: the run fails) and a Fail under `ask` (the deadline passed: a
/// person is asked); under `continue` with a quorum still reachable and
/// the deadline ahead, a Fail is refused. Nothing changes.
#[test]
fn end_join_is_refused_unless_the_persisted_policy_gives_its_outcome() {
    // `fail`, seat-two failed, the others running: the run fails, never asks.
    let r = rig();
    let fan = r.started_with(OPEN_MS, 3, OnBranchFailure::Fail);
    r.finish(&fan.branch(SEATS[1]).id, "failed");
    let others = vec![
        cancel_of(&fan.branch(SEATS[0]).id, None),
        cancel_of(&fan.branch(SEATS[2]).id, None),
    ];
    let before = r.state(&fan.run);
    refused(
        r.end(
            &fan.gather.id,
            JoinEnd::Ask {
                item: question(&[SEATS[1]]),
            },
            others.clone(),
        ),
        "an Ask under fail",
    );
    assert_eq!(r.state(&fan.run), before);
    r.end(
        &fan.gather.id,
        JoinEnd::Fail {
            item: failure(&[SEATS[1]]),
        },
        others,
    )
    .unwrap();

    // `ask`, the deadline passed, every branch running: a person is asked.
    let r = rig();
    let fan = r.started_with(PASSED_MS, 3, OnBranchFailure::Ask);
    let all: Vec<BranchCancel> = fan
        .branches
        .iter()
        .map(|b| cancel_of(&b.id, None))
        .collect();
    let before = r.state(&fan.run);
    refused(
        r.end(
            &fan.gather.id,
            JoinEnd::Fail {
                item: failure(&SEATS),
            },
            all.clone(),
        ),
        "a Fail under ask before its Question",
    );
    assert_eq!(r.state(&fan.run), before);
    r.end(
        &fan.gather.id,
        JoinEnd::Ask {
            item: question(&SEATS),
        },
        all,
    )
    .unwrap();

    // `continue` with a quorum of 2: one failed, two running, deadline ahead.
    let r = rig();
    let fan = r.started_with(OPEN_MS, 2, OnBranchFailure::Continue);
    r.finish(&fan.branch(SEATS[1]).id, "failed");
    let before = r.state(&fan.run);
    refused(
        r.end(
            &fan.gather.id,
            JoinEnd::Fail {
                item: failure(&[SEATS[1]]),
            },
            vec![
                cancel_of(&fan.branch(SEATS[0]).id, None),
                cancel_of(&fan.branch(SEATS[2]).id, None),
            ],
        ),
        "a Fail under continue while the quorum can still be met",
    );
    assert_eq!(r.state(&fan.run), before);
}

/// Item 1 (D5, D7): a fan-in starts only once its join was met
/// (`MeetJoin` requeued it) or a person answered its Question Continue: a
/// fan-in still `queued` from `CreateRun` (its fan-out never begun, every
/// branch finished) is refused its `StartAttempt` with nothing changed; the
/// same start after `MeetJoin` goes through.
#[test]
fn a_fan_in_starts_only_after_its_join_was_met_or_a_person_answered_continue() {
    let r = rig();
    let fan = r.fan();
    let first = r.latest(&fan.run, "first");
    r.start(&first.id, "seat-first");
    r.finish(&first.id, "succeeded");
    for seat in SEATS {
        r.start(&fan.branch(seat).id, seat);
        r.finish(&fan.branch(seat).id, "succeeded");
    }
    let inputs = r.fan_in_inputs(&fan.run);
    let before = r.state(&fan.run);

    refused(
        r.start_fan_in(&fan.gather.id, inputs),
        "a fan-in that no join requeued",
    );

    assert_eq!(r.state(&fan.run), before, "nothing changed");
    assert_eq!(r.step(&fan.gather.id).status, "queued");
    assert_eq!(r.step(&fan.gather.id).started_at, None);

    let r = rig();
    let fan = r.started();
    for seat in SEATS {
        r.finish(&fan.branch(seat).id, "succeeded");
    }
    r.meet(&fan.gather.id, vec![]).unwrap();
    r.start_fan_in(&fan.gather.id, r.fan_in_inputs(&fan.run))
        .unwrap();
    assert!(r.step(&fan.gather.id).started_at.is_some());
}

/// Item 2 (owner Q1, D8; AD-16): the Retry is applied only on the snapshot
/// the run pinned, re-checked by `RetryBranches` in its own transaction:
/// pressed on another snapshot, it is refused, nothing is written (no new
/// attempt, the fan-in still waits on its Question) and the answer stays
/// unapplied; pressed on the pinned one, it goes through.
#[test]
fn a_retry_pressed_on_a_snapshot_other_than_the_pinned_one_is_refused_and_stays_unapplied() {
    let r = rig();
    let (fan, item) = r.asked();
    r.answer(&item, QuestionChoice::RetryBranches).unwrap();
    let before = r.state(&fan.run);

    let words = refused(
        r.exec(WriteCommand::RetryBranches {
            fan_in_step_run_id: fan.gather.id.clone(),
            item_id: item.clone(),
            timeout_ms: OPEN_MS,
            config_hash: "f".repeat(64),
        }),
        "a Retry on a changed snapshot",
    );

    assert!(!words.is_empty());
    assert_eq!(r.state(&fan.run), before, "nothing written");
    assert_eq!(r.step(&fan.gather.id).status, "waiting_human");
    let q = r.item(&item);
    assert_eq!(q.status, "resolved");
    assert_eq!(q.choice, Some(QuestionChoice::RetryBranches));
    assert_eq!(q.closed, None);
    assert!(r.entries("join.retried").is_empty(), "not applied");

    r.retry(&fan.gather.id, &item, OPEN_MS).unwrap();
    assert_eq!(r.step(&fan.gather.id).status, "waiting_branches");
}

/// The cancel reason of a step run (review round 1, item 4).
fn cancel_reason(row: &StepRow) -> Option<String> {
    row.cancel_reason.clone()
}

/// Item 4 (AD-27, owner Q3 selection; AD-40 keeps `cancelled_at_join`):
/// a branch a join cancels records why, set by the writer from what it
/// commits: `cancelled_at_quorum` when `MeetJoin` cuts it, `timed_out`
/// when `EndJoin` cuts it at or after the deadline, `cancelled` when
/// `EndJoin` cuts it before the deadline (a branch failure under `fail`);
/// its `ended_reason` stays `cancelled_at_join`, and a failed branch and a
/// stopped one record none. After a Retry, the new attempt cut at the
/// quorum records `cancelled_at_quorum` while the first stays `timed_out`.
#[test]
fn a_join_cancel_records_whether_it_cut_the_branch_at_the_quorum_at_the_timeout_or_on_a_failure() {
    // Met at the quorum.
    let r = rig();
    let fan = r.started_with(OPEN_MS, 2, OnBranchFailure::Continue);
    r.finish(&fan.branch(SEATS[0]).id, "succeeded");
    r.finish(&fan.branch(SEATS[1]).id, "succeeded");
    let three = fan.branch(SEATS[2]).id.clone();
    r.meet(&fan.gather.id, vec![cancel_of(&three, None)])
        .unwrap();
    let t = r.step(&three);
    assert_eq!(t.ended_reason.as_deref(), Some("cancelled_at_join"));
    assert_eq!(cancel_reason(&t).as_deref(), Some("cancelled_at_quorum"));
    assert_eq!(cancel_reason(&r.step(&fan.branch(SEATS[0]).id)), None);

    // Timed out.
    let r = rig();
    let fan = r.started_with(PASSED_MS, 3, OnBranchFailure::Fail);
    r.end(
        &fan.gather.id,
        JoinEnd::Fail {
            item: failure(&SEATS),
        },
        fan.branches
            .iter()
            .map(|b| cancel_of(&b.id, None))
            .collect(),
    )
    .unwrap();
    for b in &fan.branches {
        let s = r.step(&b.id);
        assert_eq!(s.ended_reason.as_deref(), Some("cancelled_at_join"));
        assert_eq!(cancel_reason(&s).as_deref(), Some("timed_out"), "{}", b.id);
    }

    // Cut by a branch failure under `fail`, before the deadline.
    let r = rig();
    let fan = r.started_with(OPEN_MS, 3, OnBranchFailure::Fail);
    r.finish(&fan.branch(SEATS[1]).id, "failed");
    r.end(
        &fan.gather.id,
        JoinEnd::Fail {
            item: failure(&[SEATS[1]]),
        },
        vec![
            cancel_of(&fan.branch(SEATS[0]).id, None),
            cancel_of(&fan.branch(SEATS[2]).id, None),
        ],
    )
    .unwrap();
    for seat in [SEATS[0], SEATS[2]] {
        let s = r.step(&fan.branch(seat).id);
        assert_eq!(s.ended_reason.as_deref(), Some("cancelled_at_join"));
        assert_eq!(cancel_reason(&s).as_deref(), Some("cancelled"), "{seat}");
    }
    let two = r.step(&fan.branch(SEATS[1]).id);
    assert_eq!(two.status, "failed");
    assert_eq!(cancel_reason(&two), None, "a failed branch was not cut");

    // A stop is no join: no reason.
    let r = rig();
    let fan = r.started();
    r.stop(&fan.run, vec![]).unwrap();
    for b in &fan.branches {
        assert_eq!(cancel_reason(&r.step(&b.id)), None);
    }

    // After a Retry: timed out first, then cut at the quorum.
    let r = rig();
    let (fan, item) = r.retried_at_quorum();
    let attempts: Vec<StepRow> = {
        let mut v: Vec<StepRow> = r
            .reader()
            .steps(&fan.run)
            .unwrap()
            .into_iter()
            .filter(|s| s.branch_key.as_deref() == Some(SEATS[2]))
            .collect();
        v.sort_by_key(|s| s.attempt);
        v
    };
    assert_eq!(attempts.len(), 2, "{attempts:#?}");
    assert_eq!(cancel_reason(&attempts[0]).as_deref(), Some("timed_out"));
    assert_eq!(
        cancel_reason(&attempts[1]).as_deref(),
        Some("cancelled_at_quorum"),
        "item {item}"
    );
}

impl Rig {
    /// A quorum-of-2 `ask` fan-out: `seat-one` succeeded, `seat-two`
    /// failed, `seat-three` running past the deadline: asked (seat-three
    /// cut, timed out); a person answers Retry; the engine retries
    /// (`seat-two` and `seat-three` attempt 2, timeout [`OPEN_MS`]);
    /// `seat-two` succeeds and the join is met at the quorum, cutting
    /// `seat-three`'s attempt 2. Returns the fan (latest attempts) and the
    /// Question's id.
    fn retried_at_quorum(&self) -> (Fan, String) {
        let fan = self.started_with(PASSED_MS, 2, OnBranchFailure::Ask);
        self.finish(&fan.branch(SEATS[0]).id, "succeeded");
        self.finish(&fan.branch(SEATS[1]).id, "failed");
        let item = question(&SEATS[1..]);
        let id = item.id.clone();
        self.end(
            &fan.gather.id,
            JoinEnd::Ask { item },
            vec![cancel_of(&fan.branch(SEATS[2]).id, None)],
        )
        .unwrap();
        self.answer(&id, QuestionChoice::RetryBranches).unwrap();
        self.retry(&fan.gather.id, &id, OPEN_MS).unwrap();
        let fan = self.fan_of(&fan.run);
        self.start(&fan.branch(SEATS[1]).id, SEATS[1]);
        self.start(&fan.branch(SEATS[2]).id, SEATS[2]);
        self.finish(&fan.branch(SEATS[1]).id, "succeeded");
        self.meet(
            &fan.gather.id,
            vec![cancel_of(&fan.branch(SEATS[2]).id, None)],
        )
        .unwrap();
        (self.fan_of(&fan.run), id)
    }
}

/// Item 5 (AD-43, D17): the fan-in's start journals exactly one lineage
/// edge per branch of its fan-out, each from that branch's latest attempt:
/// an edge from an older attempt (the failed attempt 1 a Retry replaced), a
/// branch named twice, or a branch left out is refused with nothing
/// changed; the edges of every branch's latest attempt go through.
#[test]
fn a_fan_in_start_names_the_latest_attempt_of_every_branch_once() {
    let r = rig();
    let (fan, _) = r.retried_at_quorum();
    let latest = r.fan_in_inputs(&fan.run);
    assert_eq!(latest.len(), 3);
    let older_two = r
        .reader()
        .steps(&fan.run)
        .unwrap()
        .into_iter()
        .find(|s| s.branch_key.as_deref() == Some(SEATS[1]) && s.attempt == 1)
        .unwrap();
    assert_eq!(older_two.status, "failed");

    let older = vec![
        latest[0].clone(),
        StepInput {
            kind: "branch_missing".into(),
            from_step_run: Some(older_two.id.clone()),
            ..latest[1].clone()
        },
        latest[2].clone(),
    ];
    let twice = vec![
        latest[0].clone(),
        latest[0].clone(),
        latest[1].clone(),
        latest[2].clone(),
    ];
    let left_out = vec![latest[0].clone(), latest[1].clone()];
    let before = r.state(&fan.run);
    for (what, inputs) in [
        ("an edge from an older attempt", older),
        ("a branch named twice", twice),
        ("a branch left out", left_out),
    ] {
        refused(r.start_fan_in(&fan.gather.id, inputs), what);
        assert_eq!(r.state(&fan.run), before, "{what}: nothing changed");
    }

    r.start_fan_in(&fan.gather.id, latest.clone()).unwrap();
    let journaled = r.reader().step_inputs(&fan.gather.id).unwrap();
    assert_eq!(journaled.len(), 3, "{journaled:#?}");
}

/// Item 6 (D11, AD-21, AD-24): a branch attempt runs as its own seat: its
/// start journaling another seat than its branch key is refused with
/// nothing changed (no silent run on another seat's grants); its own seat
/// goes through.
#[test]
fn a_branch_attempt_journals_only_its_own_seat_as_its_writes_seat() {
    let r = rig();
    let fan = r.fan();
    let first = r.latest(&fan.run, "first");
    r.start(&first.id, "seat-first");
    r.finish(&first.id, "succeeded");
    r.begin(&fan.gather.id, PASSED_MS).unwrap();
    let one = fan.branch(SEATS[0]).id.clone();
    let before = r.state(&fan.run);

    for other in [SEATS[1], "seat-gather", ""] {
        refused(
            r.exec(WriteCommand::StartAttempt {
                step_run_id: one.clone(),
                inputs: vec![],
                taint: Taint::Clean,
                prompt: vec![],
                writes: AttemptWrites {
                    seat: other.into(),
                    table: None,
                    document: None,
                },
                started_at: am_store::now(),
            }),
            &format!("branch {} started as {other:?}", SEATS[0]),
        );
        assert_eq!(r.state(&fan.run), before, "{other:?}: nothing changed");
    }

    r.start(&one, SEATS[0]);
    assert_eq!(
        r.reader().attempt_writes(&one).unwrap().map(|w| w.seat),
        Some(SEATS[0].to_string())
    );
}

/// Item 7 (AD-8, AD-20): a person's Retry or Fail is never applied on a
/// run that has finished: with the run ended (here by a raw end, as any
/// path that finishes a run without closing the fan-in's Question would),
/// `RetryBranches` and `ApplyAnswer` are refused and nothing is written.
#[test]
fn retry_and_fail_are_never_applied_on_a_run_that_has_finished() {
    let finish = |r: &Rig, run: &str| {
        r.raw()
            .execute(
                "UPDATE runs SET status = 'failed', finished_at = '2026-12-02T10:40:00.000Z', updated_at = '2026-12-02T10:40:00.000Z' WHERE id = ?1",
                params![run],
            )
            .unwrap();
    };

    let r = rig();
    let (fan, item) = r.asked();
    r.answer(&item, QuestionChoice::RetryBranches).unwrap();
    finish(&r, &fan.run);
    let before = r.state(&fan.run);
    refused(
        r.retry(&fan.gather.id, &item, OPEN_MS),
        "a Retry on a finished run",
    );
    assert_eq!(r.state(&fan.run), before, "Retry: nothing written");

    let r = rig();
    let (fan, item) = r.asked();
    r.answer(&item, QuestionChoice::FailRun).unwrap();
    finish(&r, &fan.run);
    let before = r.state(&fan.run);
    refused(
        r.exec(WriteCommand::ApplyAnswer {
            item_id: item.clone(),
            words: Some("You chose to fail the run at the fan-in gather.".into()),
        }),
        "a Fail on a finished run",
    );
    assert_eq!(r.state(&fan.run), before, "Fail: nothing written");
}

/// Item 8 (D7, DR-002, 0020's relaxed triggers): a never-started attempt
/// journals its writes (seat, table, document) from `running` only when it
/// is a fan-in whose Question a person answered Continue and that answer
/// is not closed. Raw writes are aborted: on a plain running attempt with
/// no Question; on a fan-in moving from `waiting_human` (its Question
/// open); on a fan-in whose Continue was closed; and on one answered
/// another choice. The answered, unclosed Continue lets it through.
#[test]
fn a_never_started_attempt_journals_its_writes_from_running_only_under_an_unclosed_continue() {
    let seat_write = "UPDATE step_runs SET seat = 'seat-gather' WHERE id = ?1";
    let document_write = "UPDATE step_runs SET writes_document = 'summary-note' WHERE id = ?1";

    // A plain step left running, never started, with no Question.
    let r = rig();
    let run = r.create(&["s"], &[]).unwrap();
    let s = r.latest(&run, "s").id;
    let c = r.raw();
    c.execute(
        "UPDATE step_runs SET status = 'running' WHERE id = ?1",
        params![s],
    )
    .unwrap();
    let before = r.step(&s);
    for sql in [seat_write, document_write] {
        aborted_with(c.execute(sql, params![s]), "no Question");
    }
    drop(c);
    assert_eq!(r.step(&s), before);

    // The fan-in straight from `waiting_human`, its Question open.
    let r = rig();
    let (fan, _) = r.asked();
    let before = r.step(&fan.gather.id);
    aborted_with(
        r.raw().execute(
            "UPDATE step_runs SET status = 'running', seat = 'seat-gather' WHERE id = ?1",
            params![fan.gather.id],
        ),
        "from waiting_human",
    );
    assert_eq!(r.step(&fan.gather.id), before);

    // A Continue that a stop-shaped close has closed.
    let r = rig();
    let (fan, item) = r.asked();
    r.answer(&item, QuestionChoice::ContinueWithFinished)
        .unwrap();
    let c = r.raw();
    c.execute(
        "UPDATE inbox_items SET closed = 'run_cancelled', closed_at = '2026-12-02T10:40:00.000Z', closed_by = '{\"kind\":\"human\",\"person\":\"owner\",\"hat\":\"Owner\"}' WHERE id = ?1",
        params![item],
    )
    .unwrap();
    let before = r.step(&fan.gather.id);
    for sql in [seat_write, document_write] {
        aborted_with(c.execute(sql, params![fan.gather.id]), "a closed Continue");
    }
    drop(c);
    assert_eq!(r.step(&fan.gather.id), before);

    // Answered Retry, then moved to running by hand.
    let r = rig();
    let (fan, item) = r.asked();
    r.answer(&item, QuestionChoice::RetryBranches).unwrap();
    let c = r.raw();
    c.execute(
        "UPDATE step_runs SET status = 'running' WHERE id = ?1",
        params![fan.gather.id],
    )
    .unwrap();
    let before = r.step(&fan.gather.id);
    for sql in [seat_write, document_write] {
        aborted_with(c.execute(sql, params![fan.gather.id]), "a Retry answer");
    }
    drop(c);
    assert_eq!(r.step(&fan.gather.id), before);

    // The answered, unclosed Continue: the writes go through.
    let r = rig();
    let (fan, item) = r.asked();
    r.answer(&item, QuestionChoice::ContinueWithFinished)
        .unwrap();
    let wrote = r.raw().execute(seat_write, params![fan.gather.id]);
    assert_eq!(wrote.as_ref().ok(), Some(&1), "{wrote:?}");
}

/// One step run's rowid, seat, table and document, by id.
type RawWrites = (i64, Option<String>, Option<String>, Option<String>);

fn rowids_and_writes(conn: &Connection) -> BTreeMap<String, RawWrites> {
    conn.prepare("SELECT id, rowid, seat, writes_table, writes_document FROM step_runs")
        .unwrap()
        .query_map([], |r| {
            Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Item 9 (D01, AD-7): migration 0020 keeps each step run's rowid (a
/// version-19 table whose rowids have gaps), its seat, table and document,
/// and the document version that names it; foreign keys still hold.
#[test]
fn migration_0020_keeps_each_step_run_s_rowid_its_writes_and_its_document_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = database_at_19(dir.path());
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            r#"
        INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
          VALUES ('r3', 'wf-3', 'manual', 'running', '2026-12-01T11:00:00.000Z', '2026-12-01T11:00:00.000Z', 'h');
        INSERT INTO step_runs (rowid, id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
          VALUES (7, 'g1', 'r3', 'a', 0, 1, 'queued', NULL, 0, '2026-12-01T11:00:00.000Z');
        INSERT INTO step_runs (rowid, id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
          VALUES (41, 'g2', 'r3', 'b', 1, 1, 'queued', NULL, 0, '2026-12-01T11:00:00.000Z');
        INSERT INTO step_runs (rowid, id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
          VALUES (99, 'g3', 'r3', 'c', 2, 1, 'queued', NULL, 0, '2026-12-01T11:00:00.000Z');
        UPDATE step_runs SET status = 'running', started_at = '2026-12-01T11:00:01.000Z',
          seat = 'seat-writer', writes_table = 'entries', writes_document = 'a-note',
          updated_at = '2026-12-01T11:00:01.000Z' WHERE id = 'g2';
        UPDATE step_runs SET status = 'succeeded', output = '# A note', finished_at = '2026-12-01T11:00:05.000Z',
          updated_at = '2026-12-01T11:00:05.000Z' WHERE id = 'g2';
        INSERT INTO document_versions (id, document_id, version, run_id, attempt, step_run_id, taint, bytes, created_at, source_call_seq)
          VALUES ('v1', 'a-note', 1, 'r3', 1, 'g2', 0, 8, '2026-12-01T11:00:05.000Z', NULL);
        "#,
        )
        .unwrap();
    let before = rowids_and_writes(&Connection::open(&path).unwrap());
    assert_eq!(before["g1"].0, 7);
    assert_eq!(before["g2"].0, 41);
    assert_eq!(before["g3"].0, 99);

    let (store, _) = am_store::open_runtime(&layout(dir.path()), "test-mac".into()).unwrap();

    let conn = Connection::open(&path).unwrap();
    assert_eq!(user_version(&conn), SCHEMA_VERSION);
    assert_eq!(
        rowids_and_writes(&conn),
        before,
        "every step run keeps its rowid and its writes"
    );
    let named: String = conn
        .query_row(
            "SELECT step_run_id FROM document_versions WHERE id = 'v1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(named, "g2");
    let fk: Vec<String> = conn
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(fk.is_empty(), "foreign keys hold: {fk:?}");
    drop(conn);
    assert_eq!(
        store.reader().unwrap().attempt_writes("g2").unwrap(),
        Some(AttemptWrites {
            seat: "seat-writer".into(),
            table: Some("entries".into()),
            document: Some("a-note".into()),
        })
    );
}

/// Item 10 (D9): a Question offers either the overflow's choices or the
/// fan-in's, never a mix: a raw Question offering `split_input` with
/// `retry_branches` is aborted; one offering the fan-in's three goes in.
#[test]
fn a_question_never_mixes_fan_in_and_overflow_choices() {
    let r = rig();
    let run = r.create(&["s", "t"], &[]).unwrap();
    let s = r.latest(&run, "s").id;
    let t = r.latest(&run, "t").id;
    let insert = "INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, taint, title, body, created_at, choices) VALUES (?1, 'question', 'open', ?2, ?3, 0, 'A question', 'Which way?', '2026-12-02T10:00:00.000Z', ?4)";
    let c = r.raw();
    for mixed in [
        r#"["split_input","retry_branches"]"#,
        r#"["continue_with_finished","use_fallback","fail_run"]"#,
    ] {
        aborted_with(c.execute(insert, params![new_id(), run, s, mixed]), mixed);
    }
    let fan_in = c.execute(
        insert,
        params![
            new_id(),
            run,
            t,
            r#"["continue_with_finished","retry_branches","fail_run"]"#
        ],
    );
    assert_eq!(fan_in.as_ref().ok(), Some(&1), "{fan_in:?}");
}

/// Item 10 (Q2, AD-25): a join's audit names a cut call as what it became:
/// a sent call cut with no usage reported is lost at its reservation and
/// audited among the lost, never as `settled_call`; a call settled from
/// its reported usage is audited as `settled_call`.
#[test]
fn a_join_audits_a_cut_call_as_lost_and_never_as_settled() {
    let r = rig();
    let fan = r.started();
    r.finish(&fan.branch(SEATS[0]).id, "succeeded");
    let two = fan.branch(SEATS[1]).id.clone();
    let three = fan.branch(SEATS[2]).id.clone();
    let cut = r.in_flight(&two);
    let reported = r.in_flight(&three);

    r.meet(
        &fan.gather.id,
        vec![
            cancel_of(&two, Some(stop_call(&cut, None, false))),
            cancel_of(&three, Some(stop_call(&reported, Some(usage()), false))),
        ],
    )
    .unwrap();

    let entries = r.entries("branch.cancelled_at_join");
    let of = |step: &str| -> Value {
        entries
            .iter()
            .find(|e| e["target"] == step)
            .unwrap_or_else(|| panic!("no entry for {step}: {entries:#?}"))["args"]
            .clone()
    };
    let lost = of(&two);
    assert_ne!(
        lost["settled_call"],
        Value::String(cut.clone()),
        "a lost call is not audited as settled: {lost}"
    );
    assert_eq!(lost["lost_calls"], 1, "{lost}");
    let settled = of(&three);
    assert_eq!(
        settled["settled_call"],
        Value::String(reported.clone()),
        "{settled}"
    );
    assert_eq!(settled["lost_calls"], 0, "{settled}");
    assert_eq!(r.entries("model_call.lost").len(), 1);
}

/// Owner answer (2026-12-02, verbatim): "Refuse Continue when no branch
/// succeeded; the message names Retry and Stop as the options." The writer
/// refuses a Continue answer on a fan-in whose branches have no success,
/// in words naming Retry and Stop, and nothing changes; Retry is still
/// taken.
#[test]
fn continue_is_refused_when_no_branch_succeeded_and_names_retry_and_stop() {
    let r = rig();
    let fan = r.started_with(PASSED_MS, 3, OnBranchFailure::Ask);
    for seat in SEATS {
        r.finish(&fan.branch(seat).id, "failed");
    }
    let item = question(&SEATS);
    let id = item.id.clone();
    r.end(&fan.gather.id, JoinEnd::Ask { item }, vec![])
        .unwrap();
    let before = r.state(&fan.run);

    let refused = r
        .answer(&id, QuestionChoice::ContinueWithFinished)
        .expect_err("Continue with no branch succeeded is refused");

    let words = refused.to_string();
    assert!(words.contains("no branch succeeded"), "{words}");
    assert!(words.contains("Retry"), "names Retry: {words}");
    assert!(words.contains("Stop"), "names Stop: {words}");
    assert_eq!(r.state(&fan.run), before, "nothing changed");
    assert_eq!(r.step(&fan.gather.id).status, "waiting_human");
    let open = r.reader().inbox_item(&id).unwrap().unwrap();
    assert_eq!(open.status, "open", "the Question stays open");

    r.answer(&id, QuestionChoice::RetryBranches)
        .expect("Retry is still taken");
}

// ------------------------------------------------------------ review round 2 (items 1, 6)
//
// Manager triage 2026-12-02, round 2 (the plan's "Round 2"): written
// before the fixes and seen failing (the plan's "Round 2 red run").

/// A journal time, in milliseconds.
fn millis(t: &str) -> i64 {
    t.parse::<jiff::Timestamp>()
        .unwrap_or_else(|e| panic!("{t:?} is a journal time: {e}"))
        .as_millisecond()
}

/// The wall clock the writer reads, in milliseconds.
fn wall_millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// Round 2, item 1 (one clock for the join deadline; AD-40, D3, D8): the
/// writer sets each deadline from its own clock. `BeginFanOut { timeout_ms }`
/// persists writer now + timeout; `RetryBranches { timeout_ms }` persists
/// the later of the answer's `resolved_at` and writer now, plus timeout.
#[test]
fn the_writer_sets_each_join_deadline_from_its_own_clock_and_the_timeout() {
    let r = rig();
    let fan = r.fan();
    let before = wall_millis();
    r.begin(&fan.gather.id, 60_000).unwrap();
    let after = wall_millis();
    let g = r.step(&fan.gather.id);
    let d = millis(g.join_deadline.as_deref().expect("a deadline"));
    assert!(
        before + 60_000 <= d && d <= after + 60_000,
        "BeginFanOut: the deadline {d} is writer now + 60 s, in [{}, {}]",
        before + 60_000,
        after + 60_000
    );

    let r = rig();
    let (fan, item) = r.asked();
    r.answer(&item, QuestionChoice::RetryBranches).unwrap();
    let resolved = millis(r.item(&item).resolved_at.as_deref().expect("resolved"));
    let before = wall_millis();
    r.retry(&fan.gather.id, &item, 120_000).unwrap();
    let after = wall_millis();
    let d = millis(
        r.step(&fan.gather.id)
            .join_deadline
            .as_deref()
            .expect("a new deadline"),
    );
    assert!(
        resolved.max(before) + 120_000 <= d && d <= resolved.max(after) + 120_000,
        "RetryBranches: the deadline {d} is max(resolved {resolved}, writer now) + 120 s"
    );
}

/// Round 2, item 6: `BeginFanOut` and `RetryBranches` refuse a deadline that
/// is not after the writer's now (a timeout of 0), with nothing changed; a
/// refused Retry stays unapplied and is taken with a real timeout.
#[test]
fn a_join_deadline_that_is_not_after_the_writer_s_now_is_refused() {
    let r = rig();
    let fan = r.fan();
    let before = r.state(&fan.run);
    refused(
        r.begin(&fan.gather.id, 0),
        "BeginFanOut with a timeout of 0",
    );
    assert_eq!(r.state(&fan.run), before, "BeginFanOut: nothing changed");
    assert_eq!(r.step(&fan.gather.id).status, "queued");
    assert!(r.entries("fan_out.begun").is_empty());

    let r = rig();
    let (fan, item) = r.asked();
    r.answer(&item, QuestionChoice::RetryBranches).unwrap();
    let before = r.state(&fan.run);
    refused(
        r.retry(&fan.gather.id, &item, 0),
        "RetryBranches with a timeout of 0",
    );
    assert_eq!(r.state(&fan.run), before, "RetryBranches: nothing changed");
    assert_eq!(r.step(&fan.gather.id).status, "waiting_human");
    let q = r.item(&item);
    assert_eq!(q.choice, Some(QuestionChoice::RetryBranches));
    assert_eq!(q.closed, None, "the answer stays unapplied");
    assert!(r.entries("join.retried").is_empty());

    r.retry(&fan.gather.id, &item, OPEN_MS).unwrap();
    assert_eq!(r.step(&fan.gather.id).status, "waiting_branches");
}

/// Story 4.31 review (low): a hold at the step cap that starts the attempt
/// (`PauseForBudget.start`) is a gate's, and a gate is never a branch. The
/// store does not record which steps are gates, but a branch already cannot
/// be started that way: it runs only as its own seat, and the hold starts
/// with none. Pinned here: refused, nothing written; it stays queued,
/// unnumbered, with no Budget ask. (Passed on its first run.)
#[test]
fn a_branch_is_never_started_and_held_as_a_gate_at_the_step_cap() {
    let r = rig();
    // `first` began and succeeded (place 1), the fan-in waits on its
    // branches (place 2), and the branches are queued, ready to start: the
    // first one to begin would be place 3, past a cap of 2.
    let fan = r.fan();
    let first = r.latest(&fan.run, "first");
    r.start(&first.id, "seat-first");
    r.finish(&first.id, "succeeded");
    r.begin(&fan.gather.id, OPEN_MS).unwrap();
    let branch = fan.branch(SEATS[0]).clone();
    let breach = CapBreach {
        scope: CapScope::Step,
        scope_key: fan.run.clone(),
        period: fan.run.clone(),
        spend_micro: 2,
        reservation_micro: 1,
        cap_micro: 2,
        currency: "USD".into(),
        kind: BreachKind::Over,
        workflows: vec!["wf".into()],
        unit: CapUnit::Count,
    };
    let item = NewInboxItem {
        kind: InboxKind::BudgetAsk,
        title: "The step cap is reached".into(),
        ..failure(&[])
    };

    let why = refused(
        r.exec(WriteCommand::PauseForBudget {
            step_run_id: branch.id.clone(),
            breach,
            item,
            start: Some(GateStart {
                inputs: Vec::new(),
                taint: Taint::Clean,
            }),
        }),
        "a branch held as a gate",
    );
    assert!(why.contains("branch"), "{why}");

    let after = r
        .reader()
        .steps(&fan.run)
        .unwrap()
        .into_iter()
        .find(|s| s.id == branch.id)
        .unwrap();
    assert_eq!(after.status, "queued");
    assert_eq!(after.started_at, None);
    let conn = Connection::open(&r.db).unwrap();
    let begun: Option<i64> = conn
        .query_row(
            "SELECT begun_seq FROM step_runs WHERE id = ?1",
            [&branch.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(begun, None);
    let asks: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM inbox_items WHERE kind = 'budget_ask'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(asks, 0);
}
