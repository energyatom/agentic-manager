//! Story 4.18a (AD-15, AD-16; DR-037, DR-038, DR-133): the approved grant
//! set, the store's versioned, hashed, append-only record of the config
//! files a person approved. Written before the record exists.
//!
//! - `Writer::approve_grant_set` (a typed command refusing any actor but a
//!   person, `Actor::Human`; no
//!   `WriteCommand` writes the set) appends version 1, 2, ... with its
//!   reason, the actor and the hash, in one transaction with the Reload's
//!   `outside_edit` History entries, one `config.widened` note per confirmed
//!   widening and `config.grants_approved` (version, reason, hash, file
//!   count; never content). Anything refused writes nothing.
//! - The hash is sha256 over the sorted paths, each as path, NUL, 8-byte
//!   big-endian length, bytes. The reader recomputes it and refuses a set
//!   whose hash does not match (fail closed).
//! - Both tables are append-only (triggers).
//! - The follow-on inside `config_history::complete` (commit and
//!   reconcile): with a set, an entry that is not `outside_edit` whose
//!   `before_sha256` matches the set's bytes for the file (absent and empty
//!   count as equal) makes a new version with that file replaced (empty
//!   `after`: removed), reason `apply`, the intent's actor; with no set,
//!   only a `create` of `company.yaml` makes version 1 (reason `create`,
//!   that file alone). Nothing else writes it.
//!
//! The API pinned here (tester, 2026-12-17; the plan's Code Map):
//!
//! ```text
//! am_store::GrantReason { Create, FirstLoad, Reload, Apply }      // Debug, Clone, Copy, PartialEq, Eq
//!     .as_str() -> "create" | "first_load" | "reload" | "apply"
//! am_store::GrantApproval {
//!     reason: GrantReason,
//!     files: BTreeMap<String, Vec<u8>>,          // every tracked file, project-relative
//!     outside_edits: Vec<am_domain::NewIntent>,  // kind OutsideEdit only; History entries in the same transaction
//!     widened: Vec<am_domain::AuditNote>,        // `config.widened` notes, one per confirmed widening
//! }                                              // Debug, Clone
//! am_store::ApprovedGrantSet {
//!     version: u32, approved_at: String, actor: am_domain::Actor, reason: GrantReason,
//!     hash: String, files: BTreeMap<String, Vec<u8>>,
//! }                                              // Debug, Clone, PartialEq
//! am_store::hash_files(files: &BTreeMap<String, Vec<u8>>) -> String   // lowercase hex
//! am_store::Writer::approve_grant_set(&self, by: am_domain::Actor, approval: GrantApproval)
//!     // any actor but Actor::Human refused, nothing written (as begin_proposal_intent)
//!     -> Result<u32 /* the new version */, StoreError>
//! am_store::Reader::approved_grant_set(&self) -> Result<Option<ApprovedGrantSet>, StoreError>
//!     // the latest version; Err when its stored hash does not match its files
//! migrations/0049_approved_grant_sets.sql:
//!     approved_grant_sets (version, approved_at, actor, reason, hash)
//!     approved_grant_files (version, path, bytes)
//!     UPDATE and DELETE refused on both by triggers
//! audit `config.grants_approved` args: version, reason, hash, files (the file count)
//! ```
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use am_domain::{Actor, AuditNote, ConfigHistory, HistoryKind, HumanActor, NewIntent};
use am_store::{
    ApprovedGrantSet, GrantApproval, GrantReason, Store, StoreConfigHistory, hash_files,
    verify_jsonl,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Text that must never reach the audit log (it stands for file content).
const CANARY: &str = "am-grant-canary-7d21 private instructions";

const COMPANY: &[u8] = b"schema_version: 2\nname: Example\n";

fn seat(n: u32) -> Vec<u8> {
    format!("---\nschema_version: 2\nname: S{n}\n---\n{CANARY} {n}\n").into_bytes()
}

fn person() -> Actor {
    HumanActor::new("owner", "Owner").into()
}

fn reviewer() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Reviewer".into(),
    }
}

