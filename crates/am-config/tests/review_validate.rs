//! Epic 3 story 16 in am-config (AD-41, AD-42; DR-013's `review` share;
//! plan R1 to R9, Decisions 11, 12 and 14): a hand-off's `review:` is
//! parsed and checked when the project loads, each refusal a finding with
//! its file, line and fix.
//!
//! ```yaml
//! - id: produce
//!   seat: seat-a
//!   instruction: …
//!   handoff:
//!     to: side/other
//!     payload: output
//!     review:              # findings on shape, seat, max_returns and
//!       seat: seat-away    # timeout at this `review:` line; the accepts
//!       max_returns: 2     # finding at the `seat:` line under it
//!       timeout: 10m
//! ```
//!
//! - `review` is a mapping of `seat` (required), `max_returns` (0 to 5,
//!   default 2) and `timeout` (a duration, 1 s to 7 days; none when absent).
//! - `seat` is a known seat (a model seat or a person's seat).
//! - The reviewer's team lists `<sending-team>/<sending-workflow>` under
//!   `accepts:` unless it is the sending team; the fix names
//!   `company.yaml`, the entry and the team.
//! - A step-level `review:` outside `handoff:` is an error (D12); `review`
//!   is no longer a run-graph key.
//! - A reviewed hand-off of a fan-out's work sits on its fan-in (D14).
//! - A seat reviewing its own step is a warning.
//!
//! The API pinned here (the plan's "Names the red-run tests compile
//! against"):
//!
//! ```text
//! HandOffDecl.review: Option<am_config::ReviewDecl>
//! am_config::ReviewDecl { seat: String, max_returns: u32,
//!     timeout: Option<std::time::Duration>, line: usize }
//! ```
//!
//! Generic ids only (AD-23). Written before the checks exist (tester,
//! 2026-12-02).
#![forbid(unsafe_code)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use am_config::{Finding, HandOffDecl, ReviewDecl, Severity, load};
use common::{copy_dir, errors, project_with, snapshot, warnings, write};
use serde_json::Value;

const WF: &str = "workflows/flow.yaml";
const OTHER: &str = "workflows/other.yaml";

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

fn seat(name: &str, team: &str, model: bool) -> String {
    let body = if model {
        "model:\n  account: local-lmstudio\n  model: example-local\n"
    } else {
        "description: A person; no model.\n"
    };
    let role = if model { "Analyst" } else { "Human seat" };
    format!(
        "---\nschema_version: 2\nname: {name}\nrole: {role}\nteam: {team}\n{body}---\nDo the share of the work.\n"
    )
}

/// `seat-a`, `seat-b`, `seat-c` (core), `seat-away`, `seat-yonder` (side),
/// `seat-person` (core, no model) and `seat-far` (side, no model).
fn seat_files() -> Vec<(String, String)> {
    vec![
        ("seats/seat-a.md".into(), seat("Seat A", "core", true)),
        ("seats/seat-b.md".into(), seat("Seat B", "core", true)),
        ("seats/seat-c.md".into(), seat("Seat C", "core", true)),
        ("seats/seat-away.md".into(), seat("Away", "side", true)),
        ("seats/seat-yonder.md".into(), seat("Yonder", "side", true)),
        ("seats/seat-person.md".into(), seat("Person", "core", false)),
        ("seats/seat-far.md".into(), seat("Far", "side", false)),
    ]
}

fn workflow(name: &str, team: &str, steps: &str) -> String {
    format!("schema_version: 2\nname: {name}\nteam: {team}\nsteps:\n{steps}")
}

fn step(id: &str, seat: &str, extra: &str) -> String {
    format!("  - id: {id}\n    seat: {seat}\n    instruction: Do the {id} work.\n{extra}")
}

/// A `handoff:` block with `review_lines` (each six-space indented, block
/// style) or nothing after `payload:`.
fn handoff(to: &str, payload: &str, review: &str) -> String {
    format!("    handoff:\n      to: {to}\n      payload: {payload}\n{review}")
}

/// A block-style `review:` of the given lines under it.
fn review(lines: &[&str]) -> String {
    let body: String = lines.iter().map(|l| format!("        {l}\n")).collect();
    format!("      review:\n{body}")
}

/// A project: `flow` (core) with `steps`, `other` (side, one step on
/// `seat-away`), and the `accepts` lists given.
fn full(steps: &str, core: &[&str], side: &[&str]) -> tempfile::TempDir {
    let company = company(core, side);
    let flow = workflow("Flow", "core", steps);
    let other = workflow("Other", "side", &step("take", "seat-away", ""));
    let seats = seat_files();
    let mut files: Vec<(&str, &str)> =
        vec![("company.yaml", &company), (WF, &flow), (OTHER, &other)];
    files.extend(seats.iter().map(|(p, t)| (p.as_str(), t.as_str())));
    project_with(&files)
}

