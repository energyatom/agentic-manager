//! Epic 3 story 20 (AD-10, AD-29 as amended 2026-12-01, owner: "write_document
//! must go through ToolGate only"; plan matrix row 25): `cargo xtask
//! check-deps` call-site rules for the document write, as 3.6's for the row
//! writer, each over whole-file shipped text with whitespace around `.` and
//! `::` normalised and line breaks joined:
//!
//! - the port method `record_document` stands only as its call in
//!   `crates/am-engine/src/toolgate.rs`, the trait's definition in
//!   `crates/am-domain/src/documents.rs` and the `fn record_document` line
//!   of `crates/am-engine/src/document_writer.rs`;
//! - the store command `apply_document_write` stands only in
//!   `crates/am-store/src/` and `crates/am-engine/src/document_writer.rs`;
//! - `EngineResult::document_written` stands only in `toolgate.rs` and its
//!   definition in `crates/am-domain/src/content.rs`;
//! - the Markdown reader `document_version_text` stands only in
//!   `crates/am-store/src/` and `crates/am-app/src/gate.rs`;
//! - an `as` (or `type`) alias of `DocumentWriter`, and a glob import of
//!   `am_domain::documents::*` outside am-domain, fail anywhere in
//!   `crates/`.
//!
//! Each finding names the file, the line, the token and AD-29 (AD-10 for
//! the engine result). Tests, comments and literals are not shipped code.
//! Written before the rules exist.
#![forbid(unsafe_code)]

mod common;

use common::{repo_root, stderr, xtask};

fn metadata(name: &str) -> String {
    repo_root()
        .join("xtask/tests/fixtures/metadata")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn deps_at(root: &std::path::Path) -> std::process::Output {
    xtask(&[
        "check-deps",
        "--metadata",
        &metadata("clean.json"),
        "--root",
        &root.to_string_lossy(),
    ])
}

const DOCUMENTS_PORT: &str = "use crate::{Actor, Taint};\npub struct DocumentWrite {\n    pub document_id: String,\n    pub markdown: String,\n    pub taint: Taint,\n}\n/// ```\n/// let _ = writer.record_document(actor, write);\n/// ```\npub trait DocumentWriter: Send + Sync {\n    fn record_document(&self, actor: Actor, write: DocumentWrite) -> Result<DocumentWritten, DocumentWriteError>;\n}\n";

const ENGINE_RESULT_DEF: &str = "pub struct EngineResult {\n    label: String,\n    text: String,\n}\nimpl EngineResult {\n    pub fn row_written(written: &RowWritten) -> EngineResult {\n        EngineResult { label: \"tool:table_write\".into(), text: format!(\"{}\", written.version) }\n    }\n    pub fn document_written(written: &DocumentWritten) -> EngineResult {\n        EngineResult { label: \"tool:write_document\".into(), text: format!(\"{} {}\", written.document_id, written.call_seq) }\n    }\n}\n";

const TOOLGATE: &str = "use std::sync::Arc;\nuse am_domain::documents::{DocumentTool, DocumentWrite, DocumentWriter};\nuse am_domain::{Actor, EngineResult};\npub struct ToolGate {\n    documents: Option<Arc<dyn DocumentWriter>>,\n}\nimpl ToolGate {\n    fn write_document_call(&self, actor: Actor, write: DocumentWrite) -> Result<EngineResult, String> {\n        let docs = self.documents.as_ref().ok_or(\"no writer\")?;\n        match docs.record_document(actor, write) {\n            Ok(written) => Ok(EngineResult::document_written(&written)),\n            Err(e) => Err(words(e)),\n        }\n    }\n}\n";

const DOCUMENT_WRITER: &str = "use am_domain::documents::{DocumentWrite, DocumentWriteError, DocumentWriter, DocumentWritten};\nuse am_domain::Actor;\npub struct StoreDocumentWriter {\n    writer: am_store::Writer,\n}\nimpl DocumentWriter for StoreDocumentWriter {\n    fn record_document(&self, actor: Actor, write: DocumentWrite) -> Result<DocumentWritten, DocumentWriteError> {\n        let key = (write.step_run_id.clone(), write.call_seq);\n        self.writer.apply_document_write(actor, write).map_err(refused)?;\n        self.read_back(&key)\n    }\n}\n";

const STORE_LIB: &str = "impl Writer {\n    pub fn apply_document_write(&self, actor: Actor, write: DocumentWrite) -> Result<(), StoreError> {\n        self.send(actor, Command::Document(write))\n    }\n}\n";

const STORE_DOCUMENTS: &str = "impl Reader {\n    pub fn document_version_text(&self, version_id: &str) -> Result<Option<String>, StoreError> {\n        self.text_of(version_id)\n    }\n}\npub(crate) fn apply_document_write(tx: &Transaction, actor: &Actor, write: DocumentWrite) -> Result<(), StoreError> {\n    Ok(())\n}\n";

const GATE: &str = "pub fn draft_text(reader: &am_store::Reader, version_id: &str) -> Result<String, String> {\n    Ok(reader.document_version_text(version_id).map_err(|e| e.to_string())?.unwrap_or_default())\n}\n";

fn documents_files() -> Vec<(&'static str, &'static str)> {
    vec![
        ("crates/am-domain/src/documents.rs", DOCUMENTS_PORT),
        ("crates/am-domain/src/content.rs", ENGINE_RESULT_DEF),
        ("crates/am-engine/src/toolgate.rs", TOOLGATE),
        ("crates/am-engine/src/document_writer.rs", DOCUMENT_WRITER),
        ("crates/am-store/src/lib.rs", STORE_LIB),
        ("crates/am-store/src/documents.rs", STORE_DOCUMENTS),
        ("crates/am-app/src/gate.rs", GATE),
        (
            "crates/am-engine/src/run.rs",
            "use std::sync::Arc;\nuse am_domain::documents::DocumentWriter;\nfn gate(store: &am_store::Store) -> ToolGate {\n    let docs: Arc<dyn DocumentWriter> = Arc::new(crate::document_writer::StoreDocumentWriter::new(store));\n    ToolGate::shipped(rows(), None, audit()).with_documents(docs, tool())\n}\n",
        ),
        (
            "crates/am-tools/src/write_document.rs",
            "// Never calls record_document or apply_document_write; ToolGate does (AD-29).\nconst WHY: &str = \"EngineResult::document_written is ToolGate's, and so is .record_document(\";\npub struct WriteDocument;\n",
        ),
        (
            "crates/am-e2e/tests/trust/taint_tool_result_write_document.rs",
            "fn t(w: &dyn DocumentWriter, s: &am_store::Writer, r: &am_store::Reader, a: Actor, x: DocumentWrite, y: DocumentWrite) {\n    let written = w.record_document(a.clone(), x).unwrap();\n    let _ = EngineResult::document_written(&written);\n    let _ = s.apply_document_write(a, y);\n    let _ = r.document_version_text(\"v\");\n}\n",
        ),
    ]
}

fn documents_tree(files: &[(&str, &str)]) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let mut all = documents_files();
    for (file, _) in files {
        all.retain(|(f, _)| f != file);
    }
    for (file, text) in all.iter().chain(files.iter()) {
        common::write(tmp.path(), file, text);
    }
    tmp
}

