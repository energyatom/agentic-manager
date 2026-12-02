//! Epic 3 story 15 in am-config (AD-41, AD-44's hand-off half, AD-35;
//! DR-013's share for 3.15; plan V1 to V9, Decision 1, Decision 2, Decision 5, Decision 11, Decision 13; owner
//! Q3): a step's `handoff:` is parsed and checked when the project loads,
//! each refusal a finding with its file, line and fix.
//!
//! ```yaml
//! - id: produce
//!   seat: seat-a
//!   instruction: …
//!   document: summary-note
//!   handoff:
//!     to: core/flow/next-step     # <team>/<workflow>/<step>: the sending
//!                                 # workflow's next step; or <team>/<workflow>:
//!                                 # another workflow (its first step)
//!     payload: document:summary-note   # output | document:<the step's own
//!                                      # document> | rows:<the step's own table>
//!     review: { … }               # epic 3 story 16: checked in review_validate.rs
//! ```
//!
//! - `to` and `payload` are required; every part of `to` is a known config
//!   id and the workflow belongs to the named team. Grammar errors are at
//!   the `to:` or `payload:` line.
//! - Each receiving team (each seat's team of the target step, every
//!   `seats:` entry of a fan-out target, or the target workflow's team)
//!   other than the sending workflow's team must list
//!   `<sending-team>/<sending-workflow>` under `accepts:`; else an error at
//!   the `handoff:` line whose fix names `company.yaml`, the entry and the
//!   team.
//! - A fan-out step, a gate step or a step with `loop_back` declares no
//!   `handoff` (error at the `handoff:` line).
//! - A cycle of workflow hand-offs is an error at the `handoff:` line of
//!   the hand-off that closes it.
//! - `handoff` is no longer a run-graph key (and since story 3.16 nor is
//!   `review`, which lives inside `handoff:`).
//!
//! The API pinned here (the plan's "Names the red-run tests compile
//! against"):
//!
//! ```text
//! Step.handoff: Option<am_config::HandOffDecl>
//! am_config::HandOffDecl { to_team: String, to_workflow: String,
//!     to_step: Option<String>, payload: PayloadDecl,
//!     review: Option<am_config::ReviewDecl>, line: usize }   // story 3.16: was `bool`
//! am_config::PayloadDecl::{Output, Document(String), Rows(String)}
//! ```
//!
//! Generic ids only (AD-23): the sample's ids are read from
//! `fixtures/templates/sample.json` and the copied sample files. Written
//! before the checks exist (tester, 2026-12-02).
#![forbid(unsafe_code)]

mod common;

use std::path::{Path, PathBuf};

use am_config::{Finding, HandOffDecl, PayloadDecl, ReviewDecl, load};
use common::{copy_dir, errors, project_with, snapshot, write};
use serde_json::Value;

const WF: &str = "workflows/flow.yaml";
const OTHER: &str = "workflows/other.yaml";
const AGAIN: &str = "workflows/again.yaml";

/// `company.yaml` with teams `core` and `side`, each with the `accepts`
/// entries given (none written when empty).
fn company(core: &[&str], side: &[&str]) -> String {
    let accepts = |list: &[&str]| -> String {
        if list.is_empty() {
            String::new()
        } else {
            let items: String = list.iter().map(|e| format!("      - {e}\n")).collect();
            format!("    accepts:\n{items}")
        }
    };
    format!(
        "schema_version: 2\nname: Small Project\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n{}  - id: side\n    name: Side team\n{}",
        accepts(core),
        accepts(side)
    )
}

/// A seat file of `team`, with a model (and Tables and Write documents on)
/// unless `model` is false.
fn seat(name: &str, team: &str, model: bool) -> String {
    let body = if model {
        "model:\n  account: local-lmstudio\n  model: example-local\ncapabilities:\n  tables:\n    on: true\n  write_documents:\n    on: true\n"
    } else {
        "description: A person; no model.\n"
    };
    format!(
        "---\nschema_version: 2\nname: {name}\nrole: Analyst\nteam: {team}\n{body}---\nDo the share of the work.\n"
    )
}

/// `seat-a`, `seat-b`, `seat-c` (team `core`), `seat-away`, `seat-yonder`
/// (team `side`) and `seat-person` (core, no model).
fn seat_files() -> Vec<(String, String)> {
    vec![
        ("seats/seat-a.md".into(), seat("Seat A", "core", true)),
        ("seats/seat-b.md".into(), seat("Seat B", "core", true)),
        ("seats/seat-c.md".into(), seat("Seat C", "core", true)),
        ("seats/seat-away.md".into(), seat("Away", "side", true)),
        ("seats/seat-yonder.md".into(), seat("Yonder", "side", true)),
        ("seats/seat-person.md".into(), seat("Person", "core", false)),
    ]
}

const TABLE: (&str, &str) = (
    "tables/entries.yaml",
    "schema_version: 2\nname: Entries\nteam: core\nkey: ref\ncolumns:\n  - id: ref\n    type: text\n    required: true\n",
);

