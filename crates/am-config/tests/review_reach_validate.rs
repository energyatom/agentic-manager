//! Epic 4 story 22 in am-config (AD-42 *Reviewer's reach*, owner
//! 2026-12-05; matrix row 7, the validate half): a reviewed hand-off whose
//! producer declares a table the reviewer seat's team may not read (not
//! its team's, and no `grants:` entry for its team) is a warning at the
//! review's `seat:` (or `review:`) line. It names the table, the reviewer
//! seat and the missing grant; its fix says to add the grant or to pick a
//! reviewer of the table's team. A same-team reviewer, or a granted team,
//! gives no warning; a warning keeps the snapshot.
//!
//! Generic ids only (AD-23). Written before the warning exists (tester,
//! 2026-12-05).
#![forbid(unsafe_code)]

mod common;

use std::path::Path;

use am_config::{Finding, Severity, load};
use common::{errors, project_with, warnings};

const WF: &str = "workflows/flow.yaml";

const COMPANY: &str = "schema_version: 2\nname: Small Project\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n  - id: side\n    name: Side team\n    accepts:\n      - core/flow\n";

const MAKER: &str = "---\nschema_version: 2\nname: Maker\nrole: Analyst\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\ncapabilities:\n  tables:\n    on: true\n---\nRecord the entries.\n";
const COLLEAGUE: &str = "---\nschema_version: 2\nname: Colleague\nrole: Reviewer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nReview the work.\n";
const AWAY: &str = "---\nschema_version: 2\nname: Away\nrole: Reviewer\nteam: side\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nReview the work.\n";
const TAKER: &str = "---\nschema_version: 2\nname: Taker\nrole: Analyst\nteam: side\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nTake the work.\n";

fn table(grants: &[&str]) -> String {
    let granted = if grants.is_empty() {
        String::new()
    } else {
        let items: String = grants.iter().map(|g| format!("  - {g}\n")).collect();
        format!("grants:\n{items}")
    };
    format!(
        "schema_version: 2\nname: Entries\nteam: core\nkey: ref\ncolumns:\n  - id: ref\n    type: text\n    required: true\n{granted}"
    )
}

/// `flow` (core): `make` (seat-maker) declares `entries` and hands its
/// output to side/other under a review by `reviewer`; `other` (side) has
/// one step.
fn project(reviewer: &str, grants: &[&str]) -> tempfile::TempDir {
    let flow = format!(
        "schema_version: 2\nname: Flow\nteam: core\nsteps:\n  - id: make\n    seat: seat-maker\n    instruction: Make the work from the entries.\n    table: entries\n    handoff:\n      to: side/other\n      payload: output\n      review:\n        seat: {reviewer}\n        max_returns: 2\n"
    );
    let other = "schema_version: 2\nname: Other\nteam: side\nsteps:\n  - id: take\n    seat: seat-taker\n    instruction: Take the work.\n";
    let table = table(grants);
    project_with(&[
        ("company.yaml", COMPANY),
        ("seats/seat-maker.md", MAKER),
        ("seats/seat-colleague.md", COLLEAGUE),
        ("seats/seat-away.md", AWAY),
        ("seats/seat-taker.md", TAKER),
        ("tables/entries.yaml", &table),
        (WF, &flow),
        ("workflows/other.yaml", other),
    ])
}

/// The lines of `review:` and of its `seat:` in the flow.
fn review_lines(root: &Path) -> Vec<u32> {
    let text = std::fs::read_to_string(root.join(WF)).unwrap();
    let review = text
        .lines()
        .position(|l| l.trim_start() == "review:")
        .expect("a review line");
    let seat = text
        .lines()
        .enumerate()
        .skip(review)
        .find(|(_, l)| l.trim_start().starts_with("seat:"))
        .map(|(i, _)| i)
        .unwrap();
    vec![review as u32 + 1, seat as u32 + 1]
}

/// The reach warnings: warnings in the flow naming the table.
fn reach_warnings(root: &Path) -> Vec<Finding> {
    let loaded = load(root).unwrap();
    assert!(
        errors(&loaded.findings).is_empty(),
        "no error: {:#?}",
        loaded.findings
    );
    assert!(loaded.snapshot.is_some(), "a warning keeps the snapshot");
    warnings(&loaded.findings)
        .into_iter()
        .filter(|f| f.file == WF && f.message.contains("entries"))
        .cloned()
        .collect()
}

/// Matrix row 7 (validate): a reviewer of team `side`, with no grant to
/// the producer's table of team `core`, is one warning at the review's
/// line naming the table, the reviewer and the missing grant, with a fix
/// naming both ways out.
#[test]
fn an_ungranted_reviewer_of_the_producers_table_is_a_warning() {
    let dir = project("seat-away", &[]);
    let root = dir.path();
    let found = reach_warnings(root);
    assert_eq!(found.len(), 1, "one warning: {found:#?}");
    let w = &found[0];
    assert_eq!(w.severity, Severity::Warning);
    assert!(review_lines(root).contains(&w.line), "{w:#?}");
    for needed in ["entries", "seat-away", "grant"] {
        assert!(w.message.contains(needed), "names `{needed}`: {w:#?}");
    }
    assert!(w.fix.contains("grant"), "the fix names the grant: {w:#?}");
    assert!(
        w.fix.contains("core") || w.fix.contains("reviewer"),
        "the fix names a same-team reviewer: {w:#?}"
    );
}

/// No warning when the table grants the reviewer's team, or when the
/// reviewer is of the table's team.
#[test]
fn a_granted_or_same_team_reviewer_gives_no_warning() {
    let dir = project("seat-away", &["side"]);
    assert!(reach_warnings(dir.path()).is_empty(), "granted");
    let dir = project("seat-colleague", &[]);
    assert!(reach_warnings(dir.path()).is_empty(), "same team");
}
