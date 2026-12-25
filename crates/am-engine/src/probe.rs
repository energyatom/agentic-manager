//! The capability probe behind `agentic accounts probe` (story 2.7; R4,
//! AD-31; EXPERIENCE.md "Test this model"): two calls. Call 1 offers one
//! tool, [`TOOL_NAME`] with [`TOOL_SCHEMA`], and passes when a tool call of
//! that name carries arguments that match the schema. Call 2 offers no
//! tool and passes when the reply matches [`OUTPUT_SCHEMA`]. Only structure
//! is judged, never the arithmetic. Both calls are always made, so a
//! partial pass names the part that failed.
//!
//! The prompts are the caller's ([`ProbePrompts`]): am-engine authors no
//! `Instruction` (AD-10).
//!
//! A part's failure words are the app's own or [`schema::words`] findings:
//! never the model's text, the name of a wrong tool, the arguments' values
//! or a server's body. An HTTP 4xx is the server refusing the call, a
//! failed part; any other provider error means nothing was judged, so the
//! probe is `Err` and nothing is to be stored.
//!
//! Story 2.9 adds [`file_probe`]: one call per claimed file chip, carrying
//! the app's own synthetic fixture as an untrusted file part, passing only
//! when the reply names the fixture's known word. A fixture the adapter
//! refuses fails in the adapter's own `Unsupported` words, with no call.

use std::sync::Arc;

use am_domain::local::ContextWindows;
use am_domain::{
    ChatOutcome, ChatRequest, CheckedWindow, EventSink, Instruction, LlmProvider, Message,
    ProviderError, Role, StopReason, StreamEvent, ToolSpec, UntrustedData,
};
use tokio_util::sync::CancellationToken;

use crate::TokenSignal;
use crate::schema;

/// The one tool call 1 offers.
pub const TOOL_NAME: &str = "report_total";

/// The tool's input schema.
pub const TOOL_SCHEMA: &str = r#"{"type":"object","properties":{"total":{"type":"integer"}},"required":["total"],"additionalProperties":false}"#;

/// The schema call 2's reply must match.
pub const OUTPUT_SCHEMA: &str = r#"{"type":"object","properties":{"colour":{"type":"string"},"count":{"type":"integer"}},"required":["colour","count"],"additionalProperties":false}"#;

/// The caller's fixed prompts, one per call, and the window each request
/// starts with: the caller's request builder says none was checked
/// (`CheckedWindow::no_window_checked`, named only where requests are built;
/// xtask seam-guard), and with `windows` am-engine's check sets it.
#[derive(Debug, Clone)]
pub struct ProbePrompts {
    pub tool_call: Instruction,
    pub schema_output: Instruction,
    pub unchecked: am_domain::CheckedWindow,
}

/// One part of the probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Passed,
    /// Why, in the app's words.
    Failed(String),
}

/// Both parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    pub tool_call: Part,
    pub schema_output: Part,
    /// The window check's warnings (a capped window, a lowered reply
    /// budget), in the order the calls were checked, for the caller to say.
    pub warnings: Vec<String>,
}

impl ProbeOutcome {
    /// Both parts passed.
    pub fn passed(&self) -> bool {
        self.tool_call == Part::Passed && self.schema_output == Part::Passed
    }
}

/// Nothing was judged: the provider error, and the window check's warnings
/// of the calls checked before it, for the caller to say still.
#[derive(Debug)]
pub struct NotJudged {
    pub error: ProviderError,
    pub warnings: Vec<String>,
}

struct NullSink;
impl EventSink for NullSink {
    fn on_event(&self, _event: StreamEvent) {}
}

/// The probe's two calls, in order: the tool call, then the schema output.
fn requests(model: &str, limit: u32, prompts: &ProbePrompts) -> [ChatRequest; 2] {
    let tool = ToolSpec {
        name: TOOL_NAME.to_string(),
        description: "Reports the total.".to_string(),
        input_schema_json: TOOL_SCHEMA.to_string(),
    };
    [
        request(model, limit, prompts, &prompts.tool_call, vec![tool]),
        request(model, limit, prompts, &prompts.schema_output, Vec::new()),
    ]
}