fn sys() -> Actor {
    Actor::System {
        component: "config-writer".into(),
    }
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn open() -> (tempfile::TempDir, Store, StoreConfigHistory) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let history = StoreConfigHistory::new(&store).unwrap();
    (dir, store, history)
}

fn files(pairs: &[(&str, &[u8])]) -> BTreeMap<String, Vec<u8>> {
    pairs
        .iter()
        .map(|(p, b)| (p.to_string(), b.to_vec()))
        .collect()
}

fn approval(reason: GrantReason, files: BTreeMap<String, Vec<u8>>) -> GrantApproval {
    GrantApproval {
        reason,
        files,
        outside_edits: Vec::new(),
        widened: Vec::new(),
    }
}

/// The plan's hash, computed here from its words.
fn expected_hash(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut h = Sha256::new();
    for (path, bytes) in files {
        h.update(path.as_bytes());
        h.update([0u8]);
        h.update((bytes.len() as u64).to_be_bytes());
        h.update(bytes);
    }
    hex::encode(h.finalize())
}

fn latest(store: &Store) -> Option<ApprovedGrantSet> {
    store.reader().unwrap().approved_grant_set().unwrap()
}

fn version(store: &Store) -> Option<u32> {
    latest(store).map(|s| s.version)
}

/// The audit log as exported JSON objects, after checking the chain and
/// that no file content reached it.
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
        !text.contains("am-grant-canary"),
        "file content reached the audit log"
    );
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn actions(store: &Store, action: &str) -> Vec<Value> {
    audit(store)
        .into_iter()
        .filter(|e| e["action"] == action)
        .collect()
}

fn outside(file: &str, before: &[u8], after: &[u8]) -> NewIntent {
    intent(HistoryKind::OutsideEdit, file, before, after)
}

fn intent(kind: HistoryKind, file: &str, before: &[u8], after: &[u8]) -> NewIntent {
    NewIntent {
        file: file.into(),
        kind,
        ref_entry: None,
        before_sha256: sha(before),
        after_sha256: sha(after),
        before: before.to_vec(),
        after: after.to_vec(),
        diff: format!("--- a/{file}\n+++ b/{file}\n@@ -1 +1 @@\n{CANARY}\n"),
        audit: Vec::new(),
        tracked_before_sha256: None,
    }
}

/// `i` as the config writer makes it when every tracked file it read was
/// the latest approved set (review round 1 of PR 213: the follow-on needs
/// `tracked_before_sha256` to be the set's hash; see
/// `grant_set_follow_tracked.rs`).
fn over_set(store: &Store, mut i: NewIntent) -> NewIntent {
    i.tracked_before_sha256 = latest(store).map(|s| s.hash);
    i
}

fn widened(subject: &str, kind: &str, value: &str) -> AuditNote {
    AuditNote {
        action: "config.widened".into(),
        target: subject.into(),
        args: BTreeMap::from([
            ("kind".to_string(), kind.to_string()),
            ("file".to_string(), "seats/a.md".to_string()),
            ("value".to_string(), value.to_string()),
        ]),
    }
}

/// Commits `i` through the History adapter as `actor`.
fn commit(history: &StoreConfigHistory, actor: Actor, i: NewIntent) {
    let id = history.begin_intent(actor.clone(), i).unwrap();
    history.commit_entry(actor, id).unwrap();
}

/// Counts the rows of both tables, read raw (they read even when a hash
/// does not match).
fn rows(dir: &tempfile::TempDir) -> (i64, i64) {
    let c = Connection::open(dir.path().join("state.db")).unwrap();
    let n = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    (
        n("SELECT COUNT(*) FROM approved_grant_sets"),
        n("SELECT COUNT(*) FROM approved_grant_files"),
    )
}

// ------------------------------------------------------------- the command

