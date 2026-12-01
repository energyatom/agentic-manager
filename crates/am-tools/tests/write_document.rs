//! Epic 3 story 20 (AD-10, AD-11, AD-29, AD-46 as amended 2026-12-01;
//! plan matrix rows 1, 8, 9 (the tool's own check), 13 and Decision D8):
//! the built-in `write_document` lives in am-tools as a `DocumentTool`. It
//! builds the tool's spec from the step's declared document id and checks
//! a call's arguments into a prepared document; it writes nothing and never
//! calls the document-writer port (ToolGate does, `cargo xtask check-deps`).
//!
//! - The spec is `write_document`, a JSON object schema whose `document`
//!   property is an enum of the one declared id and whose `markdown` is a
//!   string, both required.
//! - The Markdown passes am-domain's one document check (not empty after
//!   trimming, no NUL, at most 1 MiB in bytes); a failing call is refused
//!   in words naming the rule, never quoting the text.
//! - Malformed arguments (no `document`, a `document` that is not a string,
//!   no `markdown`, a `markdown` that is not a string, arguments that are no
//!   JSON object) are refused in words built from the declared id only.
//! - D8: the checked value and the prepared value are one decoded string; a
//!   repeated key is not refused, and whichever value is kept is the one
//!   that was checked.
//!
//! The API pinned here (tester, 2026-12-01; the plan's Code Map):
//!
//! ```text
//! am_domain::documents::{DocumentTool, PreparedDocument { markdown: String }}
//! DocumentTool::spec(&self, document_id: &str) -> ToolSpec
//! DocumentTool::prepare(&self, arguments_json: &str, document_id: &str)
//!     -> Result<PreparedDocument, String>
//! am_tools::write_document::WriteDocument::new()
//! ```
//!
//! No IO. Written before `write_document` exists.
#![forbid(unsafe_code)]

use am_domain::documents::{DocumentTool, PreparedDocument};
use am_tools::write_document::WriteDocument;
use serde_json::{Value, json};

/// The document the step declares, and another one.
const DOCUMENT: &str = "summary-note";
const OTHER: &str = "other-note";

const MIB: usize = 1024 * 1024;

fn prepare_text(text: &str) -> Result<PreparedDocument, String> {
    WriteDocument::new().prepare(text, DOCUMENT)
}

fn prepare(args: Value) -> Result<PreparedDocument, String> {
    prepare_text(&args.to_string())
}

fn call(markdown: &str) -> Value {
    json!({ "document": DOCUMENT, "markdown": markdown })
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("JSON ({e}): {text}"))
}

/// Row 1: the spec is the built-in `write_document`; its `document`
/// property is an enum of exactly the declared id; `markdown` is a string;
/// both are required. Another declared id gives its own spec, never the
/// first's.
#[test]
fn the_spec_names_only_the_declared_document() {
    let spec = WriteDocument::new().spec(DOCUMENT);

    assert_eq!(spec.name, "write_document");
    let schema = parsed(&spec.input_schema_json);
    assert_eq!(schema["type"], "object", "{schema:#}");
    assert_eq!(
        schema["properties"]["document"]["enum"],
        json!([DOCUMENT]),
        "{schema:#}"
    );
    assert_eq!(
        schema["properties"]["markdown"]["type"], "string",
        "{schema:#}"
    );
    let required: Vec<String> = schema["required"]
        .as_array()
        .unwrap_or_else(|| panic!("a required list: {schema:#}"))
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(
        required.contains(&"document".to_string()) && required.contains(&"markdown".to_string()),
        "{schema:#}"
    );

    let other = WriteDocument::new().spec(OTHER);
    assert_eq!(other.name, "write_document");
    let text = format!("{} {}", other.description, other.input_schema_json);
    assert!(text.contains(OTHER), "{text}");
    assert!(!text.contains(DOCUMENT), "built from its own id: {text}");
}

/// Rows 2 and 13: a good call is prepared as given (its Markdown the
/// decoded string, byte for byte); an unknown top-level argument is
/// ignored.
#[test]
fn a_good_call_is_prepared_as_given() {
    let markdown = "# Summary\n\n- one entry \u{e9}t\u{e9}\n\ttabbed line\n";
    let prepared = prepare(call(markdown)).expect("a good call");
    assert_eq!(prepared.markdown, markdown);

    let mut with_note = call("# Note");
    with_note["note"] = json!("an argument the tool does not take");
    assert_eq!(
        prepare(with_note)
            .expect("unknown keys are ignored")
            .markdown,
        "# Note"
    );
}

/// Row 8: empty, whitespace-only and NUL-bearing Markdown are refused, each
/// in words naming the rule and the call's `markdown`, never quoting it.
#[test]
fn bad_markdown_is_refused_in_words_naming_the_rule() {
    for (what, markdown, rule) in [
        ("empty", "", "empty"),
        ("whitespace only", "  \n\t \r\n ", "empty"),
        ("a NUL", "# Note canary-nul-7a1\u{0}hidden", "NUL"),
    ] {
        let why = prepare(call(markdown)).expect_err(what);
        assert!(why.contains(rule), "{what}: names the rule `{rule}`: {why}");
        assert!(why.contains("markdown"), "{what}: names `markdown`: {why}");
        assert!(!why.contains("canary-nul-7a1"), "{what}: echoes: {why}");
        assert!(!why.contains('\u{0}'), "{what}: no NUL in the words");
    }
}

