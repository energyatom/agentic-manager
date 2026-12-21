//! Ollama's native chat adapter (epic 4 story 20; AD-31 as amended
//! 2026-12-04; DR-244): the reserved `local-ollama` Account's calls,
//! `POST http://127.0.0.1:11434/api/chat`, streaming NDJSON (one JSON object
//! a line, the last with `"done":true`).
//!
//! - **The window.** `options.num_ctx` is the request's
//!   `context_window`, the window am-engine checked the prompt against,
//!   copied as it is. A request with no window is refused before anything
//!   is sent (review round 2; owner, 2026-12-04: "a local-ollama call with
//!   no num_ctx is refused rather than sent"). `options.num_predict` is the
//!   reply budget.
//! - **Only the reserved endpoint**, through `EgressClient`, as
//!   `Caller::Account` with no credential (as story 2.4's local calls).
//! - **The reply** reads like the compatible adapter's: `message.content`
//!   is the answer; `message.thinking` is reasoning, kept apart (only its
//!   length is kept); a leaked `</think>` in the content after thinking is
//!   split as [`crate::openai_compat`] splits it; each `message.tool_calls`
//!   entry is one whole call, its `arguments` a JSON object given as JSON
//!   text; `prompt_eval_count` and `eval_count` are the usage, both or
//!   none; `done_reason` `length` is `MaxTokens`, and a reply with a tool
//!   call is `ToolUse` (Ollama says `stop`). An odd reply's raw bytes go to
//!   the raw-stream sink when one is installed (story 3.26).
//! - **File parts** (AD-31): images only, and only for a model whose file
//!   facts (story 2.9; else `with_vision`) say it reads images, as
//!   base64 in the message's `images`; everything else is refused before
//!   any byte is sent.
//!
//! Ollama's native types stay in this module: nothing here is in am-domain
//! or a port signature.

use std::collections::BTreeMap;
use std::sync::Arc;

use am_domain::{
    BoxFuture, Caller, CancelSignal, ChatOutcome, ChatRequest, EgressClient, EventSink,
    FenceMarker, FileInputs, FileKind, HttpRequest, HttpResponse, LlmProvider, ModelCapabilities,
    Part, ProviderError, RawStreamSink, Role, StopReason, StreamEvent, ToolCall, UntrustedContent,
    Usage, check_files,
};
use base64::Engine as _;
use serde_json::{Value, json};

use crate::common::{
    egress_error, file_label, ollama_error, render_engine_result, render_trusted,
    render_untrusted_data, send_cancellable,
};
use crate::local::{OLLAMA_CHAT, OllamaPlace};
use crate::openai_compat::{IMAGE_TYPES, RAW_STREAM_CAP, is_odd, saw_tag, split_thinking};

pub struct OllamaNativeProvider {
    egress: Arc<dyn EgressClient>,
    account_id: String,
    /// `http://127.0.0.1:11434`, am-domain's endpoint for the Account.
    base_url: String,
    vision: bool,
    /// The seat a run's requests serve (AD-12); `None` for `accounts test`.
    seat: Option<String>,
    /// Story 3.26: where the raw bytes of an odd reply go.
    raw_stream: Option<Arc<dyn RawStreamSink>>,
    /// Story 2.9: the merged per-model file facts; a model not listed keeps
    /// the default (`with_vision`, else text only).
    file_inputs: BTreeMap<String, FileInputs>,
    /// DR-359 (4): the model whose place was read, and what Ollama's
    /// `/api/show` said; `None` until one is set (nothing reported).
    place: Option<(String, OllamaPlace)>,
}

impl OllamaNativeProvider {
    /// The reserved `local-ollama` Account, at the endpoint am-domain
    /// defines for it.
    pub fn local(egress: Arc<dyn EgressClient>) -> Self {
        let id = am_domain::net::LOCAL_OLLAMA;
        OllamaNativeProvider {
            egress,
            account_id: id.to_string(),
            base_url: am_domain::net::reserved_local_account(id)
                .map(|e| e.to_string())
                .unwrap_or_default(),
            vision: false,
            seat: None,
            raw_stream: None,
            file_inputs: BTreeMap::new(),
            place: None,
        }
    }

