//! Epic 3 story 16, review round 1, at the store (tester, 2026-12-03):
//! failing-first tests for the triaged items the store owns.
//!
//! - Item 1 (Q3, lazy expiry): a person's hand-off Review item is refused
//!   at resolve and at apply once the writer's now is at or past its due
//!   time (created + the pinned timeout), with no `ExpireReview` run.
//! - Item 2: `ExpireReview` closes the item `expired` in the same UPDATE as
//!   `expired_at`; `open_items` leaves it out; a stop leaves it as it is.
//! - Item 6 (3.15's re-run rule with a review): a re-run's held delivery
//!   leaves the earlier live delivery and its queued receiving run alone
//!   until its own approve; reject or timeout leaves them unchanged.
//! - Item 7: `Failed { code: "payload" }` commits.
//! - Item 8: a person's reject raises exactly one Failure item naming the
//!   reviewer seat and carrying the note, at least the item's taint.
//! - Item 10: a branch return names a branch the join counted, and none
//!   after a person answered the fan-in's Question.
//! - Items 14, 15: `CommitReview` is refused, nothing written, for a review
//!   step run with no seat and for an output over `JOURNAL_ENTRY_LIMIT`.
//! - Item 16 (DR-247): a stop of an AI review settles its open call and
//!   closes no item; a stop of a person review closes its item.
//!
//! Generic ids only: no department vocabulary.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use am_domain::{Actor, Decision, HumanActor, InboxKind, QuestionChoice, REVIEWER_HAT, Taint};
use am_store::{
    AttemptWrites, BranchCancel, CallPurpose, CallSettlement, DeliveryRow, HandOffPayload,
    InboxItemRow, JOURNAL_ENTRY_LIMIT, JoinEnd, NewBranch, NewHandOff, NewInboxItem, NewReview,
    OnBranchFailure, Reader, ReviewOutcome, RunRow, StepInput, StepRow, StopBy, StopCall, Store,
    StoreError, TryKind, VerdictRow, WriteCommand, new_id,
};
use rusqlite::{Connection, OpenFlags, params};
use serde_json::Value;
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
const TEAM_LEFT: &str = "team-left";
const TEAM_RIGHT: &str = "team-right";
const SEAT: &str = "seat-sender";
const REVIEWER: &str = "seat-reviewer";
const PERSON: &str = "seat-person";
const CANARY: &str = "canary-3-16-round1-7b2d";
const TEN_MINUTES: i64 = 600_000;
/// The fan-out branch seats, in declared order.
const SEATS: [&str; 3] = ["seat-one", "seat-two", "seat-three"];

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

fn reviewer_hat() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

fn refused(result: Result<(), StoreError>, what: &str) -> String {
    match result {
        Err(e) => e.to_string(),
        Ok(()) => panic!("{what}: refused, but it was written"),
    }
}

fn parse_ts(text: &str) -> jiff::Timestamp {
    text.parse::<jiff::Timestamp>()
        .unwrap_or_else(|e| panic!("{text} is not a timestamp: {e}"))
}

fn plus_ms(t: jiff::Timestamp, ms: i64) -> jiff::Timestamp {
    t.checked_add(jiff::SignedDuration::from_millis(ms))
        .unwrap()
}

fn ai_review(max_returns: u32) -> NewReview {
    NewReview {
        seat: REVIEWER.into(),
        team: TEAM_RIGHT.into(),
        person: false,
        max_returns,
        timeout_ms: Some(TEN_MINUTES),
    }
}

fn person_review(max_returns: u32, timeout_ms: Option<i64>) -> NewReview {
    NewReview {
        seat: PERSON.into(),
        team: TEAM_RIGHT.into(),
        person: true,
        max_returns,
        timeout_ms,
    }
}

fn into_step(from: &str, workflow: &str, to: &str, review: Option<NewReview>) -> NewHandOff {
    NewHandOff {
        from_step: from.into(),
        from_team: TEAM_LEFT.into(),
        to_teams: vec![TEAM_RIGHT.into()],
        to_workflow: workflow.into(),
        to_step: Some(to.into()),
        payload: HandOffPayload::Output,
        review,
    }
}

fn into_workflow(to: &str, review: Option<NewReview>) -> NewHandOff {
    NewHandOff {
        from_step: "produce".into(),
        from_team: TEAM_LEFT.into(),
        to_teams: vec![TEAM_RIGHT.into()],
        to_workflow: to.into(),
        to_step: None,
        payload: HandOffPayload::Output,
        review,
    }
}

fn handoff_input(label: &str, taint: Taint) -> StepInput {
    StepInput {
        kind: "handoff".into(),
        from_step_run: None,
        from_item: None,
        from_row: None,
        label: label.into(),
        taint,
    }
}

fn failure(step: &str, taint: Taint) -> NewInboxItem {
    NewInboxItem {
        id: new_id(),
        kind: InboxKind::Failure,
        payload: Some(step.into()),
        taint,
        title: "A reviewed hand-off stopped".into(),
        body: "Step `produce` did not pass its review.".into(),
        max_returns: None,
    }
}

fn review_item(step: &str, max_returns: u32, taint: Taint) -> NewInboxItem {
    NewInboxItem {
        id: new_id(),
        kind: InboxKind::Review,
        payload: Some(step.into()),
        taint,
        title: "Review the hand-off of step produce".into(),
        body: "Step `produce` hands its output on after your review.".into(),
        max_returns: Some(max_returns),
    }
}

