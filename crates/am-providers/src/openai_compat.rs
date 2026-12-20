//! OpenAI-chat-compatible adapter (`{base_url}/chat/completions`, streaming
//! SSE): OpenAI's cloud, LM Studio (`local-lmstudio`, 127.0.0.1:1234) and
//! compatible endpoints. Since story 4.20 a run's and `accounts test`'s
//! calls to `local-ollama` go through [`crate::ollama_native`] instead, so
//! this adapter has no Ollama constructor (review round 1). It sets no
//! window: `ChatRequest::context_window` is never read here.
//!
//! The stream (story 2.3):
//! - text is `delta.content` only; a reasoning model's thinking
//!   (`delta.reasoning_content`, `delta.reasoning`) is read apart (story
//!   2.6, DR-221): it reaches only `StreamEvent::ReasoningDelta`, never a
//!   text delta, a tool call or the answer, and the outcome carries only its
//!   length (`reasoning_chars`);
//! - leaked thinking tags (story 2.6 live review, owner 2026-12-01):
//!   Ollama sometimes sends the end of a model's thinking, a literal
//!   `</think>`, the answer and even a second `</think>`, all as
//!   `content`. Once the stream has carried reasoning (thinking is on), its
//!   content is held back to the end of the stream and its tags read left
//!   to right: a `</think>` before any `<think>` ends leaked thinking (the
//!   text before it is thinking); each `<think>…</think>` block is
//!   thinking (an unclosed `<think>` runs to the end); every other
//!   `</think>` is dropped; a cleaned answer loses its blank space at the
//!   ends. The
//!   thinking found is a `ReasoningDelta`, counted in `reasoning_chars`.
//!   With no tag the held content is the answer, unchanged; without
//!   reasoning, tags are the model's text and are left as they are. The
//!   usage is untouched, so the removed text counts as output;
//! - `finish_reason: content_filter` is a model refusal
//!   (`StopReason::Refusal`);
//! - usage is the server's own count: a thinking model's
//!   `completion_tokens` include its thinking, and nothing is subtracted
//!   (thinking counts as output, owner 2026-11-30);
//! - tool calls are assembled by `index`, or by `id` when a server omits the
//!   index, and two calls are never merged into one (a function name on a
//!   call that already has one starts another call);
//! - usage is asked for with `stream_options.include_usage`;
//! - a cancel returns `StopReason::Cancelled` with no tool call: a call the
//!   server had not finished is not a call.
//!
//! File parts (AD-31): local servers read images only, and only with a vision
//! model loaded (LM Studio: JPEG, PNG, WebP). Neither documents a file or PDF
//! part, so every other type is refused. Story 2.9: which model reads images
//! comes from the merged file facts (`with_file_inputs`; an unlisted model
//! keeps `with_vision`), and an `openai` Account (`with_responses_api`)
//! sends a request with a non-text file part through
//! [`crate::openai_responses`], which takes PDF, office files, images and
//! audio natively.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use am_domain::{
    AuthRef, BoxFuture, Caller, CancelSignal, ChatOutcome, ChatRequest, EgressClient, EventSink,
    FenceMarker, FileInputs, FileKind, HttpRequest, LlmProvider, ModelCapabilities,
    OutputLimitField, Part, ProviderError, RawStreamSink, Role, StopReason, StreamEvent, ToolCall,
    UntrustedContent, Usage, check_files,
};
use base64::Engine as _;
use serde_json::{Value, json};

use crate::common::{
    drive_sse_tapped, file_label, render_engine_result, render_trusted, render_untrusted_data,
    send_cancellable,
};

pub(crate) const IMAGE_TYPES: [&str; 3] = ["image/jpeg", "image/png", "image/webp"];

/// The host of an OpenAI Account's one endpoint (AD-48).
pub const OPENAI_HOST: &str = "api.openai.com";
/// The base URL of an OpenAI Account: its calls go to
/// `{OPENAI_BASE_URL}/chat/completions` and nowhere else.
pub const OPENAI_BASE_URL: &str = "https://api.openai.com/v1";