/// `flow`: `first` (seat-a) hands off to the next step `second` (seat-b)
/// with `review_block`; no accepts. The receiving team is the sender's.
fn into_step(review_block: &str) -> tempfile::TempDir {
    let steps = format!(
        "{}{}",
        step(
            "first",
            "seat-a",
            &handoff("core/flow/second", "output", review_block)
        ),
        step("second", "seat-b", "")
    );
    full(&steps, &[], &[])
}

fn step_of(root: &Path, workflow: &str, id: &str) -> am_config::Step {
    snapshot(root).workflows()[workflow]
        .steps
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no step {id}"))
        .clone()
}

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

/// The line of `review:` in `flow` (the first one after `- id: <step>`).
fn review_line(root: &Path, at_step: &str) -> u32 {
    line_after(root, WF, &format!("- id: {at_step}"), "review:")
}

/// The line of the review's `seat:` (the first `seat:` after `review:`).
fn review_seat_line(root: &Path, at_step: &str) -> u32 {
    let text = std::fs::read_to_string(root.join(WF)).unwrap();
    let from = review_line(root, at_step) as usize;
    text.lines()
        .enumerate()
        .skip(from - 1)
        .find(|(_, l)| {
            l.trim_start().starts_with("seat:") || l.contains("{ seat:") || l.contains("{seat:")
        })
        .map(|(i, _)| i as u32 + 1)
        .unwrap_or_else(|| panic!("no review seat line:\n{text}"))
}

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
/// each with a fix; asserts at least one, no story number and no
/// snapshot.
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
            !f.message.contains("3.15") && !f.message.contains("3.16") && !f.fix.contains("3.16"),
            "{what}: no story number: {f:#?}"
        );
    }
    assert!(
        loaded.snapshot.is_none(),
        "{what}: an error gives no snapshot"
    );
    hits
}

/// An error at the step's `review:` line naming `words`, and no "unknown
/// key" finding (unless `unknown_ok`).
fn refused_at_review(dir: &tempfile::TempDir, at_step: &str, words: &[&str], what: &str) {
    let root = dir.path();
    let line = review_line(root, at_step);
    refused_at(root, WF, &[line], words, what);
}

fn no_unknown_key(dir: &tempfile::TempDir, what: &str) {
    for f in &load(dir.path()).unwrap().findings {
        assert!(
            !f.message.contains("unknown key"),
            "{what}: the keys are known: {f:#?}"
        );
    }
}

fn decl(seat: &str, max_returns: u32, timeout: Option<Duration>, line: u32) -> ReviewDecl {
    ReviewDecl {
        seat: seat.into(),
        max_returns,
        timeout,
        line: line as usize,
    }
}

fn review_of(root: &Path, workflow: &str, step: &str) -> Option<ReviewDecl> {
    step_of(root, workflow, step)
        .handoff
        .and_then(|h: HandOffDecl| h.review)
}

// ------------------------------------------------------------ R1: the shape

