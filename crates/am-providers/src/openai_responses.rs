//! OpenAI's Responses API (`{base_url}/responses`, streaming SSE) for file
//! parts on an `openai` Account (story 2.9, AD-31: "the OpenAI cloud adapter
//! uses the Responses API for file parts"). [`crate::OpenAiCompatProvider`]
//! sends a request here only when it carries a non-text file part and the
//! Account is `openai`; every other call keeps Chat Completions.
//!
//! The body: `model`, `instructions` (the system joined), `input` (user
//! content as `input_text`, `input_file {filename, file_data}`,
//! `input_image {image_url, detail}` or `input_audio`; assistant text as
//! `output_text`; tool calls as `function_call`, results as
//! `function_call_output`), `tools`, `max_output_tokens`, `stream: true`
//! and `store: false` (nothing kept at OpenAI beyond the call). A file is
//! sent as it is, base64 in a data URL: never converted (AD-30).
//!
//! The stream: `response.output_text.delta` is text; reasoning deltas are
//! `ReasoningDelta` only; a `function_call` item that is done is one tool
//! call (its `call_id` the id); a refusal delta ends as `Refusal`, never as
//! text; `response.completed` / `response.incomplete` carry the usage (both
//! counts or none, AD-9) and the stop; `response.failed` and `error` are
//! `Protocol` in redacted words.

use std::sync::{Arc, Mutex};

use am_domain::{
    CancelSignal, ChatOutcome, ChatRequest, EgressClient, EventSink, FenceMarker, FileKind,
    HttpRequest, Part, ProviderError, Role, StopReason, StreamEvent, ToolCall, UntrustedContent,
    Usage,
};
use base64::Engine as _;
use serde_json::{Value, json};

use crate::common::{
    drive_sse, file_label, render_engine_result, render_trusted, render_untrusted_data,
    send_cancellable, stream_error_words,
};

/// Image types the Responses API reads.
const IMAGE_TYPES: [&str; 4] = ["image/jpeg", "image/png", "image/gif", "image/webp"];

/// The audio format of a media type the Responses API reads, if any.
fn audio_format(media_type: &str) -> Option<&'static str> {
    match media_type {
        "audio/wav" | "audio/x-wav" | "audio/wave" => Some("wav"),
        "audio/mpeg" | "audio/mp3" => Some("mp3"),
        _ => None,
    }
}

