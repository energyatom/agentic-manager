//! Epic org-seats-ui story 7 (R12; AD-9, AD-37): a run's estimate is stored
//! in the transaction that starts the run, once, with no audit entry of its
//! own; the history an estimate is worked out from holds only the workflow's
//! succeeded, real runs. Migration 0056 keeps every run, as a real one.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::money::{CallPrice, Rate};
use am_domain::{Actor, Taint, Usage};
use am_store::{
    AttemptWrites, CallCaps, CallPurpose, Reader, RunEstimate, SCHEMA_VERSION, Store, StoreError,
    WriteCommand, new_id,
};
use rusqlite::Connection;

const WEEK: &str = "2026-12-21";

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

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

fn estimate() -> RunEstimate {
    RunEstimate {
        low_micro: 80_000_000,
        high_micro: 120_000_000,
        currency: "EUR".into(),
        based_on_runs: 4,
        rate_snapshot: "b".repeat(64),
    }
}

fn create(run: &str, workflow: &str) -> WriteCommand {
    WriteCommand::CreateRun {
        run_id: run.into(),
        workflow: workflow.into(),
        origin: "manual".into(),
        steps: vec!["work".into()],
        config_hash: None,
        accounts_sha256: None,
        destinations: vec![],
        branches: vec![],
        hand_offs: vec![],
    }
}

fn estimated(start: WriteCommand, estimate: RunEstimate) -> WriteCommand {
    WriteCommand::StartEstimated {
        start: Box::new(start),
        estimate,
    }
}

impl Rig {
    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    /// A run of `workflow` whose one call used `tokens`, ended `status`.
    fn ran(&self, workflow: &str, tokens: Option<(u64, u64)>, status: &str) -> String {
        let run = new_id();
        self.exec(create(&run, workflow)).unwrap();
        let step = self.reader().steps(&run).unwrap()[0].id.clone();
        self.exec(WriteCommand::StartAttempt {
            step_run_id: step.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "alpha".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        })
        .unwrap();
        // One call dropped before it was sent, released at zero.
        let dropped = self.reserve(&step, 1);
        self.exec(WriteCommand::SettleDroppedCall {
            run_id: run.clone(),
            call: am_store::StopCall {
                call_id: dropped,
                usage: None,
                release: true,
            },
        })
        .unwrap();
        let call = self.reserve(&step, 2);
        self.exec(WriteCommand::SettleCall {
            call_id: call,
            usage: tokens.map(|(input_tokens, output_tokens)| Usage {
                input_tokens,
                output_tokens,
            }),
            left: None,
            reply: None,
        })
        .unwrap();
        self.exec(WriteCommand::FinishStep {
            step_run_id: step,
            status: status.into(),
            output: Some("done".into()),
        })
        .unwrap();
        self.exec(WriteCommand::FinishRun {
            run_id: run.clone(),
            status: status.into(),
        })
        .unwrap();
        run
    }

    fn reserve(&self, step: &str, call_seq: i64) -> String {
        let call = new_id();
        self.exec(WriteCommand::ReserveCall {
            step_run_id: step.into(),
            call_id: call.clone(),
            call_seq,
            price: CallPrice {
                input_micro_usd_per_mtok: 0,
                output_micro_usd_per_mtok: 1_000_000,
                local: false,
            },
            rate: Rate {
                currency: "EUR".into(),
                company_micro_per_usd: Some(1_000_000),
                snapshot: "b".repeat(64),
                prices_updated: None,
            },
            counted_input_tokens: 70,
            max_output_tokens: 512,
            week: WEEK.into(),
            team: "core".into(),
            taint: Taint::Clean,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: "test-account".into(),
            model: "test-model".into(),
            turn: call_seq,
            try_kind: am_store::TryKind::First,
            window: None,
            caps: CallCaps::none("2026-12".into()),
        })
        .unwrap();
        call
    }

    fn actions(&self, target: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .filter(|e| e["target"] == target)
            .map(|e| e["action"].as_str().unwrap().to_string())
            .collect()
    }
}

#[test]
fn a_started_run_holds_its_estimate_and_one_audit_entry() {
    let r = rig();
    let run = new_id();
    r.exec(estimated(create(&run, "wf"), estimate())).unwrap();

    assert_eq!(r.reader().run_estimate(&run).unwrap(), Some(estimate()));
    assert_eq!(r.reader().run(&run).unwrap().unwrap().status, "running");
    assert_eq!(r.actions(&run), ["run.created"]);

    // A run started without one has none.
    let bare = new_id();
    r.exec(create(&bare, "other")).unwrap();
    assert_eq!(r.reader().run_estimate(&bare).unwrap(), None);
}

