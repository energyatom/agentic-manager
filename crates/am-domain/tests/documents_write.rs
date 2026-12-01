//! Epic 3 story 20 (AD-10, AD-29 as amended 2026-12-01; plan Decisions Decision 1
//! and D9, matrix rows 8, 9 and 24): am-domain's document types.
//!
//! - One document check (`document_fault`) for the tool, the engine and
//!   the writer: not empty after trimming, no NUL, at most 1 MiB in bytes.
//! - `EngineResult::document_written`, the second constructor: labelled
//!   `tool:write_document`, its text built from the declared document id
//!   and the call sequence alone, with fixed words; equal inputs give equal
//!   results (so a rebuild equals the original).
//! - `DocumentWrite`'s `Debug` shows the Markdown's byte length only.
//!
//! The API pinned here (tester, 2026-12-01; the plan's Code Map):
//!
//! ```text
//! am_domain::documents::{DOCUMENT_MAX_BYTES, DocumentFault::{Empty, Nul, TooLarge { bytes }},
//!     document_fault(&str) -> Option<DocumentFault>,
//!     DocumentWrite { tool_call_id, step_run_id, call_seq, document_id, markdown, taint },
//!     DocumentWritten { document_id: String, call_seq: i64 }}
//! am_domain::EngineResult::document_written(&DocumentWritten) -> EngineResult
//! ```
//!
//! Written before any of it exists.
#![forbid(unsafe_code)]

use am_domain::documents::{
    DOCUMENT_MAX_BYTES, DocumentFault, DocumentWrite, DocumentWritten, document_fault,
};
use am_domain::{EngineResult, Taint};

const DOCUMENT: &str = "summary-note";

fn written(document: &str, seq: i64) -> DocumentWritten {
    DocumentWritten {
        document_id: document.into(),
        call_seq: seq,
    }
}

/// D9: the one check.
#[test]
fn the_document_check_is_one_rule() {
    assert_eq!(DOCUMENT_MAX_BYTES, 1024 * 1024);
    assert_eq!(document_fault("# Note\n\nbody"), None);
    assert_eq!(document_fault(&"x".repeat(DOCUMENT_MAX_BYTES)), None);
    assert_eq!(document_fault(""), Some(DocumentFault::Empty));
    assert_eq!(document_fault(" \n\t\r\n"), Some(DocumentFault::Empty));
    assert_eq!(document_fault("a\u{0}b"), Some(DocumentFault::Nul));
    assert!(matches!(
        document_fault(&"x".repeat(DOCUMENT_MAX_BYTES + 1)),
        Some(DocumentFault::TooLarge { bytes }) if bytes == DOCUMENT_MAX_BYTES + 1
    ));
    // Bytes, not characters.
    assert!(matches!(
        document_fault(&"\u{e9}".repeat(600_000)),
        Some(DocumentFault::TooLarge { .. })
    ));
}

/// Decision 1: the engine result of a document write names the declared id and
/// the call sequence, in fixed words, labelled `tool:write_document`; the
/// same inputs give the same result; another id or sequence another one.
#[test]
fn the_engine_result_holds_the_id_and_the_call_sequence_only() {
    let r = EngineResult::document_written(&written(DOCUMENT, 3));
    assert_eq!(r.label(), "tool:write_document");
    assert!(r.text().contains(DOCUMENT), "{}", r.text());
    assert!(
        r.text()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == "3"),
        "names the call sequence: {}",
        r.text()
    );
    assert_eq!(r, EngineResult::document_written(&written(DOCUMENT, 3)));
    assert_ne!(r, EngineResult::document_written(&written(DOCUMENT, 4)));
    assert_ne!(r, EngineResult::document_written(&written("other-note", 3)));
    // The table_write result keeps its own label.
    let row = EngineResult::row_written(&am_domain::rows::RowWritten {
        row_id: uuid::Uuid::now_v7(),
        version: 1,
        status: am_domain::rows::RowStatus::Inserted,
    });
    assert_eq!(row.label(), "tool:table_write");
    // Fixed words: the text is the id and the number in a template, so
    // two ids give texts that differ only where the id stands.
    let a = EngineResult::document_written(&written("aaa-note", 7));
    let b = EngineResult::document_written(&written("bbb-note", 7));
    assert_eq!(
        a.text().replace("aaa-note", "ID"),
        b.text().replace("bbb-note", "ID")
    );
}

/// The write's `Debug` never prints its Markdown.
#[test]
fn a_document_write_debug_prints_no_markdown() {
    let w = DocumentWrite {
        tool_call_id: "tc-1".into(),
        step_run_id: "sr-1".into(),
        call_seq: 1,
        document_id: DOCUMENT.into(),
        markdown: "canary-debug-markdown-4f2".into(),
        taint: Taint::Clean,
    };
    let shown = format!("{w:?}");
    assert!(!shown.contains("canary-debug-markdown-4f2"), "{shown}");
}
