//! Epic 4 story 33 ('4.33a'; DR-369, creation half; owner, 2026-12-15:
//! "size bounds at creation too"): `ProposalArgs::check` refuses, in words
//! naming no model text, more than 50 ops in a patch, 200 ops in all, a
//! value over 64 KiB, all patches over 256 KiB, a path segment over 256
//! bytes and a file path component that starts with `.`. Through the
//! parse (the model's JSON) and through `RaiseProposal` with typed
//! arguments that skipped the parse, nothing is written.
//!
//! API pinned in `support/proposal_rig.rs`. Written before the code.
#![forbid(unsafe_code)]

#[path = "support/proposal_rig.rs"]
mod proposal_rig;

use am_domain::Taint;
use am_domain::proposal::{
    ConfigPatch, MAX_OPS, MAX_OPS_PER_PATCH, MAX_PATCHES_BYTES, MAX_SEGMENT_BYTES, MAX_VALUE_BYTES,
    PatchOp, ProposalArgs,
};
use proposal_rig::*;
use serde_json::{Value, json};

fn set(path: &[&str], value: Value) -> Value {
    json!({"op": "set", "path": path, "value": value})
}

fn with_patches(patches: Value) -> String {
    json!({"patches": patches, "summary": "A bounded change."}).to_string()
}

/// One patch of `n` small ops on `file`.
fn ops(file: &str, n: usize) -> Value {
    let ops: Vec<Value> = (0..n)
        .map(|i| set(&["k", &format!("v{i}")], json!(i)))
        .collect();
    json!({"file": file, "ops": ops})
}

/// Every over-bound argument, by name, as the model would send it.
fn over_bounds() -> Vec<(&'static str, String)> {
    let big = "x".repeat(MAX_VALUE_BYTES + 1);
    let near = "y".repeat(MAX_VALUE_BYTES - 64);
    let five_near: Vec<Value> = (0..5)
        .map(|i| json!({"file": format!("seats/s{i}.yaml"), "ops": [set(&["k"], json!(near))]}))
        .collect();
    let five_of_41: Vec<Value> = (0..5)
        .map(|i| ops(&format!("seats/s{i}.yaml"), 41))
        .collect();
    vec![
        (
            "ops per patch",
            with_patches(json!([ops("seats/a.yaml", MAX_OPS_PER_PATCH + 1)])),
        ),
        ("ops in all", with_patches(Value::Array(five_of_41))),
        (
            "value size",
            with_patches(json!([{"file": "seats/a.yaml", "ops": [set(&["k"], json!(big))]}])),
        ),
        ("all patches size", with_patches(Value::Array(five_near))),
        (
            "segment size",
            with_patches(
                json!([{"file": "seats/a.yaml", "ops": [set(&[&"s".repeat(MAX_SEGMENT_BYTES + 1)], json!(1))]}]),
            ),
        ),
        (
            "dot file",
            with_patches(json!([{"file": ".git/config", "ops": [set(&["core"], json!(1))]}])),
        ),
        (
            "dot component",
            with_patches(json!([{"file": "seats/.hidden.yaml", "ops": [set(&["k"], json!(1))]}])),
        ),
    ]
}

#[test]
fn the_limits_are_the_owners() {
    assert_eq!(MAX_OPS_PER_PATCH, 50);
    assert_eq!(MAX_OPS, 200);
    assert_eq!(MAX_VALUE_BYTES, 65_536);
    assert_eq!(MAX_PATCHES_BYTES, 262_144);
    assert_eq!(MAX_SEGMENT_BYTES, 256);
}

#[test]
fn the_parse_refuses_every_over_bound_argument_in_words() {
    for (what, json) in over_bounds() {
        let words = am_store::parse_proposal_args(&json).expect_err(what);
        assert!(!words.trim().is_empty(), "{what}");
        assert!(
            !words.contains("xxxxxxxx"),
            "{what}: no model text: {words}"
        );
    }
    // At the bounds, it is accepted.
    let at = with_patches(json!([ops("seats/a.yaml", MAX_OPS_PER_PATCH)]));
    am_store::parse_proposal_args(&at).expect("50 ops");
    let four: Vec<Value> = (0..4)
        .map(|i| ops(&format!("seats/s{i}.yaml"), 50))
        .collect();
    am_store::parse_proposal_args(&with_patches(Value::Array(four))).expect("200 ops");
    let seg = with_patches(
        json!([{"file": "seats/a.yaml", "ops": [set(&[&"s".repeat(MAX_SEGMENT_BYTES)], json!(1))]}]),
    );
    am_store::parse_proposal_args(&seg).expect("a 256-byte segment");
}

#[test]
fn the_raise_refuses_typed_over_bound_arguments_and_writes_nothing() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let call = r.issue(&a, 1, Taint::Clean);
    let typed = |file: &str, ops: Vec<PatchOp>| ProposalArgs {
        patches: vec![ConfigPatch {
            file: file.into(),
            ops,
        }],
        summary: "A bounded change.".into(),
        sources: vec![],
        estimate_micro: None,
    };
    let small = |i: usize| PatchOp::Set {
        path: vec!["k".into(), format!("v{i}")],
        value_json: "1".into(),
    };
    for (what, args) in [
        (
            "ops per patch",
            typed("seats/a.yaml", (0..51).map(small).collect()),
        ),
        (
            "value size",
            typed(
                "seats/a.yaml",
                vec![PatchOp::Set {
                    path: vec!["k".into()],
                    value_json: format!("\"{}\"", "x".repeat(MAX_VALUE_BYTES)),
                }],
            ),
        ),
        ("dot file", typed(".git/config", vec![small(0)])),
    ] {
        let before = r.state();
        assert!(r.raise_as(a.actor(), &a, &call, 1, args).is_err(), "{what}");
        assert_eq!(r.state(), before, "{what}: nothing written");
    }
    assert_eq!(r.reader().tool_calls(&a.id).unwrap()[0].status, "issued");
}
