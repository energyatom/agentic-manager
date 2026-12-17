//! Story 2.6 (DR-221, Q3; matrix rows 30, 31, 33): `agentic run` on a
//! local thinking model, through the binary's own provider factory
//! (`am_app::cli::wired_providers`) over a FakeEgress maker that replays the
//! owner's Ollama captures (`fixtures/http/ollama/chat_thinking*.sse`) and
//! the derived `openai_compat/reasoning_canary.sse`. The answer is the
//! step's output; the reasoning is kept apart: in no store, WAL, log, user
//! store or CLI output; a reply cut while thinking fails in words. The
//! thinking's tokens settle as output tokens (owner, 2026-11-30). No
//! network, no real model, no Keychain. Written before 2.6's build.
//!
//! What these tests pin (plan, "API the tests fix"):
//!
//! ```text
//! am_app::cli::RunContext { providers: ProvidersFactory, .. }
//! am_app::cli::wired_providers(egress: RunEgress) -> ProvidersFactory
//! RunEgress = Arc<dyn Fn(Arc<dyn EgressDirectory>, Arc<dyn SecretStore>,
//!                        Arc<dyn AuditSink>) -> Arc<dyn EgressClient> + Send + Sync>
//! ```
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{RunContext, wired_providers};
use am_app::runtime::Places;
use am_domain::{
    AuditSink, Caller, EgressClient, EgressDirectory, HttpMethod, RuntimeLayout, SecretStore,
};
use am_store::Reader;
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeTerminal};
use first_load::run;

/// The run's clock.
const CLOCK: &str = "2026-11-30T09:00:00Z";

/// Ollama's chat endpoint, the one URL a run on `local-ollama` calls.
/// Story 4.20 (AD-31): `local-ollama` calls go to Ollama's native chat API;
/// the compatible captures are replayed re-written as its NDJSON.
const OLLAMA_CHAT: &str = "http://127.0.0.1:11434/api/chat";

/// The canary the derived fixture's reasoning holds, and its answer never.
const CANARY: &str = "REASONING-CANARY-7f3a";

/// A sentence of the owner's capture's reasoning (`chat_thinking.sse`),
/// never part of its answer.
const CAPTURED_THOUGHT: &str = "Analyze the";

/// A temporary HOME with its places, and a folder for projects.
struct Env {
    dir: tempfile::TempDir,
    places: Places,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env { dir, places }
}

struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl Env {
    /// A stream copy of `fixtures/projects/thinking-local`.
    fn project(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        am_testkit::copy_tree(&am_testkit::fixture("projects/thinking-local"), &root);
        root.canonicalize().unwrap()
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = am_config::read_company(root)
            .unwrap()
            .project_id
            .expect("the run gave the project an id");
        self.places.base.project(&id)
    }

    /// `agentic run <workflow> --project <root>` with the binary's own
    /// factory over a maker that hands back `egress` (and keeps the
    /// directory, store and sink it was given unused).
    async fn run(&self, root: &Path, workflow: &str, egress: Arc<FakeEgress>) -> Ran {
        // Story 3.10 (manager-approved, fixture only): the window read goes
        // to a recorded Ollama with `qwen3.5:4b` loaded; `egress` sees the
        // model calls.
        let egress = am_testkit::Discovering::loaded(egress);
        let maker = Arc::new(
            move |_directory: Arc<dyn EgressDirectory>,
                  _secrets: Arc<dyn SecretStore>,
                  _audit: Arc<dyn AuditSink>| {
                egress.clone() as Arc<dyn EgressClient>
            },
        );
        let ctx = RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: wired_providers(maker),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: am_engine::limits::ExecLimits::new(),
            raw_stream: None,
        };
        let argv: Vec<String> = vec![
            workflow.to_string(),
            "--project".into(),
            root.to_string_lossy().into_owned(),
        ];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }
}