fn approve() -> ReviewOutcome {
    ReviewOutcome::Approve { note: None }
}

fn reject(note: &str) -> ReviewOutcome {
    ReviewOutcome::Reject { note: note.into() }
}

fn branch_return(branch: &str) -> ReviewOutcome {
    ReviewOutcome::Return {
        note: "redo that branch".into(),
        branch: Some(branch.into()),
    }
}

/// The writer's clock, settable (`am_store::testing::set_writer_clock`).
/// Process-wide: nextest runs one process per test.
struct Clock(Arc<Mutex<jiff::Timestamp>>);

impl Clock {
    fn at(t: jiff::Timestamp) -> Clock {
        let shared = Arc::new(Mutex::new(t));
        let read = shared.clone();
        am_store::testing::set_writer_clock(Some(Box::new(move || *read.lock().unwrap())));
        Clock(shared)
    }

    fn set(&self, t: jiff::Timestamp) {
        *self.0.lock().unwrap() = t;
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        am_store::testing::set_writer_clock(None);
    }
}

// ------------------------------------------------------------ the rig

#[derive(Debug, PartialEq)]
struct State {
    runs: Vec<RunRow>,
    steps: Vec<StepRow>,
    deliveries: Vec<DeliveryRow>,
    items: Vec<InboxItemRow>,
    verdicts: i64,
    inputs: i64,
    calls_open: i64,
    audit: usize,
}

struct Rig {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Store::open(&db).unwrap();
    Rig {
        _dir: dir,
        db,
        store,
    }
}

#[derive(Debug, Clone)]
struct Held {
    run: String,
    producer: String,
    delivery: DeliveryRow,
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

    fn raw(&self) -> Connection {
        Connection::open(&self.db).unwrap()
    }

