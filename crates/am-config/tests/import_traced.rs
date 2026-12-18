//! Story 4.40 (owner, PR 220 Q4, 2026-12-18; AD-15, AD-16, AD-21, AD-34,
//! AD-39, AD-41): an import plan also names every workflow outside the
//! import that reads what it replaces beyond workflows, seats, skills and
//! MCP servers (story 4.38): a step that writes an imported table, a
//! workflow whose seat's team owns or is granted it, a step that validates
//! against an imported schema, a step that reads an imported Source, and a
//! workflow running a seat of a team the import merges with other
//! settings. A dashboard pauses nothing (it has no schedule or trigger),
//! but the dashboards an import brings or that show a table it brings are
//! listed with why, and the fingerprint covers that list too.
//!
//! The pinned API:
//!
//! ```text
//! am_config::department::ShownDashboard { dashboard: String, why: String }
//! ImportPlan.dashboards_shown: Vec<ShownDashboard>     // sorted by dashboard
//! ```
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use am_config::department::{ImportPlan, plan_import};

const PROJECT: &str = "fixtures/projects/import-outside";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy(dir: &tempfile::TempDir) -> PathBuf {
    let root = dir.path().join("project");
    am_testkit::copy_tree(&repo().join(PROJECT), &root);
    root.canonicalize().unwrap()
}

/// The project's files at `paths`, each with its first `"description":`
/// or `description:` text edited, as an import's files.
fn edited(root: &Path, paths: &[&str]) -> BTreeMap<String, Vec<u8>> {
    paths
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(root.join(path)).unwrap();
            let changed = if path.ends_with(".json") {
                text.replacen(
                    "\"type\": \"string\"",
                    "\"type\": \"string\", \"minLength\": 1",
                    1,
                )
            } else {
                text.replacen("description: ", "description: Imported. ", 1)
            };
            assert_ne!(changed, text, "{path} was edited");
            (path.to_string(), changed.into_bytes())
        })
        .collect()
}

fn plan(root: &Path, files: &BTreeMap<String, Vec<u8>>) -> ImportPlan {
    let p = plan_import(root, files).unwrap_or_else(|e| panic!("{e}"));
    assert!(p.can_apply(), "{:#?}", p.errors);
    p
}

fn named(plan: &ImportPlan) -> Vec<&str> {
    plan.outside_paused
        .iter()
        .map(|o| o.workflow.as_str())
        .collect()
}

fn why<'p>(plan: &'p ImportPlan, workflow: &str) -> &'p str {
    &plan
        .outside_paused
        .iter()
        .find(|o| o.workflow == workflow)
        .unwrap_or_else(|| panic!("{workflow} is not named: {:#?}", plan.outside_paused))
        .why
}

fn shown(plan: &ImportPlan) -> Vec<&str> {
    plan.dashboards_shown
        .iter()
        .map(|d| d.dashboard.as_str())
        .collect()
}

#[test]
fn an_imported_table_names_its_writer_and_the_workflows_of_the_teams_that_read_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let p = plan(&root, &edited(&root, &["tables/tally.yaml"]));
    assert_eq!(
        named(&p),
        vec!["kept", "sided"],
        "the writer (owning team) and the granted team's workflow; nothing else"
    );
    assert!(why(&p, "kept").contains("tally"), "{}", why(&p, "kept"));
    let side = why(&p, "sided");
    assert!(
        side.contains("tally") && side.contains("side"),
        "names the table and the granted team: {side}"
    );
    assert_eq!(shown(&p), vec!["board"], "the board shows the table");
    let board = &p.dashboards_shown[0].why;
    assert!(board.contains("tally"), "{board}");
}

#[test]
fn an_imported_schema_names_the_workflow_whose_step_validates_against_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let p = plan(&root, &edited(&root, &["schemas/shape.json"]));
    assert_eq!(named(&p), vec!["shaped"]);
    let w = why(&p, "shaped");
    assert!(w.contains("shape") && w.contains("schema"), "{w}");
    assert!(p.dashboards_shown.is_empty());
}

#[test]
fn an_imported_source_names_the_workflow_whose_step_reads_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let p = plan(&root, &edited(&root, &["sources/inbox.yaml"]));
    assert_eq!(named(&p), vec!["fed"]);
    let w = why(&p, "fed");
    assert!(w.contains("inbox") && w.contains("Source"), "{w}");
}

#[test]
fn a_team_the_import_merges_with_other_settings_names_the_workflows_of_its_seats() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let company = "schema_version: 2\nteams:\n  - id: side\n    name: Side team, renamed\n";
    let p = plan(
        &root,
        &BTreeMap::from([("company.yaml".to_string(), company.as_bytes().to_vec())]),
    );
    assert_eq!(named(&p), vec!["sided"]);
    let w = why(&p, "sided");
    assert!(w.contains("side") && w.contains("team"), "{w}");

    // The same team, unchanged: nothing merged with other settings.
    let same = "schema_version: 2\nteams:\n  - id: side\n    name: Side team\n";
    let q = plan(
        &root,
        &BTreeMap::from([("company.yaml".to_string(), same.as_bytes().to_vec())]),
    );
    assert!(q.outside_paused.is_empty(), "{:#?}", q.outside_paused);
}

#[test]
fn an_imported_dashboard_pauses_nothing_and_is_listed() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let p = plan(&root, &edited(&root, &["dashboards/board.yaml"]));
    assert!(p.outside_paused.is_empty(), "{:#?}", p.outside_paused);
    assert_eq!(shown(&p), vec!["board"]);
}

#[test]
fn the_fingerprint_covers_the_dashboards_listed() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let p = plan(&root, &edited(&root, &["dashboards/board.yaml"]));
    let mut without = p.clone();
    without.dashboards_shown.clear();
    assert_ne!(p.fingerprint(), without.fingerprint());
}

#[test]
fn the_earlier_imports_trace_nothing_new() {
    // Story 4.38's import (the landing workflow and the brought seat) still
    // names exactly its five workflows and lists no dashboard.
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let p = plan(
        &root,
        &edited(&root, &["workflows/landing.yaml", "seats/brought.md"]),
    );
    assert_eq!(
        named(&p),
        vec!["fanned", "passer", "reviewed", "soloist", "starter"]
    );
    assert!(p.dashboards_shown.is_empty());
}