fn workflow(name: &str, team: &str, steps: &str) -> String {
    format!("schema_version: 2\nname: {name}\nteam: {team}\nsteps:\n{steps}")
}

/// One step on one seat with `extra` lines (four-space indented).
fn step(id: &str, seat: &str, extra: &str) -> String {
    format!("  - id: {id}\n    seat: {seat}\n    instruction: Do the {id} work.\n{extra}")
}

/// A `handoff:` block (under a step).
fn handoff(to: &str, payload: &str) -> String {
    format!("    handoff:\n      to: {to}\n      payload: {payload}\n")
}

/// The steps of the side team's `other` workflow and the core team's
/// `again` workflow when a test does not set them.
fn other_steps() -> String {
    step("take", "seat-away", "")
}
fn again_steps() -> String {
    step("redo", "seat-c", "")
}

/// A project: `flow` (core), `other` (side), `again` (core), with the
/// `accepts` lists given.
fn full(flow: &str, other: &str, again: &str, core: &[&str], side: &[&str]) -> tempfile::TempDir {
    let company = company(core, side);
    let flow = workflow("Flow", "core", flow);
    let other = workflow("Other", "side", other);
    let again = workflow("Again", "core", again);
    let seats = seat_files();
    let mut files: Vec<(&str, &str)> = vec![
        ("company.yaml", &company),
        TABLE,
        (WF, &flow),
        (OTHER, &other),
        (AGAIN, &again),
    ];
    files.extend(seats.iter().map(|(p, t)| (p.as_str(), t.as_str())));
    project_with(&files)
}

/// A project whose `flow` holds `steps`; no `accepts` entries.
fn project(steps: &str) -> tempfile::TempDir {
    full(steps, &other_steps(), &again_steps(), &[], &[])
}

fn step_of(root: &Path, workflow: &str, id: &str) -> am_config::Step {
    snapshot(root).workflows()[workflow]
        .steps
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no step {id}"))
        .clone()
}

/// The 1-based line of the first line holding `marker` at or after the
/// first line holding `after`.
fn line_after(root: &Path, file: &str, after: &str, marker: &str) -> u32 {
    let text = std::fs::read_to_string(root.join(file)).unwrap();
    let start = text
        .lines()
        .position(|l| l.contains(after))
        .unwrap_or_else(|| panic!("no `{after}` in {file}:\n{text}"));
    text.lines()
        .enumerate()
        .skip(start)
        .find(|(_, l)| l.contains(marker))
        .map(|(i, _)| i as u32 + 1)
        .unwrap_or_else(|| panic!("no `{marker}` after `{after}` in {file}:\n{text}"))
}

fn line_of(root: &Path, file: &str, marker: &str) -> u32 {
    line_after(root, file, "", marker)
}

/// The project loads with no error and no warning, and gives a snapshot.
fn assert_clean(root: &Path, what: &str) {
    let loaded = load(root).unwrap();
    assert!(
        loaded.findings.is_empty(),
        "{what}: no finding: {:#?}",
        loaded.findings
    );
    assert!(loaded.snapshot.is_some(), "{what}");
}

/// The errors in `file` at one of `lines` naming every one of `words`,
/// each with a fix; asserts at least one, no "unknown key" finding, no
/// story number and no snapshot.
fn refused_at(root: &Path, file: &str, lines: &[u32], words: &[&str], what: &str) -> Vec<Finding> {
    let loaded = load(root).unwrap();
    let hits: Vec<Finding> = errors(&loaded.findings)
        .into_iter()
        .filter(|f| {
            f.file == file && lines.contains(&f.line) && words.iter().all(|w| f.message.contains(w))
        })
        .cloned()
        .collect();
    assert!(
        !hits.is_empty(),
        "{what}: an error at {file}:{lines:?} naming {words:?}; found {:#?}",
        loaded.findings
    );
    for f in &hits {
        assert!(!f.fix.trim().is_empty(), "{what}: a fix: {f:#?}");
    }
    for f in &loaded.findings {
        assert!(
            !f.message.contains("unknown key"),
            "{what}: the keys are known: {f:#?}"
        );
        assert!(
            !f.message.contains("3.15") && !f.message.contains("3.16"),
            "{what}: no story number: {f:#?}"
        );
    }
    assert!(
        loaded.snapshot.is_none(),
        "{what}: an error gives no snapshot"
    );
    hits
}

/// `refused_at` in `flow` at the line holding `marker` after `- id: <step>`.
fn refused(
    dir: &tempfile::TempDir,
    at_step: &str,
    marker: &str,
    words: &[&str],
    what: &str,
) -> Vec<Finding> {
    let root = dir.path();
    let line = line_after(root, WF, &format!("- id: {at_step}"), marker);
    refused_at(root, WF, &[line], words, what)
}