/// The counted input tokens of each of the two calls, as their reservations
/// count them (story 5.4: what a test costs at most, shown before it).
pub fn counted_input_tokens(model: &str, limit: u32, prompts: &ProbePrompts) -> [u64; 2] {
    requests(model, limit, prompts).map(|r| crate::count::prompt_tokens(&r))
}

/// Runs the two calls to `model`, each with the reply budget `limit`. With
/// `windows`, each request is checked against the window read now first
/// ([`crate::window::checked_request`]); a refused window is
/// `Err` with `ProviderError::Egress(words)` and nothing is sent. An `Err`
/// keeps the warnings of the calls checked before it.
pub async fn probe(
    provider: &dyn LlmProvider,
    model: &str,
    limit: u32,
    prompts: &ProbePrompts,
    windows: Option<&dyn ContextWindows>,
) -> Result<ProbeOutcome, NotJudged> {
    let [first, second] = requests(model, limit, prompts);
    let mut warnings = Vec::new();
    let not_judged = |error, warnings: &mut Vec<String>| NotJudged {
        error,
        warnings: std::mem::take(warnings),
    };
    let tool_call = match send(provider, first, windows, &mut warnings)
        .await
        .map_err(|e| not_judged(e, &mut warnings))?
    {
        (Ok(reply), sent) => judge_tool_call(&reply, sent),
        (Err(status), _) => {
            Part::Failed(format!("the server refused the tool call (HTTP {status})"))
        }
    };
    let schema_output = match send(provider, second, windows, &mut warnings)
        .await
        .map_err(|e| not_judged(e, &mut warnings))?
    {
        (Ok(reply), sent) => judge_schema_output(&reply, sent),
        (Err(status), _) => Part::Failed(format!(
            "the server refused the schema output (HTTP {status})"
        )),
    };
    Ok(ProbeOutcome {
        tool_call,
        schema_output,
        warnings,
    })
}

/// One file probe (story 2.9): one call to `model` with the reply budget
/// `limit`, its user message `prompt` then `file` (the app's own fixture,
/// untrusted), no tool. The adapter's `check_file_parts` runs first: a
/// refusal is a failed part in its own words, and nothing is sent. An HTTP
/// 4xx (but 408 and 429) is the server refusing the file; any other error
/// is `Err` (nothing judged). Passes when the reply names `word`, ignoring
/// ASCII case; the reply's text is never kept.
#[allow(clippy::too_many_arguments)]
pub async fn file_probe(
    provider: &dyn LlmProvider,
    model: &str,
    limit: u32,
    prompt: &Instruction,
    file: UntrustedData,
    word: &str,
    unchecked: CheckedWindow,
    windows: Option<&dyn ContextWindows>,
) -> Result<Part, ProviderError> {
    let request = ChatRequest {
        model: model.to_string(),
        system: Vec::new(),
        messages: vec![Message {
            role: Role::User,
            parts: vec![
                am_domain::Part::Instruction(prompt.clone()),
                am_domain::Part::Untrusted(file),
            ],
        }],
        tools: Vec::new(),
        max_output_tokens: limit,
        context_window: unchecked,
    };
    match provider.check_file_parts(&request) {
        Ok(()) => {}
        Err(ProviderError::Unsupported { message, .. }) => return Ok(Part::Failed(message)),
        Err(e) => return Err(e),
    }
    let mut warnings = Vec::new();
    Ok(
        match send(provider, request, windows, &mut warnings).await? {
            (Ok(reply), sent) => judge_file(&reply, sent, word),
            (Err(status), _) => {
                Part::Failed(format!("the server refused the file (HTTP {status})"))
            }
        },
    )
}

fn judge_file(reply: &ChatOutcome, limit: u32, word: &str) -> Part {
    if let Some(words) = thinking_words(reply, limit) {
        return Part::Failed(words);
    }
    if reply
        .text
        .to_ascii_lowercase()
        .contains(&word.to_ascii_lowercase())
    {
        Part::Passed
    } else {
        Part::Failed("the reply did not name the word in the file".to_string())
    }
}

fn request(
    model: &str,
    limit: u32,
    prompts: &ProbePrompts,
    prompt: &Instruction,
    tools: Vec<ToolSpec>,
) -> ChatRequest {
    ChatRequest {
        model: model.to_string(),
        system: Vec::new(),
        messages: vec![Message {
            role: Role::User,
            parts: vec![am_domain::Part::Instruction(prompt.clone())],
        }],
        tools,
        max_output_tokens: limit,
        context_window: prompts.unchecked,
    }
}

