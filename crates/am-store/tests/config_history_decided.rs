//! Story 5.19 (AD-32): an intent a person decided carries its audit entries
//! in the transaction that commits it, so they stand before the file is
//! written, and they are not written again when it completes. Written
//! before any of it exists.
#![forbid(unsafe_code)]

use am_domain::{Actor, AuditNote, ConfigHistory, HistoryKind, NewIntent};
use am_store::{Store, StoreConfigHistory, verify_jsonl};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn runtime() -> Actor {
    Actor::System {
        component: "runtime".into(),
    }
}

fn intent() -> NewIntent {
    let (before, after) = (b"name: A\n".to_vec(), b"name: B\n".to_vec());
    let sha = |b: &[u8]| hex::encode(Sha256::digest(b));
    NewIntent {
        file: "company.yaml".into(),
        kind: HistoryKind::Edit,
        ref_entry: None,
        before_sha256: sha(&before),
        after_sha256: sha(&after),
        diff: "-name: A\n+name: B\n".into(),
        before,
        after,
        audit: Vec::new(),
        tracked_before_sha256: None,
    }
}

fn note(action: &str) -> AuditNote {
    AuditNote {
        action: action.into(),
        target: "example".into(),
        args: [("reason".to_string(), "copy".to_string())].into(),
    }
}

fn open() -> (tempfile::TempDir, Store, StoreConfigHistory) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let history = StoreConfigHistory::new(&store).unwrap();
    (dir, store, history)
}

fn audit(store: &Store) -> Vec<Value> {
    let mut out = Vec::new();
    store
        .reader()
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    verify_jsonl(out.as_slice()).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|e| e["action"] != "store.migrated")
        .collect()
}

fn actions(store: &Store) -> Vec<String> {
    audit(store)
        .iter()
        .map(|e| e["action"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn the_decision_is_audited_with_the_intent_and_once() {
    let (_dir, store, history) = open();
    let notes = vec![note("project.treated_as_new"), note("project.taken_over")];
    let id = history
        .begin_decided_intent(owner(), intent(), notes)
        .unwrap();
    let opened = [
        "config.intent_opened",
        "project.treated_as_new",
        "project.taken_over",
    ];
    assert_eq!(actions(&store), opened);
    let entry = &audit(&store)[1];
    assert_eq!(entry["actor"]["person"], "owner");
    assert_eq!(entry["target"], "example");
    assert_eq!(entry["args"]["reason"], "copy");
    let done = history.commit_entry(owner(), id.clone()).unwrap();
    assert_eq!(done.id, id);
    assert_eq!(actions(&store)[..3], opened);
    assert_eq!(actions(&store)[3..], ["config.edited"]);
}

#[test]
fn a_dropped_or_reconciled_intent_does_not_audit_it_again() {
    let (_dir, store, history) = open();
    let begin = || {
        history
            .begin_decided_intent(owner(), intent(), vec![note("project.id_kept")])
            .unwrap()
    };
    history.drop_intent(runtime(), begin()).unwrap();
    history.reconcile_intent(runtime(), begin()).unwrap();
    let kept = actions(&store)
        .iter()
        .filter(|a| *a == "project.id_kept")
        .count();
    assert_eq!(kept, 2, "one for each decision");
}

#[test]
fn only_a_person_decides_and_only_with_a_reason() {
    let (_dir, store, history) = open();
    for (by, notes) in [
        (runtime(), vec![note("project.id_kept")]),
        (owner(), Vec::new()),
        (owner(), vec![note(" ")]),
    ] {
        history
            .begin_decided_intent(by, intent(), notes)
            .unwrap_err();
    }
    assert!(history.pending_intents().unwrap().is_empty());
    assert!(actions(&store).is_empty());
}
