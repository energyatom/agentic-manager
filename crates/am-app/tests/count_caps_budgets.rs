//! Epic 4 story 31 (RULE-11, AD-9, DR-324): the caps a run reserves under
//! come from the project's config, and every workflow gets its call and
//! step count caps, from its `caps:` when set, else the defaults (200 calls
//! and 100 step attempts per run). Read through `project_budgets`, the
//! source the server's budgets route and the run's money share
//! (`prices::budgets`).
//!
//! Written before the fields exist (tester, 2026-12-13).
#![forbid(unsafe_code)]

use std::path::Path;

use am_store::WorkflowCaps;

const COMPANY: &str = "schema_version: 2\nname: Small Project\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n";

const SEAT: &str = "---\nschema_version: 2\nname: First\nrole: Writer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nWrite it.\n";

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn workflow(id: &str, caps: &str) -> String {
    format!(
        "schema_version: 2\nname: Flow {id}\nteam: core\n{caps}steps:\n  - id: draft\n    seat: first\n    instruction: Write it.\n"
    )
}

#[test]
fn every_workflow_gets_its_count_caps_or_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "company.yaml", COMPANY);
    write(root, "seats/first.md", SEAT);
    write(root, "workflows/plain.yaml", &workflow("plain", ""));
    write(
        root,
        "workflows/money.yaml",
        &workflow("money", "caps:\n  per_run: 2\n"),
    );
    write(
        root,
        "workflows/tight.yaml",
        &workflow(
            "tight",
            "caps:\n  max_calls_per_run: 12\n  max_steps_per_run: 4\n",
        ),
    );

    let (budgets, _currency, _week, _month) =
        am_app::budgets::project_budgets(root, "2026-11-24T10:00:00Z".parse().unwrap())
            .expect("the config loads");

    let plain = budgets
        .workflows
        .get("plain")
        .expect("a workflow without caps still gets its count caps");
    assert_eq!(plain.max_calls, 200);
    assert_eq!(plain.max_steps, 100);
    assert_eq!(plain.per_run, None);
    let money = &budgets.workflows["money"];
    assert_eq!(money.per_run, Some(2_000_000));
    assert_eq!((money.max_calls, money.max_steps), (200, 100));
    let tight = &budgets.workflows["tight"];
    assert_eq!((tight.max_calls, tight.max_steps), (12, 4));

    // A call of `tight` reserves under its own counts.
    let call = budgets.call_caps("tight", "first", "2026-11".into());
    assert_eq!(call.max_calls, Some(12));
    assert_eq!(call.max_steps, Some(4));
    // A workflow the config does not name still has the defaults.
    let other = budgets.call_caps("elsewhere", "first", "2026-11".into());
    assert_eq!(other.max_calls, Some(200));
    assert_eq!(other.max_steps, Some(100));
    assert_eq!(WorkflowCaps::default().max_calls, 200);
}
