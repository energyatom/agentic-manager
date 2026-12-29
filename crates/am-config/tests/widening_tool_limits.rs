//! Story 12.2 (AD-11, AD-15; DR-546): a seat's `tool_limits`. The limit in
//! force is the seat's, else the project's in `tools.yaml`, else the
//! tool's own default; an edit that raises the one in force for a seat is
//! widening, whatever it does to the file. Written before the field exists.
//!
//! In the `valid` fixture `tools.yaml` allows `web_search` 5 uses a step;
//! `read_url` has its default of 20.
#![forbid(unsafe_code)]

mod common;

use std::path::Path;
use std::sync::Arc;

use am_config::{ConfigCreate, ConfigEdit, ConfigWriter, EditOp};
use am_domain::widening::Widening;
use am_testkit::InMemoryConfigHistory;
use common::{at, copy_of, edit as text_edit, findings};
use serde_json::{Value, json};

const ALPHA: &str = "seats/alpha.md";

fn limits(of: &[(&str, u32)]) -> Value {
    let one = |(id, n): &(&str, u32)| json!({"id": id, "max_uses_per_step": n});
    Value::Array(of.iter().map(one).collect())
}

fn set(of: &[(&str, u32)]) -> EditOp {
    EditOp::Set {
        path: vec!["tool_limits".into()],
        value: limits(of),
    }
}

fn writer(root: &Path) -> ConfigWriter {
    ConfigWriter::open(root, Arc::new(InMemoryConfigHistory::default())).unwrap()
}

fn found(root: &Path, file: &str, ops: Vec<EditOp>) -> Vec<Widening> {
    writer(root)
        .classify_edit(&ConfigEdit {
            file: file.into(),
            ops,
            body: None,
        })
        .unwrap_or_else(|e| panic!("{file}: {e}"))
}

#[track_caller]
fn raises(ws: &[Widening], subject: &str, from: u32, to: u32) {
    assert_eq!(ws.len(), 1, "{ws:?}");
    assert_eq!(ws[0].kind.as_str(), "cap_raised");
    assert_eq!(ws[0].subject, subject);
    assert!(
        ws[0].sentence.contains(&format!("from {from} to {to}")),
        "{}",
        ws[0].sentence
    );
}

/// `alpha` with `web_search` at `n`, in its file.
fn seat_at(n: u32) -> tempfile::TempDir {
    let p = copy_of("valid");
    text_edit(
        p.path(),
        ALPHA,
        "team: core\n",
        &format!("team: core\ntool_limits:\n  - id: web_search\n    max_uses_per_step: {n}\n"),
    );
    p
}

#[test]
fn a_seats_first_limit_is_judged_against_the_projects_and_the_default() {
    let p = copy_of("valid");
    let r = p.path();
    raises(
        &found(r, ALPHA, vec![set(&[("web_search", 8)])]),
        "alpha",
        5,
        8,
    );
    raises(
        &found(r, ALPHA, vec![set(&[("read_url", 21)])]),
        "alpha",
        20,
        21,
    );
    for not_more in [("web_search", 5), ("web_search", 0), ("read_url", 20)] {
        let ws = found(r, ALPHA, vec![set(&[not_more])]);
        assert!(ws.is_empty(), "{not_more:?}: {ws:?}");
    }
}

#[test]
fn a_limit_raised_or_taken_out_is_widening_and_lowered_is_not() {
    let p = seat_at(3);
    let r = p.path();
    raises(
        &found(r, ALPHA, vec![set(&[("web_search", 4)])]),
        "alpha",
        3,
        4,
    );
    // Taken out: the project's 5 holds again.
    let remove = EditOp::Remove {
        path: vec!["tool_limits".into()],
    };
    raises(&found(r, ALPHA, vec![remove]), "alpha", 3, 5);
    assert!(found(r, ALPHA, vec![set(&[("web_search", 2)])]).is_empty());
    // A limit above the project's, taken out, is lowered.
    let p = seat_at(9);
    let remove = EditOp::Remove {
        path: vec!["tool_limits".into()],
    };
    assert!(found(p.path(), ALPHA, vec![remove]).is_empty());
}

#[test]
fn a_raise_of_the_projects_limit_is_said_once() {
    let p = seat_at(3);
    let raise = EditOp::Set {
        path: ["builtin", "0", "max_uses_per_step"]
            .map(String::from)
            .to_vec(),
        value: json!(10),
    };
    raises(
        &found(p.path(), "tools.yaml", vec![raise]),
        "web_search",
        5,
        10,
    );
}

#[test]
fn a_new_seat_that_may_do_more_than_the_project_says_is_widening() {
    let p = copy_of("valid");
    let text = std::fs::read_to_string(p.path().join(ALPHA)).unwrap();
    let new = |n: u32| {
        let text = text.replacen(
            "team: core\n",
            &format!("team: core\ntool_limits:\n  - id: web_search\n    max_uses_per_step: {n}\n"),
            1,
        );
        writer(p.path())
            .classify_create(&ConfigCreate {
                file: "seats/gamma.md".into(),
                bytes: text.into_bytes(),
                audit: Vec::new(),
            })
            .unwrap()
            .into_iter()
            .filter(|w| w.sentence.contains("web_search uses per step"))
            .collect::<Vec<_>>()
    };
    raises(&new(6), "gamma", 5, 6);
    assert!(new(5).is_empty());
}

#[test]
fn a_limit_that_cannot_hold_is_an_error_at_its_line() {
    let p = copy_of("valid");
    text_edit(
        p.path(),
        ALPHA,
        "team: core\n",
        "team: core\ntool_limits:\n  - id: web_search\n    max_uses_per_step: 3\n  - id: web_search\n    max_uses_per_step: 4\n  - id: notes/list_notes\n    max_uses_per_step: 4\n  - id: read_url\n  - id: arxiv\n    max_uses_per_step: 10001\n",
    );
    let found = findings(p.path());
    // `tool_limits:` is the file's sixth line.
    let line = 6;
    at(
        &found,
        ALPHA,
        line + 3,
        "tool limit 'web_search' appears twice",
    );
    at(&found, ALPHA, line + 5, "unknown tool 'notes/list_notes'");
    at(&found, ALPHA, line + 7, "max_uses_per_step");
    at(&found, ALPHA, line + 9, "max_uses_per_step");
}