/// R1 (AD-42): `review:` is a mapping of `seat`, `max_returns` and
/// `timeout`, block or flow style; the declaration keeps the values and
/// the `review:` line. A scalar, a list, an empty mapping, no `seat`, or
/// an unknown key is an error at the `review:` line; a hand-off without
/// `review:` has none.
#[test]
fn review_is_a_mapping_of_seat_max_returns_and_timeout() {
    // No review.
    let dir = into_step("");
    assert_clean(dir.path(), "no review");
    assert_eq!(review_of(dir.path(), "flow", "first"), None);

    // Block style, every key.
    let dir = into_step(&review(&["seat: seat-c", "max_returns: 3", "timeout: 10m"]));
    let root = dir.path();
    assert_clean(root, "a full review");
    assert_eq!(
        review_of(root, "flow", "first"),
        Some(decl(
            "seat-c",
            3,
            Some(Duration::from_secs(600)),
            review_line(root, "first")
        ))
    );
    let h = step_of(root, "flow", "first").handoff.unwrap();
    assert_eq!(h.to_step.as_deref(), Some("second"));
    assert_ne!(
        h.line,
        review_line(root, "first") as usize,
        "the hand-off keeps its own line"
    );

    // Flow style.
    let dir = into_step("      review: { seat: seat-c, max_returns: 1, timeout: 2h }\n");
    let root = dir.path();
    assert_clean(root, "a flow-style review");
    assert_eq!(
        review_of(root, "flow", "first"),
        Some(decl(
            "seat-c",
            1,
            Some(Duration::from_secs(7200)),
            review_line(root, "first")
        ))
    );

    // Only the seat: defaults.
    let dir = into_step(&review(&["seat: seat-c"]));
    let root = dir.path();
    assert_clean(root, "a seat alone");
    assert_eq!(
        review_of(root, "flow", "first"),
        Some(decl("seat-c", 2, None, review_line(root, "first")))
    );

    // A person reviewer is a seat like any other.
    let dir = into_step(&review(&[
        "seat: seat-person",
        "max_returns: 1",
        "timeout: 24h",
    ]));
    let root = dir.path();
    assert_clean(root, "a person reviewer");
    assert_eq!(
        review_of(root, "flow", "first"),
        Some(decl(
            "seat-person",
            1,
            Some(Duration::from_secs(86_400)),
            review_line(root, "first")
        ))
    );

    // A scalar, a boolean, a list, an empty mapping, a null.
    for (block, what) in [
        ("      review: seat-c\n", "a scalar"),
        ("      review: true\n", "a boolean"),
        ("      review:\n        - seat-c\n", "a list"),
        ("      review: [seat-c]\n", "a flow list"),
        ("      review: {}\n", "an empty mapping"),
        ("      review:\n", "a null"),
    ] {
        let dir = into_step(block);
        refused_at_review(&dir, "first", &["review"], what);
    }

    // No seat.
    for block in [
        review(&["max_returns: 2"]),
        review(&["max_returns: 2", "timeout: 10m"]),
        "      review: { max_returns: 1 }\n".to_string(),
    ] {
        let dir = into_step(&block);
        refused_at_review(&dir, "first", &["review", "seat"], "no seat");
        no_unknown_key(&dir, "no seat");
    }

    // An empty seat or a seat that is not a text.
    for block in [
        review(&["seat: \"\""]),
        review(&["seat: [seat-c]"]),
        review(&["seat: 7"]),
    ] {
        let dir = into_step(&block);
        let loaded = load(dir.path()).unwrap();
        assert!(
            !errors(&loaded.findings).is_empty(),
            "{block}: {:#?}",
            loaded.findings
        );
        assert!(loaded.snapshot.is_none());
    }

    // An unknown key under review is named (an error, no snapshot).
    for key in [
        "reviewer: seat-c",
        "branch: x",
        "verdict: approve",
        "gate: review",
        "max_return: 2",
    ] {
        let dir = into_step(&review(&["seat: seat-c", key]));
        let loaded = load(dir.path()).unwrap();
        let errs = errors(&loaded.findings);
        let word = key.split(':').next().unwrap();
        assert!(
            errs.iter()
                .any(|f| f.file == WF && f.message.contains(word) && !f.fix.trim().is_empty()),
            "{key}: an error naming `{word}`: {:#?}",
            loaded.findings
        );
        assert!(loaded.snapshot.is_none(), "{key}");
    }
}

// ------------------------------------------------------------ R2: the seat

/// R2: `review.seat` names a known seat; an unknown one is an error at the
/// `review:` line naming the seat, with a fix.
#[test]
fn review_seat_names_a_known_seat() {
    for unknown in ["seat-nobody", "Seat-A", "core/seat-a"] {
        let dir = into_step(&review(&[&format!("seat: \"{unknown}\"")]));
        let root = dir.path();
        let shown = unknown.trim();
        refused_at(
            root,
            WF,
            &[review_line(root, "first")],
            &[shown],
            &format!("unknown seat {unknown:?}"),
        );
    }
    // Flow style: the same line.
    let dir = into_step("      review: { seat: seat-nobody, max_returns: 1 }\n");
    refused_at_review(&dir, "first", &["seat-nobody"], "flow-style unknown seat");
    no_unknown_key(&dir, "flow-style unknown seat");
}

// ------------------------------------------------------------ R3: accepts