#[test]
fn a_queued_run_takes_its_estimate_when_it_starts() {
    let r = rig();
    let run = new_id();
    r.exec(WriteCommand::QueueRun {
        run_id: run.clone(),
        workflow: "wf".into(),
        origin: "manual".into(),
    })
    .unwrap();
    assert_eq!(r.reader().run_estimate(&run).unwrap(), None);
    r.exec(estimated(
        WriteCommand::StartQueuedRun {
            run_id: run.clone(),
            steps: vec!["work".into()],
            config_hash: None,
            accounts_sha256: None,
            destinations: vec![],
            hand_offs: vec![],
        },
        estimate(),
    ))
    .unwrap();
    assert_eq!(r.reader().run_estimate(&run).unwrap(), Some(estimate()));
}

/// A refused start leaves no estimate, a refused estimate leaves no run, and
/// only a run's start carries one.
#[test]
fn the_start_and_its_estimate_commit_together_or_not_at_all() {
    let r = rig();
    let first = new_id();
    r.exec(estimated(create(&first, "wf"), estimate())).unwrap();
    assert!(
        r.exec(estimated(create(&first, "wf"), estimate())).is_err(),
        "the same run twice"
    );

    let bad = new_id();
    for wrong in [
        RunEstimate {
            low_micro: -1,
            ..estimate()
        },
        RunEstimate {
            high_micro: 1,
            ..estimate()
        },
    ] {
        assert!(r.exec(estimated(create(&bad, "two"), wrong)).is_err());
        assert!(r.reader().run(&bad).unwrap().is_none(), "no run either");
        assert!(r.actions(&bad).is_empty());
    }

    let finish = WriteCommand::FinishRun {
        run_id: first.clone(),
        status: "succeeded".into(),
    };
    assert!(matches!(
        r.exec(estimated(finish, estimate())),
        Err(StoreError::Invalid(_))
    ));
    assert_eq!(r.reader().run(&first).unwrap().unwrap().status, "running");
}

#[test]
fn a_stored_estimate_never_changes() {
    let r = rig();
    let run = new_id();
    r.exec(estimated(create(&run, "wf"), estimate())).unwrap();
    let c = Connection::open(&r.db).unwrap();
    assert!(
        c.execute("UPDATE run_estimates SET high_micro = 1", [])
            .is_err()
    );
    assert!(c.execute("DELETE FROM run_estimates", []).is_err());
    assert_eq!(r.reader().run_estimate(&run).unwrap(), Some(estimate()));
}

/// Newest first, at most the asked number; a call with no reported usage
/// counts at what it was reserved and settled for, one never sent not at all.
#[test]
fn history_is_the_workflows_own_succeeded_real_runs() {
    let r = rig();
    let one = r.ran("wf", Some((10, 100)), "succeeded");
    r.ran("wf", Some((10, 999)), "failed");
    r.ran("other", Some((10, 999)), "succeeded");
    let dry = r.ran("wf", Some((10, 999)), "succeeded");
    let two = r.ran("wf", None, "succeeded");
    // Nothing writes a dry run yet (epic 10), and a run never changes its
    // mode: the test makes one with the guard off.
    let c = Connection::open(&r.db).unwrap();
    let to_dry = "UPDATE runs SET mode = 'dry_run' WHERE id = ?1";
    assert!(c.execute(to_dry, [&dry]).is_err());
    c.execute("DROP TRIGGER runs_mode_fixed", []).unwrap();
    c.execute(to_dry, [&dry]).unwrap();

    let past = r.reader().past_runs("wf", 10).unwrap();
    let ids: Vec<&str> = past.iter().map(|p| p.run_id.as_str()).collect();
    assert_eq!(ids, [two.as_str(), one.as_str()]);
    assert!(past.iter().all(|p| p.calls.len() == 1), "{past:?}");
    let call = &past[1].calls[0];
    assert_eq!((call.input_tokens, call.output_tokens), (10, 100));
    assert_eq!(call.step_key, "work");
    assert_eq!(call.seat.as_deref(), Some("alpha"));
    assert_eq!(call.branch_key, None);
    let unknown = &past[0].calls[0];
    assert_eq!((unknown.input_tokens, unknown.output_tokens), (70, 512));

    assert_eq!(r.reader().past_runs("wf", 1).unwrap().len(), 1);
}

fn queue(run: &str, workflow: &str) -> WriteCommand {
    WriteCommand::QueueRun {
        run_id: run.into(),
        workflow: workflow.into(),
        origin: "manual".into(),
    }
}