/// Every file under `dir`, recursively.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// The files under `dir` whose bytes hold `needle`.
fn holding(dir: &Path, needle: &str) -> Vec<PathBuf> {
    files_under(dir)
        .into_iter()
        .filter(|p| {
            std::fs::read(p)
                .map(|bytes| bytes.windows(needle.len()).any(|w| w == needle.as_bytes()))
                .unwrap_or(false)
        })
        .collect()
}

/// Rows 30 and 33, and the owner's "thinking tokens count as output":
/// `hello` on `alpha` (`local-ollama › qwen3.5:4b`) through the binary's
/// factory succeeds; its one request is Ollama's chat endpoint for the
/// seat; the step's output is the capture's answer only; the call holds the
/// capture's 27 input and 412 output tokens (the thinking counted as
/// output) and settles 0 (on this Mac). Then a run whose reasoning holds a
/// canary: the canary is nowhere at rest (the runtime folder with its store,
/// WAL and logs; the user store; every file under HOME) and not in the
/// command's output, while the step's output is the answer.
#[tokio::test]
async fn a_thinking_model_answers_and_its_reasoning_is_nowhere() {
    let env = env();

    // The owner's capture.
    let root = env.project("thinking");
    let fake = FakeEgress::new();
    fake.replay_as_native(OLLAMA_CHAT, "ollama/chat_thinking.sse");
    let ran = env.run(&root, "hello", fake.clone()).await;
    assert_eq!(ran.code, 0, "out: {}\nerr: {}", ran.out, ran.err);
    assert!(ran.out.contains(" succeeded"), "{}", ran.out);

    let requests = fake.requests();
    assert_eq!(requests.len(), 1, "one call: {requests:?}");
    let request = &requests[0];
    assert_eq!(request.method, HttpMethod::Post);
    assert_eq!(request.url, OLLAMA_CHAT);
    assert_eq!(
        request.caller,
        Some(Caller::Account {
            account: "local-ollama".into(),
            seat: Some("alpha".into()),
        })
    );
    assert!(request.auth.is_none(), "no credential on a local Account");

    let reader = Reader::open(&env.layout(&root).state_db()).unwrap();
    let runs = reader.runs().unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, "succeeded");
    let steps = reader.steps(&runs[0].id).unwrap();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].output.as_deref(), Some("one\ntwo\nthree"));
    let calls = reader.calls_for_run(&runs[0].id).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        (calls[0].input_tokens, calls[0].output_tokens),
        (Some(27), Some(412)),
        "the thinking's tokens are output tokens"
    );
    let ledger = reader.ledger_for_run(&runs[0].id).unwrap();
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger[0].state, "settled");
    assert_eq!(ledger[0].settled_micro_usd, Some(0), "local: free");
    assert_eq!(ledger[0].local, Some(true));
    drop(reader);
    assert!(
        holding(env.dir.path(), CAPTURED_THOUGHT).is_empty(),
        "the capture's reasoning is at rest: {:?}",
        holding(env.dir.path(), CAPTURED_THOUGHT)
    );
    assert!(!ran.out.contains(CAPTURED_THOUGHT) && !ran.err.contains(CAPTURED_THOUGHT));

    // The canary.
    let root = env.project("canary");
    let fake = FakeEgress::new();
    fake.replay_as_native(OLLAMA_CHAT, "openai_compat/reasoning_canary.sse");
    let ran = env.run(&root, "hello", fake.clone()).await;
    assert_eq!(ran.code, 0, "out: {}\nerr: {}", ran.out, ran.err);
    let reader = Reader::open(&env.layout(&root).state_db()).unwrap();
    let runs = reader.runs().unwrap();
    let steps = reader.steps(&runs[0].id).unwrap();
    assert_eq!(steps[0].output.as_deref(), Some("The answer is 4."));
    drop(reader);
    assert!(!ran.out.contains(CANARY), "{}", ran.out);
    assert!(!ran.err.contains(CANARY), "{}", ran.err);
    for at_rest in [
        env.layout(&root).dir().to_path_buf(),
        env.places.app_data.clone(),
        env.dir.path().to_path_buf(),
    ] {
        let found = holding(&at_rest, CANARY);
        assert!(found.is_empty(), "the canary is at rest in {found:?}");
    }
}

