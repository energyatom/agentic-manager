//! The built-in `write_document` (epic 3 story 20; AD-11, AD-29 as amended
//! 2026-12-01): a [`DocumentTool`] that builds the tool's spec from the
//! step's declared document and checks a call's arguments into a
//! [`PreparedDocument`].
//!
//! It writes nothing and never reaches the store: ToolGate prepares a call
//! here, then writes it through the document-writer port, the one path a
//! draft takes. Every refusal is worded from the declared document id, the
//! rule and fixed words, never from the model's text. The Markdown is the
//! decoded `markdown` string, checked by am-domain's one document check and
//! kept as that same value (plan D8).

use am_domain::ToolSpec;
use am_domain::documents::{
    DOCUMENT_MAX_BYTES, DocumentFault, DocumentTool, PreparedDocument, document_fault,
};
use serde_json::{Value, json};

/// The tool's id (AD-11's built-in table).
pub const NAME: &str = "write_document";

/// am-tools' `write_document`.
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteDocument;

impl WriteDocument {
    pub fn new() -> WriteDocument {
        WriteDocument
    }
}

impl DocumentTool for WriteDocument {
    fn spec(&self, document_id: &str) -> ToolSpec {
        let schema = json!({
            "type": "object",
            "properties": {
                "document": {
                    "type": "string",
                    "enum": [document_id],
                    "description": "The document this step writes.",
                },
                "markdown": {
                    "type": "string",
                    "description": "The whole draft, as Markdown (not empty, at most 1 MiB).",
                },
            },
            "required": ["document", "markdown"],
        });
        ToolSpec {
            name: NAME.to_string(),
            description: format!(
                "Saves this attempt's draft of the document `{document_id}` as Markdown. A later call replaces the draft; when the step succeeds, its last saved draft becomes the document's next version."
            ),
            input_schema_json: schema.to_string(),
        }
    }

    fn prepare(&self, arguments_json: &str, document_id: &str) -> Result<PreparedDocument, String> {
        let shape = format!("a JSON object with `document` (\"{document_id}\") and `markdown`");
        let args: Value = serde_json::from_str(arguments_json)
            .map_err(|_| format!("the arguments are not JSON; write {shape}"))?;
        let Some(args) = args.as_object() else {
            return Err(format!(
                "the arguments are not a JSON object; write {shape}"
            ));
        };
        if args.get("document").and_then(Value::as_str) != Some(document_id) {
            return Err(format!(
                "this step writes only the document `{document_id}`, and the call names another document or none"
            ));
        }
        let Some(markdown) = args.get("markdown") else {
            return Err(format!(
                "the call has no `markdown`; `markdown` is the draft of the document `{document_id}` as text"
            ));
        };
        let Some(markdown) = markdown.as_str() else {
            return Err(format!(
                "the call's `markdown` is not text; it is the draft of the document `{document_id}` as a string"
            ));
        };
        if let Some(fault) = document_fault(markdown) {
            return Err(fault_words(fault, document_id));
        }
        Ok(PreparedDocument {
            markdown: markdown.to_string(),
        })
    }
}

/// The words of a failed document check: the rule, never the text.
fn fault_words(fault: DocumentFault, document_id: &str) -> String {
    match fault {
        DocumentFault::Empty => format!(
            "the call's `markdown` is empty or only whitespace, so it is no draft of the document `{document_id}`"
        ),
        DocumentFault::Nul => format!(
            "the call's `markdown` holds a NUL character, which a draft of the document `{document_id}` never holds"
        ),
        DocumentFault::TooLarge { bytes } => format!(
            "the call's `markdown` is {bytes} bytes, past the {DOCUMENT_MAX_BYTES} bytes (1 MiB) a draft of the document `{document_id}` may hold"
        ),
    }
}