/// R3 (D11, AD-42): the reviewer's team must list
/// `<sending-team>/<sending-workflow>` under `accepts:` unless it is the
/// sending team. The error is at the review's `seat:` line; its message
/// names the team and the entry; its fix names `company.yaml`, the entry
/// and the team. A person reviewer of another team needs the entry too.
#[test]
fn the_reviewers_team_must_accept_the_sending_workflow_unless_it_is_the_senders() {
    // A same-team reviewer needs no entry.
    let dir = into_step(&review(&["seat: seat-c"]));
    assert_clean(dir.path(), "a same-team reviewer");

    // Another team's reviewer of an into-step hand-off, no entry.
    for reviewer in ["seat-away", "seat-far"] {
        let dir = into_step(&review(&[&format!("seat: {reviewer}"), "max_returns: 2"]));
        let root = dir.path();
        let hits = refused_at(
            root,
            WF,
            &[review_seat_line(root, "first")],
            &["side", "core/flow"],
            &format!("{reviewer} of team side, no accepts entry"),
        );
        for f in &hits {
            assert!(
                f.fix.contains("company.yaml")
                    && f.fix.contains("core/flow")
                    && f.fix.contains("side"),
                "the fix names company.yaml, the entry and the team: {f:#?}"
            );
        }
        let loaded = load(root).unwrap();
        assert_eq!(
            errors(&loaded.findings).len(),
            1,
            "one error: {:#?}",
            loaded.findings
        );
    }

    // With the entry, it validates; the entry names the sending workflow,
    // not the receiving one.
    let steps = format!(
        "{}{}",
        step(
            "first",
            "seat-a",
            &handoff("core/flow/second", "output", &review(&["seat: seat-away"]))
        ),
        step("second", "seat-b", "")
    );
    let dir = full(&steps, &[], &["core/flow"]);
    assert_clean(dir.path(), "the reviewer's team accepts core/flow");
    let dir = full(&steps, &[], &["core/other"]);
    let root = dir.path();
    refused_at(
        root,
        WF,
        &[review_seat_line(root, "first")],
        &["side", "core/flow"],
        "an entry for another workflow",
    );

    // A workflow hand-off to the side team, reviewed by a side seat: the
    // one `core/flow` entry covers both the receiver and the reviewer.
    let steps = step(
        "first",
        "seat-a",
        &handoff("side/other", "output", &review(&["seat: seat-yonder"])),
    );
    let dir = full(&steps, &[], &["core/flow"]);
    assert_clean(dir.path(), "a side reviewer of a hand-off to side");

    // Flow style: the accepts finding sits on the one `review:` line.
    let steps = format!(
        "{}{}",
        step(
            "first",
            "seat-a",
            &handoff(
                "core/flow/second",
                "output",
                "      review: { seat: seat-away, max_returns: 1 }\n"
            )
        ),
        step("second", "seat-b", "")
    );
    let dir = full(&steps, &[], &[]);
    let root = dir.path();
    refused_at(
        root,
        WF,
        &[review_line(root, "first")],
        &["side", "core/flow"],
        "flow-style, no accepts entry",
    );
}

// ------------------------------------------------------------ R4: max_returns

/// R4 (AD-36): `max_returns` is a whole number 0 to 5, 2 when absent;
/// anything else is an error at the `review:` line naming `max_returns`.
#[test]
fn max_returns_is_0_to_5_and_defaults_to_2() {
    for n in 0..=5u32 {
        let dir = into_step(&review(&["seat: seat-c", &format!("max_returns: {n}")]));
        let root = dir.path();
        assert_clean(root, &format!("max_returns {n}"));
        assert_eq!(review_of(root, "flow", "first").unwrap().max_returns, n);
    }
    let dir = into_step(&review(&["seat: seat-c"]));
    assert_eq!(
        review_of(dir.path(), "flow", "first").unwrap().max_returns,
        2
    );

    for bad in ["6", "50", "-1", "2.5", "two", "[2]", "4294967298"] {
        let dir = into_step(&review(&["seat: seat-c", &format!("max_returns: {bad}")]));
        refused_at_review(
            &dir,
            "first",
            &["max_returns"],
            &format!("max_returns {bad}"),
        );
        no_unknown_key(&dir, bad);
    }
    // Flow style.
    let dir = into_step("      review: { seat: seat-c, max_returns: 9 }\n");
    refused_at_review(&dir, "first", &["max_returns"], "flow-style 9");
}

// ------------------------------------------------------------ R5: timeout