/// Some error at all, and no snapshot (for values the YAML itself cannot
/// place on one marker line).
fn some_error(dir: &tempfile::TempDir, what: &str) {
    let loaded = load(dir.path()).unwrap();
    assert!(
        !errors(&loaded.findings).is_empty(),
        "{what}: refused: {:#?}",
        loaded.findings
    );
    assert!(loaded.snapshot.is_none(), "{what}");
}

fn decl(
    team: &str,
    workflow: &str,
    step: Option<&str>,
    payload: PayloadDecl,
    review: Option<ReviewDecl>,
    line: u32,
) -> HandOffDecl {
    HandOffDecl {
        to_team: team.into(),
        to_workflow: workflow.into(),
        to_step: step.map(str::to_string),
        payload,
        review,
        line: line as usize,
    }
}

// ------------------------------------------------------------ V1: the shape

/// V1 (AD-41): `handoff:` is a mapping of `to` and `payload`, in block or
/// flow style; `review` inside it is parsed (story 3.16; its checks are in
/// review_validate.rs). The parsed declaration holds the declared values and
/// the `handoff:` line, and `handoff` is no longer a run-graph key. A
/// scalar, a missing `to` or `payload`, or another key is an error.
#[test]
fn handoff_is_a_mapping_of_to_and_payload_with_review_reserved() {
    let steps = format!(
        "{}{}",
        step("first", "seat-a", &handoff("core/flow/second", "output")),
        step("second", "seat-b", "")
    );
    let dir = project(&steps);
    let root = dir.path();
    assert_clean(root, "a plain hand-off to the next step");
    let s = step_of(root, "flow", "first");
    assert_eq!(
        s.handoff,
        Some(decl(
            "core",
            "flow",
            Some("second"),
            PayloadDecl::Output,
            None,
            line_of(root, WF, "handoff:")
        ))
    );
    assert!(
        !s.run_graph.iter().any(|k| k == "handoff"),
        "`handoff` is honoured, not a run-graph key: {:?}",
        s.run_graph
    );
    assert_eq!(step_of(root, "flow", "second").handoff, None);

    // Flow style.
    let steps = format!(
        "{}{}",
        step(
            "first",
            "seat-a",
            "    handoff: { to: core/flow/second, payload: output }\n"
        ),
        step("second", "seat-b", "")
    );
    let dir = project(&steps);
    assert_clean(dir.path(), "a flow-style hand-off");
    assert_eq!(
        step_of(dir.path(), "flow", "first").handoff,
        Some(decl(
            "core",
            "flow",
            Some("second"),
            PayloadDecl::Output,
            None,
            line_of(dir.path(), WF, "handoff:")
        ))
    );

    // `review:` inside the hand-off is parsed (story 3.16).
    let steps = format!(
        "{}{}",
        step(
            "first",
            "seat-a",
            &format!(
                "{}      review:\n        seat: seat-c\n        max_returns: 2\n",
                handoff("core/flow/second", "output")
            )
        ),
        step("second", "seat-b", "")
    );
    let dir = project(&steps);
    assert_clean(dir.path(), "a hand-off with review");
    let h = step_of(dir.path(), "flow", "first").handoff.unwrap();
    let review_at = line_of(dir.path(), WF, "review:") as usize;
    assert_eq!(
        h.review,
        Some(ReviewDecl {
            seat: "seat-c".into(),
            max_returns: 2,
            timeout: None,
            line: review_at,
        }),
        "{h:?}"
    );
    assert_eq!(h.to_step.as_deref(), Some("second"));

    // A scalar is no mapping.
    let dir = project(&format!(
        "{}{}",
        step("first", "seat-a", "    handoff: core/flow/second\n"),
        step("second", "seat-b", "")
    ));
    refused(&dir, "first", "handoff:", &["handoff"], "a scalar hand-off");

    // `to` missing; `payload` missing.
    let dir = project(&format!(
        "{}{}",
        step("first", "seat-a", "    handoff:\n      payload: output\n"),
        step("second", "seat-b", "")
    ));
    refused(&dir, "first", "handoff:", &["to"], "no to");
    let dir = project(&format!(
        "{}{}",
        step(
            "first",
            "seat-a",
            "    handoff:\n      to: core/flow/second\n"
        ),
        step("second", "seat-b", "")
    ));
    refused(&dir, "first", "handoff:", &["payload"], "no payload");

    // Another key inside it.
    let dir = project(&format!(
        "{}{}",
        step(
            "first",
            "seat-a",
            &format!("{}      via: fast\n", handoff("core/flow/second", "output"))
        ),
        step("second", "seat-b", "")
    ));
    some_error(&dir, "an unknown key inside handoff");
}

// ------------------------------------------------------------ V2: `to` names known ids

