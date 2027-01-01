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
//!     imported_workflows: &BTreeSet<String>,
//!     reached_seats: &BTreeMap<String, String>)   // seat -> what it brings, in words
//!     -> Vec<OutsidePause>
//! ```
//!
//! Round 1 of PR 220: a seat is reached when the import brings it, when it
//! attaches a skill the import brings, or when it uses a tool of an MCP
//! server the import replaces with other settings.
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

/// Epic org-seats-ui story 11, review round 1: a gate's line says whether a
/// person or an AI decides it, and that can change with no write, seed or
/// widening of the import changing.
#[test]
fn the_fingerprint_covers_who_decides_each_review_gate() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let mut p = plan(&root, &import_of(&root));
    let gate = |who: &str| {
        vec![format!(
            "flow/check: a review gate decided by seat x, {who}"
        )]
    };
    p.review_gates = gate("a person");
    let person = p.fingerprint();
    p.review_gates = gate("an AI seat");
    assert_ne!(p.fingerprint(), person);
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
    let found = outside_reach(&graph, &set(&["c"]), &BTreeMap::new());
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
    let reached = BTreeMap::from([("in".to_string(), "the imported seat in".to_string())]);
    let found: Vec<OutsidePause> = outside_reach(&graph, &set(&[]), &reached);
    let ids: Vec<&str> = found.iter().map(|o| o.workflow.as_str()).collect();
    assert_eq!(ids, vec!["branch", "chain", "review", "step"]);
    assert!(found.iter().all(|o| !o.why.is_empty()));
    assert!(
        found[3].why.contains("the imported seat in"),
        "the seat's words are kept: {}",
        found[3].why
    );
}

/// Round 1 (1): an outside seat that attaches a skill the import brings
/// runs imported instructions, so a workflow running that seat is named.
#[test]
fn a_workflow_whose_seat_attaches_an_imported_skill_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let p = plan(&root, &skill_import(&root));
    assert_eq!(named(&p), vec!["practiced"]);
    let w = why(&p, "practiced");
    assert!(
        w.contains("skilled") && w.contains("checklist"),
        "names the seat and the skill: {w}"
    );
}

/// Round 1 (3): an import that replaces an MCP server with other settings
/// reaches every outside seat that uses one of its tools. A server the
/// import only adds reaches no outside seat: a seat naming a tool of a
/// server the project does not declare fails validation, so no such
/// project gets to apply.
#[test]
fn a_workflow_whose_seat_uses_a_replaced_mcp_server_is_named_and_an_added_one_names_none() {
    let dir = tempfile::tempdir().unwrap();
    let root = copy(&dir);
    let tools = std::fs::read_to_string(root.join("tools.yaml")).unwrap();
    let replaced = tools.replace("127.0.0.1:8931", "127.0.0.1:8932");
    assert_ne!(replaced, tools);
    let p = plan(
        &root,
        &BTreeMap::from([("tools.yaml".to_string(), replaced.into_bytes())]),
    );
    assert_eq!(named(&p), vec!["plugged"]);
    let w = why(&p, "plugged");
    assert!(w.contains("tooled") && w.contains("ledger"), "{w}");

    let added = format!(
        "{tools}  - id: abacus\n    transport: http\n    url: http://127.0.0.1:8933\n    version: 1.0.0\n    network: none\n    tools:\n      - name: add_up\n        class: read\n"
    );
    let q = plan(
        &root,
        &BTreeMap::from([("tools.yaml".to_string(), added.into_bytes())]),
    );
    assert!(q.outside_paused.is_empty(), "{:#?}", q.outside_paused);
}

/// The project's checklist skill, its text edited, as an import's files.
fn skill_import(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let path = "skills/checklist/SKILL.md".to_string();
    let text = std::fs::read_to_string(root.join(&path)).unwrap();
    let edited = format!("{text}Then check it again.\n");
    BTreeMap::from([(path, edited.into_bytes())])
}