#[test]
fn the_reason_words_are_fixed() {
    assert_eq!(GrantReason::Create.as_str(), "create");
    assert_eq!(GrantReason::FirstLoad.as_str(), "first_load");
    assert_eq!(GrantReason::Reload.as_str(), "reload");
    assert_eq!(GrantReason::Apply.as_str(), "apply");
}

/// The command takes an `Actor` (as `begin_proposal_intent` does; AD-15
/// keeps `HumanActor` to its two command handlers) and refuses any actor
/// but a person: a system component, a seat or an import is refused with
/// nothing written (no version, no file row, no audit entry, no History),
/// even with an outside edit and a widened note in the approval.
#[test]
fn an_approval_by_anyone_but_a_person_is_refused_and_writes_nothing() {
    let (dir, store, history) = open();
    let f = files(&[("company.yaml", b"schema_version: 2\n")]);
    let not_people = [
        sys(),
        Actor::Seat {
            seat: "s1".into(),
            run: uuid::Uuid::nil(),
            step: "draft".into(),
        },
        Actor::Import {
            source: "a file".into(),
        },
    ];
    let audit_before = audit(&store).len();
    for actor in not_people {
        let mut a = approval(GrantReason::FirstLoad, f.clone());
        a.outside_edits = vec![outside("seats/a.md", b"", &seat(1))];
        a.widened = vec![widened("a", "host", "example.org")];
        let refused = store.writer().approve_grant_set(actor.clone(), a);
        assert!(refused.is_err(), "{actor:?} must be refused");
        assert_eq!(version(&store), None, "{actor:?}: no version");
        assert_eq!(rows(&dir), (0, 0), "{actor:?}: no set or file row");
        assert_eq!(
            audit(&store).len(),
            audit_before,
            "{actor:?}: no audit entry"
        );
        assert!(
            history.entries(None).unwrap().is_empty(),
            "{actor:?}: no History entry"
        );
    }
}

/// A person's approval is version 1: its files, reason, actor and the hash
/// of the plan's formula read back; one `config.grants_approved` entry
/// names the version, reason, hash and file count, and no content.
#[test]
fn a_persons_approval_is_version_one_with_its_hash_and_one_audit_entry() {
    let (_dir, store, _h) = open();
    assert_eq!(latest(&store), None, "no set before the first approval");
    let f = files(&[("company.yaml", COMPANY), ("seats/a.md", &seat(1))]);
    assert_eq!(hash_files(&f), expected_hash(&f));
    // The length prefix keeps a path from running into its bytes.
    assert_ne!(
        hash_files(&files(&[("a", b"bc")])),
        hash_files(&files(&[("ab", b"c")]))
    );

    let v = store
        .writer()
        .approve_grant_set(person(), approval(GrantReason::FirstLoad, f.clone()))
        .unwrap();
    assert_eq!(v, 1);
    let set = latest(&store).expect("the approved set");
    assert_eq!(set.version, 1);
    assert_eq!(set.reason, GrantReason::FirstLoad);
    assert_eq!(set.files, f);
    assert_eq!(set.hash, expected_hash(&f));
    assert_eq!(set.actor, person());
    assert!(set.approved_at.ends_with('Z'), "{}", set.approved_at);

    let log = actions(&store, "config.grants_approved");
    assert_eq!(log.len(), 1, "{log:#?}");
    let e = &log[0];
    assert_eq!(
        e["actor"],
        json!({"kind": "human", "person": "owner", "hat": "Owner"})
    );
    assert_eq!(e["args"]["version"].to_string().trim_matches('"'), "1");
    assert_eq!(e["args"]["reason"], "first_load");
    assert_eq!(e["args"]["hash"], expected_hash(&f).as_str());
    assert_eq!(e["args"]["files"].to_string().trim_matches('"'), "2");
    let keys: Vec<&String> = e["args"].as_object().unwrap().keys().collect();
    for k in &keys {
        assert!(
            // Story 4.18b: and the count of Account destinations.
            ["version", "reason", "hash", "files", "destinations"].contains(&k.as_str()),
            "unexpected args key {k} in {e}"
        );
    }

    // A second approval is version 2; version 1 is kept.
    let g = files(&[("company.yaml", COMPANY), ("seats/a.md", &seat(2))]);
    let v2 = store
        .writer()
        .approve_grant_set(person(), approval(GrantReason::Reload, g.clone()))
        .unwrap();
    assert_eq!(v2, 2);
    let set = latest(&store).unwrap();
    assert_eq!(
        (set.version, set.reason, set.files),
        (2, GrantReason::Reload, g)
    );
    assert_eq!(rows(&_dir), (2, 4));
}

