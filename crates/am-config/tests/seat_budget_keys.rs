//! Story 5.9 (R9, R19; AD-9, AD-15; DR-361 (6)): a seat's `budget:` gains
//! `scheduled_per_run` and `on_breach`, and a step's `limits:` gains
//! `max_records`. Each is read, refused when it is not a value it takes, and
//! classified: raising or removing a cap, and asking again where a seat
//! stopped, are privilege-widening; the other way is not. Written before the
//! keys exist.
#![forbid(unsafe_code)]

mod common;

use std::path::Path;
use std::sync::Arc;

use am_config::{ConfigEdit, ConfigWriter, EditOp, OnBreach};
use am_domain::widening::Widening;
use am_testkit::InMemoryConfigHistory;
use common::{errors, findings, project_with, snapshot};
use serde_json::{Value, json};

const SEAT: &str = "seats/beta.md";
const FLOW: &str = "workflows/flow.yaml";

fn seat(budget: &str) -> String {
    format!("---\nschema_version: 2\nname: Beta\nrole: Analyst\nteam: core\n{budget}---\nRead.\n")
}

fn flow(limits: &str) -> String {
    format!(
        "schema_version: 2\nname: Flow\nteam: core\nsteps:\n  - id: read\n    seat: beta\n    instruction: Read it.\n{limits}"
    )
}

fn set(path: &[&str], value: Value) -> EditOp {
    EditOp::Set {
        path: path.iter().map(|s| s.to_string()).collect(),
        value,
    }
}

fn remove(path: &[&str]) -> EditOp {
    EditOp::Remove {
        path: path.iter().map(|s| s.to_string()).collect(),
    }
}

fn found(root: &Path, file: &str, op: EditOp) -> Vec<Widening> {
    ConfigWriter::open(root, Arc::new(InMemoryConfigHistory::default()))
        .unwrap()
        .classify_edit(&ConfigEdit {
            file: file.into(),
            ops: vec![op],
            body: None,
        })
        .unwrap_or_else(|e| panic!("{file}: {e}"))
}

/// One `cap_raised` whose sentence holds each of `words`.
#[track_caller]
fn raised(ws: &[Widening], words: &[&str]) {
    assert_eq!(ws.len(), 1, "{ws:?}");
    assert_eq!(ws[0].kind.as_str(), "cap_raised", "{ws:?}");
    for w in words {
        assert!(ws[0].sentence.contains(w), "{w}: {}", ws[0].sentence);
    }
}

#[test]
fn a_seat_budget_reads_its_scheduled_cap_and_what_a_breach_does() {
    let dir = project_with(&[(
        SEAT,
        &seat("budget:\n  per_run: 3\n  scheduled_per_run: 1.5\n  on_breach: stop\n"),
    )]);
    let budget = snapshot(dir.path()).seats()["beta"].budget.clone().unwrap();
    assert_eq!(budget.per_run, Some(3_000_000));
    assert_eq!(budget.scheduled_per_run, Some(1_500_000));
    assert_eq!(budget.on_breach, OnBreach::Stop);

    let dir = project_with(&[(SEAT, &seat("budget:\n  per_run: 3\n"))]);
    let budget = snapshot(dir.path()).seats()["beta"].budget.clone().unwrap();
    assert_eq!(budget.scheduled_per_run, None);
    assert_eq!(budget.on_breach, OnBreach::Ask, "a breach asks by default");
}

#[test]
fn a_breach_can_only_ask_or_stop() {
    let dir = project_with(&[(SEAT, &seat("budget:\n  on_breach: carry_on\n"))]);
    let all = findings(dir.path());
    assert!(
        errors(&all)
            .iter()
            .any(|f| f.file == SEAT && f.line == 7 && f.message.contains("on_breach")),
        "{all:#?}"
    );
}

#[test]
fn the_scheduled_cap_is_classified_as_any_cap() {
    let dir = project_with(&[(SEAT, &seat("budget:\n  scheduled_per_run: 2\n"))]);
    let r = dir.path();
    let key = &["budget", "scheduled_per_run"];
    raised(
        &found(r, SEAT, set(key, json!(3))),
        &["beta", "scheduled_per_run", "from 2 to 3"],
    );
    raised(&found(r, SEAT, remove(key)), &["to no cap"]);
    assert!(found(r, SEAT, set(key, json!(1))).is_empty());
}

#[test]
fn asking_where_a_seat_stopped_is_widening_and_stopping_is_not() {
    let stops = project_with(&[(SEAT, &seat("budget:\n  per_run: 2\n  on_breach: stop\n"))]);
    let key = &["budget", "on_breach"];
    raised(
        &found(stops.path(), SEAT, set(key, json!("ask"))),
        &["beta", "budget"],
    );
    raised(&found(stops.path(), SEAT, remove(key)), &["beta"]);
    let asks = project_with(&[(SEAT, &seat("budget:\n  per_run: 2\n"))]);
    assert!(found(asks.path(), SEAT, set(key, json!("stop"))).is_empty());
}

#[test]
fn a_step_reads_at_most_the_records_its_limits_name() {
    let dir = project_with(&[
        (SEAT, &seat("")),
        (FLOW, &flow("    limits: { max_records: 25 }\n")),
    ]);
    let snap = snapshot(dir.path());
    assert_eq!(
        snap.workflows()["flow"].steps[0].limits.max_records,
        Some(25)
    );
    let r = dir.path();
    let key = &["steps", "0", "limits", "max_records"];
    raised(
        &found(r, FLOW, set(key, json!(26))),
        &["flow", "max_records", "25", "26"],
    );
    raised(&found(r, FLOW, remove(key)), &["no cap"]);
    assert!(found(r, FLOW, set(key, json!(1))).is_empty());

    let none = project_with(&[(SEAT, &seat("")), (FLOW, &flow(""))]);
    let snap = snapshot(none.path());
    assert_eq!(snap.workflows()["flow"].steps[0].limits.max_records, None);

    for bad in ["0", "10001", "many"] {
        let dir = project_with(&[
            (SEAT, &seat("")),
            (
                FLOW,
                &flow(&format!("    limits: {{ max_records: {bad} }}\n")),
            ),
        ]);
        let all = findings(dir.path());
        assert!(
            errors(&all)
                .iter()
                .any(|f| f.message.contains("max_records")),
            "{bad}: {all:#?}"
        );
    }
}