/// R5 (AD-42): `timeout` is a duration (`<n>s`, `<n>m` or `<n>h`) from 1 s
/// to 7 days; absent means none; anything else is an error at the
/// `review:` line naming `timeout`.
#[test]
fn timeout_is_a_duration_in_range() {
    for (text, secs) in [
        ("1s", 1u64),
        ("30s", 30),
        ("10m", 600),
        ("90m", 5400),
        ("1h", 3600),
        ("24h", 86_400),
        ("168h", 604_800),
        ("604800s", 604_800),
        ("10080m", 604_800),
    ] {
        let dir = into_step(&review(&["seat: seat-c", &format!("timeout: {text}")]));
        let root = dir.path();
        assert_clean(root, &format!("timeout {text}"));
        assert_eq!(
            review_of(root, "flow", "first").unwrap().timeout,
            Some(Duration::from_secs(secs)),
            "{text}"
        );
    }
    let dir = into_step(&review(&["seat: seat-c"]));
    assert_eq!(
        review_of(dir.path(), "flow", "first").unwrap().timeout,
        None
    );

    for bad in [
        "0s",
        "0m",
        "0h",
        "169h",
        "604801s",
        "10081m",
        "10",
        "ten minutes",
        "-5m",
        "1.5h",
        "5x",
        "\"\"",
        "[10m]",
        "99999999999999999999h",
    ] {
        let dir = into_step(&review(&["seat: seat-c", &format!("timeout: {bad}")]));
        refused_at_review(&dir, "first", &["timeout"], &format!("timeout {bad}"));
        no_unknown_key(&dir, bad);
    }
}

// ------------------------------------------------------------ R6: step-level review

/// R6 (D12, AD-41): a `review:` at step level, outside `handoff:`, is an
/// error at its line whose fix says to put it inside the step's
/// `handoff:`; `review` is no run-graph key, so a step-level one is never
/// silently kept.
#[test]
fn a_step_level_review_outside_handoff_is_an_error() {
    // With a hand-off beside it.
    let steps = format!(
        "{}{}",
        step(
            "first",
            "seat-a",
            &format!(
                "{}    review:\n      seat: seat-c\n      max_returns: 2\n",
                handoff("core/flow/second", "output", "")
            )
        ),
        step("second", "seat-b", "")
    );
    let dir = full(&steps, &[], &[]);
    let root = dir.path();
    let line = line_after(root, WF, "- id: first", "    review:");
    let hits = refused_at(
        root,
        WF,
        &[line],
        &["review"],
        "step-level review beside a hand-off",
    );
    for f in &hits {
        assert!(f.fix.contains("handoff"), "the fix names handoff: {f:#?}");
    }

    // Without a hand-off.
    let steps = format!(
        "{}{}",
        step("first", "seat-a", "    review:\n      seat: seat-c\n"),
        step("second", "seat-b", "")
    );
    let dir = full(&steps, &[], &[]);
    let root = dir.path();
    let line = line_after(root, WF, "- id: first", "review:");
    let hits = refused_at(
        root,
        WF,
        &[line],
        &["review"],
        "step-level review, no hand-off",
    );
    for f in &hits {
        assert!(f.fix.contains("handoff"), "the fix names handoff: {f:#?}");
    }

    // Flow style.
    let steps = format!(
        "{}{}",
        step(
            "first",
            "seat-a",
            "    review: { seat: seat-c, max_returns: 2 }\n"
        ),
        step("second", "seat-b", "")
    );
    let dir = full(&steps, &[], &[]);
    let root = dir.path();
    let line = line_after(root, WF, "- id: first", "review:");
    refused_at(
        root,
        WF,
        &[line],
        &["review"],
        "flow-style step-level review",
    );

    // A reviewed hand-off keeps `review` out of the run graph.
    let dir = into_step(&review(&["seat: seat-c"]));
    let s = step_of(dir.path(), "flow", "first");
    assert!(
        !s.run_graph.iter().any(|k| k == "review" || k == "handoff"),
        "{:?}",
        s.run_graph
    );
}

// ------------------------------------------------------------ R7: fan-in only

