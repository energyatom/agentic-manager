//! Story 2.9 ("Models take files"; R7, AD-30, AD-31): per-model file facts
//! in the capabilities files. Seven new optional `ModelCapability` fields
//! (size limits, a PDF page ceiling and per-type token estimates) parse and
//! range-check; the shipped `templates/capabilities.yaml` carries file
//! flags, limits and estimates per model; and a project's
//! `models/capabilities.yaml` is merged over the shipped file field by
//! field (as `merged_capability` does) into the facts the adapters and the
//! file chips read.
//!
//! The API pinned here (tests first, 2026-12-04; the plan's Code Map):
//!
//! ```text
//! ModelCapability {
//!     .., pub file_max_bytes: Option<u64>, pub image_max_bytes: Option<u64>,
//!     pub request_max_bytes: Option<u64>, pub pdf_max_pages: Option<u64>,
//!     pub pdf_page_tokens: Option<u64>, pub image_token_pixels: Option<u64>,
//!     pub text_token_chars: Option<u64>,
//! }   // each documented not privilege-widening (for 4.17's exhaustive match);
//!     // bytes 1..=10^12, the others 1..=10^6, an error finding otherwise
//! am_config::MergedFileInputs {
//!     pub reads_pdf: Option<Fact<bool>>, pub reads_images: Option<Fact<bool>>,
//!     pub reads_office: Option<Fact<bool>>, pub reads_audio: Option<Fact<bool>>,
//!     pub limits: am_domain::FileLimits, pub estimate: am_domain::FileEstimate,
//!     pub pdf_max_pages: Option<u64>,
//! }   // Debug, Clone, PartialEq, Eq
//! impl MergedFileInputs {
//!     pub fn file_facts(&self) -> am_domain::chips::FileFacts,
//!     pub fn inputs(&self) -> am_domain::FileInputs,   // an unset flag reads false
//! }
//! am_config::merged_file_inputs(provider: &str, model: &str, project: &Capabilities)
//!     -> Option<MergedFileInputs>      // None when neither file names the pair
//! am_config::file_inputs(provider: &str, project: &Capabilities)
//!     -> BTreeMap<String, am_domain::FileInputs>
//!     // every model either file names for that provider, keyed by model
//! ```
//!
//! Written before the fields and the merge exist.
#![forbid(unsafe_code)]

mod common;

use am_config::{
    Capabilities, ModelCapability, Severity, canonical_bytes, file_inputs, merged_file_inputs,
    parse_capabilities, shipped_capabilities,
};
use am_domain::chips::{Fact, FileFacts, Known};
use am_domain::{FileEstimate, FileInputs, FileLimits, ModelCapabilities};
use common::{copy_of, edit, snapshot};

const FILE: &str = "models/capabilities.yaml";

const ANTHROPIC: [&str; 3] = ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"];
const OPENAI: [&str; 2] = ["gpt-6.1-terra", "gpt-6-luna"];

fn shipped_entry(provider: &str, model: &str) -> ModelCapability {
    shipped_capabilities()
        .models
        .into_iter()
        .find(|m| m.provider == provider && m.model == model)
        .unwrap_or_else(|| panic!("the shipped file names {provider} {model}"))
}

fn fact(value: bool, from: Known) -> Option<Fact<bool>> {
    Some(Fact { value, from })
}

fn errors(text: &str) -> Vec<(u32, String)> {
    let (_, found) = parse_capabilities(text);
    found
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .map(|f| (f.line, f.message.clone()))
        .collect()
}

const SEVEN: [&str; 7] = [
    "file_max_bytes",
    "image_max_bytes",
    "request_max_bytes",
    "pdf_max_pages",
    "pdf_page_tokens",
    "image_token_pixels",
    "text_token_chars",
];

fn one_field(field: &str, value: &str) -> String {
    format!(
        "schema_version: 2\nmodels:\n  - provider: openai\n    model: example-a\n    {field}: {value}\n"
    )
}

