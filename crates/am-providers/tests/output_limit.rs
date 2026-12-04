//! Ticket 11 ("OpenAI calls send the output limit the model expects"): the
//! OpenAI-chat adapter names its output-limit key per model
//! (`max_tokens` or `max_completion_tokens`), and an `openai` Account's
//! adapter retries once, with the other key, on an HTTP 400 that names the
//! key it sent. One test per adapter row of the story's I/O matrix, on
//! am-testkit's `FakeEgress` and hand-written recordings under
//! `fixtures/http/openai_compat/` (no key, no network).
//!
//! The API pinned here (tester, 2026-12-01):
//! `am_domain::OutputLimitField { MaxTokens, MaxCompletionTokens }` with
//! `as_str()`, `other()` and `parse(&str) -> Option<Self>`;
//! `OpenAiCompatProvider::with_output_limit(fields: BTreeMap<String,
//! OutputLimitField>, retry: bool)`, `fields` naming the models that send
//! something other than `max_tokens` (every other model sends `max_tokens`).
//!
//! Written before the adapter was changed.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use am_domain::{
    AuthRef, AuthScheme, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, Instruction,
    LlmProvider, Message, OutputLimitField, Part, ProviderError, Role, StopReason, Usage,
};
use am_providers::OpenAiCompatProvider;
use am_testkit::{CollectEvents, FakeEgress, FakeResponse, recorded};
use serde_json::Value;

const OPENAI: &str = "https://api.openai.com/v1";
const REMOTE: &str = "https://openrouter.example/api/v1";
const LOOPBACK: &str = "http://127.0.0.1:8080/v1";
const MARKED: &str = "o3";
const UNMARKED: &str = "gpt-4o";

struct NeverCancel;

impl CancelSignal for NeverCancel {
    fn is_cancelled(&self) -> bool {
        false
    }
    fn cancelled(&self) -> BoxFuture<()> {
        Box::pin(std::future::pending())
    }
}

fn request(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.into(),
        system: Vec::new(),
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Instruction(Instruction::authored("Say one line."))],
        }],
        tools: Vec::new(),
        max_output_tokens: 256,
        context_window: am_domain::CheckedWindow::no_window_checked(),
    }
}

/// The facts of a project that marks `MARKED` as `max_completion_tokens`.
fn facts() -> BTreeMap<String, OutputLimitField> {
    BTreeMap::from([(MARKED.to_string(), OutputLimitField::MaxCompletionTokens)])
}

fn adapter(egress: &Arc<FakeEgress>, base_url: &str) -> OpenAiCompatProvider {
    OpenAiCompatProvider::new(egress.clone(), "acct", base_url).with_auth(AuthRef {
        scheme: AuthScheme::Bearer,
        account_id: "acct".into(),
    })
}