/// R7 (D14): a fan-out step declares no hand-off, reviewed or not (error
/// at its `handoff:` line); the reviewed hand-off of a fan-out's work sits
/// on its fan-in and validates, its declaration kept.
#[test]
fn a_branch_reviewed_hand_off_sits_on_a_fan_in_only() {
    let fan_in = format!(
        "  - id: spread\n    seats:\n      - seat-a\n      - seat-b\n    instruction: Work on your share.\n  - id: gather\n    seat: seat-c\n    instruction: Gather.\n    join:\n      from: spread\n{}{}",
        handoff(
            "core/flow/after",
            "output",
            &review(&["seat: seat-a", "max_returns: 1"])
        ),
        step("after", "seat-b", "")
    );
    let dir = full(&fan_in, &[], &[]);
    let root = dir.path();
    assert_clean(root, "a reviewed hand-off on a fan-in");
    assert_eq!(
        review_of(root, "flow", "gather"),
        Some(decl("seat-a", 1, None, review_line(root, "gather")))
    );
    let snap = snapshot(root);
    let gather = snap.workflows()["flow"]
        .steps
        .iter()
        .find(|s| s.id == "gather")
        .unwrap();
    assert!(gather.join.is_some());

    // A fan-in reviewed by another team's seat, with the entry.
    let fan_in_away = format!(
        "  - id: spread\n    seats:\n      - seat-a\n      - seat-b\n    instruction: Work on your share.\n  - id: gather\n    seat: seat-c\n    instruction: Gather.\n    join:\n      from: spread\n{}",
        handoff("side/other", "output", &review(&["seat: seat-yonder"]))
    );
    let dir = full(&fan_in_away, &[], &["core/flow"]);
    assert_clean(dir.path(), "a fan-in reviewed by another team");

    // On the fan-out step itself: refused at its `handoff:` line.
    let fan_out = format!(
        "  - id: spread\n    seats:\n      - seat-a\n      - seat-b\n    instruction: Work on your share.\n{}  - id: gather\n    seat: seat-c\n    instruction: Gather.\n    join:\n      from: spread\n",
        handoff("core/flow/gather", "output", &review(&["seat: seat-c"]))
    );
    let dir = full(&fan_out, &[], &[]);
    let root = dir.path();
    let line = line_after(root, WF, "- id: spread", "handoff:");
    refused_at(
        root,
        WF,
        &[line],
        &["handoff"],
        "a reviewed hand-off on a fan-out",
    );
}

// ------------------------------------------------------------ R8: self-review

/// R8: a seat that reviews its own step's hand-off is a warning (not an
/// error) at the review's `review:` or `seat:` line; the snapshot keeps
/// the declaration. A fan-in reviewed by one of its own branch seats is no
/// self-review.
#[test]
fn a_seat_reviewing_its_own_step_is_a_warning() {
    let dir = into_step(&review(&["seat: seat-a", "max_returns: 1"]));
    let root = dir.path();
    let loaded = load(root).unwrap();
    assert!(
        errors(&loaded.findings).is_empty(),
        "{:#?}",
        loaded.findings
    );
    let lines = [review_line(root, "first"), review_seat_line(root, "first")];
    let warns: Vec<&Finding> = warnings(&loaded.findings)
        .into_iter()
        .filter(|f| f.file == WF && lines.contains(&f.line) && f.message.contains("seat-a"))
        .collect();
    assert_eq!(
        warns.len(),
        1,
        "one warning naming the seat: {:#?}",
        loaded.findings
    );
    assert_eq!(warns[0].severity, Severity::Warning);
    assert!(!warns[0].fix.trim().is_empty(), "{:#?}", warns[0]);
    let snap = loaded.snapshot.expect("a warning keeps the snapshot");
    let first = snap.workflows()["flow"]
        .steps
        .iter()
        .find(|s| s.id == "first")
        .unwrap()
        .clone();
    assert_eq!(first.handoff.unwrap().review.unwrap().seat, "seat-a");

    // Another seat: no warning.
    let dir = into_step(&review(&["seat: seat-b"]));
    assert_clean(dir.path(), "another seat reviews");
}

