//! Epic 3 story 11 at the store (AD-8, AD-9, AD-10, AD-20, AD-24, AD-25,
//! AD-28; owner answers of 2026-12-02: Q1 (a) and Q2 with conditions, the
//! gate rule): a person's stop is one writer command, `StopRun`, that leaves
//! no reservation open, releases a call only when the journal proves it was
//! never sent, cancels the running or waiting step and the run, and closes
//! the item a waiting step waits on as "run cancelled", in one transaction.
//!
//! - `WriteCommand::StopRun { run_id, call }` (Human only): the call in
//!   flight (`call`) settles from the usage the provider reported, else at
//!   its reservation, and is released at zero only when its `sent` mark is
//!   `no` (Q2); every other open call of the run settles at its reservation
//!   (`lost`); issued tool calls fail as untrusted; the running or waiting
//!   step and the run are `cancelled`; the item the waiting step waits on is
//!   closed `run_cancelled` (no decision, no note, no resolver). A run that
//!   is already `cancelled` is `no change` (3.18); another finished run and
//!   an unknown run are refused in words.
//! - `WriteCommand::MarkSent { call_id }` (System engine) moves the call's
//!   `sent` mark `no → yes` once, committed before the provider is called;
//!   a trigger refuses every other change. A `released` call needs
//!   `sent = 'no'`, in the writer and in a trigger.
//! - A closed item is refused by every resolve, answer and apply path, and
//!   by a raw `UPDATE` (triggers); a `context_overflows` row of a closed item
//!   never gets `applied_at`.
//! - Migration 0019 is additive behind AD-7's pre-migration copy: old calls
//!   have no `sent` mark (uncertain, never released) and old items no close.
//!
//! The API pinned here (tester, 2026-12-02; the plan's Code Map, "Names the
//! red-run tests compile against"):
//!
//! ```text
//! SCHEMA_VERSION == 19
//! WriteCommand::StopRun { run_id: String, call: Option<StopCall>, by: StopBy }  // Human only
//!     (manager, 2026-12-02: one command; `by` added after the red run)
//! am_store::StopCall { call_id: String, usage: Option<Usage>, release: bool }
//! WriteCommand::MarkSent { call_id: String }                            // System engine
//! CallRow.sent: Option<String>       // "no" | "yes" | None (a call from before 0019)
//! CallRow.status                     // + "released"
//! InboxItemRow.closed: Option<String>    // "run_cancelled"
//! InboxItemRow.closed_at: Option<String>
//! InboxItemRow.closed_by: Option<String> // the person, as resolved_by holds one
//! audit: run.cancelled (args was: running | interrupted | waiting, by),
//!        step.finished, model_call.settled, model_call.lost,
//!        model_call.released, inbox.closed (args item, kind, closed: "run_cancelled")
//! ```
//!
//! Written before migration 0019 and the commands exist (tester,
//! 2026-12-02).
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use am_domain::local::WindowSource;
use am_domain::money::{CallPrice, Rate};
use am_domain::{
    Actor, Decision, HumanActor, InboxKind, QuestionChoice, REVIEWER_HAT, RuntimeLayout, Taint,
    Usage,
};
use am_store::{
    AttemptWrites, CallPurpose, CallRow, InboxItemRow, LedgerRow, NewInboxItem, NewOverflow,
    Reader, RunRow, SCHEMA_VERSION, StepRow, StopBy, StopCall, Store, StoreError, ToolCallRow,
    TryKind, UntrustedText, WriteCommand, new_id,
};
use rusqlite::{Connection, params};
use serde_json::Value;
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
/// The schema version before migration 0019.
const BEFORE_STOP: i64 = 18;
/// Text planted in an item's title and body and in a tool result: it never
/// reaches the audit (AD-25).
const CANARY: &str = "canary-3-11-stop-7c2e-STOP";
/// The reservation of [`Rig::reserve`]: 2,000 counted tokens at 3 USD per
/// million and 1,000 output tokens at 15 USD per million.
const RESERVED_USD: i64 = 21_000;
/// [`usage`] at the same terms: 1,200 × 3 + 90 × 15 micro-USD.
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

/// Every actor but a person.
fn not_a_person() -> Vec<Actor> {
    let id = Uuid::now_v7();
    vec![
        engine(),
        Actor::System {
            component: "resume".into(),
        },
        Actor::Seat {
            seat: "seat-work".into(),
            run: id,
            step: "a".into(),
        },
        Actor::Assistant { proposal: id },
        Actor::Import {
            source: "an import".into(),
        },
    ]
}

/// A company in EUR at 0.92 per USD.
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

fn stop_call(call: &str, usage: Option<Usage>, release: bool) -> Option<StopCall> {
    Some(StopCall {
        call_id: call.into(),
        usage,
        release,
    })
}

fn refused(result: Result<(), StoreError>, what: &str) -> String {
    match result {
        Err(e) => e.to_string(),
        Ok(()) => panic!("{what}: refused, but it was written"),
    }
}

/// Everything a stop could change, as committed.
#[derive(Debug, PartialEq)]
struct State {
    run: RunRow,
    steps: Vec<StepRow>,
    calls: Vec<CallRow>,
    ledger: Vec<LedgerRow>,
    tools: Vec<Vec<ToolCallRow>>,
    items: Vec<InboxItemRow>,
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

    fn stop(&self, run: &str, call: Option<StopCall>) -> Result<(), StoreError> {
        self.exec_as(
            owner(),
            WriteCommand::StopRun {
                run_id: run.into(),
                calls: call.into_iter().collect(),
                by: StopBy::Direct,
                nonce: None,
            },
        )
    }

    /// A running run of `steps` of `workflow`, nothing started: its id.
    fn run_of(&self, workflow: &str, steps: &[&str]) -> String {
        let run = Uuid::now_v7().to_string();
        self.exec(WriteCommand::CreateRun {
            run_id: run.clone(),
            workflow: workflow.into(),
            origin: "manual".into(),
            steps: steps.iter().map(|s| s.to_string()).collect(),
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        })
        .unwrap();
        run
    }

    /// The latest attempt of `key` in `run`.
    fn step(&self, run: &str, key: &str) -> StepRow {
        self.reader()
            .steps(run)
            .unwrap()
            .into_iter()
            .filter(|s| s.step_key == key)
            .max_by_key(|s| s.attempt)
            .unwrap()
    }

    /// A running run of `steps`, its first attempt started:
    /// `(run id, first step run id)`.
    fn attempt_of(&self, workflow: &str, steps: &[&str]) -> (String, String) {
        let run = self.run_of(workflow, steps);
        let step = self.reader().steps(&run).unwrap().remove(0).id;
        self.start(&step, None);
        (run, step)
    }

    fn attempt(&self) -> (String, String) {
        self.attempt_of("wf", &["a", "b"])
    }

    fn start(&self, step: &str, document: Option<&str>) {
        self.exec(WriteCommand::StartAttempt {
            step_run_id: step.into(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-work".into(),
                table: None,
                document: document.map(str::to_string),
            },
            started_at: am_store::now(),
        })
        .unwrap();
    }