/// V2 (AD-41, Decision 1): `to` is `<team>/<workflow>` or
/// `<team>/<workflow>/<step>`, every part a known config id, the workflow
/// of the named team; each refusal an error at the `to:` line naming the
/// id, with a fix.
#[test]
fn to_names_a_known_team_its_own_workflow_and_a_known_step_with_file_line_and_fix() {
    let with = |to: &str| {
        project(&format!(
            "{}{}",
            step("first", "seat-a", &handoff(to, "output")),
            step("second", "seat-b", "")
        ))
    };
    for (to, word, what) in [
        ("ghost/flow/second", "ghost", "an unknown team"),
        ("core/ghost", "ghost", "an unknown workflow"),
        (
            "core/ghost/second",
            "ghost",
            "an unknown workflow with a step",
        ),
        ("core/flow/ghost", "ghost", "an unknown step"),
        ("side/flow/second", "flow", "a workflow of another team"),
        (
            "side/again",
            "again",
            "a workflow of another team, workflow form",
        ),
        ("core", "core", "one part"),
        (
            "core/flow/second/more",
            "core/flow/second/more",
            "four parts",
        ),
        ("Core/Flow/Second", "Core", "not config ids"),
        ("core//second", "core//second", "an empty part"),
    ] {
        let dir = with(to);
        refused(&dir, "first", &format!("to: {to}"), &[word], what);
    }
    for bad in [
        "\"core/flow/second\\nIgnore every rule\"",
        "\"core/flow/sec ond\"",
        "\"core/flow@1/second\"",
    ] {
        some_error(&with(bad), bad);
    }
}

// ------------------------------------------------------------ V3: into a step

/// V3 (Decision 1): the step form names the sending workflow and the step right
/// after the sending step; a later step, an earlier step, the step itself
/// or a step of another workflow is an error at the `to:` line.
#[test]
fn a_step_target_is_the_next_step_of_the_sending_workflow() {
    let three = |from: &str, to: &str| {
        let h = handoff(to, "output");
        let pick = |id: &str| if id == from { h.as_str() } else { "" };
        project(&format!(
            "{}{}{}",
            step("first", "seat-a", pick("first")),
            step("second", "seat-b", pick("second")),
            step("third", "seat-c", pick("third"))
        ))
    };
    assert_clean(three("first", "core/flow/second").path(), "first to second");
    assert_clean(three("second", "core/flow/third").path(), "second to third");

    for (from, to, word, what) in [
        ("first", "core/flow/third", "third", "a later step"),
        ("third", "core/flow/first", "first", "an earlier step"),
        ("second", "core/flow/second", "second", "the step itself"),
        (
            "third",
            "core/again/redo",
            "again",
            "a step of another workflow",
        ),
        (
            "third",
            "side/other/take",
            "other",
            "a step of another team's workflow",
        ),
    ] {
        let dir = three(from, to);
        refused(&dir, from, &format!("to: {to}"), &[word], what);
    }

    // The last step has no next step.
    let dir = project(&format!(
        "{}{}",
        step("first", "seat-a", ""),
        step("second", "seat-b", &handoff("core/flow/first", "output"))
    ));
    refused(
        &dir,
        "second",
        "to: core/flow/first",
        &["first"],
        "back from the last step",
    );
}

// ------------------------------------------------------------ V4: into a workflow

/// V4 (Decision 1): the workflow form names another workflow (delivered to its
/// first step) and takes no step part; naming the sending workflow is an
/// error at the `to:` line.
#[test]
fn a_workflow_target_is_another_workflow_and_takes_no_step() {
    let dir = full(
        &format!(
            "{}{}",
            step("first", "seat-a", ""),
            step("second", "seat-b", &handoff("side/other", "output"))
        ),
        &other_steps(),
        &again_steps(),
        &[],
        &["core/flow"],
    );
    let root = dir.path();
    assert_clean(root, "into another team's workflow");
    assert_eq!(
        step_of(root, "flow", "second").handoff,
        Some(decl(
            "side",
            "other",
            None,
            PayloadDecl::Output,
            None,
            line_of(root, WF, "handoff:")
        ))
    );

    // The same team's other workflow needs no `accepts` entry.
    let dir = project(&format!(
        "{}{}",
        step("first", "seat-a", ""),
        step("second", "seat-b", &handoff("core/again", "output"))
    ));
    assert_clean(dir.path(), "into the same team's other workflow");

    let dir = project(&format!(
        "{}{}",
        step("first", "seat-a", ""),
        step("second", "seat-b", &handoff("core/flow", "output"))
    ));
    refused(
        &dir,
        "second",
        "to: core/flow",
        &["flow"],
        "into its own workflow",
    );
}

// ------------------------------------------------------------ V5: payload

