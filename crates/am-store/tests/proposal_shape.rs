//! Story 4.10 (part 1), the Proposal shape in the domain (AD-10, AD-15,
//! AD-28; plan matrix rows "Not granted / bad args / second call" (the
//! argument half) and "Re-proposal class").
//!
//! The API pinned here (tester, 2026-12-15; the plan's Code Map):
//!
//! ```text
//! am_domain::proposal::ProposalClass { TaintedOrigin, Ordinary }
//!     ::as_str(self) -> &'static str            ("tainted_origin" | "ordinary")
//!     ::parse(&str) -> Option<ProposalClass>
//!     ::of_attempt(Taint) -> ProposalClass
//!     ::for_reproposal(predecessor: ProposalClass, creator: ProposalClass)
//!         -> Result<ProposalClass, String>
//! am_domain::proposal::PatchOp { Set { path: Vec<String>, value_json: String }, Remove { path: Vec<String> } }
//!     (value_json: the value as compact JSON text; am-domain keeps JSON as text)
//! am_domain::proposal::ConfigPatch { file: String, ops: Vec<PatchOp> }
//! am_domain::proposal::SourceKind { Row, Run, Document }   (as_str "row" | "run" | "document")
//! am_domain::proposal::SourceRef { kind: SourceKind, id: String }
//! am_domain::proposal::ProposalArgs { patches: Vec<ConfigPatch>, summary: String,
//!     sources: Vec<SourceRef>, estimate_micro: Option<i64> }
//! am_store::parse_proposal_args(arguments_json: &str) -> Result<ProposalArgs, String>
//!     (moved from am-domain by the manager, 2026-12-15: am-domain may use no
//!     JSON crate, xtask DOMAIN_EXTERNALS, AD-4; the store parses the model's
//!     arguments with serde_json and checks the limits)
//! ```
//!
//! Written before `am_domain::proposal` exists.
#![forbid(unsafe_code)]

use am_domain::Taint;
use am_domain::proposal::{
    ConfigPatch, PatchOp, ProposalArgs, ProposalClass, SourceKind, SourceRef,
};
use am_domain::runtime::LEGACY_DIR;

