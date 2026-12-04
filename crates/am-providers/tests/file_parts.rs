//! Story 2.9 ("Models take files: native file parts, file chips and Test
//! this model probes them"; R7, AD-5, AD-30, AD-31): which file a model
//! reads is no longer hard-coded per adapter. Each adapter is handed the
//! merged per-model file facts (`with_file_inputs`); a part the facts
//! exclude, a type the adapter's API does not take natively, or a file over
//! a size limit is refused with a worded `ProviderError::Unsupported`
//! before any byte is sent (zero requests reach the fake egress). A model
//! the map does not list keeps the adapter's provider default (Anthropic:
//! PDF and images; compatible and Ollama native: no file type but text, or
//! images under the spike's `with_vision`).
//!
//! An `openai` Account sends a request that carries a non-text file part
//! through the Responses API (`{base_url}/responses`, new module
//! `openai_responses`), which takes PDF, office files, images and audio
//! natively; every other request keeps Chat Completions unchanged.
//!
//! The API pinned here (tests first, 2026-12-04; the plan's Code Map):
//!
//! ```text
//! am_domain::{FileInputs, FileLimits, FileEstimate}   // see am-domain tests/file_inputs.rs
//! AnthropicProvider::with_file_inputs(self, BTreeMap<String, FileInputs>) -> Self
//! OpenAiCompatProvider::with_file_inputs(self, BTreeMap<String, FileInputs>) -> Self
//! OpenAiCompatProvider::with_responses_api(self, bool) -> Self
//!     // set: a request with a non-text file part posts to {base_url}/responses
//! OllamaNativeProvider::with_file_inputs(self, BTreeMap<String, FileInputs>) -> Self
//! LlmProvider::capabilities(model) == the map's entry's `reads`, else the provider default
//! am_providers::openai_responses::request_body(&ChatRequest) -> Result<serde_json::Value, ProviderError>
//!     // model, instructions (system joined), input (input_text / input_file {filename,
//!     // file_data: "data:<type>;base64,…"} / input_image {image_url: data URL, detail: "auto"}
//!     // / input_audio {input_audio: {data, format}}; assistant text as output_text;
//!     // function_call {call_id, name, arguments}; function_call_output {call_id, output}),
//!     // tools [{type: "function", name, description, parameters}],
//!     // max_output_tokens, stream: true, store: false
//! ```
//!
//! Stream parse (Responses SSE, recordings under
//! `fixtures/http/openai_responses/`, written by hand in the documented
//! stream format; no live capture, no key, no network):
//! `response.output_text.delta` is text; `response.reasoning_text.delta`
//! and `response.reasoning_summary_text.delta` are `ReasoningDelta`;
//! `response.output_item.done` with a `function_call` item is one
//! `ToolCall` (its `call_id` the call's id); `response.refusal.delta` is a
//! refusal; `response.completed` / `response.incomplete` carry the usage
//! (`input_tokens`, `output_tokens`) and the stop (`max_output_tokens` is
//! `MaxTokens`, `content_filter` is `Refusal`); `response.failed` and
//! `error` are `Protocol` in redacted words.
//!
//! Written before any of it exists: red at compile time.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use am_domain::{
    AuthRef, AuthScheme, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, CheckedWindow,
    FileEstimate, FileInputs, FileLimits, FilePart, Instruction, LlmProvider, Message,
    ModelCapabilities, Part, ProviderError, Role, StopReason, StreamEvent, ToolCall, ToolSpec,
    UntrustedData, Usage,
};
use am_providers::openai_compat::OPENAI_BASE_URL;
use am_providers::{AnthropicProvider, OllamaNativeProvider, OpenAiCompatProvider};
use am_testkit::{CollectEvents, FakeEgress, FakeResponse};
use base64::Engine as _;
use serde_json::{Value, json};

const MODEL: &str = "example-model";
const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const PDF_BYTES: &[u8] = b"%PDF-1.4 fixture bytes";
const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\nfixture bytes";
const XLSX_BYTES: &[u8] = b"PK\x03\x04fixture bytes";

struct NeverCancel;

