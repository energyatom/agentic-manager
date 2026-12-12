//! Story 3.18, "Writer commands that change nothing say so" (AD-25; owner
//! answers 2026-12-01): a command that changes no row commits one entry
//! with outcome `no change` whose args name only what is true; a call, step,
//! run or trigger that does not exist is refused in words, with nothing
//! written. One test per row of the plan's I/O matrix, plus the owner's
//! repeat test (MarkLost run again leaves the ledger total unchanged).
//! Written before the code (tester, 2026-12-01).
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::money::{CallPrice, Rate};
use am_domain::{Actor, Taint, Usage};
use am_store::{
    AttemptWrites, CallPurpose, Left, LeftReason, Store, StoreError, WriteCommand, new_id,
};
use rusqlite::types::Value as Cell;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
const SNAPSHOT: &str = "3f9c0a1b2c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7";

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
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

/// Every table whose rows a no-change command must leave as they were.
const TABLES: &[&str] = &[
    "runs",
    "step_runs",
    "model_calls",
    "ledger",
    "fires",
    "triggers",
];

impl Rig {
    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    fn reader(&self) -> am_store::Reader {
        self.store.reader().unwrap()
    }

    /// A run of one step `draft`: (run id, step row id).
    fn run(&self) -> (String, String) {
        let id = Uuid::now_v7().to_string();
        self.exec(WriteCommand::CreateRun {
            run_id: id.clone(),
            workflow: format!("wf-{id}"),
            origin: "manual".into(),
            steps: vec!["draft".into()],
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        })
        .unwrap();
        let step = self.reader().steps(&id).unwrap().remove(0).id;
        (id, step)
    }

