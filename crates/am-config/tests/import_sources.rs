//! Story 12.27 (DR-564; AD-15, AD-18, AD-39): an import plan also names, in
//! `outside_paused`, every Source outside the import that has a schedule and
//! whose owner seat or table the import brings, as the workflow
//! `source:<id>` its schedule goes by. A Source without a schedule, one the
//! import brings itself and one it does not touch are not named. The
//! fingerprint covers the list, so a Source that gains a schedule after the
//! person read the plan makes another plan.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use am_config::department::{ImportPlan, plan_import};

const PROJECT: &str = "fixtures/projects/import-outside";
const TRIGGER: &str = "trigger:\n  schedule:\n    cron: \"0 8 * * 2\"\n";
const RECORDS: &str = "output:\n  records: true\n";
const TALLY: &str = "output:\n  table: tally\n  key: ref\n  mapping:\n    ref: ref\n";

fn source(owner: &str, rest: &[&str]) -> String {
    format!(
        "schema_version: 2\nname: A Source\ndescription: Loads files.\ntype: local-repository\nowner_seat: {owner}\n{}",
        rest.concat()
    )
}

/// The fixture project with four more Sources: `owned` (the seat spare's),
/// `stored` (into the table tally) and `apart` (neither), each with a
/// schedule, and `idle` (the seat spare's, into tally) without one.
fn project(dir: &tempfile::TempDir) -> PathBuf {
    let root = dir.path().join("project");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(PROJECT);
    am_testkit::copy_tree(&fixture, &root);
    for (id, text) in [
        ("owned", source("spare", &[RECORDS, TRIGGER])),
        ("stored", source("worker", &[TALLY, TRIGGER])),
        ("apart", source("worker", &[RECORDS, TRIGGER])),
        ("idle", source("spare", &[TALLY])),
    ] {
        std::fs::write(root.join(format!("sources/{id}.yaml")), text).unwrap();
    }
    root.canonicalize().unwrap()
}

/// The project's files at `paths`, each with its description edited.
fn edited(root: &Path, paths: &[&str]) -> BTreeMap<String, Vec<u8>> {
    paths
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(root.join(path)).unwrap();
            let changed = text.replacen("description: ", "description: Imported. ", 1);
            assert_ne!(changed, text, "{path} was edited");
            (path.to_string(), changed.into_bytes())
        })
        .collect()
}

fn plan(root: &Path, paths: &[&str]) -> ImportPlan {
    let p = plan_import(root, &edited(root, paths)).unwrap_or_else(|e| panic!("{e}"));
    assert!(p.can_apply(), "{:#?}", p.errors);
    p
}

/// The Sources named: (workflow id, why).
fn sources(p: &ImportPlan) -> Vec<(&str, &str)> {
    p.outside_paused
        .iter()
        .filter(|o| o.workflow.starts_with("source:"))
        .map(|o| (o.workflow.as_str(), o.why.as_str()))
        .collect()
}

#[test]
fn a_replaced_owner_seat_names_the_outside_source_with_a_schedule() {
    let dir = tempfile::tempdir().unwrap();
    let p = plan(&project(&dir), &["seats/spare.md"]);
    assert_eq!(
        sources(&p),
        [("source:owned", "its owner seat is the imported seat spare")]
    );
    assert_eq!(p.outside_paused.len(), 1, "{:#?}", p.outside_paused);
}

#[test]
fn a_replaced_table_names_the_outside_source_that_loads_into_it() {
    let dir = tempfile::tempdir().unwrap();
    let p = plan(&project(&dir), &["tables/tally.yaml"]);
    assert_eq!(
        sources(&p),
        [("source:stored", "it loads into the imported table tally")]
    );
    let all: Vec<&str> = p
        .outside_paused
        .iter()
        .map(|o| o.workflow.as_str())
        .collect();
    assert_eq!(all, ["kept", "sided", "source:stored"], "sorted");
}

#[test]
fn a_source_reached_both_ways_is_named_once_with_both_reasons() {
    let dir = tempfile::tempdir().unwrap();
    let p = plan(&project(&dir), &["seats/worker.md", "tables/tally.yaml"]);
    assert_eq!(
        sources(&p),
        [
            ("source:apart", "its owner seat is the imported seat worker"),
            (
                "source:stored",
                "its owner seat is the imported seat worker and it loads into the imported table tally"
            ),
        ]
    );
}

#[test]
fn an_import_that_touches_neither_names_no_source() {
    let dir = tempfile::tempdir().unwrap();
    let p = plan(&project(&dir), &["dashboards/board.yaml"]);
    assert!(p.outside_paused.is_empty(), "{:#?}", p.outside_paused);
}

/// The apply pauses a Source the import brings already (story 12.26).
#[test]
fn a_source_the_import_brings_is_not_an_outside_one() {
    let dir = tempfile::tempdir().unwrap();
    let p = plan(&project(&dir), &["seats/spare.md", "sources/owned.yaml"]);
    assert!(sources(&p).is_empty(), "{:#?}", p.outside_paused);
}

#[test]
fn a_source_that_gains_a_schedule_makes_another_plan() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(&dir);
    let before = plan(&root, &["seats/spare.md"]);
    let idle = root.join("sources/idle.yaml");
    std::fs::write(&idle, source("spare", &[TALLY, TRIGGER])).unwrap();
    let after = plan(&root, &["seats/spare.md"]);
    let ids: Vec<&str> = sources(&after).iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, ["source:idle", "source:owned"]);
    assert_ne!(before.fingerprint(), after.fingerprint());
}
