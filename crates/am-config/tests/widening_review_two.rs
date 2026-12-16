//! Story 4.17 (AD-15; part a), review round 2: a seat's team change, a
//! step renamed while its hand-off review moves to a model, a step deleted
//! and re-added on a seat the workflow already uses, a created workflow's
//! step caps against the loader's defaults, a join timeout added past its
//! default, the amounts in the cap sentences, and confirmed widening writes
//! racing each other. Written before the fixes.
#![forbid(unsafe_code)]

mod common;

use std::path::Path;
use std::sync::Arc;

use am_config::{ConfigCreate, ConfigEdit, ConfigWriter, EditOp, WriteError};
use am_domain::widening::{Widening, WideningConsent};
use am_domain::{Actor, ConfigHistory};
use am_testkit::InMemoryConfigHistory;
use common::copy_of;
use serde_json::{Value, json};

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn open(root: &Path) -> (ConfigWriter, Arc<InMemoryConfigHistory>) {
    let h = Arc::new(InMemoryConfigHistory::default());
    (ConfigWriter::open(root, h.clone()).unwrap(), h)
}

fn set(path: &[&str], value: Value) -> EditOp {
    EditOp::Set {
        path: path.iter().map(|s| s.to_string()).collect(),
        value,
    }
}

fn edit(file: &str, ops: Vec<EditOp>) -> ConfigEdit {
    ConfigEdit {
        file: file.into(),
        ops,
        body: None,
    }
}

fn read(root: &Path, rel: &str) -> String {
    String::from_utf8(std::fs::read(root.join(rel)).unwrap()).unwrap()
}

fn find<'a>(found: &'a [Widening], kind: &str, value: &str) -> &'a Widening {
    found
        .iter()
        .find(|w| w.kind.as_str() == kind && w.value == value)
        .unwrap_or_else(|| panic!("{kind} {value}: {found:?}"))
}

fn create(file: &str, text: &str) -> ConfigCreate {
    ConfigCreate {
        file: file.into(),
        bytes: text.as_bytes().to_vec(),
        audit: Vec::new(),
    }
}

// ------------------------------------------------------- M1 seat's team

#[test]
fn a_seat_moved_to_another_team_is_widening_naming_both_teams() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    let found = w
        .classify_edit(&edit("seats/beta.md", vec![set(&["team"], json!("core"))]))
        .unwrap();
    let x = find(&found, "seat_team_changed", "core");
    assert_eq!(x.subject, "beta");
    assert!(
        x.sentence.contains("support") && x.sentence.contains("core"),
        "{}",
        x.sentence
    );
    assert!(x.sentence.contains("tables"), "{}", x.sentence);
}

// ---------------------------------------------------- M3 renamed steps

#[test]
fn a_step_renamed_while_its_review_moves_to_a_model_is_gate_weakening() {
    let p = copy_of("review-gates");
    let (w, _) = open(p.path());
    // `make` (reviewed by the person `owner`) becomes `make-two`, reviewed
    // by `checker`, which has a model.
    assert!(read(p.path(), "workflows/personal.yaml").contains("seat: owner"));
    let steps = json!([{
        "id": "make-two",
        "seat": "maker",
        "instruction": "Make the piece of work in a few lines.",
        "handoff": {
            "to": "right/inbound",
            "payload": "output",
            "review": {"seat": "checker", "max_returns": 2, "timeout": "24h"}
        }
    }]);
    let found = w
        .classify_edit(&edit(
            "workflows/personal.yaml",
            vec![set(&["steps"], steps)],
        ))
        .unwrap();
    find(&found, "gate_weakened", "checker");
}

#[test]
fn a_step_deleted_and_re_added_on_a_seat_the_workflow_uses_is_a_seat_move() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    // `gather` (alpha) is deleted; `extra` is added on beta, which already
    // runs `summarise`, and gains gather's place.
    let steps = json!([
        {"id": "summarise", "seat": "beta", "instruction": "Write the summary.", "output_schema": "summary"},
        {"id": "extra", "seat": "beta", "instruction": "List the items added since the last run."}
    ]);
    let found = w
        .classify_edit(&edit("workflows/digest.yaml", vec![set(&["steps"], steps)]))
        .unwrap();
    let x = find(&found, "step_seat", "beta");
    assert_eq!(x.subject, "digest/extra");
}

// -------------------------------------- L3 created workflow, join timeout

