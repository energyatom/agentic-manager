//! Story 4.32 (4.7b; AD-36, AD-39): a workflow step reads a Local
//! Repository Source's records through `inputs: [source:<id>]`.
//!
//! On copies of `fixtures/projects/drop-folder` (seat `keeper` owns the
//! Sources `drops`, `kept` and `tabled`; workflow `consume` reads
//! `drops`):
//!
//! - the step's `inputs` reach `Step::sources`;
//! - an unknown Source, a Source of another seat, a Source that writes a
//!   table, a Source of another type, an input that is not `source:<id>`,
//!   and an input on a gate step are each an error naming the step.
#![forbid(unsafe_code)]

mod common;

use am_config::Severity;
use common::*;

const WF: &str = "workflows/consume.yaml";

fn errors_of(root: &std::path::Path) -> Vec<String> {
    findings(root)
        .into_iter()
        .filter(|f| f.severity == Severity::Error)
        .map(|f| format!("{}:{}: {}", f.file, f.line, f.message))
        .collect()
}

#[test]
fn a_step_names_the_sources_it_reads() {
    let dir = copy_of("drop-folder");
    assert!(
        errors_of(dir.path()).is_empty(),
        "{:#?}",
        errors_of(dir.path())
    );
    let snap = snapshot(dir.path());
    let step = &snap.workflows()["consume"].steps[0];
    assert_eq!(step.sources, vec!["drops".to_string()]);
}

fn refused(edit_to: &str, words: &[&str]) {
    let dir = copy_of("drop-folder");
    edit(dir.path(), WF, "      - source:drops", edit_to);
    let errors = errors_of(dir.path());
    let hit: Vec<&String> = errors
        .iter()
        .filter(|e| e.starts_with(WF) && words.iter().all(|w| e.contains(w)))
        .collect();
    assert_eq!(hit.len(), 1, "{edit_to}: {errors:#?}");
}

#[test]
fn an_unknown_source_is_refused() {
    refused("      - source:nowhere", &["nowhere"]);
}

#[test]
fn a_source_that_writes_a_table_is_refused() {
    refused("      - source:tabled", &["tabled", "table"]);
}

#[test]
fn an_input_that_is_not_a_source_is_refused() {
    refused("      - table:items", &["source:<id>"]);
}

#[test]
fn a_source_of_another_seat_is_refused() {
    let dir = copy_of("drop-folder");
    write(
        dir.path(),
        "seats/other.md",
        "---\nschema_version: 2\nname: Other\nrole: Researcher\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nAnother seat.\n",
    );
    edit(dir.path(), WF, "    seat: keeper", "    seat: other");
    let errors = errors_of(dir.path());
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with(WF) && e.contains("drops") && e.contains("keeper")),
        "{errors:#?}"
    );
}

#[test]
fn a_gate_step_reads_no_source() {
    let dir = copy_of("drop-folder");
    edit(
        dir.path(),
        WF,
        "    instruction: Summarise in one line what was dropped.",
        "    instruction: Summarise in one line what was dropped.\n    gate: review",
    );
    let errors = errors_of(dir.path());
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with(WF) && e.contains("gate") && e.contains("inputs")),
        "{errors:#?}"
    );
}

/// Review round 1, item 5 (until story 4.9): a step that reads records
/// runs on a seat granted no tool that could send data off this Mac. Web
/// search, the Browse tools, an MCP tool and `ask_seat` are each an error
/// naming the step and story 4.9; the local built-ins are not.
#[test]
fn a_reading_seat_has_no_tool_that_leaves_this_mac() {
    for (capability, word) in [
        (
            "web_search:\n    on: true\n    provider: builtin",
            "web_search",
        ),
        ("browse:\n    on: true", "read_url"),
        ("handoff_ask:\n    on: true", "ask_seat"),
    ] {
        let dir = copy_of("drop-folder");
        edit(
            dir.path(),
            "seats/keeper.md",
            "team: core\n",
            &format!("team: core\ncapabilities:\n  {capability}\n"),
        );
        let errors = errors_of(dir.path());
        let hit: Vec<&String> = errors
            .iter()
            .filter(|e| e.starts_with(WF) && e.contains("4.9") && e.contains(word))
            .collect();
        assert_eq!(hit.len(), 1, "{capability}: {errors:#?}");
    }
    // The local built-ins are kept.
    let dir = copy_of("drop-folder");
    edit(
        dir.path(),
        "seats/keeper.md",
        "team: core\n",
        "team: core\ncapabilities:\n  calculate:\n    on: true\n",
    );
    assert!(
        errors_of(dir.path()).is_empty(),
        "{:#?}",
        errors_of(dir.path())
    );
}