fn lines_holding(source: &str, markers: &[&str]) -> Vec<usize> {
    source
        .lines()
        .enumerate()
        .filter(|(_, l)| markers.iter().any(|m| l.contains(m)))
        .map(|(i, _)| i + 1)
        .collect()
}

/// `check-deps` with `(file, source)` planted fails, naming `file:<line>`
/// for a line holding one of `markers`, and every one of `words`; no other
/// allowed site is a finding.
fn refused(what: &str, file: &str, source: &str, markers: &[&str], words: &[&str]) {
    let tmp = documents_tree(&[(file, source)]);
    let out = deps_at(tmp.path());
    let err = stderr(&out);
    assert!(!out.status.success(), "{what}: must fail: {err}");
    let lines = lines_holding(source, markers);
    assert!(!lines.is_empty(), "{what}: the source holds {markers:?}");
    assert!(
        lines.iter().any(|n| err.contains(&format!("{file}:{n}"))),
        "{what}: names {file} at a line holding {markers:?} ({lines:?}): {err}"
    );
    for w in words {
        assert!(err.contains(w), "{what}: names `{w}`: {err}");
    }
    for (allowed, _) in documents_files() {
        if allowed != file {
            assert!(
                !err.contains(allowed),
                "{what}: an allowed site is not a finding ({allowed}): {err}"
            );
        }
    }
}

