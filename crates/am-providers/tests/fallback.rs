//! Story 2.6 (R3, AD-19; owner Q1(a), 2026-11-30): the fallback wrapper,
//! `am_providers::fallback::FallbackProvider`, on am-testkit's `FakeLlm` and
//! a small scripted provider defined here for the outcomes `FakeLlm` cannot
//! give (a refusal, a cut reply, a cancel, a file the model cannot read).
//! No network, no key. Built and tested here; `agentic run` calls only the
//! seat's own model until epic 3 story 8 wires the chain into the engine.
//!
//! The switch rules (Q1):
//! - switch on a provider error, on the wrapper's own per-call time limit
//!   when one is set, and on a model refusal (`StopReason::Refusal`);
//! - never on `Unsupported` (no byte was sent, and a switch would send the
//!   file to a model the owner did not pick for it, AD-30, AD-31), never on
//!   a cancel and never on a reply cut at `max_tokens`;
//! - each switch writes one `model.fallback_used` entry: actor as given,
//!   target the seat, outcome `switched`, args exactly `from_account`,
//!   `from_model`, `to_account`, `to_model`, `reason` (`error`, `timeout`
//!   or `refusal`) and `words` (redacted, one line, at most 300
//!   characters); never the prompt, the reply or the reasoning (AD-25).
//!
//! Written before `am_providers::fallback` exists (tester, 2026-11-30).
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use am_domain::{
    Actor, AuditEvent, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EventSink, Instruction,
    LlmProvider, Message, ModelCapabilities, Part, ProviderError, Role, StopReason, StreamEvent,
};
use am_providers::fallback::{FALLBACK_USED, FallbackLink, FallbackProvider};
use am_testkit::{CollectAudit, CollectEvents, FakeLlm, ScriptedTurn};

const SEAT: &str = "alpha";
const PROMPT: &str = "Count from one to three, prompt-fragment-5e1d.";

struct NeverCancel;

impl CancelSignal for NeverCancel {
    fn is_cancelled(&self) -> bool {
        false
    }
    fn cancelled(&self) -> BoxFuture<()> {
        Box::pin(std::future::pending())
    }
}

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

fn request() -> ChatRequest {
    ChatRequest {
        model: "seat-model".into(),
        system: vec![Instruction::authored("Answer briefly.")],
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Instruction(Instruction::authored(PROMPT))],
        }],
        tools: Vec::new(),
        max_output_tokens: 256,
    }
}

fn link(account: &str, model: &str, provider: Arc<dyn LlmProvider>) -> FallbackLink {
    FallbackLink {
        account: account.into(),
        model: model.into(),
        provider,
    }
}

fn http_500() -> ProviderError {
    ProviderError::Http {
        status: 500,
        body: "internal error".into(),
    }
}

fn outcome(text: &str, stop: StopReason) -> ChatOutcome {
    ChatOutcome {
        text: text.into(),
        tool_calls: Vec::new(),
        usage: None,
        stop,
        reasoning_chars: 0,
    }
}

/// One scripted answer of [`Scripted`]: events it streams first, then the
/// result.
struct Answer {
    events: Vec<StreamEvent>,
    result: Result<ChatOutcome, ProviderError>,
}

fn answer(result: Result<ChatOutcome, ProviderError>) -> Answer {
    Answer {
        events: Vec::new(),
        result,
    }
}

impl Clone for Answer {
    fn clone(&self) -> Self {
        Answer {
            events: self.events.clone(),
            result: match &self.result {
                Ok(o) => Ok(o.clone()),
                Err(e) => Err(copy(e)),
            },
        }
    }
}

/// `ProviderError` is not `Clone`; copy the variants these tests use.
fn copy(e: &ProviderError) -> ProviderError {
    match e {
        ProviderError::Unsupported {
            media_type,
            model,
            message,
        } => ProviderError::Unsupported {
            media_type: media_type.clone(),
            model: model.clone(),
            message: message.clone(),
        },
        ProviderError::Egress(m) => ProviderError::Egress(m.clone()),
        ProviderError::Http { status, body } => ProviderError::Http {
            status: *status,
            body: body.clone(),
        },
        ProviderError::Protocol(m) => ProviderError::Protocol(m.clone()),
    }
}