/// The seven fields parse into their `Option<u64>`; unset stays unset.
#[test]
fn the_seven_fields_parse() {
    let text = "schema_version: 2\nmodels:\n  - provider: openai\n    model: example-a\n    file_max_bytes: 52428800\n    image_max_bytes: 10485760\n    request_max_bytes: 134217728\n    pdf_max_pages: 100\n    pdf_page_tokens: 3000\n    image_token_pixels: 750\n    text_token_chars: 4\n  - provider: openai\n    model: example-b\n";
    let (caps, found) = parse_capabilities(text);
    assert!(found.is_empty(), "{found:#?}");
    let a = &caps.models[0];
    assert_eq!(a.file_max_bytes, Some(52_428_800));
    assert_eq!(a.image_max_bytes, Some(10_485_760));
    assert_eq!(a.request_max_bytes, Some(134_217_728));
    assert_eq!(a.pdf_max_pages, Some(100));
    assert_eq!(a.pdf_page_tokens, Some(3000));
    assert_eq!(a.image_token_pixels, Some(750));
    assert_eq!(a.text_token_chars, Some(4));
    let b = &caps.models[1];
    assert_eq!(
        (
            b.file_max_bytes,
            b.image_max_bytes,
            b.request_max_bytes,
            b.pdf_max_pages,
            b.pdf_page_tokens,
            b.image_token_pixels,
            b.text_token_chars
        ),
        (None, None, None, None, None, None, None),
        "unset stays unset"
    );
}

/// Byte limits take 1..=10^12; the others 1..=10^6. Out of range, zero or
/// not an integer is one error finding on the field's line.
#[test]
fn the_seven_fields_range_check() {
    for field in ["file_max_bytes", "image_max_bytes", "request_max_bytes"] {
        assert!(errors(&one_field(field, "1")).is_empty(), "{field} 1");
        assert!(
            errors(&one_field(field, "1000000000000")).is_empty(),
            "{field} 10^12"
        );
        assert_eq!(
            errors(&one_field(field, "1000000000001")).len(),
            1,
            "{field} over"
        );
    }
    for field in [
        "pdf_max_pages",
        "pdf_page_tokens",
        "image_token_pixels",
        "text_token_chars",
    ] {
        assert!(errors(&one_field(field, "1")).is_empty(), "{field} 1");
        assert!(
            errors(&one_field(field, "1000000")).is_empty(),
            "{field} 10^6"
        );
        assert_eq!(
            errors(&one_field(field, "1000001")).len(),
            1,
            "{field} over"
        );
    }
    for field in SEVEN {
        for bad in ["0", "-3", "many", "1.5"] {
            let errs = errors(&one_field(field, bad));
            assert_eq!(errs.len(), 1, "{field}: {bad}: {errs:?}");
            assert_eq!(errs[0].0, 5, "{field}: the field's line");
        }
    }
}

/// The writer's canonical form keeps the fields, and a project file with
/// them loads into the snapshot.
#[test]
fn the_fields_survive_canonical_write_and_load() {
    let text = "schema_version: 2\nmodels:\n  - provider: openai\n    model: example-a\n    file_max_bytes: 1024\n    text_token_chars: 4\n";
    let canon = String::from_utf8(canonical_bytes(FILE, text.as_bytes()).unwrap()).unwrap();
    assert!(canon.contains("file_max_bytes: 1024"), "{canon}");
    assert!(canon.contains("text_token_chars: 4"), "{canon}");

    let dir = copy_of("valid");
    edit(
        dir.path(),
        FILE,
        "    reads_audio: false\n",
        "    reads_audio: false\n    image_max_bytes: 2048\n    pdf_page_tokens: 1500\n",
    );
    let snap = snapshot(dir.path());
    let m = &snap.capabilities().models[0];
    assert_eq!(m.image_max_bytes, Some(2048));
    assert_eq!(m.pdf_page_tokens, Some(1500));
}

