//! Ticket 11 ("OpenAI calls send the output limit the model expects"):
//! `models/capabilities.yaml` gains the optional per-model
//! `output_limit_field` (`max_tokens` or `max_completion_tokens`), the
//! shipped `templates/capabilities.yaml` carries the defaults, and a project
//! entry overrides the shipped one.
//!
//! The API pinned here (tester, 2026-12-01):
//! `am_config::parse_capabilities(text) -> (Capabilities, Vec<Finding>)`
//! (findings named `models/capabilities.yaml`), `am_config::shipped_capabilities()
//! -> Capabilities` (the `include_str!` of `templates/capabilities.yaml`,
//! parsed, no finding), and `ModelCapability::output_limit_field:
//! Option<am_domain::OutputLimitField>`.
//!
//! Written before the field exists.
#![forbid(unsafe_code)]

mod common;

use std::path::{Path, PathBuf};

use am_config::{Finding, Severity, canonical_bytes, parse_capabilities, shipped_capabilities};
use am_domain::OutputLimitField;
use common::{copy_of, edit, findings, snapshot};

const FILE: &str = "models/capabilities.yaml";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn errors(found: &[Finding]) -> Vec<&Finding> {
    found
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect()
}

fn with_field(value: &str) -> String {
    format!(
        "schema_version: 2\nmodels:\n  - provider: openai\n    model: example-reasoner\n    output_limit_field: {value}\n  - provider: openai\n    model: example-chat\n"
    )
}

#[test]
fn capabilities_output_limit_field_parses_both_values() {
    for (text, want) in [
        ("max_tokens", OutputLimitField::MaxTokens),
        (
            "max_completion_tokens",
            OutputLimitField::MaxCompletionTokens,
        ),
    ] {
        let (caps, found) = parse_capabilities(&with_field(text));
        assert!(found.is_empty(), "{text}: {found:#?}");
        assert_eq!(caps.models.len(), 2);
        assert_eq!(caps.models[0].output_limit_field, Some(want), "{text}");
        assert_eq!(caps.models[1].output_limit_field, None, "unset stays unset");
    }
}

/// Row "Bad value": a finding naming the allowed values, at the field's line.
#[test]
fn capabilities_output_limit_field_rejects_other_values() {
    let text = with_field("foo");
    let (_, found) = parse_capabilities(&text);
    let errs = errors(&found);
    assert_eq!(errs.len(), 1, "{found:#?}");
    let f = errs[0];
    assert_eq!(f.file, FILE);
    assert_eq!(f.line, 5, "the line of `output_limit_field: foo`");
    assert!(f.message.contains("max_tokens"), "{}", f.message);
    assert!(f.message.contains("max_completion_tokens"), "{}", f.message);
}

#[test]
fn capabilities_bad_output_limit_field_is_a_project_finding() {
    let dir = copy_of("valid");
    edit(
        dir.path(),
        FILE,
        "    reads_audio: false\n",
        "    reads_audio: false\n    output_limit_field: foo\n",
    );
    let found = findings(dir.path());
    assert!(
        errors(&found)
            .iter()
            .any(|f| f.file == FILE && f.message.contains("max_completion_tokens")),
        "{found:#?}"
    );
}

#[test]
fn capabilities_output_limit_field_loads_into_the_snapshot() {
    let dir = copy_of("valid");
    edit(
        dir.path(),
        FILE,
        "    reads_audio: false\n",
        "    reads_audio: false\n    output_limit_field: max_completion_tokens\n",
    );
    let snap = snapshot(dir.path());
    assert_eq!(
        snap.capabilities().models[0].output_limit_field,
        Some(OutputLimitField::MaxCompletionTokens)
    );
}

/// The writer's canonical form keeps the field and the file still loads.
#[test]
fn capabilities_canonical_write_keeps_output_limit_field() {
    let text = with_field("max_completion_tokens");
    let bytes = canonical_bytes(FILE, text.as_bytes()).unwrap();
    let canon = String::from_utf8(bytes).unwrap();
    assert!(
        canon.contains("output_limit_field: max_completion_tokens"),
        "{canon}"
    );
    let (caps, found) = parse_capabilities(&canon);
    assert!(found.is_empty(), "{found:#?}");
    assert_eq!(
        caps.models[0].output_limit_field,
        Some(OutputLimitField::MaxCompletionTokens)
    );
    assert_eq!(
        canonical_bytes(FILE, canon.as_bytes()).unwrap(),
        canon.as_bytes(),
        "canonical form is stable"
    );
}

/// `templates/capabilities.yaml`: parses clean, keeps the output-limit
/// facts of the two OpenAI models it lists and no other, and marks the
/// `gpt-6.1-terra` the prices file names. (Story 2.7 adds the chip facts to
/// the same file; plan change 3. Story 2.9 adds the file facts. Story 4.50
/// replaces the models OpenAI shut down.)
#[test]
fn capabilities_shipped_file_parses_clean_and_keeps_its_output_limit_facts() {
    let text = std::fs::read_to_string(repo().join("templates/capabilities.yaml"))
        .expect("templates/capabilities.yaml exists");
    let (caps, found) = parse_capabilities(&text);
    assert!(found.is_empty(), "{found:#?}");
    assert_eq!(caps, shipped_capabilities(), "the loader reads that file");
    assert!(!caps.models.is_empty());
    let mut marked: Vec<&str> = caps
        .models
        .iter()
        .filter(|m| m.output_limit_field.is_some())
        .map(|m| m.model.as_str())
        .collect();
    marked.sort_unstable();
    assert_eq!(marked, vec!["gpt-6-luna", "gpt-6.1-terra"]);
    for m in caps
        .models
        .iter()
        .filter(|m| m.output_limit_field.is_some())
    {
        assert_eq!(m.provider, "openai", "{}", m.model);
        assert_eq!(
            m.output_limit_field,
            Some(OutputLimitField::MaxCompletionTokens),
            "{}",
            m.model
        );
        assert_eq!(m.max_output_tokens, None, "{}", m.model);
        // Story 2.9 ships the OpenAI file facts (its plan's "Shipped facts"
        // row): these models read PDF.
        assert_eq!(m.reads_pdf, Some(true), "{}", m.model);
    }
    let priced = caps
        .models
        .iter()
        .find(|m| m.model == "gpt-6.1-terra")
        .expect("gpt-6.1-terra is marked");
    assert_eq!(
        priced.output_limit_field,
        Some(OutputLimitField::MaxCompletionTokens)
    );
}