/// Row 31 through the binary's factory: `cut` (`max_tokens: 64`) on the
/// owner's cut capture, whose 64 tokens all went on thinking, fails in
/// words; never an empty success. The request carried the step's 64.
#[tokio::test]
async fn a_reply_cut_while_thinking_fails_the_run_in_words() {
    let env = env();
    let root = env.project("cut");
    let fake = FakeEgress::new();
    fake.replay_as_native(OLLAMA_CHAT, "ollama/chat_thinking_cut.sse");
    let ran = env.run(&root, "cut", fake.clone()).await;

    assert_eq!(ran.code, 1, "out: {}\nerr: {}", ran.out, ran.err);
    assert!(ran.out.contains(" failed"), "{}", ran.out);
    let said = format!("{}{}", ran.out, ran.err);
    assert!(
        said.contains("the reply was cut off at the step's output limit of 64 tokens (max_tokens) while the model was still thinking; nothing of its answer arrived"),
        "{said}"
    );
    let requests = fake.requests();
    assert_eq!(requests.len(), 1, "no retry, no switch: {requests:?}");
    let body = String::from_utf8_lossy(&requests[0].body).into_owned();
    // Story 4.20: the native reply budget, with the checked window.
    assert!(body.contains("\"num_predict\":64"), "{body}");
    assert!(body.contains("\"num_ctx\":32768"), "{body}");
    let reader = Reader::open(&env.layout(&root).state_db()).unwrap();
    let runs = reader.runs().unwrap();
    assert_eq!(runs[0].status, "failed");
    let steps = reader.steps(&runs[0].id).unwrap();
    assert_eq!(steps[0].status, "failed");
    assert_eq!(steps[0].output, None);
}

/// The owner's live capture of a leaked `</think>` (2026-12-01,
/// `ollama/chat_thinking_tag_leak.sse`): Ollama sent the end of the
/// model's thinking and a literal `</think>` as `content`, then the answer.
const LEAK: &str = "ollama/chat_thinking_tag_leak.sse";

/// Story 2.6 review (owner, 2026-12-01): on the leak capture, `hello`
/// succeeds with the answer only as the step's output; the tag is nowhere
/// at rest or in the command's output; the call's 235 output tokens
/// (thinking and the leaked text included) settle as output. A two-step
/// workflow's second request (whose input is the first step's output)
/// carries no tag: the leaked text never reaches a later prompt.
#[tokio::test]
async fn a_leaked_think_tag_is_kept_out_of_the_output_and_later_prompts() {
    let env = env();
    let root = env.project("leak");
    let fake = FakeEgress::new();
    fake.replay_as_native(OLLAMA_CHAT, LEAK);
    let ran = env.run(&root, "hello", fake.clone()).await;
    assert_eq!(ran.code, 0, "out: {}\nerr: {}", ran.out, ran.err);
    let reader = Reader::open(&env.layout(&root).state_db()).unwrap();
    let runs = reader.runs().unwrap();
    assert_eq!(runs[0].status, "succeeded");
    let steps = reader.steps(&runs[0].id).unwrap();
    assert_eq!(steps[0].output.as_deref(), Some("one\ntwo\nthree"));
    let calls = reader.calls_for_run(&runs[0].id).unwrap();
    assert_eq!(
        (calls[0].input_tokens, calls[0].output_tokens),
        (Some(27), Some(235)),
        "the leaked thinking's tokens are output tokens"
    );
    drop(reader);
    assert!(
        holding(env.dir.path(), "</think>").is_empty(),
        "the tag is at rest: {:?}",
        holding(env.dir.path(), "</think>")
    );
    assert!(!ran.out.contains("</think>") && !ran.err.contains("</think>"));

    // Two steps: the second step's request holds the first's output only.
    std::fs::write(
        root.join("workflows/twice.yaml"),
        "schema_version: 2\nname: Twice\nteam: core\ndescription: Two steps on the local thinking model.\nsteps:\n  - id: first\n    seat: alpha\n    instruction: Count from one to three in words, one word per line, and nothing else.\n  - id: second\n    seat: alpha\n    instruction: Count from one to three in words, one word per line, and nothing else.\n",
    )
    .unwrap();
    let fake = FakeEgress::new();
    fake.replay_as_native(OLLAMA_CHAT, LEAK);
    let ran = env.run(&root, "twice", fake.clone()).await;
    assert_eq!(ran.code, 0, "out: {}\nerr: {}", ran.out, ran.err);
    let requests = fake.requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    let second = String::from_utf8_lossy(&requests[1].body).into_owned();
    assert!(
        second.contains("one\\ntwo\\nthree"),
        "the first step's output: {second}"
    );
    assert!(
        !second.contains("think>"),
        "the tag reached a later prompt: {second}"
    );
}