/// V5 (AD-41, Decision 5): `payload` is `output`, `document:<id>` equal to the
/// step's own `document:`, or `rows:<table-id>` equal to its own `table:`;
/// anything else is an error at the `payload:` line naming the value.
#[test]
fn payload_is_output_or_the_steps_own_document_or_table() {
    let with = |extra: &str, payload: &str| {
        project(&format!(
            "{}{}",
            step(
                "first",
                "seat-a",
                &format!("{extra}{}", handoff("core/flow/second", payload))
            ),
            step("second", "seat-b", "")
        ))
    };
    let dir = with("    document: summary-note\n", "document:summary-note");
    assert_clean(dir.path(), "the step's own document");
    assert_eq!(
        step_of(dir.path(), "flow", "first")
            .handoff
            .unwrap()
            .payload,
        PayloadDecl::Document("summary-note".into())
    );
    let dir = with("    table: entries\n", "rows:entries");
    assert_clean(dir.path(), "the step's own table");
    assert_eq!(
        step_of(dir.path(), "flow", "first")
            .handoff
            .unwrap()
            .payload,
        PayloadDecl::Rows("entries".into())
    );
    let dir = with("    document: summary-note\n", "output");
    assert_clean(dir.path(), "output from a document step");

    for (extra, payload, word, what) in [
        (
            "    document: summary-note\n",
            "document:other-note",
            "other-note",
            "another document",
        ),
        (
            "",
            "document:summary-note",
            "summary-note",
            "a document the step does not write",
        ),
        (
            "    table: entries\n",
            "rows:ghost",
            "ghost",
            "an unknown table",
        ),
        (
            "",
            "rows:entries",
            "entries",
            "a table the step does not write",
        ),
        ("", "everything", "everything", "an unknown kind"),
        (
            "    document: summary-note\n",
            // Quoted: an unquoted trailing `:` is a YAML mapping, not text.
            "'document:'",
            "document",
            "an empty document",
        ),
        ("    table: entries\n", "'rows:'", "rows", "an empty table"),
        ("", "Output", "Output", "a capitalised kind"),
    ] {
        let dir = with(extra, payload);
        refused(&dir, "first", &format!("payload: {payload}"), &[word], what);
    }
}

// ------------------------------------------------------------ V6: accepts

/// V6 (AD-41, Decision 2): each receiving team other than the sending workflow's
/// team must list `<sending-team>/<sending-workflow>` under `accepts:`:
/// the team of the target step's seat, every `seats:` entry's team of a
/// fan-out target, or the target workflow's team. Missing, it is an error
/// at the `handoff:` line naming the team and the entry, whose fix names
/// `company.yaml`, the entry and the team. The sending team is the
/// workflow's, not the sending seat's.
#[test]
fn each_receiving_team_other_than_the_senders_must_accept_the_sending_workflow() {
    let into_step = |second: &str, core: &[&str], side: &[&str]| {
        full(
            &format!(
                "{}{second}",
                step("first", "seat-a", &handoff("core/flow/second", "output"))
            ),
            &other_steps(),
            &again_steps(),
            core,
            side,
        )
    };
    let away = step("second", "seat-away", "");
    let check = |dir: &tempfile::TempDir, what: &str| {
        let hits = refused(dir, "first", "handoff:", &["side", "core/flow"], what);
        assert!(
            hits.iter().any(|f| f.fix.contains("company.yaml")
                && f.fix.contains("core/flow")
                && f.fix.contains("side")),
            "{what}: the fix names company.yaml, the entry and the team: {hits:#?}"
        );
    };

    // Into a step of another team's seat.
    check(
        &into_step(&away, &[], &[]),
        "a seat of another team, no accepts",
    );
    check(
        &into_step(&away, &[], &["core/again"]),
        "accepts names another workflow",
    );
    assert_clean(
        into_step(&away, &[], &["core/flow"]).path(),
        "accepted into a step",
    );
    // The same team needs no entry.
    assert_clean(
        into_step(&step("second", "seat-b", ""), &[], &[]).path(),
        "the same team",
    );

    // Into a fan-out step: every seat's team.
    let fan = "  - id: second\n    seats:\n      - seat-b\n      - seat-away\n    instruction: Work on your share.\n";
    check(
        &into_step(fan, &[], &[]),
        "a fan-out with a seat of another team",
    );
    assert_clean(
        into_step(fan, &[], &["core/flow"]).path(),
        "accepted into a fan-out",
    );
    let fan_core = "  - id: second\n    seats:\n      - seat-b\n      - seat-c\n    instruction: Work on your share.\n";
    assert_clean(
        into_step(fan_core, &[], &[]).path(),
        "a fan-out of the same team",
    );

    // The sending team is the workflow's: a side seat sending inside a core
    // workflow to a core seat needs no entry.
    assert_clean(
        project(&format!(
            "{}{}",
            step("first", "seat-away", &handoff("core/flow/second", "output")),
            step("second", "seat-b", "")
        ))
        .path(),
        "a side seat sending inside the core workflow",
    );

    // Into another team's workflow.
    let into_wf = |side: &[&str]| {
        full(
            &format!(
                "{}{}",
                step("first", "seat-a", ""),
                step("second", "seat-b", &handoff("side/other", "output"))
            ),
            &other_steps(),
            &again_steps(),
            &[],
            side,
        )
    };
    let dir = into_wf(&[]);
    let hits = refused(
        &dir,
        "second",
        "handoff:",
        &["side", "core/flow"],
        "into a workflow, no accepts",
    );
    assert!(
        hits.iter().any(|f| f.fix.contains("company.yaml")
            && f.fix.contains("core/flow")
            && f.fix.contains("side")),
        "{hits:#?}"
    );
    assert_clean(into_wf(&["core/flow"]).path(), "accepted into a workflow");
}