pub struct OpenAiCompatProvider {
    egress: Arc<dyn EgressClient>,
    account_id: String,
    /// e.g. `http://127.0.0.1:1234/v1`
    base_url: String,
    auth: Option<AuthRef>,
    vision: bool,
    /// The seat a run's requests serve (AD-12); `None` for `accounts test`.
    seat: Option<String>,
    /// Models that send something other than `max_tokens` (ticket 11).
    output_limit: BTreeMap<String, OutputLimitField>,
    /// Retry once with the other key on a 400 naming the key sent (an
    /// `openai` Account only).
    retry_output_limit: bool,
    /// Story 3.26 (DR-234): where the raw bytes of an odd reply go; `None`
    /// unless the caller installs one.
    raw_stream: Option<Arc<dyn RawStreamSink>>,
    /// Story 2.9: the merged per-model file facts; a model not listed keeps
    /// the default (`with_vision`, else text only).
    file_inputs: BTreeMap<String, FileInputs>,
    /// Story 2.9: send a request with a non-text file part through the
    /// Responses API (an `openai` Account only).
    responses: bool,
}

/// The most of a response the raw-stream option keeps.
pub(crate) const RAW_STREAM_CAP: usize = 1_048_576;

impl OpenAiCompatProvider {
    pub fn new(
        egress: Arc<dyn EgressClient>,
        account_id: impl Into<String>,
        base_url: impl Into<String>,
    ) -> Self {
        OpenAiCompatProvider {
            egress,
            account_id: account_id.into(),
            base_url: base_url.into(),
            auth: None,
            vision: false,
            seat: None,
            output_limit: BTreeMap::new(),
            retry_output_limit: false,
            raw_stream: None,
            file_inputs: BTreeMap::new(),
            responses: false,
        }
    }

    /// LM Studio's reserved local Account.
    pub fn lm_studio(egress: Arc<dyn EgressClient>) -> Self {
        Self::reserved(egress, am_domain::net::LOCAL_LMSTUDIO)
    }

    /// A reserved local Account at the endpoint am-domain defines for it,
    /// under its OpenAI-compatible `/v1` path.
    fn reserved(egress: Arc<dyn EgressClient>, id: &str) -> Self {
        let base = am_domain::net::reserved_local_account(id)
            .map(|e| format!("{e}/v1"))
            .unwrap_or_default();
        Self::new(egress, id, base)
    }

    pub fn with_auth(mut self, auth: AuthRef) -> Self {
        self.auth = Some(auth);
        self
    }

    /// Name the seat every request serves: `Caller::Account { seat }`
    /// (AD-12), so a blocked call's audit entry names it.
    pub fn with_seat(mut self, seat: &str) -> Self {
        self.seat = Some(seat.to_string());
        self
    }

    /// Mark the loaded model as vision-capable (its `reads_images` flag).
    pub fn with_vision(mut self, vision: bool) -> Self {
        self.vision = vision;
        self
    }

    /// Name the output-limit key per model (others send `max_tokens`), and
    /// whether a 400 naming the key sent is retried once with the other.
    pub fn with_output_limit(
        mut self,
        fields: BTreeMap<String, OutputLimitField>,
        retry: bool,
    ) -> Self {
        self.output_limit = fields;
        self.retry_output_limit = retry;
        self
    }

    /// Hand the adapter each model's file facts (story 2.9).
    pub fn with_file_inputs(mut self, file_inputs: BTreeMap<String, FileInputs>) -> Self {
        self.file_inputs = file_inputs;
        self
    }