/// Row "Shipped facts": the shipped file still parses with no finding, and
/// carries the file facts of the matrix per model.
#[test]
fn shipped_capabilities_has_the_file_facts() {
    let (_, found) = parse_capabilities(include_str!("../../../templates/capabilities.yaml"));
    assert!(found.is_empty(), "{found:#?}");

    for model in ANTHROPIC {
        let m = shipped_entry("anthropic", model);
        assert_eq!(
            (m.reads_pdf, m.reads_images, m.reads_office, m.reads_audio),
            (Some(true), Some(true), Some(false), Some(false)),
            "{model} flags"
        );
        assert_eq!(m.request_max_bytes, Some(134_217_728), "{model}");
        assert_eq!(m.image_max_bytes, Some(10_485_760), "{model}");
        assert_eq!(m.pdf_max_pages, Some(100), "{model}");
        assert_eq!(m.pdf_page_tokens, Some(3000), "{model}");
        assert_eq!(m.image_token_pixels, Some(750), "{model}");
        assert_eq!(m.text_token_chars, Some(4), "{model}");
    }
    for model in OPENAI {
        let m = shipped_entry("openai", model);
        assert_eq!(
            (m.reads_pdf, m.reads_images, m.reads_office, m.reads_audio),
            (Some(true), Some(true), Some(true), Some(false)),
            "{model} flags"
        );
        assert_eq!(m.file_max_bytes, Some(52_428_800), "{model}");
        assert_eq!(m.request_max_bytes, Some(52_428_800), "{model}");
        // Story 4.50: OpenAI publishes no per-page figure, and no image
        // sizing for these two models, so neither estimate is shipped.
        assert_eq!(m.pdf_page_tokens, None, "{model}");
        assert_eq!(m.image_token_pixels, None, "{model}");
        assert_eq!(m.text_token_chars, Some(4), "{model}");
    }
    for (provider, model) in [
        ("lmstudio", "gpt-oss-20b"),
        ("ollama", "qwen2.5:7b-instruct"),
    ] {
        let m = shipped_entry(provider, model);
        assert_eq!(
            (m.reads_pdf, m.reads_images, m.reads_office, m.reads_audio),
            (Some(false), Some(false), Some(false), Some(false)),
            "{model} flags"
        );
        assert_eq!(m.text_token_chars, Some(4), "{model}");
    }
    // 2.7's facts are kept.
    assert_eq!(
        shipped_entry("lmstudio", "gpt-oss-20b").context_window,
        Some(131_072)
    );
}

/// No project entry: the shipped facts, every flag known from the shipped
/// list; `inputs()` hands an adapter the flags, limits and estimates.
#[test]
fn merged_file_inputs_with_no_project_entry_is_the_shipped_one() {
    let m = merged_file_inputs("anthropic", "claude-sonnet-5-5", &Capabilities::default())
        .expect("shipped");
    assert_eq!(m.reads_pdf, fact(true, Known::Shipped));
    assert_eq!(m.reads_images, fact(true, Known::Shipped));
    assert_eq!(m.reads_office, fact(false, Known::Shipped));
    assert_eq!(m.reads_audio, fact(false, Known::Shipped));
    assert_eq!(
        m.limits,
        FileLimits {
            file_max_bytes: None,
            image_max_bytes: Some(10_485_760),
            request_max_bytes: Some(134_217_728),
        }
    );
    assert_eq!(
        m.estimate,
        FileEstimate {
            pdf_page_tokens: Some(3000),
            image_token_pixels: Some(750),
            text_token_chars: Some(4),
        }
    );
    assert_eq!(m.pdf_max_pages, Some(100));
    assert_eq!(
        m.file_facts(),
        FileFacts {
            reads_pdf: fact(true, Known::Shipped),
            reads_images: fact(true, Known::Shipped),
            reads_office: fact(false, Known::Shipped),
            reads_audio: fact(false, Known::Shipped),
        }
    );
    assert_eq!(
        m.inputs(),
        FileInputs {
            reads: ModelCapabilities {
                reads_pdf: true,
                reads_images: true,
                reads_office: false,
                reads_audio: false,
            },
            limits: m.limits,
            estimate: m.estimate,
        }
    );
}