/// Story 2.6 review: when nothing is left after the tag, the run fails in
/// words; never an empty success.
#[tokio::test]
async fn a_think_tag_with_nothing_after_it_fails_the_run_in_words() {
    let env = env();
    let root = env.project("empty");
    let fake = FakeEgress::new();
    fake.respond(
        OLLAMA_CHAT,
        am_testkit::native_response(&am_testkit::ollama_native_from_sse(
            concat!(
                "data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"qwen3.5:4b\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\",\"reasoning\":\"plan\"},\"finish_reason\":null}]}\n\n",
                "data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"qwen3.5:4b\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"draft</think>\\n\"},\"finish_reason\":\"stop\"}]}\n\n",
                "data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"qwen3.5:4b\",\"choices\":[],\"usage\":{\"prompt_tokens\":27,\"completion_tokens\":9,\"total_tokens\":36}}\n\n",
                "data: [DONE]\n\n"
            )
            .as_bytes(),
        )),
    );
    let ran = env.run(&root, "hello", fake.clone()).await;
    assert_eq!(ran.code, 1, "out: {}\nerr: {}", ran.out, ran.err);
    let said = format!("{}{}", ran.out, ran.err);
    assert!(
        said.contains("the model thought (9 characters) and gave no answer"),
        "{said}"
    );
    assert!(!said.contains("</think>"), "{said}");
}

/// Run 6 of the owner's live reruns (a second, stray `</think>` after the
/// answer): the step's output is the answer only, no tag at rest, the
/// call's 223 output tokens settle as output.
#[tokio::test]
async fn a_second_stray_think_tag_is_kept_out_of_the_step_output() {
    let env = env();
    let root = env.project("twice");
    let fake = FakeEgress::new();
    fake.replay_as_native(OLLAMA_CHAT, "ollama/chat_thinking_tag_leak_twice.sse");
    let ran = env.run(&root, "hello", fake.clone()).await;
    assert_eq!(ran.code, 0, "out: {}\nerr: {}", ran.out, ran.err);
    let reader = Reader::open(&env.layout(&root).state_db()).unwrap();
    let runs = reader.runs().unwrap();
    let steps = reader.steps(&runs[0].id).unwrap();
    assert_eq!(steps[0].output.as_deref(), Some("One\nTwo\nThree"));
    let calls = reader.calls_for_run(&runs[0].id).unwrap();
    assert_eq!(
        (calls[0].input_tokens, calls[0].output_tokens),
        (Some(27), Some(223))
    );
    drop(reader);
    assert!(holding(env.dir.path(), "think>").is_empty());
    assert!(!ran.out.contains("think>") && !ran.err.contains("think>"));
}
