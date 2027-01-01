//! The `LlmProvider` port (AD-5, AD-31).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::content::{
    EngineResult, FileKind, Instruction, TrustedInput, UntrustedContent, UntrustedData,
};
use crate::redaction::shown_model;
use crate::{BoxFuture, CancelSignal};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON schema of the input, as JSON text.
    pub input_schema_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// The arguments, as JSON text.
    pub arguments_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// Trusted text (user role only).
    Instruction(Instruction),
    /// A trusted input (AD-10, AD-27): a clean step's output or an owner's
    /// note, with its label (user role only), after the step instruction and
    /// outside the untrusted fence; never in the system position.
    Trusted(TrustedInput),
    /// Fenced untrusted text or a native file part (user role only).
    Untrusted(UntrustedData),
    /// Text the model wrote earlier (assistant role only).
    AssistantText(String),
    /// A tool call the model made earlier (assistant role only).
    ToolCall(ToolCall),
    /// A tool's result (user role only); tool results are untrusted.
    ToolResult {
        call_id: String,
        content: UntrustedData,
    },
    /// Story 3.6 (AD-10 as amended 2026-11-24): the result of a successful
    /// `table_write` (user role only), in its call's tool-result position.
    /// ToolGate builds it from engine values alone, so it is not fenced and
    /// does not taint; an error result is a [`Part::ToolResult`].
    EngineResult {
        call_id: String,
        result: EngineResult,
    },
}

/// Fenced data is a part of its own kind (story 3.5, review R3): code that
/// may build an `Instruction` hands data on through this, without naming the
/// untrusted types or `Part::Untrusted`.
impl From<UntrustedData> for Part {
    fn from(data: UntrustedData) -> Part {
        Part::Untrusted(data)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub role: Role,
    pub parts: Vec<Part>,
}

/// The context window a call was checked against (epic 4 story 20; AD-31
/// as amended 2026-12-04), or none. Owner, 2026-12-04: "once am-engine sets
/// the window it can't be cleared or changed by a provider". Its value is
/// private and read only through [`CheckedWindow::tokens`]; it has no
/// `Default`, setter or arithmetic. Its two makers are named only where
/// `cargo xtask seam-guard` allows: [`CheckedWindow::engine_checked`] in
/// am-engine's window check, [`CheckedWindow::no_window_checked`] in the code that
/// builds requests (am-domain, am-engine, am-app's Account test and spike).
/// So an adapter can only copy the window it was handed (Ollama's
/// `options.num_ctx`): never clear, raise, lower, fill or replace it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckedWindow(Option<u32>);

impl CheckedWindow {
    /// The window am-engine checked the request against. am-engine's
    /// window check and tests only.
    pub fn engine_checked(tokens: u32) -> CheckedWindow {
        CheckedWindow(Some(tokens))
    }

    /// No window was checked for this request. Request builders and tests
    /// only; never a provider.
    pub fn no_window_checked() -> CheckedWindow {
        CheckedWindow(None)
    }

