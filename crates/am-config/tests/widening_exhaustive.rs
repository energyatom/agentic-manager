//! Story 4.17 (AD-15; part a), T5: the classifier is exhaustive by
//! construction. Every schema struct is destructured with each field named
//! (no `..` rest pattern) and every schema enum matched with each variant
//! (no `_` arm), so a new field or variant does not compile until it is
//! classified. The `compile_fail` doctest on `am_config::widening` shows a
//! pattern that leaves a field out does not compile; this test checks the
//! classifier's source keeps to the rule and names every schema type.
#![forbid(unsafe_code)]

use std::path::Path;

fn source(rel: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap()
}

/// The schema's struct and enum names, from `entities.rs` and the user
/// Accounts file's `Account` there.
fn schema_types() -> Vec<String> {
    let text = source("src/entities.rs");
    let mut names = Vec::new();
    for line in text.lines() {
        for kw in ["pub struct ", "pub enum "] {
            if let Some(rest) = line.strip_prefix(kw) {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                names.push(name);
            }
        }
    }
    assert!(names.len() > 30, "{names:?}");
    names
}

fn code_lines(text: &str) -> Vec<(usize, &str)> {
    text.lines()
        .enumerate()
        .filter(|(_, l)| {
            let t = l.trim_start();
            !t.starts_with("//") && !t.starts_with("///") && !t.starts_with("//!")
        })
        .map(|(i, l)| (i + 1, l))
        .collect()
}

#[test]
fn the_classifier_has_no_rest_pattern_and_no_wildcard_arm() {
    let text = source("src/widening.rs");
    let mut bad = Vec::new();
    for (n, line) in code_lines(&text) {
        let t = line.trim();
        if t.contains(", ..") || t.contains("{ ..") || t.contains("(..") || t == ".." {
            bad.push(format!("{n}: {t}"));
        }
        if t.starts_with("_ =>") || t.contains(" _ =>") {
            bad.push(format!("{n}: {t}"));
        }
    }
    assert!(bad.is_empty(), "rest patterns or wildcard arms: {bad:#?}");
}

#[test]
fn the_classifier_destructures_every_schema_type() {
    let text = source("src/widening.rs");
    let missing: Vec<String> = schema_types()
        .into_iter()
        .filter(|name| {
            let as_struct = format!("{name} {{");
            let as_enum = format!("{name}::");
            !(text.contains(&as_struct) || text.contains(&as_enum))
        })
        .collect();
    assert!(
        missing.is_empty(),
        "schema types the classifier does not destructure: {missing:?}"
    );
}

/// Story 5.8: a CEO goal and a guidance note are schema types too, wherever
/// their structs are defined.
#[test]
fn the_classifier_destructures_goals_and_guidance() {
    let text = source("src/widening.rs");
    for name in ["Goal {", "Guidance {"] {
        assert!(
            code_lines(&text).iter().any(|(_, l)| l.contains(name)),
            "widening.rs does not destructure `{name}`"
        );
    }
}

#[test]
fn the_compile_fail_doctest_is_there() {
    let text = source("src/widening.rs");
    assert!(
        text.contains("```compile_fail"),
        "the module documents, as a compile_fail doctest, that a pattern leaving a field out does not compile"
    );
}
