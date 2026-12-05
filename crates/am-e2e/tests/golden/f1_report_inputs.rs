//! Epic 4 story 22 on the golden flow (AD-42 *Reviewer sees the producing
//! step's inputs*, AD-36; matrix row 10; DR-290, DR-291).
//!
//! - The flow's receiving step's instruction names only the ids it receives
//!   (and the document it writes itself): the expected set is read from
//!   `fixtures/golden/<flow>/report_inputs.json`. The sample's old line
//!   named a document the step never receives.
//! - On the golden scripts, the receiving step's request holds exactly one
//!   fenced input, the hand-off that carries the received document.
//! - The receiving step's review is shown that hand-off as `input:<its label>`
//!   (and nothing else: no review note), and the gate passes: the run ends
//!   succeeded with the review's release, its verdict recording the kind
//!   `handoff`.
//! - The sample validates with no error.
//!
//! Every sample id is read from `fixtures/`; this file spells none (AD-23).
//! FakeLlm only (the golden router). Written before the shown inputs and
//! the sample's line change (tester, 2026-12-05).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/mod.rs"]
mod rig;

use std::collections::BTreeSet;

use am_config::ConfigSnapshot;
use rig::*;
use serde::Deserialize;

/// `fixtures/golden/<flow>/report_inputs.json`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    #[allow(dead_code)]
    about: String,
    workflow: String,
    step: String,
    /// `document:<id>` or `table:<id>` entries.
    receives: Vec<String>,
    /// The verdict the golden scripts' last review of the step ends with.
    last_verdict: String,
}

fn expected() -> Expected {
    serde_json::from_str(&read(&home().join("report_inputs.json")))
        .unwrap_or_else(|e| panic!("report_inputs.json: {e}"))
}

/// Every document a step of any workflow declares, and every table.
fn known_ids(snapshot: &ConfigSnapshot) -> Vec<(String, String)> {
    let mut out: BTreeSet<(String, String)> = BTreeSet::new();
    for w in snapshot.workflows().values() {
        for s in &w.steps {
            if let Some(d) = &s.document {
                out.insert(("document".into(), d.clone()));
            }
        }
    }
    for t in snapshot.tables().keys() {
        out.insert(("table".into(), t.clone()));
    }
    out.into_iter().collect()
}

/// `text` names `id` as a whole token (letters, digits, `-` and `_`
/// continue a token).
fn names_id(text: &str, id: &str) -> bool {
    let cont =
        |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    text.match_indices(id).any(|(at, _)| {
        !cont(text[..at].chars().next_back()) && !cont(text[at + id.len()..].chars().next())
    })
}

/// The labels of the fenced (untrusted) user parts of a served request.
fn fenced_labels(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .filter(|l| l.starts_with("user ") && l.contains(" untrusted `"))
        .filter_map(|l| l.split('`').nth(1).map(str::to_string))
        .collect()
}

/// Matrix row 10, the instruction: the receiving step names only the ids it
/// receives (from `fixtures/`) and the document it writes. It fails on the
/// sample's old line, which named a document the step is never handed.
#[test]
fn the_report_instruction_names_only_ids_it_receives() {
    let g = golden();
    let want = expected();
    assert_eq!(
        want.workflow, g.workflow,
        "the fixture is the golden flow's"
    );
    let snapshot = load(&g);
    let flow = flow_of(&g, &snapshot);
    let step = flow
        .steps
        .iter()
        .find(|s| s.id == want.step)
        .unwrap_or_else(|| panic!("the flow has the step of report_inputs.json"));
    let own = step.document.clone();
    let mut stray = Vec::new();
    for (kind, id) in known_ids(&snapshot) {
        if !names_id(&step.instruction, &id) || own.as_deref() == Some(id.as_str()) {
            continue;
        }
        if !want.receives.contains(&format!("{kind}:{id}")) {
            stray.push(format!("{kind}:{id}"));
        }
    }
    assert!(
        stray.is_empty(),
        "the step's instruction names ids it never receives: {stray:?}\n{}",
        step.instruction
    );
    for r in &want.receives {
        let id = r.split_once(':').map(|(_, id)| id).unwrap_or(r);
        assert!(
            names_id(&step.instruction, id),
            "the instruction names what it receives ({id}): {}",
            step.instruction
        );
    }
}

/// Matrix row 10, the run: on the golden scripts, the receiving step's first
/// request holds exactly one fenced input, a hand-off whose delivery
/// carries the received document; every review of its output is shown that
/// hand-off, and only it, as `input:<label>`; the review passes and the run
/// ends succeeded; the verdict records `handoff`. The sample validates.
#[tokio::test]
async fn the_reports_review_is_shown_the_hand_off_it_received_and_passes() {
    let g = golden();
    let want = expected();
    let received: Vec<String> = want
        .receives
        .iter()
        .filter_map(|r| r.strip_prefix("document:").map(str::to_string))
        .collect();
    assert_eq!(received.len(), 1, "{want:?}");

    let pass = pass(&g, Plant::None).await;

    assert_eq!(pass.code, 0, "agentic run exits 0");
    let receiving: Vec<&Served> = pass.served.iter().filter(|s| s.step == want.step).collect();
    assert!(!receiving.is_empty(), "the receiving step was served");
    let fenced = fenced_labels(&receiving[0].request);
    assert_eq!(
        fenced.len(),
        1,
        "one fenced input: {:#?}",
        receiving[0].request
    );
    let label = fenced[0].clone();
    assert!(label.starts_with("handoff:"), "{label}");

    let j = pass.journal();
    let run = j
        .runs
        .iter()
        .find(|r| r.workflow == g.workflow)
        .cloned()
        .expect("the flow's run");
    assert_eq!(run.status, "succeeded", "the run ends succeeded");
    let reader = am_store::Reader::open(&pass.db()).unwrap();
    let delivery = reader
        .deliveries_of_run(&run.id)
        .unwrap()
        .into_iter()
        .find(|d| d.label == label)
        .unwrap_or_else(|| panic!("the delivery `{label}`"));
    assert_eq!(
        delivery.payload_document.as_deref(),
        Some(received[0].as_str()),
        "the hand-off carries the received document"
    );

    let review_key = format!("{}.review", want.step);
    let reviews: Vec<&Served> = pass
        .served
        .iter()
        .filter(|s| s.step == review_key)
        .collect();
    assert!(!reviews.is_empty(), "the review was served");
    for r in &reviews {
        let inputs: Vec<String> = fenced_labels(&r.request)
            .into_iter()
            .filter(|l| l.starts_with("input:"))
            .collect();
        assert_eq!(
            inputs,
            vec![format!("input:{label}")],
            "the review is shown the hand-off the receiving step received, only it: {:#?}",
            r.request
        );
    }
    let verdicts = reader.verdicts_of_run(&run.id).unwrap();
    let last = verdicts.last().expect("a verdict");
    assert_eq!(last.verdict, want.last_verdict, "{verdicts:#?}");
    assert_eq!(last.shown_kinds.as_deref(), Some("handoff"));

    let validated = validate(&[
        "--template".to_string(),
        g.sample_dir().to_string_lossy().into_owned(),
    ]);
    assert_eq!(validated.code, 0, "{}", validated.all());
}
