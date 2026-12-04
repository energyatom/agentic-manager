//! Epic 3 story 26 (DR-234; AD-5, AD-31): the OpenAI-compatible adapter's
//! odd-reply detection and its `RawStreamSink` call, on recordings under
//! `fixtures/http/` and short streams written here.
//!
//! The API these tests fix (decisions of the tester, 2026-12-01; the plan
//! leaves names to the build):
//!
//! ```text
//! am_domain::RawStreamSink::odd(&self, account: &str, run_id: &str,
//!                               step_id: &str, bytes: &[u8])
//! OpenAiCompatProvider::with_raw_stream(self, sink: Arc<dyn RawStreamSink>) -> Self
//! ```
//!
//! The adapter buffers each call's response body (at most 1 MiB) and, when
//! it ends, calls the sink once if the reply looks odd: a stray `<think>` or
//! `</think>` in the content or the reasoning, the answer repeated two or
//! more times, or an empty answer with no tool call. The sink gets the
//! response bytes only; parsing and the events the sink of the stream sees
//! are unchanged by it. The adapter does not decide which Account or project
//! may save: the caller hands the sink only where it may (`smoke_local.rs`).
//!
//! No network, no real model. Written before the adapter or the port exist.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EgressClient, EgressError, HttpRequest,
    HttpResponse, Instruction, Message, Part, RawStreamSink, Role, StreamEvent,
};
use am_providers::OpenAiCompatProvider;
use am_testkit::{CollectEvents, FakeEgress, FakeResponse};

const BASE: &str = "http://127.0.0.1:11434/v1";
const ACCOUNT: &str = "local-ollama";
const CANARY: &str = "canary-raw-stream-header-8e2b-HDRK";
const PROMPT_WORDS: &str = "a prompt that must never reach a raw file";

struct Never;

impl CancelSignal for Never {
    fn is_cancelled(&self) -> bool {
        false
    }
    fn cancelled(&self) -> BoxFuture<()> {
        Box::pin(std::future::pending())
    }
}

#[derive(Default)]
struct Recorder(Mutex<Vec<(String, Vec<u8>)>>);

impl RawStreamSink for Recorder {
    fn odd(&self, account: &str, _run_id: &str, _step_id: &str, bytes: &[u8]) {
        self.0
            .lock()
            .unwrap()
            .push((account.to_string(), bytes.to_vec()));
    }
}

/// Adds a credential header, as am-net does for a keyed Account.
struct Keyed(Arc<FakeEgress>);

impl EgressClient for Keyed {
    fn send(&self, mut request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        request
            .headers
            .push(("authorization".into(), format!("Bearer {CANARY}")));
        self.0.send(request)
    }
}

fn request() -> ChatRequest {
    ChatRequest {
        model: "qwen3.5:4b".into(),
        system: Vec::new(),
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Instruction(Instruction::authored(PROMPT_WORDS))],
        }],
        tools: Vec::new(),
        max_output_tokens: 256,
        context_window: am_domain::CheckedWindow::no_window_checked(),
    }
}

/// One chunk of an SSE stream: `content` and `reasoning` deltas.
fn chunk(content: &str, reasoning: &str, finish: Option<&str>) -> String {
    let finish = finish.map_or("null".to_string(), |f| format!("\"{f}\""));
    format!(
        "data: {{\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":{},\"reasoning\":{}}},\"finish_reason\":{finish}}}]}}\n\n",
        serde_json_string(content),
        serde_json_string(reasoning)
    )
}

fn serde_json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn stream(chunks: &[String]) -> Vec<u8> {
    let mut body = chunks.concat();
    body.push_str("data: [DONE]\n\n");
    body.into_bytes()
}

struct Played {
    outcome: ChatOutcome,
    events: Vec<StreamEvent>,
    sink: Arc<Recorder>,
}

async fn play_response(response: FakeResponse, with_sink: bool) -> Played {
    let egress = FakeEgress::new();
    egress.respond("/chat/completions", response);
    let sink = Arc::new(Recorder::default());
    let mut adapter = OpenAiCompatProvider::new(Arc::new(Keyed(egress)), ACCOUNT, BASE);
    if with_sink {
        adapter = adapter.with_raw_stream(sink.clone());
    }
    let events = Arc::new(CollectEvents::default());
    let outcome = tokio::time::timeout(
        Duration::from_secs(10),
        am_domain::LlmProvider::stream(&adapter, request(), Arc::new(Never), events.clone()),
    )
    .await
    .expect("the stream ends within 10 s")
    .expect("the stream is read");
    Played {
        outcome,
        events: events.events(),
        sink,
    }
}

async fn play_fixture(fixture: &str, with_sink: bool) -> (Played, Vec<u8>) {
    let bytes = am_testkit::recorded(fixture);
    (
        play_response(FakeResponse::sse(bytes.clone()), with_sink).await,
        bytes,
    )
}

async fn play(chunks: &[String]) -> Played {
    play_response(FakeResponse::sse(stream(chunks)), true).await
}

fn calls(p: &Played) -> Vec<(String, Vec<u8>)> {
    p.sink.0.lock().unwrap().clone()
}