/// A provider that streams its events and returns its one scripted result
/// on every call, recording each request.
struct Scripted {
    answer: Answer,
    requests: Mutex<Vec<ChatRequest>>,
}

impl Scripted {
    fn new(answer: Answer) -> Arc<Scripted> {
        Arc::new(Scripted {
            answer,
            requests: Mutex::new(Vec::new()),
        })
    }
    fn calls(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

impl LlmProvider for Scripted {
    fn account_id(&self) -> String {
        "scripted".into()
    }
    fn capabilities(&self, _model: &str) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    fn check_file_parts(&self, _request: &ChatRequest) -> Result<(), ProviderError> {
        Ok(())
    }
    fn stream(
        &self,
        request: ChatRequest,
        _cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        self.requests.lock().unwrap().push(request);
        let events = self.answer.events.clone();
        let result = match &self.answer.result {
            Ok(o) => Ok(o.clone()),
            Err(e) => Err(copy(e)),
        };
        Box::pin(async move {
            for e in events {
                sink.on_event(e);
            }
            result
        })
    }
}

async fn stream(wrapper: &FallbackProvider) -> Result<ChatOutcome, ProviderError> {
    tokio::time::timeout(
        Duration::from_secs(10),
        wrapper.stream(
            request(),
            Arc::new(NeverCancel),
            Arc::new(CollectEvents::default()),
        ),
    )
    .await
    .expect("the wrapper answers within 10 s")
}

fn args(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// The entry's args without `words`, and its `words`.
fn split(event: &AuditEvent) -> (BTreeMap<String, String>, String) {
    let mut args = event.args.clone();
    let words = args.remove("words").expect("the entry has its words");
    (args, words)
}

fn assert_entry(event: &AuditEvent, from: (&str, &str), to: (&str, &str), reason: &str) {
    assert_eq!(event.action, FALLBACK_USED);
    assert_eq!(FALLBACK_USED, "model.fallback_used");
    assert_eq!(event.actor, engine());
    assert_eq!(event.target, SEAT, "the target is the seat");
    assert_eq!(event.outcome, "switched");
    assert_eq!(event.hash, None);
    let (rest, words) = split(event);
    assert_eq!(
        rest,
        args(&[
            ("from_account", from.0),
            ("from_model", from.1),
            ("to_account", to.0),
            ("to_model", to.1),
            ("reason", reason),
        ]),
        "exactly the pinned args"
    );
    assert!(!words.is_empty(), "the words say why");
    assert!(!words.contains('\n') && !words.contains('\r'), "{words:?}");
    assert!(words.chars().count() <= 300, "{words:?}");
}

// ------------------------------------------------------------------ row 10

/// Row 10 (ticket verify): link 1 fails with HTTP 500; link 2 is called with
/// the same request, its model set to the fallback's; the outcome is link
/// 2's; one `model.fallback_used` entry with `reason: error`.
#[tokio::test]
async fn an_error_switches_to_the_fallback_and_is_audited() {
    let first = Arc::new(FakeLlm::new(vec![ScriptedTurn::fail(http_500())]));
    let second = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("ok").usage(5, 1)]));
    let audit = CollectAudit::new();
    let wrapper = FallbackProvider::new(
        vec![
            link("local-ollama", "qwen3.5:4b", first.clone()),
            link("local-lmstudio", "gpt-oss-20b", second.clone()),
        ],
        audit.clone(),
        engine(),
        SEAT,
    );
    assert_eq!(wrapper.account_id(), "local-ollama", "the first link's");

    let out = stream(&wrapper).await.expect("the fallback answers");
    assert_eq!(out.text, "ok");
    assert_eq!(out.stop, StopReason::EndTurn);