// ------------------------------------------------------------ R9: templates and fixtures

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture(name: &str) -> PathBuf {
    repo().join("fixtures/projects").join(name)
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

/// The fixture's base folder name: the valid review fixture, and its
/// variant whose reviewer team does not accept the sending workflow.
const REVIEW_FIXTURE: &str = "review-gates";
const UNACCEPTED_FIXTURE: &str = "review-gates-unaccepted";

/// R9: every template validates; the sample's reviewed hand-off parses
/// with the reviewer and `max_returns` of `fixtures/templates/sample.json`
/// at its `review:` line; the review fixture validates with no finding and
/// declares an AI reviewer of another team, a person reviewer, a reviewed
/// fan-in and a reviewed hand-off into a gate step; the unaccepted variant
/// fails only at its review's `seat:` line, the fix naming `company.yaml`.
#[test]
fn the_templates_and_fixtures_validate() {
    // Templates.
    for group in ["departments", "roles", "samples"] {
        if let Ok(entries) = std::fs::read_dir(repo().join("templates").join(group)) {
            for e in entries {
                let p = e.unwrap().path();
                if !p.join("company.yaml").is_file() {
                    continue;
                }
                let loaded = load(&p).unwrap();
                assert!(
                    errors(&loaded.findings).is_empty(),
                    "{}: no error: {:#?}",
                    p.display(),
                    loaded.findings
                );
                assert!(
                    !loaded.findings.iter().any(|f| f.message.contains("review")),
                    "{}: no review finding: {:#?}",
                    p.display(),
                    loaded.findings
                );
            }
        }
    }

    // The sample's reviewed hand-off.
    let expect = sample_json();
    let flow = &expect["report_flow"];
    let wf = s(&flow["workflow"]);
    let sample = repo().join("templates/samples").join(s(&expect["sample"]));
    let snap = snapshot(&sample);
    let reviewed: Vec<&am_config::Step> = snap.workflows()[wf]
        .steps
        .iter()
        .filter(|st| st.handoff.as_ref().is_some_and(|h| h.review.is_some()))
        .collect();
    assert_eq!(
        reviewed.len(),
        1,
        "one reviewed hand-off in the report flow"
    );
    let st = reviewed[0];
    assert_eq!(st.seat.as_deref(), Some(s(&flow["report_seat"])));
    let r = st.handoff.as_ref().unwrap().review.clone().unwrap();
    assert_eq!(r.seat, s(&flow["reviewer"]));
    assert_eq!(r.max_returns as u64, flow["max_returns"].as_u64().unwrap());
    let text = std::fs::read_to_string(sample.join(format!("workflows/{wf}.yaml"))).unwrap();
    assert_eq!(text.lines().nth(r.line - 1).unwrap().trim(), "review:");

    // The review fixture: no finding at all.
    let root = fixture(REVIEW_FIXTURE);
    let loaded = load(&root).unwrap();
    assert!(loaded.findings.is_empty(), "{:#?}", loaded.findings);
    let snap = loaded.snapshot.unwrap();
    let team_of = |seat: &str| -> String {
        snap.seats()
            .get(seat)
            .unwrap_or_else(|| panic!("seat {seat}"))
            .team
            .clone()
    };
    let has_model = |seat: &str| snap.seats()[seat].model.is_some();
    let mut other_team_ai = 0;
    let mut person = 0;
    let mut fan_in = 0;
    let mut into_gate = 0;
    for w in snap.workflows().values() {
        for (i, st) in w.steps.iter().enumerate() {
            let Some(h) = &st.handoff else { continue };
            let Some(r) = &h.review else { continue };
            assert!((0..=5).contains(&r.max_returns));
            if has_model(&r.seat) && team_of(&r.seat) != w.team {
                other_team_ai += 1;
            }
            if !has_model(&r.seat) {
                person += 1;
            }
            if st.join.is_some() {
                fan_in += 1;
            }
            if h.to_step.is_some() && w.steps.get(i + 1).is_some_and(|n| n.gate.is_some()) {
                into_gate += 1;
            }
        }
    }
    assert!(other_team_ai >= 1, "an AI reviewer of another team");
    assert!(person >= 1, "a person reviewer");
    assert!(fan_in >= 1, "a reviewed fan-in");
    assert!(into_gate >= 1, "a reviewed hand-off into a gate step");

    // The unaccepted variant: one error, at the review's `seat:` line.
    let root = fixture(UNACCEPTED_FIXTURE);
    let loaded = load(&root).unwrap();
    let errs = errors(&loaded.findings);
    assert_eq!(errs.len(), 1, "one error: {:#?}", loaded.findings);
    let f = errs[0];
    let text = std::fs::read_to_string(root.join(&f.file)).unwrap();
    let at = text.lines().nth(f.line as usize - 1).unwrap().trim();
    assert!(
        at.starts_with("seat:"),
        "at the review's seat line: {at:?} {f:#?}"
    );
    let above: Vec<&str> = text.lines().take(f.line as usize - 1).collect();
    assert_eq!(above.last().map(|l| l.trim()), Some("review:"), "{f:#?}");
    assert!(f.fix.contains("company.yaml"), "{f:#?}");
    assert!(loaded.snapshot.is_none());
}

/// R3 on the sample (matrix row 13): removing the reviewer team's `accepts`
/// entry from a copy of the sample makes validation fail at the review's
/// `seat:` line; the fix names `company.yaml`, the entry and the team.
/// The receiving team's own entry is left alone. Ids from
/// `fixtures/templates/sample.json`.
#[test]
fn removing_the_reviewers_accepts_entry_refuses_the_sample_at_the_review_seat_line() {
    let expect = sample_json();
    let flow = &expect["report_flow"];
    let wf = s(&flow["workflow"]);
    let sending = s(&expect["workflows"][wf]);
    let entry = format!("{sending}/{wf}");
    let reviewer = s(&flow["reviewer"]);
    let team = expect["teams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| {
            t["seats"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| s(x) == reviewer)
        })
        .map(|t| s(&t["id"]).to_string())
        .expect("the reviewer's team");
    assert_ne!(team, sending);

    let original = repo().join("templates/samples").join(s(&expect["sample"]));
    let review = snapshot(&original).workflows()[wf]
        .steps
        .iter()
        .find_map(|st| st.handoff.as_ref().and_then(|h| h.review.clone()))
        .expect("the reviewed hand-off");

    let dir = tempfile::tempdir().unwrap();
    copy_dir(&original, dir.path());
    let text = std::fs::read_to_string(dir.path().join("company.yaml")).unwrap();
    let mut out: Vec<String> = Vec::new();
    let mut in_team = false;
    let mut removed = false;
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with("- id:") && l.starts_with("  - ") {
            in_team = t == format!("- id: {team}");
        } else if !l.starts_with(' ') {
            in_team = false;
        }
        if in_team && t == format!("- {entry}") {
            removed = true;
            continue;
        }
        out.push(l.to_string());
    }
    assert!(
        removed,
        "the entry is in the reviewer team's block:\n{text}"
    );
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
    assert!(!errs.is_empty(), "{:#?}", loaded.findings);
    let file = format!("workflows/{wf}.yaml");
    let wf_text = std::fs::read_to_string(dir.path().join(&file)).unwrap();
    let seat_line = wf_text
        .lines()
        .enumerate()
        .skip(review.line)
        .find(|(_, l)| l.trim_start().starts_with("seat:"))
        .map(|(i, _)| i as u32 + 1)
        .unwrap();
    let hit = errs
        .iter()
        .find(|f| f.file == file && f.line == seat_line)
        .unwrap_or_else(|| panic!("an error at {file}:{seat_line}: {:#?}", loaded.findings));
    assert!(
        hit.message.contains(&team) && hit.message.contains(&entry),
        "{hit:#?}"
    );
    assert!(
        hit.fix.contains("company.yaml") && hit.fix.contains(&entry) && hit.fix.contains(&team),
        "{hit:#?}"
    );
    assert!(loaded.snapshot.is_none());
}