/// A Reload's approval writes, in one transaction, an `outside_edit` History
/// entry per changed file, one `config.widened` note per widening (as the
/// person) and the new version; one refused part writes none of it.
#[test]
fn a_reload_writes_its_history_notes_and_version_in_one_transaction() {
    let (dir, store, history) = open();
    let a1 = seat(1);
    let a2 = seat(2);
    store
        .writer()
        .approve_grant_set(
            person(),
            approval(
                GrantReason::FirstLoad,
                files(&[("company.yaml", COMPANY), ("seats/a.md", &a1)]),
            ),
        )
        .unwrap();
    let before_audit = audit(&store).len();

    // A refused part: an outside edit whose hash does not match its bytes.
    let mut bad = outside("seats/a.md", &a1, &a2);
    bad.after_sha256 = sha(b"other");
    let refused = store.writer().approve_grant_set(
        person(),
        GrantApproval {
            reason: GrantReason::Reload,
            files: files(&[("company.yaml", COMPANY), ("seats/a.md", &a2)]),
            outside_edits: vec![bad],
            widened: vec![widened("a", "host_added", "example.org")],
        },
    );
    assert!(refused.is_err());
    // A History kind other than an outside edit is refused too.
    let refused = store.writer().approve_grant_set(
        person(),
        GrantApproval {
            reason: GrantReason::Reload,
            files: files(&[("company.yaml", COMPANY), ("seats/a.md", &a2)]),
            outside_edits: vec![intent(HistoryKind::Edit, "seats/a.md", &a1, &a2)],
            widened: Vec::new(),
        },
    );
    assert!(refused.is_err());
    assert_eq!(version(&store), Some(1), "no version written");
    assert!(history.entries(None).unwrap().is_empty(), "no History");
    assert_eq!(audit(&store).len(), before_audit, "no audit entry");
    assert_eq!(rows(&dir), (1, 2));

    let v = store
        .writer()
        .approve_grant_set(
            person(),
            GrantApproval {
                reason: GrantReason::Reload,
                files: files(&[("company.yaml", COMPANY), ("seats/a.md", &a2)]),
                outside_edits: vec![outside("seats/a.md", &a1, &a2)],
                widened: vec![
                    widened("a", "host_added", "example.org"),
                    widened("a", "capability_on", "web_search"),
                ],
            },
        )
        .unwrap();
    assert_eq!(v, 2);
    let entries = history.entries(None).unwrap();
    assert_eq!(entries.len(), 1, "{entries:#?}");
    assert_eq!(entries[0].kind, HistoryKind::OutsideEdit);
    assert_eq!(entries[0].file, "seats/a.md");
    assert_eq!(entries[0].after, a2);
    assert_eq!(entries[0].actor, person());
    assert!(history.pending_intents().unwrap().is_empty());

    let notes = actions(&store, "config.widened");
    assert_eq!(notes.len(), 2, "{notes:#?}");
    for n in &notes {
        assert_eq!(
            n["actor"],
            json!({"kind": "human", "person": "owner", "hat": "Owner"})
        );
        assert_eq!(n["target"], "a");
    }
    assert_eq!(actions(&store, "config.outside_edit").len(), 1);
    let approved = actions(&store, "config.grants_approved");
    assert_eq!(approved.len(), 2);
    assert_eq!(approved[1]["args"]["reason"], "reload");
}

