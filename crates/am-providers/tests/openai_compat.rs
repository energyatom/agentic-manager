//! Story 2.3: the one OpenAI-chat-compatible adapter behind `LlmProvider`,
//! on recordings under `fixtures/http/` (written by hand in each provider's
//! stream format; no live capture, no key, no network). One test per adapter
//! row of the story's I/O matrix:
//!
//! - text streams as deltas, with usage (`stream_options.include_usage`), and
//!   the one request goes to `{base_url}/chat/completions`;
//! - two tool calls arrive as two `ToolCall` events with their own ids, names
//!   and arguments, on an OpenAI recording and on a compatible one, and on a
//!   recording whose tool calls carry no `index` (assembled by id, never
//!   merged); one call whose every fragment carries a fresh id stays one
//!   call, and two whole calls numbered the same `index` stay two;
//! - a cancel on a hanging stream returns `Cancelled` within 1 s with no
//!   tool call;
//! - `reasoning_content` deltas stay out of the answer text (spike finding 8);
//!   since story 2.6 they are `ReasoningDelta` events of their own (both
//!   field names), never the answer, a text delta or a tool call.
//!
//! Written before the adapter was changed.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use am_domain::{
    AuthRef, AuthScheme, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, HttpMethod,
    Instruction, LlmProvider, Message, Part, Role, StopReason, StreamEvent, ToolCall, ToolSpec,
    Usage,
};
use am_providers::OpenAiCompatProvider;
use am_testkit::{CollectEvents, FakeEgress, FakeResponse, recorded};
use tokio::sync::watch;

const OPENAI: &str = "https://api.openai.com/v1";
const REMOTE: &str = "https://openrouter.example/api/v1";
const LOOPBACK: &str = "http://127.0.0.1:8080/v1";

/// A cancel signal the test fires by hand.
struct Cancel(watch::Sender<bool>);

impl Cancel {
    fn new() -> Arc<Self> {
        Arc::new(Cancel(watch::channel(false).0))
    }
    fn fire(&self) {
        self.0.send_replace(true);
    }
}

impl CancelSignal for Cancel {
    fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }
    fn cancelled(&self) -> BoxFuture<()> {
        let mut rx = self.0.subscribe();
        Box::pin(async move {
            let _ = rx.wait_for(|c| *c).await;
        })
    }
}

fn tool(name: &str, field: &str) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: format!("The {name} tool."),
        input_schema_json: format!(
            r#"{{"type":"object","properties":{{"{field}":{{"type":"string"}}}},"required":["{field}"]}}"#
        ),
    }
}

/// A request that offers the two tools of the recordings.
fn request(model: &str, prompt: &str) -> ChatRequest {
    ChatRequest {
        model: model.into(),
        system: Vec::new(),
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Instruction(Instruction::authored(prompt))],
        }],
        tools: vec![tool("lookup_word", "word"), tool("count_letters", "text")],
        max_output_tokens: 256,
        context_window: am_domain::CheckedWindow::no_window_checked(),
    }
}

/// The adapter for an Account `account` at `base_url`, as `accounts test`
/// builds it: `Bearer` from the Keychain entry named by the Account's id.
fn adapter(egress: &Arc<FakeEgress>, account: &str, base_url: &str) -> OpenAiCompatProvider {
    OpenAiCompatProvider::new(egress.clone(), account, base_url).with_auth(AuthRef {
        scheme: AuthScheme::Bearer,
        account_id: account.into(),
    })
}

/// Streams `fixture` (byte-exact) from `base_url` and returns the outcome
/// with every event the sink saw.
async fn play(base_url: &str, fixture: &str) -> (ChatOutcome, Vec<StreamEvent>, Arc<FakeEgress>) {
    let egress = FakeEgress::new();
    egress.replay("/chat/completions", fixture);
    let sink = Arc::new(CollectEvents::default());
    let outcome = tokio::time::timeout(
        Duration::from_secs(10),
        adapter(&egress, "acct", base_url).stream(
            request("m", "Look the word up and count its letters."),
            Cancel::new(),
            sink.clone(),
        ),
    )
    .await
    .expect("the stream ends within 10 s")
    .expect("the stream is read");
    (outcome, sink.events(), egress)
}

fn tool_call_events(events: &[StreamEvent]) -> Vec<ToolCall> {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ToolCall(c) => Some(c.clone()),
            _ => None,
        })
        .collect()
}

fn text_deltas(events: &[StreamEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::TextDelta(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn usage_events(events: &[StreamEvent]) -> Vec<Usage> {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Usage(u) => Some(*u),
            _ => None,
        })
        .collect()
}

fn call(id: &str, name: &str, arguments_json: &str) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments_json: arguments_json.into(),
    }
}