// ------------------------------------------------------------ 3.16b (b)

/// `flow`: `first` (seat-a) declares `document: doc-one` and hands off to
/// the next step `second` (seat-b) with `payload` and `review_block`.
fn document_into_step(payload: &str, review_block: &str) -> tempfile::TempDir {
    let steps = format!(
        "{}{}",
        step(
            "first",
            "seat-a",
            &format!(
                "    document: doc-one\n{}",
                handoff("core/flow/second", payload, review_block)
            )
        ),
        step("second", "seat-b", "")
    );
    full(&steps, &[], &[])
}

/// 3.16b owner item (b) (AD-42 "Approve makes current what was seen"): a
/// `review:` on a `payload: output` hand-off from a step that declares
/// `document:` is an error at the hand-off's `review:` or `payload:` line
/// of the workflow file, its message naming `payload: output` and its fix
/// naming `payload: document:` (the reviewer would see the final message
/// while the approve makes the document version current). Block and flow
/// style alike. `payload: document:doc-one` with the same review, the same
/// output hand-off without a review, and a reviewed output hand-off from a
/// step with no `document:` all validate.
#[test]
fn a_reviewed_output_hand_off_from_a_document_step_is_an_error() {
    for (what, block) in [
        ("block style", review(&["seat: seat-b"])),
        (
            "flow style",
            "      review: { seat: seat-b, max_returns: 1 }\n".to_string(),
        ),
    ] {
        let dir = document_into_step("output", &block);
        let root = dir.path();
        let review_at = review_line(root, "first");
        let payload_at = line_after(root, WF, "- id: first", "payload:");
        let hits = refused_at(
            root,
            WF,
            &[review_at, payload_at],
            &["payload: output"],
            what,
        );
        assert!(
            hits.iter().any(|f| f.fix.contains("payload: document:")),
            "{what}: the fix names `payload: document:<id>`: {hits:#?}"
        );
        assert!(
            hits.iter().all(|f| f.severity == Severity::Error),
            "{what}: {hits:#?}"
        );
        no_unknown_key(&dir, what);
    }

    let fixed = document_into_step("document:doc-one", &review(&["seat: seat-b"]));
    assert_clean(fixed.path(), "a reviewed document payload");
    let unreviewed = document_into_step("output", "");
    assert_clean(unreviewed.path(), "an unreviewed output hand-off");
    let plain = into_step(&review(&["seat: seat-b"]));
    assert_clean(
        plain.path(),
        "a reviewed output hand-off of a step with no document",
    );
}