    /// The window, in tokens; `None` when none was checked.
    pub fn tokens(self) -> Option<u32> {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRequest {
    pub model: String,
    pub system: Vec<Instruction>,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub max_output_tokens: u32,
    /// The window the engine checked this request against, for the link it
    /// goes to, or [`CheckedWindow::no_window_checked`] (story 4.20, AD-31).
    pub context_window: CheckedWindow,
}

impl ChatRequest {
    /// Every file part in the request, in order.
    pub fn file_parts(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for m in &self.messages {
            for p in &m.parts {
                let data = match p {
                    Part::Untrusted(d) => d,
                    Part::ToolResult { content, .. } => content,
                    _ => continue,
                };
                if let UntrustedContent::File(f) = data.content() {
                    out.push((f.name.clone(), f.media_type.clone()));
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// Which file types a model reads natively (AD-31). Plain text is readable by every model.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCapabilities {
    pub reads_pdf: bool,
    pub reads_images: bool,
    pub reads_office: bool,
    pub reads_audio: bool,
}

impl ModelCapabilities {
    pub fn reads(&self, kind: FileKind) -> bool {
        match kind {
            FileKind::Text => true,
            FileKind::Pdf => self.reads_pdf,
            FileKind::Image => self.reads_images,
            FileKind::Office => self.reads_office,
            FileKind::Audio => self.reads_audio,
            FileKind::Other => false,
        }
    }
}

/// A model's file size limits, in bytes (story 2.9, AD-31). `None` is no
/// limit known. Each is held to a file's base64-encoded size (DR-287).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileLimits {
    /// Each non-text file part.
    pub file_max_bytes: Option<u64>,
    /// Each image part.
    pub image_max_bytes: Option<u64>,
    /// The sum of a request's non-text file parts.
    pub request_max_bytes: Option<u64>,
}

/// What the caller measured of a file, for an estimate (story 2.9). Nothing
/// here counts pages or decodes an image (AD-30): the caller supplies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileMeasure {
    PdfPages(u64),
    ImagePixels { width: u64, height: u64 },
    TextChars(u64),
}

/// A model's per-type token estimates (story 2.9). `None` is no estimate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileEstimate {
    pub pdf_page_tokens: Option<u64>,
    pub image_token_pixels: Option<u64>,
    pub text_token_chars: Option<u64>,
}

impl FileEstimate {
    /// The estimated tokens of a measured file, rounded up; `None` when the
    /// model has no estimate for that type.
    pub fn tokens(&self, measure: FileMeasure) -> Option<u64> {
        match measure {
            FileMeasure::PdfPages(n) => self.pdf_page_tokens.map(|t| n.saturating_mul(t)),
            FileMeasure::ImagePixels { width, height } => self
                .image_token_pixels
                .filter(|d| *d > 0)
                .map(|d| width.saturating_mul(height).div_ceil(d)),
            FileMeasure::TextChars(n) => self
                .text_token_chars
                .filter(|d| *d > 0)
                .map(|d| n.div_ceil(d)),
        }
    }
}

/// A model's file facts as an adapter uses them (story 2.9): which types it
/// reads, its size limits and its estimates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileInputs {
    pub reads: ModelCapabilities,
    pub limits: FileLimits,
    pub estimate: FileEstimate,
}

/// The one file check every adapter's `check_file_parts` calls (story 2.9,
/// AD-30, AD-31). A non-text file part passes only when `reads` says the
/// model reads its kind, `native(kind, media_type)` says the adapter's API
/// takes that type, and no limit is passed (each file, each image, and the
/// sum of the request's non-text files). Plain text always passes.
/// Nothing is converted; a refusal is a worded `Unsupported`.
///
/// DR-287 (owner, 2026-12-04): every limit is held to the file's
/// base64-encoded size, because every adapter that calls this (Anthropic,
/// the Responses API, OpenAI-compatible, Ollama native) sends a file part
/// inline as base64 and the provider counts those bytes. An adapter that
/// uploads raw bytes (a Files API, say) would need the raw size instead;
/// none does today. The `data:<type>;base64,` prefix of a data URL (tens of
/// bytes) is not counted.
pub fn check_files(
    request: &ChatRequest,
    reads: ModelCapabilities,
    limits: &FileLimits,
    native: impl Fn(FileKind, &str) -> bool,
) -> Result<(), ProviderError> {
    let model = request.model.as_str();
    let mut sum: u64 = 0;
    for m in &request.messages {
        for p in &m.parts {
            let data = match p {
                Part::Untrusted(d) => d,
                Part::ToolResult { content, .. } => content,
                _ => continue,
            };
            let UntrustedContent::File(f) = data.content() else {
                continue;
            };
            let kind = f.kind();
            if kind == FileKind::Text {
                continue;
            }
            if !reads.reads(kind) || !native(kind, &f.media_type) {
                return Err(ProviderError::unsupported(&f.name, &f.media_type, model));
            }
            let bytes = f.bytes.len() as u64;
            let encoded = base64_len(bytes);
            let image_limit = limits.image_max_bytes.filter(|_| kind == FileKind::Image);
            // The tightest limit passed, so the refusal names the size to aim for.
            if let Some(limit) = [limits.file_max_bytes, image_limit]
                .into_iter()
                .flatten()
                .filter(|l| encoded > *l)
                .min()
            {
                return Err(ProviderError::too_large(
                    &f.name,
                    &f.media_type,
                    model,
                    bytes,
                    encoded,
                    limit,
                ));
            }
            sum = sum.saturating_add(encoded);
            if let Some(limit) = limits.request_max_bytes
                && sum > limit
            {
                return Err(ProviderError::Unsupported {
                    media_type: f.media_type.clone(),
                    model: model.to_string(),
                    message: format!(
                        "The files in this call to {} come to {sum} bytes once base64-encoded for sending, over its limit of {limit} bytes per request. Send fewer or smaller files. Nothing was sent.",
                        shown_model(model)
                    ),
                });
            }
        }
    }
    Ok(())
}

/// The length of `raw` bytes in standard padded base64: 4 × ceil(raw / 3)
/// (DR-287).
fn base64_len(raw: u64) -> u64 {
    raw.div_ceil(3).saturating_mul(4)
}

/// The request-body key that carries a call's output limit. Newer OpenAI
/// models refuse `max_tokens` and want `max_completion_tokens` (ticket 11).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputLimitField {
    #[default]
    MaxTokens,
    MaxCompletionTokens,
}

impl OutputLimitField {
    pub fn as_str(self) -> &'static str {
        match self {
            OutputLimitField::MaxTokens => "max_tokens",
            OutputLimitField::MaxCompletionTokens => "max_completion_tokens",
        }
    }