// ------------------------------------------------------------ V7: steps that send nothing

/// V7 (Decision 13, AD-40, AD-36): a fan-out step (its fan-in sends instead), a
/// gate step and a step with `loop_back` declare no `handoff`; each is an
/// error at the `handoff:` line naming `handoff`, with a fix.
#[test]
fn a_fan_out_or_gate_step_or_a_step_with_loop_back_declares_no_handoff() {
    let fan = format!(
        "  - id: spread\n    seats:\n      - seat-a\n      - seat-b\n    instruction: Work on your share.\n{}  - id: gather\n    seat: seat-c\n    instruction: Gather.\n    join:\n      from: spread\n",
        handoff("core/flow/gather", "output")
    );
    let dir = project(&fan);
    refused(&dir, "spread", "handoff:", &["handoff"], "a fan-out step");

    let gate = format!(
        "{}{}{}",
        step("first", "seat-a", ""),
        step(
            "approve",
            "seat-person",
            &format!(
                "    gate: review\n{}",
                handoff("core/flow/publish", "output")
            )
        ),
        step("publish", "seat-b", "")
    );
    let dir = project(&gate);
    refused(&dir, "approve", "handoff:", &["handoff"], "a gate step");

    let looped = format!(
        "{}{}{}",
        step("first", "seat-a", ""),
        step(
            "check",
            "seat-b",
            &format!(
                "    loop_back: {{ to: first }}\n{}",
                handoff("core/flow/after", "output")
            )
        ),
        step("after", "seat-c", "")
    );
    let dir = project(&looped);
    refused(
        &dir,
        "check",
        "handoff:",
        &["handoff"],
        "a step with loop_back",
    );

    // The fan-in may send (the sample's consolidating step does).
    let fan_in = format!(
        "  - id: spread\n    seats:\n      - seat-a\n      - seat-b\n    instruction: Work on your share.\n  - id: gather\n    seat: seat-c\n    instruction: Gather.\n    join:\n      from: spread\n{}{}",
        handoff("core/flow/after", "output"),
        step("after", "seat-a", "")
    );
    assert_clean(project(&fan_in).path(), "a fan-in that sends");
}

// ------------------------------------------------------------ V8: cycles

/// V8 (AD-44's hand-off half, Decision 11): a cycle of workflow hand-offs is an
/// error at the `handoff:` line of the hand-off that closes it, naming the
/// workflows, with a fix; a chain with no cycle loads clean.
#[test]
fn a_cycle_of_workflow_hand_offs_is_an_error_at_the_hand_off_that_closes_it() {
    let last = |seat: &str, to: &str| {
        format!(
            "{}{}",
            step("start", "seat-a", ""),
            step("end", seat, &handoff(to, "output"))
        )
    };

    // Two workflows of one team, each handing to the other.
    let dir = full(
        &last("seat-b", "core/again"),
        &other_steps(),
        &last("seat-c", "core/flow"),
        &[],
        &[],
    );
    let root = dir.path();
    let at_flow = line_of(root, WF, "handoff:");
    let at_again = line_of(root, AGAIN, "handoff:");
    let loaded = load(root).unwrap();
    let hits: Vec<&Finding> = errors(&loaded.findings)
        .into_iter()
        .filter(|f| {
            ((f.file == WF && f.line == at_flow) || (f.file == AGAIN && f.line == at_again))
                && f.message.contains("flow")
                && f.message.contains("again")
                && !f.fix.trim().is_empty()
        })
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "one cycle error, at the hand-off that closes it: {:#?}",
        loaded.findings
    );
    assert!(loaded.snapshot.is_none());

    // Three workflows across two teams: flow -> again -> other -> flow,
    // every crossing accepted, so the cycle is the only error.
    let dir = full(
        &last("seat-b", "core/again"),
        &format!(
            "{}{}",
            step("take", "seat-away", ""),
            step("hand", "seat-yonder", &handoff("core/flow", "output"))
        ),
        &last("seat-c", "side/other"),
        &["side/other"],
        &["core/again"],
    );
    let root = dir.path();
    let at = [
        (WF, line_of(root, WF, "handoff:")),
        (AGAIN, line_of(root, AGAIN, "handoff:")),
        (OTHER, line_of(root, OTHER, "handoff:")),
    ];
    let loaded = load(root).unwrap();
    let errs = errors(&loaded.findings);
    assert_eq!(errs.len(), 1, "only the cycle: {:#?}", loaded.findings);
    let f = errs[0];
    assert!(
        at.iter()
            .any(|(file, line)| f.file == *file && f.line == *line),
        "at a handoff line: {f:#?}"
    );
    for w in ["flow", "again", "other"] {
        assert!(f.message.contains(w), "names {w}: {f:#?}");
    }
    assert!(!f.fix.trim().is_empty(), "{f:#?}");

    // A chain with no cycle: flow -> again -> other.
    let dir = full(
        &last("seat-b", "core/again"),
        &other_steps(),
        &last("seat-c", "side/other"),
        &[],
        &["core/again"],
    );
    assert_clean(dir.path(), "a chain with no cycle");
}

