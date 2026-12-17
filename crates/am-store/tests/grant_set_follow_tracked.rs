//! Story 4.18a, review round 1 of PR 213, finding 1 (MEDIUM; AD-15, AD-16):
//! the follow-on of an app write keeps the approved grant set in step only
//! when every tracked file the writer read before the write was what a
//! person approved. The next version is "the approved set with this one
//! file replaced", while the writer's guard judged the write against the
//! files on disk; when another file differs from the approved set (a
//! narrowing hand edit with no History), the guard's judgement is not a
//! judgement against the approved set, and following would launder a
//! widening into it (the end-to-end scenario is
//! `crates/am-e2e/tests/trust/widening_follow_masked.rs`).
//!
//! The API pinned here (tester, 2026-12-17, review round 1):
//!
//! ```text
//! am_domain::NewIntent {
//!     ..,                                   // every field it has today
//!     tracked_before_sha256: Option<String>,
//!         // am_store::hash_files over every tracked file of the project
//!         // (am_config::grant_files' map), as the config writer read them
//!         // just before this write; None when the writer did not read them
//!         // (a History port that is not the project's, an outside edit)
//! }
//! the follow-on in config_history::complete (commit and reconcile), with a set:
//!     a new version (reason `apply`) only when, as today, the entry is not an
//!     `outside_edit` and its `before_sha256` is the set's bytes of the file,
//!     AND `tracked_before_sha256 == Some(<the set's hash>)`;
//!     otherwise the set is left unchanged (None included: fail closed)
//! with no set: unchanged (a `create` of `company.yaml` is version 1,
//!     reason `create`, whatever `tracked_before_sha256` says)
//! ```
//!
//! Written before the field exists: it fails to compile until it does.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use am_domain::{Actor, ConfigHistory, HistoryKind, HumanActor, NewIntent};
use am_store::{
    ApprovedGrantSet, GrantApproval, GrantReason, Store, StoreConfigHistory, hash_files,
};
use sha2::{Digest, Sha256};

const COMPANY: &[u8] = b"schema_version: 2\nname: Example\n";
const SEAT: &str = "seats/a.md";
const WORKFLOW: &str = "workflows/w.yaml";

fn seat(n: u32) -> Vec<u8> {
    format!("---\nschema_version: 2\nname: S{n}\n---\nAnswer {n}.\n").into_bytes()
}