fn one_patch(file: &str, path: &str) -> String {
    format!(r#"{{"file":"{file}","ops":[{{"op":"set","path":{path},"value":5}}]}}"#)
}

fn args_with(patches: &str, summary: &str, rest: &str) -> String {
    format!(r#"{{"patches":[{patches}],"summary":"{summary}"{rest}}}"#)
}

fn refused(json: &str, what: &str) {
    let parsed: Result<ProposalArgs, String> = am_store::parse_proposal_args(json);
    match parsed {
        Ok(a) => panic!("{what}: accepted {a:?}"),
        Err(words) => assert!(!words.trim().is_empty(), "{what}: refused in words"),
    }
}

#[test]
fn a_class_spells_and_parses_and_follows_the_attempts_taint() {
    assert_eq!(ProposalClass::TaintedOrigin.as_str(), "tainted_origin");
    assert_eq!(ProposalClass::Ordinary.as_str(), "ordinary");
    for c in [ProposalClass::TaintedOrigin, ProposalClass::Ordinary] {
        assert_eq!(ProposalClass::parse(c.as_str()), Some(c));
    }
    assert_eq!(ProposalClass::parse("Ordinary"), None);
    assert_eq!(ProposalClass::parse("clean"), None);
    assert_eq!(
        ProposalClass::of_attempt(Taint::Tainted),
        ProposalClass::TaintedOrigin
    );
    assert_eq!(
        ProposalClass::of_attempt(Taint::Clean),
        ProposalClass::Ordinary
    );
}

/// Matrix row "Re-proposal class": the stricter of the two; a
/// tainted-origin predecessor is never re-proposed.
#[test]
fn a_reproposal_takes_the_stricter_class_and_never_launders_tainted_origin() {
    use ProposalClass::{Ordinary, TaintedOrigin};
    assert_eq!(
        ProposalClass::for_reproposal(Ordinary, Ordinary),
        Ok(Ordinary)
    );
    assert_eq!(
        ProposalClass::for_reproposal(Ordinary, TaintedOrigin),
        Ok(TaintedOrigin)
    );
    for creator in [Ordinary, TaintedOrigin] {
        let words = ProposalClass::for_reproposal(TaintedOrigin, creator)
            .expect_err("a tainted-origin Proposal is never re-proposed");
        assert!(!words.trim().is_empty());
    }
}

#[test]
fn good_arguments_parse_into_the_typed_shape() {
    let json = r#"{
        "patches": [
            {"file": "seats/a-seat.yaml", "ops": [
                {"op": "set", "path": ["limits", "max_turns"], "value": {"n": 3, "on": true}},
                {"op": "remove", "path": ["notes"]}
            ]},
            {"file": "company.yaml", "ops": [{"op": "set", "path": ["name"], "value": "x"}]}
        ],
        "summary": "Raise the turn cap.",
        "sources": [{"kind": "row", "id": "r-1"}, {"kind": "run", "id": "u-2"}, {"kind": "document", "id": "d-3"}],
        "estimate_micro": 0
    }"#;
    let a = am_store::parse_proposal_args(json).expect("good arguments");
    assert_eq!(a.summary, "Raise the turn cap.");
    assert_eq!(a.estimate_micro, Some(0));
    assert_eq!(
        a.patches,
        vec![
            ConfigPatch {
                file: "seats/a-seat.yaml".into(),
                ops: vec![
                    PatchOp::Set {
                        path: vec!["limits".into(), "max_turns".into()],
                        value_json: r#"{"n":3,"on":true}"#.into(),
                    },
                    PatchOp::Remove {
                        path: vec!["notes".into()],
                    },
                ],
            },
            ConfigPatch {
                file: "company.yaml".into(),
                ops: vec![PatchOp::Set {
                    path: vec!["name".into()],
                    value_json: r#""x""#.into(),
                }],
            },
        ]
    );
    assert_eq!(
        a.sources,
        vec![
            SourceRef {
                kind: SourceKind::Row,
                id: "r-1".into()
            },
            SourceRef {
                kind: SourceKind::Run,
                id: "u-2".into()
            },
            SourceRef {
                kind: SourceKind::Document,
                id: "d-3".into()
            },
        ]
    );
    assert_eq!(SourceKind::Row.as_str(), "row");
    assert_eq!(SourceKind::Run.as_str(), "run");
    assert_eq!(SourceKind::Document.as_str(), "document");

    // Sources and the estimate are optional.
    let bare = am_store::parse_proposal_args(&args_with(&one_patch("a.yaml", r#"["k"]"#), "s", ""))
        .expect("no sources, no estimate");
    assert!(bare.sources.is_empty());
    assert_eq!(bare.estimate_micro, None);
}

#[test]
fn the_limits_hold_at_their_edges() {
    let twenty = vec![one_patch("a.yaml", r#"["k"]"#); 20].join(",");
    am_store::parse_proposal_args(&args_with(&twenty, "s", "")).expect("20 patches");
    let path32 = format!(
        "[{}]",
        (0..32)
            .map(|i| format!("\"s{i}\""))
            .collect::<Vec<_>>()
            .join(",")
    );
    am_store::parse_proposal_args(&args_with(&one_patch("a.yaml", &path32), "s", ""))
        .expect("32 path segments");
    let file256 = format!("{}.yaml", "f".repeat(251));
    assert_eq!(file256.len(), 256);
    am_store::parse_proposal_args(&args_with(&one_patch(&file256, r#"["k"]"#), "s", ""))
        .expect("a 256-byte file");
    let summary2000 = "é".repeat(2000);
    am_store::parse_proposal_args(&args_with(
        &one_patch("a.yaml", r#"["k"]"#),
        &summary2000,
        "",
    ))
    .expect("2000 characters (not bytes)");
    let fifty = vec![r#"{"kind":"row","id":"r"}"#; 50].join(",");
    am_store::parse_proposal_args(&args_with(
        &one_patch("a.yaml", r#"["k"]"#),
        "s",
        &format!(r#","sources":[{fifty}]"#),
    ))
    .expect("50 sources");
}

/// Matrix row "bad args": each is refused in words.
#[test]
fn bad_arguments_are_refused_in_words() {
    let p = one_patch("a.yaml", r#"["k"]"#);
    let twenty_one = vec![p.clone(); 21].join(",");
    let path33 = format!(
        "[{}]",
        (0..33)
            .map(|i| format!("\"s{i}\""))
            .collect::<Vec<_>>()
            .join(",")
    );
    let file257 = format!("{}.yaml", "f".repeat(252));
    let fifty_one = vec![r#"{"kind":"row","id":"r"}"#; 51].join(",");
    let summary2001 = "é".repeat(2001);
    let cases: Vec<(&str, String)> = vec![
        ("not JSON", "{".into()),
        ("not an object", "[]".into()),
        (
            "an unknown top-level field",
            args_with(&p, "s", r#","apply":true"#),
        ),
        (
            "an unknown patch field",
            args_with(
                r#"{"file":"a.yaml","ops":[{"op":"set","path":["k"],"value":1}],"mode":"x"}"#,
                "s",
                "",
            ),
        ),
        (
            "an unknown op field",
            args_with(
                r#"{"file":"a.yaml","ops":[{"op":"set","path":["k"],"value":1,"force":true}]}"#,
                "s",
                "",
            ),
        ),
        (
            "an unknown op",
            args_with(
                r#"{"file":"a.yaml","ops":[{"op":"move","path":["k"]}]}"#,
                "s",
                "",
            ),
        ),
        (
            "a set without a value",
            args_with(
                r#"{"file":"a.yaml","ops":[{"op":"set","path":["k"]}]}"#,
                "s",
                "",
            ),
        ),
        ("zero patches", args_with("", "s", "")),
        ("21 patches", args_with(&twenty_one, "s", "")),
        (
            "a `..` path",
            args_with(&one_patch("../a.yaml", r#"["k"]"#), "s", ""),
        ),
        (
            "a `..` inside",
            args_with(&one_patch("seats/../../a.yaml", r#"["k"]"#), "s", ""),
        ),
        (
            "a leading slash",
            args_with(&one_patch("/etc/a.yaml", r#"["k"]"#), "s", ""),
        ),
        (
            "a backslash",
            args_with(&one_patch(r"seats\\a.yaml", r#"["k"]"#), "s", ""),
        ),
        // The legacy runtime folder's name comes from am-domain's constant
        // (the AD-32 runtime-paths scan refuses it spelled as a literal).
        (
            "the runtime folder",
            args_with(
                &one_patch(&format!("{LEGACY_DIR}/x.yaml"), r#"["k"]"#),
                "s",
                "",
            ),
        ),
        (
            "the runtime folder in capitals",
            args_with(
                &one_patch(&format!("{}/x.yaml", LEGACY_DIR.to_uppercase()), r#"["k"]"#),
                "s",
                "",
            ),
        ),
        (
            "the runtime folder in mixed case",
            args_with(
                &one_patch(
                    &format!(
                        "a/{}{}/x.yaml",
                        LEGACY_DIR[..2].to_uppercase(),
                        &LEGACY_DIR[2..]
                    ),
                    r#"["k"]"#,
                ),
                "s",
                "",
            ),
        ),
        (
            "the runtime folder inside",
            args_with(
                &one_patch(&format!("a/{LEGACY_DIR}/x.yaml"), r#"["k"]"#),
                "s",
                "",
            ),
        ),
        (
            "an empty file",
            args_with(&one_patch("", r#"["k"]"#), "s", ""),
        ),
        (
            "a 257-byte file",
            args_with(&one_patch(&file257, r#"["k"]"#), "s", ""),
        ),
        (
            "an empty path",
            args_with(&one_patch("a.yaml", "[]"), "s", ""),
        ),
        (
            "33 segments",
            args_with(&one_patch("a.yaml", &path33), "s", ""),
        ),
        (
            "an empty segment",
            args_with(&one_patch("a.yaml", r#"["a",""]"#), "s", ""),
        ),
        ("an empty summary", args_with(&p, "", "")),
        ("a 2001-character summary", args_with(&p, &summary2001, "")),
        ("no summary", format!(r#"{{"patches":[{p}]}}"#)),
        (
            "51 sources",
            args_with(&p, "s", &format!(r#","sources":[{fifty_one}]"#)),
        ),
        (
            "an unknown source kind",
            args_with(&p, "s", r#","sources":[{"kind":"web","id":"x"}]"#),
        ),
        (
            "an unknown source field",
            args_with(&p, "s", r#","sources":[{"kind":"row","id":"x","taint":0}]"#),
        ),
        (
            "a negative estimate",
            args_with(&p, "s", r#","estimate_micro":-1"#),
        ),
    ];
    for (what, json) in cases {
        refused(&json, what);
    }
}