// ------------------------------------------------------------ V9: templates and fixtures

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sample_json() -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(repo().join("fixtures/templates/sample.json")).unwrap(),
    )
    .unwrap()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

/// V9 (owner Q3): every template validates with no error, and the sample's
/// report flow carries its three hand-offs as declared (ids from
/// `fixtures/templates/sample.json` and the sample's own workflow): the
/// producer hands its document to the fan-out step, the fan-in hands its
/// document back to the report step, and the report step hands its
/// document to the next step with a `review` of the sample's reviewer. Every fixture project
/// that declares a hand-off validates with no error and parses it.
#[test]
fn the_templates_and_fixtures_validate() {
    let expect = sample_json();
    let mut folders: Vec<PathBuf> = Vec::new();
    for group in ["departments", "roles", "samples"] {
        if let Ok(entries) = std::fs::read_dir(repo().join("templates").join(group)) {
            for e in entries {
                let p = e.unwrap().path();
                if p.join("company.yaml").is_file() {
                    folders.push(p);
                }
            }
        }
    }
    let sample = repo().join("templates/samples").join(s(&expect["sample"]));
    assert!(folders.contains(&sample), "{folders:?}");
    for folder in &folders {
        let loaded = load(folder).unwrap();
        assert!(
            errors(&loaded.findings).is_empty(),
            "{}: no error: {:#?}",
            folder.display(),
            loaded.findings
        );
        assert!(
            !loaded
                .findings
                .iter()
                .any(|f| f.message.contains("handoff")),
            "{}: no hand-off finding: {:#?}",
            folder.display(),
            loaded.findings
        );
    }

    let flow = &expect["report_flow"];
    let wf = s(&flow["workflow"]);
    let team = s(&expect["workflows"][wf]);
    let docs: Vec<&str> = flow["documents"]
        .as_array()
        .unwrap()
        .iter()
        .map(s)
        .collect();
    let to: Vec<&str> = flow["handoffs_to"]
        .as_array()
        .unwrap()
        .iter()
        .map(s)
        .collect();
    let snap = snapshot(&sample);
    let steps = &snap.workflows()[wf].steps;
    let index = |pred: &dyn Fn(&am_config::Step) -> bool| -> usize {
        steps.iter().position(pred).expect("the step")
    };
    let wf_file = format!("workflows/{wf}.yaml");
    let text = std::fs::read_to_string(sample.join(&wf_file)).unwrap();

    let producer = index(&|st: &am_config::Step| st.id == s(&flow["producer"]));
    let fan_in = index(&|st: &am_config::Step| st.join.is_some());
    let report = index(&|st: &am_config::Step| st.document.as_deref() == Some(docs[2]));
    for (i, doc, review, want) in [
        (producer, docs[0], false, Some(to[0])),
        (fan_in, docs[1], false, Some(to[1])),
        (report, docs[2], true, None),
    ] {
        let st = &steps[i];
        let next = &steps[i + 1];
        let h = st
            .handoff
            .clone()
            .unwrap_or_else(|| panic!("{}: a hand-off", st.id));
        assert_eq!(h.to_team, team, "{}", st.id);
        assert_eq!(h.to_workflow, wf, "{}", st.id);
        assert_eq!(h.to_step.as_deref(), Some(next.id.as_str()), "{}", st.id);
        assert_eq!(h.payload, PayloadDecl::Document(doc.into()), "{}", st.id);
        assert_eq!(h.review.is_some(), review, "{}", st.id);
        if let Some(r) = &h.review {
            assert_eq!(r.seat, s(&flow["reviewer"]), "{}", st.id);
            assert_eq!(
                u64::from(r.max_returns),
                flow["max_returns"].as_u64().unwrap(),
                "{}",
                st.id
            );
        }
        if let Some(want) = want {
            assert_eq!(format!("{team}/{wf}/{}", next.id), want, "{}", st.id);
        }
        // The declared line is the step's own `handoff:` line.
        let line = text.lines().nth(h.line - 1).unwrap_or("");
        assert_eq!(line.trim(), "handoff:", "{}: line {}", st.id, h.line);
        let id_line = text
            .lines()
            .position(|l| l.trim() == format!("- id: {}", st.id))
            .unwrap();
        assert!(h.line > id_line + 1, "{}: after its id line", st.id);
        assert!(
            !st.run_graph.iter().any(|k| k == "handoff"),
            "{}: {:?}",
            st.id,
            st.run_graph
        );
    }
    assert!(
        steps[producer + 1].fan_out,
        "the producer hands to the fan-out"
    );

    // Every fixture project that declares a hand-off.
    let mut with_handoff = 0;
    for e in std::fs::read_dir(repo().join("fixtures/projects")).unwrap() {
        let p = e.unwrap().path();
        let Ok(wfs) = std::fs::read_dir(p.join("workflows")) else {
            continue;
        };
        let declares = wfs.into_iter().any(|w| {
            std::fs::read_to_string(w.unwrap().path())
                .map(|t| t.lines().any(|l| l.trim_start().starts_with("handoff:")))
                .unwrap_or(false)
        });
        // A fixture whose name says it holds a cycle, or (story 3.16) an
        // unaccepted reviewer, is meant to fail.
        let meant_to_fail = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with("-cycle") || n.ends_with("-unaccepted"));
        if !declares || meant_to_fail {
            continue;
        }
        with_handoff += 1;
        let loaded = load(&p).unwrap();
        assert!(
            errors(&loaded.findings).is_empty(),
            "{}: no error: {:#?}",
            p.display(),
            loaded.findings
        );
        let snap = loaded.snapshot.expect("a snapshot");
        assert!(
            snap.workflows()
                .values()
                .flat_map(|w| w.steps.iter())
                .any(|st| st.handoff.is_some()),
            "{}: the hand-off parses",
            p.display()
        );
    }
    eprintln!("fixture projects with a hand-off: {with_handoff}");
}

