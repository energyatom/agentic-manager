//! Epic 3 story 13 (the story plan of ticket 3.13; owner, 2026-12-03: the
//! sample is never edited, golden-local copies it; AD-12, AD-15, AD-32;
//! DR-234): `agentic golden-local <template folder> <workflow>`, in process
//! through `am_app::cli::golden_local`, on fakes.
//!
//! The rows of the plan's I/O & Edge-Case Matrix this file covers:
//! golden-local on a fake local server (scratch copy made outside the repo,
//! one local model on every model seat, the run, the gate asked on the
//! terminal, the checklist printed with the scratch path; the sample's
//! files byte-identical; only `table_write` and `write_document` journaled
//! as offered), no server (exit 1 naming what to start), `CI` set or no
//! terminal (exit 2, nothing made), the raw switch off and on (nothing / one
//! 0600 untrusted file under the scratch run's runtime folder, no canary in
//! it). The repo scans are `am-e2e/tests/trust/rule_golden_local.rs`.
//!
//! The API these tests fix (the plan's "API the tests fix"):
//!
//! ```text
//! am_app::cli::GoldenContext {
//!     places: Places, identity: Arc<dyn ProjectIdentity>,
//!     terminal: Box<dyn Terminal>, providers: ProvidersFactory,
//!     clock: Arc<dyn Clock>, limits: Arc<ExecLimits>,
//!     egress: Arc<dyn EgressClient>,        // the preflight's local discovery
//!     var: Arc<dyn Fn(&str) -> Option<String> + Send + Sync>,
//!     scratch_base: Option<PathBuf>,        // None = the OS temp dir
//! }
//! am_app::cli::golden_local(args: &[String], ctx, out, err) -> i32   // async
//!     // prints `agentic golden-local: scratch project: <path>`
//! am_app::raw_stream::FileRawStream::for_project(layout: RuntimeLayout, project: ProjectId)
//! am_domain::RawStreamSink::project(&self) -> Option<String>        // default None
//! ```
//!
//! Variables: `AGENTIC_GOLDEN_MODEL` (default `qwen3.5:4b`) on the reserved
//! Account `local-ollama` (`AGENTIC_GOLDEN_ACCOUNT` may name
//! `local-lmstudio`; anything else is refused); `AGENTIC_GOLDEN_RAW_STREAM=1`
//! saves odd local replies. The sample's folder and flow are read from
//! `fixtures/templates/sample.json` (AD-23).
//!
//! No network, no real model, no Keychain. Written before the command
//! exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use am_app::cli::{
    GoldenContext, RunContext, fixed, fixed_with_discovery, golden_local, run, wired_providers,
};
use am_app::runtime::Places;
use am_config::ModelRef;
use am_domain::net::EgressDirectory;
use am_domain::{
    AuditSink, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EgressClient, EgressError,
    EventSink, HttpRequest, HttpResponse, LlmProvider, ModelCapabilities, Part, ProjectId,
    ProviderError, RawStreamSink, RuntimeLayout, SecretStore,
};
use am_store::Reader;
use am_testkit::{FakeEgress, FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use sha2::{Digest, Sha256};

const CLOCK: &str = "2026-12-04T09:00:00Z";
/// Story 4.20 (AD-31): `local-ollama` calls go to Ollama's native chat API;
/// the compatible captures are replayed re-written as its NDJSON.
const OLLAMA_CHAT: &str = "/api/chat";
const RAW_SWITCH: &str = "AGENTIC_GOLDEN_RAW_STREAM";
const MODEL_VAR: &str = "AGENTIC_GOLDEN_MODEL";
const ACCOUNT_VAR: &str = "AGENTIC_GOLDEN_ACCOUNT";
const DEFAULT_MODEL: &str = "qwen3.5:4b";
const OLLAMA: &str = "local-ollama";
const SCRATCH_LINE: &str = "agentic golden-local: scratch project: ";
/// The odd capture: a stray `</think>` in `content` (2026-12-01).
const LEAK: &str = "ollama/chat_thinking_tag_leak.sse";
/// A thinking reply with no stray tag, repeat or empty answer.
const CLEAN: &str = "ollama/chat_thinking.sse";
/// Put in a request header the way am-net puts a key there; never in a file.
const HEADER_CANARY: &str = "canary-golden-header-7c2a-HDRK";
/// The only tools golden-local offers the model (plan, Boundaries).
const OFFERABLE: [&str; 2] = ["table_write", "write_document"];

type Vars = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

fn vars(pairs: &[(&str, &str)]) -> Vars {
    let pairs: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Arc::new(move |name: &str| {
        pairs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    })
}

// ------------------------------------------------------------------ the sample

/// The string value of the first `"<key>": "<value>"` in `text` after each
/// key of `path` in turn (sample.json's keys are unique where it is read;
/// am-app's tests take no JSON crate).
fn json_string(text: &str, path: &[&str]) -> String {
    let mut rest = text;
    for key in path {
        let at = rest
            .find(&format!("\"{key}\""))
            .unwrap_or_else(|| panic!("sample.json has no `{key}`"));
        rest = &rest[at + key.len() + 2..];
    }
    let open = rest.find('"').expect("a string value");
    let rest = &rest[open + 1..];
    rest[..rest.find('"').expect("a closing quote")].to_string()
}

fn sample_text() -> String {
    std::fs::read_to_string(am_testkit::fixture("templates/sample.json")).unwrap()
}

/// The reference sample's folder.
fn sample() -> PathBuf {
    am_testkit::repo_root()
        .join("templates/samples")
        .join(json_string(&sample_text(), &["sample"]))
}

/// The sample's report flow (`report_flow.workflow`).
fn flow() -> String {
    json_string(&sample_text(), &["report_flow", "workflow"])
}

/// Every file under `dir`, by its relative path, with its bytes' sha256.
fn hashes(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for path in files_under(dir) {
        let rel = path
            .strip_prefix(dir)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        out.insert(
            rel,
            hex::encode(Sha256::digest(std::fs::read(&path).unwrap())),
        );
    }
    out
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.map(|e| e.unwrap()) {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else {
            found.push(path);
        }
    }
    found
}

// ------------------------------------------------------------------ the rig

struct Env {
    _dir: tempfile::TempDir,
    places: Places,
    /// Where the scratch project is made (`scratch_base`).
    scratch: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let scratch = dir.path().join("scratch");
    std::fs::create_dir(&scratch).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env {
        _dir: dir,
        places,
        scratch,
    }
}

struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl Ran {
    fn all(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }

    /// The scratch project's path, from its printed line.
    fn scratch(&self) -> PathBuf {
        let line = self
            .out
            .lines()
            .chain(self.err.lines())
            .find_map(|l| l.strip_prefix(SCRATCH_LINE))
            .unwrap_or_else(|| panic!("no `{SCRATCH_LINE}<path>` line: {}", self.all()));
        PathBuf::from(line.trim())
    }
}

/// What the scratch base holds (the scratch projects made).
fn made(scratch: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(scratch)
        .map(|r| r.map(|e| e.unwrap().path()).collect())
        .unwrap_or_default()
}

/// The one project folder under `scratch` (holding `company.yaml`).
fn scratch_project(scratch: &Path) -> Option<PathBuf> {
    files_under(scratch)
        .into_iter()
        .find(|p| p.file_name().is_some_and(|n| n == "company.yaml"))
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

fn project_id(root: &Path) -> ProjectId {
    am_config::read_company(root)
        .unwrap()
        .project_id
        .expect("the scratch project carries its id")
}

impl Env {
    fn context(
        &self,
        terminal: &FakeTerminal,
        providers: am_app::cli::ProvidersFactory,
        egress: Arc<dyn EgressClient>,
        var: Vars,
    ) -> GoldenContext {
        GoldenContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(terminal.clone()),
            providers,
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: am_engine::limits::ExecLimits::new(),
            egress,
            var,
            scratch_base: Some(self.scratch.clone()),
        }
    }

    async fn golden(&self, ctx: GoldenContext) -> Ran {
        let args = vec![sample().to_string_lossy().into_owned(), flow()];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = golden_local(&args, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        self.places.base.project(&project_id(root))
    }

    /// A terminal on which the owner answers the gate: `a`, then (the
    /// Review being tainted) the open Review's id, read from the scratch
    /// project's journal while the prompt waits; then `s` for anything else
    /// shown.
    fn owner_at_the_gate(&self) -> FakeTerminal {
        let term = FakeTerminal::new();
        let later = term.clone();
        let scratch = self.scratch.clone();
        let places = self.places.clone();
        term.line_and("a", move || {
            // Every scratch project under the base (a second run of one
            // env makes a second one): the open Review is in the newest.
            let roots: Vec<PathBuf> = files_under(&scratch)
                .into_iter()
                .filter(|p| p.file_name().is_some_and(|n| n == "company.yaml"))
                .filter_map(|p| p.parent().map(Path::to_path_buf))
                .collect();
            for root in roots {
                let db = places.base.project(&project_id(&root)).state_db();
                let Ok(reader) = Reader::open(&db) else {
                    continue;
                };
                if let Some(item) = reader
                    .open_items()
                    .unwrap_or_default()
                    .into_iter()
                    .find(|i| i.kind.as_str() == "review")
                {
                    later.line(&item.id);
                    break;
                }
            }
            for _ in 0..8 {
                later.line("s");
            }
        });
        term
    }
}

/// Ollama answering with `tags` (a `fixtures/http/ollama/` file) and nothing
/// loaded; LM Studio not answering.
fn ollama_up(tags: &str) -> Arc<FakeEgress> {
    let egress = FakeEgress::new();
    egress.replay("/api/tags", tags);
    egress.replay("/api/ps", "ollama/ps_empty.json");
    egress
}

/// Every request the egress saw went to 127.0.0.1.
fn only_loopback(egress: &FakeEgress) {
    for r in egress.requests() {
        assert!(
            r.url.starts_with("http://127.0.0.1:"),
            "a request left 127.0.0.1: {}",
            r.url
        );
    }
}

/// The scripted local model of a good run: a review request (its
/// instruction asks for a verdict) is accepted, anything else gets a short
/// answer. Records every model the factory was asked for.
struct Model {
    work: FakeLlm,
    review: FakeLlm,
    asked: Mutex<Vec<(String, String)>>,
}

impl Model {
    fn new() -> Arc<Model> {
        Arc::new(Model {
            work: FakeLlm::new(
                (0..40)
                    .map(|_| ScriptedTurn::text("Done: the section is written.").usage(400, 20))
                    .collect(),
            ),
            review: FakeLlm::new(
                (0..10)
                    .map(|_| ScriptedTurn::text("{\"verdict\":\"approve\"}").usage(300, 8))
                    .collect(),
            ),
            asked: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> usize {
        self.work.calls() + self.review.calls()
    }

    fn providers(self: &Arc<Self>) -> am_app::cli::Providers {
        let me = self.clone();
        Arc::new(move |m: &ModelRef| {
            me.asked
                .lock()
                .unwrap()
                .push((m.account.clone(), m.model.clone()));
            Ok(me.clone() as Arc<dyn LlmProvider>)
        })
    }
}

fn asks_for_a_verdict(request: &ChatRequest) -> bool {
    request
        .system
        .iter()
        .any(|i| i.text().contains("\"verdict\""))
        || request.messages.iter().any(|m| {
            m.parts.iter().any(|p| match p {
                Part::Instruction(i) => i.text().contains("\"verdict\""),
                _ => false,
            })
        })
}

impl LlmProvider for Model {
    fn account_id(&self) -> String {
        OLLAMA.into()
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
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        if asks_for_a_verdict(&request) {
            self.review.stream(request, cancel, sink)
        } else {
            self.work.stream(request, cancel, sink)
        }
    }
}

/// A fake that adds a credential header before delegating, the way am-net
/// adds a key: nothing the adapter sees, everything the request carries.
/// The first chat call is answered by `odd`, every later one by `clean`;
/// everything else by `clean`.
struct FirstOdd {
    odd: Arc<FakeEgress>,
    clean: Arc<FakeEgress>,
    chats: AtomicUsize,
}

impl EgressClient for FirstOdd {
    fn send(&self, mut request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        request
            .headers
            .push(("authorization".into(), format!("Bearer {HEADER_CANARY}")));
        if request.url.contains(OLLAMA_CHAT) && self.chats.fetch_add(1, Ordering::SeqCst) == 0 {
            self.odd.send(request)
        } else {
            self.clean.send(request)
        }
    }
}

impl Env {
    /// golden-local on the binary's own factory: the first chat reply is
    /// the stray-tag capture, every later one a clean thinking reply; every
    /// call carries the header canary.
    async fn wired(&self, var: Vars) -> (Ran, Arc<FakeEgress>) {
        let odd = FakeEgress::new();
        odd.replay_as_native(OLLAMA_CHAT, LEAK);
        let clean = FakeEgress::new();
        clean.replay_as_native(OLLAMA_CHAT, CLEAN);
        let calls = Arc::new(FirstOdd {
            odd: odd.clone(),
            clean,
            chats: AtomicUsize::new(0),
        });
        // As the smoke test's wiring (story 3.10, fixture only): the run's
        // window read goes to a recorded Ollama with the model loaded.
        let keyed = am_testkit::Discovering::loaded(calls);
        let maker = Arc::new(
            move |_d: Arc<dyn EgressDirectory>,
                  _s: Arc<dyn SecretStore>,
                  _a: Arc<dyn AuditSink>| { keyed.clone() as Arc<dyn EgressClient> },
        );
        let term = self.owner_at_the_gate();
        let ctx = self.context(
            &term,
            wired_providers(maker),
            ollama_up("ollama/tags.json"),
            var,
        );
        (self.golden(ctx).await, odd)
    }

    /// Every file under the scratch project's raw-stream folder.
    fn raw_files(&self) -> Vec<PathBuf> {
        match scratch_project(&self.scratch) {
            Some(root) => files_under(&self.layout(&root).raw_streams()),
            None => Vec::new(),
        }
    }
}

// ------------------------------------------------------------------ golden-local on a fake server

/// Matrix row "golden-local" and the third acceptance criterion: on a fake
/// Ollama with the model, golden-local makes a scratch copy of the sample
/// in a new folder under the scratch base (outside the repo), with a fresh
/// UUIDv7 id and the one local model on every model seat (no fallback),
/// runs the flow, asks the Owner's gate on the terminal, and prints the
/// checklist with the scratch path. The sample's files are byte-identical
/// after; only `table_write` and `write_document` are journaled as offered;
/// the factory was asked only for the one model; every request went to
/// 127.0.0.1.
#[tokio::test]
async fn golden_local_copies_the_sample_runs_it_and_leaves_the_sample_unchanged() {
    let env = env();
    let before = hashes(&sample());
    let model = Model::new();
    let egress = ollama_up("ollama/tags.json");
    let term = env.owner_at_the_gate();
    let ctx = env.context(
        &term,
        fixed(model.providers()),
        egress.clone(),
        vars(&[("CI", "")]),
    );

    let ran = env.golden(ctx).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        hashes(&sample()),
        before,
        "the reference sample is unchanged"
    );
    let root = ran.scratch();
    let base = env.scratch.canonicalize().unwrap();
    let root_c = root.canonicalize().unwrap();
    assert!(
        root_c.starts_with(&base) && root_c != base,
        "a new folder under the scratch base: {}",
        root.display()
    );
    let repo = am_testkit::repo_root().canonicalize().unwrap();
    assert!(
        !root_c.starts_with(&repo),
        "outside the repo: {}",
        root.display()
    );
    assert!(!root_c.starts_with(sample().canonicalize().unwrap()));

    let id = project_id(&root).to_string();
    assert_eq!(id.len(), 36, "{id}");
    assert_eq!(id.as_bytes()[14], b'7', "a UUIDv7: {id}");
    assert!(
        am_config::read_company(&sample())
            .unwrap()
            .project_id
            .is_none(),
        "the sample itself carries no id"
    );

    let loaded = am_config::load(&root).unwrap();
    let snapshot = loaded
        .snapshot
        .unwrap_or_else(|| panic!("the scratch project loads: {:#?}", loaded.findings));
    let mut model_seats = 0;
    for (seat, s) in snapshot.seats() {
        if let Some(m) = &s.model {
            model_seats += 1;
            assert_eq!(m.account, OLLAMA, "{seat}");
            assert_eq!(m.model, DEFAULT_MODEL, "{seat}");
            assert!(
                s.fallback.is_empty(),
                "fallbacks dropped in the copy: {seat}"
            );
        }
    }
    assert!(model_seats > 1, "every model seat is set");
    let asked: BTreeSet<(String, String)> = model.asked.lock().unwrap().iter().cloned().collect();
    assert_eq!(
        asked,
        [(OLLAMA.to_string(), DEFAULT_MODEL.to_string())]
            .into_iter()
            .collect(),
        "only the one local model was asked for"
    );

    let reader = Reader::open(&env.layout(&root).state_db()).unwrap();
    let runs: Vec<_> = reader
        .runs()
        .unwrap()
        .into_iter()
        .filter(|r| r.workflow == flow())
        .collect();
    assert_eq!(runs.len(), 1, "{runs:#?}");
    assert_eq!(runs[0].status, "succeeded", "{}", ran.all());
    let mut offered = BTreeSet::new();
    for s in reader.steps(&runs[0].id).unwrap() {
        for name in reader.offered_tools(&s.id).unwrap() {
            assert!(
                OFFERABLE.contains(&name.as_str()),
                "`{}` was offered `{name}`",
                s.step_key
            );
            offered.insert(name);
        }
    }
    assert_eq!(
        offered,
        OFFERABLE
            .iter()
            .map(|s| s.to_string())
            .collect::<BTreeSet<_>>(),
        "the journal shows both offered"
    );

    assert!(term.reads() >= 2, "the gate was asked on the terminal");
    let said = ran.all();
    assert!(said.to_lowercase().contains("checklist"), "{said}");
    assert!(
        said.matches(&root.to_string_lossy().into_owned()).count() >= 2,
        "the checklist names the scratch path: {said}"
    );
    // Owner, 2026-12-04 ("Fix the 'section 6' wording"): the closing line
    // names the checklist's "## 5. Send back".
    let checklist = std::fs::read_to_string(
        am_testkit::repo_root().join("docs/3.13-golden-local-checklist.md"),
    )
    .unwrap();
    assert!(checklist.contains("\n## 5. Send back\n"), "{checklist}");
    assert!(
        said.contains("Send back the lines of docs/3.13-golden-local-checklist.md section 5."),
        "{said}"
    );
    assert!(!said.contains("section 6"), "{said}");
    only_loopback(&egress);
    assert!(model.calls() > 0);
}

/// Story 3.13 golden-local fix (owner, 2026-12-04; AD-31), end to end
/// through am-app's plan and the window read on the recorded Ollama
/// listing (`qwen3.5:4b` lists `thinking`, loaded at 32,768): the sample
/// review step, which sets no `max_tokens`, is sent half the window, 16,384.
#[tokio::test]
async fn a_thinking_ollama_review_is_sent_half_its_loaded_window() {
    let env = env();
    let model = Model::new();
    let egress = FakeEgress::new();
    egress.replay("/api/tags", "ollama/tags.json");
    egress.replay("/api/ps", "ollama/ps_loaded.json");
    let term = env.owner_at_the_gate();
    let ctx = env.context(
        &term,
        fixed_with_discovery(model.providers(), egress.clone()),
        egress.clone(),
        vars(&[("CI", "")]),
    );

    let ran = env.golden(ctx).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let reviews = model.review.requests();
    assert!(!reviews.is_empty(), "the review was called: {}", ran.all());
    for r in &reviews {
        assert_eq!(r.max_output_tokens, 16384, "{}", ran.all());
        assert_eq!(r.context_window.tokens(), Some(32768));
    }
    only_loopback(&egress);
}

/// A second run makes a new scratch project (never the first one again):
/// two folders, two different ids, the sample unchanged.
#[tokio::test]
async fn each_run_makes_a_fresh_scratch_project() {
    let env = env();
    let before = hashes(&sample());
    let mut roots = Vec::new();
    for _ in 0..2 {
        let model = Model::new();
        let term = env.owner_at_the_gate();
        let ctx = env.context(
            &term,
            fixed(model.providers()),
            ollama_up("ollama/tags.json"),
            vars(&[]),
        );
        let ran = env.golden(ctx).await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        roots.push(ran.scratch());
    }
    assert_ne!(roots[0], roots[1]);
    assert_ne!(project_id(&roots[0]), project_id(&roots[1]));
    assert_eq!(hashes(&sample()), before);
}

/// `AGENTIC_GOLDEN_MODEL` names another model the server holds: every model
/// seat of the copy is set to it.
#[tokio::test]
async fn the_model_variable_picks_another_local_model() {
    let env = env();
    let model = Model::new();
    let term = env.owner_at_the_gate();
    let ctx = env.context(
        &term,
        fixed(model.providers()),
        ollama_up("ollama/tags.json"),
        vars(&[(MODEL_VAR, "qwen3.8:27b")]),
    );

    let ran = env.golden(ctx).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let snapshot = am_config::load(&ran.scratch()).unwrap().snapshot.unwrap();
    for (seat, s) in snapshot.seats() {
        if let Some(m) = &s.model {
            assert_eq!(
                (m.account.as_str(), m.model.as_str()),
                (OLLAMA, "qwen3.8:27b"),
                "{seat}"
            );
        }
    }
    for (account, m) in model.asked.lock().unwrap().iter() {
        assert_eq!((account.as_str(), m.as_str()), (OLLAMA, "qwen3.8:27b"));
    }
}

/// `AGENTIC_GOLDEN_ACCOUNT` names an Account other than the two reserved
/// local ones: refused in words naming them, before anything is made or
/// asked.
#[tokio::test]
async fn an_account_other_than_the_reserved_local_ones_is_refused() {
    let env = env();
    let model = Model::new();
    let egress = ollama_up("ollama/tags.json");
    let term = FakeTerminal::new();
    let ctx = env.context(
        &term,
        fixed(model.providers()),
        egress.clone(),
        vars(&[(ACCOUNT_VAR, "openai")]),
    );

    let ran = env.golden(ctx).await;

    assert_ne!(ran.code, 0, "{}", ran.all());
    let said = ran.all();
    assert!(
        said.contains("local-ollama") && said.contains("local-lmstudio"),
        "{said}"
    );
    assert!(made(&env.scratch).is_empty(), "nothing was made");
    assert!(egress.requests().is_empty());
    assert_eq!(model.calls(), 0);
}

/// Matrix row "golden-local", error handling: neither port answers. Exit 1,
/// words naming what to start (Ollama, and the model); no model was called;
/// nothing was made; the sample is unchanged.
#[tokio::test]
async fn no_server_exits_one_naming_what_to_start() {
    let env = env();
    let before = hashes(&sample());
    let model = Model::new();
    let egress = FakeEgress::new();
    let term = FakeTerminal::new();
    let ctx = env.context(&term, fixed(model.providers()), egress.clone(), vars(&[]));

    let ran = env.golden(ctx).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let said = ran.all();
    assert!(said.contains("Ollama"), "{said}");
    assert!(said.contains(DEFAULT_MODEL), "{said}");
    assert_eq!(model.calls(), 0);
    only_loopback(&egress);
    assert!(made(&env.scratch).is_empty(), "nothing was made");
    assert_eq!(hashes(&sample()), before);
}

/// The server is up without the model: exit 1 naming the model to load and
/// the models seen; nothing made.
#[tokio::test]
async fn a_server_without_the_model_is_refused_naming_it() {
    let env = env();
    let egress = FakeEgress::new();
    egress.respond(
        "/api/tags",
        am_testkit::FakeResponse::json(
            200,
            r#"{"models":[{"name":"other-model:7b","model":"other-model:7b","capabilities":["completion","tools"]}]}"#,
        ),
    );
    egress.replay("/api/ps", "ollama/ps_empty.json");
    let model = Model::new();
    let term = FakeTerminal::new();
    let ctx = env.context(&term, fixed(model.providers()), egress.clone(), vars(&[]));

    let ran = env.golden(ctx).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let said = ran.all();
    assert!(said.contains(DEFAULT_MODEL), "{said}");
    assert!(said.contains("other-model:7b"), "{said}");
    assert_eq!(model.calls(), 0);
    assert!(made(&env.scratch).is_empty());
}

/// Matrix row "golden-local in CI / piped": a non-empty `CI` refuses (exit
/// 2), even with the raw switch on, before anything is made or asked.
#[tokio::test]
async fn ci_set_refuses_before_anything_is_made() {
    let env = env();
    let model = Model::new();
    let egress = ollama_up("ollama/tags.json");
    let term = FakeTerminal::new();
    let ctx = env.context(
        &term,
        fixed(model.providers()),
        egress.clone(),
        vars(&[("CI", "true"), (RAW_SWITCH, "1")]),
    );

    let ran = env.golden(ctx).await;

    assert_eq!(ran.code, 2, "{}", ran.all());
    assert!(ran.all().contains("CI"), "{}", ran.all());
    assert!(egress.requests().is_empty());
    assert!(made(&env.scratch).is_empty(), "nothing was made");
    assert_eq!(model.calls(), 0);
    assert_eq!(term.reads(), 0);
}

/// Matrix row "golden-local in CI / piped": no terminal refuses (exit 2,
/// words naming the terminal) before anything is made or asked.
#[tokio::test]
async fn a_piped_terminal_is_refused_before_anything_is_made() {
    let env = env();
    let model = Model::new();
    let egress = ollama_up("ollama/tags.json");
    let term = FakeTerminal::piped();
    let ctx = env.context(&term, fixed(model.providers()), egress.clone(), vars(&[]));

    let ran = env.golden(ctx).await;

    assert_eq!(ran.code, 2, "{}", ran.all());
    assert!(ran.all().contains("terminal"), "{}", ran.all());
    assert!(egress.requests().is_empty());
    assert!(made(&env.scratch).is_empty(), "nothing was made");
    assert_eq!(term.reads(), 0);
}

/// Usage: golden-local takes exactly a template folder and a workflow.
#[tokio::test]
async fn golden_local_takes_a_template_folder_and_a_workflow() {
    let env = env();
    let model = Model::new();
    for args in [
        vec![],
        vec![sample().to_string_lossy().into_owned()],
        vec![
            sample().to_string_lossy().into_owned(),
            flow(),
            "extra".to_string(),
        ],
    ] {
        let term = FakeTerminal::new();
        let ctx = env.context(
            &term,
            fixed(model.providers()),
            ollama_up("ollama/tags.json"),
            vars(&[]),
        );
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = golden_local(&args, ctx, &mut out, &mut err).await;
        assert_eq!(code, 2, "{args:?}: {}", String::from_utf8_lossy(&err));
    }
    assert!(made(&env.scratch).is_empty());
}

// ------------------------------------------------------------------ the raw switch

/// Matrix row "Raw switch off": the switch unset, `0` or empty, and a reply
/// with a stray think tag: nothing is saved.
#[tokio::test]
async fn with_the_raw_switch_off_nothing_is_saved() {
    for var in [
        vars(&[]),
        vars(&[(RAW_SWITCH, "0")]),
        vars(&[(RAW_SWITCH, "")]),
    ] {
        let env = env();
        let (ran, _) = env.wired(var).await;
        assert!(
            scratch_project(&env.scratch).is_some(),
            "the run was made: {}",
            ran.all()
        );
        assert!(env.raw_files().is_empty(), "{:?}", env.raw_files());
    }
}

/// Matrix row "Raw switch on" and the fourth acceptance criterion: one odd
/// reply (a stray `</think>`) saves one file under the scratch run's
/// runtime folder (`RuntimeLayout::raw_streams()`), mode 0600 in a 0700
/// folder, named `<run>-<step>-<n>.raw.untrusted`, its first line a JSON
/// header with `untrusted: true`, response bytes only: no credential header
/// canary, none of the request's words.
#[tokio::test]
async fn with_the_raw_switch_on_one_odd_reply_is_one_private_untrusted_file() {
    let env = env();

    let (ran, odd) = env.wired(vars(&[(RAW_SWITCH, "1")])).await;

    let root = scratch_project(&env.scratch)
        .unwrap_or_else(|| panic!("the scratch project was made: {}", ran.all()));
    let files = env.raw_files();
    assert_eq!(files.len(), 1, "{files:?}\n{}", ran.all());
    let file = &files[0];
    let layout = env.layout(&root);
    assert!(file.starts_with(layout.raw_streams()), "{}", file.display());
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.ends_with(".raw.untrusted"), "{name}");
    let run_id = Reader::open(&layout.state_db())
        .unwrap()
        .runs()
        .unwrap()
        .into_iter()
        .find(|r| r.workflow == flow())
        .unwrap()
        .id;
    assert!(name.starts_with(&run_id), "<run>-<step>-<n>: {name}");
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(file), 0o600);
    assert_eq!(mode(&layout.raw_streams()), 0o700);
    let text = String::from_utf8(std::fs::read(file).unwrap()).unwrap();
    let header = text.lines().next().unwrap().replace(' ', "");
    assert!(
        header.starts_with('{') && header.ends_with('}') && header.contains("\"untrusted\":true"),
        "first line is a JSON header marking it untrusted: {header}"
    );
    assert!(text.contains("</think>"), "the response bytes");
    assert!(!text.contains(HEADER_CANARY), "no credential");
    assert!(
        odd.requests()
            .iter()
            .any(|r| r.headers.iter().any(|(_, v)| v.contains(HEADER_CANARY))),
        "setup: the canary was on the request"
    );
    let snapshot = am_config::load(&root).unwrap().snapshot.unwrap();
    for s in snapshot.seats().values() {
        assert!(
            !text.contains(s.instructions.trim()),
            "no request words in the file"
        );
    }
}

// ------------------------------------------------------------------ the sink's own project

/// What `RawStreamSink::odd` was called with; it answers `project()` with
/// the project it was made for.
struct Recorder {
    project: Option<String>,
    calls: Mutex<Vec<String>>,
}

impl RawStreamSink for Recorder {
    fn odd(&self, account: &str, _run_id: &str, _step_id: &str, _bytes: &[u8]) {
        self.calls.lock().unwrap().push(account.to_string());
    }
    fn project(&self) -> Option<String> {
        self.project.clone()
    }
}

/// A sink that keeps the trait's default `project()`.
struct Plain;

impl RawStreamSink for Plain {
    fn odd(&self, _account: &str, _run_id: &str, _step_id: &str, _bytes: &[u8]) {}
}

/// `RawStreamSink::project()` is `None` by default; `FileRawStream::new`
/// keeps that, `FileRawStream::for_project` answers with its project's id.
#[test]
fn a_sink_names_its_project_only_when_made_for_one() {
    let dir = tempfile::tempdir().unwrap();
    let layout = RuntimeLayout::at(dir.path().join("runtime"));
    let id = ProjectId::mint();

    assert_eq!(Plain.project(), None);
    assert_eq!(
        am_app::raw_stream::FileRawStream::new(layout.clone()).project(),
        None
    );
    assert_eq!(
        am_app::raw_stream::FileRawStream::for_project(layout, id).project(),
        Some(id.to_string())
    );
}

/// A write failure of a project's sink is a warning, never a panic: the
/// folder cannot be made because a file is in its way.
#[test]
fn a_project_sinks_write_failure_is_survived() {
    let dir = tempfile::tempdir().unwrap();
    let layout = RuntimeLayout::at(dir.path().join("runtime"));
    std::fs::create_dir_all(layout.dir()).unwrap();
    std::fs::write(layout.raw_streams(), "in the way").unwrap();
    let sink = am_app::raw_stream::FileRawStream::for_project(layout.clone(), ProjectId::mint());

    sink.odd("local-ollama", "run-1", "note", b"data: x\n\n");

    assert_eq!(
        std::fs::read_to_string(layout.raw_streams()).unwrap(),
        "in the way"
    );
    assert_eq!(sink.warnings().len(), 1, "{:?}", sink.warnings());
}

/// A stream copy of `fixtures/projects/thinking-local` with `id` as its
/// `project_id`.
fn thinking_project(env: &Env, id: &str) -> PathBuf {
    let root = env.scratch.join("thinking");
    am_testkit::copy_tree(&am_testkit::fixture("projects/thinking-local"), &root);
    let file = root.join("company.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{text}project_id: {id}\n")).unwrap();
    root.canonicalize().unwrap()
}

/// `agentic run hello` on `root` over the binary's factory on a FakeEgress
/// replaying the stray-tag stream, with `sink` as the context's raw-stream
/// sink.
async fn run_hello(env: &Env, root: &Path, sink: Arc<dyn RawStreamSink>) {
    let egress = FakeEgress::new();
    egress.replay_as_native(OLLAMA_CHAT, LEAK);
    let egress = am_testkit::Discovering::loaded(egress);
    let maker = Arc::new(
        move |_d: Arc<dyn EgressDirectory>, _s: Arc<dyn SecretStore>, _a: Arc<dyn AuditSink>| {
            egress.clone() as Arc<dyn EgressClient>
        },
    );
    let ctx = RunContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: wired_providers(maker),
        clock: am_testkit::FakeClock::at(CLOCK),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: Some(sink),
    };
    let argv = vec![
        "hello".to_string(),
        "--project".to_string(),
        root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&argv, ctx, &mut out, &mut err).await;
    assert_eq!(
        code,
        0,
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
}

/// The run's filter accepts the sink's own project (as it accepts the smoke
/// project): a sink made for a project reaches that project's reserved
/// local Account calls.
#[tokio::test]
async fn a_sink_made_for_a_project_reaches_that_projects_calls() {
    let env = env();
    let id = ProjectId::mint().to_string();
    let root = thinking_project(&env, &id);
    let sink = Arc::new(Recorder {
        project: Some(id),
        calls: Mutex::new(Vec::new()),
    });

    run_hello(&env, &root, sink.clone()).await;

    assert_eq!(*sink.calls.lock().unwrap(), vec![OLLAMA.to_string()]);
}

/// …and never another project's: the switch saves only for the scratch
/// project golden-local made.
#[tokio::test]
async fn a_sink_made_for_a_project_never_reaches_another() {
    let env = env();
    let root = thinking_project(&env, &ProjectId::mint().to_string());
    let sink = Arc::new(Recorder {
        project: Some(ProjectId::mint().to_string()),
        calls: Mutex::new(Vec::new()),
    });

    run_hello(&env, &root, sink.clone()).await;

    assert!(sink.calls.lock().unwrap().is_empty());
}

/// Opus review round 1 (low): a sink made for a project is decided by its
/// own binding alone, so it never reaches the fixed smoke project's calls
/// either.
#[tokio::test]
async fn a_sink_made_for_a_project_never_reaches_the_smoke_project() {
    let env = env();
    let root = thinking_project(&env, am_app::smoke::SMOKE_PROJECT_ID);
    let sink = Arc::new(Recorder {
        project: Some(ProjectId::mint().to_string()),
        calls: Mutex::new(Vec::new()),
    });

    run_hello(&env, &root, sink.clone()).await;

    assert!(sink.calls.lock().unwrap().is_empty());
}

// ------------------------------------------------------------------ the binary

/// The shipped binary dispatches `golden-local`: with stdin a pipe it is
/// refused before anything is made (exit 2, words naming the terminal),
/// HOME and the OS temp dir in a temporary folder. It is a subcommand, not
/// a flag of `run`.
#[test]
fn the_binary_dispatches_golden_local_and_refuses_a_pipe() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let tmp = dir.path().join("tmp");
    std::fs::create_dir(&home).unwrap();
    std::fs::create_dir(&tmp).unwrap();
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_agentic"))
        .arg("golden-local")
        .arg(sample())
        .arg(flow())
        .env("HOME", &home)
        .env("TMPDIR", &tmp)
        .env("XDG_DATA_HOME", dir.path().join("xdg"))
        .env_remove("CI")
        .env_remove(RAW_SWITCH)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(o.status.code(), Some(2), "{said}");
    assert!(said.contains("terminal"), "{said}");
    assert!(
        !said.contains("usage: agentic serve"),
        "dispatched, not unknown: {said}"
    );
    assert!(made(&tmp).is_empty(), "nothing was made in the temp dir");
}