    assert_eq!(first.calls(), 1);
    assert_eq!(second.calls(), 1);
    let sent_first = first.requests()[0].clone();
    let sent_second = second.requests()[0].clone();
    assert_eq!(sent_first.model, "qwen3.5:4b", "each link names its model");
    assert_eq!(sent_second.model, "gpt-oss-20b");
    assert_eq!(
        ChatRequest {
            model: request().model,
            ..sent_second
        },
        request(),
        "the fallback gets the same request but for its model"
    );

    let events = audit.events();
    assert_eq!(events.len(), 1, "one switch, one entry: {events:?}");
    assert_entry(
        &events[0],
        ("local-ollama", "qwen3.5:4b"),
        ("local-lmstudio", "gpt-oss-20b"),
        "error",
    );
    assert!(
        split(&events[0]).1.contains("500"),
        "the words name the failure: {:?}",
        events[0].args
    );
}

// --------------------------------------------------------------- rows 11, 12

/// Row 11: with a per-call limit of 50 ms, a link that never answers is
/// dropped at the limit and link 2 answers (`reason: timeout`). Row 12: a
/// model refusal (`StopReason::Refusal`) switches (`reason: refusal`).
#[tokio::test]
async fn a_timeout_or_a_refusal_switches() {
    // Timeout.
    let hanging = Arc::new(FakeLlm::new(vec![ScriptedTurn::hang()]));
    let second = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("ok")]));
    let audit = CollectAudit::new();
    let wrapper = FallbackProvider::new(
        vec![
            link("local-ollama", "qwen3.5:4b", hanging.clone()),
            link("local-lmstudio", "gpt-oss-20b", second.clone()),
        ],
        audit.clone(),
        engine(),
        SEAT,
    )
    .with_per_call_limit(Duration::from_millis(50));
    let started = Instant::now();
    let out = stream(&wrapper).await.expect("the fallback answers");
    assert_eq!(out.text, "ok");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the hanging link is dropped at its limit, not waited out: {:?}",
        started.elapsed()
    );
    assert_eq!(hanging.calls(), 1);
    assert_eq!(second.calls(), 1);
    let events = audit.events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_entry(
        &events[0],
        ("local-ollama", "qwen3.5:4b"),
        ("local-lmstudio", "gpt-oss-20b"),
        "timeout",
    );

    // Refusal.
    let refusing = Scripted::new(answer(Ok(outcome("", StopReason::Refusal))));
    let second = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("ok")]));
    let audit = CollectAudit::new();
    let wrapper = FallbackProvider::new(
        vec![
            link("anthropic", "claude-haiku-5-5", refusing.clone()),
            link("local-ollama", "qwen3.5:4b", second.clone()),
        ],
        audit.clone(),
        engine(),
        SEAT,
    );
    let out = stream(&wrapper).await.expect("the fallback answers");
    assert_eq!(out.text, "ok");
    assert_eq!(refusing.calls(), 1);
    assert_eq!(second.calls(), 1);
    let events = audit.events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_entry(
        &events[0],
        ("anthropic", "claude-haiku-5-5"),
        ("local-ollama", "qwen3.5:4b"),
        "refusal",
    );
}

// ------------------------------------------------------------------ row 13

