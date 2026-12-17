//! Story 4.38 (owner, PR 218 Q11; AD-15, AD-16, AD-41, AD-44): an import
//! plan names every workflow outside the import that runs what the import
//! brings, so the apply pauses its triggers too: one that hands off to an
//! imported workflow, directly or through a chain of hand-offs; one that
//! runs an imported seat in a step, a fan-out branch or a hand-off review.
//! A workflow that only starts when an imported workflow completes, and one
//! that touches nothing imported, are not named. The reach ends on a cyclic
//! hand-off graph. The plan's fingerprint covers the list.
//!
//! The pinned API:
//!
//! ```text
//! am_config::department::OutsidePause { workflow: String, why: String }
//! ImportPlan.outside_paused: Vec<OutsidePause>        // sorted by workflow
//! am_config::department::WorkflowUses { hand_offs: Vec<(String, String)>,
//!                                       seats: Vec<(String, String, SeatUse)> }
//! am_config::department::SeatUse { Step, Branch, Review }
//! am_config::department::outside_reach(&BTreeMap<String, WorkflowUses>,
//!     imported_workflows: &BTreeSet<String>, imported_seats: &BTreeSet<String>)
//!     -> Vec<OutsidePause>
//! ```
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use am_config::department::{
    ImportPlan, OutsidePause, SeatUse, WorkflowUses, outside_reach, plan_import,
};

const PROJECT: &str = "fixtures/projects/import-outside";
const IMPORTED_WORKFLOW: &str = "landing";
const IMPORTED_SEAT: &str = "brought";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy(dir: &tempfile::TempDir) -> PathBuf {
    let root = dir.path().join("project");
    am_testkit::copy_tree(&repo().join(PROJECT), &root);
    root.canonicalize().unwrap()
}

/// The project's landing workflow and brought seat, each description
/// edited, as an import's files.
fn import_of(root: &Path) -> BTreeMap<String, Vec<u8>> {
    [
        format!("workflows/{IMPORTED_WORKFLOW}.yaml"),
        format!("seats/{IMPORTED_SEAT}.md"),
    ]
    .into_iter()
    .map(|path| {
        let text = std::fs::read_to_string(root.join(&path)).unwrap();
        let edited = text.replacen("description: ", "description: Imported. ", 1);
        assert_ne!(edited, text, "{path} has a description");
        (path, edited.into_bytes())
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

#[test]
fn the_fixture_project_loads_with_no_error() {
    let loaded = am_config::load(&repo().join(PROJECT)).unwrap();
    let errors: Vec<_> = loaded
        .findings
        .iter()
        .filter(|f| f.severity == am_config::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(loaded.snapshot.is_some());
}

#[test]
fn the_plan_names_every_outside_workflow_that_reaches_the_import_and_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let p = plan(&root, &import_of(&root));
    assert_eq!(
        named(&p),
        vec!["fanned", "passer", "reviewed", "soloist", "starter"],
        "sorted; the imported workflow itself, the trailer and the loner are not named"
    );
    assert!(
        why(&p, "passer").contains(IMPORTED_WORKFLOW),
        "direct hand-off"
    );
    let a = why(&p, "starter");
    assert!(a.contains("passer"), "the chain names its next hop: {a}");
    let fan = why(&p, "fanned");
    assert!(
        fan.contains(IMPORTED_SEAT) && fan.contains("fan-out"),
        "a fan-out branch: {fan}"
    );
    assert!(why(&p, "soloist").contains(IMPORTED_SEAT));
    let review = why(&p, "reviewed");
    assert!(
        review.contains(IMPORTED_SEAT) && review.contains("review"),
        "{review}"
    );
}

#[test]
fn an_import_of_the_seat_alone_names_only_the_workflows_that_run_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let files: BTreeMap<String, Vec<u8>> = import_of(&root)
        .into_iter()
        .filter(|(k, _)| k.starts_with("seats/"))
        .collect();
    let p = plan(&root, &files);
    assert_eq!(named(&p), vec!["fanned", "reviewed", "soloist"]);
}

#[test]
fn the_fingerprint_covers_the_list_and_is_unchanged_when_nothing_outside_is_reached() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let files = import_of(&root);
    let p = plan(&root, &files);
    let mut without = p.clone();
    without.outside_paused.clear();
    assert_ne!(
        p.fingerprint(),
        without.fingerprint(),
        "the token is bound to the list shown"
    );
    let mut other = p.clone();
    other.outside_paused.pop();
    assert_ne!(p.fingerprint(), other.fingerprint());

    // An import that no outside workflow reaches: a seat no workflow runs.
    let path = "seats/spare.md".to_string();
    let text = std::fs::read_to_string(root.join(&path)).unwrap();
    let only = BTreeMap::from([(
        path,
        text.replacen("description: ", "description: X. ", 1)
            .into_bytes(),
    )]);
    let q = plan(&root, &only);
    assert!(q.outside_paused.is_empty(), "{:#?}", q.outside_paused);
}

fn uses(hand_offs: &[(&str, &str)], seats: &[(&str, &str, SeatUse)]) -> WorkflowUses {
    WorkflowUses {
        hand_offs: hand_offs
            .iter()
            .map(|(s, t)| (s.to_string(), t.to_string()))
            .collect(),
        seats: seats
            .iter()
            .map(|(s, x, u)| (s.to_string(), x.to_string(), *u))
            .collect(),
    }
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_reach_ends_on_a_cyclic_hand_off_graph() {
    // x hands off to y, y to x and to the imported c; p hands off into the
    // cycle; q and r hand off to each other and reach nothing imported;
    // c hands off to x (the imported workflow is never named).
    let graph = BTreeMap::from([
        ("x".to_string(), uses(&[("s1", "y")], &[])),
        ("y".to_string(), uses(&[("s1", "x"), ("s2", "c")], &[])),
        ("p".to_string(), uses(&[("s1", "x")], &[])),
        ("q".to_string(), uses(&[("s1", "r")], &[])),
        ("r".to_string(), uses(&[("s1", "q")], &[])),
        ("c".to_string(), uses(&[("s1", "x")], &[])),
        ("self".to_string(), uses(&[("s1", "self")], &[])),
    ]);
    let found = outside_reach(&graph, &set(&["c"]), &set(&[]));
    let ids: Vec<&str> = found.iter().map(|o| o.workflow.as_str()).collect();
    assert_eq!(ids, vec!["p", "x", "y"]);
}

#[test]
fn every_seat_use_is_found_and_the_first_reason_is_kept() {
    let graph = BTreeMap::from([
        (
            "step".to_string(),
            uses(&[], &[("s1", "in", SeatUse::Step)]),
        ),
        (
            "branch".to_string(),
            uses(
                &[],
                &[
                    ("s1", "other", SeatUse::Branch),
                    ("s1", "in", SeatUse::Branch),
                ],
            ),
        ),
        (
            "review".to_string(),
            uses(&[("s1", "elsewhere")], &[("s1", "in", SeatUse::Review)]),
        ),
        (
            "none".to_string(),
            uses(&[("s1", "elsewhere")], &[("s1", "other", SeatUse::Step)]),
        ),
        ("chain".to_string(), uses(&[("s1", "branch")], &[])),
    ]);
    let found: Vec<OutsidePause> = outside_reach(&graph, &set(&[]), &set(&["in"]));
    let ids: Vec<&str> = found.iter().map(|o| o.workflow.as_str()).collect();
    assert_eq!(ids, vec!["branch", "chain", "review", "step"]);
    assert!(found.iter().all(|o| !o.why.is_empty()));
}