    /// Story 4.43 (DR-274; AD-48): the listed Ollama Account `account_id`,
    /// at its own base URL (`http://127.0.0.1:<port>`, as `agentic accounts
    /// add` accepted it). Its requests go as that Account, so am-net pins
    /// them to its endpoint; they carry no credential. No place is set, so
    /// this adapter itself reports no model off this Mac: the off-this-Mac
    /// report for a listed Account comes from the run's wrapper (am-app's
    /// `Unchecked`), which reports every model off this Mac.
    pub fn listed(egress: Arc<dyn EgressClient>, account_id: &str, base_url: &str) -> Self {
        OllamaNativeProvider {
            account_id: account_id.to_string(),
            base_url: base_url.trim_end_matches('/').to_string(),
            ..OllamaNativeProvider::local(egress)
        }
    }

    /// Keep where Ollama reports `model` runs ([`crate::local::ollama_place`],
    /// DR-359 (4)). Once set, every other model is reported off this Mac.
    pub fn with_place(mut self, model: &str, place: OllamaPlace) -> Self {
        self.place = Some((model.to_string(), place));
        self
    }

    /// Hand the adapter each model's file facts (story 2.9).
    pub fn with_file_inputs(mut self, file_inputs: BTreeMap<String, FileInputs>) -> Self {
        self.file_inputs = file_inputs;
        self
    }

    /// A model's file facts: the map's entry, else images only under
    /// `with_vision`, else text only.
    fn file_inputs_of(&self, model: &str) -> FileInputs {
        self.file_inputs.get(model).copied().unwrap_or(FileInputs {
            reads: ModelCapabilities {
                reads_images: self.vision,
                ..ModelCapabilities::default()
            },
            ..FileInputs::default()
        })
    }

    /// Name the seat every request serves: `Caller::Account { seat }`.
    pub fn with_seat(mut self, seat: &str) -> Self {
        self.seat = Some(seat.to_string());
        self
    }

    /// Mark the model as vision-capable (its `reads_images` flag).
    pub fn with_vision(mut self, vision: bool) -> Self {
        self.vision = vision;
        self
    }

    /// Hand `sink` the response bytes of every odd reply.
    pub fn with_raw_stream(mut self, sink: Arc<dyn RawStreamSink>) -> Self {
        self.raw_stream = Some(sink);
        self
    }