/// The one request of a played stream: a POST to `{base_url}/chat/completions`
/// and nowhere else, asking for a stream with usage, carrying a reference to
/// the Account's key and never a key.
fn assert_one_request(egress: &FakeEgress, base_url: &str) {
    let requests = egress.requests();
    assert_eq!(requests.len(), 1, "one request per call");
    let req = &requests[0];
    assert_eq!(req.method, HttpMethod::Post);
    assert_eq!(req.url, format!("{base_url}/chat/completions"));
    assert_eq!(
        req.auth,
        Some(AuthRef {
            scheme: AuthScheme::Bearer,
            account_id: "acct".into()
        })
    );
    assert!(
        req.headers
            .iter()
            .all(|(k, _)| !k.eq_ignore_ascii_case("authorization")),
        "the key is referenced, never carried: {:?}",
        req.headers
    );
    // Story 2.2: the request names its caller, the Account (AD-12).
    assert_eq!(
        req.caller,
        Some(am_domain::net::Caller::Account {
            account: "acct".into(),
            seat: None
        })
    );
    let body: serde_json::Value = serde_json::from_slice(&req.body).expect("a JSON body");
    assert_eq!(body["stream"], true, "{body}");
    assert_eq!(body["stream_options"]["include_usage"], true, "{body}");
    assert_eq!(body["model"], "m", "{body}");
}

// ------------------------------------------------------------------ text

/// Text streams as deltas in order, the outcome holds their concatenation,
/// usage is reported to the sink and in the outcome, and the request went
/// only to `{base_url}/chat/completions`.
#[tokio::test]
async fn openai_text_streams_as_deltas_with_usage() {
    let (outcome, events, egress) = play(OPENAI, "openai/text.sse").await;

    assert_eq!(outcome.text, "one\ntwo\nthree\n");
    let deltas = text_deltas(&events);
    assert!(deltas.len() > 1, "streamed, not buffered: {deltas:?}");
    assert_eq!(deltas.concat(), outcome.text);
    assert_eq!(outcome.stop, StopReason::EndTurn);
    assert!(outcome.tool_calls.is_empty());
    let usage = Usage {
        input_tokens: 24,
        output_tokens: 6,
    };
    assert_eq!(outcome.usage, Some(usage));
    assert_eq!(usage_events(&events), vec![usage], "{events:?}");
    assert_one_request(&egress, OPENAI);
}

// ------------------------------------------------------------- tool calls