const APPROVE: &str = "schema_version: 2\nname: Approve\nteam: left\ndescription: A person approves.\nsteps:\n  - id: make\n    seat: maker\n    instruction: Make it.\n  - id: approve\n    seat: owner\n    instruction: Approve or return it.\n    gate: review\n    max_returns: 4\n";

const JOINED: &str = "schema_version: 2\nname: Joined\nteam: left\ndescription: Two shares, one gathering.\nsteps:\n  - id: spread\n    seats:\n      - maker\n      - helper\n    instruction: Do your share.\n  - id: gather\n    seat: maker\n    instruction: Gather the shares.\n    join:\n      from: spread\n      timeout: 2h\n";

#[test]
fn a_created_workflows_step_caps_are_compared_with_the_loaders_defaults() {
    let p = copy_of("review-gates");
    let (w, _) = open(p.path());
    let found = w
        .classify_create(&create("workflows/approve.yaml", APPROVE))
        .unwrap();
    let x = find(&found, "cap_raised", "step approve max_returns");
    assert!(
        x.sentence.contains("2") && x.sentence.contains("4"),
        "{}",
        x.sentence
    );
    let found = w
        .classify_create(&create("workflows/joined.yaml", JOINED))
        .unwrap();
    let x = find(&found, "cap_raised", "step gather join timeout");
    assert!(
        x.sentence.contains("2h") || x.sentence.contains("7200"),
        "{}",
        x.sentence
    );
}

#[test]
fn a_join_given_a_timeout_past_its_default_is_widening() {
    let p = copy_of("review-gates");
    let (w, _) = open(p.path());
    let found = w
        .classify_edit(&edit(
            "workflows/gathered.yaml",
            vec![set(&["steps", "1", "join", "timeout"], json!("2h"))],
        ))
        .unwrap();
    let x = find(&found, "cap_raised", "step gather join timeout");
    assert!(
        x.sentence.contains("30m") || x.sentence.contains("1800"),
        "{}",
        x.sentence
    );
}

// ------------------------------------------------- L1 amounts in sentences

#[test]
fn a_source_limit_sentence_names_both_amounts() {
    let p = copy_of("sources-ok");
    let (w, _) = open(p.path());
    let file = std::fs::read_dir(p.path().join("sources"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .find(|n| read(p.path(), &format!("sources/{n}")).contains("max_items_per_load"))
        .expect("a fixture Source with max_items_per_load");
    let text = read(p.path(), &format!("sources/{file}"));
    let old: u64 = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("max_items_per_load:"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let found = w
        .classify_edit(&edit(
            &format!("sources/{file}"),
            vec![set(&["limits", "max_items_per_load"], json!(old + 7))],
        ))
        .unwrap();
    let x = find(&found, "cap_raised", "max_items_per_load");
    assert!(
        x.sentence.contains(&old.to_string()) && x.sentence.contains(&(old + 7).to_string()),
        "{}",
        x.sentence
    );
}

// --------------------------------------- L8 racing confirmed widening writes

#[test]
fn confirmed_widening_writes_that_race_apply_only_what_was_shown() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, h) = open(r);
    let w = Arc::new(w);
    // Each consent is shown from the same starting file (per_run 1.5).
    let jobs: Vec<(ConfigEdit, WideningConsent)> = (2..10)
        .map(|n| {
            let e = edit(
                "seats/alpha.md",
                vec![set(&["budget", "per_run"], json!(n))],
            );
            let c = WideningConsent::listed(&w.classify_edit(&e).unwrap());
            (e, c)
        })
        .collect();
    let handles: Vec<_> = jobs
        .into_iter()
        .map(|(e, c)| {
            let w = w.clone();
            std::thread::spawn(move || w.apply_confirmed(owner(), e, &c))
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|t| t.join().unwrap()).collect();
    let mut applied = 0;
    for res in &results {
        match res {
            Ok(_) => applied += 1,
            Err(WriteError::Widening { .. }) => {}
            Err(other) => panic!("only a widening refusal: {other}"),
        }
    }
    assert!(applied >= 1);
    let entries = h.entries(None).unwrap();
    assert_eq!(entries.len(), applied);
    // The first write raised 1.5 to its value, as shown; every later one
    // that applied lowered the cap (no consent needed) or was shown exactly
    // its own raise.
    let first = String::from_utf8(entries[0].before.clone()).unwrap();
    assert!(first.contains("per_run: 1.5"), "{first}");
    for e in &entries[1..] {
        let audits = h.audits(&e.id);
        assert!(
            audits.iter().all(|a| a.action != "config.widened"),
            "a later raise was shown from 1.5, never from the cap it met: {audits:?}"
        );
    }
}