    pub fn request_body(&self, req: &ChatRequest) -> Result<Value, ProviderError> {
        // Story 4.44: one fresh marker for every fence of this request.
        let marker = FenceMarker::fresh();
        let mut messages = Vec::new();
        if !req.system.is_empty() {
            let text = req
                .system
                .iter()
                .map(|i| i.text())
                .collect::<Vec<_>>()
                .join("\n\n");
            messages.push(json!({"role": "system", "content": text}));
        }
        // A tool result names its tool (Ollama's `tool_name`), found by the
        // id of the assistant's call.
        let tool_name = |call_id: &str| {
            req.messages
                .iter()
                .flat_map(|m| &m.parts)
                .find_map(|p| match p {
                    Part::ToolCall(c) if c.id == call_id => Some(c.name.clone()),
                    _ => None,
                })
        };
        let tool_msg = |call_id: &str, content: String| {
            let mut msg = json!({"role": "tool", "content": content});
            if let Some(name) = tool_name(call_id) {
                msg["tool_name"] = json!(name);
            }
            msg
        };
        for m in &req.messages {
            match m.role {
                Role::User => {
                    let mut texts = Vec::new();
                    let mut images = Vec::new();
                    let mut tool_msgs = Vec::new();
                    for p in &m.parts {
                        match p {
                            Part::Instruction(i) => texts.push(i.text().to_string()),
                            Part::Trusted(t) => texts.push(render_trusted(t)),
                            Part::Untrusted(d) => match d.content() {
                                UntrustedContent::Text(t) => {
                                    texts.push(render_untrusted_data(&marker, d, t))
                                }
                                UntrustedContent::File(f) => {
                                    texts.push(file_label(&marker, d.label(), f));
                                    match f.kind() {
                                        FileKind::Image
                                            if self.capabilities(&req.model).reads_images
                                                && IMAGE_TYPES.contains(&f.media_type.as_str()) =>
                                        {
                                            images.push(json!(
                                                base64::engine::general_purpose::STANDARD
                                                    .encode(&f.bytes)
                                            ));
                                        }
                                        FileKind::Text => {
                                            let text = String::from_utf8(f.bytes.clone()).map_err(
                                                |_| {
                                                    ProviderError::unsupported(
                                                        &f.name,
                                                        &f.media_type,
                                                        &req.model,
                                                    )
                                                },
                                            )?;
                                            texts.push(render_untrusted_data(&marker, d, &text));
                                        }
                                        _ => {
                                            return Err(ProviderError::unsupported(
                                                &f.name,
                                                &f.media_type,
                                                &req.model,
                                            ));
                                        }
                                    }
                                }
                            },
                            Part::ToolResult {
                                call_id,
                                content: d,
                            } => {
                                let text = match d.content() {
                                    UntrustedContent::Text(t) => {
                                        render_untrusted_data(&marker, d, t)
                                    }
                                    UntrustedContent::File(f) => {
                                        return Err(ProviderError::unsupported(
                                            &f.name,
                                            &f.media_type,
                                            &req.model,
                                        ));
                                    }
                                };
                                tool_msgs.push(tool_msg(call_id, text));
                            }
                            Part::EngineResult { call_id, result } => {
                                tool_msgs.push(tool_msg(call_id, render_engine_result(result)));
                            }
                            // Every variant by name (AD-10).
                            Part::AssistantText(_) | Part::ToolCall(_) => {
                                return Err(ProviderError::Protocol(
                                    "a part was placed in the wrong role".into(),
                                ));
                            }
                        }
                    }
                    messages.extend(tool_msgs);
                    if !texts.is_empty() || !images.is_empty() {
                        let mut msg = json!({"role": "user", "content": texts.join("\n\n")});
                        if !images.is_empty() {
                            msg["images"] = json!(images);
                        }
                        messages.push(msg);
                    }
                }
                Role::Assistant => {
                    let mut text = String::new();
                    let mut calls = Vec::new();
                    for p in &m.parts {
                        match p {
                            Part::AssistantText(t) => text.push_str(t),
                            Part::ToolCall(c) => {
                                let arguments: Value = serde_json::from_str(&c.arguments_json)
                                    .ok()
                                    .filter(Value::is_object)
                                    .unwrap_or_else(|| json!({}));
                                calls.push(json!({
                                    "function": {"name": c.name, "arguments": arguments}
                                }));
                            }
                            // Every variant by name (AD-10).
                            Part::Instruction(_)
                            | Part::Trusted(_)
                            | Part::Untrusted(_)
                            | Part::ToolResult { .. }
                            | Part::EngineResult { .. } => {
                                return Err(ProviderError::Protocol(
                                    "a part was placed in the wrong role".into(),
                                ));
                            }
                        }
                    }
                    let mut msg = json!({"role": "assistant", "content": text});
                    if !calls.is_empty() {
                        msg["tool_calls"] = json!(calls);
                    }
                    messages.push(msg);
                }
            }
        }
        // AD-31: `num_ctx` only as the engine checked it, never filled; a
        // request with none is refused (owner, 2026-12-04).
        let Some(num_ctx) = req.context_window.tokens() else {
            return Err(ProviderError::Protocol(format!(
                "a call to `{}` is sent only with the context window am-engine checked it against (num_ctx), and this one has none, so nothing was sent",
                self.account_id
            )));
        };
        let options = json!({"num_predict": req.max_output_tokens, "num_ctx": num_ctx});
        let mut body = json!({
            "model": req.model,
            "messages": messages,
            "stream": true,
            "options": options,
        });
        if !req.tools.is_empty() {
            let tools: Vec<Value> = req
                .tools
                .iter()
                .map(|t| {
                    let schema: Value = serde_json::from_str(&t.input_schema_json)
                        .unwrap_or_else(|_| json!({"type": "object"}));
                    json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": schema}})
                })
                .collect();
            body["tools"] = json!(tools);
        }
        Ok(body)
    }
}