fn workflow(n: u32) -> Vec<u8> {
    format!("schema_version: 2\nname: W{n}\nsteps: []\n").into_bytes()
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

fn latest(store: &Store) -> Option<ApprovedGrantSet> {
    store.reader().unwrap().approved_grant_set().unwrap()
}

/// An intent of `kind` on `file` from `before` to `after`, whose writer
/// read the tracked files with hash `tracked` just before it.
fn intent(
    kind: HistoryKind,
    file: &str,
    before: &[u8],
    after: &[u8],
    tracked: Option<String>,
) -> NewIntent {
    NewIntent {
        file: file.into(),
        kind,
        ref_entry: None,
        before_sha256: sha(before),
        after_sha256: sha(after),
        before: before.to_vec(),
        after: after.to_vec(),
        diff: format!("--- a/{file}\n+++ b/{file}\n"),
        audit: Vec::new(),
        tracked_before_sha256: tracked,
    }
}

fn commit(history: &StoreConfigHistory, actor: Actor, i: NewIntent) {
    let id = history.begin_intent(actor.clone(), i).unwrap();
    history.commit_entry(actor, id).unwrap();
}

/// Version 1: `company.yaml`, the seat at `seat(1)` and the workflow at
/// `workflow(1)`.
fn approved_v1(store: &Store) -> BTreeMap<String, Vec<u8>> {
    let f = files(&[
        ("company.yaml", COMPANY),
        (SEAT, &seat(1)),
        (WORKFLOW, &workflow(1)),
    ]);
    let v = store
        .writer()
        .approve_grant_set(
            person(),
            GrantApproval {
                reason: GrantReason::FirstLoad,
                files: f.clone(),
                outside_edits: Vec::new(),
                widened: Vec::new(),
            },
        )
        .unwrap();
    assert_eq!(v, 1);
    f
}

/// The writer read the seat at its approved bytes, but the workflow at a
/// hand edit no person approved: the seat's write leaves the set as it was
/// (the guard judged it against files that are not the approved set).
#[test]
fn an_app_write_beside_an_unapproved_file_leaves_the_set() {
    let (_dir, store, history) = open();
    let v1 = approved_v1(&store);
    let mut seen = v1.clone();
    seen.insert(WORKFLOW.into(), workflow(9));
    commit(
        &history,
        reviewer(),
        intent(
            HistoryKind::Edit,
            SEAT,
            &seat(1),
            &seat(2),
            Some(hash_files(&seen)),
        ),
    );
    let set = latest(&store).unwrap();
    assert_eq!(set.version, 1, "the set did not follow");
    assert_eq!(set.files, v1, "the seat keeps its approved bytes");

    // A reconcile of such an intent (a crash after the rename) leaves it too.
    let left = history
        .begin_intent(
            reviewer(),
            intent(
                HistoryKind::Edit,
                SEAT,
                &seat(1),
                &seat(3),
                Some(hash_files(&seen)),
            ),
        )
        .unwrap();
    history.reconcile_intent(sys(), left).unwrap();
    assert_eq!(
        latest(&store).unwrap().version,
        1,
        "a reconcile follows only as a commit does"
    );
}

/// An intent that does not say what the writer read is never followed
/// (fail closed).
#[test]
fn an_app_write_with_no_tracked_hash_leaves_the_set() {
    let (_dir, store, history) = open();
    let v1 = approved_v1(&store);
    commit(
        &history,
        reviewer(),
        intent(HistoryKind::Edit, SEAT, &seat(1), &seat(2), None),
    );
    let set = latest(&store).unwrap();
    assert_eq!((set.version, set.files), (1, v1));
}

/// Every tracked file was the approved set when the writer read it: the
/// write follows into version 2 (reason `apply`), as before.
#[test]
fn an_app_write_over_exactly_the_approved_files_follows() {
    let (_dir, store, history) = open();
    let v1 = approved_v1(&store);
    commit(
        &history,
        reviewer(),
        intent(
            HistoryKind::Edit,
            SEAT,
            &seat(1),
            &seat(2),
            Some(hash_files(&v1)),
        ),
    );
    let set = latest(&store).unwrap();
    assert_eq!((set.version, set.reason), (2, GrantReason::Apply));
    assert_eq!(set.files.get(SEAT), Some(&seat(2)));
    assert_eq!(set.files.get(WORKFLOW), Some(&workflow(1)));

    // The next write reads version 2's files: it follows again.
    commit(
        &history,
        reviewer(),
        intent(
            HistoryKind::Create,
            "seats/b.md",
            b"",
            &seat(7),
            Some(hash_files(&set.files)),
        ),
    );
    let set = latest(&store).unwrap();
    assert_eq!(set.version, 3);
    assert_eq!(set.files.get("seats/b.md"), Some(&seat(7)));
}

/// With no set, the create of `company.yaml` is still the baseline (the
/// tracked files before it are none).
#[test]
fn the_create_baseline_is_unchanged() {
    let (_dir, store, history) = open();
    commit(
        &history,
        reviewer(),
        intent(
            HistoryKind::Create,
            "company.yaml",
            b"",
            COMPANY,
            Some(hash_files(&BTreeMap::new())),
        ),
    );
    let set = latest(&store).expect("the create's baseline");
    assert_eq!((set.version, set.reason), (1, GrantReason::Create));
    assert_eq!(set.files, files(&[("company.yaml", COMPANY)]));
}
