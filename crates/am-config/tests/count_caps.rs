//! Epic 4 story 31, "Call and step caps have safe defaults that are on"
//! (RULE-11, AD-9, DR-324): a workflow's `caps:` gains two counts per run,
//! `max_calls_per_run` (1 to 10,000; default 200) and `max_steps_per_run`
//! (1 to 1,000; default 100). A workflow with no `caps:`, or a `caps:`
//! without them, gets the defaults; there is no value that switches them
//! off.
//!
//! The API pinned here (tester, 2026-12-13): `Caps::max_calls_per_run:
//! u32`, `Caps::max_steps_per_run: u32`; `Caps::default()` holds the
//! defaults (`am_domain::run_caps`). Written before the fields exist.
#![forbid(unsafe_code)]

mod common;

use am_config::Caps;
use common::{errors, findings, project_with, snapshot};

const SEAT: (&str, &str) = (
    "seats/first.md",
    "---\nschema_version: 2\nname: First\nrole: Writer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nWrite it.\n",
);

const WF: &str = "workflows/flow.yaml";

const STEPS: &str = "steps:\n  - id: draft\n    seat: first\n    instruction: Write it.\n";

fn flow(caps: &str) -> tempfile::TempDir {
    let text = format!("schema_version: 2\nname: Flow\nteam: core\n{caps}{STEPS}");
    project_with(&[SEAT, (WF, &text)])
}

fn caps_of(dir: &tempfile::TempDir) -> Caps {
    let snap = snapshot(dir.path());
    snap.workflows()["flow"].caps.clone().unwrap_or_default()
}

#[test]
fn the_default_caps_are_two_hundred_calls_and_one_hundred_steps() {
    let d = Caps::default();
    assert_eq!(d.max_calls_per_run, 200);
    assert_eq!(d.max_steps_per_run, 100);
    assert_eq!(d.per_run, None);
    assert_eq!(
        d.max_calls_per_run,
        am_domain::run_caps::DEFAULT_MAX_CALLS_PER_RUN
    );
    assert_eq!(
        d.max_steps_per_run,
        am_domain::run_caps::DEFAULT_MAX_STEPS_PER_RUN
    );
}

#[test]
fn a_workflow_without_caps_gets_the_defaults() {
    let dir = flow("");
    let caps = caps_of(&dir);
    assert_eq!(caps.max_calls_per_run, 200);
    assert_eq!(caps.max_steps_per_run, 100);
}

#[test]
fn a_caps_block_without_the_counts_gets_the_defaults() {
    let dir = flow("caps:\n  per_run: 2\n");
    let caps = caps_of(&dir);
    assert_eq!(caps.per_run, Some(2_000_000));
    assert_eq!(caps.max_calls_per_run, 200);
    assert_eq!(caps.max_steps_per_run, 100);
}

#[test]
fn configured_counts_replace_the_defaults() {
    let dir = flow("caps:\n  max_calls_per_run: 50\n  max_steps_per_run: 7\n");
    let caps = caps_of(&dir);
    assert_eq!(caps.max_calls_per_run, 50);
    assert_eq!(caps.max_steps_per_run, 7);
    let dir = flow("caps:\n  max_calls_per_run: 10000\n  max_steps_per_run: 1000\n");
    let caps = caps_of(&dir);
    assert_eq!(caps.max_calls_per_run, 10_000);
    assert_eq!(caps.max_steps_per_run, 1_000);
}

#[test]
fn a_count_out_of_its_range_or_not_a_whole_number_is_refused() {
    for (caps, key) in [
        ("caps:\n  max_calls_per_run: 0\n", "max_calls_per_run"),
        ("caps:\n  max_calls_per_run: 10001\n", "max_calls_per_run"),
        ("caps:\n  max_calls_per_run: many\n", "max_calls_per_run"),
        ("caps:\n  max_calls_per_run: 2.5\n", "max_calls_per_run"),
        ("caps:\n  max_steps_per_run: 0\n", "max_steps_per_run"),
        ("caps:\n  max_steps_per_run: 1001\n", "max_steps_per_run"),
        ("caps:\n  max_steps_per_run: -1\n", "max_steps_per_run"),
    ] {
        let dir = flow(caps);
        let found = findings(dir.path());
        let errs = errors(&found);
        assert!(
            errs.iter().any(|f| f.file == WF && f.message.contains(key)),
            "{caps}: {found:#?}"
        );
    }
}

#[test]
fn a_null_count_does_not_switch_the_cap_off() {
    let dir = flow("caps:\n  max_calls_per_run:\n  max_steps_per_run: null\n");
    let found = findings(dir.path());
    let errs = errors(&found);
    assert!(
        errs.iter()
            .any(|f| f.file == WF && f.message.contains("max_calls_per_run")),
        "{found:#?}"
    );
    assert!(
        errs.iter()
            .any(|f| f.file == WF && f.message.contains("max_steps_per_run")),
        "{found:#?}"
    );
}