#[derive(Default)]
struct StreamState {
    text: String,
    calls: Vec<ToolCall>,
    usage: Option<Usage>,
    done_reason: Option<String>,
    reasoning_chars: u64,
    /// Content held back after thinking, to the end of the stream.
    held: String,
    /// A thinking tag was seen (story 3.26: detection only).
    tagged: bool,
    /// The last characters of the content and of the thinking.
    tail: [String; 2],
}

/// One NDJSON line; `Ok(true)` once the server says it is done.
fn on_line(
    st: &mut StreamState,
    sink: &Arc<dyn EventSink>,
    line: &str,
) -> Result<bool, ProviderError> {
    let v: Value = match serde_json::from_str(line.trim()) {
        Ok(v) => v,
        Err(_) => return Ok(false),
    };
    // Provider error text: redacted where it enters (story 2.5).
    if let Some(err) = v.get("error") {
        let words = err
            .as_str()
            .or_else(|| err.get("message").and_then(Value::as_str));
        // Owner, 2026-12-08: worded as Ollama's, so the engine can show
        // them to a person (`ProviderError::ollama_words`).
        return Err(ollama_error(words));
    }
    let message = &v["message"];
    if let Some(r) = message["thinking"].as_str().filter(|r| !r.is_empty()) {
        st.reasoning_chars += r.chars().count() as u64;
        st.tagged |= saw_tag(&mut st.tail[1], r);
        sink.on_event(StreamEvent::ReasoningDelta(r.to_string()));
    }
    if let Some(t) = message["content"].as_str().filter(|t| !t.is_empty()) {
        st.tagged |= saw_tag(&mut st.tail[0], t);
        if st.reasoning_chars == 0 && st.held.is_empty() {
            st.text.push_str(t);
            sink.on_event(StreamEvent::TextDelta(t.to_string()));
        } else {
            st.held.push_str(t);
        }
    }
    if let Some(calls) = message["tool_calls"].as_array() {
        for c in calls {
            let function = &c["function"];
            let arguments = match &function["arguments"] {
                Value::String(s) if !s.trim().is_empty() => s.clone(),
                Value::Object(o) => Value::Object(o.clone()).to_string(),
                _ => "{}".to_string(),
            };
            // Review round 1: a call without an id gets one of its
            // own, so each tool result finds its call (and `tool_name`).
            let id = c["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map_or_else(|| format!("call_{}", st.calls.len()), str::to_string);
            st.calls.push(ToolCall {
                id,
                name: function["name"].as_str().unwrap_or_default().to_string(),
                arguments_json: arguments,
            });
        }
    }
    if v["done"].as_bool() == Some(true) {
        st.done_reason = v["done_reason"].as_str().map(str::to_string);
        // Story 3.7, M1 (AD-9): both counts or no usage.
        st.usage = match (v["prompt_eval_count"].as_u64(), v["eval_count"].as_u64()) {
            (Some(input_tokens), Some(output_tokens)) => Some(Usage {
                input_tokens,
                output_tokens,
            }),
            _ => None,
        };
        if let Some(usage) = st.usage {
            sink.on_event(StreamEvent::Usage(usage));
        }
        return Ok(true);
    }
    Ok(false)
}

/// Feed each line of the body to `on_line` until it reports done, the body
/// ends, or the cancel signal fires; `tap` sees every chunk. Returns `true`
/// when cancelled.
async fn drive_lines<T, F>(
    resp: HttpResponse,
    cancel: &Arc<dyn CancelSignal>,
    mut tap: T,
    mut on_line: F,
) -> Result<bool, ProviderError>
where
    T: FnMut(&[u8]),
    F: FnMut(&str) -> Result<bool, ProviderError>,
{
    let mut pending: Vec<u8> = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(true),
            c = resp.body.next() => c,
        };
        match chunk {
            None => {
                if !pending.is_empty() {
                    on_line(&String::from_utf8_lossy(&pending))?;
                }
                return Ok(false);
            }
            // Story 3.8: a body cut mid-stream is a network failure.
            Some(Err(e)) => return Err(egress_error(e)),
            Some(Ok(bytes)) => {
                tap(&bytes);
                pending.extend_from_slice(&bytes);
                while let Some(at) = pending.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = pending.drain(..=at).collect();
                    if on_line(&String::from_utf8_lossy(&line))? {
                        return Ok(false);
                    }
                }
            }
        }
    }
}

