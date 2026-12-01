//! The engine's implementation of the document-writer port (epic 3 story
//! 20; AD-8, AD-29 as amended 2026-12-01): [`StoreDocumentWriter`], over
//! the store's document command. It is the one shipped file outside
//! am-store that names the command, and ToolGate is its only caller
//! (`cargo xtask check-deps`).
//!
//! A write commits through the store's single writer; the answer is read
//! back from the store's data-free receipt at the write's key (its step
//! run and call sequence), never from what was asked and never holding the
//! Markdown. A key that holds this write already writes nothing (the
//! store's replay, only for the same write again) and answers the first
//! write, so the result equals the one a resume rebuilds. The store's
//! refusal of the Markdown (the one document check) is
//! [`DocumentWriteError::Refused`] in the store's words, which never quote
//! the text; every other failure is [`DocumentWriteError::Failed`].

use std::sync::Mutex;

use am_domain::Actor;
use am_domain::documents::{DocumentWrite, DocumentWriteError, DocumentWriter, DocumentWritten};
use am_store::{Reader, Store, StoreError, Writer};

/// The document-writer port over a project's store.
pub struct StoreDocumentWriter {
    writer: Writer,
    /// A read-only connection for the receipts, or why it did not open (then
    /// every write fails in those words, before anything is sent).
    reader: Result<Mutex<Reader>, String>,
}

impl StoreDocumentWriter {
    pub fn new(store: &Store) -> StoreDocumentWriter {
        StoreDocumentWriter {
            writer: store.writer(),
            reader: store.reader().map(Mutex::new).map_err(|e| {
                format!("the journal could not be read for a document write's receipt: {e}")
            }),
        }
    }
}

impl DocumentWriter for StoreDocumentWriter {
    fn record_document(
        &self,
        actor: Actor,
        write: DocumentWrite,
    ) -> Result<DocumentWritten, DocumentWriteError> {
        let (step_run_id, call_seq) = (write.step_run_id.clone(), write.call_seq);
        let reader = self
            .reader
            .as_ref()
            .map_err(|e| DocumentWriteError::Failed(e.clone()))?;
        self.writer
            .apply_document_write(actor, write)
            .map_err(|e| match e {
                StoreError::DocumentRefused(words) => DocumentWriteError::Refused(words),
                other => DocumentWriteError::Failed(other.to_string()),
            })?;
        let reader = reader.lock().unwrap_or_else(|p| p.into_inner());
        let receipt = reader
            .document_write_receipt(&step_run_id, call_seq)
            .map_err(|e| DocumentWriteError::Failed(e.to_string()))?
            .ok_or_else(|| {
                DocumentWriteError::Failed(format!(
                    "the document write of call {call_seq} of step run {step_run_id} committed, and the journal holds no receipt of it"
                ))
            })?;
        Ok(DocumentWritten {
            document_id: receipt.document_id,
            call_seq: receipt.call_seq,
        })
    }
}