    /// A priced reservation of 2,000 counted tokens and 1,000 output
    /// tokens ([`RESERVED_USD`]); its `sent` mark is `no`.
    fn reserve(&self, step: &str) -> String {
        self.reserve_with(step, Taint::Clean)
    }

    /// [`Rig::reserve`] carrying `taint` (the engine's next reservation
    /// after an untrusted result: it raises the attempt's taint).
    fn reserve_with(&self, step: &str, taint: Taint) -> String {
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
            team: "core".into(),
            taint,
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

    fn mark_sent(&self, call: &str) {
        self.exec(WriteCommand::MarkSent {
            call_id: call.into(),
        })
        .unwrap();
    }

    /// A reservation marked sent: the call that streams.
    fn in_flight(&self, step: &str) -> String {
        let call = self.reserve(step);
        self.mark_sent(&call);
        call
    }

    fn settle(&self, call: &str) {
        self.exec(WriteCommand::SettleCall {
            call_id: call.into(),
            usage: Some(usage()),
            left: None,
            reply: None,
        })
        .unwrap();
    }

    fn issue_tool(&self, step: &str, seq: i64, tool: &str) -> String {
        let id = new_id();
        self.exec(WriteCommand::RecordToolCall {
            tool_call_id: id.clone(),
            step_run_id: step.into(),
            call_seq: seq,
            tool: tool.into(),
            status: "issued".into(),
        })
        .unwrap();
        id
    }

    /// `step` (running or queued) waits on a Review item: its id.
    fn wait_on_review(&self, step: &str, taint: Taint) -> String {
        let id = new_id();
        self.exec(WriteCommand::PauseStep {
            step_run_id: step.into(),
            inputs: vec![],
            taint: Taint::Clean,
            item: NewInboxItem {
                id: id.clone(),
                kind: InboxKind::Review,
                payload: None,
                taint,
                title: format!("Review the work {CANARY}"),
                body: format!("Review what step a wrote. {CANARY}"),
                max_returns: Some(2),
            },
        })
        .unwrap();
        id
    }

    /// `step` (running) waits on an overflow Question offering both
    /// choices: the item's id.
    fn wait_on_question(&self, step: &str) -> String {
        let item = new_id();
        self.exec(WriteCommand::PauseForOverflow {
            step_run_id: step.into(),
            overflow: NewOverflow {
                id: new_id(),
                turn: 1,
                link_index: 0,
                account: "local-lmstudio".into(),
                model: "google/gemma-4-e4b".into(),
                prompt_tokens: 38_000,
                output_tokens: 1_000,
                window: 32_768,
                window_source: WindowSource::Loaded,
                warning: None,
            },
            choices: vec![QuestionChoice::SplitInput, QuestionChoice::UseFallback],
            item: NewInboxItem {
                id: item.clone(),
                kind: InboxKind::Question,
                payload: None,
                taint: Taint::Clean,
                title: "Step a does not fit LM Studio › google/gemma-4-e4b".into(),
                body: "The prompt is about 38,000 tokens, plus 1,000 for the answer. Nothing was sent and nothing was cut.".into(),
                max_returns: None,
            },
        })
        .unwrap();
        item
    }

    fn item(&self, id: &str) -> InboxItemRow {
        self.reader().inbox_item(id).unwrap().unwrap()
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
        let steps = reader.steps(run).unwrap();
        State {
            run: reader.run(run).unwrap().unwrap(),
            tools: steps
                .iter()
                .map(|s| reader.tool_calls(&s.id).unwrap())
                .collect(),
            calls: reader.calls_for_run(run).unwrap(),
            ledger: reader.ledger_for_run(run).unwrap(),
            items: reader.inbox_items(run).unwrap(),
            audit: self.audit().len(),
            steps,
        }
    }

    fn raw(&self) -> Connection {
        Connection::open(&self.db).unwrap()
    }
}

/// No call of `run` is open and no ledger row is `reserved` (owner; AD-9).
fn assert_nothing_open(r: &Rig, run: &str) {
    let reader = r.reader();
    let calls = reader.calls_for_run(run).unwrap();
    assert!(
        calls.iter().all(|c| c.settled),
        "no call left open: {calls:#?}"
    );
    let ledger = reader.ledger_for_run(run).unwrap();
    assert!(
        ledger.iter().all(|l| l.state != "reserved"),
        "no reservation left open: {ledger:#?}"
    );
}

fn person_is_owner(entry: &Value) -> bool {
    entry["actor"].to_string().contains("\"person\":\"owner\"")
}

// ------------------------------------------------------------ the call in flight

/// S1 (matrix rows 1 and 2; AD-8, AD-9): a stop with the call in flight and
/// the usage the provider reported: the call settles at that usage, the
/// running step and the run are `cancelled` with their finish times, and
/// the settlement, the step and the run are audited together.
#[test]
fn stop_run_settles_the_open_call_and_cancels_the_step_and_the_run_in_one_transaction() {
    let r = rig();
    let (run, step) = r.attempt();
    let call = r.in_flight(&step);

    r.stop(&run, stop_call(&call, Some(usage()), false))
        .unwrap();

    let row = r.run_row(&run);
    assert_eq!(row.status, "cancelled");
    assert!(row.finished_at.is_some());
    let a = r.step(&run, "a");
    assert_eq!(a.status, "cancelled");
    assert!(a.finished_at.is_some());
    let c = r.call(&run, &call);
    assert!(c.settled, "{c:#?}");
    assert_ne!(c.status, "released");
    assert_eq!(c.input_tokens, Some(1_200));
    assert_eq!(c.output_tokens, Some(90));
    let l = r.ledger_of(&run, &call);
    assert_eq!(l.state, "settled");
    assert_eq!(l.settled_micro_usd, Some(USAGE_USD), "priced at the usage");
    assert!(
        l.settled_micro_company
            .is_some_and(|m| m > 0 && Some(m) < l.reserved_micro_company),
        "{l:#?}"
    );
    assert_nothing_open(&r, &run);
    for action in ["run.cancelled", "step.finished", "model_call.settled"] {
        assert!(
            r.audit()
                .iter()
                .any(|e| e["action"].as_str().is_some_and(|a| a.contains(action))),
            "{action} is audited"
        );
    }
    // Nothing half: never a cancelled step under a running run.
    let steps = r.reader().steps(&run).unwrap();
    assert!(steps.iter().all(|s| s.status != "running"), "{steps:#?}");
    assert_eq!(r.reader().verify_audit_chain().unwrap(), None);
}

/// S2 (matrix row 1; AD-9): a stop whose call reported no usage settles at
/// the reservation, in both currencies.
#[test]
fn stop_run_without_usage_settles_at_the_reservation() {
    let r = rig();
    let (run, step) = r.attempt();
    let call = r.in_flight(&step);

    r.stop(&run, stop_call(&call, None, false)).unwrap();

    let c = r.call(&run, &call);
    assert!(c.settled);
    assert_ne!(c.status, "released");
    let l = r.ledger_of(&run, &call);
    assert_eq!(l.settled_micro_usd, Some(RESERVED_USD));
    assert_eq!(l.settled_micro_usd, Some(l.reserved_micro_usd));
    assert_eq!(l.settled_micro_company, l.reserved_micro_company);
    assert_eq!(r.step(&run, "a").status, "cancelled");
    assert_eq!(r.run_row(&run).status, "cancelled");
    assert_nothing_open(&r, &run);
}

// ------------------------------------------------------------ Q2: release only on proof

/// S3 (matrix row 4; owner Q2): a reservation whose `sent` mark is still
/// `no` (the journal proves it was never sent) is released at zero in both
/// currencies, audited `model_call.released`.
#[test]
fn stop_run_releases_a_call_the_journal_shows_was_never_sent() {
    let r = rig();
    let (run, step) = r.attempt();
    let call = r.reserve(&step);
    assert_eq!(r.call(&run, &call).sent.as_deref(), Some("no"));

    r.stop(&run, stop_call(&call, None, true)).unwrap();

    let c = r.call(&run, &call);
    assert_eq!(c.status, "released");
    assert!(c.settled);
    assert_eq!(c.sent.as_deref(), Some("no"));
    let l = r.ledger_of(&run, &call);
    assert_ne!(l.state, "reserved");
    assert_eq!(l.settled_micro_usd, Some(0));
    assert_eq!(l.settled_micro_company, Some(0));
    assert_eq!(
        l.reserved_micro_usd, RESERVED_USD,
        "the reservation is kept"
    );
    let released = r.entries("model_call.released");
    assert_eq!(released.len(), 1, "{released:#?}");
    assert!(released[0].to_string().contains(&call));
    assert_eq!(r.run_row(&run).status, "cancelled");
    assert_nothing_open(&r, &run);
}

/// S4 (matrix row 5; Q2, uncertain): a call marked sent and not yet
/// streamed settles at its reservation; a release of it is refused with
/// nothing changed, and it is never released.
#[test]
fn stop_run_settles_a_call_marked_sent_at_the_reservation_and_never_releases_it() {
    let r = rig();
    let (run, step) = r.attempt();
    let call = r.in_flight(&step);
    assert_eq!(r.call(&run, &call).sent.as_deref(), Some("yes"));

    let before = r.state(&run);
    let words = refused(
        r.stop(&run, stop_call(&call, None, true)),
        "a release of a call marked sent",
    );
    assert!(!words.is_empty());
    assert_eq!(r.state(&run), before, "nothing changed");

    r.stop(&run, stop_call(&call, None, false)).unwrap();

    let c = r.call(&run, &call);
    assert_ne!(c.status, "released");
    assert!(c.settled);
    let l = r.ledger_of(&run, &call);
    assert_eq!(l.settled_micro_usd, Some(RESERVED_USD));
    assert_eq!(l.settled_micro_company, l.reserved_micro_company);
    assert!(r.entries("model_call.released").is_empty());
    assert_eq!(r.run_row(&run).status, "cancelled");
}

/// S5 (matrix row 6; Q2, no mark): an open call from before 0019 has no
/// `sent` mark, so it is uncertain: a release is refused by the writer and
/// by the trigger, and the stop settles it at its reservation (`lost`).
#[test]
fn a_call_from_before_0019_is_uncertain_and_never_released() {
    let dir = tempfile::tempdir().unwrap();
    let path = database_at_18(dir.path());
    rows_at_18(&path);
    let (store, _report) = am_store::open_runtime(&layout(dir.path()), "test-mac".into()).unwrap();
    let w = store.writer();
    let reader = || store.reader().unwrap();
    let call = || {
        reader()
            .calls_for_run("r1")
            .unwrap()
            .into_iter()
            .find(|c| c.id == "c1")
            .unwrap()
    };
    assert_eq!(call().sent, None, "a call from before 0019 has no mark");
    assert!(!call().settled);

    let refusal = w.exec(
        owner(),
        WriteCommand::StopRun {
            run_id: "r1".into(),
            calls: stop_call("c1", None, true).into_iter().collect(),
            by: StopBy::Direct,
            nonce: None,
        },
    );
    assert!(refusal.is_err(), "a release of an unmarked call is refused");
    assert_eq!(reader().run("r1").unwrap().unwrap().status, "running");
    assert!(!call().settled);
    let raw = Connection::open(&path).unwrap();
    assert!(
        raw.execute(
            "UPDATE model_calls SET status = 'released', settled = 1 WHERE id = 'c1'",
            []
        )
        .is_err(),
        "the trigger refuses a release with no mark"
    );
    drop(raw);

    w.exec(
        owner(),
        WriteCommand::StopRun {
            run_id: "r1".into(),
            calls: vec![],
            by: StopBy::Direct,
            nonce: None,
        },
    )
    .unwrap();

    let c = call();
    assert_eq!(c.status, "lost");
    assert!(c.settled);
    assert_eq!(c.sent, None, "the stop writes no mark");
    let l = reader()
        .ledger_for_run("r1")
        .unwrap()
        .into_iter()
        .find(|l| l.model_call_id == "c1")
        .unwrap();
    assert_eq!(l.settled_micro_usd, Some(RESERVED_USD));
    assert_eq!(l.settled_micro_company, l.reserved_micro_company);
    assert_eq!(reader().run("r1").unwrap().unwrap().status, "cancelled");
}

/// S6 (Boundaries, "Release only on proof"): the writer refuses a release
/// of a call marked sent, of a call already settled, of an unknown call and
/// of another run's call, each with nothing changed; a trigger refuses a raw
/// release of a call marked sent.
#[test]
fn release_is_refused_by_the_writer_and_the_trigger_unless_sent_is_no() {
    let r = rig();
    let (run, step) = r.attempt();
    let settled = r.in_flight(&step);
    r.settle(&settled);
    let sent = r.in_flight(&step);
    let (other_run, other_step) = r.attempt_of("other", &["a"]);
    let others = r.reserve(&other_step);

    let before = r.state(&run);
    let before_other = r.state(&other_run);
    for (call, what) in [
        (sent.as_str(), "marked sent"),
        (settled.as_str(), "settled already"),
        ("no-such-call", "unknown"),
        (others.as_str(), "another run's"),
    ] {
        let words = refused(r.stop(&run, stop_call(call, None, true)), what);
        assert!(!words.is_empty(), "{what}");
        assert_eq!(r.state(&run), before, "{what}: nothing changed");
        assert_eq!(r.state(&other_run), before_other, "{what}");
    }

    let c = r.raw();
    for sql in [
        "UPDATE model_calls SET status = 'released' WHERE id = ?1",
        "UPDATE model_calls SET status = 'released', settled = 1 WHERE id = ?1",
    ] {
        assert!(c.execute(sql, params![sent]).is_err(), "{sql}");
    }
    drop(c);
    assert_eq!(r.state(&run), before);
}

/// S7 (D7): a reservation journals `sent = 'no'`; `MarkSent` (the engine)
/// moves it to `yes` once; a second mark changes nothing; a person never
/// marks; a raw move back to `no` or to none is refused by the trigger.
#[test]
fn the_sent_mark_goes_from_no_to_yes_once_and_never_back() {
    let r = rig();
    let (run, step) = r.attempt();
    let call = r.reserve(&step);
    assert_eq!(r.call(&run, &call).sent.as_deref(), Some("no"));

    let before = r.state(&run);
    assert!(
        r.exec_as(
            owner(),
            WriteCommand::MarkSent {
                call_id: call.clone()
            }
        )
        .is_err(),
        "only the engine marks a call sent"
    );
    assert_eq!(r.state(&run), before);

    r.mark_sent(&call);
    assert_eq!(r.call(&run, &call).sent.as_deref(), Some("yes"));
    let marked = r.state(&run);
    match r.exec(WriteCommand::MarkSent {
        call_id: call.clone(),
    }) {
        Ok(()) => {}
        Err(e) => assert!(!e.to_string().is_empty()),
    }
    let again = r.state(&run);
    assert_eq!(again.calls, marked.calls, "a second mark changes nothing");
    assert!(
        r.exec(WriteCommand::MarkSent {
            call_id: "no-such-call".into()
        })
        .is_err(),
        "an unknown call"
    );

    let c = r.raw();
    for sql in [
        "UPDATE model_calls SET sent = 'no' WHERE id = ?1",
        "UPDATE model_calls SET sent = NULL WHERE id = ?1",
        "UPDATE model_calls SET sent = 'maybe' WHERE id = ?1",
    ] {
        assert!(c.execute(sql, params![call]).is_err(), "{sql}");
    }
    drop(c);
    assert_eq!(r.call(&run, &call).sent.as_deref(), Some("yes"));

    // A mark on a call that was released or settled is refused too: the
    // send it authorises can no longer happen.
    let (run2, step2) = r.attempt_of("other", &["a"]);
    let never = r.reserve(&step2);
    r.stop(&run2, stop_call(&never, None, true)).unwrap();
    assert!(
        r.exec(WriteCommand::MarkSent {
            call_id: never.clone()
        })
        .is_err(),
        "a released call is never marked sent"
    );
    assert_eq!(r.call(&run2, &never).sent.as_deref(), Some("no"));
}

/// S8 (owner: "settle or release every open reservation"; AD-9): with the
/// call in flight and another call of the run left open (an earlier try
/// marked sent), the stop leaves no call open and no ledger row reserved:
/// the call in flight at its usage, the other at its reservation (`lost`).
#[test]
fn stop_run_leaves_no_open_reservation_in_the_run() {
    let r = rig();
    let (run, step) = r.attempt();
    let settled = r.in_flight(&step);
    r.settle(&settled);
    let left_open = r.in_flight(&step);
    let current = r.in_flight(&step);

    r.stop(&run, stop_call(&current, Some(usage()), false))
        .unwrap();

    assert_nothing_open(&r, &run);
    assert_eq!(
        r.ledger_of(&run, &current).settled_micro_usd,
        Some(USAGE_USD)
    );
    let other = r.call(&run, &left_open);
    assert_eq!(other.status, "lost");
    let l = r.ledger_of(&run, &left_open);
    assert_eq!(l.settled_micro_usd, Some(l.reserved_micro_usd));
    assert_eq!(l.settled_micro_company, l.reserved_micro_company);
    assert_eq!(
        r.ledger_of(&run, &settled).settled_micro_usd,
        Some(USAGE_USD),
        "a settled call is never settled again"
    );
    let lost = r.entries("model_call.lost");
    assert_eq!(lost.len(), 1, "{lost:#?}");
    assert!(lost[0].to_string().contains(&left_open));
}

/// S9 (matrix row 12; AD-10): an issued tool call fails, its result kind
/// `untrusted`; a finished tool call keeps its status and its result.
#[test]
fn stop_run_fails_issued_tool_calls_as_untrusted_and_keeps_finished_results() {
    let r = rig();
    let (run, step) = r.attempt();
    let first = r.in_flight(&step);
    r.settle(&first);
    let done = r.issue_tool(&step, 1, "fixture_read");
    r.exec(WriteCommand::FinishToolCall {
        tool_call_id: done.clone(),
        status: "succeeded".into(),
        result: Some(UntrustedText {
            text: format!("the page said {CANARY}"),
            taint: Taint::Tainted,
            label: None,
        }),
    })
    .unwrap();
    // The next turn's reservation carries the untrusted result's taint
    // (AD-10), so the attempt is tainted before the stop (manager-approved
    // fix, 2026-12-02: the red-run setup never tainted it).
    let next = r.reserve_with(&step, Taint::Tainted);
    r.settle(&next);
    assert_eq!(r.step(&run, "a").taint, Taint::Tainted, "tainted before");
    // Its own call sequence number (0010: a tool call is never replaced).
    let issued = r.issue_tool(&step, 2, "fixture_read");
    let finished_before = r
        .reader()
        .tool_calls(&step)
        .unwrap()
        .into_iter()
        .find(|t| t.id == done)
        .unwrap();

    r.stop(&run, None).unwrap();

    let tools = r.reader().tool_calls(&step).unwrap();
    let after_issued = tools.iter().find(|t| t.id == issued).unwrap();
    assert_eq!(after_issued.status, "failed");
    assert_eq!(after_issued.result_kind.as_deref(), Some("untrusted"));
    let after_done = tools.iter().find(|t| t.id == done).unwrap();
    assert_eq!(*after_done, finished_before, "a finished result is kept");
    assert_eq!(r.step(&run, "a").status, "cancelled");
    assert_eq!(r.step(&run, "a").taint, Taint::Tainted, "taint kept");
}

// ------------------------------------------------------------ who, and when

/// S10 (matrix row 27; AD-24, AD-28): only a person stops a run; every
/// other actor is refused with nothing changed, a waiting run's item
/// included.
#[test]
fn stop_run_is_refused_for_every_actor_but_a_person() {
    let r = rig();
    let (run, step) = r.attempt();
    let call = r.in_flight(&step);
    let (waiting, gate) = r.attempt_of("gated", &["approve"]);
    let item = r.wait_on_review(&gate, Taint::Clean);

    let before = r.state(&run);
    let before_waiting = r.state(&waiting);
    for actor in not_a_person() {
        for (id, call) in [
            (run.as_str(), stop_call(&call, None, false)),
            (run.as_str(), None),
            (waiting.as_str(), None),
        ] {
            let refusal = r.exec_as(
                actor.clone(),
                WriteCommand::StopRun {
                    run_id: id.into(),
                    calls: call.into_iter().collect(),
                    by: StopBy::Direct,
                    nonce: None,
                },
            );
            assert!(refusal.is_err(), "{actor:?} never stops a run");
        }
        assert_eq!(r.state(&run), before, "{actor:?}");
        assert_eq!(r.state(&waiting), before_waiting, "{actor:?}");
    }
    assert_eq!(r.item(&item).closed, None);
}

/// S11 (matrix row 28; story 3.18): a stop of a run already `cancelled` is
/// `no change` (nothing written); a stop of a `succeeded` or `failed` run
/// and of an unknown run is refused in words, with nothing written.
#[test]
fn stop_run_on_a_cancelled_run_is_no_change_and_on_another_finished_run_is_refused() {
    let r = rig();
    let (run, step) = r.attempt();
    let call = r.in_flight(&step);
    r.stop(&run, stop_call(&call, None, false)).unwrap();
    let before = r.state(&run);

    r.stop(&run, None).unwrap();
    r.stop(&run, stop_call(&call, None, false)).unwrap();

    assert_eq!(r.state(&run), before, "no change");
    assert_eq!(r.entries("run.cancelled").len(), 1);

    let (done, done_step) = r.attempt_of("done", &["a"]);
    r.exec(WriteCommand::FinishStep {
        step_run_id: done_step,
        status: "succeeded".into(),
        output: Some("done".into()),
    })
    .unwrap();
    r.exec(WriteCommand::FinishRun {
        run_id: done.clone(),
        status: "succeeded".into(),
    })
    .unwrap();
    let (failed, failed_step) = r.attempt_of("failing", &["a"]);
    r.exec(WriteCommand::FinishStep {
        step_run_id: failed_step,
        status: "failed".into(),
        output: None,
    })
    .unwrap();
    r.exec(WriteCommand::FinishRun {
        run_id: failed.clone(),
        status: "failed".into(),
    })
    .unwrap();
    for finished in [&done, &failed] {
        let before = r.state(finished);
        let words = refused(r.stop(finished, None), "a finished run");
        assert!(!words.is_empty());
        assert_eq!(r.state(finished), before, "nothing written");
    }
    let audit = r.audit().len();
    let words = refused(r.stop("no-such-run", None), "an unknown run");
    assert!(words.contains("no-such-run"), "{words}");
    assert_eq!(r.audit().len(), audit);
}

/// S12 (plan decision 1; AD-8): a stopped run is final: `interrupted_runs` never lists
/// it, its queued later step stays `queued` and can never start.
#[test]
fn a_stopped_run_is_final() {
    let r = rig();
    let (run, step) = r.attempt();
    let call = r.in_flight(&step);
    assert!(
        r.reader()
            .interrupted_runs()
            .unwrap()
            .iter()
            .any(|x| x.id == run),
        "before the stop, an open call makes the run interrupted"
    );

    r.stop(&run, stop_call(&call, None, false)).unwrap();

    assert!(
        r.reader()
            .interrupted_runs()
            .unwrap()
            .iter()
            .all(|x| x.id != run),
        "a cancelled run is not resumed"
    );
    assert!(
        r.reader()
            .unfinished_runs()
            .unwrap()
            .iter()
            .all(|x| x.id != run),
        "a cancelled run is finished"
    );
    let b = r.step(&run, "b");
    assert_eq!(b.status, "queued", "a later step stays queued");
    let before = r.state(&run);
    assert!(
        r.exec(WriteCommand::StartAttempt {
            step_run_id: b.id.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-work".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        })
        .is_err(),
        "it never starts"
    );
    assert!(
        r.exec(WriteCommand::StartStep {
            step_run_id: b.id.clone()
        })
        .is_err()
    );
    assert!(
        r.exec(WriteCommand::ReserveCall {
            step_run_id: step.clone(),
            call_id: new_id(),
            call_seq: 9,
            price: cloud(),
            rate: eur(),
            counted_input_tokens: 1,
            max_output_tokens: 1,
            week: "2026-11-30".into(),
            team: "core".into(),
            taint: Taint::Clean,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: "a".into(),
            model: "m".into(),
            turn: 9,
            try_kind: TryKind::First,
            window: None,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        })
        .is_err(),
        "a cancelled step reserves nothing"
    );
    assert_eq!(r.state(&run), before);
}

/// S13 (AD-24, AD-25): the stop's audit names the person and holds ids,
/// amounts and counts, never text: `run.cancelled` with `was` and `by`,
/// `step.finished`, the settlement, and no item title, body or tool result.
#[test]
fn stop_run_audit_holds_ids_and_amounts_only_and_names_the_person() {
    let r = rig();
    let (run, step) = r.attempt();
    let first = r.in_flight(&step);
    r.settle(&first);
    let tool = r.issue_tool(&step, 1, "fixture_read");
    let call = r.in_flight(&step);
    let from = r.audit().len();

    r.stop(&run, stop_call(&call, None, false)).unwrap();

    let stop: Vec<Value> = r.audit().into_iter().skip(from).collect();
    assert!(!stop.is_empty());
    for e in &stop {
        assert!(person_is_owner(e), "every entry names the person: {e}");
        let text = e.to_string();
        assert!(!text.contains(CANARY), "{text}");
    }
    let cancelled: Vec<&Value> = stop
        .iter()
        .filter(|e| e["action"] == "run.cancelled")
        .collect();
    assert_eq!(cancelled.len(), 1, "{stop:#?}");
    assert_eq!(cancelled[0]["args"]["was"], "running");
    assert!(
        !cancelled[0]["args"]["by"].is_null(),
        "`by` is audited: {}",
        cancelled[0]
    );
    assert!(cancelled[0].to_string().contains(&run));
    let settled: Vec<&Value> = stop
        .iter()
        .filter(|e| {
            e["action"]
                .as_str()
                .is_some_and(|a| a.contains("model_call.settled"))
        })
        .collect();
    assert_eq!(settled.len(), 1, "{stop:#?}");
    let s = settled[0].to_string();
    assert!(s.contains(&call), "{s}");
    assert!(s.contains(&RESERVED_USD.to_string()), "the amount: {s}");
    assert!(
        stop.iter().any(|e| e["action"]
            .as_str()
            .is_some_and(|a| a.contains("step.finished"))),
        "{stop:#?}"
    );
    assert!(
        stop.iter().any(|e| e.to_string().contains(&tool)),
        "the failed tool call is named by id"
    );
    assert_eq!(r.reader().verify_audit_chain().unwrap(), None);
}

// ------------------------------------------------------------ waiting at a gate (plan decision 2)

/// S14 (plan decision 2, matrix row 13; AD-8, AD-28 as amended): a run waiting at a gate
/// is stopped: the step `waiting_human → cancelled`, the run `cancelled`,
/// the item closed `run_cancelled` by the person, with no decision, note or
/// resolver, its kind, title, body and taint kept; audited `inbox.closed`
/// and `run.cancelled` (`was: waiting`); no reservation open.
#[test]
fn stop_run_cancels_a_waiting_run_and_closes_its_item_run_cancelled() {
    let r = rig();
    let (run, step) = r.attempt_of("gated", &["work", "after"]);
    let call = r.in_flight(&step);
    r.settle(&call);
    let item = r.wait_on_review(&step, Taint::Tainted);
    assert_eq!(r.step(&run, "work").status, "waiting_human");
    let before = r.item(&item);

    r.stop(&run, None).unwrap();

    assert_eq!(r.step(&run, "work").status, "cancelled");
    assert_eq!(r.step(&run, "after").status, "queued");
    assert_eq!(r.run_row(&run).status, "cancelled");
    let after = r.item(&item);
    assert_eq!(after.closed.as_deref(), Some("run_cancelled"));
    assert!(after.closed_at.is_some());
    assert!(
        after
            .closed_by
            .as_deref()
            .is_some_and(|b| b.contains("owner")),
        "{after:#?}"
    );
    assert_eq!(after.status, before.status, "a close is not a resolution");
    assert_eq!(after.decision, None);
    assert_eq!(after.note, None);
    assert_eq!(after.resolved_by, None);
    assert_eq!(after.resolved_at, None);
    assert_eq!(after.kind, InboxKind::Review);
    assert_eq!(after.title, before.title);
    assert_eq!(after.body.words(), before.body.words());
    assert_eq!(after.taint, Taint::Tainted);
    assert_nothing_open(&r, &run);
    let closed = r.entries("inbox.closed");
    assert_eq!(closed.len(), 1, "{closed:#?}");
    assert_eq!(closed[0]["args"]["item"], item.as_str());
    assert_eq!(closed[0]["args"]["kind"], "review");
    assert_eq!(closed[0]["args"]["closed"], "run_cancelled");
    assert!(person_is_owner(&closed[0]));
    let cancelled = r.entries("run.cancelled");
    assert_eq!(cancelled.len(), 1);
    assert_eq!(cancelled[0]["args"]["was"], "waiting");
    assert!(!r.audit().iter().any(|e| e.to_string().contains(CANARY)));
}

/// S15 (D13; AD-28 as amended): a closed item can never be resolved,
/// answered or applied: `resolve_inbox_item`, `answer_question`,
/// `ApplyAnswer` and `ApplyResolution` are refused in words with nothing
/// changed, and a raw `UPDATE` is refused by the triggers.
#[test]
fn a_closed_item_can_never_be_resolved_answered_or_applied() {
    let r = rig();
    // A Review at a gate.
    let (gated, gate) = r.attempt_of("gated", &["approve"]);
    let review = r.wait_on_review(&gate, Taint::Clean);
    // An overflow Question.
    let (asking, work) = r.attempt_of("asking", &["a", "b"]);
    let question = r.wait_on_question(&work);

    r.stop(&gated, None).unwrap();
    r.stop(&asking, None).unwrap();
    assert_eq!(r.item(&review).closed.as_deref(), Some("run_cancelled"));
    assert_eq!(r.item(&question).closed.as_deref(), Some("run_cancelled"));

    let before = (r.state(&gated), r.state(&asking));
    let w = r.store.writer();
    for decision in [Decision::Approve, Decision::Return, Decision::Reject] {
        let note = (decision == Decision::Return).then(|| "Do it again.".to_string());
        let words = refused(
            w.resolve_inbox_item(reviewer(), &review, decision, note),
            "a resolve of a closed Review",
        );
        assert!(words.to_lowercase().contains("cancel"), "{words}");
    }
    for choice in [QuestionChoice::UseFallback, QuestionChoice::SplitInput] {
        let words = refused(
            w.answer_question(reviewer(), &question, choice, None),
            "an answer to a closed Question",
        );
        assert!(words.to_lowercase().contains("cancel"), "{words}");
    }
    assert!(
        w.resolve_inbox_item(reviewer(), &question, Decision::Answer, Some("yes".into()))
            .is_err()
    );
    assert!(
        r.exec(WriteCommand::ApplyResolution {
            item_id: review.clone(),
            past_max: None,
        })
        .is_err()
    );
    assert!(
        r.exec(WriteCommand::ApplyAnswer {
            item_id: question.clone(),
            words: None,
        })
        .is_err()
    );
    assert_eq!((r.state(&gated), r.state(&asking)), before);

    let c = r.raw();
    for sql in [
        "UPDATE inbox_items SET status = 'resolved', decision = 'approve', resolved_at = '2030-01-01T00:00:00.000Z', resolved_by = '{}' WHERE id = ?1",
        "UPDATE inbox_items SET decision = 'approve' WHERE id = ?1",
        "UPDATE inbox_items SET note = 'later' WHERE id = ?1",
        "UPDATE inbox_items SET closed = NULL WHERE id = ?1",
        "UPDATE inbox_items SET closed_at = '2030-01-01T00:00:00.000Z' WHERE id = ?1",
        "UPDATE inbox_items SET closed = 'other' WHERE id = ?1",
    ] {
        assert!(c.execute(sql, params![review]).is_err(), "{sql}");
    }
    assert!(
        c.execute(
            "UPDATE inbox_items SET choice = 'use_fallback' WHERE id = ?1",
            params![question]
        )
        .is_err()
    );
    assert!(
        c.execute(
            "UPDATE context_overflows SET applied_at = '2030-01-01T00:00:00.000Z', choice = 'use_fallback' WHERE item_id = ?1",
            params![question]
        )
        .is_err(),
        "a closed item's overflow is never applied"
    );
    drop(c);
    assert_eq!((r.state(&gated), r.state(&asking)), before);
    assert!(
        r.reader()
            .overflow_for_item(&question)
            .unwrap()
            .unwrap()
            .applied_at
            .is_none()
    );
}

/// S16 (plan decision 2, matrix row 15): a decision recorded before the stop and not
/// applied (a Review approved, a Question answered Use fallback) stays
/// recorded, is closed `run_cancelled` and is never applied.
#[test]
fn a_recorded_but_unapplied_decision_is_closed_and_never_applied() {
    let r = rig();
    // A Review approved, not applied.
    let (gated, gate) = r.attempt_of("gated", &["approve", "after"]);
    let review = r.wait_on_review(&gate, Taint::Clean);
    r.store
        .writer()
        .resolve_inbox_item(reviewer(), &review, Decision::Approve, None)
        .unwrap();
    // A Question answered, not applied.
    let (asking, work) = r.attempt_of("asking", &["a", "b"]);
    let question = r.wait_on_question(&work);
    r.store
        .writer()
        .answer_question(
            reviewer(),
            &question,
            QuestionChoice::UseFallback,
            Some("Use the summary.".into()),
        )
        .unwrap();
    let (review_before, question_before) = (r.item(&review), r.item(&question));

    r.stop(&gated, None).unwrap();
    r.stop(&asking, None).unwrap();

    for (run, item, before) in [
        (&gated, &review, &review_before),
        (&asking, &question, &question_before),
    ] {
        assert_eq!(r.run_row(run).status, "cancelled");
        let after = r.item(item);
        assert_eq!(after.closed.as_deref(), Some("run_cancelled"));
        assert_eq!(after.status, "resolved", "the decision stays recorded");
        assert_eq!(after.decision, before.decision);
        assert_eq!(after.note, before.note);
        assert_eq!(after.resolved_by, before.resolved_by);
        assert_eq!(after.resolved_at, before.resolved_at);
        assert_eq!(after.choice, before.choice);
        assert_nothing_open(&r, run);
    }
    assert_eq!(r.step(&gated, "approve").status, "cancelled");
    assert_eq!(r.step(&gated, "after").status, "queued");
    assert_eq!(r.step(&asking, "a").status, "cancelled");

    let before = (r.state(&gated), r.state(&asking));
    assert!(
        r.exec(WriteCommand::ApplyResolution {
            item_id: review.clone(),
            past_max: None,
        })
        .is_err(),
        "an approval is never applied after the stop"
    );
    assert!(
        r.exec(WriteCommand::ApplyAnswer {
            item_id: question.clone(),
            words: None,
        })
        .is_err(),
        "an answer is never applied after the stop"
    );
    assert_eq!((r.state(&gated), r.state(&asking)), before);
    let o = r.reader().overflow_for_item(&question).unwrap().unwrap();
    assert!(o.applied_at.is_none());
    let inputs = r.reader().step_inputs(&work).unwrap();
    assert!(
        inputs.iter().all(|i| i.kind != "question_answer"),
        "{inputs:#?}"
    );
}

/// S17 (plan decision 2: "No other item of the run is touched"): the stop closes only
/// the waited-on item: a Draft, an earlier Review resolved and applied, and
/// another run's Failure stay byte-for-byte as they were.
#[test]
fn stop_run_touches_no_other_item_of_the_run() {
    let r = rig();
    let run = r.run_of("wf", &["write", "approve", "work"]);
    // A document step's Draft.
    let write = r.step(&run, "write");
    r.start(&write.id, Some("summary-note"));
    let call = r.reserve(&write.id);
    let draft = new_id();
    r.exec(WriteCommand::SettleAndFinishDocumentStep {
        call_id: call,
        usage: None,
        step_run_id: write.id.clone(),
        output: "# Summary\n\nThree entries were recorded.\n".into(),
        version_id: new_id(),
        document_id: "summary-note".into(),
        expected_version: 1,
        item: NewInboxItem {
            id: draft.clone(),
            kind: InboxKind::Draft,
            payload: Some(write.id.clone()),
            taint: Taint::Clean,
            title: "Draft: summary-note".into(),
            body: "Step `write` wrote a version of summary-note.".into(),
            max_returns: None,
        },
    })
    .unwrap();
    // A gate's Review, approved and applied.
    let gate = r.step(&run, "approve");
    let earlier = r.wait_on_review(&gate.id, Taint::Clean);
    r.store
        .writer()
        .resolve_inbox_item(reviewer(), &earlier, Decision::Approve, None)
        .unwrap();
    r.exec(WriteCommand::ApplyResolution {
        item_id: earlier.clone(),
        past_max: None,
    })
    .unwrap();
    assert_eq!(r.step(&run, "approve").status, "succeeded");
    // The step that waits now.
    let work = r.step(&run, "work");
    r.start(&work.id, None);
    let c = r.in_flight(&work.id);
    r.settle(&c);
    let waited_on = r.wait_on_review(&work.id, Taint::Clean);
    // Another run's Failure.
    let (other, other_step) = r.attempt_of("other", &["a"]);
    let failure = new_id();
    r.exec(WriteCommand::FailWithItem {
        step_run_id: other_step,
        settle: None,
        output: None,
        item: NewInboxItem {
            id: failure.clone(),
            kind: InboxKind::Failure,
            payload: None,
            taint: Taint::Clean,
            title: "Step a failed".into(),
            body: "The model call failed.".into(),
            max_returns: None,
        },
    })
    .unwrap();
    let untouched = [draft.clone(), earlier.clone(), failure.clone()];
    let before: Vec<InboxItemRow> = untouched.iter().map(|i| r.item(i)).collect();
    let other_before = r.state(&other);
    let audit_before = r.audit().len();

    r.stop(&run, None).unwrap();

    let after: Vec<InboxItemRow> = untouched.iter().map(|i| r.item(i)).collect();
    assert_eq!(after, before, "no other item is touched");
    assert!(after.iter().all(|i| i.closed.is_none()));
    assert_eq!(r.item(&waited_on).closed.as_deref(), Some("run_cancelled"));
    // The other run's rows are unchanged; the store's audit count (part of
    // `State`) grows with this run's stop, so it is checked apart below
    // (manager-approved fix, 2026-12-02).
    let other_after = r.state(&other);
    assert_eq!(
        State {
            audit: other_before.audit,
            ..other_after
        },
        other_before
    );
    // The audit grew by exactly the stop's entries, each about this run,
    // its steps or the item it closed; none names the other run.
    let audit = r.audit();
    let added = &audit[audit_before..];
    let this_steps: Vec<String> = r
        .reader()
        .steps(&run)
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    let mut actions: Vec<&str> = added
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    actions.sort_unstable();
    assert_eq!(
        actions,
        vec!["inbox.closed", "run.cancelled", "step.finished"],
        "{added:#?}"
    );
    for e in added {
        let target = e["target"].as_str().unwrap();
        assert!(
            target == run || target == waited_on || this_steps.iter().any(|s| s == target),
            "{e}"
        );
        assert_ne!(target, other, "{e}");
    }
    assert_eq!(r.entries("inbox.closed").len(), 1);
    assert_eq!(r.step(&run, "write").status, "succeeded");
    assert_eq!(r.step(&run, "approve").status, "succeeded");
    assert_eq!(r.step(&run, "work").status, "cancelled");
}

// ------------------------------------------------------------ migration 0019

fn layout(root: &Path) -> RuntimeLayout {
    RuntimeLayout::at(root.join("rt"))
}

fn user_version(conn: &Connection) -> i64 {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap()
}

/// A schema-18 database in the project's runtime folder, made by hand.
fn database_at_18(root: &Path) -> PathBuf {
    let rt = layout(root).dir().to_path_buf();
    std::fs::create_dir(&rt).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = layout(root).state_db();
    am_store::testing::database_at_version(&path, BEFORE_STOP).unwrap();
    path
}

/// Rows as 3.10's writers left them at version 18: `r1` running with `s1`
/// running and its open call `c1` reserved at [`RESERVED_USD`] (no `sent`
/// column yet); `r2` waiting at gate `g2` on the open Review `i2`; `r3`
/// succeeded with a settled call.
fn rows_at_18(path: &Path) {
    let ledger = "id, model_call_id, run_id, kind, reserved_micro_usd, state, rate_snapshot, created_at, currency, reserved_micro_company, input_micro_usd_per_mtok, output_micro_usd_per_mtok, company_micro_per_usd, prices_updated, counted_input_tokens, max_output_tokens, local, week, team";
    let call = "id, step_run_id, call_seq, status, settled, created_at, purpose, account, model, turn, try_kind";
    let sql = format!(
        r#"
        INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
          VALUES ('r1', 'wf', 'manual', 'running', '2026-12-01T10:00:00.000Z', '2026-12-01T10:00:00.000Z', 'h');
        INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
          VALUES ('r2', 'gated', 'manual', 'running', '2026-12-01T10:00:00.000Z', '2026-12-01T10:00:00.000Z', 'h');
        INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
          VALUES ('r3', 'done', 'manual', 'running', '2026-12-01T09:00:00.000Z', '2026-12-01T09:00:00.000Z', 'h');
        INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
          VALUES ('s1', 'r1', 'a', 0, 1, 'queued', NULL, 0, '2026-12-01T10:00:00.000Z');
        UPDATE step_runs SET status = 'running', started_at = '2026-12-01T10:00:01.000Z',
          updated_at = '2026-12-01T10:00:01.000Z' WHERE id = 's1';
        INSERT INTO model_calls ({call})
          VALUES ('c1', 's1', 1, 'issued', 0, '2026-12-01T10:00:02.000Z', 'turn', 'test-account', 'test-model', 1, 'first');
        INSERT INTO ledger ({ledger})
          VALUES ('l1', 'c1', 'r1', 'model', {RESERVED_USD}, 'reserved', '{snap}', '2026-12-01T10:00:02.000Z',
                  'EUR', 19320, 3000000, 15000000, 920000, '2026-11-20', 2000, 1000, 0, '2026-11-30', 'core');
        INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
          VALUES ('g2', 'r2', 'approve', 0, 1, 'queued', NULL, 0, '2026-12-01T10:00:00.000Z');
        UPDATE step_runs SET status = 'running', started_at = '2026-12-01T10:00:01.000Z',
          updated_at = '2026-12-01T10:00:01.000Z' WHERE id = 'g2';
        UPDATE step_runs SET status = 'waiting_human', updated_at = '2026-12-01T10:00:02.000Z' WHERE id = 'g2';
        INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at, max_returns)
          VALUES ('i2', 'review', 'open', 'r2', 'g2', NULL, 1, 'Review', 'Review the work.', '2026-12-01T10:00:02.000Z', 2);
        INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
          VALUES ('s3', 'r3', 'a', 0, 1, 'queued', NULL, 0, '2026-12-01T09:00:00.000Z');
        UPDATE step_runs SET status = 'running', started_at = '2026-12-01T09:00:01.000Z',
          updated_at = '2026-12-01T09:00:01.000Z' WHERE id = 's3';
        INSERT INTO model_calls ({call})
          VALUES ('c3', 's3', 1, 'issued', 0, '2026-12-01T09:00:02.000Z', 'turn', 'test-account', 'test-model', 1, 'first');
        INSERT INTO ledger ({ledger})
          VALUES ('l3', 'c3', 'r3', 'model', {RESERVED_USD}, 'reserved', '{snap}', '2026-12-01T09:00:02.000Z',
                  'EUR', 19320, 3000000, 15000000, 920000, '2026-11-20', 2000, 1000, 0, '2026-11-30', 'core');
        UPDATE model_calls SET status = 'settled', settled = 1, input_tokens = 1200, output_tokens = 90,
          settled_at = '2026-12-01T09:00:03.000Z' WHERE id = 'c3';
        UPDATE ledger SET state = 'settled', settled_micro_usd = {USAGE_USD}, settled_micro_company = 4554 WHERE id = 'l3';
        UPDATE step_runs SET status = 'succeeded', output = 'done', finished_at = '2026-12-01T09:00:04.000Z',
          updated_at = '2026-12-01T09:00:04.000Z' WHERE id = 's3';
        UPDATE runs SET status = 'succeeded', finished_at = '2026-12-01T09:00:04.000Z',
          updated_at = '2026-12-01T09:00:04.000Z' WHERE id = 'r3';
        "#,
        snap = "a".repeat(64),
    );
    Connection::open(path).unwrap().execute_batch(&sql).unwrap();
}

fn counts(conn: &Connection) -> Vec<i64> {
    [
        "runs",
        "step_runs",
        "model_calls",
        "ledger",
        "inbox_items",
        "audit_log",
    ]
    .iter()
    .map(|t| {
        conn.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
            .unwrap()
    })
    .collect()
}

/// S18 (AD-7, AD-35): a version-18 database migrates to 19 after AD-7's
/// pre-migration copy (owner-only, holding the version-18 rows); every row
/// is kept; old calls have no `sent` mark and old items no close; the old
/// waiting run can then be stopped and its item closed.
#[test]
fn migration_0019_keeps_every_row_and_the_pre_migration_copy() {
    const { assert!(SCHEMA_VERSION >= 19) };
    let dir = tempfile::tempdir().unwrap();
    let path = database_at_18(dir.path());
    rows_at_18(&path);
    let before = counts(&Connection::open(&path).unwrap());

    let (store, report) = am_store::open_runtime(&layout(dir.path()), "test-mac".into()).unwrap();

    let step = report
        .applied
        .iter()
        .find(|m| (m.from, m.to) == (BEFORE_STOP, BEFORE_STOP + 1))
        .unwrap_or_else(|| panic!("18 → 19 is applied: {report:?}"));
    let backup = step.backup.clone().expect("AD-7's pre-migration copy");
    assert!(backup.is_file(), "{}", backup.display());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{}", backup.display());
    }
    let copy = Connection::open(&backup).unwrap();
    assert_eq!(user_version(&copy), BEFORE_STOP);
    assert_eq!(counts(&copy), before, "the copy holds the version-18 rows");
    drop(copy);

    let conn = Connection::open(&path).unwrap();
    assert_eq!(user_version(&conn), SCHEMA_VERSION);
    let after = counts(&conn);
    assert_eq!(after[..5], before[..5], "every row is kept");
    drop(conn);

    let reader = store.reader().unwrap();
    for run in ["r1", "r3"] {
        for c in reader.calls_for_run(run).unwrap() {
            assert_eq!(c.sent, None, "{}: no mark before 0019", c.id);
        }
    }
    let c3 = reader.calls_for_run("r3").unwrap().remove(0);
    assert_eq!(c3.status, "settled");
    let item = reader.inbox_item("i2").unwrap().unwrap();
    assert_eq!(item.closed, None);
    assert_eq!(item.closed_at, None);
    assert_eq!(item.closed_by, None);
    assert_eq!(item.status, "open");
    assert_eq!(item.taint, Taint::Tainted);
    assert_eq!(reader.run("r3").unwrap().unwrap().status, "succeeded");

    store
        .writer()
        .exec(
            owner(),
            WriteCommand::StopRun {
                run_id: "r2".into(),
                calls: vec![],
                by: StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap();
    let reader = store.reader().unwrap();
    assert_eq!(reader.run("r2").unwrap().unwrap().status, "cancelled");
    let item = reader.inbox_item("i2").unwrap().unwrap();
    assert_eq!(item.closed.as_deref(), Some("run_cancelled"));
    assert_eq!(item.title, "Review");
    assert_eq!(item.taint, Taint::Tainted);
}

// ------------------------------------------------------------ review round 2

/// Review round 2, N1: the stop request's nonce is recorded in the
/// `run.cancelled` audit entry (so a forged stop can be told from the
/// owner's, whose `agentic stop` printed the same nonce); a stop with no
/// request records none.
#[test]
fn stop_run_records_the_stop_requests_nonce() {
    let r = rig();
    let (run, step) = r.attempt();
    let call = r.in_flight(&step);
    r.exec_as(
        owner(),
        WriteCommand::StopRun {
            run_id: run.clone(),
            calls: stop_call(&call, None, false).into_iter().collect(),
            by: StopBy::AgenticStop,
            nonce: Some("0f1e2d3c-nonce".into()),
        },
    )
    .unwrap();
    let (other, _) = r.attempt_of("other", &["a"]);
    r.stop(&other, None).unwrap();

    let cancelled = r.entries("run.cancelled");
    assert_eq!(cancelled.len(), 2);
    let of = |id: &str| {
        cancelled
            .iter()
            .find(|e| e["target"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(of(&run)["args"]["nonce"], "0f1e2d3c-nonce");
    assert!(of(&other)["args"]["nonce"].is_null(), "{}", of(&other));
}