fn finish(mut st: StreamState, sink: &Arc<dyn EventSink>, cancelled: bool) -> ChatOutcome {
    if !st.held.is_empty() {
        let (thought, answer) = split_thinking(&std::mem::take(&mut st.held), st.text.is_empty());
        if !thought.is_empty() {
            st.reasoning_chars += thought.chars().count() as u64;
            sink.on_event(StreamEvent::ReasoningDelta(thought));
        }
        if !answer.is_empty() {
            st.text.push_str(&answer);
            sink.on_event(StreamEvent::TextDelta(answer));
        }
    }
    // A cancelled stream gives no tool call: the server had not finished.
    let tool_calls = if cancelled { Vec::new() } else { st.calls };
    for c in &tool_calls {
        sink.on_event(StreamEvent::ToolCall(c.clone()));
    }
    let stop = if cancelled {
        StopReason::Cancelled
    } else {
        match st.done_reason.as_deref() {
            Some("length") => StopReason::MaxTokens,
            _ if !tool_calls.is_empty() => StopReason::ToolUse,
            Some("stop") => StopReason::EndTurn,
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

impl LlmProvider for OllamaNativeProvider {
    /// `Remote` and `NotRead` are off this Mac (fail closed), and so is any
    /// model but the one checked once a place is set; with none, nothing
    /// (a listed Account's adapter sets none; its run wrapper reports every
    /// model off this Mac).
    fn reports_off_this_mac(&self, model: &str) -> bool {
        match &self.place {
            None => false,
            Some((checked, place)) => {
                checked != model
                    || match place {
                        OllamaPlace::OnThisMac => false,
                        OllamaPlace::Remote | OllamaPlace::NotRead => true,
                    }
            }
        }
    }

    fn account_id(&self) -> String {
        self.account_id.clone()
    }

    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.file_inputs_of(model).reads
    }

    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        let inputs = self.file_inputs_of(&request.model);
        // `/api/chat` takes JPEG, PNG and WebP images natively, nothing else.
        check_files(request, inputs.reads, &inputs.limits, |kind, media_type| {
            kind == FileKind::Image && IMAGE_TYPES.contains(&media_type)
        })
    }

    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let checked = self
            .check_file_parts(&request)
            .and_then(|_| self.request_body(&request));
        let egress = self.egress.clone();
        let url = format!("{}{OLLAMA_CHAT}", self.base_url);
        let account_id = self.account_id.clone();
        let seat = self.seat.clone();
        let raw_stream = self.raw_stream.clone();
        Box::pin(async move {
            let body = checked?;
            let http = HttpRequest {
                headers: vec![
                    ("content-type".into(), "application/json".into()),
                    ("accept".into(), "application/x-ndjson".into()),
                ],
                auth: None,
                caller: Some(Caller::Account {
                    account: account_id.clone(),
                    seat,
                }),
                ..HttpRequest::post_json(url, body.to_string().into_bytes())
            };
            let Some(resp) = send_cancellable(&egress, http, &cancel).await? else {
                return Ok(finish(StreamState::default(), &sink, true));
            };
            let mut st = StreamState::default();
            let mut raw: Vec<u8> = Vec::new();
            let keep = raw_stream.is_some();
            let cancelled = drive_lines(
                resp,
                &cancel,
                |chunk| {
                    if keep && raw.len() < RAW_STREAM_CAP {
                        let room = RAW_STREAM_CAP - raw.len();
                        raw.extend_from_slice(&chunk[..chunk.len().min(room)]);
                    }
                },
                |line| on_line(&mut st, &sink, line),
            )
            .await?;
            let tagged = st.tagged;
            let outcome = finish(st, &sink, cancelled);
            if let Some(raw_stream) = &raw_stream
                && !cancelled
                && is_odd(tagged, &outcome)
            {
                raw_stream.odd(&account_id, "", "", &raw);
            }
            Ok(outcome)
        })
    }
}