/// Both tables refuse a change or a removal made outside the command.
#[test]
fn the_record_is_append_only() {
    let (dir, store, _h) = open();
    store
        .writer()
        .approve_grant_set(
            person(),
            approval(GrantReason::FirstLoad, files(&[("company.yaml", COMPANY)])),
        )
        .unwrap();
    let rw = Connection::open(dir.path().join("state.db")).unwrap();
    for sql in [
        "UPDATE approved_grant_sets SET reason = 'reload'",
        "UPDATE approved_grant_sets SET hash = 'x'",
        "DELETE FROM approved_grant_sets",
        "UPDATE approved_grant_files SET bytes = x'00'",
        "UPDATE approved_grant_files SET path = 'seats/b.md'",
        "DELETE FROM approved_grant_files",
    ] {
        assert!(rw.execute(sql, []).is_err(), "{sql} was allowed");
    }
    drop(rw);
    assert_eq!(rows(&dir), (1, 1));
    assert_eq!(
        latest(&store).unwrap().files,
        files(&[("company.yaml", COMPANY)])
    );
}

/// A set whose stored hash does not match its files is refused by the
/// reader (the hold then fails closed).
#[test]
fn a_tampered_set_is_refused_by_the_reader() {
    let (dir, store, _h) = open();
    store
        .writer()
        .approve_grant_set(
            person(),
            approval(GrantReason::FirstLoad, files(&[("company.yaml", COMPANY)])),
        )
        .unwrap();
    let rw = Connection::open(dir.path().join("state.db")).unwrap();
    let actor = serde_json::to_string(&person()).unwrap();
    rw.execute(
        "INSERT INTO approved_grant_sets (version, approved_at, actor, reason, hash)
         VALUES (2, '2026-12-17T10:00:00.000Z', ?1, 'reload', ?2)",
        params![actor, expected_hash(&files(&[("company.yaml", COMPANY)]))],
    )
    .unwrap();
    rw.execute(
        "INSERT INTO approved_grant_files (version, path, bytes) VALUES (2, 'company.yaml', ?1)",
        params![b"schema_version: 2\nname: Widened\n".to_vec()],
    )
    .unwrap();
    drop(rw);
    assert!(
        store.reader().unwrap().approved_grant_set().is_err(),
        "a set whose hash does not match is refused"
    );
}

// --------------------------------------------------------- the follow-on

/// With a set, an app write whose before-bytes are the set's bytes of that
/// file makes a new version (reason `apply`, the intent's actor) with the
/// file replaced; a create of a file the set lacks adds it (absent and
/// empty are equal); a removal drops it; a reconcile follows too.
#[test]
fn an_app_write_over_the_approved_bytes_follows_into_a_new_version() {
    let (_dir, store, history) = open();
    let (a1, a2, a3) = (seat(1), seat(2), seat(3));
    store
        .writer()
        .approve_grant_set(
            person(),
            approval(
                GrantReason::FirstLoad,
                files(&[("company.yaml", COMPANY), ("seats/a.md", &a1)]),
            ),
        )
        .unwrap();

    commit(
        &history,
        reviewer(),
        over_set(&store, intent(HistoryKind::Edit, "seats/a.md", &a1, &a2)),
    );
    let set = latest(&store).unwrap();
    assert_eq!(set.version, 2);
    assert_eq!(set.reason, GrantReason::Apply);
    assert_eq!(set.actor, reviewer(), "the intent's actor");
    assert_eq!(
        set.files,
        files(&[("company.yaml", COMPANY), ("seats/a.md", &a2)])
    );
    assert_eq!(set.hash, expected_hash(&set.files));

    let b = seat(9);
    commit(
        &history,
        reviewer(),
        over_set(&store, intent(HistoryKind::Create, "seats/b.md", b"", &b)),
    );
    let set = latest(&store).unwrap();
    assert_eq!(set.version, 3);
    assert_eq!(set.files.get("seats/b.md"), Some(&b));

    commit(
        &history,
        reviewer(),
        over_set(&store, intent(HistoryKind::Removal, "seats/b.md", &b, b"")),
    );
    let set = latest(&store).unwrap();
    assert_eq!(set.version, 4);
    assert!(
        !set.files.contains_key("seats/b.md"),
        "{:?}",
        set.files.keys()
    );

    // A reconciled intent (a crash after the rename) follows too.
    let left = history
        .begin_intent(
            reviewer(),
            over_set(&store, intent(HistoryKind::Edit, "seats/a.md", &a2, &a3)),
        )
        .unwrap();
    history.reconcile_intent(sys(), left).unwrap();
    let set = latest(&store).unwrap();
    assert_eq!(set.version, 5);
    assert_eq!(set.files.get("seats/a.md"), Some(&a3));
    assert_eq!(set.reason, GrantReason::Apply);
}

