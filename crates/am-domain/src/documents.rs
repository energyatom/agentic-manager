//! A seat's write of a document draft (AD-11, AD-29 as amended 2026-12-01;
//! epic 3 story 20): the one document check, what the document command
//! takes, the port ToolGate writes through, and the built-in tool's shape.
//! Owned types only (AD-5): no store or JSON-library type crosses here.
//!
//! A `write_document` call is admitted by ToolGate only for the step's
//! declared document; ToolGate checks the call through a [`DocumentTool`],
//! writes it through the [`DocumentWriter`] port (am-engine implements it
//! over the store's command; ToolGate is its only caller, enforced by
//! `cargo xtask check-deps`) and builds the success result itself with
//! [`crate::EngineResult::document_written`] from a [`DocumentWritten`]:
//! the declared id and the call sequence, never the Markdown.
//!
//! [`DocumentWrite`]'s `Debug` shows the Markdown's byte length only.
//!
//! ```
//! use am_domain::documents::{
//!     DOCUMENT_MAX_BYTES, DocumentFault, DocumentTool, DocumentWriteError, DocumentWriter,
//!     DocumentWritten, PreparedDocument, document_fault,
//! };
//! assert_eq!(document_fault(""), Some(DocumentFault::Empty));
//! assert_eq!(DOCUMENT_MAX_BYTES, 1024 * 1024);
//! fn _bound(_: &dyn DocumentWriter, _: &dyn DocumentTool) {}
//! fn _results(_: PreparedDocument, _: DocumentWritten, _: DocumentWriteError) {}
//! ```

use std::fmt;

use crate::{Actor, Taint, ToolSpec};

/// The most bytes a document version's Markdown may hold: 1 MiB.
pub const DOCUMENT_MAX_BYTES: usize = 1024 * 1024;

/// Why a text cannot be a document version (AD-29).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentFault {
    /// Empty or only whitespace.
    Empty,
    /// Holds a NUL character.
    Nul,
    /// Past [`DOCUMENT_MAX_BYTES`]; `bytes` is its size.
    TooLarge { bytes: usize },
}

/// The one document check (AD-29; plan D9): `None` when `markdown` is not
/// empty after trimming, holds no NUL and is at most [`DOCUMENT_MAX_BYTES`]
/// bytes. The tool, the engine and the writer all use it.
pub fn document_fault(markdown: &str) -> Option<DocumentFault> {
    if markdown.trim().is_empty() {
        return Some(DocumentFault::Empty);
    }
    if markdown.contains('\0') {
        return Some(DocumentFault::Nul);
    }
    if markdown.len() > DOCUMENT_MAX_BYTES {
        return Some(DocumentFault::TooLarge {
            bytes: markdown.len(),
        });
    }
    None
}

/// One document write, keyed by its step run and call sequence (AD-8: a
/// second write at a key writes nothing). `taint` is the write's own, which
/// the store raises to the attempt's committed taint.
#[derive(Clone, PartialEq, Eq)]
pub struct DocumentWrite {
    pub tool_call_id: String,
    pub step_run_id: String,
    pub call_seq: i64,
    pub document_id: String,
    pub markdown: String,
    pub taint: Taint,
}

impl fmt::Debug for DocumentWrite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DocumentWrite")
            .field("tool_call_id", &self.tool_call_id)
            .field("step_run_id", &self.step_run_id)
            .field("call_seq", &self.call_seq)
            .field("document_id", &self.document_id)
            .field("markdown_bytes", &self.markdown.len())
            .field("taint", &self.taint)
            .finish()
    }
}

/// The committed write a [`DocumentWriter`] answers with, read back from
/// the store's data-free receipt: engine values only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentWritten {
    pub document_id: String,
    pub call_seq: i64,
}

/// Why a document write did not commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentWriteError {
    /// Refused in words the model may read: an untrusted error result; the
    /// step goes on.
    Refused(String),
    /// The store failed or refused the write for a reason the model cannot
    /// act on: the step stops.
    Failed(String),
}

impl fmt::Display for DocumentWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DocumentWriteError::Refused(words) | DocumentWriteError::Failed(words) => {
                f.write_str(words)
            }
        }
    }
}

/// A call's checked Markdown (plan D8: the decoded value, stored as is).
#[derive(Clone, PartialEq, Eq)]
pub struct PreparedDocument {
    pub markdown: String,
}

impl fmt::Debug for PreparedDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedDocument")
            .field("markdown_bytes", &self.markdown.len())
            .finish()
    }
}

/// The document-writer port (AD-29 as amended 2026-12-01): a seat's write
/// of one document draft, as `actor` (the attempt's own `Actor::Seat`).
/// am-engine implements it over the store's document command; ToolGate is
/// its only caller (`cargo xtask check-deps`). Synchronous: the store's
/// writer commits it before it returns.
pub trait DocumentWriter: Send + Sync {
    fn record_document(
        &self,
        actor: Actor,
        write: DocumentWrite,
    ) -> Result<DocumentWritten, DocumentWriteError>;
}

/// The built-in `write_document`: its spec for the step's declared
/// document, and the checks that turn a call's arguments into a
/// [`PreparedDocument`]. It writes nothing: ToolGate writes through the
/// [`DocumentWriter`] port. Refusals are words built from the declared id
/// and the rule, never from the model's text.
pub trait DocumentTool: Send + Sync {
    fn spec(&self, document_id: &str) -> ToolSpec;
    fn prepare(&self, arguments_json: &str, document_id: &str) -> Result<PreparedDocument, String>;
}