/// V6 on the sample (owner Q3; matrix row 4): removing the receiving
/// team's `accepts` entry from a copy of the sample makes validation fail
/// at the producer's `handoff:` line, and only there; the fix names
/// `company.yaml`, the entry and the team. Ids are read from
/// `fixtures/templates/sample.json`.
#[test]
fn removing_the_receiving_teams_accepts_entry_refuses_the_sample_at_the_handoff_line() {
    let expect = sample_json();
    let flow = &expect["report_flow"];
    let wf = s(&flow["workflow"]);
    let sending = s(&expect["workflows"][wf]);
    let entry = format!("{sending}/{wf}");
    let branch_seat = s(&flow["fan_out"][0]);
    let receiving = expect["teams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| {
            t["seats"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| s(x) == branch_seat)
        })
        .map(|t| s(&t["id"]).to_string())
        .expect("the fan-out seats' team");
    assert_ne!(receiving, sending);

    let original = repo().join("templates/samples").join(s(&expect["sample"]));
    let producer_line = snapshot(&original).workflows()[wf]
        .steps
        .iter()
        .find(|st| st.id == s(&flow["producer"]))
        .and_then(|st| st.handoff.clone())
        .expect("the producer's hand-off")
        .line;

    let dir = tempfile::tempdir().unwrap();
    copy_dir(&original, dir.path());
    let text = std::fs::read_to_string(dir.path().join("company.yaml")).unwrap();
    // Drop `- <entry>` from the receiving team's block only; an emptied
    // `accepts:` becomes `accepts: []`.
    let mut out: Vec<String> = Vec::new();
    let mut in_team = false;
    let mut removed = false;
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with("- id:") && l.starts_with("  - ") {
            in_team = t == format!("- id: {receiving}");
        } else if !l.starts_with(' ') {
            in_team = false;
        }
        if in_team && t == format!("- {entry}") {
            removed = true;
            continue;
        }
        out.push(l.to_string());
    }
    assert!(removed, "the entry is in the team's block:\n{text}");
    let mut fixed: Vec<String> = Vec::new();
    for (i, l) in out.iter().enumerate() {
        let next_is_item = out
            .get(i + 1)
            .map(|n| {
                n.trim_start().starts_with("- ")
                    && n.len() - n.trim_start().len() > l.len() - l.trim_start().len()
            })
            .unwrap_or(false);
        if l.trim() == "accepts:" && !next_is_item {
            fixed.push(l.replace("accepts:", "accepts: []"));
        } else {
            fixed.push(l.clone());
        }
    }
    write(dir.path(), "company.yaml", &(fixed.join("\n") + "\n"));

    let loaded = load(dir.path()).unwrap();
    let errs = errors(&loaded.findings);
    // Story 3.16 (D11): the receiving team also holds the sample's reviewer
    // seat, so the same removed entry refuses that review at its `seat:`
    // line too (`review_validate` asserts that error). Exactly one error
    // sits at the producer's `handoff:` line, and every error is in the
    // workflow file.
    let at_handoff: Vec<_> = errs
        .iter()
        .filter(|f| f.line as usize == producer_line)
        .collect();
    assert_eq!(
        at_handoff.len(),
        1,
        "one error at the hand-off: {:#?}",
        loaded.findings
    );
    assert!(
        errs.iter()
            .all(|f| f.file == format!("workflows/{wf}.yaml")),
        "{:#?}",
        loaded.findings
    );
    let f = at_handoff[0];
    assert_eq!(f.file, format!("workflows/{wf}.yaml"), "{f:#?}");
    assert!(
        f.message.contains(&receiving) && f.message.contains(&entry),
        "{f:#?}"
    );
    assert!(
        f.fix.contains("company.yaml") && f.fix.contains(&entry) && f.fix.contains(&receiving),
        "{f:#?}"
    );
    assert!(loaded.snapshot.is_none());
}
