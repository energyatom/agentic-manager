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

/// Story 4.24 (AD-36 amended 2026-12-07, AD-31): the schema part reads
/// the reply through the one structured-output reader, so exactly one
/// fenced block (tagged or untagged, LF or CRLF) passes.
#[tokio::test]
async fn a_fenced_schema_reply_passes() {
    for reply in [
        format!("```json\n{GOOD_JSON}\n```"),
        format!("```\n{GOOD_JSON}\n```"),
        format!("```json\r\n{GOOD_JSON}\r\n```\r\n"),
    ] {
        let llm = FakeLlm::new(vec![tool_ok(), ScriptedTurn::text(reply.as_str())]);
        let out = run(&llm).await.unwrap();
        assert_eq!(out.schema_output, Part::Passed, "{reply:?}");
        assert!(out.passed(), "{reply:?}");
    }
}

/// Story 4.24: what the reader refuses still fails the schema part with
/// the "not JSON" finding, never the reply's text.
#[tokio::test]
async fn a_refused_fenced_schema_reply_fails_as_not_json() {
    for reply in [
        format!("```json\n{GOOD_JSON}\n```\nREPLY-CANARY"),
        format!("REPLY-CANARY\n```json\n{GOOD_JSON}\n```"),
        format!("```yaml\n{GOOD_JSON}\n```"),
        format!("```JSON\n{GOOD_JSON}\n```"),
        format!("```json\n{GOOD_JSON}\n```\n```json\n{GOOD_JSON}\n```"),
    ] {
        let llm = FakeLlm::new(vec![tool_ok(), ScriptedTurn::text(reply.as_str())]);
        let out = run(&llm).await.unwrap();
        let words = failed(&out.schema_output);
        assert!(words.contains("not JSON"), "{reply:?}: {words}");
        assert!(!words.contains("REPLY-CANARY"), "{words}");
    }
}