fn refused_in_file(what: &str, file: &str, source: &str, words: &[&str]) {
    let tmp = documents_tree(&[(file, source)]);
    let out = deps_at(tmp.path());
    let err = stderr(&out);
    assert!(!out.status.success(), "{what}: must fail: {err}");
    assert!(err.contains(file), "{what}: names {file}: {err}");
    for w in words {
        assert!(err.contains(w), "{what}: names `{w}`: {err}");
    }
}

/// The allowed sites, tests, comments and literals pass.
#[test]
fn the_allowed_document_sites_pass() {
    let tmp = documents_tree(&[]);
    let out = deps_at(tmp.path());
    assert!(out.status.success(), "{}", stderr(&out));
}

/// Only ToolGate calls the document-writer port: planted calls elsewhere
/// (another am-engine file, am-tools, am-app; split over lines; spaced
/// around `.`; by path with spaces around `::`; a second call in the
/// implementation's file) fail, naming `record_document` and AD-29.
#[test]
fn only_toolgate_calls_the_document_writer() {
    for (what, file, source) in [
        (
            "another am-engine file",
            "crates/am-engine/src/run.rs",
            "fn save(docs: &dyn DocumentWriter, a: Actor, x: DocumentWrite) {\n    let _ = docs.record_document(a, x);\n}\n",
        ),
        (
            "am-tools",
            "crates/am-tools/src/write_document.rs",
            "pub fn save(docs: &dyn am_domain::documents::DocumentWriter, a: Actor, x: DocumentWrite) {\n    let _ = docs.record_document(a, x);\n}\n",
        ),
        (
            "am-app",
            "crates/am-app/src/run.rs",
            "pub fn save(docs: &dyn am_domain::documents::DocumentWriter, a: Actor, x: DocumentWrite) {\n    let _ = docs.record_document(a, x);\n}\n",
        ),
        (
            "a call split over lines",
            "crates/am-engine/src/scheduler.rs",
            "fn save(&self, a: Actor, x: DocumentWrite) {\n    let _ = self\n        .docs\n        .record_document(a, x);\n}\n",
        ),
        (
            "spaces around the dot",
            "crates/am-engine/src/gate.rs",
            "fn save(&self, a: Actor, x: DocumentWrite) {\n    let _ = self.docs . record_document (a, x);\n}\n",
        ),
        (
            "the method by path, spaces around ::",
            "crates/am-server/src/runs.rs",
            "fn save(w: &dyn DocumentWriter, a: Actor, x: DocumentWrite) {\n    let _ = DocumentWriter :: record_document(w, a, x);\n}\n",
        ),
        (
            "a second call in the implementation's file",
            "crates/am-engine/src/document_writer.rs",
            "use am_domain::documents::{DocumentWrite, DocumentWriteError, DocumentWriter, DocumentWritten};\nuse am_domain::Actor;\npub struct StoreDocumentWriter {\n    writer: am_store::Writer,\n}\nimpl DocumentWriter for StoreDocumentWriter {\n    fn record_document(&self, actor: Actor, write: DocumentWrite) -> Result<DocumentWritten, DocumentWriteError> {\n        self.writer.apply_document_write(actor, write).map_err(refused)?;\n        todo!()\n    }\n}\nimpl StoreDocumentWriter {\n    fn again(&self, a: Actor, x: DocumentWrite) {\n        let _ = self.record_document(a, x);\n    }\n}\n",
        ),
    ] {
        let marker = if what.starts_with("a second call") {
            ".record_document("
        } else {
            "record_document"
        };
        refused(what, file, source, &[marker], &["record_document", "AD-29"]);
    }
}

/// The store's document command is named only in am-store and the engine's
/// implementation of the port.
#[test]
fn the_store_document_write_is_named_only_by_the_engines_document_writer() {
    let call = "fn save(w: &am_store::Writer, a: Actor, x: DocumentWrite) {\n    let _ = w.apply_document_write(a, x);\n}\n";
    for (what, file, source) in [
        ("am-app", "crates/am-app/src/run.rs", call),
        ("am-server", "crates/am-server/src/inbox.rs", call),
        ("the engine's driver", "crates/am-engine/src/run.rs", call),
        (
            "ToolGate itself",
            "crates/am-engine/src/toolgate.rs",
            "pub struct ToolGate {\n    store: am_store::Writer,\n}\nimpl ToolGate {\n    fn save(&self, actor: Actor, write: DocumentWrite) -> Result<(), String> {\n        self.store.apply_document_write(actor, write).map_err(|e| e.to_string())\n    }\n}\n",
        ),
        (
            "spacing and a line break",
            "crates/am-tools/src/lib.rs",
            "fn save(w: &Writer, a: Actor, x: DocumentWrite) {\n    let _ = w\n        . apply_document_write (a, x);\n}\n",
        ),
    ] {
        refused(
            what,
            file,
            source,
            &["apply_document_write"],
            &["apply_document_write", "AD-29"],
        );
    }
}