/// Row 9 (the tool's own check, the backstop behind 3.9's journal limit):
/// exactly 1 MiB in bytes is prepared; 1 MiB + 1 byte is refused in words
/// naming `1 MiB`; the limit counts bytes, not characters (a two-byte
/// character string under 1 Mi characters but over 1 MiB in bytes is
/// refused). The words stay short and quote nothing.
#[test]
fn markdown_over_1_mib_is_refused_naming_the_limit() {
    let exactly = "x".repeat(MIB);
    assert_eq!(
        prepare(call(&exactly))
            .expect("exactly 1 MiB")
            .markdown
            .len(),
        MIB
    );
    let two_byte_exact = "\u{e9}".repeat(MIB / 2);
    assert!(prepare(call(&two_byte_exact)).is_ok(), "1 MiB of é");

    for (what, markdown) in [
        (
            "one byte over",
            format!("canary-big-c1{}", "y".repeat(MIB + 1 - 13)),
        ),
        ("two-byte characters", "\u{e9}".repeat(600_000)),
    ] {
        assert!(markdown.len() > MIB, "{what}: the test text is over 1 MiB");
        let why = prepare(call(&markdown)).expect_err(what);
        assert!(why.contains("1 MiB"), "{what}: names 1 MiB: {why:.300}");
        assert!(!why.contains("canary-big-c1"), "{what}: echoes");
        assert!(why.len() < 1000, "{what}: {} bytes of words", why.len());
    }
}

/// Row 13 (D5): malformed arguments reach `prepare` (ToolGate admits them)
/// and are refused in words built from the declared id only, never echoing
/// the model's text.
#[test]
fn malformed_arguments_are_refused_in_words_from_the_id() {
    for (what, text) in [
        (
            "no document",
            r#"{"markdown":"canary-mal-2 text"}"#.to_string(),
        ),
        (
            "a document that is not a string",
            r#"{"document":7,"markdown":"canary-mal-2 text"}"#.to_string(),
        ),
        (
            "no markdown",
            format!(r#"{{"document":"{DOCUMENT}","text":"canary-mal-2"}}"#),
        ),
        (
            "markdown that is not a string",
            format!(r#"{{"document":"{DOCUMENT}","markdown":["canary-mal-2"]}}"#),
        ),
        ("not JSON", "canary-mal-2 is not JSON {".to_string()),
        ("a JSON array", r#"["canary-mal-2"]"#.to_string()),
        ("a JSON string", r#""canary-mal-2""#.to_string()),
    ] {
        let why = prepare_text(&text).expect_err(what);
        assert!(why.contains(DOCUMENT), "{what}: names the document: {why}");
        assert!(!why.contains("canary-mal-2"), "{what}: echoes: {why}");
    }
}

/// Row 10 at the tool (ToolGate refuses it first; the tool refuses it
/// too): a `document` naming another id is refused, naming the declared id
/// and never the model's.
#[test]
fn another_document_id_is_refused_naming_only_the_declared_one() {
    let why = prepare(json!({ "document": "canary-doc-id-55e", "markdown": "# x" }))
        .expect_err("another document");
    assert!(why.contains(DOCUMENT), "{why}");
    assert!(!why.contains("canary-doc-id-55e"), "{why}");
}

/// D8: a repeated `markdown` key is not refused, and the kept value is the
/// checked one: with an empty and a good value in either order, the call is
/// either refused (the empty one was kept and checked) or prepared with the
/// good one, never prepared with the empty one.
#[test]
fn a_repeated_key_keeps_one_checked_value() {
    let same = format!(r##"{{"document":"{DOCUMENT}","markdown":"# a","markdown":"# b"}}"##);
    let kept = prepare_text(&same).expect("a repeated key is not refused");
    assert!(
        kept.markdown == "# a" || kept.markdown == "# b",
        "{:?}",
        kept.markdown
    );
    for text in [
        format!(r##"{{"document":"{DOCUMENT}","markdown":"","markdown":"# good"}}"##),
        format!(r##"{{"document":"{DOCUMENT}","markdown":"# good","markdown":""}}"##),
    ] {
        if let Ok(p) = prepare_text(&text) {
            assert_eq!(p.markdown, "# good", "the checked value is kept: {text}");
        }
    }
}

/// The tool never names the document-writer port's method or the store's
/// command (the xtask rule is the real guard; this reads the module's own
/// text).
#[test]
fn write_document_names_no_document_writer() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/write_document.rs");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} must exist ({e})", path.display()));
    for name in [
        "record_document",
        "apply_document_write",
        "document_written",
    ] {
        assert!(
            !text.contains(name),
            "am-tools' write_document names `{name}`; only ToolGate calls the port (AD-29)"
        );
    }
}