impl CancelSignal for NeverCancel {
    fn is_cancelled(&self) -> bool {
        false
    }
    fn cancelled(&self) -> BoxFuture<()> {
        Box::pin(std::future::pending())
    }
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn file(name: &str, media_type: &str, bytes: &[u8]) -> Part {
    Part::Untrusted(UntrustedData::file(
        format!("file:{name}@0000"),
        FilePart {
            name: name.into(),
            media_type: media_type.into(),
            bytes: bytes.to_vec(),
        },
    ))
}

fn pdf() -> Part {
    file("report.pdf", "application/pdf", PDF_BYTES)
}

fn png() -> Part {
    file("swatch.png", "image/png", PNG_BYTES)
}

fn xlsx() -> Part {
    file("sheet.xlsx", XLSX, XLSX_BYTES)
}

fn request(model: &str, files: Vec<Part>) -> ChatRequest {
    let mut parts = vec![Part::Instruction(Instruction::authored(
        "Name the word in the file.",
    ))];
    parts.extend(files);
    ChatRequest {
        model: model.into(),
        system: vec![Instruction::authored("Answer briefly.")],
        messages: vec![Message {
            role: Role::User,
            parts,
        }],
        tools: Vec::new(),
        max_output_tokens: 256,
        context_window: CheckedWindow::no_window_checked(),
    }
}

fn reads(pdf: bool, images: bool, office: bool, audio: bool) -> ModelCapabilities {
    ModelCapabilities {
        reads_pdf: pdf,
        reads_images: images,
        reads_office: office,
        reads_audio: audio,
    }
}

fn inputs(caps: ModelCapabilities, limits: FileLimits) -> FileInputs {
    FileInputs {
        reads: caps,
        limits,
        estimate: FileEstimate::default(),
    }
}

fn map(model: &str, caps: ModelCapabilities) -> BTreeMap<String, FileInputs> {
    map_limits(model, caps, FileLimits::default())
}

fn map_limits(
    model: &str,
    caps: ModelCapabilities,
    limits: FileLimits,
) -> BTreeMap<String, FileInputs> {
    [(model.to_string(), inputs(caps, limits))]
        .into_iter()
        .collect()
}

async fn stream(
    adapter: &dyn LlmProvider,
    req: ChatRequest,
) -> (Result<ChatOutcome, ProviderError>, Vec<StreamEvent>) {
    let sink = Arc::new(CollectEvents::default());
    let out = tokio::time::timeout(
        Duration::from_secs(10),
        adapter.stream(req, Arc::new(NeverCancel), sink.clone()),
    )
    .await
    .expect("the stream ends within 10 s");
    (out, sink.events())
}

fn body_of(egress: &FakeEgress, i: usize) -> Value {
    let reqs = egress.requests();
    serde_json::from_slice(&reqs[i].body).expect("a JSON body")
}

fn unsupported_words(r: Result<ChatOutcome, ProviderError>) -> String {
    match r {
        Err(ProviderError::Unsupported { message, .. }) => message,
        other => panic!("expected Unsupported, got {other:?}"),
    }
}

/// Every object in `value` (depth first) whose `type` is `kind`.
fn blocks_of(value: &Value, kind: &str) -> Vec<Value> {
    let mut out = Vec::new();
    fn walk(v: &Value, kind: &str, out: &mut Vec<Value>) {
        match v {
            Value::Object(m) => {
                if m.get("type").and_then(Value::as_str) == Some(kind) {
                    out.push(v.clone());
                }
                for x in m.values() {
                    walk(x, kind, out);
                }
            }
            Value::Array(a) => {
                for x in a {
                    walk(x, kind, out);
                }
            }
            _ => {}
        }
    }
    walk(value, kind, &mut out);
    out
}

// ------------------------------------------------------------- Anthropic

fn anthropic(egress: &Arc<FakeEgress>, files: BTreeMap<String, FileInputs>) -> AnthropicProvider {
    egress.replay("/v1/messages", "anthropic/c1_count_stream.sse");
    AnthropicProvider::new(egress.clone(), "test-anthropic").with_file_inputs(files)
}

/// Rows "Anthropic PDF" and "Anthropic PNG" (AC 1): with shipped facts,
/// one request carrying one `document` block and one `image` block, each
/// the file's base64.
#[tokio::test]
async fn anthropic_sends_a_pdf_and_a_png_natively() {
    let egress = FakeEgress::new();
    let a = anthropic(&egress, map(MODEL, reads(true, true, false, false)));
    let (out, _) = stream(&a, request(MODEL, vec![pdf(), png()])).await;
    out.expect("the call streams");
    assert_eq!(egress.requests().len(), 1);
    let body = body_of(&egress, 0);
    let docs = blocks_of(&body, "document");
    assert_eq!(docs.len(), 1, "{body}");
    assert_eq!(docs[0]["source"]["type"], "base64");
    assert_eq!(docs[0]["source"]["media_type"], "application/pdf");
    assert_eq!(docs[0]["source"]["data"], b64(PDF_BYTES));
    let images = blocks_of(&body, "image");
    assert_eq!(images.len(), 1, "{body}");
    assert_eq!(images[0]["source"]["media_type"], "image/png");
    assert_eq!(images[0]["source"]["data"], b64(PNG_BYTES));
}

/// Row "Anthropic excluded": a model whose facts say `reads_pdf: false`
/// (an override) is refused in words, with zero requests.
#[tokio::test]
async fn anthropic_refuses_a_pdf_the_facts_exclude() {
    let egress = FakeEgress::new();
    let a = anthropic(&egress, map(MODEL, reads(false, true, false, false)));
    assert_eq!(a.capabilities(MODEL), reads(false, true, false, false));
    let (out, _) = stream(&a, request(MODEL, vec![pdf()])).await;
    let words = unsupported_words(out);
    assert!(words.contains("report.pdf"), "{words}");
    assert!(words.ends_with("Nothing was sent."), "{words}");
    assert!(egress.requests().is_empty(), "zero requests");
}

/// A model the map does not list keeps Anthropic's provider default: PDF
/// and images, no office files.
#[tokio::test]
async fn anthropic_unlisted_model_keeps_the_provider_default() {
    let egress = FakeEgress::new();
    let a = anthropic(
        &egress,
        map("another-model", reads(false, false, false, false)),
    );
    assert_eq!(a.capabilities(MODEL), reads(true, true, false, false));
    let (out, _) = stream(&a, request(MODEL, vec![pdf()])).await;
    out.expect("the default reads PDF");
    let (out, _) = stream(&a, request(MODEL, vec![xlsx()])).await;
    unsupported_words(out);
    assert_eq!(egress.requests().len(), 1, "only the PDF call went out");
}

/// Row "Too large": a 20-byte PDF (28 bytes base64-encoded, DR-287) over
/// `file_max_bytes: 10` is refused naming the encoded size and the limit;
/// an image over `image_max_bytes`, and a request whose encoded files sum
/// over `request_max_bytes` (56), likewise; zero requests each time.
#[tokio::test]
async fn anthropic_refuses_a_file_over_a_limit() {
    let twenty = || file("big.pdf", "application/pdf", &[b'x'; 20]);
    for (limits, parts, size) in [
        (
            FileLimits {
                file_max_bytes: Some(10),
                ..FileLimits::default()
            },
            vec![twenty()],
            "28",
        ),
        (
            FileLimits {
                image_max_bytes: Some(10),
                ..FileLimits::default()
            },
            vec![file("big.png", "image/png", &[b'x'; 20])],
            "28",
        ),
        (
            FileLimits {
                request_max_bytes: Some(30),
                ..FileLimits::default()
            },
            vec![twenty(), twenty()],
            "56",
        ),
    ] {
        let egress = FakeEgress::new();
        let a = anthropic(
            &egress,
            map_limits(MODEL, reads(true, true, false, false), limits),
        );
        let (out, _) = stream(&a, request(MODEL, parts)).await;
        let words = unsupported_words(out);
        assert!(words.contains(size), "names the size {size}: {words}");
        assert!(words.ends_with("Nothing was sent."), "{words}");
        assert!(egress.requests().is_empty(), "zero requests: {limits:?}");
    }
}

// ---------------------------------------------------------- OpenAI cloud

/// An `openai` Account as the app wires it: Bearer from the Keychain entry
/// named by its id, the shipped facts, the Responses API for file parts.
fn openai(egress: &Arc<FakeEgress>, files: BTreeMap<String, FileInputs>) -> OpenAiCompatProvider {
    OpenAiCompatProvider::new(egress.clone(), "openai-main", OPENAI_BASE_URL)
        .with_auth(AuthRef {
            scheme: AuthScheme::Bearer,
            account_id: "openai-main".into(),
        })
        .with_file_inputs(files)
        .with_responses_api(true)
}

fn openai_reads() -> ModelCapabilities {
    reads(true, true, true, false)
}

fn urls(egress: &FakeEgress) -> Vec<String> {
    egress.requests().into_iter().map(|r| r.url).collect()
}

/// Row "OpenAI xlsx" (AC 2): one request to `{base}/responses` with an
/// `input_file` (`filename`, `file_data` a base64 data URL of the xlsx
/// type); none to `/chat/completions`; `store: false`, streaming, the
/// output limit as `max_output_tokens`, the system as `instructions`.
#[tokio::test]
async fn openai_sends_an_xlsx_through_the_responses_api() {
    let egress = FakeEgress::new();
    egress.replay("/responses", "openai_responses/text.sse");
    egress.replay("/chat/completions", "openai/text.sse");
    let o = openai(&egress, map(MODEL, openai_reads()));
    let (out, _) = stream(&o, request(MODEL, vec![xlsx()])).await;
    out.expect("the call streams");

    assert_eq!(urls(&egress), vec![format!("{OPENAI_BASE_URL}/responses")]);
    let req = &egress.requests()[0];
    assert!(req.auth.is_some(), "the Account's key reference");
    let body = body_of(&egress, 0);
    assert_eq!(body["model"], MODEL);
    assert_eq!(body["stream"], true);
    assert_eq!(body["store"], false);
    assert_eq!(body["max_output_tokens"], 256);
    assert!(
        body["instructions"]
            .as_str()
            .is_some_and(|t| t.contains("Answer briefly.")),
        "{body}"
    );
    let files = blocks_of(&body, "input_file");
    assert_eq!(files.len(), 1, "{body}");
    assert_eq!(files[0]["filename"], "sheet.xlsx");
    assert_eq!(
        files[0]["file_data"],
        format!("data:{XLSX};base64,{}", b64(XLSX_BYTES))
    );
    let texts = blocks_of(&body, "input_text");
    assert!(
        texts
            .iter()
            .any(|t| t["text"].as_str() == Some("Name the word in the file.")),
        "the instruction is an input_text: {body}"
    );
    assert!(body.get("messages").is_none(), "no chat body: {body}");
}

/// AC 2 with both parts: an xlsx and a PNG go in one `/responses`
/// request, the PNG as an `input_image` data URL.
#[tokio::test]
async fn openai_sends_an_xlsx_and_a_png_in_one_responses_request() {
    let egress = FakeEgress::new();
    egress.replay("/responses", "openai_responses/text.sse");
    let o = openai(&egress, map(MODEL, openai_reads()));
    let (out, _) = stream(&o, request(MODEL, vec![xlsx(), png()])).await;
    out.expect("the call streams");
    assert_eq!(urls(&egress), vec![format!("{OPENAI_BASE_URL}/responses")]);
    let body = body_of(&egress, 0);
    assert_eq!(blocks_of(&body, "input_file").len(), 1, "{body}");
    let images = blocks_of(&body, "input_image");
    assert_eq!(images.len(), 1, "{body}");
    assert_eq!(
        images[0]["image_url"],
        format!("data:image/png;base64,{}", b64(PNG_BYTES))
    );
    assert_eq!(images[0]["detail"], "auto");
}

/// Row "OpenAI PNG": a PNG alone goes to `/responses` as an
/// `input_image`; a PDF as an `input_file` of `application/pdf`.
#[tokio::test]
async fn openai_sends_a_png_and_a_pdf_through_responses() {
    let egress = FakeEgress::new();
    egress.replay("/responses", "openai_responses/text.sse");
    let o = openai(&egress, map(MODEL, openai_reads()));
    stream(&o, request(MODEL, vec![png()])).await.0.unwrap();
    stream(&o, request(MODEL, vec![pdf()])).await.0.unwrap();
    assert_eq!(
        urls(&egress),
        vec![
            format!("{OPENAI_BASE_URL}/responses"),
            format!("{OPENAI_BASE_URL}/responses")
        ]
    );
    let first = body_of(&egress, 0);
    assert_eq!(
        blocks_of(&first, "input_image")[0]["image_url"],
        format!("data:image/png;base64,{}", b64(PNG_BYTES))
    );
    let second = body_of(&egress, 1);
    let f = &blocks_of(&second, "input_file")[0];
    assert_eq!(f["filename"], "report.pdf");
    assert_eq!(
        f["file_data"],
        format!("data:application/pdf;base64,{}", b64(PDF_BYTES))
    );
}

/// A model whose facts say it reads audio sends a WAV as `input_audio`
/// (`data` the base64, `format` "wav").
#[tokio::test]
async fn openai_sends_audio_as_input_audio_when_the_facts_say_so() {
    let egress = FakeEgress::new();
    egress.replay("/responses", "openai_responses/text.sse");
    let o = openai(&egress, map(MODEL, reads(true, true, true, true)));
    let wav = file("memo.wav", "audio/wav", b"RIFF fixture bytes");
    stream(&o, request(MODEL, vec![wav])).await.0.unwrap();
    let body = body_of(&egress, 0);
    let audio = blocks_of(&body, "input_audio");
    assert_eq!(audio.len(), 1, "{body}");
    assert_eq!(audio[0]["input_audio"]["data"], b64(b"RIFF fixture bytes"));
    assert_eq!(audio[0]["input_audio"]["format"], "wav");
}

/// The facts still gate the Responses path: shipped OpenAI facts say no
/// audio, and an override `reads_office: false` refuses the xlsx; zero
/// requests either way.
#[tokio::test]
async fn openai_refuses_what_the_facts_exclude() {
    let egress = FakeEgress::new();
    egress.replay("/responses", "openai_responses/text.sse");
    let o = openai(&egress, map(MODEL, openai_reads()));
    let wav = file("memo.wav", "audio/wav", b"RIFF");
    unsupported_words(stream(&o, request(MODEL, vec![wav])).await.0);

    let o = openai(&egress, map(MODEL, reads(true, true, false, false)));
    unsupported_words(stream(&o, request(MODEL, vec![xlsx()])).await.0);
    assert!(egress.requests().is_empty(), "zero requests");
}

/// Row "OpenAI no file": a request with no non-text file part (none, or
/// only a plain-text file) keeps Chat Completions, unchanged.
#[tokio::test]
async fn openai_without_a_file_part_keeps_chat_completions() {
    let egress = FakeEgress::new();
    egress.replay("/chat/completions", "openai/text.sse");
    egress.replay("/responses", "openai_responses/text.sse");
    let o = openai(&egress, map(MODEL, openai_reads()));
    stream(&o, request(MODEL, Vec::new())).await.0.unwrap();
    let notes = file("notes.txt", "text/plain", b"a short note");
    stream(&o, request(MODEL, vec![notes])).await.0.unwrap();
    assert_eq!(
        urls(&egress),
        vec![
            format!("{OPENAI_BASE_URL}/chat/completions"),
            format!("{OPENAI_BASE_URL}/chat/completions")
        ]
    );
    let body = body_of(&egress, 0);
    assert!(body.get("messages").is_some(), "a chat body: {body}");
}

/// Without the Responses API (any compatible Account that is not
/// `openai`), an office file or a PDF is refused even when the facts claim
/// it: the compatible API takes images only.
#[tokio::test]
async fn a_compatible_account_without_responses_refuses_office_and_pdf() {
    let egress = FakeEgress::new();
    egress.replay("/chat/completions", "openai/text.sse");
    let o = OpenAiCompatProvider::new(egress.clone(), "remote", "https://remote.example/v1")
        .with_file_inputs(map(MODEL, openai_reads()));
    unsupported_words(stream(&o, request(MODEL, vec![xlsx()])).await.0);
    unsupported_words(stream(&o, request(MODEL, vec![pdf()])).await.0);
    assert!(egress.requests().is_empty(), "zero requests");
}

/// `openai_responses::request_body` maps the conversation: assistant text
/// as `output_text`, a tool call as `function_call`, its result as
/// `function_call_output` (fenced untrusted text), tools as `function`.
#[test]
fn responses_body_maps_history_and_tools() {
    let mut req = request(MODEL, vec![xlsx()]);
    req.tools = vec![ToolSpec {
        name: "lookup_word".into(),
        description: "Looks a word up.".into(),
        input_schema_json: r#"{"type":"object","properties":{"word":{"type":"string"}}}"#.into(),
    }];
    req.messages.push(Message {
        role: Role::Assistant,
        parts: vec![
            Part::AssistantText("Looking it up.".into()),
            Part::ToolCall(ToolCall {
                id: "call_fixture_1".into(),
                name: "lookup_word".into(),
                arguments_json: r#"{"word":"harbour"}"#.into(),
            }),
        ],
    });
    req.messages.push(Message {
        role: Role::User,
        parts: vec![Part::ToolResult {
            call_id: "call_fixture_1".into(),
            content: UntrustedData::text("mcp:dictionary/lookup", "a sheltered port"),
        }],
    });
    let body = am_providers::openai_responses::request_body(&req).expect("a body");

    let tools = body["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["type"], "function");
    assert_eq!(tools[0]["name"], "lookup_word");
    assert_eq!(tools[0]["description"], "Looks a word up.");
    assert_eq!(tools[0]["parameters"]["type"], "object");
    // Review round 1: Responses defaults a function tool to strict; the
    // chat path sends none, so the same tools are not strict here either.
    assert_eq!(tools[0]["strict"], false);

    let out_text = blocks_of(&body, "output_text");
    assert_eq!(out_text.len(), 1, "{body}");
    assert_eq!(out_text[0]["text"], "Looking it up.");
    let calls = blocks_of(&body, "function_call");
    assert_eq!(calls.len(), 1, "{body}");
    assert_eq!(calls[0]["call_id"], "call_fixture_1");
    assert_eq!(calls[0]["name"], "lookup_word");
    assert_eq!(calls[0]["arguments"], r#"{"word":"harbour"}"#);
    let results = blocks_of(&body, "function_call_output");
    assert_eq!(results.len(), 1, "{body}");
    assert_eq!(results[0]["call_id"], "call_fixture_1");
    let output = results[0]["output"].as_str().expect("text output");
    assert!(output.contains("a sheltered port"), "{output}");
    assert!(
        output.contains("mcp:dictionary/lookup"),
        "fenced with its label: {output}"
    );
    assert_eq!(body["store"], json!(false));
    assert_eq!(body["stream"], json!(true));
}

// ------------------------------------------------------- Responses stream

/// Streams the Responses recording `fixture` for a request with an xlsx.
async fn play_responses(fixture: &str) -> (Result<ChatOutcome, ProviderError>, Vec<StreamEvent>) {
    let egress = FakeEgress::new();
    egress.replay("/responses", fixture);
    let o = openai(&egress, map(MODEL, openai_reads()));
    stream(&o, request(MODEL, vec![xlsx()])).await
}

fn texts(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::TextDelta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

/// Row "OpenAI stream": text deltas, the usage from `response.completed`,
/// `EndTurn`.
#[tokio::test]
async fn responses_stream_text_and_usage() {
    let (out, events) = play_responses("openai_responses/text.sse").await;
    let out = out.expect("the stream is read");
    assert_eq!(out.text, "The word is HARBOUR.");
    assert_eq!(texts(&events), "The word is HARBOUR.");
    assert!(out.tool_calls.is_empty());
    assert_eq!(
        out.usage,
        Some(Usage {
            input_tokens: 812,
            output_tokens: 9
        })
    );
    assert_eq!(out.stop, StopReason::EndTurn);
    assert!(
        events.contains(&StreamEvent::Usage(Usage {
            input_tokens: 812,
            output_tokens: 9
        })),
        "the usage is an event: {events:?}"
    );
}

/// Row "OpenAI stream": a function call is one `ToolCall` (its `call_id`
/// the id; the argument deltas are not a second call), `ToolUse`.
#[tokio::test]
async fn responses_stream_a_function_call() {
    let (out, events) = play_responses("openai_responses/tool_call.sse").await;
    let out = out.expect("the stream is read");
    assert_eq!(out.text, "Looking it up.");
    assert_eq!(out.tool_calls.len(), 1, "{:?}", out.tool_calls);
    let call = &out.tool_calls[0];
    assert_eq!(call.id, "call_fixture_1");
    assert_eq!(call.name, "lookup_word");
    let args: Value = serde_json::from_str(&call.arguments_json).unwrap();
    assert_eq!(args, json!({"word": "harbour"}));
    let call_events = events
        .iter()
        .filter(|e| matches!(e, StreamEvent::ToolCall(_)))
        .count();
    assert_eq!(call_events, 1);
    assert_eq!(out.stop, StopReason::ToolUse);
    assert_eq!(
        out.usage,
        Some(Usage {
            input_tokens: 640,
            output_tokens: 21
        })
    );
}

/// Reasoning deltas (summary and text) are `ReasoningDelta` events, never
/// the answer.
#[tokio::test]
async fn responses_stream_keeps_reasoning_apart() {
    let (out, events) = play_responses("openai_responses/reasoning.sse").await;
    let out = out.expect("the stream is read");
    assert_eq!(out.text, "LANTERN");
    assert!(!out.text.contains("REASONING-CANARY"));
    assert!(!texts(&events).contains("REASONING-CANARY"));
    let reasoning = events
        .iter()
        .filter(|e| matches!(e, StreamEvent::ReasoningDelta(_)))
        .count();
    assert_eq!(reasoning, 2, "{events:?}");
    assert!(out.reasoning_chars > 0);
}

/// `response.incomplete` for `max_output_tokens` is `MaxTokens`, with its
/// usage; for `content_filter` it is `Refusal`.
#[tokio::test]
async fn responses_stream_incomplete() {
    let (out, _) = play_responses("openai_responses/incomplete_max_tokens.sse").await;
    let out = out.expect("the stream is read");
    assert_eq!(out.stop, StopReason::MaxTokens);
    assert_eq!(out.text, "The wo");
    assert_eq!(
        out.usage,
        Some(Usage {
            input_tokens: 300,
            output_tokens: 16
        })
    );
    let (out, _) = play_responses("openai_responses/incomplete_content_filter.sse").await;
    assert_eq!(out.expect("the stream is read").stop, StopReason::Refusal);
}

/// A refusal delta ends as a `Refusal`, never as answer text.
#[tokio::test]
async fn responses_stream_a_refusal() {
    let (out, events) = play_responses("openai_responses/refusal.sse").await;
    let out = out.expect("the stream is read");
    assert_eq!(out.stop, StopReason::Refusal);
    assert!(texts(&events).is_empty(), "{events:?}");
}

/// `response.failed` and `error` events are `Protocol`.
#[tokio::test]
async fn responses_stream_failed_and_error_are_protocol() {
    for fixture in ["openai_responses/failed.sse", "openai_responses/error.sse"] {
        let (out, _) = play_responses(fixture).await;
        match out {
            Err(ProviderError::Protocol(words)) => {
                assert!(!words.trim().is_empty(), "{fixture}")
            }
            other => panic!("{fixture}: expected Protocol, got {other:?}"),
        }
    }
}

/// The words of a failed response are redacted: a registered secret in
/// the server's message never reaches the error.
#[tokio::test]
async fn responses_stream_error_words_are_redacted() {
    let canary = "resp-canary-secret-value-2026-12-04";
    am_domain::redaction::register(canary);
    let body = format!(
        "event: error\ndata: {{\"type\":\"error\",\"sequence_number\":0,\"code\":\"invalid_file\",\"message\":\"bad file {canary}\",\"param\":null}}\n\n"
    );
    let egress = FakeEgress::new();
    egress.respond("/responses", FakeResponse::sse(body.into_bytes()));
    let o = openai(&egress, map(MODEL, openai_reads()));
    let (out, _) = stream(&o, request(MODEL, vec![xlsx()])).await;
    match out {
        Err(ProviderError::Protocol(words)) => {
            assert!(!words.contains(canary), "{words}");
            assert!(words.contains(am_domain::redaction::MARKER), "{words}");
        }
        other => panic!("expected Protocol, got {other:?}"),
    }
}

// --------------------------------------------------- compatible (LM Studio)

fn lm_studio(
    egress: &Arc<FakeEgress>,
    files: BTreeMap<String, FileInputs>,
) -> OpenAiCompatProvider {
    egress.replay("/chat/completions", "openai_compat/c1_count_stream.sse");
    OpenAiCompatProvider::lm_studio(egress.clone()).with_file_inputs(files)
}

/// Row "Compatible vision" (AC 3): a model whose facts say `reads_images`
/// gets the PNG as an `image_url` base64 data URL.
#[tokio::test]
async fn lm_studio_sends_a_png_to_a_model_that_reads_images() {
    let egress = FakeEgress::new();
    let l = lm_studio(&egress, map(MODEL, reads(false, true, false, false)));
    stream(&l, request(MODEL, vec![png()])).await.0.unwrap();
    assert_eq!(egress.requests().len(), 1);
    let body = body_of(&egress, 0);
    let images = blocks_of(&body, "image_url");
    assert_eq!(images.len(), 1, "{body}");
    assert_eq!(
        images[0]["image_url"]["url"],
        format!("data:image/png;base64,{}", b64(PNG_BYTES))
    );
}

/// Row "Compatible PDF" (AC 3): a PDF is refused even with an override
/// `reads_pdf: true`; zero requests reach the server.
#[tokio::test]
async fn lm_studio_refuses_a_pdf_even_when_claimed() {
    let egress = FakeEgress::new();
    let l = lm_studio(&egress, map(MODEL, reads(true, true, true, false)));
    let words = unsupported_words(stream(&l, request(MODEL, vec![pdf()])).await.0);
    assert!(words.contains("report.pdf"), "{words}");
    unsupported_words(stream(&l, request(MODEL, vec![xlsx()])).await.0);
    assert!(egress.requests().is_empty(), "zero requests");
}

/// Row "Compatible text-only" (AC 3): a model whose facts say
/// `reads_images: false`, or a model the map does not list, is refused a
/// PNG; zero requests. A listed `false` wins over the spike's
/// `with_vision(true)` default; an unlisted model follows that default.
#[tokio::test]
async fn lm_studio_refuses_a_png_to_a_text_only_model() {
    let egress = FakeEgress::new();
    let l = lm_studio(&egress, map(MODEL, reads(false, false, false, false)));
    unsupported_words(stream(&l, request(MODEL, vec![png()])).await.0);
    unsupported_words(stream(&l, request("unlisted-model", vec![png()])).await.0);
    let l = lm_studio(&egress, map(MODEL, reads(false, false, false, false))).with_vision(true);
    assert_eq!(l.capabilities(MODEL), reads(false, false, false, false));
    unsupported_words(stream(&l, request(MODEL, vec![png()])).await.0);
    assert!(egress.requests().is_empty(), "zero requests");

    stream(&l, request("unlisted-model", vec![png()]))
        .await
        .0
        .expect("an unlisted model keeps the with_vision default");
    assert_eq!(egress.requests().len(), 1);
}

/// Plain text parts stay fenced untrusted text, readable by every model.
#[tokio::test]
async fn lm_studio_sends_a_text_file_to_any_model() {
    let egress = FakeEgress::new();
    let l = lm_studio(&egress, map(MODEL, reads(false, false, false, false)));
    let notes = file("notes.txt", "text/plain", b"NOTE-TEXT a short note");
    stream(&l, request(MODEL, vec![notes])).await.0.unwrap();
    let body = String::from_utf8(egress.requests()[0].body.clone()).unwrap();
    assert!(body.contains("NOTE-TEXT a short note"), "{body}");
}

// ------------------------------------------------------- Ollama native

fn ollama(egress: &Arc<FakeEgress>, files: BTreeMap<String, FileInputs>) -> OllamaNativeProvider {
    egress.replay("/api/chat", "ollama/chat_native_plain.ndjson");
    OllamaNativeProvider::local(egress.clone()).with_file_inputs(files)
}

/// Ollama native follows the same facts rule: a PNG to a model whose facts
/// say `reads_images` goes in the message's `images`; a PDF, even
/// claimed, and a PNG to a text-only or unlisted model are refused with
/// zero requests.
#[tokio::test]
async fn ollama_native_follows_the_facts() {
    let egress = FakeEgress::new();
    let o = ollama(&egress, map(MODEL, reads(true, true, false, false)));
    // A `local-ollama` call goes only with the window am-engine checked
    // (story 4.20); the build gives this request one (plan Build notes).
    let mut checked = request(MODEL, vec![png()]);
    checked.context_window = CheckedWindow::engine_checked(4096);
    stream(&o, checked).await.0.unwrap();
    assert_eq!(egress.requests().len(), 1);
    let body = body_of(&egress, 0);
    let images: Vec<&Value> = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m.get("images"))
        .collect();
    assert_eq!(images.len(), 1, "{body}");
    assert_eq!(images[0], &json!([b64(PNG_BYTES)]));

    unsupported_words(stream(&o, request(MODEL, vec![pdf()])).await.0);
    unsupported_words(stream(&o, request("unlisted-model", vec![png()])).await.0);
    let o = ollama(&egress, map(MODEL, reads(false, false, false, false)));
    unsupported_words(stream(&o, request(MODEL, vec![png()])).await.0);
    assert_eq!(egress.requests().len(), 1, "no refused call went out");
}

// ------------------------------------------------- DR-287: encoded size

/// DR-287 (owner, 2026-12-04): every adapter sends a file part as base64
/// inline (Anthropic `source.data`, Responses and compatible data URLs,
/// Ollama `images`), so each one holds its limits to the encoded size,
/// 4 × ceil(raw / 3). A 76-byte file is under a 100-byte limit raw but 104
/// bytes encoded: refused in words naming the limit and the encoded size,
/// with zero requests. A 72-byte file (96 encoded, just under) is sent.
/// An adapter's name, its egress, the adapter, an over-limit request and a
/// just-under one.
type Case = (
    &'static str,
    Arc<FakeEgress>,
    Box<dyn LlmProvider>,
    ChatRequest,
    ChatRequest,
);

#[tokio::test]
async fn dr_287_every_adapter_holds_limits_to_the_encoded_size() {
    let limit = |field: &str| match field {
        "file" => FileLimits {
            file_max_bytes: Some(100),
            ..FileLimits::default()
        },
        "image" => FileLimits {
            image_max_bytes: Some(100),
            ..FileLimits::default()
        },
        _ => FileLimits {
            request_max_bytes: Some(100),
            ..FileLimits::default()
        },
    };
    for field in ["file", "image", "request"] {
        let png = |n: usize| file("photo.png", "image/png", &vec![b'x'; n]);
        let pdf = |n: usize| file("scan.pdf", "application/pdf", &vec![b'x'; n]);
        let xlsx = |n: usize| file("sheet.xlsx", XLSX, &vec![b'x'; n]);
        let checked = |parts: Vec<Part>| {
            let mut r = request(MODEL, parts);
            r.context_window = CheckedWindow::engine_checked(4096);
            r
        };

        let cases: Vec<Case> = {
            let mut v: Vec<Case> = Vec::new();
            let e = FakeEgress::new();
            let a = anthropic(
                &e,
                map_limits(MODEL, reads(true, true, false, false), limit(field)),
            );
            let (over, under) = if field == "image" {
                (request(MODEL, vec![png(76)]), request(MODEL, vec![png(72)]))
            } else {
                (request(MODEL, vec![pdf(76)]), request(MODEL, vec![pdf(72)]))
            };
            v.push(("anthropic", e, Box::new(a), over, under));

            let e = FakeEgress::new();
            e.replay("/responses", "openai_responses/text.sse");
            let o = openai(&e, map_limits(MODEL, openai_reads(), limit(field)));
            let (over, under) = if field == "image" {
                (request(MODEL, vec![png(76)]), request(MODEL, vec![png(72)]))
            } else {
                (
                    request(MODEL, vec![xlsx(76)]),
                    request(MODEL, vec![xlsx(72)]),
                )
            };
            v.push(("openai responses", e, Box::new(o), over, under));

            let e = FakeEgress::new();
            let l = lm_studio(
                &e,
                map_limits(MODEL, reads(false, true, false, false), limit(field)),
            );
            v.push((
                "compatible",
                e,
                Box::new(l),
                request(MODEL, vec![png(76)]),
                request(MODEL, vec![png(72)]),
            ));

            let e = FakeEgress::new();
            let o = ollama(
                &e,
                map_limits(MODEL, reads(false, true, false, false), limit(field)),
            );
            v.push((
                "ollama native",
                e,
                Box::new(o),
                checked(vec![png(76)]),
                checked(vec![png(72)]),
            ));
            v
        };

        for (name, egress, adapter, over, under) in cases {
            let words = unsupported_words(stream(adapter.as_ref(), over).await.0);
            assert!(
                words.contains("104"),
                "{name} {field}: names the encoded size: {words}"
            );
            assert!(
                words.contains("100"),
                "{name} {field}: names the limit: {words}"
            );
            assert!(
                words.ends_with("Nothing was sent."),
                "{name} {field}: {words}"
            );
            assert!(
                egress.requests().is_empty(),
                "{name} {field}: zero requests"
            );

            stream(adapter.as_ref(), under)
                .await
                .0
                .unwrap_or_else(|e| panic!("{name} {field}: 96 encoded is sent: {e:?}"));
            assert_eq!(egress.requests().len(), 1, "{name} {field}: one request");
        }
    }
}
