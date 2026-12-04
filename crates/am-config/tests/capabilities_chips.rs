//! Story 2.7 ("Capability chips and Test this model"; R4, AD-31): the
//! shipped `templates/capabilities.yaml` carries model facts (tools,
//! structured output, context window) beside its output-limit facts, a new
//! optional `structured_output` field parses, and a project's
//! `models/capabilities.yaml` is merged over the shipped file field by
//! field, each field naming the file that supplied it.
//!
//! The API pinned here (tests first, 2026-12-04):
//!
//! ```text
//! ModelCapability::structured_output: Option<bool>
//!     // not privilege-widening (AD-15; for story 4.17's exhaustive match)
//! am_config::MergedCapability {
//!     pub tools: Option<am_domain::chips::Fact<bool>>,
//!     pub structured_output: Option<am_domain::chips::Fact<bool>>,
//!     pub context_window: Option<am_domain::chips::Fact<u64>>,
//! }   // `from` is Known::Project for a project value, Known::Shipped otherwise
//! am_config::merged_capability(provider: &str, model: &str, project: &Capabilities)
//!     -> Option<MergedCapability>
//!     // None when neither file names the provider and model
//! ```
//!
//! Written before the field and the merge exist.
#![forbid(unsafe_code)]

mod common;

use am_config::{
    Capabilities, MergedCapability, ModelCapability, Severity, canonical_bytes, merged_capability,
    parse_capabilities, shipped_capabilities,
};
use am_domain::chips::{Fact, Known};
use common::{copy_of, edit, snapshot};

const FILE: &str = "models/capabilities.yaml";

fn shipped_entry(provider: &str, model: &str) -> ModelCapability {
    shipped_capabilities()
        .models
        .into_iter()
        .find(|m| m.provider == provider && m.model == model)
        .unwrap_or_else(|| panic!("the shipped file names {provider} {model}"))
}

fn fact<T>(value: T, from: Known) -> Option<Fact<T>> {
    Some(Fact { value, from })
}

#[test]
fn structured_output_parses() {
    let text = "schema_version: 2\nmodels:\n  - provider: openai\n    model: example-a\n    structured_output: true\n  - provider: openai\n    model: example-b\n    structured_output: false\n  - provider: openai\n    model: example-c\n";
    let (caps, found) = parse_capabilities(text);
    assert!(found.is_empty(), "{found:#?}");
    assert_eq!(caps.models[0].structured_output, Some(true));
    assert_eq!(caps.models[1].structured_output, Some(false));
    assert_eq!(caps.models[2].structured_output, None, "unset stays unset");
}

#[test]
fn structured_output_must_be_a_bool() {
    let text = "schema_version: 2\nmodels:\n  - provider: openai\n    model: example-a\n    structured_output: sometimes\n";
    let (_, found) = parse_capabilities(text);
    let errs: Vec<_> = found
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert_eq!(errs.len(), 1, "{found:#?}");
    assert_eq!(errs[0].file, FILE);
    assert_eq!(errs[0].line, 5);
}

/// The writer's canonical form keeps the field, and a project file with it
/// loads into the snapshot.
#[test]
fn structured_output_survives_canonical_write_and_load() {
    let text = "schema_version: 2\nmodels:\n  - provider: openai\n    model: example-a\n    structured_output: true\n";
    let canon = String::from_utf8(canonical_bytes(FILE, text.as_bytes()).unwrap()).unwrap();
    assert!(canon.contains("structured_output: true"), "{canon}");

    let dir = copy_of("valid");
    edit(
        dir.path(),
        FILE,
        "    reads_audio: false\n",
        "    reads_audio: false\n    structured_output: false\n",
    );
    assert_eq!(
        snapshot(dir.path()).capabilities().models[0].structured_output,
        Some(false)
    );
}