/// Row 13: every link fails: the last error is returned, with one entry per
/// switch (two) and none for the last failure.
#[tokio::test]
async fn when_every_link_fails_the_last_error_returns() {
    let one = Arc::new(FakeLlm::new(vec![ScriptedTurn::fail(http_500())]));
    let two = Arc::new(FakeLlm::new(vec![ScriptedTurn::fail(
        ProviderError::Egress("connection refused".into()),
    )]));
    let three = Arc::new(FakeLlm::new(vec![ScriptedTurn::fail(
        ProviderError::Http {
            status: 503,
            body: "the last one".into(),
        },
    )]));
    let audit = CollectAudit::new();
    let wrapper = FallbackProvider::new(
        vec![
            link("local-ollama", "qwen3.5:4b", one.clone()),
            link("local-lmstudio", "gpt-oss-20b", two.clone()),
            link("anthropic", "claude-haiku-5-5", three.clone()),
        ],
        audit.clone(),
        engine(),
        SEAT,
    );
    let err = stream(&wrapper).await.expect_err("every link failed");
    assert_eq!(
        err,
        ProviderError::Http {
            status: 503,
            body: "the last one".into()
        },
        "the last link's error"
    );
    assert_eq!((one.calls(), two.calls(), three.calls()), (1, 1, 1));
    let events = audit.events();
    assert_eq!(events.len(), 2, "one per switch: {events:?}");
    assert_entry(
        &events[0],
        ("local-ollama", "qwen3.5:4b"),
        ("local-lmstudio", "gpt-oss-20b"),
        "error",
    );
    assert_entry(
        &events[1],
        ("local-lmstudio", "gpt-oss-20b"),
        ("anthropic", "claude-haiku-5-5"),
        "error",
    );
}

// --------------------------------------------------------------- rows 14, 15

/// Rows 14, 15: `Unsupported` (a file the model cannot read, nothing sent),
/// a cancel and a reply cut at `max_tokens` are returned as they are: link 2
/// is never called and nothing is audited.
#[tokio::test]
async fn unsupported_cancel_and_cut_never_switch() {
    let cases: Vec<(&str, Answer)> = vec![
        (
            "unsupported",
            answer(Err(ProviderError::unsupported(
                "report.pdf",
                "application/pdf",
                "qwen3.5:4b",
            ))),
        ),
        ("cancelled", answer(Ok(outcome("", StopReason::Cancelled)))),
        (
            "cut at max_tokens",
            answer(Ok(outcome("one\ntw", StopReason::MaxTokens))),
        ),
    ];
    for (case, first_answer) in cases {
        let expected = first_answer.result.as_ref().map(Clone::clone).map_err(copy);
        let first = Scripted::new(first_answer);
        let second = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("ok")]));
        let audit = CollectAudit::new();
        let wrapper = FallbackProvider::new(
            vec![
                link("local-ollama", "qwen3.5:4b", first.clone()),
                link("local-lmstudio", "gpt-oss-20b", second.clone()),
            ],
            audit.clone(),
            engine(),
            SEAT,
        );
        let got = stream(&wrapper).await;
        assert_eq!(got, expected, "{case}: returned as it is");
        assert_eq!(first.calls(), 1, "{case}");
        assert_eq!(second.calls(), 0, "{case}: the fallback is never called");
        assert!(audit.events().is_empty(), "{case}: nothing is audited");
    }
}

// ------------------------------------------------------------------ row 16

/// Row 16 (AD-25): the entry holds no content. Link 1 streams some reasoning
/// and some reply, then fails with an error whose body holds a registered
/// canary key and a fragment of the prompt: the words are redacted (no
/// canary), name the failure without the body, and hold no prompt, reply or
/// reasoning text; no other arg does either.
#[tokio::test]
async fn the_audit_entry_holds_no_content() {
    let canary = "sk-canary-fallback-entry-9d41c7a2e8b05f36";
    am_domain::redaction::register(canary);
    let body = format!(
        "{{\"error\":\"bad key {canary} for the request: {PROMPT}\"}}\nsecond line of the body"
    );
    let first = Scripted::new(Answer {
        events: vec![
            StreamEvent::ReasoningDelta("reasoning-fragment-3c7e".into()),
            StreamEvent::TextDelta("reply-fragment-8b2a".into()),
        ],
        result: Err(ProviderError::Http { status: 401, body }),
    });
    let second = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("ok")]));
    let audit = CollectAudit::new();
    let wrapper = FallbackProvider::new(
        vec![
            link("local-ollama", "qwen3.5:4b", first.clone()),
            link("local-lmstudio", "gpt-oss-20b", second.clone()),
        ],
        audit.clone(),
        engine(),
        SEAT,
    );
    let out = stream(&wrapper).await.expect("the fallback answers");
    assert_eq!(out.text, "ok");
    let events = audit.events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_entry(
        &events[0],
        ("local-ollama", "qwen3.5:4b"),
        ("local-lmstudio", "gpt-oss-20b"),
        "error",
    );
    let (_, words) = split(&events[0]);
    assert!(
        words.contains("401"),
        "the words name the status: {words:?}"
    );
    let whole = format!("{:?}", events[0]);
    for leaked in [
        canary,
        &canary[..20],
        "prompt-fragment-5e1d",
        "Count from one to three",
        "reasoning-fragment-3c7e",
        "reply-fragment-8b2a",
        "second line of the body",
    ] {
        assert!(
            !whole.contains(leaked),
            "the entry holds {leaked:?}: {whole}"
        );
    }
}