    /// The other key.
    pub fn other(self) -> Self {
        match self {
            OutputLimitField::MaxTokens => OutputLimitField::MaxCompletionTokens,
            OutputLimitField::MaxCompletionTokens => OutputLimitField::MaxTokens,
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "max_tokens" => Some(OutputLimitField::MaxTokens),
            "max_completion_tokens" => Some(OutputLimitField::MaxCompletionTokens),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    TextDelta(String),
    ToolCall(ToolCall),
    /// Usage so far (cumulative), as reported by the provider.
    Usage(Usage),
    /// A reasoning ("thinking") delta, as it arrived (story 2.6, DR-221).
    /// Kept apart: never a `TextDelta`, never part of a tool call's
    /// arguments, never in `ChatOutcome.text`, and never written anywhere
    /// (journal, prompt, output, audit, log). Only its length leaves the
    /// adapter, as `ChatOutcome.reasoning_chars`.
    ReasoningDelta(String),
}

/// Receives stream events as they arrive, so usage up to a cancel is known.
pub trait EventSink: Send + Sync {
    fn on_event(&self, event: StreamEvent);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Cancelled,
    /// The model refused (Anthropic `refusal`, compatible `content_filter`).
    Refusal,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatOutcome {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    /// `None` when the provider never reported usage (the ledger then settles at
    /// the reservation, AD-9).
    pub usage: Option<Usage>,
    pub stop: StopReason,
    /// The reasoning's length in characters (every `ReasoningDelta`
    /// together); 0 when the model sent none. The only trace of reasoning
    /// that leaves an adapter (story 2.6, DR-221).
    pub reasoning_chars: u64,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProviderError {
    /// A file part whose type the model's flags exclude; raised before any byte is sent.
    #[error("{message}")]
    Unsupported {
        media_type: String,
        model: String,
        message: String,
    },
    /// Refused before or while sending, not transient: blocked by the
    /// allow-list, a keychain refusal, a missing secret, a body too large.
    #[error("network refused or failed: {0}")]
    Egress(String),
    /// A network failure (story 3.8): connect refused, reset, idle limit or
    /// a body cut mid-stream. Transient.
    /// The words are the egress client's own (`network error: …`).
    #[error("{0}")]
    Network(String),
    /// `retry_after_ms` is the provider's `Retry-After`, already capped.
    #[error("the provider answered HTTP {status}: {body}")]
    Http {
        status: u16,
        body: String,
        retry_after_ms: Option<u64>,
    },
    #[error("unexpected provider stream: {0}")]
    Protocol(String),
}

/// Whether an error may be retried on the same link (story 3.8, AD-19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    /// Retried with backoff, up to the maximum, before a switch.
    Transient,
    /// Never retried; a switch to the next link when the error allows one.
    Permanent,
}

/// The HTTP statuses that are transient (story 3.8 Design Notes).
const TRANSIENT_STATUSES: [u16; 8] = [408, 425, 429, 500, 502, 503, 504, 529];

/// How a stream error in Ollama's own words begins (made only by
/// [`ProviderError::ollama_said`]).
const OLLAMA_SAID: &str = "Ollama said: ";

/// The most characters of Ollama's words a person is shown: 200, so that
/// the left try's run-log line, which the store keeps to 300 characters,
/// usually still holds the model's name, the words and what happened next.
/// With full-length words and long model names it can still be cut, losing
/// its closing quote and ending (DR-298); the step reason and the Failure
/// item keep them.
pub const OLLAMA_WORDS_MAX: usize = 200;

impl ProviderError {
    /// The one place the error classes are listed (story 3.8).
    pub fn class(&self) -> ErrorClass {
        match self {
            ProviderError::Network(_) => ErrorClass::Transient,
            ProviderError::Http { status, .. } if TRANSIENT_STATUSES.contains(status) => {
                ErrorClass::Transient
            }
            _ => ErrorClass::Permanent,
        }
    }

    /// The words a `local-ollama` call answered HTTP 500 also says (owner,
    /// 2026-12-07): Ollama answers 500 when a model runs out of memory.
    /// Fixed words, nothing of the server's body; `None` for every other
    /// Account, status and error.
    pub fn memory_words(&self, account: &str) -> Option<&'static str> {
        let oom = matches!(self, ProviderError::Http { status: 500, .. })
            && account == crate::net::LOCAL_OLLAMA;
        oom.then_some("the model may not fit in this computer's memory; try a smaller model")
    }

    /// The stream error of an `error` line in Ollama's NDJSON stream, in
    /// Ollama's words. `words` are already made safe where they entered
    /// (am-providers' `ollama_error`: one line, redacted, cut); only the
    /// Ollama adapter makes it, and [`ProviderError::ollama_words`] reads it.
    pub fn ollama_said(words: &str) -> ProviderError {
        ProviderError::Protocol(format!("{OLLAMA_SAID}{words}"))
    }

    /// What Ollama's stream said, as a person reads it (owner, 2026-12-08;
    /// DR-131 narrowed for this one case): only for a `local-ollama` stream
    /// error made by [`ProviderError::ollama_said`]; `None` for every other
    /// Account and error, and when no words are left. The text is untrusted
    /// and only shown to a person. It was redacted where it entered; here it
    /// is made one line again ([`crate::text::shown_line`]) and cut to
    /// [`OLLAMA_WORDS_MAX`] characters, so no other maker can widen it.
    pub fn ollama_words(&self, account: &str) -> Option<String> {
        let ProviderError::Protocol(words) = self else {
            return None;
        };
        if account != crate::net::LOCAL_OLLAMA {
            return None;
        }
        let said = words.strip_prefix(OLLAMA_SAID)?;
        let line = crate::text::cut_chars(&crate::text::shown_line(said), OLLAMA_WORDS_MAX);
        (!line.is_empty()).then_some(line)
    }

    /// The worded refusal for a file the model cannot read (AD-30).
    pub fn unsupported(file_name: &str, media_type: &str, model: &str) -> ProviderError {
        ProviderError::Unsupported {
            media_type: media_type.to_string(),
            model: model.to_string(),
            message: format!(
                "The model {} cannot read {file_name} ({media_type}). Choose a model that reads this file type, or route the file to another seat. Nothing was sent.",
                shown_model(model)
            ),
        }
    }

    /// The worded refusal for a file over one of the model's size limits
    /// (story 2.9): `bytes` is the file's size, `encoded` its base64 size as
    /// the provider counts it (DR-287), `limit` the provider's limit.
    pub fn too_large(
        file_name: &str,
        media_type: &str,
        model: &str,
        bytes: u64,
        encoded: u64,
        limit: u64,
    ) -> ProviderError {
        ProviderError::Unsupported {
            media_type: media_type.to_string(),
            model: model.to_string(),
            message: format!(
                "{file_name} ({media_type}) is {bytes} bytes, {encoded} bytes once base64-encoded for sending, over the limit of {limit} bytes that {} takes. Send a smaller file. Nothing was sent.",
                shown_model(model)
            ),
        }
    }
}

/// Where an adapter hands the raw response bytes of an odd reply (story
/// 3.26, DR-234). The adapter does not know the run or step; the caller that
/// installs the sink resolves them (an empty id means unknown). The bytes
/// are `UntrustedData`: a sink only stores them and nothing reads them back.
pub trait RawStreamSink: Send + Sync {
    fn odd(&self, account: &str, run_id: &str, step_id: &str, bytes: &[u8]);
    /// Story 3.13: the one project (its id text) this sink was made for, if
    /// any; a run hands its adapters only a sink made for its own project
    /// (or the smoke project's). `None` by default.
    fn project(&self) -> Option<String> {
        None
    }
}

pub trait LlmProvider: Send + Sync {
    /// The Account id this adapter serves (e.g. `local-lmstudio`).
    fn account_id(&self) -> String;
    /// File-input flags for a model on this Account.
    fn capabilities(&self, model: &str) -> ModelCapabilities;
    /// Refuse, before any request, every file part the model cannot read natively.
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError>;
    /// Stream one model call. Events go to `sink` as they arrive (partial usage
    /// included); on cancel the stream is aborted and the outcome has
    /// `StopReason::Cancelled`, with `usage` set only if the provider had
    /// reported its final usage, so a cut-off call settles at its reservation.
    /// Implementations call `check_file_parts` first.
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>>;
    /// Whether the provider itself reports `model` as running off this Mac
    /// (DR-359 (4): Ollama's `/api/show` names a remote host or model, or
    /// could not be read). Consulted beside the name rule before a step's
    /// drop-folder records reach a model. Required, so every adapter and
    /// wrapper decides (PR 211 review round 1): a cloud adapter says `true`,
    /// a wrapper passes the question to what it wraps.
    fn reports_off_this_mac(&self, model: &str) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a `local-ollama` error made by `ollama_said`, and not one with
    /// no words once cleaned.
    #[test]
    fn ollama_words_only_for_its_own_error() {
        let said = ProviderError::ollama_said("bad \u{200B}call");
        assert_eq!(
            said.ollama_words(crate::net::LOCAL_OLLAMA).as_deref(),
            Some("bad call")
        );
        assert_eq!(said.ollama_words("local-lmstudio"), None);
        let plain = ProviderError::Protocol("bad call".into());
        assert_eq!(plain.ollama_words(crate::net::LOCAL_OLLAMA), None);
        let blank = ProviderError::ollama_said("\u{1b}[0m \n\u{202E}");
        assert_eq!(blank.ollama_words(crate::net::LOCAL_OLLAMA), None);
        let long = ProviderError::ollama_said(&"é".repeat(OLLAMA_WORDS_MAX + 5));
        let shown = long.ollama_words(crate::net::LOCAL_OLLAMA).unwrap();
        assert_eq!(shown.chars().count(), OLLAMA_WORDS_MAX + 1);
        assert!(shown.ends_with('…'));
    }
}