/// Row "Override known": a project `reads_office: true` reads known from
/// the project file; the fields it leaves unset keep the shipped value; a
/// project limit replaces only its own field.
#[test]
fn merged_file_inputs_takes_project_fields_over_shipped() {
    let project = Capabilities {
        models: vec![ModelCapability {
            provider: "anthropic".into(),
            model: "claude-sonnet-5-5".into(),
            reads_office: Some(true),
            image_max_bytes: Some(1024),
            ..ModelCapability::default()
        }],
    };
    let m = merged_file_inputs("anthropic", "claude-sonnet-5-5", &project).unwrap();
    assert_eq!(m.reads_office, fact(true, Known::Project));
    assert_eq!(m.reads_pdf, fact(true, Known::Shipped));
    assert_eq!(m.limits.image_max_bytes, Some(1024));
    assert_eq!(m.limits.request_max_bytes, Some(134_217_728));
    assert!(m.inputs().reads.reads_office);
}

/// A project flag set false narrows a shipped true one.
#[test]
fn a_project_false_narrows_a_shipped_true() {
    let project = Capabilities {
        models: vec![ModelCapability {
            provider: "anthropic".into(),
            model: "claude-opus-5-5".into(),
            reads_pdf: Some(false),
            ..ModelCapability::default()
        }],
    };
    let m = merged_file_inputs("anthropic", "claude-opus-5-5", &project).unwrap();
    assert_eq!(m.reads_pdf, fact(false, Known::Project));
    assert!(!m.inputs().reads.reads_pdf);
}

/// A model only the project names is all project facts, an unset flag
/// reading false in `inputs()`; a model in neither file is `None`.
#[test]
fn merged_file_inputs_project_only_and_absent() {
    let project = Capabilities {
        models: vec![ModelCapability {
            provider: "lmstudio".into(),
            model: "my-vision-model".into(),
            reads_images: Some(true),
            ..ModelCapability::default()
        }],
    };
    let m = merged_file_inputs("lmstudio", "my-vision-model", &project).unwrap();
    assert_eq!(m.reads_images, fact(true, Known::Project));
    assert_eq!(m.reads_pdf, None);
    assert_eq!(
        m.inputs().reads,
        ModelCapabilities {
            reads_pdf: false,
            reads_images: true,
            reads_office: false,
            reads_audio: false,
        }
    );
    assert_eq!(m.limits, FileLimits::default());
    assert!(merged_file_inputs("lmstudio", "nowhere-model", &project).is_none());
    assert!(
        merged_file_inputs("ollama", "my-vision-model", &project).is_none(),
        "another provider's entry does not apply"
    );
}

/// `file_inputs(provider, …)`: every model either file names for that
/// provider, merged; none of another provider's.
#[test]
fn file_inputs_maps_every_model_of_the_provider() {
    let project = Capabilities {
        models: vec![
            ModelCapability {
                provider: "lmstudio".into(),
                model: "my-vision-model".into(),
                reads_images: Some(true),
                ..ModelCapability::default()
            },
            ModelCapability {
                provider: "lmstudio".into(),
                model: "gpt-oss-20b".into(),
                reads_pdf: Some(true),
                ..ModelCapability::default()
            },
            ModelCapability {
                provider: "ollama".into(),
                model: "other-model".into(),
                reads_images: Some(true),
                ..ModelCapability::default()
            },
        ],
    };
    let map = file_inputs("lmstudio", &project);
    let keys: Vec<&str> = map.keys().map(String::as_str).collect();
    assert_eq!(keys, vec!["gpt-oss-20b", "my-vision-model"]);
    assert!(map["my-vision-model"].reads.reads_images);
    assert!(map["gpt-oss-20b"].reads.reads_pdf, "the project's override");
    assert!(!map["gpt-oss-20b"].reads.reads_images, "the shipped false");
    assert_eq!(map["gpt-oss-20b"].estimate.text_token_chars, Some(4));

    let openai = file_inputs("openai", &Capabilities::default());
    assert_eq!(openai.len(), OPENAI.len());
    for model in OPENAI {
        let i = &openai[model];
        assert!(i.reads.reads_office && i.reads.reads_pdf && i.reads.reads_images);
        assert_eq!(i.limits.file_max_bytes, Some(52_428_800));
    }
    assert!(file_inputs("nobody", &Capabilities::default()).is_empty());
}