/// Review round 1, W2 (C2, S3; AD-25): a stream `error` event's message is
/// the server's text, so the entry's words never carry it: they are exactly
/// "the provider's stream reported an error". Shown twice: on a `FakeLlm`
/// that fails with that message, and on the compatible adapter reading an
/// `error` event from a FakeEgress stream. The canary is not a registered
/// secret, so redaction alone would not hide it.
#[tokio::test]
async fn a_stream_error_message_never_reaches_the_audit_words() {
    const CANARY: &str = "server-text-canary-4f2a";
    let server_text = format!("model crashed while reading {PROMPT} {CANARY}");

    // On FakeLlm.
    let first = Arc::new(FakeLlm::new(vec![ScriptedTurn::fail(
        ProviderError::Protocol(server_text.clone()),
    )]));
    let second = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("ok")]));
    let audit = CollectAudit::new();
    let wrapper = FallbackProvider::new(
        vec![
            link("local-ollama", "qwen3.5:4b", first.clone()),
            link("local-lmstudio", "gpt-oss-20b", second.clone()),
        ],
        audit.clone(),
        engine(),
        SEAT,
    );
    let out = stream(&wrapper).await.expect("the fallback answers");
    assert_eq!(out.text, "ok");

    // On the adapter, from a recorded-shape stream with an `error` event.
    let egress = am_testkit::FakeEgress::new();
    egress.respond(
        "127.0.0.1:11434",
        am_testkit::FakeResponse::sse(
            format!(
                "data: {{\"error\":{{\"message\":\"{server_text}\",\"type\":\"server_error\"}}}}\n\n"
            )
            .into_bytes(),
        ),
    );
    let adapter: Arc<dyn LlmProvider> =
        Arc::new(am_providers::OpenAiCompatProvider::ollama(egress.clone()));
    let third = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("ok")]));
    let wrapper = FallbackProvider::new(
        vec![
            link("local-ollama", "qwen3.5:4b", adapter),
            link("local-lmstudio", "gpt-oss-20b", third.clone()),
        ],
        audit.clone(),
        engine(),
        SEAT,
    );
    let out = stream(&wrapper).await.expect("the fallback answers");
    assert_eq!(out.text, "ok");
    assert_eq!(egress.requests().len(), 1, "the adapter sent its one call");

    let events = audit.events();
    assert_eq!(events.len(), 2, "one entry per switch: {events:?}");
    for event in &events {
        assert_entry(
            event,
            ("local-ollama", "qwen3.5:4b"),
            ("local-lmstudio", "gpt-oss-20b"),
            "error",
        );
        let (_, words) = split(event);
        assert_eq!(
            words, "the provider's stream reported an error",
            "the words of a stream error: {event:?}"
        );
        let whole = format!("{event:?}");
        for leaked in [CANARY, "model crashed", "prompt-fragment-5e1d"] {
            assert!(
                !whole.contains(leaked),
                "the entry holds {leaked:?}: {whole}"
            );
        }
    }
}
