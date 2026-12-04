//! Story 2.7 ("Capability chips and Test this model"; R4, AD-31;
//! EXPERIENCE.md "Test this model"): `am_engine::probe`, the two-call
//! probe behind `agentic accounts probe`. Call 1 offers one tool,
//! `report_total {total: integer}`, and asks the model to call it; it
//! passes when a tool call named `report_total` has arguments that validate
//! against that schema. Call 2 offers no tool and asks for only a JSON
//! object matching a fixed schema; it passes when `schema::check` passes.
//! Only structure is judged, never the arithmetic.
//!
//! Failure words are the app's own or `schema::words` findings: never the
//! model's text, a wrong tool's name, the arguments' values or a server
//! body. An HTTP 4xx is the server refusing the call, a failed part; any
//! other provider error means nothing was judged, so `Err`.
//!
//! The API pinned here (tests first, 2026-12-04):
//!
//! ```text
//! pub const TOOL_NAME: &str = "report_total";
//! pub enum Part { Passed, Failed(String) }               // Debug, Clone, PartialEq, Eq
//! pub struct ProbeOutcome { pub tool_call: Part, pub schema_output: Part }
//! impl ProbeOutcome { pub fn passed(&self) -> bool }     // both Passed
//! pub const TOOL_SCHEMA: &str;    // the tool's input schema, JSON text
//! pub const OUTPUT_SCHEMA: &str;  // call 2's schema, JSON text
//! pub struct ProbePrompts { pub tool_call: Instruction, pub schema_output: Instruction,
//!                           pub unchecked: CheckedWindow }   // CheckedWindow::no_window_checked()
//!     // the caller's fixed prompts: am-engine authors no Instruction
//!     // (AD-10; plan change 1, 2026-12-04)
//! pub async fn probe(
//!     provider: &dyn LlmProvider,
//!     model: &str,
//!     limit: u32,                                       // each call's max_output_tokens
//!     prompts: &ProbePrompts,
//!     windows: Option<&dyn am_domain::local::ContextWindows>,
//! ) -> Result<ProbeOutcome, NotJudged>   // NotJudged { error, warnings } (review round 2)
//!     // with `Some(windows)`, each request goes through
//!     // `window::checked_request(windows, &provider.account_id(), request)`
//!     // before it is sent (local-ollama); a refused window is
//!     // `Err(ProviderError::Egress(words))` and nothing is sent.
//!     // Both calls are always made (a partial pass names the failing part).
//! ```
//!
//! Part words pinned:
//! - prose (no tool call): `Failed("the model answered in prose")`
//! - HTTP 4xx on call 1: `Failed("the server refused the tool call (HTTP <n>)")`
//! - HTTP 4xx on call 2: `Failed("the server refused the schema output (HTTP <n>)")`
//! - a thinking cut (output limit spent thinking, no answer): words naming
//!   the output limit and "thinking", as `accounts::after_reply` does, with
//!   no thinking text.
//!
//! No network and no real model: `am_testkit::FakeLlm` plays the turns.
//! Written before `am_engine::probe` exists.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EventSink, Instruction, LlmProvider,
    ModelCapabilities, ProviderError, StopReason,
};
use am_engine::probe::{NotJudged, Part, ProbeOutcome, ProbePrompts, TOOL_NAME, probe};
use am_testkit::{FakeLlm, ScriptedTurn};
use serde_json::{Value, json};

const MODEL: &str = "gpt-oss-20b";
const LIMIT: u32 = 512;
const GOOD_JSON: &str = r#"{"colour":"blue","count":3}"#;