/// One call: the reply, or the HTTP 4xx status the server refused it
/// with, and the reply budget of the request actually sent (the window
/// check may lower it). A 408 or 429 is no judgement of the model (a
/// timeout, a rate limit), so it is `Err` like a network error.
async fn send(
    provider: &dyn LlmProvider,
    request: ChatRequest,
    windows: Option<&dyn ContextWindows>,
    warnings: &mut Vec<String>,
) -> Result<(Result<ChatOutcome, u16>, u32), ProviderError> {
    let request = match windows {
        Some(windows) => {
            let (request, warning) =
                crate::window::checked_request(windows, &provider.account_id(), request)
                    .await
                    .map_err(ProviderError::Egress)?;
            warnings.extend(warning);
            request
        }
        None => request,
    };
    let sent = request.max_output_tokens;
    let cancel = TokenSignal::signal(CancellationToken::new());
    match provider.stream(request, cancel, Arc::new(NullSink)).await {
        Ok(reply) => Ok((Ok(reply), sent)),
        Err(ProviderError::Http { status, .. })
            if (400..500).contains(&status) && status != 408 && status != 429 =>
        {
            Ok((Err(status), sent))
        }
        Err(e) => Err(e),
    }
}

/// A reply with no answer because the model spent it thinking, in words
/// with no thinking text.
fn thinking_words(reply: &ChatOutcome, limit: u32) -> Option<String> {
    let no_answer = reply.text.trim().is_empty() && reply.tool_calls.is_empty();
    if !no_answer || reply.reasoning_chars == 0 {
        return None;
    }
    Some(if reply.stop == StopReason::MaxTokens {
        format!(
            "the model used its whole output limit of {limit} tokens thinking, so no answer arrived"
        )
    } else {
        "the model was thinking and gave no answer".to_string()
    })
}

fn judge_tool_call(reply: &ChatOutcome, limit: u32) -> Part {
    if let Some(words) = thinking_words(reply, limit) {
        return Part::Failed(words);
    }
    if reply.tool_calls.is_empty() {
        return Part::Failed(if reply.text.trim().is_empty() {
            "the model gave no answer".to_string()
        } else {
            "the model answered in prose".to_string()
        });
    }
    let Some(call) = reply.tool_calls.iter().find(|c| c.name == TOOL_NAME) else {
        return Part::Failed(format!("the model called another tool than {TOOL_NAME}"));
    };
    if serde_json::from_str::<serde_json::Value>(call.arguments_json.trim()).is_err() {
        return Part::Failed(format!("the arguments of {TOOL_NAME} are not JSON"));
    }
    // Arguments are a provider's structured field, not reply text: strict,
    // never through the structured-output reader (story 4.24).
    let checked = probe_schema(TOOL_SCHEMA).and_then(|compiled| {
        schema::check_arguments(&compiled, &call.arguments_json)
            .map_err(|findings| schema::words(&findings))
    });
    match checked {
        Ok(()) => Part::Passed,
        Err(words) => Part::Failed(format!(
            "the arguments of {TOOL_NAME} do not match its schema: {words}"
        )),
    }
}

fn judge_schema_output(reply: &ChatOutcome, limit: u32) -> Part {
    if let Some(words) = thinking_words(reply, limit) {
        return Part::Failed(words);
    }
    // Story 4.24 (AD-36 amended 2026-12-07, AD-31): the reply goes through
    // the one structured-output reader, inside `schema::check`.
    let checked = probe_schema(OUTPUT_SCHEMA).and_then(|compiled| {
        schema::check(&compiled, &reply.text).map_err(|findings| schema::words(&findings))
    });
    match checked {
        Ok(_) => Part::Passed,
        Err(words) => Part::Failed(format!("the reply does not match the schema: {words}")),
    }
}

/// The probe's own fixed schema `schema_json` (a constant, not reply
/// text), compiled, or why it cannot be used.
fn probe_schema(schema_json: &str) -> Result<schema::Compiled, String> {
    let value: serde_json::Value = serde_json::from_str(schema_json)
        .map_err(|_| "the probe's schema is not JSON".to_string())?;
    schema::compile("probe", &value).map_err(|e| e.to_string())
}