/// A stream whose one text delta is `text` and whose usage is `input`/`output`.
fn answer(text: &str, input: u64, output: u64) -> FakeResponse {
    let chunk = |delta: &str, usage: &str| {
        format!(
            "data: {{\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"m\",\"choices\":[{delta}]{usage}}}\n\n"
        )
    };
    let body = [
        chunk(
            &format!(
                "{{\"index\":0,\"delta\":{{\"role\":\"assistant\",\"content\":\"{text}\"}},\"finish_reason\":null}}"
            ),
            "",
        ),
        chunk("{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}", ""),
        chunk(
            "",
            &format!(
                ",\"usage\":{{\"prompt_tokens\":{input},\"completion_tokens\":{output},\"total_tokens\":{}}}",
                input + output
            ),
        ),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat();
    FakeResponse::sse(body.into_bytes())
}

fn refusal(fixture: &str) -> FakeResponse {
    FakeResponse::json(400, &String::from_utf8(recorded(fixture)).unwrap())
}

async fn stream(
    provider: &OpenAiCompatProvider,
    model: &str,
) -> Result<ChatOutcome, ProviderError> {
    tokio::time::timeout(
        Duration::from_secs(10),
        provider.stream(
            request(model),
            Arc::new(NeverCancel),
            Arc::new(CollectEvents::default()),
        ),
    )
    .await
    .expect("the stream ends within 10 s")
}

fn body_of(egress: &FakeEgress, n: usize) -> Value {
    serde_json::from_slice(&egress.requests()[n].body).expect("a JSON body")
}

/// The body with its output-limit key removed, and that key's value.
fn without_limit(mut body: Value) -> (Value, Value) {
    let obj = body.as_object_mut().unwrap();
    let a = obj.remove("max_tokens");
    let b = obj.remove("max_completion_tokens");
    (body, a.or(b).expect("one limit key"))
}

/// Routes: 400 for a body naming `refused`, the answer for the other key.
fn refuse_then_answer(egress: &FakeEgress, refused: &str, fixture: &str) {
    egress.respond_if(
        "/chat/completions",
        &format!("\"{refused}\""),
        refusal(fixture),
    );
    egress.respond("/chat/completions", answer("second", 11, 5));
}

const FORWARD: &str = "openai_compat/openai_refusal_max_tokens.json";
const REVERSE: &str = "openai_compat/openai_refusal_max_completion_tokens.json";

// ---------------------------------------------------------- the key sent

#[test]
fn the_field_has_two_names_and_an_other() {
    assert_eq!(OutputLimitField::MaxTokens.as_str(), "max_tokens");
    assert_eq!(
        OutputLimitField::MaxCompletionTokens.as_str(),
        "max_completion_tokens"
    );
    assert_eq!(
        OutputLimitField::MaxTokens.other(),
        OutputLimitField::MaxCompletionTokens
    );
    assert_eq!(
        OutputLimitField::MaxCompletionTokens.other(),
        OutputLimitField::MaxTokens
    );
    assert_eq!(
        OutputLimitField::parse("max_completion_tokens"),
        Some(OutputLimitField::MaxCompletionTokens)
    );
    assert_eq!(
        OutputLimitField::parse("max_tokens"),
        Some(OutputLimitField::MaxTokens)
    );
    assert_eq!(OutputLimitField::parse("foo"), None);
}

/// Row "Marked model".
#[tokio::test]
async fn a_marked_model_sends_max_completion_tokens_only() {
    let egress = FakeEgress::new();
    egress.respond("/chat/completions", answer("ok", 3, 1));
    let provider = adapter(&egress, OPENAI).with_output_limit(facts(), true);

    stream(&provider, MARKED).await.unwrap();

    assert_eq!(egress.requests().len(), 1);
    let body = body_of(&egress, 0);
    assert_eq!(body["max_completion_tokens"], 256);
    assert!(body.get("max_tokens").is_none(), "{body}");
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
}

/// Row "Unmarked model", and the default of an adapter given no facts.
#[tokio::test]
async fn an_unmarked_model_sends_max_tokens_only() {
    for provider in [
        |e: &Arc<FakeEgress>| adapter(e, OPENAI).with_output_limit(facts(), true),
        |e: &Arc<FakeEgress>| adapter(e, OPENAI),
    ] {
        let egress = FakeEgress::new();
        egress.respond("/chat/completions", answer("ok", 3, 1));
        stream(&provider(&egress), UNMARKED).await.unwrap();
        assert_eq!(egress.requests().len(), 1);
        let body = body_of(&egress, 0);
        assert_eq!(body["max_tokens"], 256);
        assert!(body.get("max_completion_tokens").is_none(), "{body}");
    }
}

// ----------------------------------------------------------- the retry

/// Row "Refusal retried": one `stream` call, two requests, equal but for the
/// key, the one outcome from the second answer; `request_body` is untouched.
#[tokio::test]
async fn a_400_naming_max_tokens_is_retried_once_with_the_other_key() {
    let egress = FakeEgress::new();
    refuse_then_answer(&egress, "max_tokens", FORWARD);
    let provider = adapter(&egress, OPENAI).with_output_limit(facts(), true);

    let outcome = stream(&provider, UNMARKED)
        .await
        .expect("the retry answers");

    let requests = egress.requests();
    assert_eq!(requests.len(), 2, "exactly two requests");
    assert_eq!(requests[0].url, requests[1].url);
    assert_eq!(requests[0].headers, requests[1].headers);
    assert_eq!(requests[0].auth, requests[1].auth);
    assert_eq!(requests[0].caller, requests[1].caller);
    let (first, first_limit) = without_limit(body_of(&egress, 0));
    let (second, second_limit) = without_limit(body_of(&egress, 1));
    assert_eq!(first, second, "equal but for the key");
    assert_eq!(first_limit, second_limit);
    assert!(body_of(&egress, 0).get("max_tokens").is_some());
    assert!(body_of(&egress, 1).get("max_tokens").is_none());
    assert_eq!(body_of(&egress, 1)["max_completion_tokens"], 256);
    assert_eq!(outcome.text, "second");
    assert_eq!(
        outcome.usage,
        Some(Usage {
            input_tokens: 11,
            output_tokens: 5
        }),
        "usage from the answering stream only"
    );
    assert_eq!(outcome.stop, StopReason::EndTurn);
}

/// Row "Reverse refusal": a marked model refused on `max_completion_tokens`.
#[tokio::test]
async fn a_400_naming_max_completion_tokens_is_retried_with_max_tokens() {
    let egress = FakeEgress::new();
    refuse_then_answer(&egress, "max_completion_tokens", REVERSE);
    let provider = adapter(&egress, OPENAI).with_output_limit(facts(), true);

    let outcome = stream(&provider, MARKED).await.expect("the retry answers");

    assert_eq!(egress.requests().len(), 2);
    assert!(body_of(&egress, 0).get("max_completion_tokens").is_some());
    assert!(body_of(&egress, 1).get("max_completion_tokens").is_none());
    assert_eq!(body_of(&egress, 1)["max_tokens"], 256);
    assert_eq!(outcome.text, "second");
}

/// Row "Second refusal": the second error comes back, no third request.
#[tokio::test]
async fn a_second_400_is_returned_with_no_third_request() {
    let egress = FakeEgress::new();
    egress.respond_if(
        "/chat/completions",
        "\"max_completion_tokens\"",
        FakeResponse::json(
            400,
            "{\"error\":{\"message\":\"SECOND: 'max_completion_tokens' is not supported\"}}",
        ),
    );
    egress.respond("/chat/completions", refusal(FORWARD));
    let provider = adapter(&egress, OPENAI).with_output_limit(facts(), true);

    let err = stream(&provider, UNMARKED).await.expect_err("both refuse");

    assert_eq!(egress.requests().len(), 2, "no third request");
    match err {
        ProviderError::Http { status, body, .. } => {
            assert_eq!(status, 400);
            assert!(body.contains("SECOND"), "the second error: {body}");
        }
        other => panic!("expected Http, got {other:?}"),
    }
}

/// Row "Other 400 / 401 / 429 / 5xx": returned unchanged, one request.
#[tokio::test]
async fn other_failures_are_not_retried() {
    let cases: [(u16, &str); 5] = [
        (
            400,
            "{\"error\":{\"message\":\"Invalid value for 'temperature'.\"}}",
        ),
        (
            401,
            "{\"error\":{\"message\":\"Incorrect key; max_tokens\"}}",
        ),
        (
            429,
            "{\"error\":{\"message\":\"Rate limited; max_tokens\"}}",
        ),
        (
            500,
            "{\"error\":{\"message\":\"Server error; max_tokens\"}}",
        ),
        (503, "{\"error\":{\"message\":\"Unavailable; max_tokens\"}}"),
    ];
    for (status, text) in cases {
        let egress = FakeEgress::new();
        egress.respond("/chat/completions", FakeResponse::json(status, text));
        let provider = adapter(&egress, OPENAI).with_output_limit(facts(), true);

        let err = stream(&provider, UNMARKED).await.expect_err("fails");

        assert_eq!(egress.requests().len(), 1, "{status}: one request");
        match err {
            ProviderError::Http { status: got, .. } => assert_eq!(got, status),
            other => panic!("{status}: expected Http, got {other:?}"),
        }
    }
}

/// A 400 that names only the key it did not send is not the refusal the
/// retry answers (the test is textual, on the key that was sent).
#[tokio::test]
async fn a_400_naming_the_unsent_key_is_not_retried() {
    let egress = FakeEgress::new();
    egress.respond(
        "/chat/completions",
        FakeResponse::json(
            400,
            "{\"error\":{\"message\":\"max_completion_tokens must be at least 16\"}}",
        ),
    );
    let provider = adapter(&egress, OPENAI).with_output_limit(facts(), true);

    stream(&provider, UNMARKED).await.expect_err("returned");

    assert_eq!(egress.requests().len(), 1);
}

/// The retry is off unless asked for: a 400 naming the key is returned.
#[tokio::test]
async fn with_the_retry_off_a_refusal_is_returned() {
    let egress = FakeEgress::new();
    egress.respond("/chat/completions", refusal(FORWARD));
    let provider = adapter(&egress, OPENAI).with_output_limit(facts(), false);

    stream(&provider, UNMARKED).await.expect_err("refused");

    assert_eq!(egress.requests().len(), 1);
}

// ---------------------------------------------- compatible and local

/// Row "Compatible endpoint": `max_tokens`, and a 400 naming it is returned
/// once, never retried, remote and loopback alike.
#[tokio::test]
async fn compatible_and_local_endpoints_send_max_tokens_and_never_retry() {
    for base in [REMOTE, LOOPBACK] {
        let egress = FakeEgress::new();
        egress.respond("/chat/completions", refusal(FORWARD));
        let provider = adapter(&egress, base);

        stream(&provider, MARKED).await.expect_err("returned");

        assert_eq!(egress.requests().len(), 1, "{base}");
        let body = body_of(&egress, 0);
        assert_eq!(body["max_tokens"], 256, "{base}");
        assert!(body.get("max_completion_tokens").is_none(), "{base}");
    }
    for provider in [
        |e: &Arc<FakeEgress>| OpenAiCompatProvider::lm_studio(e.clone()),
        |e: &Arc<FakeEgress>| {
            OpenAiCompatProvider::new(e.clone(), "local-ollama", "http://127.0.0.1:11434/v1")
        },
    ] {
        let egress = FakeEgress::new();
        egress.respond("/chat/completions", refusal(FORWARD));
        stream(&provider(&egress), MARKED)
            .await
            .expect_err("returned");
        assert_eq!(egress.requests().len(), 1, "reserved local Account");
        assert!(body_of(&egress, 0).get("max_tokens").is_some());
    }
}

/// Row "Compatible, marked": the marked field is sent, and a refusal naming
/// it is still not retried (the Account's policy has the retry off).
#[tokio::test]
async fn a_marked_compatible_model_sends_its_field_with_no_retry() {
    for base in [REMOTE, LOOPBACK] {
        let egress = FakeEgress::new();
        egress.respond("/chat/completions", refusal(REVERSE));
        let provider = adapter(&egress, base).with_output_limit(facts(), false);

        stream(&provider, MARKED).await.expect_err("returned");

        assert_eq!(egress.requests().len(), 1, "{base}");
        let body = body_of(&egress, 0);
        assert_eq!(body["max_completion_tokens"], 256, "{base}");
        assert!(body.get("max_tokens").is_none(), "{base}");
    }
}