/// Whether the Responses API takes `media_type` (of `kind`) natively.
pub(crate) fn native(kind: FileKind, media_type: &str) -> bool {
    match kind {
        FileKind::Pdf | FileKind::Office => true,
        FileKind::Image => IMAGE_TYPES.contains(&media_type),
        FileKind::Audio => audio_format(media_type).is_some(),
        FileKind::Text | FileKind::Other => false,
    }
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn wrong_role() -> ProviderError {
    ProviderError::Protocol("a part was placed in the wrong role".into())
}

/// The Responses request body for `req`.
pub fn request_body(req: &ChatRequest) -> Result<Value, ProviderError> {
    // Story 4.44: one fresh marker for every fence of this request.
    let marker = FenceMarker::fresh();
    let mut input = Vec::new();
    for m in &req.messages {
        match m.role {
            Role::User => {
                let mut content = Vec::new();
                let mut outputs = Vec::new();
                for p in &m.parts {
                    match p {
                        Part::Instruction(i) => {
                            content.push(json!({"type": "input_text", "text": i.text()}))
                        }
                        Part::Trusted(t) => {
                            content.push(json!({"type": "input_text", "text": render_trusted(t)}))
                        }
                        Part::Untrusted(d) => match d.content() {
                            UntrustedContent::Text(t) => content.push(json!({
                                "type": "input_text",
                                "text": render_untrusted_data(&marker, d, t),
                            })),
                            UntrustedContent::File(f) => {
                                let refuse = || {
                                    ProviderError::unsupported(&f.name, &f.media_type, &req.model)
                                };
                                content.push(
                                    json!({"type": "input_text", "text": file_label(&marker, d.label(), f)}),
                                );
                                let data_url =
                                    || format!("data:{};base64,{}", f.media_type, b64(&f.bytes));
                                match f.kind() {
                                    FileKind::Pdf | FileKind::Office => content.push(json!({
                                        "type": "input_file",
                                        "filename": f.name,
                                        "file_data": data_url(),
                                    })),
                                    FileKind::Image
                                        if IMAGE_TYPES.contains(&f.media_type.as_str()) =>
                                    {
                                        content.push(json!({
                                            "type": "input_image",
                                            "image_url": data_url(),
                                            "detail": "auto",
                                        }))
                                    }
                                    FileKind::Audio => {
                                        let format =
                                            audio_format(&f.media_type).ok_or_else(refuse)?;
                                        content.push(json!({
                                            "type": "input_audio",
                                            "input_audio": {"data": b64(&f.bytes), "format": format},
                                        }))
                                    }
                                    FileKind::Text => {
                                        let text = String::from_utf8(f.bytes.clone())
                                            .map_err(|_| refuse())?;
                                        content.push(json!({
                                            "type": "input_text",
                                            "text": render_untrusted_data(&marker, d, &text),
                                        }))
                                    }
                                    FileKind::Image | FileKind::Other => return Err(refuse()),
                                }
                            }
                        },
                        Part::ToolResult {
                            call_id,
                            content: d,
                        } => {
                            let text = match d.content() {
                                UntrustedContent::Text(t) => render_untrusted_data(&marker, d, t),
                                UntrustedContent::File(f) => {
                                    return Err(ProviderError::unsupported(
                                        &f.name,
                                        &f.media_type,
                                        &req.model,
                                    ));
                                }
                            };
                            outputs.push(json!({
                                "type": "function_call_output",
                                "call_id": call_id,
                                "output": text,
                            }));
                        }
                        Part::EngineResult { call_id, result } => outputs.push(json!({
                            "type": "function_call_output",
                            "call_id": call_id,
                            "output": render_engine_result(result),
                        })),
                        // Every variant by name (AD-10).
                        Part::AssistantText(_) | Part::ToolCall(_) => return Err(wrong_role()),
                    }
                }
                input.extend(outputs);
                if !content.is_empty() {
                    input.push(json!({"role": "user", "content": content}));
                }
            }
            Role::Assistant => {
                let mut text = String::new();
                let mut calls = Vec::new();
                for p in &m.parts {
                    match p {
                        Part::AssistantText(t) => text.push_str(t),
                        Part::ToolCall(c) => calls.push(json!({
                            "type": "function_call",
                            "call_id": c.id,
                            "name": c.name,
                            "arguments": c.arguments_json,
                        })),
                        // Every variant by name (AD-10).
                        Part::Instruction(_)
                        | Part::Trusted(_)
                        | Part::Untrusted(_)
                        | Part::ToolResult { .. }
                        | Part::EngineResult { .. } => return Err(wrong_role()),
                    }
                }
                if !text.is_empty() {
                    input.push(json!({
                        "role": "assistant",
                        "content": [{"type": "output_text", "text": text}],
                    }));
                }
                input.extend(calls);
            }
        }
    }
    let mut body = json!({
        "model": req.model,
        "input": input,
        "max_output_tokens": req.max_output_tokens,
        "stream": true,
        "store": false,
    });
    if !req.system.is_empty() {
        let text = req
            .system
            .iter()
            .map(|i| i.text())
            .collect::<Vec<_>>()
            .join("\n\n");
        body["instructions"] = json!(text);
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                let schema: Value = serde_json::from_str(&t.input_schema_json)
                    .unwrap_or_else(|_| json!({"type": "object"}));
                json!({"type": "function", "name": t.name, "description": t.description, "parameters": schema, "strict": false})
            })
            .collect();
        body["tools"] = json!(tools);
    }
    Ok(body)
}

#[derive(Default)]
struct StreamState {
    text: String,
    calls: Vec<ToolCall>,
    usage: Option<Usage>,
    reasoning_chars: u64,
    refused: bool,
    /// `completed`, or the `incomplete_details.reason` of an incomplete
    /// response.
    end: Option<String>,
}