    fn ro(&self) -> Connection {
        Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.ro().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn create_with(
        &self,
        workflow: &str,
        steps: &[&str],
        branches: Vec<NewBranch>,
        hand_offs: Vec<NewHandOff>,
    ) -> Result<String, StoreError> {
        let run = Uuid::now_v7().to_string();
        self.exec(WriteCommand::CreateRun {
            run_id: run.clone(),
            workflow: workflow.into(),
            origin: "manual".into(),
            steps: steps.iter().map(|s| s.to_string()).collect(),
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches,
            hand_offs,
        })?;
        Ok(run)
    }

    fn create(
        &self,
        workflow: &str,
        steps: &[&str],
        hand_offs: Vec<NewHandOff>,
    ) -> Result<String, StoreError> {
        self.create_with(workflow, steps, vec![], hand_offs)
    }

    fn latest(&self, run: &str, key: &str) -> StepRow {
        self.reader()
            .steps(run)
            .unwrap()
            .into_iter()
            .filter(|s| s.step_key == key && s.branch_key.is_none())
            .max_by_key(|s| s.attempt)
            .unwrap_or_else(|| panic!("no step {key} in {run}"))
    }

    fn branch(&self, run: &str, seat: &str) -> StepRow {
        self.reader()
            .steps(run)
            .unwrap()
            .into_iter()
            .filter(|s| s.branch_key.as_deref() == Some(seat))
            .max_by_key(|s| s.attempt)
            .unwrap_or_else(|| panic!("no branch {seat} in {run}"))
    }

    fn step(&self, id: &str) -> StepRow {
        let reader = self.reader();
        reader
            .runs()
            .unwrap()
            .into_iter()
            .flat_map(|run| reader.steps(&run.id).unwrap())
            .find(|s| s.id == id)
            .unwrap_or_else(|| panic!("no step run {id}"))
    }

    fn run_row(&self, run: &str) -> RunRow {
        self.reader().run(run).unwrap().unwrap()
    }

    fn start_id(
        &self,
        id: &str,
        seat: &str,
        taint: Taint,
        inputs: Vec<StepInput>,
    ) -> Result<(), StoreError> {
        self.exec(WriteCommand::StartAttempt {
            step_run_id: id.into(),
            inputs,
            taint,
            prompt: vec![],
            writes: AttemptWrites {
                seat: seat.into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        })
    }

    fn start(&self, run: &str, key: &str, taint: Taint) -> String {
        let id = self.latest(run, key).id;
        self.start_id(&id, SEAT, taint, vec![])
            .unwrap_or_else(|e| panic!("start {key}: {e}"));
        id
    }

    fn reserve(&self, step: &str, team: &str) -> String {
        let call = new_id();
        let seq = self.reader().calls_for_step(step).unwrap().len() as i64 + 1;
        self.exec(WriteCommand::ReserveCall {
            step_run_id: step.into(),
            call_id: call.clone(),
            call_seq: seq,
            price: am_domain::money::CallPrice::local(),
            rate: am_domain::money::Rate::none("EUR"),
            counted_input_tokens: 0,
            max_output_tokens: 0,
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
        .unwrap_or_else(|e| panic!("reserve on {step}: {e}"));
        call
    }

    fn finish(&self, step: &str, status: &str) {
        let call = self.reserve(step, TEAM_LEFT);
        self.exec(WriteCommand::SettleAndFinishStep {
            call_id: call,
            usage: None,
            step_run_id: step.into(),
            status: status.into(),
            output: Some(format!("the output of {step}. {CANARY}")),
        })
        .unwrap_or_else(|e| panic!("finish {step} {status}: {e}"));
    }

    fn succeed(&self, step: &str) {
        self.finish(step, "succeeded");
    }

    fn deliveries(&self, run: &str) -> Vec<DeliveryRow> {
        self.reader().deliveries_of_run(run).unwrap()
    }

    fn delivery(&self, id: &str) -> DeliveryRow {
        self.reader().delivery(id).unwrap().unwrap()
    }

    fn delivery_of(&self, run: &str, step: &str) -> DeliveryRow {
        let found: Vec<DeliveryRow> = self
            .deliveries(run)
            .into_iter()
            .filter(|d| d.from_step_run == step)
            .collect();
        assert_eq!(found.len(), 1, "one delivery from {step}: {found:#?}");
        found.into_iter().next().unwrap()
    }

    fn item(&self, id: &str) -> InboxItemRow {
        self.reader().inbox_item(id).unwrap().unwrap()
    }

    fn items(&self, run: &str) -> Vec<InboxItemRow> {
        self.reader().inbox_items(run).unwrap()
    }

    fn verdicts(&self, run: &str) -> Vec<VerdictRow> {
        self.reader().verdicts_of_run(run).unwrap()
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

    fn state(&self) -> State {
        let reader = self.reader();
        let runs = reader.runs().unwrap();
        let (mut steps, mut deliveries, mut items) = (vec![], vec![], vec![]);
        for run in &runs {
            steps.extend(reader.steps(&run.id).unwrap());
            deliveries.extend(reader.deliveries_of_run(&run.id).unwrap());
            items.extend(reader.inbox_items(&run.id).unwrap());
        }
        State {
            runs,
            steps,
            deliveries,
            items,
            verdicts: self.count("SELECT COUNT(*) FROM review_verdicts"),
            inputs: self.count("SELECT COUNT(*) FROM step_inputs"),
            calls_open: self.count("SELECT COUNT(*) FROM model_calls WHERE settled_at IS NULL"),
            audit: self.audit().len(),
        }
    }

    fn held_into_step(&self, workflow: &str, review: NewReview, taint: Taint) -> Held {
        let run = self
            .create(
                workflow,
                &["produce", "check"],
                vec![into_step("produce", workflow, "check", Some(review))],
            )
            .unwrap();
        let producer = self.start(&run, "produce", taint);
        self.succeed(&producer);
        let delivery = self.delivery_of(&run, &producer);
        Held {
            run,
            producer,
            delivery,
        }
    }

    fn held_into_workflow(&self, to: &str, review: NewReview, taint: Taint) -> Held {
        let run = self
            .create(
                &format!("{to}-sender"),
                &["produce", "tail"],
                vec![into_workflow(to, Some(review))],
            )
            .unwrap();
        let producer = self.start(&run, "produce", taint);
        self.succeed(&producer);
        let delivery = self.delivery_of(&run, &producer);
        Held {
            run,
            producer,
            delivery,
        }
    }

    fn start_review(&self, producer: &str) -> Result<String, StoreError> {
        let id = new_id();
        self.exec(WriteCommand::StartReview {
            producer_step_run_id: producer.into(),
            review_step_run_id: id.clone(),
        })?;
        Ok(id)
    }

    fn review(&self, held: &Held) -> String {
        let id = self
            .start_review(&held.producer)
            .unwrap_or_else(|e| panic!("StartReview: {e}"));
        let d = self.delivery(&held.delivery.id);
        self.start_id(
            &id,
            REVIEWER,
            Taint::Clean,
            vec![handoff_input(&d.label, d.taint)],
        )
        .unwrap_or_else(|e| panic!("start the review attempt: {e}"));
        id
    }

    fn commit_out(
        &self,
        review: &str,
        output: String,
        outcome: ReviewOutcome,
        item: Option<NewInboxItem>,
    ) -> Result<(), StoreError> {
        // A refused commit leaves its reservation open, and AD-9 refuses a
        // verdict while another call of the review is open: reuse it.
        let open = self
            .reader()
            .calls_for_step(review)
            .unwrap()
            .into_iter()
            .find(|c| !c.settled)
            .map(|c| c.id);
        let call = open.unwrap_or_else(|| self.reserve(review, TEAM_RIGHT));
        self.exec(WriteCommand::CommitReview {
            review_step_run_id: review.into(),
            settle: Some(CallSettlement {
                call_id: call,
                usage: None,
            }),
            output: Some(output),
            outcome,
            item,
        })
    }

    fn commit(
        &self,
        review: &str,
        outcome: ReviewOutcome,
        item: Option<NewInboxItem>,
    ) -> Result<(), StoreError> {
        self.commit_out(
            review,
            format!("{{\"verdict\":\"...\"}} {CANARY}"),
            outcome,
            item,
        )
    }

    fn raise_item(&self, held: &Held, max_returns: u32) -> String {
        let item = review_item(&held.producer, max_returns, held.delivery.taint);
        let id = item.id.clone();
        self.exec(WriteCommand::RaiseReviewItem {
            producer_step_run_id: held.producer.clone(),
            item,
        })
        .unwrap_or_else(|e| panic!("RaiseReviewItem: {e}"));
        id
    }

    fn resolve(
        &self,
        item: &str,
        decision: Decision,
        note: Option<&str>,
    ) -> Result<(), StoreError> {
        self.store.writer().resolve_inbox_item(
            reviewer_hat(),
            item,
            decision,
            note.map(String::from),
        )
    }

    fn apply(&self, item: &str, past_max: Option<NewInboxItem>) -> Result<(), StoreError> {
        self.exec(WriteCommand::ApplyResolution {
            item_id: item.into(),
            past_max,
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

    /// `tail` of `run` loops back to `produce`; the new `produce` attempt
    /// starts and succeeds (held again): its id.
    fn resend(&self, run: &str) -> String {
        let tail = self.start(run, "tail", Taint::Clean);
        let call = self.reserve(&tail, TEAM_LEFT);
        self.exec(WriteCommand::SettleAndLoopBack {
            call_id: call,
            usage: None,
            step_run_id: tail,
            output: r#"{"reasons":["once more"]}"#.into(),
            to: "produce".into(),
        })
        .unwrap_or_else(|e| panic!("loop back to produce: {e}"));
        let again = self.start(run, "produce", Taint::Clean);
        self.succeed(&again);
        again
    }

    fn children(&self, run: &str) -> Vec<RunRow> {
        let reader = self.reader();
        reader
            .runs()
            .unwrap()
            .into_iter()
            .filter(|r| {
                reader
                    .run_origin(&r.id)
                    .unwrap()
                    .is_some_and(|o| o.parent_run.as_deref() == Some(run))
            })
            .collect()
    }

    /// A fan-out run (`first`, `spread` over [`SEATS`], `gather`, `after`)
    /// whose fan-in `gather` hands its output to `after` under an AI
    /// review. `first` succeeded, the fan-out begun with `timeout_ms`,
    /// `need` and `policy`, every branch started.
    fn fan(&self, workflow: &str, timeout_ms: u64, need: u32, policy: OnBranchFailure) -> String {
        let run = self
            .create_with(
                workflow,
                &["first", "spread", "gather", "after"],
                SEATS
                    .iter()
                    .map(|s| NewBranch {
                        step_key: "spread".into(),
                        branch_key: s.to_string(),
                    })
                    .collect(),
                vec![into_step("gather", workflow, "after", Some(ai_review(2)))],
            )
            .unwrap();
        let first = self.start(&run, "first", Taint::Clean);
        self.succeed(&first);
        self.exec(WriteCommand::BeginFanOut {
            fan_in_step_run_id: self.latest(&run, "gather").id,
            timeout_ms,
            need,
            on_branch_failure: policy,
        })
        .unwrap();
        if timeout_ms < 100 {
            std::thread::sleep(std::time::Duration::from_millis(timeout_ms + 20));
        }
        for seat in SEATS {
            let b = self.branch(&run, seat).id;
            self.start_id(&b, seat, Taint::Clean, vec![])
                .unwrap_or_else(|e| panic!("start branch {seat}: {e}"));
        }
        run
    }

    fn fan_in_inputs(&self, run: &str) -> Vec<StepInput> {
        SEATS
            .iter()
            .map(|seat| {
                let b = self.branch(run, seat);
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

    /// The fan-in of `run` started with its branch inputs and succeeded:
    /// held, and its review started as [`REVIEWER`]. The review's id.
    fn gather_reviewed(&self, run: &str) -> String {
        let gather = self.latest(run, "gather").id;
        self.exec(WriteCommand::StartAttempt {
            step_run_id: gather.clone(),
            inputs: self.fan_in_inputs(run),
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-gather".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        })
        .unwrap_or_else(|e| panic!("start the fan-in: {e}"));
        self.succeed(&gather);
        assert_eq!(self.step(&gather).status, "waiting_review");
        let delivery = self.delivery_of(run, &gather);
        self.review(&Held {
            run: run.into(),
            producer: gather,
            delivery,
        })
    }
}

fn the_failures(r: &Rig, run: &str) -> Vec<InboxItemRow> {
    r.items(run)
        .into_iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect()
}

// ------------------------------------------------------------ item 1

/// Item 1 (Q3, lazy expiry): with no `ExpireReview` run, a person's
/// hand-off Review item is refused at resolve once the writer's now is at
/// or past created + the pinned timeout; before it, both go through. Round
/// 2 item 1: one resolved in time applies even after the due time passed
/// (timeliness is the item's `resolved_at`, not the clock at apply).
#[test]
fn a_person_review_item_past_its_due_time_is_refused_at_resolve_and_apply_without_expire_review() {
    let t0 = parse_ts("2026-12-03T10:00:00.000Z");
    let clock = Clock::at(t0);
    let r = rig();

    // In time: resolves and applies.
    let ok = r.held_into_step(
        "flow-one",
        person_review(2, Some(TEN_MINUTES)),
        Taint::Clean,
    );
    let oi = r.raise_item(&ok, 2);
    assert_eq!(
        parse_ts(&r.item(&oi).created_at),
        t0,
        "stamped by the writer's clock"
    );
    clock.set(plus_ms(t0, TEN_MINUTES - 1));
    r.resolve(&oi, Decision::Approve, None)
        .expect("a resolve one millisecond before the due time");
    r.apply(&oi, None).expect("an apply before the due time");
    assert_eq!(r.step(&ok.producer).status, "succeeded");

    // At the due time exactly: the resolve is refused, nothing written.
    let t0 = plus_ms(t0, 3_600_000);
    clock.set(t0);
    let late = r.held_into_step(
        "flow-two",
        person_review(2, Some(TEN_MINUTES)),
        Taint::Clean,
    );
    let li = r.raise_item(&late, 2);
    for at in [plus_ms(t0, TEN_MINUTES), plus_ms(t0, TEN_MINUTES + 60_000)] {
        clock.set(at);
        for decision in [Decision::Approve, Decision::Return, Decision::Reject] {
            let note = (decision != Decision::Approve).then_some("late words");
            let before = r.state();
            refused(
                r.resolve(&li, decision, note),
                &format!("{decision:?} at {at} (due {})", plus_ms(t0, TEN_MINUTES)),
            );
            assert_eq!(r.state(), before, "{decision:?} at {at}: nothing written");
        }
    }
    assert_eq!(r.item(&li).status, "open");
    assert_eq!(r.step(&late.producer).status, "waiting_review");

    // Round 2 item 1: resolved in time, applied at or after the due time:
    // timeliness is judged by the item's `resolved_at`, so the apply goes
    // through (the person decided in time; only the apply came late).
    let t0 = plus_ms(t0, 3_600_000);
    clock.set(t0);
    let slow = r.held_into_step(
        "flow-three",
        person_review(2, Some(TEN_MINUTES)),
        Taint::Clean,
    );
    let si = r.raise_item(&slow, 2);
    clock.set(plus_ms(t0, TEN_MINUTES - 1000));
    r.resolve(&si, Decision::Approve, None).unwrap();
    clock.set(plus_ms(t0, TEN_MINUTES + 3_600_000));
    r.apply(&si, None)
        .expect("an in-time resolve applies even though the apply comes after the due time");
    assert_eq!(r.step(&slow.producer).status, "succeeded");
    assert_eq!(
        r.delivery(&slow.delivery.id).review.as_deref(),
        Some("approved"),
        "released: the person approved in time"
    );
    let verdicts = r.verdicts(&slow.run);
    assert_eq!(verdicts.len(), 1, "{verdicts:#?}");
    assert_eq!(verdicts[0].verdict, "approve");
    assert_eq!(verdicts[0].item_id.as_deref(), Some(si.as_str()));
    assert!(
        the_failures(&r, &slow.run).is_empty(),
        "no Failure item for an in-time approve"
    );
}

// ------------------------------------------------------------ item 2

/// Item 2 (coordinator, 2026-12-03: keep `expired_at` as the marker, no
/// `inbox_items` rebuild): `ExpireReview` stamps `expired_at` and leaves
/// `closed` as 0019 allows it (NULL); the expired item is never listed as
/// open, never resolved or applied by any decision, and a stop of its run
/// leaves it as it is.
#[test]
fn an_expired_item_is_never_open_never_resolvable_and_left_alone_by_stop() {
    let r = rig();
    let late = r.held_into_step(
        "flow-one",
        person_review(2, Some(TEN_MINUTES)),
        Taint::Clean,
    );
    let li = r.raise_item(&late, 2);
    let created = parse_ts(&r.item(&li).created_at);
    r.exec(WriteCommand::ExpireReview {
        item_id: li.clone(),
        now: format!("{:.3}", plus_ms(created, TEN_MINUTES + 1000)),
        failure: failure(&late.producer, Taint::Clean),
    })
    .unwrap();
    let (closed, expired_at): (Option<String>, Option<String>) = r
        .ro()
        .query_row(
            "SELECT closed, expired_at FROM inbox_items WHERE id = ?1",
            params![li],
            |x| Ok((x.get(0)?, x.get(1)?)),
        )
        .unwrap();
    assert!(expired_at.is_some(), "expired_at is the marker");
    assert_eq!(closed, None, "0019's `closed` is not used for expiry");

    // Never listed as open.
    assert!(
        r.reader().open_items().unwrap().iter().all(|i| i.id != li),
        "an expired item is not open"
    );

    // Never resolvable or applicable, whatever the decision.
    let before = r.item(&li);
    for (decision, note) in [
        (Decision::Approve, None),
        (Decision::Return, Some("a note")),
        (Decision::Reject, Some("a note")),
    ] {
        assert!(
            r.resolve(&li, decision, note).is_err(),
            "{decision:?} on an expired item is refused"
        );
    }
    assert!(
        r.apply(&li, None).is_err(),
        "an expired item is never applied"
    );
    let after = r.item(&li);
    assert_eq!(after.decision, None);
    assert_eq!(after.status, before.status);

    // A stop of that run leaves it as it is (the run already failed, so a
    // refusal for a finished run is the only refusal accepted).
    let closes_before = r.entries("inbox.closed").len();
    if let Err(e) = r.stop(&late.run, vec![]) {
        let words = e.to_string();
        assert!(
            words.contains("has finished"),
            "a stop meets the expired item: {words}"
        );
    }
    let row = r.item(&li);
    assert_eq!(row.closed, None);
    assert_eq!(row.decision, None);
    assert_eq!(row.status, before.status);
    assert_eq!(
        r.entries("inbox.closed").len(),
        closes_before,
        "nothing closed or reopened"
    );
}

// ------------------------------------------------------------ item 6

/// Item 6 (3.15's re-run rule with a review): an approved producer whose
/// into-workflow receiving run is still queued runs again; its new
/// attempt's delivery is held, and while it is held the earlier delivery
/// stays live (delivered, to the same queued run). The new approve
/// supersedes the earlier one and re-points the queued run to the new
/// delivery; a reject or a timeout leaves the earlier one as it was.
#[test]
fn a_held_re_run_leaves_the_live_delivery_and_its_queued_run_until_its_own_approve() {
    let r = rig();
    for (i, end) in ["approve", "reject", "timeout"].into_iter().enumerate() {
        let first = r.held_into_workflow(&format!("flow-recv-{i}"), ai_review(2), Taint::Clean);
        let rv = r.review(&first);
        r.commit(&rv, approve(), None).unwrap();
        let child = Uuid::now_v7().to_string();
        r.exec(WriteCommand::DeliverHandOff {
            delivery_id: first.delivery.id.clone(),
            run_id: child.clone(),
        })
        .unwrap();
        let live = r.delivery(&first.delivery.id);
        assert_eq!(live.status, "delivered");
        assert_eq!(live.to_run.as_deref(), Some(child.as_str()));

        let again = r.resend(&first.run);
        assert_eq!(r.step(&again).status, "waiting_review");
        let held = r.delivery_of(&first.run, &again);
        assert_eq!(held.review.as_deref(), Some("held"));
        // While held: the earlier delivery is live, the queued run its.
        assert_eq!(
            r.delivery(&first.delivery.id),
            live,
            "{end}: the earlier live delivery is untouched while the re-run is held"
        );
        assert_eq!(r.run_row(&child).status, "queued");
        assert_eq!(r.children(&first.run).len(), 1);

        let second = Held {
            run: first.run.clone(),
            producer: again.clone(),
            delivery: held.clone(),
        };
        let rv2 = r.review(&second);
        match end {
            "approve" => {
                r.commit(&rv2, approve(), None).unwrap();
                assert_eq!(r.delivery(&first.delivery.id).status, "superseded");
                let now = r.delivery(&held.id);
                assert_eq!(now.status, "delivered", "re-pointed to the queued run");
                assert_eq!(now.to_run.as_deref(), Some(child.as_str()));
            }
            "reject" => {
                r.commit(&rv2, reject("no"), Some(failure(&again, Taint::Clean)))
                    .unwrap();
                assert_eq!(r.delivery(&first.delivery.id), live, "reject: unchanged");
                assert_eq!(r.delivery(&held.id).status, "cancelled");
            }
            _ => {
                r.commit(
                    &rv2,
                    ReviewOutcome::TimedOut,
                    Some(failure(&again, Taint::Clean)),
                )
                .unwrap();
                assert_eq!(r.delivery(&first.delivery.id), live, "timeout: unchanged");
                assert_eq!(r.delivery(&held.id).status, "cancelled");
            }
        }
        assert_eq!(r.children(&first.run).len(), 1, "{end}: one receiving run");
    }
}

// ------------------------------------------------------------ item 7

/// Item 7 (store half): `Failed { code: "payload" }` with its Failure item
/// commits: the gate failed, the delivery cancelled `failed`.
#[test]
fn a_failed_verdict_with_the_payload_code_commits() {
    let r = rig();
    let held = r.held_into_step("flow-one", ai_review(2), Taint::Clean);
    let rv = r.review(&held);
    let fail = failure(&held.producer, Taint::Clean);
    let fail_id = fail.id.clone();
    r.commit(
        &rv,
        ReviewOutcome::Failed {
            code: "payload".into(),
        },
        Some(fail),
    )
    .expect("the code `payload` is accepted");
    assert_eq!(r.step(&held.producer).status, "failed");
    assert_eq!(r.step(&rv).status, "failed");
    assert_eq!(r.run_row(&held.run).status, "failed");
    let d = r.delivery(&held.delivery.id);
    assert_eq!(d.status, "cancelled");
    assert_eq!(d.review.as_deref(), Some("failed"));
    let f = the_failures(&r, &held.run);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].id, fail_id);
    let v = r.verdicts(&held.run);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].verdict, "failed");
    assert_eq!(v[0].code.as_deref(), Some("payload"));
}

// ------------------------------------------------------------ item 8

/// Item 8: a person's reject of a hand-off Review item fails the producer
/// and the run with exactly one Failure item, naming the reviewer seat and
/// carrying the note, at least the Review item's taint.
#[test]
fn a_persons_reject_raises_one_failure_item_naming_the_reviewer_and_the_note() {
    let r = rig();
    let held = r.held_into_step("flow-one", person_review(2, None), Taint::Tainted);
    let item = r.raise_item(&held, 2);
    assert_eq!(r.item(&item).taint, Taint::Tainted);
    let note = "the totals in part two do not match";
    r.resolve(&item, Decision::Reject, Some(note)).unwrap();
    // The apply as the engine sends it: with no item, or with its Failure
    // item when the store asks for one.
    if let Err(e) = r.apply(&item, None) {
        r.apply(&item, Some(failure(&held.producer, Taint::Clean)))
            .unwrap_or_else(|e2| panic!("apply a reject: {e}; with a Failure item: {e2}"));
    }
    assert_eq!(r.step(&held.producer).status, "failed");
    assert_eq!(r.run_row(&held.run).status, "failed");
    let f = the_failures(&r, &held.run);
    assert_eq!(f.len(), 1, "exactly one Failure item: {f:#?}");
    let words = format!("{}\n{}", f[0].title, f[0].body.words());
    assert!(words.contains(PERSON), "names the reviewer seat: {words}");
    assert!(words.contains(note), "carries the note: {words}");
    assert_eq!(
        f[0].taint,
        Taint::Tainted,
        "at least the Review item's taint"
    );
    assert_eq!(f[0].step_run_id.as_deref(), Some(held.producer.as_str()));
}

// ------------------------------------------------------------ item 10

/// Item 10 (D10, 3.14): a branch return names a branch the fan-in's join
/// counted: one cancelled at the join is refused.
#[test]
fn a_branch_return_naming_a_branch_the_join_did_not_count_is_refused() {
    let r = rig();
    let run = r.fan("flow-fan", 86_400_000, 1, OnBranchFailure::Fail);
    let one = r.branch(&run, SEATS[0]).id;
    r.succeed(&one);
    r.exec(WriteCommand::MeetJoin {
        fan_in_step_run_id: r.latest(&run, "gather").id,
        cancel: SEATS[1..]
            .iter()
            .map(|s| BranchCancel {
                step_run_id: r.branch(&run, s).id,
                call: None,
            })
            .collect(),
    })
    .unwrap();
    let rv = r.gather_reviewed(&run);
    for seat in &SEATS[1..] {
        let before = r.state();
        refused(
            r.commit(&rv, branch_return(seat), None),
            &format!("a return of {seat}, cancelled at the join"),
        );
        // The reservation the rig made is the one row a refusal leaves.
        let after = r.state();
        assert_eq!(after.verdicts, before.verdicts, "{seat}: no verdict");
        assert_eq!(after.steps, before.steps, "{seat}: no attempt queued");
        assert_eq!(after.deliveries, before.deliveries);
    }
    r.commit(&rv, branch_return(SEATS[0]), None)
        .expect("a return of the branch the join counted");
}

/// Item 10: once a person answered the fan-in's Question (3.14's
/// `on_branch_failure: ask`), no branch return is taken, for any branch.
#[test]
fn a_branch_return_after_a_person_answered_the_fan_in_question_is_refused() {
    let r = rig();
    let run = r.fan("flow-fan", 5, 3, OnBranchFailure::Ask);
    r.succeed(&r.branch(&run, SEATS[0]).id);
    r.finish(&r.branch(&run, SEATS[1]).id, "failed");
    let q = NewInboxItem {
        id: new_id(),
        kind: InboxKind::Question,
        payload: None,
        taint: Taint::Clean,
        title: "Some branches of spread did not finish".into(),
        body: "branch:seat-two, branch:seat-three: timed out.".into(),
        max_returns: None,
    };
    let qid = q.id.clone();
    r.exec(WriteCommand::EndJoin {
        fan_in_step_run_id: r.latest(&run, "gather").id,
        outcome: JoinEnd::Ask { item: q },
        cancel: vec![BranchCancel {
            step_run_id: r.branch(&run, SEATS[2]).id,
            call: None,
        }],
    })
    .unwrap();
    r.store
        .writer()
        .answer_question(
            reviewer_hat(),
            &qid,
            QuestionChoice::ContinueWithFinished,
            None,
        )
        .unwrap();
    let rv = r.gather_reviewed(&run);
    for seat in SEATS {
        let before = r.state();
        refused(
            r.commit(&rv, branch_return(seat), None),
            &format!("a return of {seat} after a person's answer"),
        );
        let after = r.state();
        assert_eq!(after.verdicts, before.verdicts, "{seat}: no verdict");
        assert_eq!(after.steps, before.steps, "{seat}: no attempt queued");
    }
}

// ------------------------------------------------------------ item 14

/// Item 14 (AD-24): a review step run with no journaled seat commits no
/// verdict; a verdict's actor is never `Seat("")`.
#[test]
fn commit_review_is_refused_when_the_review_step_run_has_no_seat() {
    let r = rig();
    let held = r.held_into_step("flow-one", ai_review(2), Taint::Clean);
    let rv = r.start_review(&held.producer).unwrap();
    // A running review step run whose seat the journal never set.
    let now = format!("{:.3}", jiff::Timestamp::now());
    r.raw()
        .execute(
            "UPDATE step_runs SET status = 'running', started_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![rv, now],
        )
        .expect("a running review step run with no seat");
    let seat: Option<String> = r
        .ro()
        .query_row(
            "SELECT seat FROM step_runs WHERE id = ?1",
            params![rv],
            |x| x.get(0),
        )
        .unwrap();
    assert_eq!(seat, None);
    let call = r.reserve(&rv, TEAM_RIGHT);
    let before = r.state();
    refused(
        r.exec(WriteCommand::CommitReview {
            review_step_run_id: rv.clone(),
            settle: Some(CallSettlement {
                call_id: call,
                usage: None,
            }),
            output: Some("{\"verdict\":\"approve\"}".into()),
            outcome: approve(),
            item: None,
        }),
        "a verdict of a review with no seat",
    );
    assert_eq!(r.state(), before, "nothing written");
    assert_eq!(
        r.count(
            "SELECT COUNT(*) FROM review_verdicts WHERE json_extract(actor, '$.kind') = 'seat' AND json_extract(actor, '$.seat') = ''"
        ),
        0
    );
}

// ------------------------------------------------------------ item 15

/// Item 15: an output over `JOURNAL_ENTRY_LIMIT` is refused as `SettleCall`
/// refuses an oversized reply, with nothing written.
#[test]
fn commit_review_with_an_output_over_the_journal_limit_is_refused() {
    let r = rig();
    let held = r.held_into_step("flow-one", ai_review(2), Taint::Clean);
    let rv = r.review(&held);
    let call = r.reserve(&rv, TEAM_RIGHT);
    let before = r.state();
    refused(
        r.exec(WriteCommand::CommitReview {
            review_step_run_id: rv.clone(),
            settle: Some(CallSettlement {
                call_id: call.clone(),
                usage: None,
            }),
            output: Some("x".repeat(JOURNAL_ENTRY_LIMIT + 1)),
            outcome: approve(),
            item: None,
        }),
        "an output one byte over the limit",
    );
    assert_eq!(r.state(), before, "nothing written");
    // At the limit it commits.
    r.exec(WriteCommand::CommitReview {
        review_step_run_id: rv,
        settle: Some(CallSettlement {
            call_id: call,
            usage: None,
        }),
        output: Some("x".repeat(JOURNAL_ENTRY_LIMIT)),
        outcome: approve(),
        item: None,
    })
    .expect("an output at the limit");
}

// ------------------------------------------------------------ item 16

/// Item 16 (DR-247): a stop while an AI review runs settles its open call
/// (by the rule: a call that may have been sent settles at its
/// reservation) and closes no item; a stop while a person's item waits
/// closes that item `run_cancelled` and has no call to settle.
#[test]
fn stop_settles_an_ai_reviews_open_call_and_closes_a_persons_item() {
    let r = rig();
    let ai = r.held_into_step("flow-one", ai_review(2), Taint::Clean);
    let rv = r.review(&ai);
    let call = r.reserve(&rv, TEAM_RIGHT);
    r.exec(WriteCommand::MarkSent {
        call_id: call.clone(),
    })
    .unwrap();
    r.stop(
        &ai.run,
        vec![StopCall {
            call_id: call.clone(),
            usage: None,
            release: false,
        }],
    )
    .unwrap();
    let calls = r.reader().calls_for_step(&rv).unwrap();
    let c = calls.iter().find(|c| c.id == call).unwrap();
    assert!(c.settled, "{c:#?}");
    assert_ne!(c.status, "lost", "settled by the stop, not lost: {c:#?}");
    assert_eq!(r.step(&rv).status, "cancelled");
    assert!(r.items(&ai.run).is_empty(), "an AI review has no item");
    let ai_stop: Vec<Value> = r
        .entries("run.cancelled")
        .into_iter()
        .filter(|e| e.to_string().contains(&ai.run))
        .collect();
    assert_eq!(ai_stop.len(), 1, "{ai_stop:#?}");
    let text = ai_stop[0].to_string();
    assert!(text.contains("\"closed_items\":0"), "{text}");
    assert!(text.contains("\"settled_calls\":1"), "{text}");
    assert!(text.contains("\"lost_calls\":0"), "{text}");

    let person = r.held_into_step(
        "flow-two",
        person_review(2, Some(TEN_MINUTES)),
        Taint::Clean,
    );
    let item = r.raise_item(&person, 2);
    r.stop(&person.run, vec![]).unwrap();
    let row = r.item(&item);
    assert_eq!(row.closed.as_deref(), Some("run_cancelled"));
    assert_eq!(row.decision, None);
    assert!(
        r.reader()
            .review_step_of(&person.producer)
            .unwrap()
            .is_none()
    );
    assert!(
        r.reader()
            .calls_for_run(&person.run)
            .unwrap()
            .iter()
            .all(|c| c.step_run_id != person.producer || c.settled)
    );
    let p_stop: Vec<Value> = r
        .entries("run.cancelled")
        .into_iter()
        .filter(|e| e.to_string().contains(&person.run))
        .collect();
    assert_eq!(p_stop.len(), 1);
    let text = p_stop[0].to_string();
    assert!(text.contains("\"closed_items\":1"), "{text}");
    assert!(text.contains("\"settled_calls\":0"), "{text}");
}

/// Item 8, without a note (3.4's resolve takes none on a reject today):
/// the apply still raises exactly one Failure item naming the reviewer
/// seat, at least the Review item's taint.
#[test]
fn a_persons_reject_without_a_note_raises_one_failure_item_naming_the_reviewer() {
    let r = rig();
    let held = r.held_into_step("flow-one", person_review(2, None), Taint::Tainted);
    let item = r.raise_item(&held, 2);
    r.resolve(&item, Decision::Reject, None).unwrap();
    if let Err(e) = r.apply(&item, None) {
        r.apply(&item, Some(failure(&held.producer, Taint::Clean)))
            .unwrap_or_else(|e2| panic!("apply a reject: {e}; with a Failure item: {e2}"));
    }
    assert_eq!(r.step(&held.producer).status, "failed");
    assert_eq!(r.run_row(&held.run).status, "failed");
    let f = the_failures(&r, &held.run);
    assert_eq!(f.len(), 1, "exactly one Failure item: {f:#?}");
    let words = format!("{}\n{}", f[0].title, f[0].body.words());
    assert!(words.contains(PERSON), "names the reviewer seat: {words}");
    assert_eq!(
        f[0].taint,
        Taint::Tainted,
        "at least the Review item's taint"
    );
}