/// The owner's capture of a literal `</think>` in `content` (it holds the
/// answer twice): the sink is called once with the Account's id and the
/// response bytes, as received.
#[tokio::test]
async fn a_stray_close_tag_in_content_calls_the_sink_once_with_the_bytes() {
    let (played, bytes) = play_fixture("ollama/chat_thinking_tag_leak.sse", true).await;

    let calls = calls(&played);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, ACCOUNT);
    assert_eq!(
        String::from_utf8_lossy(&calls[0].1).replace("\r\n", "\n"),
        String::from_utf8_lossy(&bytes).replace("\r\n", "\n"),
        "the response bytes"
    );
}

#[tokio::test]
async fn a_stray_open_tag_in_content_is_odd() {
    let played = play(&[
        chunk("<think>hmm", "", None),
        chunk("one two three", "", Some("stop")),
    ])
    .await;
    assert_eq!(calls(&played).len(), 1);
}

#[tokio::test]
async fn a_stray_tag_in_the_reasoning_is_odd() {
    let played = play(&[
        chunk("", "thinking </think> still thinking", None),
        chunk("one two three", "", Some("stop")),
    ])
    .await;
    assert_eq!(calls(&played).len(), 1);
}

/// An answer that appears two or more times in the content: "one two three"
/// printed three times (2 of 40 live reruns, DR-234).
#[tokio::test]
async fn an_answer_repeated_is_odd() {
    let played = play(&[
        chunk("one two three\n", "", None),
        chunk("one two three\n", "", None),
        chunk("one two three", "", Some("stop")),
    ])
    .await;
    assert_eq!(calls(&played).len(), 1);
}

/// An empty answer and no tool call.
#[tokio::test]
async fn an_empty_answer_is_odd() {
    let played = play(&[chunk("", "some thinking", Some("stop"))]).await;
    assert_eq!(calls(&played).len(), 1);
}

/// Replies that are not odd call nothing: a plain answer, a thinking reply
/// with no tag and no repeat, and a tool call with no text.
#[tokio::test]
async fn replies_that_are_not_odd_call_no_sink() {
    for fixture in [
        "openai/text.sse",
        "ollama/chat_thinking.sse",
        "openai_compat/reasoning.sse",
        "openai/two_tools.sse",
        "openai_compat/two_tools.sse",
    ] {
        let (played, _) = play_fixture(fixture, true).await;
        assert!(calls(&played).is_empty(), "{fixture}");
    }
}

/// Detection changes no parsing: the events and the outcome are the same
/// with the sink and without it.
#[tokio::test]
async fn the_sink_changes_no_events_and_no_outcome() {
    let (with, _) = play_fixture("ollama/chat_thinking_tag_leak.sse", true).await;
    let (without, _) = play_fixture("ollama/chat_thinking_tag_leak.sse", false).await;

    assert_eq!(
        format!("{:?}", with.events),
        format!("{:?}", without.events)
    );
    assert_eq!(
        format!("{:?}", with.outcome),
        format!("{:?}", without.outcome)
    );
    assert!(calls(&without).is_empty());
}

/// The bytes are the response's: the credential header the egress added and
/// the request's own words are not in them.
#[tokio::test]
async fn the_bytes_hold_the_response_only() {
    let (played, _) = play_fixture("ollama/chat_thinking_tag_leak.sse", true).await;

    let calls = calls(&played);
    assert_eq!(calls.len(), 1);
    let text = String::from_utf8_lossy(&calls[0].1);
    assert!(!text.contains(CANARY));
    assert!(!text.contains(PROMPT_WORDS));
    assert!(!text.contains("authorization"));
}

/// The buffer is capped at 1 MiB: a longer odd reply still ends normally and
/// hands the sink at most 1 MiB.
#[tokio::test]
async fn the_buffer_is_capped_at_one_mebibyte() {
    let filler = "x".repeat(1000);
    let mut chunks: Vec<String> = (0..1_600).map(|_| chunk("", &filler, None)).collect();
    chunks.push(chunk("", "", Some("stop")));
    let body = stream(&chunks);
    assert!(body.len() > 1_048_576, "setup: {}", body.len());

    let played = play_response(FakeResponse::sse(body), true).await;

    let calls = calls(&played);
    assert_eq!(calls.len(), 1, "an empty answer is odd");
    assert!(calls[0].1.len() <= 1_048_576, "{} bytes", calls[0].1.len());
    assert!(!calls[0].1.is_empty());
}

/// Review 1 (round 1): a tag split across two deltas is still a stray tag.
#[tokio::test]
async fn a_tag_split_across_deltas_is_odd() {
    let played = play(&[
        chunk("one two three </th", "", None),
        chunk("ink> four", "", Some("stop")),
    ])
    .await;
    assert_eq!(calls(&played).len(), 1);
    let played = play(&[
        chunk("", "thinking </th", None),
        chunk("", "ink> more", None),
        chunk("one two three", "", Some("stop")),
    ])
    .await;
    assert_eq!(calls(&played).len(), 1);
}