    /// Send a request that carries a non-text file part to
    /// `{base_url}/responses` (story 2.9; AD-31, an `openai` Account).
    pub fn with_responses_api(mut self, responses: bool) -> Self {
        self.responses = responses;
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

    /// Whether `req` goes through the Responses API: set for the Account,
    /// and the request carries a non-text file part.
    fn uses_responses(&self, req: &ChatRequest) -> bool {
        self.responses
            && req
                .file_parts()
                .iter()
                .any(|(_, media_type)| FileKind::of(media_type) != FileKind::Text)
    }

    /// Hand `sink` the response bytes of every odd reply (a stray thinking
    /// tag, the answer repeated, or an empty answer). Parsing and events are
    /// unchanged; the caller decides where a sink may be installed.
    pub fn with_raw_stream(mut self, sink: Arc<dyn RawStreamSink>) -> Self {
        self.raw_stream = Some(sink);
        self
    }

    pub fn request_body(&self, req: &ChatRequest) -> Result<Value, ProviderError> {
        let field = self
            .output_limit
            .get(&req.model)
            .copied()
            .unwrap_or_default();
        self.request_body_with(req, field)
    }

    fn request_body_with(
        &self,
        req: &ChatRequest,
        field: OutputLimitField,
    ) -> Result<Value, ProviderError> {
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
        for m in &req.messages {
            match m.role {
                Role::User => {
                    let mut content = Vec::new();
                    let mut tool_msgs = Vec::new();
                    for p in &m.parts {
                        match p {
                            Part::Instruction(i) => {
                                content.push(json!({"type": "text", "text": i.text()}))
                            }
                            Part::Trusted(t) => {
                                content.push(json!({"type": "text", "text": render_trusted(t)}))
                            }
                            Part::Untrusted(d) => match d.content() {
                                UntrustedContent::Text(t) => content.push(
                                    json!({"type": "text", "text": render_untrusted_data(&marker, d, t)}),
                                ),
                                UntrustedContent::File(f) => {
                                    content.push(
                                        json!({"type": "text", "text": file_label(&marker, d.label(), f)}),
                                    );
                                    match f.kind() {
                                        FileKind::Image
                                            if self.capabilities(&req.model).reads_images
                                                && IMAGE_TYPES.contains(&f.media_type.as_str()) =>
                                        {
                                            let b64 = base64::engine::general_purpose::STANDARD
                                                .encode(&f.bytes);
                                            content.push(json!({"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", f.media_type, b64)}}));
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
                                            content.push(json!({"type": "text", "text": render_untrusted_data(&marker, d, &text)}));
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
                                tool_msgs.push(json!({"role": "tool", "tool_call_id": call_id, "content": text}));
                            }
                            Part::EngineResult { call_id, result } => {
                                tool_msgs.push(json!({"role": "tool", "tool_call_id": call_id, "content": render_engine_result(result)}));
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
                    if !content.is_empty() {
                        messages.push(json!({"role": "user", "content": content}));
                    }
                }
                Role::Assistant => {
                    let mut text = String::new();
                    let mut calls = Vec::new();
                    for p in &m.parts {
                        match p {
                            Part::AssistantText(t) => text.push_str(t),
                            Part::ToolCall(c) => calls.push(json!({
                                "id": c.id, "type": "function",
                                "function": {"name": c.name, "arguments": c.arguments_json}
                            })),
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
        let mut body = json!({
            "model": req.model,
            "messages": messages,
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        body[field.as_str()] = json!(req.max_output_tokens);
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

/// One tool call while its fragments arrive.
#[derive(Default)]
struct PendingCall {
    /// The `index` its fragments carry; `None` when the server sends none.
    index: Option<u64>,
    id: String,
    name: String,
    arguments: String,
}

#[derive(Default)]
struct StreamState {
    text: String,
    /// The tool calls, in the order each first appeared.
    calls: Vec<PendingCall>,
    usage: Option<Usage>,
    finish: Option<String>,
    /// The reasoning's length in characters; the text itself is never kept.
    reasoning_chars: u64,
    /// Content held back after reasoning, to the end of the stream.
    held: String,
    /// A thinking tag was seen in the content or the reasoning (story
    /// 3.26): detection only, nothing is parsed differently.
    tagged: bool,
    /// The last characters of the content and of the reasoning, so a tag
    /// split across two deltas is still seen.
    tail: [String; 2],
}

/// The tags that open and close a thinking model's thinking, when a
/// server leaks them into the content.
const THINK_START: &str = "<think>";
const THINK_END: &str = "</think>";

/// One piece of `content`: the answer, or, once reasoning was seen, held
/// back to the end of the stream (module docs).
fn on_content(st: &mut StreamState, sink: &Arc<dyn EventSink>, t: &str) {
    if st.reasoning_chars == 0 && st.held.is_empty() {
        st.text.push_str(t);
        sink.on_event(StreamEvent::TextDelta(t.to_string()));
    } else {
        st.held.push_str(t);
    }
}

/// Held content after reasoning, as (thinking, answer), its tags read
/// left to right: a `</think>` before any `<think>` ends leaked thinking
/// (the text before it is thinking); a `<think>…</think>` block is
/// thinking, an unclosed `<think>` to the end; every other `</think>` is
/// dropped. A cleaned answer is trimmed at the end, and at the start when
/// it starts the reply (`at_start`). With no tag, the content unchanged.
pub(crate) fn split_thinking(held: &str, at_start: bool) -> (String, String) {
    let mut thought = String::new();
    let mut answer = String::new();
    let mut s = held;
    let mut first_tag = true;
    loop {
        let open = s.find(THINK_START);
        let close = s.find(THINK_END);
        match (open, close) {
            (Some(o), c) if c.is_none_or(|c| o < c) => {
                answer.push_str(&s[..o]);
                let inner = &s[o + THINK_START.len()..];
                match inner.find(THINK_END) {
                    Some(e) => {
                        thought.push_str(&inner[..e]);
                        s = &inner[e + THINK_END.len()..];
                    }
                    None => {
                        thought.push_str(inner);
                        s = "";
                    }
                }
            }
            (_, Some(c)) => {
                if first_tag {
                    thought.push_str(&s[..c]);
                } else {
                    answer.push_str(&s[..c]);
                }
                s = &s[c + THINK_END.len()..];
            }
            _ => {
                answer.push_str(s);
                break;
            }
        }
        first_tag = false;
    }
    if answer == held {
        return (thought, answer);
    }
    let answer = answer.trim_end();
    let answer = if at_start {
        answer.trim_start()
    } else {
        answer
    };
    (thought, answer.to_string())
}

impl StreamState {
    /// The call a tool-call fragment belongs to, started when it is new.
    ///
    /// - With an `index`: the call of that index. A fragment that brings a
    ///   function name while that call already has one starts another
    ///   call, whatever the ids say (a server that numbers every call 0 and
    ///   sends each whole, with or without ids); a fragment without a name
    ///   continues the call (also when it brings another id: a server that
    ///   stamps a fresh id on every fragment).
    /// - Without an `index`: the call of the fragment's `id`. A fragment
    ///   with neither continues the call before it, unless it brings a
    ///   function name and that call already has one.
    ///
    /// Two calls are never merged: no fragment is filed under a default
    /// index, and no call is given a second name.
    fn call_for(&mut self, index: Option<u64>, id: Option<&str>, named: bool) -> &mut PendingCall {
        let another_name = |call: &PendingCall| named && !call.name.is_empty();
        let found = match (index, id) {
            (Some(index), _) => self
                .calls
                .iter()
                .rposition(|c| c.index == Some(index))
                .filter(|at| !another_name(&self.calls[*at])),
            (None, Some(id)) => self.calls.iter().rposition(|c| c.id == id),
            (None, None) => self
                .calls
                .len()
                .checked_sub(1)
                .filter(|at| !another_name(&self.calls[*at])),
        };
        let at = match found {
            Some(at) => at,
            None => {
                self.calls.push(PendingCall {
                    index,
                    ..PendingCall::default()
                });
                self.calls.len() - 1
            }
        };
        &mut self.calls[at]
    }
}

/// Whether a thinking tag lies in `tail` followed by `piece` (the end of
/// what came before, then the new delta); `tail` is then set to the last
/// characters, enough to hold the start of a tag.
pub(crate) fn saw_tag(tail: &mut String, piece: &str) -> bool {
    let joined = format!("{tail}{piece}");
    let found = joined.contains(THINK_START) || joined.contains(THINK_END);
    let keep = THINK_END.len() - 1;
    let from = joined
        .char_indices()
        .rev()
        .map(|(i, _)| i)
        .find(|i| joined.len() - i >= keep)
        .unwrap_or(0);
    *tail = joined[from..].to_string();
    found
}

fn on_data(
    st: &mut StreamState,
    sink: &Arc<dyn EventSink>,
    data: &str,
) -> Result<bool, ProviderError> {
    if data.trim() == "[DONE]" {
        return Ok(true);
    }
    let v: Value = match serde_json::from_str(data) {
        Ok(v) => v,
        Err(_) => return Ok(false),
    };
    // A stream's error event is provider error text: redacted where it
    // enters (story 2.5, owner Q2(a)).
    if let Some(err) = v.get("error") {
        return Err(ProviderError::Protocol(err["message"].as_str().map_or(
            "provider error".to_string(),
            am_domain::redaction::redact,
        )));
    }
    // Story 3.7, M1 (AD-9): usage only when both counts are valid
    // non-negative integers; an empty, partial or malformed usage is no
    // usage (the call settles at its reservation), never a made-up 0.
    if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
        st.usage = match (
            u.get("prompt_tokens").and_then(Value::as_u64),
            u.get("completion_tokens").and_then(Value::as_u64),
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
    }
    if let Some(choice) = v["choices"].get(0) {
        let delta = &choice["delta"];
        // Only `content` is the answer. Reasoning goes to its own event, and
        // only its length is kept. Review round 1, W3: the first field name
        // present in the delta is read, so a server that sends the same text
        // under both is never counted or shown twice.
        if let Some(r) = ["reasoning_content", "reasoning"]
            .iter()
            .find_map(|field| delta[*field].as_str().filter(|r| !r.is_empty()))
        {
            st.reasoning_chars += r.chars().count() as u64;
            st.tagged |= saw_tag(&mut st.tail[1], r);
            sink.on_event(StreamEvent::ReasoningDelta(r.to_string()));
        }
        if let Some(t) = delta["content"].as_str()
            && !t.is_empty()
        {
            st.tagged |= saw_tag(&mut st.tail[0], t);
            on_content(st, sink, t);
        }
        if let Some(calls) = delta["tool_calls"].as_array() {
            for c in calls {
                let id = c["id"].as_str().filter(|id| !id.is_empty());
                let name = c["function"]["name"].as_str().filter(|n| !n.is_empty());
                let call = st.call_for(c["index"].as_u64(), id, name.is_some());
                // A call keeps the first id it was given.
                if let Some(id) = id
                    && call.id.is_empty()
                {
                    call.id = id.to_string();
                }
                if let Some(name) = name {
                    call.name.push_str(name);
                }
                if let Some(args) = c["function"]["arguments"].as_str() {
                    call.arguments.push_str(args);
                }
            }
        }
        if let Some(f) = choice["finish_reason"].as_str() {
            st.finish = Some(f.to_string());
        }
    }
    Ok(false)
}

impl LlmProvider for OpenAiCompatProvider {
    fn account_id(&self) -> String {
        self.account_id.clone()
    }

    /// Nothing by itself: the reserved LM Studio server is on this Mac, and
    /// am-app decides a listed (keyless loopback) Account's place (PR 211
    /// review round 1).
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }

    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.file_inputs_of(model).reads
    }

    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        let inputs = self.file_inputs_of(&request.model);
        if self.uses_responses(request) {
            return check_files(
                request,
                inputs.reads,
                &inputs.limits,
                crate::openai_responses::native,
            );
        }
        // Chat Completions takes JPEG, PNG and WebP images natively, nothing
        // else.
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
        if self.uses_responses(&request) {
            return self.stream_responses(request, cancel, sink);
        }
        let checked = self
            .check_file_parts(&request)
            .and_then(|_| self.request_body(&request));
        let first_field = self
            .output_limit
            .get(&request.model)
            .copied()
            .unwrap_or_default();
        let retry_body = if self.retry_output_limit {
            self.request_body_with(&request, first_field.other()).ok()
        } else {
            None
        };
        let egress = self.egress.clone();
        let url = format!("{}/chat/completions", self.base_url);
        let auth = self.auth.clone();
        let account_id = self.account_id.clone();
        let seat = self.seat.clone();
        let raw_stream = self.raw_stream.clone();
        Box::pin(async move {
            let body = checked?;
            let make = |body: &Value| HttpRequest {
                headers: vec![
                    ("content-type".into(), "application/json".into()),
                    ("accept".into(), "text/event-stream".into()),
                ],
                auth: auth.clone(),
                caller: Some(Caller::Account {
                    account: account_id.clone(),
                    seat: seat.clone(),
                }),
                ..HttpRequest::post_json(url.clone(), body.to_string().into_bytes())
            };
            let sent = match send_cancellable(&egress, make(&body), &cancel).await {
                // A 400 naming the key sent: once more with the other key.
                Err(ProviderError::Http {
                    status: 400,
                    body: text,
                    retry_after_ms,
                }) if text.contains(first_field.as_str()) => match &retry_body {
                    Some(retry) => send_cancellable(&egress, make(retry), &cancel).await?,
                    None => {
                        return Err(ProviderError::Http {
                            status: 400,
                            body: text,
                            retry_after_ms,
                        });
                    }
                },
                other => other?,
            };
            let Some(resp) = sent else {
                return Ok(finish(StreamState::default(), &sink, true));
            };
            let state = Arc::new(Mutex::new(StreamState::default()));
            let st2 = state.clone();
            let sink2 = sink.clone();
            let mut raw: Vec<u8> = Vec::new();
            let keep = raw_stream.is_some();
            let cancelled = drive_sse_tapped(
                resp,
                &cancel,
                |chunk| {
                    if keep && raw.len() < RAW_STREAM_CAP {
                        let room = RAW_STREAM_CAP - raw.len();
                        raw.extend_from_slice(&chunk[..chunk.len().min(room)]);
                    }
                },
                move |ev| {
                    let mut st = st2
                        .lock()
                        .map_err(|_| ProviderError::Protocol("lock".into()))?;
                    on_data(&mut st, &sink2, &ev.data)
                },
            )
            .await?;
            let st = std::mem::take(
                &mut *state
                    .lock()
                    .map_err(|_| ProviderError::Protocol("lock".into()))?,
            );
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

impl OpenAiCompatProvider {
    /// Story 2.9: a request with a non-text file part on an `openai`
    /// Account, through the Responses API: the same check first, the same
    /// Account, auth and seat.
    fn stream_responses(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let checked = self
            .check_file_parts(&request)
            .and_then(|_| crate::openai_responses::request_body(&request));
        let egress = self.egress.clone();
        let http = HttpRequest {
            headers: vec![
                ("content-type".into(), "application/json".into()),
                ("accept".into(), "text/event-stream".into()),
            ],
            auth: self.auth.clone(),
            caller: Some(Caller::Account {
                account: self.account_id.clone(),
                seat: self.seat.clone(),
            }),
            ..HttpRequest::post_json(format!("{}/responses", self.base_url), Vec::new())
        };
        Box::pin(async move {
            let body = checked?;
            let http = HttpRequest {
                body: body.to_string().into_bytes(),
                ..http
            };
            crate::openai_responses::send(egress, http, cancel, sink).await
        })
    }
}

/// An odd reply (DR-234): a stray thinking tag in the content or the
/// reasoning, the answer said two or more times, or no answer and no tool
/// call.
pub(crate) fn is_odd(tagged: bool, outcome: &ChatOutcome) -> bool {
    tagged
        || (outcome.text.trim().is_empty() && outcome.tool_calls.is_empty())
        || repeats(&outcome.text)
}

/// `text` begins with some unit (three characters or more) that follows
/// itself, blank space apart.
fn repeats(text: &str) -> bool {
    let t = text.trim();
    if t.len() > 65_536 {
        return false;
    }
    (3..=t.len() / 2)
        .filter(|k| t.is_char_boundary(*k))
        .any(|k| {
            let unit = t[..k].trim_end();
            unit.chars().count() >= 3 && t[k..].trim_start().starts_with(unit)
        })
}

fn finish(mut st: StreamState, sink: &Arc<dyn EventSink>, cancelled: bool) -> ChatOutcome {
    // Content held back after reasoning: its thinking apart, then the
    // answer.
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
    // A cancelled stream gives no tool call, to the sink or in the outcome:
    // the server had not finished them.
    let mut calls = if cancelled { Vec::new() } else { st.calls };
    // Calls that all carry an index are given in index order (the sort is
    // stable, so calls that share an index keep the order they came in).
    if calls.iter().all(|c| c.index.is_some()) {
        calls.sort_by_key(|c| c.index);
    }
    let tool_calls: Vec<ToolCall> = calls
        .into_iter()
        .map(|c| ToolCall {
            id: c.id,
            name: c.name,
            arguments_json: if c.arguments.trim().is_empty() {
                "{}".into()
            } else {
                c.arguments
            },
        })
        .collect();
    for c in &tool_calls {
        sink.on_event(StreamEvent::ToolCall(c.clone()));
    }
    let stop = if cancelled {
        StopReason::Cancelled
    } else {
        match st.finish.as_deref() {
            Some("stop") => StopReason::EndTurn,
            Some("tool_calls") => StopReason::ToolUse,
            Some("length") => StopReason::MaxTokens,
            Some("content_filter") => StopReason::Refusal,
            _ if !tool_calls.is_empty() => StopReason::ToolUse,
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

#[cfg(test)]
mod tests {
    use super::*;

    struct NoSink;

    impl EventSink for NoSink {
        fn on_event(&self, _event: StreamEvent) {}
    }

    /// One tool-call fragment, as a stream chunk through `on_data`.
    fn fragment(
        st: &mut StreamState,
        index: Option<u64>,
        id: Option<&str>,
        name: Option<&str>,
        arguments: &str,
    ) {
        let mut call = json!({"function": {"arguments": arguments}});
        if let Some(index) = index {
            call["index"] = json!(index);
        }
        if let Some(id) = id {
            call["id"] = json!(id);
        }
        if let Some(name) = name {
            call["function"]["name"] = json!(name);
        }
        let chunk = json!({"choices": [{"index": 0, "delta": {"tool_calls": [call]}}]});
        let sink: Arc<dyn EventSink> = Arc::new(NoSink);
        let done = on_data(st, &sink, &chunk.to_string()).unwrap();
        assert!(!done);
    }

    fn calls(st: &StreamState) -> Vec<(&str, &str, &str)> {
        st.calls
            .iter()
            .map(|c| (c.id.as_str(), c.name.as_str(), c.arguments.as_str()))
            .collect()
    }

    /// Fragments by index: the id and the name come once, the rest follow
    /// the index.
    #[test]
    fn fragments_with_an_index_join_the_call_of_that_index() {
        let mut st = StreamState::default();
        fragment(&mut st, Some(0), Some("a"), Some("one"), "{\"x\":");
        fragment(&mut st, Some(1), Some("b"), Some("two"), "{\"y\":");
        fragment(&mut st, Some(0), None, None, "1}");
        fragment(&mut st, Some(1), Some(""), Some(""), "2}");
        assert_eq!(
            calls(&st),
            [("a", "one", "{\"x\":1}"), ("b", "two", "{\"y\":2}")]
        );
    }

    /// A server that numbers every call 0: another id with a function name
    /// is another call, and what follows without a name continues it.
    #[test]
    fn another_id_with_a_name_on_the_same_index_is_another_call() {
        let mut st = StreamState::default();
        fragment(&mut st, Some(0), Some("a"), Some("one"), "{}");
        fragment(&mut st, Some(0), Some("b"), Some("two"), "{\"y\":");
        fragment(&mut st, Some(0), None, None, "2}");
        assert_eq!(calls(&st), [("a", "one", "{}"), ("b", "two", "{\"y\":2}")]);
    }

    /// A server that stamps a fresh id on every fragment: another id with no
    /// function name continues the call at that index, which keeps its
    /// first id.
    #[test]
    fn another_id_without_a_name_continues_the_call_at_that_index() {
        let mut st = StreamState::default();
        fragment(&mut st, Some(0), Some("a"), Some("one"), "{\"x\":");
        fragment(&mut st, Some(0), Some("b"), None, "1");
        fragment(&mut st, Some(0), Some("c"), Some(""), "}");
        assert_eq!(calls(&st), [("a", "one", "{\"x\":1}")]);
    }

    /// Two whole calls at the same index with no ids, and two with neither
    /// an index nor an id: a second function name is another call.
    #[test]
    fn a_second_function_name_is_another_call_whatever_the_ids_say() {
        let mut st = StreamState::default();
        fragment(&mut st, Some(0), None, Some("one"), "{\"x\":1}");
        fragment(&mut st, Some(0), None, Some("two"), "{\"y\":");
        fragment(&mut st, Some(0), None, None, "2}");
        assert_eq!(
            calls(&st),
            [("", "one", "{\"x\":1}"), ("", "two", "{\"y\":2}")]
        );

        let mut st = StreamState::default();
        fragment(&mut st, None, None, Some("one"), "{\"x\":");
        fragment(&mut st, None, None, None, "1}");
        fragment(&mut st, None, None, Some("two"), "{}");
        assert_eq!(calls(&st), [("", "one", "{\"x\":1}"), ("", "two", "{}")]);

        // The same id with the name again: another call at that index.
        let mut st = StreamState::default();
        fragment(&mut st, Some(0), Some("a"), Some("one"), "{}");
        fragment(&mut st, Some(0), Some("a"), Some("two"), "{}");
        assert_eq!(calls(&st), [("a", "one", "{}"), ("a", "two", "{}")]);

        // A name that arrives after the id fills the call in.
        let mut st = StreamState::default();
        fragment(&mut st, Some(0), Some("a"), None, "");
        fragment(&mut st, Some(0), Some("b"), Some("one"), "{}");
        assert_eq!(calls(&st), [("a", "one", "{}")]);
    }

    /// No index: calls are told apart by id, and a fragment with neither
    /// continues the call before it.
    #[test]
    fn fragments_without_an_index_follow_their_id() {
        let mut st = StreamState::default();
        fragment(&mut st, None, Some("a"), Some("one"), "{\"x\":");
        fragment(&mut st, None, None, None, "1}");
        fragment(&mut st, None, Some("b"), Some("two"), "{\"y\":");
        fragment(&mut st, None, Some("b"), None, "2}");
        assert_eq!(
            calls(&st),
            [("a", "one", "{\"x\":1}"), ("b", "two", "{\"y\":2}")]
        );
    }
}