/// An app write over bytes that are not the approved ones (an outside edit
/// of the same file came first) leaves the set as it was, and so does an
/// `outside_edit` entry: an app write never launders an outside edit.
#[test]
fn an_app_write_over_an_unapproved_edit_and_an_outside_edit_leave_the_set() {
    let (_dir, store, history) = open();
    let (a1, hand, after) = (seat(1), seat(5), seat(6));
    store
        .writer()
        .approve_grant_set(
            person(),
            approval(
                GrantReason::FirstLoad,
                files(&[("company.yaml", COMPANY), ("seats/a.md", &a1)]),
            ),
        )
        .unwrap();
    commit(
        &history,
        reviewer(),
        over_set(
            &store,
            intent(HistoryKind::Edit, "seats/a.md", &hand, &after),
        ),
    );
    commit(
        &history,
        reviewer(),
        outside("seats/a.md", &after, &seat(7)),
    );
    commit(
        &history,
        reviewer(),
        over_set(
            &store,
            intent(HistoryKind::Create, "seats/c.md", b"", &seat(8)),
        ),
    );
    let set = latest(&store).unwrap();
    // Only the create of a file the set lacks followed (version 2).
    assert_eq!(
        set.files.get("seats/a.md"),
        Some(&a1),
        "A keeps its approved bytes"
    );
    assert_eq!(set.version, 2);
    assert!(set.files.contains_key("seats/c.md"));
}

/// With no set, only a `create` of `company.yaml` writes version 1 (reason
/// `create`, that file alone); an edit of `company.yaml` (a `project_id`
/// write) and any other create write none. After it, writes follow.
#[test]
fn with_no_set_only_a_create_of_company_yaml_writes_the_first_version() {
    let (_dir, store, history) = open();
    commit(
        &history,
        reviewer(),
        intent(HistoryKind::Create, "seats/x.md", b"", &seat(1)),
    );
    commit(
        &history,
        sys(),
        intent(
            HistoryKind::Edit,
            "company.yaml",
            COMPANY,
            b"schema_version: 2\nname: Example\nproject_id: 0193f0a0-0000-7000-8000-000000000001\n",
        ),
    );
    commit(&history, reviewer(), outside("seats/y.md", b"", &seat(2)));
    assert_eq!(latest(&store), None, "an apply never creates the first set");

    let (dir2, store2, history2) = open();
    commit(
        &history2,
        reviewer(),
        intent(HistoryKind::Create, "company.yaml", b"", COMPANY),
    );
    let set = latest(&store2).expect("the create's baseline");
    assert_eq!(set.version, 1);
    assert_eq!(set.reason, GrantReason::Create);
    assert_eq!(set.files, files(&[("company.yaml", COMPANY)]));
    assert_eq!(set.actor, reviewer());

    let s = seat(3);
    commit(
        &history2,
        reviewer(),
        over_set(&store2, intent(HistoryKind::Create, "seats/a.md", b"", &s)),
    );
    let set = latest(&store2).unwrap();
    assert_eq!((set.version, set.reason), (2, GrantReason::Apply));
    assert_eq!(
        set.files,
        files(&[("company.yaml", COMPANY), ("seats/a.md", &s)])
    );
    assert_eq!(rows(&dir2), (2, 3));
}
