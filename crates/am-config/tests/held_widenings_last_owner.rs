//! Story 4.18b (PR 211 question 3; owner, 2026-12-17; AD-15, AD-16): the
//! owning team of a document id that no step declares any more. A document
//! has no file of its own; its owner is the team of the seat of the step
//! that declares it. Once no step declares it, the approved files no longer
//! name an owner, so declaring it again from another team's step (which
//! takes over its versions) was not flagged. The hold passes the last owner
//! it found in the approved grant set's history into the classifier.
//!
//! The API pinned here (plan, Boundaries):
//!
//! ```text
//! am_config::LastOwner { team: String, versions: u32 }       // Debug, Clone, PartialEq, Eq
//! am_config::Patch::plain().with_last_owners(BTreeMap<String, LastOwner>) -> Patch
//! am_config::held_widenings_with(root, approved: Option<&BTreeMap<String, Vec<u8>>>,
//!     current: &ConfigSnapshot, patch: &Patch) -> Vec<Widening>
//! am_config::document_owners(&ConfigSnapshot) -> BTreeMap<String, String>   // id -> team
//! ```
//!
//! On the `review-local` fixture (`note-a` declared by `author`, team
//! `makers`). Written before the functions exist.
#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;

use am_config::{
    LastOwner, Patch, document_owners, grant_files, held_widenings, held_widenings_with,
};
use common::{copy_of, edit, snapshot};

const NOTE: &str = "workflows/note.yaml";
const RECEIVED: &str = "workflows/received.yaml";
const DECLARED: &str = "    document: note-a\n";
const HANDOFF: &str = "    handoff:\n      to: checkers/received\n      payload: document:note-a\n      review:\n        seat: critic\n        max_returns: 2\n";

fn owners(team: &str, versions: u32) -> BTreeMap<String, LastOwner> {
    BTreeMap::from([(
        "note-a".to_string(),
        LastOwner {
            team: team.into(),
            versions,
        },
    )])
}

/// `review-local` with no step declaring `note-a` (the approved files),
/// then a hand edit declaring it from the `checkers` team's step.
fn undeclared_then_declared_by_checkers() -> (
    tempfile::TempDir,
    BTreeMap<String, Vec<u8>>,
    am_config::ConfigSnapshot,
) {
    let dir = copy_of("review-local");
    let root = dir.path();
    edit(root, NOTE, DECLARED, "");
    edit(root, NOTE, HANDOFF, "");
    let undeclared = snapshot(root);
    assert!(
        !document_owners(&undeclared).contains_key("note-a"),
        "no step declares note-a"
    );
    let approved = grant_files(root);
    edit(
        root,
        RECEIVED,
        "    seat: receiver\n",
        "    seat: receiver\n    document: note-a\n",
    );
    let current = snapshot(root);
    assert_eq!(
        document_owners(&current).get("note-a").map(String::as_str),
        Some("checkers")
    );
    (dir, approved, current)
}

#[test]
fn the_fixture_declares_note_a_from_the_makers() {
    let dir = copy_of("review-local");
    let snap = snapshot(dir.path());
    assert_eq!(
        document_owners(&snap).get("note-a").map(String::as_str),
        Some("makers")
    );
}

#[test]
fn declaring_an_undeclared_id_from_another_team_than_its_last_owner_is_held() {
    let (dir, approved, current) = undeclared_then_declared_by_checkers();
    // Without the last owner, nothing names it (4.18a).
    let plain = held_widenings(dir.path(), Some(&approved), &current);
    assert!(
        !plain
            .iter()
            .any(|w| w.kind.as_str() == "owning_team" && w.subject == "note-a"),
        "{plain:#?}"
    );
    let found = held_widenings_with(
        dir.path(),
        Some(&approved),
        &current,
        &Patch::plain().with_last_owners(owners("makers", 3)),
    );
    let w = found
        .iter()
        .find(|w| w.kind.as_str() == "owning_team" && w.subject == "note-a")
        .unwrap_or_else(|| panic!("no owning_team on note-a: {found:#?}"));
    assert_eq!(w.value, "checkers");
    for word in ["note-a", "makers", "checkers", "3 version"] {
        assert!(w.sentence.contains(word), "{word}: {}", w.sentence);
    }
}

#[test]
fn declaring_it_again_from_its_last_owner_is_not_held() {
    let (dir, approved, current) = undeclared_then_declared_by_checkers();
    let found = held_widenings_with(
        dir.path(),
        Some(&approved),
        &current,
        &Patch::plain().with_last_owners(owners("checkers", 3)),
    );
    assert!(
        !found.iter().any(|w| w.kind.as_str() == "owning_team"),
        "{found:#?}"
    );
}

#[test]
fn an_id_with_no_versions_takes_nothing_over() {
    let (dir, approved, current) = undeclared_then_declared_by_checkers();
    let found = held_widenings_with(
        dir.path(),
        Some(&approved),
        &current,
        &Patch::plain().with_last_owners(owners("makers", 0)),
    );
    assert!(
        !found.iter().any(|w| w.kind.as_str() == "owning_team"),
        "{found:#?}"
    );
}