/// Story 4.24: tool-call arguments are a provider's structured field, not
/// reply text; they never go through the reader, so fenced arguments still
/// fail the tool part (and the schema part is untouched).
#[tokio::test]
async fn fenced_tool_arguments_still_fail() {
    for args in [
        "```json\n{\"total\":5}\n```",
        "```\n{\"total\":5}\n```",
        "```json\r\n{\"total\":5}\r\n```",
    ] {
        let llm = FakeLlm::new(vec![
            ScriptedTurn::text("").tool_call(TOOL_NAME, args),
            json_ok(),
        ]);
        let out = run(&llm).await.unwrap();
        let words = failed(&out.tool_call);
        assert!(words.contains("not JSON"), "{args:?}: {words}");
        assert_eq!(out.schema_output, Part::Passed, "{args:?}");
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
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }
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

// ------------------------------------------------------------ story 2.9
//
// Story 2.9 ("Models take files"; R7, AD-30, AD-31): `file_probe`, one
// synthetic-fixture call per claimed file chip. The API pinned (tests
// first, 2026-12-04; the plan's Code Map):
//
// ```text
// pub async fn file_probe(
//     provider: &dyn LlmProvider,
//     model: &str,
//     limit: u32,                         // the call's max_output_tokens
//     prompt: &Instruction,               // the caller's (am-app authors it)
//     file: UntrustedData,                // the app's own fixture, a file part
//     word: &str,                         // the fixture's known word
//     unchecked: CheckedWindow,           // the caller's no_window_checked()
//     windows: Option<&dyn ContextWindows>,
// ) -> Result<Part, ProviderError>
//     // one call, user message [Instruction(prompt), Untrusted(file)], no tools;
//     // provider.check_file_parts first: Unsupported -> Ok(Failed(its message)), no stream call;
//     // HTTP 4xx but 408/429 -> Ok(Failed("the server refused the file (HTTP n)"));
//     // any other error (network, 408, 429, a refused window) -> Err;
//     // a thinking cut -> Failed(thinking words, as `probe`);
//     // Passed when reply.text contains `word` ignoring ASCII case, else
//     // Failed("the reply did not name the word in the file")
// ```

use am_domain::{CheckedWindow, FilePart, UntrustedData};
use am_engine::probe::file_probe;

const WORD: &str = "LANTERN";

fn fixture_png() -> UntrustedData {
    UntrustedData::file(
        "probe:word.png",
        FilePart {
            name: "word.png".into(),
            media_type: "image/png".into(),
            bytes: b"\x89PNG\r\n\x1a\nfixture".to_vec(),
        },
    )
}

fn file_prompt() -> Instruction {
    Instruction::authored("The attached file shows one word. Reply with that word only.")
}

/// A provider that reads the file types `caps` says, plays `replies` in
/// order and records every `stream` call.
struct FileReader {
    caps: ModelCapabilities,
    replies: Mutex<Vec<Result<ChatOutcome, ProviderError>>>,
    requests: Mutex<Vec<ChatRequest>>,
}

impl FileReader {
    fn new(caps: ModelCapabilities, reply: Result<ChatOutcome, ProviderError>) -> Self {
        FileReader {
            caps,
            replies: Mutex::new(vec![reply]),
            requests: Mutex::new(Vec::new()),
        }
    }
    fn images(reply: Result<ChatOutcome, ProviderError>) -> Self {
        Self::new(
            ModelCapabilities {
                reads_images: true,
                ..ModelCapabilities::default()
            },
            reply,
        )
    }
    fn streams(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

fn says(text: &str) -> Result<ChatOutcome, ProviderError> {
    Ok(ChatOutcome {
        text: text.into(),
        tool_calls: vec![],
        usage: None,
        stop: StopReason::EndTurn,
        reasoning_chars: 0,
    })
}

impl LlmProvider for FileReader {
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }
    fn account_id(&self) -> String {
        "local-lmstudio".into()
    }
    fn capabilities(&self, _model: &str) -> ModelCapabilities {
        self.caps
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        for (name, mt) in request.file_parts() {
            if !self.caps.reads(am_domain::FileKind::of(&mt)) {
                return Err(ProviderError::unsupported(&name, &mt, &request.model));
            }
        }
        Ok(())
    }
    fn stream(
        &self,
        request: ChatRequest,
        _cancel: Arc<dyn CancelSignal>,
        _sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let checked = self.check_file_parts(&request);
        self.requests.lock().unwrap().push(request);
        let reply = self.replies.lock().unwrap().remove(0);
        Box::pin(async move {
            checked?;
            reply
        })
    }
}

async fn run_file(p: &FileReader) -> Result<Part, ProviderError> {
    file_probe(
        p,
        MODEL,
        LIMIT,
        &file_prompt(),
        fixture_png(),
        WORD,
        CheckedWindow::no_window_checked(),
        None,
    )
    .await
}

/// Row "File probe pass": the reply names the word, in lower case inside
/// prose; one call, its user message the caller's prompt then the file as
/// `Part::Untrusted`, no tool, for the model, at the limit.
#[tokio::test]
async fn a_file_probe_passes_when_the_reply_names_the_word() {
    let p = FileReader::images(says("The picture shows the word lantern."));
    assert_eq!(run_file(&p).await.unwrap(), Part::Passed);

    let reqs = p.requests.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1, "one call");
    let r = &reqs[0];
    assert_eq!(r.model, MODEL);
    assert_eq!(r.max_output_tokens, LIMIT);
    assert!(r.tools.is_empty(), "no tool");
    assert_eq!(r.messages.len(), 1);
    let parts = &r.messages[0].parts;
    assert_eq!(parts.len(), 2, "{parts:?}");
    assert_eq!(parts[0], am_domain::Part::Instruction(file_prompt()));
    assert_eq!(parts[1], am_domain::Part::Untrusted(fixture_png()));
    assert_eq!(
        r.file_parts(),
        vec![("word.png".to_string(), "image/png".to_string())]
    );
}

/// Row "File probe miss": a reply without the word fails in the app's
/// words, never the reply's.
#[tokio::test]
async fn a_file_probe_fails_when_the_reply_misses_the_word() {
    let p = FileReader::images(says("I see a REPLY-CANARY drawing."));
    assert_eq!(
        run_file(&p).await.unwrap(),
        Part::Failed("the reply did not name the word in the file".into())
    );
}

/// Row "File probe refused": the adapter refuses the fixture; the part
/// fails with the adapter's own `Unsupported` words and no stream call is
/// made.
#[tokio::test]
async fn a_refused_fixture_fails_with_the_adapter_words_and_no_call() {
    let p = FileReader::new(ModelCapabilities::default(), says("never"));
    let expected = match ProviderError::unsupported("word.png", "image/png", MODEL) {
        ProviderError::Unsupported { message, .. } => message,
        _ => unreachable!(),
    };
    assert_eq!(run_file(&p).await.unwrap(), Part::Failed(expected));
    assert_eq!(p.streams(), 0, "no stream call");
}

/// Row "File probe HTTP 4xx": the server refusing the file is a failed
/// part in the app's words, its body never kept.
#[tokio::test]
async fn an_http_400_fails_the_file_probe_without_its_body() {
    let p = FileReader::images(Err(ProviderError::Http {
        status: 400,
        body: "BODY-CANARY: image input not supported".into(),
        retry_after_ms: None,
    }));
    assert_eq!(
        run_file(&p).await.unwrap(),
        Part::Failed("the server refused the file (HTTP 400)".into())
    );
}

/// Row "Not judged": a 408, a 429 or a network error is no judgement of
/// the model, so `Err` (nothing to store).
#[tokio::test]
async fn a_timeout_rate_limit_or_network_error_is_an_err() {
    for e in [
        ProviderError::Http {
            status: 429,
            body: "slow down".into(),
            retry_after_ms: Some(1000),
        },
        ProviderError::Http {
            status: 408,
            body: "timeout".into(),
            retry_after_ms: None,
        },
        ProviderError::Network("network error: connection refused".into()),
    ] {
        let words = e.to_string();
        let p = FileReader::images(Err(e));
        assert!(run_file(&p).await.is_err(), "{words}");
    }
}

/// A thinking cut fails with the thinking words, naming the limit, with
/// no thinking text.
#[tokio::test]
async fn a_thinking_cut_fails_the_file_probe() {
    let p = FileReader::images(Ok(ChatOutcome {
        text: String::new(),
        tool_calls: vec![],
        usage: None,
        stop: StopReason::MaxTokens,
        reasoning_chars: 2048,
    }));
    match run_file(&p).await.unwrap() {
        Part::Failed(words) => {
            assert!(words.contains("thinking"), "{words}");
            assert!(words.contains("512"), "names the output limit: {words}");
        }
        Part::Passed => panic!("a thinking cut cannot pass"),
    }
}

/// The PDF pass the CLI cannot reach on this Mac (Design Notes, probe
/// reach): a provider that reads PDF passes a PDF fixture whose word the
/// reply names.
#[tokio::test]
async fn a_pdf_file_probe_passes_on_a_provider_that_reads_pdf() {
    let p = FileReader::new(
        ModelCapabilities {
            reads_pdf: true,
            ..ModelCapabilities::default()
        },
        says("MARIGOLD"),
    );
    let pdf = UntrustedData::file(
        "probe:word.pdf",
        FilePart {
            name: "word.pdf".into(),
            media_type: "application/pdf".into(),
            bytes: b"%PDF-1.4 fixture".to_vec(),
        },
    );
    let part = file_probe(
        &p,
        MODEL,
        LIMIT,
        &file_prompt(),
        pdf,
        "MARIGOLD",
        CheckedWindow::no_window_checked(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(part, Part::Passed);
}