/// Only ToolGate builds a document write's engine result.
#[test]
fn only_toolgate_builds_a_document_engine_result() {
    for (what, file, source) in [
        (
            "the engine's driver",
            "crates/am-engine/src/run.rs",
            "fn result(w: &DocumentWritten) -> Part {\n    Part::EngineResult { call_id: \"c\".into(), result: EngineResult::document_written(w) }\n}\n",
        ),
        (
            "am-tools",
            "crates/am-tools/src/write_document.rs",
            "pub fn result(w: &DocumentWritten) -> am_domain::EngineResult {\n    am_domain::EngineResult::document_written(w)\n}\n",
        ),
        (
            "another am-domain file",
            "crates/am-domain/src/llm.rs",
            "impl From<DocumentWritten> for Part {\n    fn from(w: DocumentWritten) -> Part {\n        Part::EngineResult { call_id: String::new(), result: EngineResult::document_written(&w) }\n    }\n}\n",
        ),
        (
            "spaces around ::",
            "crates/am-engine/src/gate.rs",
            "fn r(w: &DocumentWritten) -> EngineResult {\n    EngineResult :: document_written(w)\n}\n",
        ),
        (
            "a qualified path",
            "crates/am-engine/src/scheduler.rs",
            "fn r(w: &DocumentWritten) -> EngineResult {\n    <EngineResult>::document_written(w)\n}\n",
        ),
    ] {
        refused(
            what,
            file,
            source,
            &["document_written"],
            &["EngineResult", "AD-10"],
        );
    }
}

/// The Markdown reader stands only in am-store and the gate's Draft view.
#[test]
fn the_markdown_reader_is_named_only_by_the_store_and_the_gate() {
    for (what, file) in [
        ("the engine's driver", "crates/am-engine/src/run.rs"),
        ("ToolGate", "crates/am-engine/src/toolgate.rs"),
        ("am-server", "crates/am-server/src/inbox.rs"),
        ("am-app's run", "crates/am-app/src/run.rs"),
    ] {
        refused(
            what,
            file,
            "fn peek(r: &am_store::Reader, v: &str) -> Option<String> {\n    r . document_version_text (v).unwrap()\n}\n",
            &["document_version_text"],
            &["document_version_text", "AD-29"],
        );
    }
}

/// Aliases and globs: an `as` or `type` alias of `DocumentWriter` (also in
/// ToolGate's own file), and a glob import of `am_domain::documents::*`
/// outside am-domain, fail.
#[test]
fn aliases_and_globs_of_the_document_port_fail() {
    for (what, file, source) in [
        (
            "an alias in a plain file",
            "crates/am-engine/src/run.rs",
            "use am_domain::documents::DocumentWriter as W;\nfn keep(_w: &dyn W) {}\n",
        ),
        (
            "an alias in ToolGate's own file",
            "crates/am-engine/src/toolgate.rs",
            "use std::sync::Arc;\nuse am_domain::documents::DocumentWriter as Docs;\nuse am_domain::{Actor, EngineResult};\npub struct ToolGate {\n    documents: Arc<dyn Docs>,\n}\nimpl ToolGate {\n    fn write_document_call(&self, actor: Actor, write: DocumentWrite) -> Result<EngineResult, String> {\n        match self.documents.record_document(actor, write) {\n            Ok(written) => Ok(EngineResult::document_written(&written)),\n            Err(e) => Err(words(e)),\n        }\n    }\n}\n",
        ),
        (
            "a type alias",
            "crates/am-mcp/src/lib.rs",
            "type W = dyn am_domain::documents::DocumentWriter;\nfn keep(_w: &W) {}\n",
        ),
    ] {
        refused(what, file, source, &["DocumentWriter"], &["DocumentWriter"]);
    }
    refused_in_file(
        "a glob import of am_domain::documents outside am-domain",
        "crates/am-app/src/run.rs",
        "use std::sync::Arc;\nuse am_domain::documents::*;\npub fn document_tool() -> Option<Arc<dyn DocumentTool>> {\n    None\n}\n",
        &[],
    );
}
