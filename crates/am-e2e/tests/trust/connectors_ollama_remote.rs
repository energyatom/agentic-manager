//! Story 4.17b trust test (DR-359 (4), AD-39, AD-10): a `local-ollama`
//! model is off this Mac not only by its `-cloud`/`:cloud` name tag but
//! also when Ollama itself reports it running elsewhere (`/api/show`'s
//! `remote_host` or `remote_model`), or when that report could not be read.
//! The engine asks the step's provider (`LlmProvider::reports_off_this_mac`)
//! beside the name rule.
//!
//! Through `agentic run` on the drop rig (`consume` reads `drops`), the seat
//! on `local-ollama` with a model whose name carries no tag
//! (`gpt-oss:120b`): a provider that reports it off this Mac is refused the
//! records with 0 bytes sent and is never called; the same provider
//! reporting it on this Mac reads them. FakeLlm only; no network. Written
//! before the provider method exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

use std::sync::Arc;

use am_app::cli::RunContext;
use am_config::ModelRef;
use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EventSink, LlmProvider, ModelCapabilities,
    Part, ProviderError,
};
use am_testkit::{FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use drop_rig::{Env, Ran, sha256};

const SOURCE: &str = "drops";
/// An Ollama model id with no `-cloud`/`:cloud` tag.
const UNTAGGED: &str = "gpt-oss:120b";

/// A FakeLlm that says what Ollama reported about where its model runs.
struct Reported {
    llm: Arc<FakeLlm>,
    off: bool,
}

impl LlmProvider for Reported {
    fn account_id(&self) -> String {
        "local-ollama".into()
    }
    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.llm.capabilities(model)
    }
    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        self.llm.check_file_parts(request)
    }
    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        self.llm.stream(request, cancel, sink)
    }
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        self.off
    }
}

/// `agentic run consume` on the fixture, every model served by `provider`.
async fn run_read(env: &Env, provider: Arc<Reported>) -> Ran {
    let providers: am_app::cli::Providers =
        Arc::new(move |_model: &ModelRef| Ok(provider.clone() as Arc<dyn LlmProvider>));
    let ctx = RunContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new(drop_rig::HOST)),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(providers),
        clock: am_testkit::FakeClock::at("2026-12-17T09:00:00Z"),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let argv = vec![
        "consume".to_string(),
        "--project".to_string(),
        env.root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::run(&argv, ctx, &mut out, &mut err).await;
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// The labels of the record parts of `llm`'s request `i`.
fn record_labels(llm: &FakeLlm, i: usize) -> Vec<String> {
    let mut out: Vec<String> = llm.requests()[i]
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter_map(|p| match p {
            Part::Untrusted(d) if d.label().starts_with("source:") => Some(d.label().to_string()),
            _ => None,
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The drop rig with one loaded file, its seat on `local-ollama` serving
/// the untagged model.
async fn on_ollama(words: &[u8]) -> Env {
    let env = Env::confirmed();
    env.put(SOURCE, "one.txt", words);
    assert_eq!(env.load(SOURCE).await.code, 0);
    let seat = env.root.join("seats/keeper.md");
    let original = std::fs::read_to_string(&seat).unwrap();
    std::fs::write(
        &seat,
        original
            .replace("account: local-lmstudio", "account: local-ollama")
            .replace("model: example-local", &format!("model: {UNTAGGED}")),
    )
    .unwrap();
    env
}

#[tokio::test]
async fn records_are_refused_to_a_model_ollama_reports_as_running_elsewhere() {
    let words = b"words for a model Ollama runs elsewhere\n";
    let env = on_ollama(words).await;
    let llm = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("read")]));
    let refused = run_read(
        &env,
        Arc::new(Reported {
            llm: llm.clone(),
            off: true,
        }),
    )
    .await;
    assert_ne!(refused.code, 0, "{}", refused.all());
    assert_eq!(llm.calls(), 0, "the model is never called");
    let all = refused.all();
    assert!(all.contains("0 bytes"), "{all}");
    assert!(
        all.contains("a model Ollama reports as running elsewhere"),
        "the refusal names Ollama's report: {all}"
    );
    assert!(
        !all.contains("words for a model Ollama runs elsewhere"),
        "nothing of the record is shown or sent"
    );
}

#[tokio::test]
async fn records_are_read_by_a_model_ollama_reports_on_this_mac() {
    let words = b"words for a model on this Mac\n";
    let env = on_ollama(words).await;
    let llm = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("read")]));
    let ran = run_read(
        &env,
        Arc::new(Reported {
            llm: llm.clone(),
            off: false,
        }),
    )
    .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(llm.calls(), 1);
    assert_eq!(
        record_labels(&llm, 0),
        vec![format!("source:{SOURCE}/one.txt@{}", sha256(words))]
    );
}
