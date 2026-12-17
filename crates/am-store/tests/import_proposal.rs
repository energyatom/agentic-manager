//! Story 4.11b (AD-15, AD-16, AD-38): the import Proposal is its own
//! record, beside `proposals` (which keeps its run-less refusal). A person
//! records the exact bytes of every file an import read; the reader checks
//! every file's sha256 and the set hash again and refuses a record that
//! does not match; the record is never changed or deleted; its application
//! is recorded once, by a person. Written before the record exists.
//!
//! Pinned here (the part b plan's Code Map):
//!
//! ```text
//! am_store::NewImportProposal { source: String, files: BTreeMap<String, Vec<u8>> }
//! am_store::ImportProposal { id, created_at, actor: Actor, source, files, files_hash,
//!     applied: Option<ImportApplication { applied_at, actor, history_ids, seed_files }> }
//! Writer::propose_import(by: Actor, NewImportProposal) -> Result<String, StoreError>
//! Writer::record_import_applied(by: Actor, id: &str, history_ids: Vec<String>,
//!     seed_files: Vec<String>) -> Result<(), StoreError>
//! Reader::import_proposal(id) -> Result<Option<ImportProposal>, StoreError>
//! Reader::import_proposals() -> Result<Vec<ImportProposal>, StoreError>
//! migrations/0050_import_proposals.sql: import_proposals, import_proposal_files,
//!     import_applications; UPDATE and DELETE refused by triggers
//! audit `import.proposed` (files, hash; never content), `import.applied`
//! ```
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use am_domain::{Actor, HumanActor};
use am_store::{NewImportProposal, Store, hash_files, verify_jsonl};
use rusqlite::{Connection, params};
use serde_json::Value;

/// Text that must never reach the audit log (it stands for file content).
const CANARY: &str = "am-import-canary-41b private instructions";

fn person() -> Actor {
    HumanActor::new("owner", "Owner").into()
}

fn open() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    (dir, store)
}

fn files() -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        (
            "seats/alpha.md".to_string(),
            format!("---\nschema_version: 2\nname: Alpha\n---\n{CANARY}\n").into_bytes(),
        ),
        (
            "runtime-seed/knowledge/team-x/notes.md".to_string(),
            b"Notes.\n".to_vec(),
        ),
    ])
}

fn new() -> NewImportProposal {
    NewImportProposal {
        source: "department.zip".into(),
        files: files(),
    }
}

fn audit(store: &Store) -> Vec<Value> {
    let mut out = Vec::new();
    store
        .reader()
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    verify_jsonl(out.as_slice()).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(
        !text.contains("am-import-canary"),
        "content reached the audit log"
    );
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn actions(store: &Store, action: &str) -> usize {
    audit(store)
        .iter()
        .filter(|e| e["action"] == action)
        .count()
}

fn rows(db: &std::path::Path, table: &str) -> i64 {
    let c = Connection::open(db).unwrap();
    c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_person_records_an_import_and_reads_back_its_exact_bytes() {
    let (_dir, store) = open();
    let id = store.writer().propose_import(person(), new()).unwrap();
    let got = store
        .reader()
        .unwrap()
        .import_proposal(&id)
        .unwrap()
        .expect("recorded");
    assert_eq!(got.id, id);
    assert_eq!(got.files, files());
    assert_eq!(got.files_hash, hash_files(&files()));
    assert_eq!(got.source, "department.zip");
    assert_eq!(got.actor, person());
    assert!(got.applied.is_none());
    let all = store.reader().unwrap().import_proposals().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(actions(&store, "import.proposed"), 1);
}

#[test]
fn anyone_but_a_person_is_refused_and_nothing_is_recorded() {
    let (dir, store) = open();
    for actor in [
        Actor::Import {
            source: "folder".into(),
        },
        Actor::System {
            component: "test".into(),
        },
        Actor::Seat {
            seat: "s".into(),
            run: uuid::Uuid::nil(),
            step: "x".into(),
        },
    ] {
        let err = store.writer().propose_import(actor.clone(), new());
        assert!(err.is_err(), "{actor:?} refused");
    }
    let db = dir.path().join("state.db");
    assert_eq!(rows(&db, "import_proposals"), 0);
    assert_eq!(rows(&db, "import_proposal_files"), 0);
    assert_eq!(actions(&store, "import.proposed"), 0);
}

#[test]
fn a_record_whose_bytes_changed_outside_the_app_is_refused() {
    let (dir, store) = open();
    let id = store.writer().propose_import(person(), new()).unwrap();
    let db = dir.path().join("state.db");
    let c = Connection::open(&db).unwrap();
    // The triggers refuse an UPDATE; a hand edit drops them first.
    c.execute_batch("DROP TRIGGER import_proposal_files_no_update;")
        .unwrap();
    c.execute(
        "UPDATE import_proposal_files SET bytes = ?1 WHERE proposal_id = ?2 AND path = 'seats/alpha.md'",
        params![b"changed".to_vec(), id],
    )
    .unwrap();
    let err = store.reader().unwrap().import_proposal(&id).unwrap_err();
    assert!(err.to_string().contains("does not match"), "{err}");
}

#[test]
fn the_record_is_never_changed_or_deleted() {
    let (dir, store) = open();
    let id = store.writer().propose_import(person(), new()).unwrap();
    let c = Connection::open(dir.path().join("state.db")).unwrap();
    for sql in [
        "UPDATE import_proposals SET source = 'x' WHERE id = ?1",
        "DELETE FROM import_proposals WHERE id = ?1",
        "UPDATE import_proposal_files SET bytes = x'00' WHERE proposal_id = ?1",
        "DELETE FROM import_proposal_files WHERE proposal_id = ?1",
    ] {
        assert!(c.execute(sql, params![id]).is_err(), "{sql} refused");
    }
}

#[test]
fn an_application_is_recorded_once_by_a_person() {
    let (_dir, store) = open();
    let id = store.writer().propose_import(person(), new()).unwrap();
    let sys = Actor::System {
        component: "test".into(),
    };
    assert!(
        store
            .writer()
            .record_import_applied(sys, &id, vec!["h1".into()], Vec::new())
            .is_err()
    );
    store
        .writer()
        .record_import_applied(
            person(),
            &id,
            vec!["h1".into(), "h2".into()],
            vec!["runtime-seed/knowledge/team-x/notes.md".into()],
        )
        .unwrap();
    let got = store
        .reader()
        .unwrap()
        .import_proposal(&id)
        .unwrap()
        .unwrap();
    let applied = got.applied.expect("applied");
    assert_eq!(
        applied.history_ids,
        vec!["h1".to_string(), "h2".to_string()]
    );
    assert_eq!(applied.actor, person());
    assert!(
        store
            .writer()
            .record_import_applied(person(), &id, Vec::new(), Vec::new())
            .is_err(),
        "once"
    );
    assert!(
        store
            .writer()
            .record_import_applied(person(), "no-such-id", Vec::new(), Vec::new())
            .is_err()
    );
    assert_eq!(actions(&store, "import.applied"), 1);
}