fn tool_ok() -> ScriptedTurn {
    ScriptedTurn::text("").tool_call(TOOL_NAME, r#"{"total":5}"#)
}

fn json_ok() -> ScriptedTurn {
    ScriptedTurn::text(GOOD_JSON)
}

/// The caller's fixed prompts (plan change 1: am-engine authors none).
fn prompts() -> ProbePrompts {
    ProbePrompts {
        tool_call: Instruction::authored("Call report_total with the total of 2 and 3."),
        schema_output: Instruction::authored("Reply with only a JSON object."),
        unchecked: am_domain::CheckedWindow::no_window_checked(),
    }
}

async fn run(llm: &FakeLlm) -> Result<ProbeOutcome, NotJudged> {
    probe(llm, MODEL, LIMIT, &prompts(), None).await
}

fn failed(part: &Part) -> String {
    match part {
        Part::Failed(words) => words.clone(),
        Part::Passed => panic!("expected a failed part"),
    }
}

/// Row "Probe passes": both parts pass, and exactly two requests went out:
/// the first offering the one tool with its schema, the second none; each
/// for the model, at the limit.
#[tokio::test]
async fn a_tool_call_and_a_schema_reply_pass() {
    let llm = FakeLlm::new(vec![tool_ok(), json_ok()]);
    let out = run(&llm).await.unwrap();
    assert_eq!(out.tool_call, Part::Passed);
    assert_eq!(out.schema_output, Part::Passed);
    assert!(out.passed());

    let reqs = llm.requests();
    assert_eq!(reqs.len(), 2, "exactly two calls");
    assert_eq!(reqs[0].tools.len(), 1, "one tool offered");
    assert_eq!(reqs[0].tools[0].name, "report_total");
    let schema: Value = serde_json::from_str(&reqs[0].tools[0].input_schema_json).unwrap();
    assert_eq!(
        schema,
        json!({"type":"object","properties":{"total":{"type":"integer"}},"required":["total"],"additionalProperties":false})
    );
    assert!(reqs[1].tools.is_empty(), "no tool on the schema call");
    let first_prompt = |r: &ChatRequest| match &r.messages[0].parts[0] {
        am_domain::Part::Instruction(i) => i.text().to_string(),
        other => panic!("the caller's prompt first: {other:?}"),
    };
    assert_eq!(first_prompt(&reqs[0]), prompts().tool_call.text());
    assert_eq!(first_prompt(&reqs[1]), prompts().schema_output.text());
    for r in &reqs {
        assert_eq!(r.model, MODEL);
        assert_eq!(r.max_output_tokens, LIMIT);
    }
}

/// The arithmetic is not judged: a wrong total of the right type passes.
#[tokio::test]
async fn only_structure_is_judged() {
    let llm = FakeLlm::new(vec![
        ScriptedTurn::text("").tool_call(TOOL_NAME, r#"{"total":7}"#),
        ScriptedTurn::text(r#"{"colour":"red","count":9}"#),
    ]);
    assert!(run(&llm).await.unwrap().passed());
}

/// Row "Prose answer": a text reply and no tool call fails the tool part
/// in the app's words; the schema call is still made and judged.
#[tokio::test]
async fn a_prose_answer_fails_the_tool_call() {
    let llm = FakeLlm::new(vec![
        ScriptedTurn::text("The total is five, PROSE-CANARY."),
        json_ok(),
    ]);
    let out = run(&llm).await.unwrap();
    assert_eq!(
        out.tool_call,
        Part::Failed("the model answered in prose".into())
    );
    assert_eq!(out.schema_output, Part::Passed);
    assert!(!out.passed());
    assert_eq!(llm.calls(), 2, "both calls are made");
}

/// A tool call under another name fails; the words name the expected tool
/// and never the model's own name for it.
#[tokio::test]
async fn a_wrong_tool_fails_without_echoing_its_name() {
    let llm = FakeLlm::new(vec![
        ScriptedTurn::text("").tool_call("WRONG_TOOL_CANARY", r#"{"total":5}"#),
        json_ok(),
    ]);
    let out = run(&llm).await.unwrap();
    let words = failed(&out.tool_call);
    assert!(words.contains("report_total"), "{words}");
    assert!(!words.contains("WRONG_TOOL_CANARY"), "{words}");
    assert!(!out.passed());
}

/// Arguments that do not match the tool's schema fail, in schema words,
/// never the values.
#[tokio::test]
async fn bad_arguments_fail_in_schema_words() {
    for args in [
        r#"{"total":"ARGS-CANARY"}"#,
        r#"{"sum":5}"#,
        r#"{"total":5,"ARGS-CANARY":1}"#,
        "not json ARGS-CANARY",
    ] {
        let llm = FakeLlm::new(vec![
            ScriptedTurn::text("").tool_call(TOOL_NAME, args),
            json_ok(),
        ]);
        let out = run(&llm).await.unwrap();
        let words = failed(&out.tool_call);
        assert!(!words.trim().is_empty(), "{args}");
        assert!(!words.contains("ARGS-CANARY"), "{args}: {words}");
        assert_eq!(out.schema_output, Part::Passed, "{args}");
    }
}

/// Row "Schema miss": a reply that is not JSON fails the schema part with
/// the schema's "not JSON" finding, not the reply.
#[tokio::test]
async fn a_non_json_reply_fails_the_schema_output() {
    let llm = FakeLlm::new(vec![
        tool_ok(),
        ScriptedTurn::text("Sure! colour blue, count 3. REPLY-CANARY"),
    ]);
    let out = run(&llm).await.unwrap();
    assert_eq!(out.tool_call, Part::Passed);
    let words = failed(&out.schema_output);
    assert!(words.contains("not JSON"), "{words}");
    assert!(!words.contains("REPLY-CANARY"), "{words}");
    assert!(!out.passed());
}

/// Row "Schema miss": JSON that does not match (a missing required field,
/// an extra field, a wrong type) fails in schema words, never its values.
#[tokio::test]
async fn a_schema_miss_fails_in_schema_words() {
    for reply in [
        r#"{"colour":"VALUE-CANARY"}"#,
        r#"{"colour":"blue","count":"VALUE-CANARY"}"#,
        r#"{"colour":"blue","count":3,"extra":"VALUE-CANARY"}"#,
        r#"["VALUE-CANARY"]"#,
    ] {
        let llm = FakeLlm::new(vec![tool_ok(), ScriptedTurn::text(reply)]);
        let out = run(&llm).await.unwrap();
        assert_eq!(out.tool_call, Part::Passed, "{reply}");
        let words = failed(&out.schema_output);
        assert!(!words.trim().is_empty(), "{reply}");
        assert!(!words.contains("VALUE-CANARY"), "{reply}: {words}");
    }
}

/// Row "HTTP 4xx from server": the server refusing the tool call is a
/// failed part, worded by the app; its body is never kept.
#[tokio::test]
async fn an_http_400_is_a_failed_part_without_its_body() {
    let refused = || {
        ScriptedTurn::fail(ProviderError::Http {
            status: 400,
            body: "BODY-CANARY: this model does not support tools".into(),
            retry_after_ms: None,
        })
    };
    let llm = FakeLlm::new(vec![refused(), json_ok()]);
    let out = run(&llm).await.unwrap();
    assert_eq!(
        out.tool_call,
        Part::Failed("the server refused the tool call (HTTP 400)".into())
    );
    assert_eq!(out.schema_output, Part::Passed);

    let llm = FakeLlm::new(vec![tool_ok(), refused()]);
    let out = run(&llm).await.unwrap();
    assert_eq!(out.tool_call, Part::Passed);
    assert_eq!(
        out.schema_output,
        Part::Failed("the server refused the schema output (HTTP 400)".into())
    );
}

/// Row "Server down / protocol error": nothing was judged, so `Err`; no
/// outcome to store.
#[tokio::test]
async fn a_network_or_protocol_error_is_an_err() {
    for e in [
        ProviderError::Network("network error: connection refused".into()),
        ProviderError::Egress("blocked by the allow-list".into()),
        ProviderError::Protocol("a cut stream".into()),
    ] {
        let words = e.to_string();
        let llm = FakeLlm::new(vec![ScriptedTurn::fail(e)]);
        assert!(run(&llm).await.is_err(), "{words}");
    }
    // A failure on the second call is no judgement either.
    let llm = FakeLlm::new(vec![
        tool_ok(),
        ScriptedTurn::fail(ProviderError::Network("network error: reset".into())),
    ]);
    assert!(run(&llm).await.is_err());
}

/// A model whose every reply spends the whole output limit thinking.
struct Thinker {
    requests: Mutex<Vec<ChatRequest>>,
}

impl LlmProvider for Thinker {
    fn account_id(&self) -> String {
        "local-lmstudio".into()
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
        _sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        self.requests.lock().unwrap().push(request);
        Box::pin(async {
            Ok(ChatOutcome {
                text: String::new(),
                tool_calls: vec![],
                usage: None,
                stop: StopReason::MaxTokens,
                reasoning_chars: 2048,
            })
        })
    }
}

/// Row "Thinking cut": the limit was spent thinking and no answer came, so
/// both parts fail with the thinking words (the limit, no thinking text).
#[tokio::test]
async fn a_thinking_cut_fails_with_the_thinking_words() {
    let thinker = Thinker {
        requests: Mutex::new(Vec::new()),
    };
    let out = probe(&thinker, MODEL, LIMIT, &prompts(), None)
        .await
        .unwrap();
    for part in [&out.tool_call, &out.schema_output] {
        let words = failed(part);
        assert!(words.contains("thinking"), "{words}");
        assert!(words.contains("512"), "names the output limit: {words}");
        assert!(!words.contains("answered in prose"), "{words}");
    }
    assert_eq!(thinker.requests.lock().unwrap().len(), 2);
}
