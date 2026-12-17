//! Epic 3 story 13, the store slice (the story plan of ticket 3.13,
//! Code Map and Design Notes; AD-8, AD-24): migration 0024
//! (`0024_offered_tools.sql`, additive). The names of the tools ToolGate
//! offered an attempt are journaled once per attempt, on their own command,
//! so the run's journal shows what the model was offered (golden and
//! golden-local offer only `table_write` and `write_document`).
//!
//! The API pinned here (the plan's "API the tests fix"):
//!
//! ```text
//! WriteCommand::RecordOfferedTools { step_run_id: String, tools: Vec<String> }
//!     // append-only `attempt_tools`, insert-or-ignore
//! Reader::offered_tools(step_run_id: &str) -> Result<Vec<String>, StoreError>
//!     // name order; empty when none
//! SCHEMA_VERSION == 24
//! ```
//!
//! Written before the migration exists (tests first, 2026-12-04).
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::{Actor, Taint};
use am_store::{AttemptWrites, Reader, SCHEMA_VERSION, Store, StoreError, WriteCommand};
use rusqlite::Connection;
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";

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

impl Rig {
    fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    /// A running run of one step `a`, its attempt started: the step run id.
    fn attempt(&self) -> String {
        let run = Uuid::now_v7().to_string();
        self.exec(WriteCommand::CreateRun {
            run_id: run.clone(),
            // One workflow per run: a workflow has one active run (AD-19).
            workflow: format!("work-{run}"),
            origin: "manual".into(),
            steps: vec!["a".into()],
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        })
        .unwrap();
        let step = self.reader().steps(&run).unwrap().remove(0).id;
        self.exec(WriteCommand::StartAttempt {
            step_run_id: step.clone(),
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
        .unwrap();
        step
    }

    fn record(&self, step: &str, tools: &[&str]) -> Result<(), StoreError> {
        self.exec(WriteCommand::RecordOfferedTools {
            step_run_id: step.to_string(),
            tools: tools.iter().map(|t| t.to_string()).collect(),
        })
    }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// The schema is version 25 (migration 0024 is the offered tools; story 2.7
/// adds 0025, the capability probes; story 2.9 adds 0026, the file probes).
#[test]
fn schema_is_version_25() {
    // Story 4.22 adds 0027 (what a review is shown).
    // Story 4.28 adds 0030 (untrusted words); story 4.1 adds 0031 (schedules).
    // Story 4.18b adds 0050 (approved destinations); story 4.11b adds 0051
    // (import Proposals).
    assert_eq!(SCHEMA_VERSION, 52);
    let r = rig();
    assert_eq!(r.reader().schema_version().unwrap(), 52);
}

/// An attempt's offered tools read back in name order, whatever order they
/// were offered in.
#[test]
fn the_offered_tools_read_back_in_name_order() {
    let r = rig();
    let step = r.attempt();

    r.record(&step, &["write_document", "table_write"]).unwrap();

    assert_eq!(
        r.reader().offered_tools(&step).unwrap(),
        names(&["table_write", "write_document"])
    );
}

/// An attempt that was offered nothing, or never recorded, reads empty.
#[test]
fn none_recorded_reads_empty() {
    let r = rig();
    let step = r.attempt();
    assert!(r.reader().offered_tools(&step).unwrap().is_empty());

    r.record(&step, &[]).unwrap();
    assert!(r.reader().offered_tools(&step).unwrap().is_empty());
    assert!(
        r.reader()
            .offered_tools("0190f0f0-0000-7000-8000-000000000000")
            .unwrap()
            .is_empty(),
        "an unknown attempt reads empty"
    );
}

/// Insert-or-ignore: the same offer recorded again (a resumed attempt's
/// second turn, say) is no error and adds no duplicate; a later turn's new
/// name is added beside the first ones.
#[test]
fn recording_again_is_insert_or_ignore() {
    let r = rig();
    let step = r.attempt();

    r.record(&step, &["table_write", "write_document"]).unwrap();
    r.record(&step, &["table_write", "write_document"]).unwrap();
    r.record(&step, &["write_document"]).unwrap();

    assert_eq!(
        r.reader().offered_tools(&step).unwrap(),
        names(&["table_write", "write_document"])
    );
}

/// Each attempt has its own offer: two attempts never share rows.
#[test]
fn each_attempt_has_its_own_offer() {
    let r = rig();
    let one = r.attempt();
    let two = r.attempt();

    r.record(&one, &["table_write"]).unwrap();
    r.record(&two, &["write_document"]).unwrap();

    assert_eq!(
        r.reader().offered_tools(&one).unwrap(),
        names(&["table_write"])
    );
    assert_eq!(
        r.reader().offered_tools(&two).unwrap(),
        names(&["write_document"])
    );
}

/// `attempt_tools` is append-only: a raw update or delete is refused by the
/// database itself, so the journal of what was offered never changes.
#[test]
fn attempt_tools_is_append_only() {
    let r = rig();
    let step = r.attempt();
    r.record(&step, &["table_write"]).unwrap();

    let conn = Connection::open(&r.db).unwrap();
    let held: i64 = conn
        .query_row("SELECT COUNT(*) FROM attempt_tools", [], |row| row.get(0))
        .unwrap();
    assert_eq!(held, 1, "one row for the one name offered");
    let update = conn.execute("UPDATE attempt_tools SET rowid = rowid", []);
    assert!(update.is_err(), "an update of attempt_tools is refused");
    let delete = conn.execute("DELETE FROM attempt_tools", []);
    assert!(delete.is_err(), "a delete from attempt_tools is refused");
    drop(conn);

    assert_eq!(
        r.reader().offered_tools(&step).unwrap(),
        names(&["table_write"])
    );
}

/// The offer names an attempt that exists: an unknown step run is refused
/// and writes nothing.
#[test]
fn an_unknown_attempt_is_refused() {
    let r = rig();
    let unknown = Uuid::now_v7().to_string();

    let refused = r.record(&unknown, &["table_write"]);

    assert!(refused.is_err(), "{refused:?}");
    assert!(r.reader().offered_tools(&unknown).unwrap().is_empty());
}