/// The shipped file parses with no finding and names the model facts of
/// the Code Map; output-limit facts are kept.
#[test]
fn shipped_capabilities_has_the_listed_facts() {
    let (_, found) = parse_capabilities(include_str!("../../../templates/capabilities.yaml"));
    assert!(found.is_empty(), "{found:#?}");

    for (provider, model, window) in [
        ("lmstudio", "gpt-oss-20b", Some(131_072)),
        ("ollama", "qwen2.5:7b-instruct", Some(32_768)),
        ("openai", "gpt-5", Some(400_000)),
        ("openai", "gpt-5-mini", Some(400_000)),
        ("openai", "gpt-5-nano", Some(400_000)),
        ("openai", "o1", Some(200_000)),
        ("openai", "o3", Some(200_000)),
        ("openai", "o4-mini", Some(200_000)),
        ("anthropic", "claude-opus-5-5", None),
        ("anthropic", "claude-sonnet-5-5", None),
        ("anthropic", "claude-haiku-5-5", None),
    ] {
        let m = shipped_entry(provider, model);
        assert_eq!(m.tools, Some(true), "{provider} {model} tools");
        assert_eq!(
            m.structured_output,
            Some(true),
            "{provider} {model} structured_output"
        );
        assert_eq!(m.context_window, window, "{provider} {model} context");
    }
    for model in ["o1", "o3", "o4-mini", "gpt-5", "gpt-5-mini", "gpt-5-nano"] {
        assert_eq!(
            shipped_entry("openai", model).output_limit_field,
            Some(am_domain::OutputLimitField::MaxCompletionTokens),
            "{model} keeps its output-limit fact"
        );
    }
}

/// The shipped facts read as known from the shipped model list, never
/// tested (plan change 2: the file carries no YAML comment, so the chips
/// say where a fact comes from; its provenance is a register row).
#[test]
fn shipped_facts_read_known_from_the_shipped_list() {
    let text = include_str!("../../../templates/capabilities.yaml");
    assert!(
        !text.lines().any(|l| l.trim_start().starts_with('#')),
        "no comment: the app does not keep one"
    );
    let merged =
        merged_capability("lmstudio", "gpt-oss-20b", &Capabilities::default()).expect("shipped");
    let all = am_domain::chips::chips(
        &merged.facts(),
        &am_domain::routing::Cost::Local,
        None,
        "lmstudio http://127.0.0.1:1234/v1",
    );
    for c in all.iter().take(3) {
        let words = c.words();
        assert!(words.contains("known (shipped model list)"), "{words}");
        assert!(!words.contains("tested"), "{words}");
    }
}

/// No project entry: every field comes from the shipped file.
#[test]
fn merged_capability_with_no_project_entry_is_the_shipped_one() {
    let merged =
        merged_capability("lmstudio", "gpt-oss-20b", &Capabilities::default()).expect("shipped");
    assert_eq!(
        merged,
        MergedCapability {
            tools: fact(true, Known::Shipped),
            structured_output: fact(true, Known::Shipped),
            context_window: fact(131_072, Known::Shipped),
        }
    );
}

/// A project entry overrides field by field: its set fields win and name
/// the project file; its unset fields keep the shipped value and source.
#[test]
fn merged_capability_takes_project_fields_over_shipped() {
    let project = Capabilities {
        models: vec![ModelCapability {
            provider: "lmstudio".into(),
            model: "gpt-oss-20b".into(),
            tools: Some(false),
            context_window: Some(65_536),
            ..ModelCapability::default()
        }],
    };
    let merged = merged_capability("lmstudio", "gpt-oss-20b", &project).unwrap();
    assert_eq!(merged.tools, fact(false, Known::Project));
    assert_eq!(merged.context_window, fact(65_536, Known::Project));
    assert_eq!(merged.structured_output, fact(true, Known::Shipped));
}

/// A model only the project names is all project facts; another model's
/// entry does not apply; a model in neither file is `None`.
#[test]
fn merged_capability_project_only_and_absent() {
    let project = Capabilities {
        models: vec![ModelCapability {
            provider: "lmstudio".into(),
            model: "my-own-model".into(),
            structured_output: Some(true),
            ..ModelCapability::default()
        }],
    };
    let merged = merged_capability("lmstudio", "my-own-model", &project).unwrap();
    assert_eq!(merged.structured_output, fact(true, Known::Project));
    assert_eq!(merged.tools, None);
    assert_eq!(merged.context_window, None);

    assert_eq!(
        merged_capability("lmstudio", "not-listed-anywhere", &project),
        None
    );
    // The same model id under another provider is another entry.
    assert_eq!(
        merged_capability("ollama", "gpt-oss-20b", &Capabilities::default()),
        None
    );
}

/// Shipped Anthropic context windows are left not known.
#[test]
fn merged_capability_leaves_anthropic_context_not_known() {
    let merged =
        merged_capability("anthropic", "claude-sonnet-5-5", &Capabilities::default()).unwrap();
    assert_eq!(merged.tools, fact(true, Known::Shipped));
    assert_eq!(merged.context_window, None);
}