fn on_data(
    st: &mut StreamState,
    sink: &Arc<dyn EventSink>,
    data: &str,
) -> Result<bool, ProviderError> {
    let v: Value = match serde_json::from_str(data) {
        Ok(v) => v,
        Err(_) => return Ok(false),
    };
    match v["type"].as_str().unwrap_or("") {
        "response.output_text.delta" => {
            if let Some(t) = v["delta"].as_str().filter(|t| !t.is_empty()) {
                st.text.push_str(t);
                sink.on_event(StreamEvent::TextDelta(t.to_string()));
            }
        }
        "response.reasoning_text.delta" | "response.reasoning_summary_text.delta" => {
            if let Some(r) = v["delta"].as_str().filter(|r| !r.is_empty()) {
                st.reasoning_chars += r.chars().count() as u64;
                sink.on_event(StreamEvent::ReasoningDelta(r.to_string()));
            }
        }
        "response.refusal.delta" => st.refused = true,
        "response.output_item.done" => {
            let item = &v["item"];
            if item["type"].as_str() == Some("function_call") {
                let arguments = item["arguments"].as_str().unwrap_or("");
                st.calls.push(ToolCall {
                    id: item["call_id"].as_str().unwrap_or("").to_string(),
                    name: item["name"].as_str().unwrap_or("").to_string(),
                    arguments_json: if arguments.trim().is_empty() {
                        "{}".into()
                    } else {
                        arguments.to_string()
                    },
                });
            }
        }
        kind @ ("response.completed" | "response.incomplete") => {
            let response = &v["response"];
            // Story 3.7, M1 (AD-9): usage only when both counts are valid.
            let u = &response["usage"];
            st.usage = match (
                u.get("input_tokens").and_then(Value::as_u64),
                u.get("output_tokens").and_then(Value::as_u64),
            ) {
                (Some(input_tokens), Some(output_tokens)) => Some(Usage {
                    input_tokens,
                    output_tokens,
                }),
                _ => None,
            };
            if let Some(usage) = st.usage {
                sink.on_event(StreamEvent::Usage(usage));
            }
            st.end = Some(if kind == "response.completed" {
                "completed".to_string()
            } else {
                response["incomplete_details"]["reason"]
                    .as_str()
                    .unwrap_or("incomplete")
                    .to_string()
            });
            return Ok(true);
        }
        // A provider's error words are redacted where they enter (story
        // 2.5, owner Q2(a)).
        "response.failed" => {
            return Err(ProviderError::Protocol(stream_error_words(
                v["response"]["error"]["message"].as_str(),
            )));
        }
        "error" => {
            return Err(ProviderError::Protocol(stream_error_words(
                v["message"].as_str(),
            )));
        }
        _ => {}
    }
    Ok(false)
}

fn finish(st: StreamState, sink: &Arc<dyn EventSink>, cancelled: bool) -> ChatOutcome {
    // A cancelled stream gives no tool call: the server had not finished.
    let tool_calls = if cancelled { Vec::new() } else { st.calls };
    for c in &tool_calls {
        sink.on_event(StreamEvent::ToolCall(c.clone()));
    }
    let stop = if cancelled {
        StopReason::Cancelled
    } else {
        match st.end.as_deref() {
            Some("max_output_tokens") => StopReason::MaxTokens,
            Some("content_filter") => StopReason::Refusal,
            _ if st.refused => StopReason::Refusal,
            _ if !tool_calls.is_empty() => StopReason::ToolUse,
            Some("completed") => StopReason::EndTurn,
            _ => StopReason::Other,
        }
    };
    ChatOutcome {
        text: st.text,
        tool_calls,
        usage: st.usage,
        stop,
        reasoning_chars: st.reasoning_chars,
    }
}

/// Send `request` (a Responses body already built) and read its stream.
pub(crate) async fn send(
    egress: Arc<dyn EgressClient>,
    request: HttpRequest,
    cancel: Arc<dyn CancelSignal>,
    sink: Arc<dyn EventSink>,
) -> Result<ChatOutcome, ProviderError> {
    let Some(resp) = send_cancellable(&egress, request, &cancel).await? else {
        return Ok(finish(StreamState::default(), &sink, true));
    };
    let state = Arc::new(Mutex::new(StreamState::default()));
    let st2 = state.clone();
    let sink2 = sink.clone();
    let cancelled = drive_sse(resp, &cancel, move |ev| {
        let mut st = st2
            .lock()
            .map_err(|_| ProviderError::Protocol("lock".into()))?;
        on_data(&mut st, &sink2, &ev.data)
    })
    .await?;
    let st = std::mem::take(
        &mut *state
            .lock()
            .map_err(|_| ProviderError::Protocol("lock".into()))?,
    );
    Ok(finish(st, &sink, cancelled))
}