/// The last run is the one that ended last; a queued run cancelled before it
/// started has no result to show.
#[test]
fn the_last_run_is_the_one_that_ended_last_and_had_started() {
    let r = rig();
    assert_eq!(r.reader().last_run("wf").unwrap(), None);
    let done = r.ran("wf", Some((10, 100)), "succeeded");
    let waiting = new_id();
    r.exec(queue(&waiting, "wf")).unwrap();
    r.store
        .writer()
        .exec(
            am_domain::HumanActor::new("owner", "Owner").into(),
            WriteCommand::CancelQueuedRun {
                run_id: waiting.clone(),
            },
        )
        .unwrap();
    assert_eq!(
        r.reader().run(&waiting).unwrap().unwrap().status,
        "cancelled"
    );
    assert_eq!(r.reader().last_run("wf").unwrap().unwrap().run_id, done);

    // Created before `done`, ended after it.
    let c = Connection::open(&r.db).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let early = r.ran("wf", Some((10, 100)), "failed");
    c.execute_batch("DROP TRIGGER IF EXISTS runs_created_at_fixed")
        .unwrap();
    c.execute(
        "UPDATE runs SET created_at = '2020-01-01T00:00:00.000Z' WHERE id = ?1",
        [&early],
    )
    .unwrap();
    assert_eq!(r.reader().last_run("wf").unwrap().unwrap().run_id, early);
}

/// A run that made no call cost nothing, whatever the currency.
#[test]
fn a_run_with_no_call_and_no_estimate_cost_nothing() {
    let r = rig();
    let run = new_id();
    r.exec(create(&run, "wf")).unwrap();
    r.exec(WriteCommand::FinishRun {
        run_id: run.clone(),
        status: "failed".into(),
    })
    .unwrap();
    let last = r.reader().last_run("wf").unwrap().unwrap();
    assert_eq!((last.actual_micro, last.currency), (Some(0), None));
}

/// The key commits with the run it names: no run without its key, no key
/// without its run, and no start but a person's has one.
#[test]
fn a_keyed_start_and_its_key_commit_together_or_not_at_all() {
    let r = rig();
    let person: Actor = am_domain::HumanActor::new("owner", "Owner").into();
    let keyed = |start: WriteCommand, run: &str, workflow: &str| WriteCommand::ClaimRunStartKey {
        start: Box::new(start),
        key: "key-one".into(),
        workflow: workflow.into(),
        run_id: run.into(),
        from_app: true,
    };
    let exec = |by: &Actor, cmd| r.store.writer().exec(by.clone(), cmd);

    let bad = new_id();
    let wrong = keyed(create(&bad, "wf"), &bad, "other");
    assert!(
        exec(&person, wrong).is_err(),
        "the key names another workflow"
    );
    assert!(exec(&engine(), keyed(create(&bad, "wf"), &bad, "wf")).is_err());
    assert!(r.reader().run(&bad).unwrap().is_none());
    assert_eq!(r.reader().run_start_key("key-one").unwrap(), None);
    assert!(r.actions(&bad).is_empty());

    let run = new_id();
    let start = estimated(create(&run, "wf"), estimate());
    exec(&person, keyed(start, &run, "wf")).unwrap();
    assert_eq!(
        r.reader().run_start_key("key-one").unwrap(),
        Some((run.clone(), "wf".to_string()))
    );
    assert_eq!(r.reader().run_estimate(&run).unwrap(), Some(estimate()));
    assert_eq!(
        r.actions(&run),
        ["run.created", "run.start_key", "run.started_from_app"]
    );

    // The key again: no second run, running or queued.
    let twice = new_id();
    assert!(exec(&person, keyed(queue(&twice, "wf"), &twice, "wf")).is_err());
    assert!(r.reader().run(&twice).unwrap().is_none());
    // Only a run's start takes one.
    let finish = WriteCommand::FinishRun {
        run_id: run.clone(),
        status: "succeeded".into(),
    };
    assert!(exec(&person, keyed(finish, &run, "wf")).is_err());
    assert_eq!(r.reader().run(&run).unwrap().unwrap().status, "running");
}

#[test]
fn migration_0056_keeps_every_run_as_a_real_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    am_store::testing::database_at_version(&path, 55).unwrap();
    {
        let c = Connection::open(&path).unwrap();
        c.execute(
            "INSERT INTO runs (id, workflow, origin, status, created_at, updated_at)
             VALUES ('old', 'wf', 'manual', 'succeeded', '2026-12-01T00:00:00.000Z', '2026-12-01T00:00:00.000Z')",
            [],
        )
        .unwrap();
    }
    drop(Store::open(&path).expect("migrates"));
    assert_eq!(SCHEMA_VERSION, 56);
    let c = Connection::open(&path).unwrap();
    let mode: String = c
        .query_row("SELECT mode FROM runs WHERE id = 'old'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "real");
    assert!(c.execute("UPDATE runs SET mode = 'maybe'", []).is_err());
    assert_eq!(
        Reader::open(&path).unwrap().run_estimate("old").unwrap(),
        None
    );
}
