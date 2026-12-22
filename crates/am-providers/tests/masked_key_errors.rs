//! Story 4.49 (AD-17; DR-421): a provider that refuses a key echoes its
//! start and end with a mask between. Whatever the adapter (Anthropic,
//! OpenAI, an OpenAI-compatible server, Ollama's native API), the status
//! and the mask, the `ProviderError` it returns holds neither, and nor
//! does an error sent inside a stream. Canary fragments only, on
//! `FakeEgress`; no network. Written first.
#![forbid(unsafe_code)]

use std::sync::Arc;

use am_domain::{
    BoxFuture, CancelSignal, ChatRequest, CheckedWindow, EgressClient, Instruction, LlmProvider,
    Message, Part, ProviderError, Role,
};
use am_providers::{AnthropicProvider, OllamaNativeProvider, OpenAiCompatProvider};
use am_testkit::{CollectEvents, FakeEgress, FakeResponse};

/// Each adapter, the start of a key its provider gives, and its address.
/// The last is a compatible server's key with no known shape, registered.
const PROVIDERS: [(&str, &str, &str); 5] = [
    ("anthropic", "sk-ant-Q7z", "/v1/messages"),
    ("openai", "sk-proj-Q7z", "/chat/completions"),
    ("openai-compatible", "sk-Q7z", "/chat/completions"),
    ("ollama", "sk-Q7z", "/api/chat"),
    ("openai-compatible", "m49p", "/chat/completions"),
];
const PLAIN_KEY: &str = "m49plain-7f3a9e1b2c4d5e6f7081-w9Kx";
const END: &str = "w9Kx";
const MASKS: [&str; 7] = [
    "*****************",
    "...",
    "…",
    "xxxxxxxx",
    "XXXXXXXX",
    "--------",
    "________",
];

struct NeverCancel;

impl CancelSignal for NeverCancel {
    fn is_cancelled(&self) -> bool {
        false
    }
    fn cancelled(&self) -> BoxFuture<()> {
        Box::pin(std::future::pending())
    }
}

/// The error `which`'s adapter returns when the server answers `answer`.
async fn refused(which: &str, url: &str, answer: FakeResponse) -> ProviderError {
    am_domain::redaction::register(PLAIN_KEY);
    let fake = FakeEgress::new();
    fake.respond(url, answer);
    let egress = fake as Arc<dyn EgressClient>;
    let adapter: Box<dyn LlmProvider> = match which {
        "anthropic" => Box::new(AnthropicProvider::new(egress, "an")),
        "openai" => Box::new(OpenAiCompatProvider::new(
            egress,
            "oa",
            "https://api.openai.com/v1",
        )),
        "openai-compatible" => Box::new(OpenAiCompatProvider::new(
            egress,
            "co",
            "https://models.example/v1",
        )),
        _ => Box::new(OllamaNativeProvider::local(egress)),
    };
    let request = ChatRequest {
        model: "m".into(),
        system: Vec::new(),
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Instruction(Instruction::authored("Say one line."))],
        }],
        tools: Vec::new(),
        max_output_tokens: 64,
        context_window: CheckedWindow::engine_checked(8192),
    };
    adapter
        .stream(
            request,
            Arc::new(NeverCancel),
            Arc::new(CollectEvents::default()),
        )
        .await
        .map(|_| ())
        .expect_err("the server refused")
}

fn free_of_the_fragment(what: &str, error: &ProviderError, start: &str) {
    for text in [error.to_string(), format!("{error:?}")] {
        assert!(!text.contains(start), "{what}: the start: {text}");
        assert!(!text.contains(END), "{what}: the end: {text}");
        assert!(text.contains("[redacted]"), "{what}: {text}");
        assert!(text.contains("provided"), "{what}: the rest stays: {text}");
    }
}

/// The body of each provider's answer to a wrong key, its fragment masked.
fn body(which: &str, start: &str, mask: &str) -> String {
    let said = format!("Incorrect API key provided: {start}{mask}{END}.");
    match which {
        "anthropic" => format!(
            r#"{{"type":"error","error":{{"type":"authentication_error","message":"{said}"}}}}"#
        ),
        "ollama" => format!(r#"{{"error":"{said}"}}"#),
        _ => format!(
            r#"{{"error":{{"message":"{said}","type":"invalid_request_error","param":null,"code":"invalid_api_key"}}}}"#
        ),
    }
}

async fn each_provider_answering(status: u16) {
    for (which, start, url) in PROVIDERS {
        for mask in MASKS {
            let answer = FakeResponse::json(status, &body(which, start, mask));
            let error = refused(which, url, answer).await;
            assert!(
                matches!(error, ProviderError::Http { status: s, .. } if s == status),
                "{which}: {error:?}"
            );
            free_of_the_fragment(&format!("{which} {status} {mask}"), &error, start);
        }
    }
}

#[tokio::test]
async fn a_401_echoing_a_masked_key_holds_neither_its_start_nor_its_end() {
    each_provider_answering(401).await;
}

#[tokio::test]
async fn a_400_or_a_5xx_echoing_a_masked_key_holds_neither() {
    for status in [400, 500, 503] {
        each_provider_answering(status).await;
    }
}

/// An error inside a stream that began with HTTP 200.
#[tokio::test]
async fn a_stream_error_echoing_a_masked_key_holds_neither() {
    for (which, start, url) in PROVIDERS {
        for mask in MASKS {
            let json = body(which, start, mask);
            let stream = match which {
                "anthropic" => format!("event: error\ndata: {json}\n\n"),
                "ollama" => format!("{json}\n"),
                _ => format!("data: {json}\n\n"),
            };
            let error = refused(which, url, FakeResponse::sse(stream.into_bytes())).await;
            free_of_the_fragment(&format!("{which} stream {mask}"), &error, start);
        }
    }
}
