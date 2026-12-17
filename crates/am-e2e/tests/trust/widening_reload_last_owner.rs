//! Trust test, story 4.18b (PR 211 question 3; owner, 2026-12-17; AD-15,
//! AD-16): the last owner of a document id that no step declares any more.
//! The hold (`am_app::grant_hold::check`, which every start runs) finds an
//! undeclared id's last owner in the approved grant set's history and
//! holds a declaration of it from another team that takes over its
//! versions.
//!
//! A project store with one version of `note-a` (an engine run of a
//! document step); the `review-local` files approved as version 1 (`note-a`
//! declared by `author`, team `makers`), then version 2 with no step
//! declaring it; a hand edit declares it from `receiver`, team
//! `checkers`: held, the words naming `note-a`, both teams and "1
//! version". Declared again from `makers`: held only as the write grant it
//! is (4.18a), with no takeover named. And with versions but
//! no approved version naming an owner: held (fail closed).
//!
//! Pins `am_store::Reader::approved_grant_set_at` (through the hold) and
//! `am_app::grant_hold::check`. No model beyond FakeLlm, no network.
//! Written before the fix.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};

use am_engine::run::run_plan;
use am_store::{GrantApproval, GrantReason, Store};
use support::*;
use tokio_util::sync::CancellationToken;

const NOTE: &str = "workflows/note.yaml";
const RECEIVED: &str = "workflows/received.yaml";
const DECLARED: &str = "    document: note-a\n";
const HANDOFF: &str = "    handoff:\n      to: checkers/received\n      payload: document:note-a\n      review:\n        seat: critic\n        max_returns: 2\n";

fn edit(root: &Path, rel: &str, from: &str, to: &str) {
    let path = root.join(rel);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{rel} has no `{from}`");
    std::fs::write(path, text.replacen(from, to, 1)).unwrap();
}

fn approve(store: &Store, root: &Path, reason: GrantReason) {
    store
        .writer()
        .approve_grant_set(
            owner(),
            GrantApproval {
                reason,
                files: am_config::grant_files(root),
                outside_edits: Vec::new(),
                widened: Vec::new(),
            },
        )
        .unwrap();
}

/// A store holding one version of `note-a`, and a copy of `review-local`.
async fn with_one_version() -> (Project, tempfile::TempDir, PathBuf) {
    let p = project();
    let step = documenting(step("write", texts(&["- one\n- two\n"])), "note-a");
    let outcome = run_plan(
        &p.store,
        owner(),
        "manual",
        &plan(vec![step]),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let versions = am_store::Reader::open(&p.db)
        .unwrap()
        .document_versions("note-a")
        .unwrap();
    assert_eq!(versions.len(), 1);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("review-local");
    am_testkit::copy_tree(&am_testkit::fixture("projects/review-local"), &root);
    let root = root.canonicalize().unwrap();
    (p, dir, root)
}

fn snapshot(root: &Path) -> am_config::ConfigSnapshot {
    am_config::load(root)
        .unwrap()
        .snapshot
        .expect("the copy loads")
}

fn undeclare(root: &Path) {
    edit(root, NOTE, DECLARED, "");
    edit(root, NOTE, HANDOFF, "");
}

fn declare_from_checkers(root: &Path) {
    edit(
        root,
        RECEIVED,
        "    seat: receiver\n",
        "    seat: receiver\n    document: note-a\n",
    );
}

#[tokio::test]
async fn declaring_an_undeclared_document_from_another_team_is_held() {
    let (p, _dir, root) = with_one_version().await;
    approve(&p.store, &root, GrantReason::FirstLoad);
    undeclare(&root);
    approve(&p.store, &root, GrantReason::Reload);
    declare_from_checkers(&root);

    let words =
        am_app::grant_hold::check(&p.store, &root, &snapshot(&root), "Nothing was started.")
            .expect_err("taking over note-a's versions from another team is held");
    for word in ["note-a", "makers", "checkers", "1 version", "Reload"] {
        assert!(words.contains(word), "{word}: {words}");
    }
}

#[tokio::test]
async fn declaring_it_again_from_its_last_owner_takes_nothing_over() {
    let (p, _dir, root) = with_one_version().await;
    approve(&p.store, &root, GrantReason::FirstLoad);
    undeclare(&root);
    approve(&p.store, &root, GrantReason::Reload);
    // Back as it was: the makers' step declares it again.
    edit(
        root.as_path(),
        NOTE,
        "    seat: author\n",
        "    seat: author\n    document: note-a\n",
    );

    // A new declaration is a write grant (4.18a: "Lets <step> write the
    // document"), so it is held for a person either way; from its last
    // owner it takes no versions over from another team.
    let words = am_app::grant_hold::check(&p.store, &root, &snapshot(&root), "")
        .expect_err("a new document declaration is a write grant");
    assert!(words.contains("note-a"), "{words}");
    assert!(!words.contains("takes over"), "{words}");
}

#[tokio::test]
async fn versions_with_no_approved_owner_are_held() {
    let (p, _dir, root) = with_one_version().await;
    undeclare(&root);
    approve(&p.store, &root, GrantReason::FirstLoad);
    declare_from_checkers(&root);

    let words = am_app::grant_hold::check(&p.store, &root, &snapshot(&root), "")
        .expect_err("versions whose owner no person approved are held");
    for word in ["note-a", "checkers", "1 version"] {
        assert!(words.contains(word), "{word}: {words}");
    }
}