    /// A run with its step started through the attempt path.
    fn started(&self) -> (String, String) {
        let (run, step) = self.run();
        self.exec(WriteCommand::StartAttempt {
            step_run_id: step.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-writer".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        })
        .unwrap();
        (run, step)
    }

    fn reserve(&self, step: &str) -> String {
        let call = new_id();
        self.exec(WriteCommand::ReserveCall {
            step_run_id: step.into(),
            call_id: call.clone(),
            call_seq: 1,
            price: CallPrice {
                input_micro_usd_per_mtok: 3_000_000,
                output_micro_usd_per_mtok: 15_000_000,
                local: false,
            },
            rate: Rate {
                currency: "EUR".into(),
                company_micro_per_usd: Some(920_000),
                snapshot: SNAPSHOT.into(),
                prices_updated: Some("2026-11-01".into()),
            },
            counted_input_tokens: 1_000,
            max_output_tokens: 4_096,
            week: "2026-11-23".into(),
            team: "core".into(),
            taint: Taint::Clean,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: "test-account".into(),
            model: "test-model".into(),
            turn: 1,
            try_kind: am_store::TryKind::First,
            window: None,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        })
        .unwrap();
        call
    }

    fn settle(&self, call: &str) {
        self.exec(WriteCommand::SettleCall {
            call_id: call.into(),
            usage: Some(Usage {
                input_tokens: 1_200,
                output_tokens: 90,
            }),
            left: None,
            reply: None,
        })
        .unwrap();
    }

    fn mark_lost(&self, call: &str) -> Result<(), StoreError> {
        self.exec(WriteCommand::MarkLost {
            call_id: call.into(),
            left: None,
        })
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

    /// Audit entries of `action` naming `target`.
    fn entries(&self, action: &str, target: &str) -> Vec<Value> {
        self.audit()
            .into_iter()
            .filter(|e| e["action"] == action && e["target"] == target)
            .collect()
    }

    /// Every row of the tables above, raw, and the audit length.
    fn snapshot(&self) -> (Vec<Vec<Vec<Cell>>>, usize) {
        let c = Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let tables = TABLES
            .iter()
            .map(|t| {
                let mut st = c
                    .prepare(&format!("SELECT * FROM \"{t}\" ORDER BY rowid"))
                    .unwrap();
                let n = st.column_count();
                st.query_map([], |r| {
                    (0..n)
                        .map(|i| r.get::<_, Cell>(i))
                        .collect::<rusqlite::Result<Vec<Cell>>>()
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
            })
            .collect();
        (tables, self.audit().len())
    }

    /// (reserved, settled, left) micro-USD sums for one run, and the same
    /// for the whole company scope.
    fn totals(&self, run: &str) -> ([i64; 3], [i64; 3]) {
        let sums = |rows: &[am_store::LedgerRow]| {
            let reserved: i64 = rows.iter().map(|l| l.reserved_micro_usd).sum();
            let settled: i64 = rows.iter().filter_map(|l| l.settled_micro_usd).sum();
            let left: i64 = rows
                .iter()
                .filter(|l| l.settled_micro_usd.is_none())
                .map(|l| l.reserved_micro_usd)
                .sum();
            [reserved, settled, left]
        };
        let run_rows = self.reader().ledger_for_run(run).unwrap();
        let all: Vec<_> = self
            .reader()
            .runs()
            .unwrap()
            .iter()
            .flat_map(|r| self.reader().ledger_for_run(&r.id).unwrap())
            .collect();
        (sums(&run_rows), sums(&all))
    }

    fn chain_ok(&self) {
        assert_eq!(self.reader().verify_audit_chain().unwrap(), None);
    }
}

/// The error text of a refusal: starts `refused:`, names `id`, ends
/// `nothing was written`.
fn assert_refused(r: Result<(), StoreError>, id: &str) {
    let text = r.expect_err("refused").to_string();
    assert!(text.contains("refused:"), "{text}");
    assert!(text.contains(id), "names the id: {text}");
    assert!(
        text.trim_end()
            .trim_end_matches('.')
            .ends_with("nothing was written"),
        "{text}"
    );
}

// ----------------------------------------------------------------- MarkLost

/// Matrix: MarkLost on an open call settles at the reservation, as today.
#[test]
fn mark_lost_on_an_open_call_settles_at_the_reservation() {
    let r = rig();
    let (run, step) = r.started();
    let call = r.reserve(&step);

    r.mark_lost(&call).unwrap();

    let e = r.entries("model_call.lost", &call);
    assert_eq!(e.len(), 1, "{e:#?}");
    assert_eq!(e[0]["outcome"], "ok");
    assert_eq!(
        e[0]["args"],
        json!({"currency": "EUR", "settled_micro_company": 59_285, "settled_micro_usd": 64_440})
    );
    let l = &r.reader().ledger_for_run(&run).unwrap()[0];
    assert_eq!(l.settled_micro_usd, Some(64_440));
    r.chain_ok();
}

/// Matrix: MarkLost on a settled call is `no change`.
#[test]
fn mark_lost_on_a_settled_call_says_no_change() {
    let r = rig();
    let (run, step) = r.started();
    let call = r.reserve(&step);
    r.settle(&call);
    let before = r.snapshot();
    let ledger = r.reader().ledger_for_run(&run).unwrap();
    assert_eq!(ledger[0].settled_micro_usd, Some(4_950));

    r.mark_lost(&call).unwrap();

    let after = r.snapshot();
    assert_eq!(after.0, before.0, "no row changed");
    assert_eq!(after.1, before.1 + 1, "one entry");
    assert_eq!(r.reader().ledger_for_run(&run).unwrap(), ledger);
    let e = r.entries("model_call.lost", &call);
    assert_eq!(e.len(), 1, "{e:#?}");
    assert_eq!(e[0]["outcome"], "no change");
    assert_eq!(e[0]["args"], json!({"was": "settled"}));
    r.chain_ok();
}

/// Matrix: MarkLost on a lost call (twice) is `no change`, `left` ignored.
#[test]
fn mark_lost_on_a_lost_call_twice_says_no_change_and_ignores_left() {
    let r = rig();
    let (_run, step) = r.started();
    let call = r.reserve(&step);
    r.mark_lost(&call).unwrap();
    let before = r.snapshot();

    for _ in 0..2 {
        r.exec(WriteCommand::MarkLost {
            call_id: call.clone(),
            left: Some(Left {
                reason: LeftReason::Timeout,
                words: "the limit passed".into(),
            }),
        })
        .unwrap();
    }

    let after = r.snapshot();
    assert_eq!(after.0, before.0, "no row changed, left_reason included");
    assert_eq!(after.1, before.1 + 2);
    let e = r.entries("model_call.lost", &call);
    assert_eq!(e.len(), 3, "the first, then two repeats: {e:#?}");
    assert_eq!(e[0]["outcome"], "ok");
    for repeat in &e[1..] {
        assert_eq!(repeat["outcome"], "no change");
        assert_eq!(repeat["args"], json!({"was": "lost"}));
    }
    r.chain_ok();
}

/// Matrix: MarkLost on an unknown id is refused in words, no entry.
#[test]
fn mark_lost_on_an_unknown_call_is_refused() {
    let r = rig();
    let (_run, step) = r.started();
    let _ = r.reserve(&step);
    let before = r.snapshot();

    let res = r.mark_lost("call-no-such");

    assert_refused(res, "call-no-such");
    assert_eq!(r.snapshot(), before);
    assert!(r.entries("model_call.lost", "call-no-such").is_empty());
    r.chain_ok();
}

/// Owner, 2026-12-01: repeating MarkLost, on a settled call and on a lost
/// one, leaves the ledger total unchanged after every repeat, and the call
/// row too.
#[test]
fn repeating_mark_lost_leaves_the_ledger_total_unchanged() {
    let r = rig();
    let (run, step) = r.started();
    let settled = r.reserve(&step);
    r.settle(&settled);
    let lost = new_id();
    // A second call on the same attempt, marked lost once.
    r.exec(WriteCommand::ReserveCall {
        step_run_id: step.clone(),
        call_id: lost.clone(),
        call_seq: 2,
        price: CallPrice {
            input_micro_usd_per_mtok: 3_000_000,
            output_micro_usd_per_mtok: 15_000_000,
            local: false,
        },
        rate: Rate {
            currency: "EUR".into(),
            company_micro_per_usd: Some(920_000),
            snapshot: SNAPSHOT.into(),
            prices_updated: Some("2026-11-01".into()),
        },
        counted_input_tokens: 1_000,
        max_output_tokens: 4_096,
        week: "2026-11-23".into(),
        team: "core".into(),
        taint: Taint::Clean,
        purpose: CallPurpose::Turn,
        prompt: vec![],
        account: "test-account".into(),
        model: "test-model".into(),
        turn: 2,
        try_kind: am_store::TryKind::First,
        window: None,
        caps: am_store::CallCaps::none("2026-11".to_string()),
    })
    .unwrap();
    r.mark_lost(&lost).unwrap();
    // Another run, so the company scope is wider than the run's.
    let (_other_run, other_step) = r.started();
    let other = r.reserve(&other_step);

    let totals = r.totals(&run);
    let calls = r.reader().calls_for_run(&run).unwrap();
    let ledger = r.reader().ledger_for_run(&run).unwrap();
    assert_eq!(totals.0[0], 64_440 * 2, "both calls reserved 64,440");
    assert_eq!(
        totals.1[2], 64_440,
        "only the other run's call is still open"
    );
    for call in [&settled, &lost, &settled, &lost, &settled, &lost] {
        r.mark_lost(call).unwrap();
        assert_eq!(
            r.totals(&run),
            totals,
            "ledger totals after repeat on {call}"
        );
        assert_eq!(r.reader().calls_for_run(&run).unwrap(), calls);
        assert_eq!(r.reader().ledger_for_run(&run).unwrap(), ledger);
    }
    // The other run's open reservation is untouched by all of it.
    assert_eq!(r.entries("model_call.lost", &other).len(), 0);
    r.chain_ok();
}

// ---------------------------------------------------------------- StartStep

/// Matrix: StartStep on a known queued step starts and audits `ok`.
#[test]
fn start_step_on_a_queued_step_starts_it() {
    let r = rig();
    let (_run, step) = r.run();

    r.exec(WriteCommand::StartStep {
        step_run_id: step.clone(),
    })
    .unwrap();

    let e = r.entries("step.started", &step);
    assert_eq!(e.len(), 1, "{e:#?}");
    assert_eq!(e[0]["outcome"], "ok");
    let row = r.reader().steps(&_run).unwrap().remove(0);
    assert_eq!(row.status, "running");
    r.chain_ok();
}

/// Matrix: StartStep on an unknown id is refused, no entry, no row.
#[test]
fn start_step_on_an_unknown_step_is_refused() {
    let r = rig();
    let _ = r.run();
    let before = r.snapshot();

    let res = r.exec(WriteCommand::StartStep {
        step_run_id: "step-no-such".into(),
    });

    assert_refused(res, "step-no-such");
    assert_eq!(r.snapshot(), before);
    assert!(r.entries("step.started", "step-no-such").is_empty());
    r.chain_ok();
}

// ---------------------------------------------------------------- FinishRun

/// Matrix: FinishRun on a running run finishes it, `ok`.
#[test]
fn finish_run_on_a_running_run_finishes_it() {
    let r = rig();
    let (run, _step) = r.run();

    r.exec(WriteCommand::FinishRun {
        run_id: run.clone(),
        status: "succeeded".into(),
    })
    .unwrap();

    let row = r.reader().run(&run).unwrap().unwrap();
    assert_eq!(row.status, "succeeded");
    assert!(row.finished_at.is_some());
    let e = r.entries("run.finished", &run);
    assert_eq!(e.len(), 1, "{e:#?}");
    assert_eq!(e[0]["outcome"], "ok");
    assert_eq!(e[0]["args"], json!({"status": "succeeded"}));
    r.chain_ok();
}

/// Matrix: the same status again is `no change`; `finished_at` and
/// `updated_at` as before.
#[test]
fn finish_run_with_the_same_status_again_says_no_change() {
    let r = rig();
    let (run, _step) = r.run();
    let finish = || WriteCommand::FinishRun {
        run_id: run.clone(),
        status: "succeeded".into(),
    };
    r.exec(finish()).unwrap();
    let before = r.snapshot();
    let row = r.reader().run(&run).unwrap().unwrap();
    // Let the clock move, so a rewrite would show.
    std::thread::sleep(std::time::Duration::from_millis(5));

    r.exec(finish()).unwrap();

    let after = r.snapshot();
    assert_eq!(after.0, before.0, "runs row byte for byte as before");
    assert_eq!(after.1, before.1 + 1);
    assert_eq!(r.reader().run(&run).unwrap().unwrap(), row);
    let e = r.entries("run.finished", &run);
    assert_eq!(e.len(), 2, "{e:#?}");
    assert_eq!(e[1]["outcome"], "no change");
    assert_eq!(
        e[1]["args"],
        json!({"status": "succeeded", "was": "succeeded"})
    );
    r.chain_ok();
}

/// Matrix: another status on a finished run is refused; the run stays.
#[test]
fn finish_run_with_another_status_is_refused() {
    let r = rig();
    let (run, _step) = r.run();
    r.exec(WriteCommand::FinishRun {
        run_id: run.clone(),
        status: "succeeded".into(),
    })
    .unwrap();
    let before = r.snapshot();

    let res = r.exec(WriteCommand::FinishRun {
        run_id: run.clone(),
        status: "failed".into(),
    });

    assert_refused(res, &run);
    assert_eq!(r.snapshot(), before);
    assert_eq!(r.reader().run(&run).unwrap().unwrap().status, "succeeded");
    assert_eq!(r.entries("run.finished", &run).len(), 1);
    r.chain_ok();
}

/// Matrix: FinishRun on an unknown run is refused, no entry.
#[test]
fn finish_run_on_an_unknown_run_is_refused() {
    let r = rig();
    let _ = r.run();
    let before = r.snapshot();

    let res = r.exec(WriteCommand::FinishRun {
        run_id: "run-no-such".into(),
        status: "succeeded".into(),
    });

    assert_refused(res, "run-no-such");
    assert_eq!(r.snapshot(), before);
    assert!(r.entries("run.finished", "run-no-such").is_empty());
    r.chain_ok();
}

// --------------------------------------------------------------- RecordFire

/// Matrix: RecordFire on an unknown trigger is refused in words (no raw
/// foreign-key text), no entry, no fires row.
#[test]
fn record_fire_on_an_unknown_trigger_is_refused() {
    let r = rig();
    let before = r.snapshot();

    let res = r.exec(WriteCommand::RecordFire {
        trigger_id: "trigger-no-such".into(),
        scheduled_for: "2026-11-21T09:00:00.000Z".into(),
        kind: "on_time".into(),
        next_fire: "2026-11-22T09:00:00.000Z".into(),
    });

    let text = res.as_ref().expect_err("refused").to_string();
    assert!(!text.to_lowercase().contains("foreign key"), "{text}");
    assert_refused(res, "trigger-no-such");
    assert_eq!(r.snapshot(), before);
    assert!(r.entries("trigger.fired", "trigger-no-such").is_empty());
    r.chain_ok();
}
