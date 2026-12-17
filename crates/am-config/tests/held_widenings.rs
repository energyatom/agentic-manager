//! Story 4.18a (AD-15, AD-16): the am-config side of the hold. What a start
//! compares: the tracked files on disk (`grant_files`, the session's scan),
//! the project loaded from exactly those bytes (`snapshot_of_files`), and
//! `held_widenings`, which runs the one classifier from the approved files
//! (or, with none approved, from the empty grant set) to the snapshot the
//! start is about to use. An approved set that does not load is one
//! `unclassified` widening (fail closed). Written before the functions
//! exist.
//!
//! The API pinned here (tester, 2026-12-17; the plan's Code Map):
//!
//! ```text
//! am_config::grant_files(root: &Path) -> BTreeMap<String, Vec<u8>>
//!     // every tracked config file under `root`, project-relative, as on disk
//! am_config::snapshot_of_files(root: &Path, files: BTreeMap<String, Vec<u8>>) -> Result<Loaded, LoadError>
//!     // the project loaded from exactly `files` (default LoadOptions)
//! am_config::held_widenings(
//!     root: &Path,
//!     approved: Option<&BTreeMap<String, Vec<u8>>>,   // None: no approved set yet
//!     current: &ConfigSnapshot,
//! ) -> Vec<am_domain::widening::Widening>
//!     // None: is_widening(empty grants, current); Some(files): is_widening(load_exact(files), current);
//!     // a set that does not load: one `unclassified`
//! ```
#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use am_config::{grant_files, held_widenings, snapshot_of_files};
use am_domain::widening::Widening;
use common::{copy_of, edit, snapshot, write};

/// The `scheduled` fixture's one seat, and a hand edit that gives it a host
/// and a capability (the matrix's widening hand edit).
const SEAT: &str = "seats/alpha.md";
const PLAIN: &str = "  model: example-local\n---";
const WIDER: &str = "  model: example-local\nallowed_hosts:\n  - example.org\ncapabilities:\n  web_search:\n    on: true\n    provider: builtin\n---";

fn kinds(ws: &[Widening]) -> Vec<(String, String, String)> {
    ws.iter()
        .map(|w| {
            (
                w.kind.as_str().to_string(),
                w.subject.clone(),
                w.value.clone(),
            )
        })
        .collect()
}

#[track_caller]
fn has(ws: &[Widening], kind: &str, subject: &str) {
    assert!(
        ws.iter()
            .any(|w| w.kind.as_str() == kind && w.subject == subject),
        "no {kind} on {subject} in {:#?}",
        kinds(ws)
    );
}

fn current(root: &Path) -> am_config::ConfigSnapshot {
    snapshot(root)
}

/// The tracked files are the config files, read as on disk; a file the
/// loader does not track is left out; loaded exactly, they give the same
/// snapshot as the folder.
#[test]
fn grant_files_are_the_tracked_files_and_load_as_the_folder() {
    let p = copy_of("valid");
    let r = p.path();
    write(r, "notes.txt", "not a config file\n");
    let files = grant_files(r);
    for f in [
        "company.yaml",
        "seats/alpha.md",
        "seats/beta.md",
        "workflows/digest.yaml",
    ] {
        assert_eq!(
            files.get(f),
            Some(&std::fs::read(r.join(f)).unwrap()),
            "{f} in {:?}",
            files.keys()
        );
    }
    assert!(!files.contains_key("notes.txt"), "{:?}", files.keys());
    let loaded = snapshot_of_files(r, files).unwrap();
    let snap = loaded.snapshot.expect("the files load with no error");
    assert_eq!(snap.hash(), current(r).hash());
}

/// Approved files equal to the files on disk hold nothing.
#[test]
fn the_approved_files_themselves_hold_nothing() {
    let p = copy_of("valid");
    let r = p.path();
    let approved = grant_files(r);
    assert_eq!(held_widenings(r, Some(&approved), &current(r)), vec![]);
}