/// OpenAI cloud: two tool calls streamed by `index`, each in fragments.
#[tokio::test]
async fn openai_streams_two_tool_calls_with_usage() {
    let (outcome, events, egress) = play(OPENAI, "openai/two_tools.sse").await;

    let expected = vec![
        call("call_fixture_oa_1", "lookup_word", r#"{"word": "otter"}"#),
        call("call_fixture_oa_2", "count_letters", r#"{"text": "otter"}"#),
    ];
    assert_eq!(tool_call_events(&events), expected, "{events:?}");
    assert_eq!(outcome.tool_calls, expected);
    assert_eq!(outcome.stop, StopReason::ToolUse);
    assert_eq!(outcome.text, "");
    let usage = Usage {
        input_tokens: 96,
        output_tokens: 41,
    };
    assert_eq!(outcome.usage, Some(usage));
    assert_eq!(usage_events(&events), vec![usage], "{events:?}");
    assert_one_request(&egress, OPENAI);
}

/// A compatible endpoint, remote and on this Mac: a short text, then two
/// tool calls (the first in fragments, the second whole in one delta).
#[tokio::test]
async fn compatible_streams_two_tool_calls_with_usage() {
    for base_url in [REMOTE, LOOPBACK] {
        let (outcome, events, egress) = play(base_url, "openai_compat/two_tools.sse").await;

        let expected = vec![
            call("call_fixture_c1", "lookup_word", r#"{"word": "heron"}"#),
            call("call_fixture_c2", "count_letters", r#"{"text": "heron"}"#),
        ];
        assert_eq!(
            tool_call_events(&events),
            expected,
            "{base_url}: {events:?}"
        );
        assert_eq!(outcome.tool_calls, expected, "{base_url}");
        assert_eq!(outcome.stop, StopReason::ToolUse, "{base_url}");
        assert_eq!(outcome.text, "Looking both up.", "{base_url}");
        let usage = Usage {
            input_tokens: 203,
            output_tokens: 37,
        };
        assert_eq!(outcome.usage, Some(usage), "{base_url}");
        assert_eq!(usage_events(&events), vec![usage], "{base_url}: {events:?}");
        assert_one_request(&egress, base_url);
    }
}

/// A server that omits `index` on its tool calls: the two calls are told
/// apart by their ids and never merged into one.
#[tokio::test]
async fn tool_calls_without_an_index_are_kept_apart_by_id() {
    let (outcome, events, egress) = play(REMOTE, "openai_compat/two_tools_no_index.sse").await;

    let expected = vec![
        call("call_fixture_n1", "lookup_word", r#"{"word": "wren"}"#),
        call("call_fixture_n2", "count_letters", r#"{"text": "wren"}"#),
    ];
    assert_eq!(
        tool_call_events(&events),
        expected,
        "two calls, not one merged call: {events:?}"
    );
    assert_eq!(outcome.tool_calls, expected);
    assert_eq!(outcome.stop, StopReason::ToolUse);
    let usage = Usage {
        input_tokens: 150,
        output_tokens: 29,
    };
    assert_eq!(outcome.usage, Some(usage));
    assert_eq!(usage_events(&events), vec![usage], "{events:?}");
    assert_one_request(&egress, REMOTE);
}

/// A server that stamps a fresh `id` on every fragment of one tool call
/// (review of story 2.3): the fragments share an `index` and only the first
/// brings the function's name, so they are one call, with the first id and
/// its arguments whole, and never one call per fragment.
#[tokio::test]
async fn a_call_whose_fragments_each_carry_a_fresh_id_is_one_call() {
    let (outcome, events, egress) = play(LOOPBACK, "openai_compat/one_tool_fresh_ids.sse").await;

    let expected = vec![call(
        "call_fixture_f1",
        "lookup_word",
        r#"{"word": "finch"}"#,
    )];
    assert_eq!(
        tool_call_events(&events),
        expected,
        "one call, not one per fragment: {events:?}"
    );
    assert_eq!(outcome.tool_calls, expected);
    assert_eq!(outcome.stop, StopReason::ToolUse);
    let usage = Usage {
        input_tokens: 88,
        output_tokens: 17,
    };
    assert_eq!(outcome.usage, Some(usage));
    assert_eq!(usage_events(&events), vec![usage], "{events:?}");
    assert_one_request(&egress, LOOPBACK);
}

/// A server that numbers every tool call `index` 0 and sends each whole,
/// with its own id and name: a fragment that brings another id and a
/// function name starts another call, so the two are never merged.
#[tokio::test]
async fn two_whole_calls_numbered_the_same_index_are_two_calls() {
    let (outcome, events, egress) = play(REMOTE, "openai_compat/two_tools_same_index.sse").await;

    let expected = vec![
        call("call_fixture_s1", "lookup_word", r#"{"word": "crane"}"#),
        call("call_fixture_s2", "count_letters", r#"{"text": "crane"}"#),
    ];
    assert_eq!(
        tool_call_events(&events),
        expected,
        "two calls, not one merged call: {events:?}"
    );
    assert_eq!(outcome.tool_calls, expected);
    assert_eq!(outcome.stop, StopReason::ToolUse);
    let usage = Usage {
        input_tokens: 120,
        output_tokens: 33,
    };
    assert_eq!(outcome.usage, Some(usage));
    assert_eq!(usage_events(&events), vec![usage], "{events:?}");
    assert_one_request(&egress, REMOTE);
}

/// A server that numbers every tool call `index` 0 and sends each whole
/// with its name but no `id` (second review of story 2.3): a fragment that
/// brings a function name while the call at that index already has one is
/// another call, whatever the ids say, so the two are never merged into one
/// call with their names run together.
#[tokio::test]
async fn two_whole_calls_at_the_same_index_without_ids_are_two_calls() {
    let (outcome, events, egress) =
        play(LOOPBACK, "openai_compat/two_tools_same_index_no_ids.sse").await;

    let expected = vec![
        call("", "lookup_word", r#"{"word": "stork"}"#),
        call("", "count_letters", r#"{"text": "stork"}"#),
    ];
    assert_eq!(
        tool_call_events(&events),
        expected,
        "two calls, not one merged call: {events:?}"
    );
    assert_eq!(outcome.tool_calls, expected);
    assert_eq!(outcome.stop, StopReason::ToolUse);
    let usage = Usage {
        input_tokens: 111,
        output_tokens: 27,
    };
    assert_eq!(outcome.usage, Some(usage));
    assert_eq!(usage_events(&events), vec![usage], "{events:?}");
    assert_one_request(&egress, LOOPBACK);
}

// ---------------------------------------------------------------- cancel

/// The stream stops after both tool calls were streamed but before the
/// server said it had finished, and then hangs. A cancel returns `Cancelled`
/// within 1 s; no tool call is emitted to the sink or returned in the
/// outcome (a call the server never finished is not a call), and the body
/// is dropped.
#[tokio::test]
async fn cancel_on_a_hanging_stream_returns_within_1s_with_no_tool_call() {
    for base_url in [OPENAI, LOOPBACK] {
        let mut hanging = FakeResponse::sse(recorded("openai_compat/two_tools.sse"));
        let finished = hanging
            .chunks
            .iter()
            .position(|c| String::from_utf8_lossy(c).contains(r#""finish_reason":"tool_calls""#))
            .expect("the recording has a finish chunk");
        hanging.chunks.truncate(finished);
        assert!(
            hanging
                .chunks
                .iter()
                .any(|c| String::from_utf8_lossy(c).contains("call_fixture_c2")),
            "both calls are streamed before the hang"
        );
        let egress = FakeEgress::new();
        egress.respond("/chat/completions", hanging.hanging());

        let cancel = Cancel::new();
        let sink = Arc::new(CollectEvents::default());
        let provider = adapter(&egress, "acct", base_url);
        let stream = tokio::spawn(provider.stream(
            request("m", "Look the word up and count its letters."),
            cancel.clone(),
            sink.clone(),
        ));

        // The stream is being read (its text arrived); then everything the
        // server sent has time to arrive before the cancel.
        let waited = Instant::now();
        while text_deltas(&sink.events()).is_empty() {
            assert!(
                waited.elapsed() < Duration::from_secs(10),
                "{base_url}: no text within 10 s"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!stream.is_finished(), "{base_url}: the stream hangs");

        let fired = Instant::now();
        cancel.fire();
        let outcome = tokio::time::timeout(Duration::from_secs(10), stream)
            .await
            .expect("the cancel is not ignored")
            .expect("the stream task ends")
            .expect("a cancel is an outcome, not an error");
        let latency = fired.elapsed();

        assert_eq!(outcome.stop, StopReason::Cancelled, "{base_url}");
        assert!(
            latency < Duration::from_secs(1),
            "{base_url}: stopped in {latency:?}"
        );
        assert!(
            tool_call_events(&sink.events()).is_empty(),
            "{base_url}: no tool call is emitted: {:?}",
            sink.events()
        );
        assert!(
            outcome.tool_calls.is_empty(),
            "{base_url}: no tool call is returned: {:?}",
            outcome.tool_calls
        );
        assert_eq!(outcome.text, "Looking both up.", "{base_url}");
        // The server never reported usage, so the call settles at its
        // reservation (AD-9).
        assert_eq!(outcome.usage, None, "{base_url}");
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(egress.body_dropped(), "{base_url}: the body is dropped");
        assert_eq!(egress.requests().len(), 1, "{base_url}");
    }
}

// ------------------------------------------------------------- reasoning

/// The reasoning text of every `ReasoningDelta` event, in order.
fn reasoning_deltas(events: &[StreamEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ReasoningDelta(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// Every event but the reasoning ones, as text: what may never hold it.
fn not_reasoning(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter(|e| !matches!(e, StreamEvent::ReasoningDelta(_)))
        .map(|e| format!("{e:?}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Story 2.6 (rows 30, 34; Q3, DR-221; supersedes 2.3's
/// `reasoning_deltas_stay_out_of_the_answer_text`, which asserted the
/// thinking reached no event at all): a reasoning model's thinking arrives
/// only as `ReasoningDelta` events, in both field names a compatible server
/// uses (`reasoning_content`, and Ollama's `reasoning`, as the owner's
/// capture holds it). It is never a text delta, never the outcome's text and
/// never in a tool call's arguments; the outcome carries only its length in
/// characters.
#[tokio::test]
async fn reasoning_deltas_are_their_own_events_never_the_answer() {
    // 2.3's hand-written recording (`reasoning_content`).
    let (outcome, events, egress) = play(LOOPBACK, "openai_compat/reasoning.sse").await;
    assert_eq!(outcome.text, "The answer is 4.");
    assert_eq!(text_deltas(&events).concat(), "The answer is 4.");
    let thinking = reasoning_deltas(&events).concat();
    assert_eq!(
        thinking,
        "The question asks for two plus two. Two plus two is four, so I will say 4."
    );
    assert_eq!(outcome.reasoning_chars, thinking.chars().count() as u64);
    for thought in ["The question asks", "two plus two", "so I will say"] {
        assert!(
            !not_reasoning(&events).contains(thought) && !outcome.text.contains(thought),
            "the thinking reached another event or the answer: {events:?}"
        );
    }
    assert_eq!(outcome.stop, StopReason::EndTurn);
    assert!(outcome.tool_calls.is_empty());
    assert_eq!(
        outcome.usage,
        Some(Usage {
            input_tokens: 18,
            output_tokens: 31
        })
    );
    assert_one_request(&egress, LOOPBACK);

    // The owner's Ollama capture (`reasoning`): the answer only.
    let (outcome, events, _) = play(LOOPBACK, "ollama/chat_thinking.sse").await;
    assert_eq!(outcome.text, "one\ntwo\nthree");
    assert_eq!(text_deltas(&events).concat(), "one\ntwo\nthree");
    let thinking = reasoning_deltas(&events).concat();
    assert_eq!(thinking.chars().count(), 1369);
    assert_eq!(outcome.reasoning_chars, 1369);
    assert!(thinking.starts_with("Thinking Process:"), "{thinking:.80}");
    assert!(
        !not_reasoning(&events).contains("Thinking Process"),
        "the thinking reached another event"
    );
    assert_eq!(outcome.stop, StopReason::EndTurn);
    assert!(outcome.tool_calls.is_empty());

    // The derived canary recording: both field names, the canary never in
    // the answer or another event.
    let (outcome, events, _) = play(LOOPBACK, "openai_compat/reasoning_canary.sse").await;
    let canary = "REASONING-CANARY-7f3a";
    assert_eq!(outcome.text, "The answer is 4.");
    let thinking = reasoning_deltas(&events).concat();
    assert_eq!(
        thinking.matches(canary).count(),
        2,
        "both field names are read as reasoning: {thinking}"
    );
    assert_eq!(outcome.reasoning_chars, 120);
    assert!(!outcome.text.contains(canary));
    assert!(!not_reasoning(&events).contains(canary), "{events:?}");
    assert!(!format!("{:?}", outcome.tool_calls).contains(canary));

    // Thinking, then one tool call (row 34): the call is assembled as
    // before, and the thinking reaches neither its arguments nor the text.
    let (outcome, events, _) = play(LOOPBACK, "ollama/chat_thinking_tool.sse").await;
    assert_eq!(
        outcome.tool_calls,
        vec![call("call_4uttu4j7", "lookup_word", r#"{"word":"otter"}"#)]
    );
    assert_eq!(tool_call_events(&events), outcome.tool_calls);
    assert_eq!(outcome.text, "");
    assert!(text_deltas(&events).concat().is_empty());
    assert_eq!(outcome.reasoning_chars, 266);
    let thinking = reasoning_deltas(&events).concat();
    assert_eq!(thinking.chars().count(), 266);
    assert!(
        !outcome.tool_calls[0]
            .arguments_json
            .contains(&thinking[..20])
    );
    assert_eq!(outcome.stop, StopReason::ToolUse);
}

/// Story 2.6 (row 31's input; DR-221): at 64 output tokens the owner's
/// thinking model spent the whole limit thinking: no answer text, the stop
/// is `MaxTokens`, and the outcome says how much it thought.
#[tokio::test]
async fn a_reply_cut_while_thinking_has_no_answer_text() {
    let (outcome, events, _) = play(LOOPBACK, "ollama/chat_thinking_cut.sse").await;
    assert_eq!(outcome.text, "");
    assert!(text_deltas(&events).concat().is_empty(), "{events:?}");
    assert_eq!(outcome.stop, StopReason::MaxTokens);
    assert_eq!(outcome.reasoning_chars, 229);
    assert_eq!(reasoning_deltas(&events).concat().chars().count(), 229);
    assert!(outcome.tool_calls.is_empty());
    assert_eq!(
        outcome.usage,
        Some(Usage {
            input_tokens: 27,
            output_tokens: 64
        })
    );
}

/// Story 2.6 (row 12, Q1's switch rules): a compatible server's
/// `finish_reason: content_filter` is a model refusal, never an end of turn.
#[tokio::test]
async fn content_filter_is_a_refusal() {
    let egress = FakeEgress::new();
    egress.respond(
        "/chat/completions",
        FakeResponse::sse(
            concat!(
                "data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"I \"},\"finish_reason\":null}]}\n\n",
                "data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"content_filter\"}]}\n\n",
                "data: [DONE]\n\n"
            )
            .as_bytes()
            .to_vec(),
        ),
    );
    let outcome = adapter(&egress, "acct", LOOPBACK)
        .stream(
            request("m", "Say something."),
            Cancel::new(),
            Arc::new(CollectEvents::default()),
        )
        .await
        .expect("the stream is read");
    assert_eq!(outcome.stop, StopReason::Refusal);
    assert!(outcome.tool_calls.is_empty());
    assert_eq!(outcome.reasoning_chars, 0);
}

/// Story 2.6 (row 29; AD-12 "each request carries its seat and Account"):
/// a run's provider is built `with_seat`, and every request then names the
/// seat beside the Account; `accounts test` builds none, so `seat: None`.
#[tokio::test]
async fn a_run_request_carries_its_seat() {
    for (seat, want) in [(Some("alpha"), Some("alpha".to_string())), (None, None)] {
        let egress = FakeEgress::new();
        egress.replay("/chat/completions", "ollama/chat_thinking.sse");
        let mut provider =
            OpenAiCompatProvider::new(egress.clone(), "local-ollama", "http://127.0.0.1:11434/v1");
        if let Some(seat) = seat {
            provider = provider.with_seat(seat);
        }
        provider
            .stream(
                request("qwen3.5:4b", "Count to three."),
                Cancel::new(),
                Arc::new(CollectEvents::default()),
            )
            .await
            .expect("the stream is read");
        let requests = egress.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].url,
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        assert_eq!(
            requests[0].caller,
            Some(am_domain::net::Caller::Account {
                account: "local-ollama".into(),
                seat: want.clone()
            }),
            "seat {seat:?}"
        );
        assert_eq!(
            requests[0].auth, None,
            "a reserved Account sends no credential"
        );
    }
}

/// Review round 1, W3 (C4): a server that sends the same thinking under
/// both field names in one delta (`reasoning_content` and `reasoning`) has
/// it read once: the first field present is the delta's reasoning, so it is
/// one `ReasoningDelta` and counted once.
#[tokio::test]
async fn a_delta_with_both_reasoning_fields_is_read_once() {
    let egress = FakeEgress::new();
    egress.respond(
        "/chat/completions",
        FakeResponse::sse(
            concat!(
                "data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\",\"reasoning_content\":\"Two plus two.\",\"reasoning\":\"Two plus two.\"},\"finish_reason\":null}]}\n\n",
                "data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"4\"},\"finish_reason\":null}]}\n\n",
                "data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n"
            )
            .as_bytes()
            .to_vec(),
        ),
    );
    let events = Arc::new(CollectEvents::default());
    let outcome = adapter(&egress, "acct", LOOPBACK)
        .stream(request("m", "Two plus two?"), Cancel::new(), events.clone())
        .await
        .expect("the stream is read");
    assert_eq!(outcome.text, "4");
    let reasoning: Vec<String> = events
        .events()
        .into_iter()
        .filter_map(|e| match e {
            StreamEvent::ReasoningDelta(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(
        reasoning,
        vec!["Two plus two.".to_string()],
        "one reasoning event for the one delta"
    );
    assert_eq!(
        outcome.reasoning_chars,
        "Two plus two.".chars().count() as u64,
        "counted once"
    );
}

// ------------------------- story 2.6 review: a leaked `</think>` (owner, 2026-12-01)

/// One compatible-stream event with `delta` and `finish_reason`.
fn chunk(delta: &str, finish: &str) -> String {
    format!(
        "data: {{\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"m\",\"choices\":[{{\"index\":0,\"delta\":{delta},\"finish_reason\":{finish}}}]}}\n\n"
    )
}

/// Streams the events `deltas` (each a JSON `delta`), the last one ending
/// the turn with `stop`, then usage 5 in / 9 out.
async fn play_deltas(deltas: &[&str]) -> (ChatOutcome, Vec<StreamEvent>) {
    let mut body = String::new();
    for (n, delta) in deltas.iter().enumerate() {
        let finish = if n + 1 == deltas.len() {
            "\"stop\""
        } else {
            "null"
        };
        body.push_str(&chunk(delta, finish));
    }
    body.push_str("data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"m\",\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":9,\"total_tokens\":14}}\n\n");
    body.push_str("data: [DONE]\n\n");
    let egress = FakeEgress::new();
    egress.respond("/chat/completions", FakeResponse::sse(body.into_bytes()));
    let sink = Arc::new(CollectEvents::default());
    let outcome = adapter(&egress, "acct", LOOPBACK)
        .stream(request("m", "Count."), Cancel::new(), sink.clone())
        .await
        .expect("the stream is read");
    (outcome, sink.events())
}

/// The owner's live capture (2026-12-01, `ollama/chat_thinking_tag_leak.sse`):
/// after 788 characters of `reasoning`, Ollama sent `one\ntwo\nthree\n`, a
/// literal `</think>`, then the answer, all as `content`. Thinking was on,
/// so the text before the first tag is thinking: a `ReasoningDelta`, counted
/// in `reasoning_chars` (788 + 14), never a text delta or the answer; the
/// tag is in no event; the answer is what follows it, its leading blank
/// lines dropped. The usage is the server's (235 output tokens, thinking
/// included).
#[tokio::test]
async fn a_leaked_think_tag_splits_thinking_from_the_answer() {
    let (outcome, events, _) = play(LOOPBACK, "ollama/chat_thinking_tag_leak.sse").await;
    assert_eq!(outcome.text, "one\ntwo\nthree");
    assert_eq!(text_deltas(&events).concat(), "one\ntwo\nthree");
    assert!(
        !format!("{events:?}").contains("</think>"),
        "the tag reached an event: {events:?}"
    );
    let thinking = reasoning_deltas(&events).concat();
    assert_eq!(thinking.chars().count(), 802);
    assert!(thinking.ends_with("one\ntwo\nthree\n"), "{thinking}");
    assert_eq!(outcome.reasoning_chars, 802);
    assert_eq!(outcome.stop, StopReason::EndTurn);
    assert!(outcome.tool_calls.is_empty());
    assert_eq!(
        outcome.usage,
        Some(Usage {
            input_tokens: 27,
            output_tokens: 235
        })
    );
}

/// The tag split across two deltas is still found; a later stray
/// `</think>` is removed from the answer too (owner, 2026-12-01).
#[tokio::test]
async fn a_think_tag_split_across_deltas_is_found_and_later_tags_are_removed() {
    let (outcome, events) = play_deltas(&[
        r#"{"role":"assistant","reasoning":"plan"}"#,
        r#"{"content":"draft</thi"}"#,
        r#"{"content":"nk>\nfinal "}"#,
        r#"{"content":"a</think>b"}"#,
    ])
    .await;
    assert_eq!(outcome.text, "final ab");
    assert_eq!(text_deltas(&events).concat(), "final ab");
    assert_eq!(reasoning_deltas(&events).concat(), "plandraft");
    assert_eq!(outcome.reasoning_chars, 9);
}

/// Thinking off (no reasoning in the stream): a `</think>` in the content
/// is the model's answer and is left as it is.
#[tokio::test]
async fn without_thinking_a_think_tag_is_left_in_the_answer() {
    let (outcome, events) = play_deltas(&[
        r#"{"role":"assistant","content":"a "}"#,
        r#"{"content":"</think> b"}"#,
    ])
    .await;
    assert_eq!(outcome.text, "a </think> b");
    assert_eq!(text_deltas(&events).concat(), "a </think> b");
    assert_eq!(outcome.reasoning_chars, 0);
    assert!(reasoning_deltas(&events).is_empty());
}

/// Nothing after the tag: the answer is empty (the engine and `accounts
/// test` then fail in words), and all of the content was thinking.
#[tokio::test]
async fn a_think_tag_with_nothing_after_it_leaves_no_answer() {
    let (outcome, events) = play_deltas(&[
        r#"{"role":"assistant","reasoning":"plan"}"#,
        r#"{"content":"draft</think>\n\n"}"#,
    ])
    .await;
    assert_eq!(outcome.text, "");
    assert!(text_deltas(&events).concat().is_empty(), "{events:?}");
    assert_eq!(outcome.reasoning_chars, 9);
    assert_eq!(outcome.stop, StopReason::EndTurn);
    assert_eq!(
        outcome.usage,
        Some(Usage {
            input_tokens: 5,
            output_tokens: 9
        })
    );
}

/// Thinking on, no tag: the content is the answer, unchanged.
#[tokio::test]
async fn thinking_without_a_tag_keeps_the_whole_answer() {
    let (outcome, events) = play_deltas(&[
        r#"{"role":"assistant","reasoning":"plan"}"#,
        r#"{"content":"one\n"}"#,
        r#"{"content":"two"}"#,
    ])
    .await;
    assert_eq!(outcome.text, "one\ntwo");
    assert_eq!(text_deltas(&events).concat(), "one\ntwo");
    assert_eq!(outcome.reasoning_chars, 4);
}

/// Run 6 of the owner's live reruns (2026-12-01,
/// `ollama/chat_thinking_tag_leak_twice.sse`): leaked thinking, `</think>`,
/// the answer, then a second, stray `</think>`. The answer is the three
/// words only; no tag reaches an event; the leaked 13 characters are
/// thinking (692 + 13); the usage is the server's.
#[tokio::test]
async fn a_second_stray_think_tag_is_removed_from_the_answer() {
    let (outcome, events, _) = play(LOOPBACK, "ollama/chat_thinking_tag_leak_twice.sse").await;
    assert_eq!(outcome.text, "One\nTwo\nThree");
    assert_eq!(text_deltas(&events).concat(), "One\nTwo\nThree");
    assert!(!format!("{events:?}").contains("think>"), "{events:?}");
    assert_eq!(outcome.reasoning_chars, 705);
    assert_eq!(
        outcome.usage,
        Some(Usage {
            input_tokens: 27,
            output_tokens: 223
        })
    );
    assert_eq!(outcome.stop, StopReason::EndTurn);
}

/// A `<think>…</think>` block inside a thinking-enabled answer is thinking,
/// whether or not a leaked `</think>` came first.
#[tokio::test]
async fn a_think_block_inside_the_answer_is_thinking() {
    let (outcome, events) = play_deltas(&[
        r#"{"role":"assistant","reasoning":"plan"}"#,
        r#"{"content":"a <thi"}"#,
        r#"{"content":"nk>hidden</think>b"}"#,
    ])
    .await;
    assert_eq!(outcome.text, "a b");
    assert_eq!(text_deltas(&events).concat(), "a b");
    assert_eq!(reasoning_deltas(&events).concat(), "planhidden");
    assert_eq!(outcome.reasoning_chars, 10);

    let (outcome, events) = play_deltas(&[
        r#"{"role":"assistant","reasoning":"plan"}"#,
        r#"{"content":"lead</think>ans<think>y</think>end</think>"}"#,
    ])
    .await;
    assert_eq!(outcome.text, "ansend");
    assert_eq!(reasoning_deltas(&events).concat(), "planleady");
    assert_eq!(outcome.reasoning_chars, 9);
    assert!(!format!("{events:?}").contains("think>"), "{events:?}");
}

/// Thinking off: `<think>` blocks and tags are the model's text, unchanged.
#[tokio::test]
async fn without_thinking_think_blocks_are_left_in_the_answer() {
    let (outcome, _) =
        play_deltas(&[r#"{"role":"assistant","content":"a<think>b</think>c</think>"}"#]).await;
    assert_eq!(outcome.text, "a<think>b</think>c</think>");
    assert_eq!(outcome.reasoning_chars, 0);
}

/// Nothing left once blocks and tags are cleaned: no answer text (the
/// engine and `accounts test` then fail in words); usage untouched.
#[tokio::test]
async fn an_answer_that_is_only_think_blocks_and_tags_is_empty() {
    let (outcome, events) = play_deltas(&[
        r#"{"role":"assistant","reasoning":"plan"}"#,
        r#"{"content":"<think>x</think>\n</think>\n"}"#,
    ])
    .await;
    assert_eq!(outcome.text, "");
    assert!(text_deltas(&events).concat().is_empty(), "{events:?}");
    assert_eq!(outcome.reasoning_chars, 5);
    assert_eq!(
        outcome.usage,
        Some(Usage {
            input_tokens: 5,
            output_tokens: 9
        })
    );
}

/// Review of the cleanup (2026-12-01): tags are read left to right. Only a
/// `</think>` before any `<think>` marks leaked thinking, so a stray tag
/// after a block never swallows the answer; thinking keeps its order; an
/// unclosed `<think>` runs to the end of the reply as thinking.
#[tokio::test]
async fn think_tags_are_read_in_order() {
    let (outcome, events) = play_deltas(&[
        r#"{"role":"assistant","reasoning":"plan"}"#,
        r#"{"content":"Answer <think>n</think> more</think>"}"#,
    ])
    .await;
    assert_eq!(outcome.text, "Answer  more");
    assert_eq!(reasoning_deltas(&events).concat(), "plann");

    let (outcome, events) = play_deltas(&[
        r#"{"role":"assistant","reasoning":"plan"}"#,
        r#"{"content":"lead</think>x<think>y</think>z"}"#,
    ])
    .await;
    assert_eq!(outcome.text, "xz");
    assert_eq!(reasoning_deltas(&events).concat(), "planleady");

    let (outcome, events) = play_deltas(&[
        r#"{"role":"assistant","reasoning":"plan"}"#,
        r#"{"content":"ok <think>half"}"#,
    ])
    .await;
    assert_eq!(outcome.text, "ok");
    assert_eq!(reasoning_deltas(&events).concat(), "planhalf");
    assert_eq!(outcome.reasoning_chars, 8);
    assert!(!format!("{events:?}").contains("think>"), "{events:?}");
}