/// No approved set: everything the project grants is new (the first load
/// on this Mac), compared against the empty grant set.
#[test]
fn with_no_approved_set_every_grant_is_held() {
    let p = copy_of("valid");
    let r = p.path();
    let ws = held_widenings(r, None, &current(r));
    has(&ws, "host_added", "alpha");
    has(&ws, "capability_on", "alpha");
    assert!(
        ws.iter()
            .any(|w| w.kind.as_str() == "host_added" && w.value == "example.org"),
        "{:#?}",
        kinds(&ws)
    );
    assert!(ws.iter().all(|w| !w.sentence.trim().is_empty()));
}

/// A hand edit after the approval that adds a host and a capability holds
/// exactly what it widens.
#[test]
fn a_hand_edit_that_widens_is_held_by_name() {
    let p = copy_of("scheduled");
    let r = p.path();
    let approved = grant_files(r);
    edit(r, SEAT, PLAIN, WIDER);
    let ws = held_widenings(r, Some(&approved), &current(r));
    has(&ws, "host_added", "alpha");
    has(&ws, "capability_on", "alpha");
    assert!(
        ws.iter()
            .all(|w| w.file == SEAT || w.kind.as_str() != "host_added"),
        "{:#?}",
        ws
    );
    // A change that widens nothing holds nothing.
    let q = copy_of("scheduled");
    let r = q.path();
    let approved = grant_files(r);
    edit(
        r,
        SEAT,
        "description: Answers the one step.",
        "description: Answers the one step briefly.",
    );
    assert_eq!(held_widenings(r, Some(&approved), &current(r)), vec![]);
}

/// An approved set that does not load (a broken `company.yaml`, or no
/// `company.yaml` at all) is one `unclassified` widening: fail closed.
#[test]
fn an_approved_set_that_does_not_load_is_unclassified() {
    let p = copy_of("scheduled");
    let r = p.path();
    let mut broken = grant_files(r);
    broken.insert(
        "company.yaml".into(),
        b"schema_version: 2\nteams: [\n".to_vec(),
    );
    let ws = held_widenings(r, Some(&broken), &current(r));
    assert_eq!(ws.len(), 1, "{:#?}", kinds(&ws));
    assert_eq!(ws[0].kind.as_str(), "unclassified");
    let empty: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let ws = held_widenings(r, Some(&empty), &current(r));
    assert_eq!(ws.len(), 1, "{:#?}", kinds(&ws));
    assert_eq!(ws[0].kind.as_str(), "unclassified");
}

/// The gate and team kinds the ticket names are held like any other: a
/// removed `gate:`, a gate step moved to a seat with a model, a table's
/// `team`, and the team of a seat that declares a document.
#[test]
fn gate_and_team_changes_are_held() {
    let p = copy_of("review-gates");
    let r = p.path();
    let approved = grant_files(r);
    edit(r, "workflows/stepped.yaml", "    gate: review\n", "");
    has(
        &held_widenings(r, Some(&approved), &current(r)),
        "gate_weakened",
        "stepped/approve",
    );

    let p = copy_of("review-gates");
    let r = p.path();
    let approved = grant_files(r);
    edit(
        r,
        "workflows/stepped.yaml",
        "    seat: owner\n",
        "    seat: maker\n",
    );
    has(
        &held_widenings(r, Some(&approved), &current(r)),
        "gate_weakened",
        "stepped/approve",
    );

    let p = copy_of("rows-documents");
    let r = p.path();
    let approved = grant_files(r);
    edit(r, "tables/others.yaml", "team: side", "team: core");
    has(
        &held_widenings(r, Some(&approved), &current(r)),
        "owning_team",
        "others",
    );

    let p = copy_of("rows-documents");
    let r = p.path();
    write(r, "seats/scribe.md", SCRIBE);
    write(r, "workflows/memo.yaml", MEMO);
    let approved = grant_files(r);
    edit(r, "seats/scribe.md", "team: core", "team: side");
    let ws = held_widenings(r, Some(&approved), &current(r));
    has(&ws, "owning_team", "memo");
    has(&ws, "seat_team_changed", "scribe");
}

/// A seat that only declares a document, and the workflow that declares it
/// (as `widening_kinds` builds them).
pub const SCRIBE: &str = "---\nschema_version: 2\nname: Scribe\nrole: Writer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nWrite the memo.\n";
pub const MEMO: &str = "schema_version: 2\nname: Memo\nteam: core\nsteps:\n  - id: write\n    seat: scribe\n    instruction: Write the memo.\n    document: memo\n";
