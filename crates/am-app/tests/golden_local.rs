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
//!     source: SourceReader,                 // story 4.13: the commit and its tracked files
//! }
//! // Story 4.13: `--record` leaves AppDataLayout::golden_record(sha), mode 600
//! am_app::golden_record::{SourceReader, SourceState { sha, clean }, repo_state(&Path)}
//! am_app::cli::golden_local(args: &[String], ctx, out, err) -> i32   // async
//!     // prints `agentic golden-local: scratch project: <path>`
//! am_app::raw_stream::FileRawStream::for_project(layout: RuntimeLayout, project: ProjectId)
//! am_domain::RawStreamSink::project(&self) -> Option<String>        // default None
//! // Story 4.21 (golden-local seeds labelled test rows into the scratch copy):
//! //   agentic golden-local <template folder> <workflow> [--seed-rows <file>]
//! //   prints `agentic golden-local: seeded <n> test rows into table <id> of the scratch copy`
//! am_app::cli::seed_test_rows(places: &Places, identity: &dyn ProjectIdentity,
//!     root: &Path, template: &Path, seed: &Path) -> Result<usize, String>
//! ```
//!
//! Variables: `AGENTIC_GOLDEN_MODEL` (default `qwen3.5:4b`) on the reserved
//! Account `local-ollama` (`AGENTIC_GOLDEN_ACCOUNT` may name
//! `local-lmstudio`; anything else is refused); `AGENTIC_GOLDEN_RAW_STREAM=1`
//! saves odd local replies; `AGENTIC_GOLDEN_REVIEWER_MODEL` (owner,
//! 2026-12-07) names the model of the workflow's reviewer seats. The sample's folder and flow are read from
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

#[path = "support/first_load.rs"]
mod first_load;
#[path = "support/pasted.rs"]
mod pasted;
use am_app::cli::{
    GoldenContext, RunContext, fixed, fixed_with_discovery, golden_local, seed_test_rows,
    wired_providers,
};
use am_app::golden_record::{SourceReader, SourceState, repo_state};
use am_app::runtime::Places;
use am_config::ModelRef;
use am_domain::net::EgressDirectory;
use am_domain::{
    Actor, AuditSink, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EgressClient, EgressError,
    EventSink, HttpRequest, HttpResponse, LlmProvider, ModelCapabilities, Part, ProjectId,
    ProviderError, RawStreamSink, RuntimeLayout, SecretStore, Taint, UntrustedContent,
};
use am_store::Reader;
use am_testkit::{FakeEgress, FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use first_load::run;
use sha2::{Digest, Sha256};

const CLOCK: &str = "2026-12-04T09:00:00Z";
/// Story 4.20 (AD-31): `local-ollama` calls go to Ollama's native chat API;
/// the compatible captures are replayed re-written as its NDJSON.
const OLLAMA_CHAT: &str = "/api/chat";
const RAW_SWITCH: &str = "AGENTIC_GOLDEN_RAW_STREAM";
const MODEL_VAR: &str = "AGENTIC_GOLDEN_MODEL";
const ACCOUNT_VAR: &str = "AGENTIC_GOLDEN_ACCOUNT";
const REVIEWER_VAR: &str = "AGENTIC_GOLDEN_REVIEWER_MODEL";
const BIG_MODEL: &str = "qwen3.8:27b";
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

/// Story 4.13: the commit the fakes say golden-local runs from.
const SHA: &str = "4130000000000000000000000000000000000abc";

type Vars = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// A repository that stays at `sha`, its tracked files `clean` or not.
fn source_at(sha: &str, clean: bool) -> SourceReader {
    sources(vec![Ok((sha, clean))])
}

/// A repository whose reads answer `states` in turn, the last one for good.
fn sources(states: Vec<Result<(&str, bool), &str>>) -> SourceReader {
    let states: Vec<Result<SourceState, String>> = states
        .into_iter()
        .map(|s| {
            s.map(|(sha, clean)| SourceState {
                sha: sha.to_string(),
                clean,
            })
            .map_err(str::to_string)
        })
        .collect();
    let read = AtomicUsize::new(0);
    Arc::new(move || {
        let n = read.fetch_add(1, Ordering::SeqCst);
        states[n.min(states.len() - 1)].clone()
    })
}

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
    env_with("scratch")
}

/// The scratch projects are made in a folder called `scratch`.
fn env_with(scratch: &str) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let scratch = dir.path().join(scratch);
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
            source: source_at(SHA, true),
        }
    }

    async fn golden(&self, ctx: GoldenContext) -> Ran {
        self.golden_with::<&str>(ctx, &[]).await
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

    /// A model whose every review returns the work (story 4.26: the
    /// reviewer returns past its `max_returns`, so the gate escalates).
    fn returning() -> Arc<Model> {
        Arc::new(Model {
            work: FakeLlm::new(
                (0..40)
                    .map(|_| ScriptedTurn::text("Done: the section is written.").usage(400, 20))
                    .collect(),
            ),
            review: FakeLlm::new(
                (0..10)
                    .map(|_| {
                        ScriptedTurn::text(
                            "{\"verdict\":\"return\",\"note\":\"The input's figure looks wrong.\"}",
                        )
                        .usage(300, 8)
                    })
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
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }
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
        self.wired_with(var, &[]).await
    }

    async fn wired_with(&self, var: Vars, options: &[&str]) -> (Ran, Arc<FakeEgress>) {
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
        (self.golden_with(ctx, options).await, odd)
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

/// Story 4.26 (AD-42 *Escalation to a person*; verify (7)): when the
/// review returns past its `max_returns`, golden-local asks the owner the
/// escalated Review item on the terminal; when the owner leaves it open,
/// the closing words say plainly that the run waits for the owner's Review
/// item (named by its id) and how to answer it, never "the run did not
/// succeed". Waiting is not a failure: the exit code is 0.
#[tokio::test]
async fn an_escalated_review_waits_for_the_owner_and_says_how_to_answer_it() {
    // Story 12.43: a folder whose name holds shell characters.
    let env = env_with(pasted::ODD);
    let model = Model::returning();
    let egress = ollama_up("ollama/tags.json");
    // The owner skips whatever is asked (golden-local asks again while the
    // run waits, at most its own number of times; a page asks for Return).
    let term = FakeTerminal::new();
    for _ in 0..200 {
        term.line("s");
    }
    let ctx = env.context(
        &term,
        fixed(model.providers()),
        egress.clone(),
        vars(&[("CI", "")]),
    );

    let ran = env.golden(ctx).await;

    let said = ran.all();
    assert_eq!(ran.code, 0, "{said}");
    let root = ran.scratch();
    let reader = Reader::open(&env.layout(&root).state_db()).unwrap();
    let run = reader
        .runs()
        .unwrap()
        .into_iter()
        .find(|r| r.workflow == flow())
        .unwrap();
    assert_eq!(run.status, "running", "{said}");
    let item = reader
        .open_items()
        .unwrap()
        .into_iter()
        .find(|i| i.kind.as_str() == "review")
        .expect("the escalated Review item");
    assert!(term.reads() >= 1, "the owner was asked: {said}");
    assert!(term.shown().contains(&item.id), "{}", term.shown());
    assert!(!said.contains("did not succeed"), "{said}");
    assert!(
        said.contains(&format!(
            "the run is waiting for your Review item {}",
            item.id
        )),
        "{said}"
    );
    // DR-307: it says the owner skipped the item until the loop ended.
    assert!(
        said.contains("skipped") && said.contains("answer loop"),
        "{said}"
    );
    let (_, end) = said.split_once("the run is waiting for").unwrap();
    pasted::assert_suggests(end, &["agentic", "gate", "--project"], &root, &[]);
    only_loopback(&egress);
}

/// Story 12.43 (DR-622): the commands golden-local prints at the end of a
/// run take the scratch project as one plain argument; a scratch folder
/// with a control character gets no command.
#[tokio::test]
async fn the_printed_commands_paste_as_they_are() {
    use pasted::{CONTROL_NAMES, ODD, assert_suggests};
    for name in [ODD].into_iter().chain(CONTROL_NAMES) {
        let env = env_with(name);
        let term = FakeTerminal::new();
        let ran = env.gated(env.on_fakes(&term, &Model::failing())).await;
        assert!(ran.err.contains(FAILED), "{}", ran.all());
        let root = scratch_project(&env.scratch).unwrap();
        let root = root.canonicalize().unwrap();
        let gate = ["agentic", "gate", "--project"];
        let status = ["agentic", "status", "--project"];
        let (_, end) = ran.err.split_once(FAILED).unwrap();
        assert_suggests(end, &status, &root, &[]);
        assert_suggests(end, &gate, &root, &[]);

        // The checklist's commands stand on lines of their own.
        let (_, list) = ran.out.split_once("owner's checklist").unwrap();
        let (_, list) = list.split_once("\nScratch project: ").unwrap();
        if name != ODD {
            assert!(!list.contains("--project"), "{list:?}");
            assert!(!list.contains(name), "{list:?}");
            assert!(!list.contains('\u{1b}'), "{list:?}");
            continue;
        }
        let root = root.to_str().unwrap();
        let after = ["--format", "markdown"];
        for (command, after) in [("status", &[][..]), ("gate", &[]), ("lineage", &after)] {
            let (_, line) = list
                .split_once(&format!("  agentic {command} "))
                .unwrap_or_else(|| panic!("no {command}: {list}"));
            let line = line.trim_start_matches("<report version id> ");
            let words = pasted::split(line, '\n').unwrap();
            let want: Vec<&str> = ["--project", root]
                .into_iter()
                .chain(after.iter().copied())
                .collect();
            assert_eq!(words, want, "{list}");
        }
    }
}

/// Story 12.43: so does the command for an item that still waits.
#[tokio::test]
async fn the_command_for_a_waiting_item_pastes_as_it_is() {
    use pasted::{CONTROL_NAMES, ODD, assert_suggests};
    for name in [ODD].into_iter().chain(CONTROL_NAMES) {
        let env = env_with(name);
        let term = FakeTerminal::new();
        term.interrupt();
        let ran = env.gated(env.on_fakes(&term, &Model::new())).await;
        let root = scratch_project(&env.scratch).unwrap();
        let root = root.canonicalize().unwrap();
        let item = env.open_review(&root);
        let (_, end) = ran.err.split_once("waiting for you at").unwrap();
        assert_suggests(end, &["agentic", "gate", &item, "--project"], &root, &[]);
    }
}

/// Story 12.43: and the one for a scratch project that does not load.
#[test]
fn the_seeds_validate_command_pastes_as_it_is() {
    for name in [pasted::ODD].into_iter().chain(pasted::CONTROL_NAMES) {
        let env = env_with(name);
        let root = env.scratch.join("seed-target");
        let id = ProjectId::mint().to_string();
        am_config::create_project_from_template(&sample(), &root, &id).unwrap();
        std::fs::write(
            root.join("tools.yaml"),
            "schema_version: 2\nmcp_servers: 7\n",
        )
        .unwrap();
        let root = root.canonicalize().unwrap();
        let identity = FakeProjectIdentity::new("Test Mac");
        let words = seed_test_rows(&env.places, &identity, &root, &sample(), &seed_fixture())
            .expect_err("it does not load");
        let validate = ["agentic", "validate", "--project"];
        pasted::assert_suggests(&words, &validate, &root, &[]);
    }
}

/// Review round 1 of story 4.26, item 2: only an escalated Review item
/// gets the waiting words. When the owner skips the sample flow's own gate
/// (a plain Review item, no escalation), golden-local ends as before this
/// story: "the run did not succeed", exit 1. Written before the fix.
#[tokio::test]
async fn a_skipped_plain_gate_still_says_the_run_did_not_succeed() {
    let env = env();
    let model = Model::new();
    let egress = ollama_up("ollama/tags.json");
    let term = FakeTerminal::new();
    for _ in 0..200 {
        term.line("s");
    }
    let ctx = env.context(
        &term,
        fixed(model.providers()),
        egress.clone(),
        vars(&[("CI", "")]),
    );

    let ran = env.golden(ctx).await;

    let said = ran.all();
    assert_eq!(ran.code, 1, "{said}");
    assert!(said.contains("the run did not succeed"), "{said}");
    assert!(
        !said.contains("the run is waiting for your Review item"),
        "{said}"
    );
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

/// The seats named in a `review:` of `workflow`'s hand-offs in the sample.
fn reviewers(workflow: &str) -> BTreeSet<String> {
    sample_snapshot().workflows()[workflow]
        .steps
        .iter()
        .filter_map(|s| s.handoff.as_ref()?.review.as_ref())
        .map(|r| r.seat.clone())
        .collect()
}

fn sample_snapshot() -> am_config::ConfigSnapshot {
    let dir = sample();
    am_config::load_in(&dir, am_config::LoadOptions::template(&dir))
        .unwrap()
        .snapshot
        .clone()
        .unwrap()
}

/// Owner, 2026-12-07: `AGENTIC_GOLDEN_REVIEWER_MODEL` sets that model on the
/// flow's reviewer seats in the scratch copy only; every other model seat
/// keeps the workers' model. Both are on the same reserved Account, the
/// review is called on the reviewer's model, the output and the checklist
/// name both, a reviewer seat's other work is said, and the sample is
/// byte-identical.
#[tokio::test]
async fn the_reviewer_model_is_set_on_the_reviewer_seats_only() {
    let env = env();
    let before = hashes(&sample());
    let model = Model::new();
    let term = env.owner_at_the_gate();
    let ctx = env.context(
        &term,
        fixed(model.providers()),
        ollama_up("ollama/tags.json"),
        vars(&[(REVIEWER_VAR, BIG_MODEL)]),
    );

    let ran = env.golden(ctx).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(hashes(&sample()), before, "the sample is unchanged");
    let reviewing = reviewers(&flow());
    assert!(!reviewing.is_empty(), "setup: the flow has a review");
    let snapshot = am_config::load(&ran.scratch()).unwrap().snapshot.unwrap();
    let (mut workers, mut set) = (0, 0);
    for (seat, s) in snapshot.seats() {
        let Some(m) = &s.model else { continue };
        let wanted = if reviewing.contains(seat) {
            set += 1;
            BIG_MODEL
        } else {
            workers += 1;
            DEFAULT_MODEL
        };
        assert_eq!(
            (m.account.as_str(), m.model.as_str()),
            (OLLAMA, wanted),
            "{seat}"
        );
        assert!(s.fallback.is_empty(), "{seat}");
    }
    assert!(set == reviewing.len() && workers > 0);
    for (account, _) in model.asked.lock().unwrap().iter() {
        assert_eq!(account, OLLAMA);
    }

    // The review's calls and every call of a reviewer seat's own step ran on
    // the reviewer's model, every other call on the workers'.
    let steps_of = sample_snapshot().workflows()[&flow()].steps.clone();
    let reader = Reader::open(&env.layout(&ran.scratch()).state_db()).unwrap();
    let run = reader.runs().unwrap().remove(0);
    let (mut reviews, mut on_workers) = (0, 0);
    for row in reader.steps(&run.id).unwrap() {
        let review = row.step_key.ends_with(".review");
        let own = steps_of
            .iter()
            .find(|s| s.id == row.step_key)
            .and_then(|s| s.seat.as_ref())
            .is_some_and(|seat| reviewing.contains(seat));
        for call in reader.calls_for_step(&row.id).unwrap() {
            let wanted = if review || own {
                reviews += usize::from(review);
                BIG_MODEL
            } else {
                on_workers += 1;
                DEFAULT_MODEL
            };
            assert_eq!(call.model.as_deref(), Some(wanted), "{}", row.step_key);
        }
    }
    assert!(reviews > 0 && on_workers > 0, "both models were called");

    let line = ran
        .out
        .lines()
        .find(|l| l.starts_with("agentic golden-local: reviewer model "))
        .unwrap_or_else(|| panic!("no reviewer line: {}", ran.all()));
    for seat in &reviewing {
        assert!(line.contains(seat.as_str()), "{line}");
    }
    assert!(
        line.contains(BIG_MODEL) && line.contains(DEFAULT_MODEL),
        "{line}"
    );
    // The seats' other steps in the flow are named.
    let others: Vec<String> = sample_snapshot().workflows()[&flow()]
        .steps
        .iter()
        .filter(|s| s.seat.as_ref().is_some_and(|x| reviewing.contains(x)))
        .map(|s| s.id.clone())
        .collect();
    assert!(!others.is_empty(), "setup: a reviewer also does other work");
    assert!(line.contains("whole seat"), "{line}");
    for step in &others {
        assert!(line.contains(step.as_str()), "{line}");
    }
    let header = ran
        .out
        .lines()
        .find(|l| l.contains("owner's checklist"))
        .unwrap();
    assert!(
        header.contains(DEFAULT_MODEL) && header.contains(&format!("reviewer {BIG_MODEL}")),
        "{header}"
    );
}

/// An empty `AGENTIC_GOLDEN_REVIEWER_MODEL` is as unset: one model, no
/// reviewer line.
#[tokio::test]
async fn an_empty_reviewer_model_is_as_unset() {
    let env = env();
    let model = Model::new();
    let term = env.owner_at_the_gate();
    let ctx = env.context(
        &term,
        fixed(model.providers()),
        ollama_up("ollama/tags.json"),
        vars(&[(REVIEWER_VAR, "")]),
    );

    let ran = env.golden(ctx).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(!ran.all().contains("reviewer model"), "{}", ran.all());
    for (_, m) in model.asked.lock().unwrap().iter() {
        assert_eq!(m, DEFAULT_MODEL);
    }
}

/// The preflight checks both models and says which one the server lacks (or
/// holds without tools); nothing is made or called.
#[tokio::test]
async fn a_missing_reviewer_or_worker_model_is_named() {
    for (vars_set, missing, variable) in [
        (
            vec![(REVIEWER_VAR, "absent-model:70b")],
            "absent-model:70b",
            REVIEWER_VAR,
        ),
        (
            vec![(REVIEWER_VAR, "no-tools:7b")],
            "no-tools:7b",
            REVIEWER_VAR,
        ),
        (
            vec![
                (MODEL_VAR, "absent-model:70b"),
                (REVIEWER_VAR, DEFAULT_MODEL),
            ],
            "absent-model:70b",
            MODEL_VAR,
        ),
    ] {
        let env = env();
        let egress = FakeEgress::new();
        egress.respond(
            "/api/tags",
            am_testkit::FakeResponse::json(
                200,
                r#"{"models":[{"name":"qwen3.5:4b","model":"qwen3.5:4b","capabilities":["completion","tools"]},{"name":"no-tools:7b","model":"no-tools:7b","capabilities":["completion"]}]}"#,
            ),
        );
        egress.replay("/api/ps", "ollama/ps_empty.json");
        let model = Model::new();
        let term = FakeTerminal::new();
        let ctx = env.context(&term, fixed(model.providers()), egress, vars(&vars_set));

        let ran = env.golden(ctx).await;

        assert_eq!(ran.code, 1, "{}", ran.all());
        assert!(
            ran.err
                .contains(&format!("does not report the model {missing} with tools")),
            "{}",
            ran.all()
        );
        assert!(ran.err.contains(variable), "{}", ran.all());
        assert_eq!(model.calls(), 0);
        assert!(made(&env.scratch).is_empty(), "nothing was made");
    }
}

/// The reviewer model on a workflow whose hand-offs name no reviewer with a
/// model is refused, never silently ignored; nothing is made or asked.
#[tokio::test]
async fn a_reviewer_model_with_no_reviewer_seat_is_refused() {
    let env = env();
    let plain = sample_snapshot()
        .workflows()
        .keys()
        .find(|w| reviewers(w).is_empty())
        .cloned()
        .expect("setup: a workflow with no review");
    let egress = ollama_up("ollama/tags.json");
    let model = Model::new();
    let term = FakeTerminal::new();
    let ctx = env.context(
        &term,
        fixed(model.providers()),
        egress.clone(),
        vars(&[(REVIEWER_VAR, BIG_MODEL)]),
    );
    let args = vec![sample().to_string_lossy().into_owned(), plain];
    let (mut out, mut err) = (Vec::new(), Vec::new());

    let code = golden_local(&args, ctx, &mut out, &mut err).await;

    let err = String::from_utf8(err).unwrap();
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains(REVIEWER_VAR) && err.contains("review"),
        "{err}"
    );
    assert!(egress.requests().is_empty());
    assert!(made(&env.scratch).is_empty());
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

/// Usage: golden-local takes exactly a template folder and a workflow,
/// then optionally `--seed-rows <file>` (story 4.21).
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
        // Story 4.21: `--seed-rows` takes exactly one file, after the two.
        vec![
            sample().to_string_lossy().into_owned(),
            flow(),
            "--seed-rows".to_string(),
        ],
        vec![
            sample().to_string_lossy().into_owned(),
            flow(),
            "--seed-rows".to_string(),
            seed_fixture().to_string_lossy().into_owned(),
            "extra".to_string(),
        ],
        vec![
            "--seed-rows".to_string(),
            seed_fixture().to_string_lossy().into_owned(),
            sample().to_string_lossy().into_owned(),
            flow(),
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

// ------------------------------------------------------------------ seeded test rows (story 4.21)
//
// Epic 4 story 21 (DR-275; AD-21's named Import call site, AD-23, AD-36):
// `agentic golden-local <template> <workflow> --seed-rows <file>` writes the
// file's clearly labelled test rows into the freshly made scratch copy's
// table only, through the store's import command under
// `Actor::Import { source: "golden-local test rows" }`, tainted at rest; the
// first step then reads them through its declared table. Never into the
// template, the repository or another command's project. Matrix rows 10,
// 11 and 12 (the `run` part). Written before `--seed-rows` exists.
//
// Story 4.22 (AD-36 *Test marking in metadata*, amended 2026-12-05;
// DR-291): the rows no longer carry the marking in their content (it
// misled a model reading them); it lives only in the Import actor's
// source. The fixture-label checks below are rewritten to assert the
// marking is absent from every field, in the file and in the scratch data.

/// The source every seeded row's after-image names (plan, Boundaries).
const SEED_SOURCE: &str = "golden-local test rows";
/// A row id the seed file does not hold: the model invents it.
const INVENTED_ROW: &str = "0193a6f0-1c00-7000-8000-0000000000ff";

/// `fixtures/golden-local/rows.json`, the file `just golden-local` passes.
fn seed_fixture() -> PathBuf {
    am_testkit::fixture("golden-local/rows.json")
}

/// The seed file: its table and its rows (row id, data).
struct Seed {
    table: String,
    rows: Vec<(String, serde_json::Value)>,
}

fn seed() -> Seed {
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(seed_fixture()).unwrap()).unwrap();
    Seed {
        table: v["table"].as_str().expect("a table").to_string(),
        rows: v["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| {
                (
                    r["row_id"].as_str().expect("a row id").to_string(),
                    r["data"].clone(),
                )
            })
            .collect(),
    }
}

fn sample_json() -> serde_json::Value {
    serde_json::from_str(&sample_text()).unwrap()
}

/// The sample's table (`table.id` in sample.json).
fn sample_table() -> String {
    sample_json()["table"]["id"].as_str().unwrap().to_string()
}

impl Env {
    /// golden-local on the sample's flow with `extra` arguments after the
    /// two.
    async fn golden_with<S: AsRef<str>>(&self, ctx: GoldenContext, extra: &[S]) -> Ran {
        let mut args = vec![sample().to_string_lossy().into_owned(), flow()];
        args.extend(extra.iter().map(|s| s.as_ref().to_string()));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = golden_local(&args, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    /// The rows of `table` in the scratch project's journal, when it was
    /// made and opened; none otherwise.
    fn scratch_rows(&self, table: &str) -> usize {
        let Some(root) = scratch_project(&self.scratch) else {
            return 0;
        };
        let Ok(id) = am_config::read_company(&root).map(|c| c.project_id) else {
            return 0;
        };
        let Some(id) = id else { return 0 };
        let db = self.places.base.project(&id).state_db();
        if !db.exists() {
            return 0;
        }
        Reader::open(&db)
            .unwrap()
            .table_rows_of(table)
            .unwrap()
            .len()
    }
}

/// The local model of a seeded run: the first request that offers
/// `table_write` (the first step's, which declares the table) is answered
/// with two updates, of the first seeded row and of an invented id; every
/// other request goes to [`Model`].
struct Producer {
    model: Arc<Model>,
    first: FakeLlm,
    seen: Mutex<Vec<ChatRequest>>,
}

impl Producer {
    fn new(seed: &Seed) -> Arc<Producer> {
        let moved = serde_json::json!({
            "table": seed.table,
            "row_id": seed.rows[0].0,
            "expected_version": 1,
            "data": { "status": "handed-off" }
        });
        let invented = serde_json::json!({
            "table": seed.table,
            "row_id": INVENTED_ROW,
            "expected_version": 1,
            "data": { "status": "handed-off" }
        });
        Arc::new(Producer {
            model: Model::new(),
            first: FakeLlm::new(vec![
                ScriptedTurn::text("Moving the rows I used.")
                    .tool_call("table_write", &moved.to_string())
                    .tool_call("table_write", &invented.to_string())
                    .usage(400, 20),
            ]),
            seen: Mutex::new(Vec::new()),
        })
    }

    fn providers(self: &Arc<Self>) -> am_app::cli::Providers {
        let me = self.clone();
        Arc::new(move |_m: &ModelRef| Ok(me.clone() as Arc<dyn LlmProvider>))
    }

    /// The first step's first request.
    fn produce_request(&self) -> ChatRequest {
        self.seen
            .lock()
            .unwrap()
            .first()
            .cloned()
            .expect("a request offered table_write")
    }
}

impl LlmProvider for Producer {
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }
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
        let offers_write = request.tools.iter().any(|t| t.name == "table_write");
        let mut seen = self.seen.lock().unwrap();
        if offers_write && seen.is_empty() {
            seen.push(request.clone());
            drop(seen);
            self.first.stream(request, cancel, sink)
        } else {
            drop(seen);
            self.model.stream(request, cancel, sink)
        }
    }
}

/// The three fixed UUIDv7 row ids the fixture keeps (story 4.21's ids).
const SEED_IDS: [&str; 3] = [
    "0193a6f0-1c00-7000-8000-000000000001",
    "0193a6f0-1c00-7000-8000-000000000002",
    "0193a6f0-1c00-7000-8000-000000000003",
];

/// Story 4.22 (AD-36 *Test marking in metadata*, amended 2026-12-05;
/// matrix row 11; DR-291): the marking that a row is a test row lives only
/// in its after-image's actor, never in its content. Every string of
/// `value` (keys and values, at any depth), lower-cased, holding a marking
/// word.
fn marking_in(value: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut check = |text: &str| {
        let lower = text.to_lowercase();
        for word in ["golden-local", "test row", "test", "seed"] {
            if lower.contains(word) {
                out.push(format!("`{word}` in {text:?}"));
            }
        }
    };
    let mut stack = vec![value];
    while let Some(v) = stack.pop() {
        match v {
            serde_json::Value::String(t) => check(t),
            serde_json::Value::Array(a) => stack.extend(a.iter()),
            serde_json::Value::Object(o) => {
                for (k, v) in o {
                    check(k);
                    stack.push(v);
                }
            }
            _ => {}
        }
    }
    out
}

/// The text of the fixture's first row (data that must never reach an
/// error's words, an audit entry or a trusted part).
fn first_row_text() -> String {
    seed().rows[0].1["text"]
        .as_str()
        .expect("a text")
        .to_string()
}

/// Matrix row 11 (story 4.22, rewritten from 4.21's labelled-rows test):
/// three rows of the sample's table with the same fixed UUIDv7 ids, at the
/// status the first step moves on (`processed`), with a `received` time
/// and only the table's columns; their key (`item_id`) and `text` read as
/// ordinary sample work. No key or value of any row holds `golden-local`,
/// `test` or `seed`: the marking lives only in the Import actor's source.
#[test]
fn the_seed_fixture_holds_three_plain_sample_rows_of_the_sample_table() {
    let seed = seed();
    let sample = sample_json();
    assert_eq!(seed.table, sample_table());
    assert_eq!(
        seed.rows
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        SEED_IDS,
        "the same three row ids"
    );
    let columns: BTreeSet<String> = sample["table"]["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_string())
        .collect();
    let key = sample["table"]["key"].as_str().unwrap();
    for (id, data) in &seed.rows {
        assert_eq!(id.as_bytes()[14], b'7', "a UUIDv7: {id}");
        let object = data.as_object().expect("data is an object");
        for k in object.keys() {
            assert!(columns.contains(k), "`{k}` is a column of the table");
        }
        assert!(!data[key].as_str().unwrap().trim().is_empty(), "{data}");
        assert!(!data["text"].as_str().unwrap().trim().is_empty(), "{data}");
        assert_eq!(data["status"], "processed");
        data["received"]
            .as_str()
            .unwrap()
            .parse::<jiff::Timestamp>()
            .expect("RFC 3339");
        let marks = marking_in(data);
        assert!(marks.is_empty(), "row {id} carries the marking: {marks:?}");
    }
    let file: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(seed_fixture()).unwrap()).unwrap();
    for row in file["rows"].as_array().unwrap() {
        let marks = marking_in(row);
        assert!(marks.is_empty(), "no field of the file's rows: {marks:?}");
    }
}

/// Matrix row 10: `--seed-rows <the fixture>` on fakes. The scratch copy's
/// table holds exactly the file's rows: each first after-image equal to the
/// file's data, by the Import actor, with no run provenance, tainted. The
/// first step's request shows each row fenced, labelled
/// `row:<table>/<id>@1`, never trusted; its `table_write` update of a
/// seeded row succeeds and of an invented id is refused (no such row). The
/// sample's files are byte-identical and `git status --short templates/`
/// prints nothing.
#[tokio::test]
async fn seed_rows_writes_the_files_rows_into_the_scratch_copy_only() {
    let env = env();
    let before = hashes(&sample());
    let status_before = templates_status();
    let seed = seed();
    let producer = Producer::new(&seed);
    let term = env.owner_at_the_gate();
    let ctx = env.context(
        &term,
        fixed(producer.providers()),
        ollama_up("ollama/tags.json"),
        vars(&[]),
    );

    let ran = env
        .golden_with(
            ctx,
            &[
                "--seed-rows".to_string(),
                seed_fixture().to_string_lossy().into_owned(),
            ],
        )
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(
        ran.out.contains(&format!(
            "agentic golden-local: seeded 3 test rows into table {} of the scratch copy",
            seed.table
        )),
        "{}",
        ran.all()
    );
    let root = ran.scratch();
    let reader = Reader::open(&env.layout(&root).state_db()).unwrap();
    let rows = reader.table_rows_of(&seed.table).unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r.row_id.clone())
            .collect::<BTreeSet<_>>(),
        seed.rows.iter().map(|(id, _)| id.clone()).collect(),
        "exactly the file's rows"
    );
    for (n, (id, data)) in seed.rows.iter().enumerate() {
        let images = reader.row_history_of(&seed.table, id).unwrap();
        let first = &images[0];
        assert_eq!(first.version, 1);
        assert_eq!(
            first.actor,
            Actor::Import {
                source: SEED_SOURCE.into()
            }
        );
        assert_eq!(first.op, "insert");
        assert_eq!(
            first.taint,
            Taint::Tainted,
            "seeded rows are tainted at rest"
        );
        assert_eq!(
            (
                first.run_id.as_deref(),
                first.step_run_id.as_deref(),
                first.seat.as_deref(),
                first.call_seq,
                first.tool_call_id.as_deref(),
            ),
            (None, None, None, None, None),
            "no run provenance"
        );
        let stored: serde_json::Value = serde_json::from_str(&first.data).unwrap();
        assert_eq!(&stored, data, "the file's data");
        // Story 4.22 (matrix row 11): the scratch copy's data carries no
        // marking; only the actor names the test rows.
        let marks = marking_in(&stored);
        assert!(marks.is_empty(), "row {id}'s scratch data: {marks:?}");
        if n == 0 {
            assert_eq!(images.len(), 2, "the first step updated the seeded row");
            let now: serde_json::Value = serde_json::from_str(&images[1].data).unwrap();
            assert_eq!(now["status"], "handed-off");
        } else {
            assert_eq!(images.len(), 1);
        }
    }
    assert!(
        reader
            .table_row_by_id(&seed.table, INVENTED_ROW)
            .unwrap()
            .is_none(),
        "an invented id is never written"
    );

    let request = producer.produce_request();
    let parts: Vec<&Part> = request
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .collect();
    for (id, data) in &seed.rows {
        let row_text = data["text"].as_str().unwrap();
        let label = format!("row:{}/{id}@1", seed.table);
        let fenced: Vec<String> = parts
            .iter()
            .filter_map(|p| match p {
                Part::Untrusted(d) if d.label() == label => match d.content() {
                    UntrustedContent::Text(t) => Some(t.clone()),
                    UntrustedContent::File(f) => Some(f.name.clone()),
                },
                _ => None,
            })
            .collect();
        assert_eq!(fenced.len(), 1, "one fence `{label}`: {parts:#?}");
        assert!(fenced[0].contains(row_text), "{}", fenced[0]);
        for p in &parts {
            if let Part::Trusted(t) = p {
                assert!(!t.text().contains(row_text), "never trusted");
            }
        }
        assert!(
            request.system.iter().all(|i| !i.text().contains(row_text)),
            "never system"
        );
    }

    let producer_step = sample_json()["report_flow"]["producer"]
        .as_str()
        .unwrap()
        .to_string();
    let run = reader
        .runs()
        .unwrap()
        .into_iter()
        .find(|r| r.workflow == flow())
        .unwrap();
    let produce = reader
        .steps(&run.id)
        .unwrap()
        .into_iter()
        .find(|s| s.step_key == producer_step)
        .expect("the first step ran");
    assert_eq!(produce.taint, Taint::Tainted, "the rows taint their reader");
    let statuses: Vec<String> = reader
        .tool_calls(&produce.id)
        .unwrap()
        .into_iter()
        .filter(|t| t.tool == "table_write")
        .map(|t| t.status)
        .collect();
    assert_eq!(statuses.len(), 2, "{statuses:?}");
    assert_eq!(statuses[0], "succeeded", "{statuses:?}");
    assert_ne!(statuses[1], "succeeded", "{statuses:?}");

    assert_eq!(hashes(&sample()), before, "the sample is unchanged");
    // Story 4.22: the run leaves `git status --short templates/` as it
    // found it (a story's own uncommitted sample edit is not the run's).
    assert_eq!(
        templates_status(),
        status_before,
        "the run changed templates/"
    );
}

/// `git status --short templates/`, as printed.
fn templates_status() -> String {
    let git = std::process::Command::new("git")
        .args(["status", "--short", "templates/"])
        .current_dir(am_testkit::repo_root())
        .output()
        .expect("git runs");
    assert!(git.status.success());
    String::from_utf8_lossy(&git.stdout).into_owned()
}

/// Matrix row 11: a missing seed file, one that is not JSON, one with no
/// rows, one with a row id that is not a UUID or data that is not an object
/// (after a good row), and a table the scratch project lacks: each is
/// refused in words, the command exits non-zero, no row is written in the
/// scratch copy, no model is called and the template is unchanged.
#[tokio::test]
async fn a_missing_or_bad_seed_file_is_refused_and_no_row_is_written() {
    let before = hashes(&sample());
    let table = sample_table();
    let good = &seed().rows[0];
    let good = serde_json::json!({ "row_id": good.0, "data": good.1 });
    let missing_table = "no-such-table-4e1a";
    for (what, file, text, names) in [
        ("a missing file", "missing-seed.json", None, "missing-seed.json"),
        (
            "not JSON",
            "seed.json",
            Some("{\"table\": ".to_string()),
            "seed.json",
        ),
        (
            "no rows",
            "seed.json",
            Some(serde_json::json!({ "table": table }).to_string()),
            "seed.json",
        ),
        (
            "a row id that is not a UUID",
            "seed.json",
            Some(
                serde_json::json!({ "table": table, "rows": [good, { "row_id": "not-a-uuid", "data": { "item_id": "item-1009", "text": "A customer asks about order item-1009.", "status": "processed" } }] })
                    .to_string(),
            ),
            "not-a-uuid",
        ),
        (
            "data that is not an object",
            "seed.json",
            Some(
                serde_json::json!({ "table": table, "rows": [good, { "row_id": "0193a6f0-1c00-7000-8000-000000000009", "data": ["item-1009"] }] })
                    .to_string(),
            ),
            "0193a6f0-1c00-7000-8000-000000000009",
        ),
        (
            "a table the scratch project lacks",
            "seed.json",
            Some(serde_json::json!({ "table": missing_table, "rows": [good] }).to_string()),
            missing_table,
        ),
    ] {
        let env = env();
        let path = env.scratch.parent().unwrap().join(file);
        if let Some(text) = &text {
            std::fs::write(&path, text).unwrap();
        }
        let model = Model::new();
        let term = env.owner_at_the_gate();
        let ctx = env.context(
            &term,
            fixed(model.providers()),
            ollama_up("ollama/tags.json"),
            vars(&[]),
        );

        let ran = env
            .golden_with(
                ctx,
                &[
                    "--seed-rows".to_string(),
                    path.to_string_lossy().into_owned(),
                ],
            )
            .await;

        assert_ne!(ran.code, 0, "{what}: {}", ran.all());
        assert!(ran.err.contains(names), "{what}: names `{names}`: {}", ran.all());
        for data in [first_row_text(), "item-1009".to_string()] {
            assert!(
                !ran.all().contains(&data),
                "{what}: no row data in the words: {}",
                ran.all()
            );
        }
        assert_eq!(model.calls(), 0, "{what}: no model call");
        assert_eq!(env.scratch_rows(&table), 0, "{what}: no row written");
        assert_eq!(env.scratch_rows(missing_table), 0, "{what}");
    }
    assert_eq!(hashes(&sample()), before);
}

/// Matrix row 11, through `seed_test_rows` itself: a scratch root inside
/// the template or the repository, or a runtime store (state db) inside the
/// repository, is refused in words with nothing written or made there. A
/// scratch project made outside both is seeded with the file's three rows.
#[test]
fn seeding_is_refused_inside_the_repo_or_the_template() {
    let env = env();
    let identity = FakeProjectIdentity::new("Test Mac");
    let before = hashes(&sample());
    let repo = am_testkit::repo_root();
    let in_template = sample().join("agentic-golden-local-not-made");
    let in_repo = repo.join("agentic-golden-local-not-made");
    let home_in_repo = repo.join(".golden-local-seed-not-made");
    let root = env.scratch.join("seed-target");
    let id = ProjectId::mint();
    am_config::create_project_from_template(&sample(), &root, &id.to_string()).unwrap();
    let root = root.canonicalize().unwrap();

    for (what, places, at) in [
        (
            "a root inside the template",
            env.places.clone(),
            in_template.clone(),
        ),
        (
            "a root inside the repository",
            env.places.clone(),
            in_repo.clone(),
        ),
        (
            "a state db inside the repository",
            Places::under(
                &home_in_repo.join("Library/Application Support"),
                &home_in_repo,
            ),
            root.clone(),
        ),
    ] {
        let words =
            seed_test_rows(&places, &identity, &at, &sample(), &seed_fixture()).expect_err(what);
        assert!(!words.is_empty(), "{what}");
        assert!(!words.contains(&first_row_text()), "{what}: {words}");
    }
    assert!(!in_template.exists());
    assert!(!in_repo.exists());
    assert!(
        !home_in_repo.exists(),
        "no store was made in the repository"
    );
    assert_eq!(hashes(&sample()), before);
    assert!(
        !env.places.base.project(&id).state_db().exists(),
        "nothing was opened for the refused cases"
    );

    let seeded = seed_test_rows(&env.places, &identity, &root, &sample(), &seed_fixture())
        .expect("a scratch project outside the repository is seeded");
    assert_eq!(seeded, 3);
    let reader = Reader::open(&env.places.base.project(&id).state_db()).unwrap();
    assert_eq!(reader.table_rows_of(&sample_table()).unwrap().len(), 3);
    assert_eq!(hashes(&sample()), before);
}

/// Review round 1 (matrix row 11): the repository check does not rest on
/// the path this binary was built from. A template in another checkout (a
/// folder holding `.git`) refuses a scratch root anywhere inside that
/// checkout, though the root is outside the template itself, and nothing
/// is opened or written.
#[test]
fn seeding_is_refused_inside_another_checkout_of_the_template() {
    let env = env();
    let identity = FakeProjectIdentity::new("Test Mac");
    let checkout = env.scratch.join("another-checkout");
    std::fs::create_dir_all(checkout.join(".git")).unwrap();
    let template = checkout.join("templates/the-sample");
    am_config::create_project_from_template(&sample(), &template, &ProjectId::mint().to_string())
        .unwrap();
    let root = checkout.join("elsewhere/seed-target");
    let id = ProjectId::mint();
    am_config::create_project_from_template(&sample(), &root, &id.to_string()).unwrap();

    let words = seed_test_rows(&env.places, &identity, &root, &template, &seed_fixture())
        .expect_err("a root inside the template's checkout is refused");
    assert!(words.contains("the repository"), "{words}");
    assert!(!words.contains(&first_row_text()), "{words}");
    assert!(
        !env.places.base.project(&id).state_db().exists(),
        "nothing was opened"
    );
}

/// Matrix row 12 (the `run` part): `agentic run` never seeds. It refuses
/// `--seed-rows` (exit non-zero), and a run of the sample's flow on a copy
/// leaves the copy's table empty.
#[tokio::test]
async fn agentic_run_never_seeds() {
    let env = env();
    let root = env.scratch.join("run-copy");
    am_config::create_project_from_template(&sample(), &root, &ProjectId::mint().to_string())
        .unwrap();
    am_config::set_every_seat_model(&root, OLLAMA, DEFAULT_MODEL).unwrap();
    let root = root.canonicalize().unwrap();
    let model = Model::new();
    let context = || RunContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: fixed(model.providers()),
        clock: am_testkit::FakeClock::at(CLOCK),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let project = root.to_string_lossy().into_owned();

    let seeded = vec![
        flow(),
        "--project".to_string(),
        project.clone(),
        "--seed-rows".to_string(),
        seed_fixture().to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&seeded, context(), &mut out, &mut err).await;
    assert_ne!(code, 0, "{}", String::from_utf8_lossy(&err));

    let plain = vec![flow(), "--project".to_string(), project];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let _ = run(&plain, context(), &mut out, &mut err).await;

    let db = env.layout(&root).state_db();
    let reader = Reader::open(&db).unwrap_or_else(|e| {
        panic!(
            "the run opened the project ({e}): {}{}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&err)
        )
    });
    assert!(
        reader.table_rows_of(&sample_table()).unwrap().is_empty(),
        "`agentic run` writes no test rows"
    );
}

/// Story 4.25, review round 1: golden-local's own gate, asked on the
/// terminal, goes on on the binary's factory: its run and its gate read the
/// same Accounts file, so the pin check lets the approve through.
#[tokio::test]
async fn golden_locals_own_gate_goes_on_on_the_pinned_accounts_file() {
    let env = env();
    // Story 4.18a, review round 1 of PR 213 (finding 3): golden-local takes
    // only a template the repository ships, so this test uses the shipped
    // `fixtures/projects/hand-offs`, whose `gated` workflow is the same
    // draft, person's review gate and publish this test wrote by hand
    // before (every model seat is set to the local model by golden-local).
    let template = am_testkit::fixture("projects/hand-offs");
    let calls = FakeEgress::new();
    calls.replay_as_native(OLLAMA_CHAT, CLEAN);
    let egress = am_testkit::Discovering::loaded(calls);
    let maker = Arc::new(
        move |_d: Arc<dyn EgressDirectory>, _s: Arc<dyn SecretStore>, _a: Arc<dyn AuditSink>| {
            egress.clone() as Arc<dyn EgressClient>
        },
    );
    let ctx = env.context(
        &env.owner_at_the_gate(),
        wired_providers(maker),
        ollama_up("ollama/tags.json"),
        vars(&[]),
    );
    let args = vec![template.to_string_lossy().into_owned(), "gated".to_string()];
    let (mut out, mut err) = (Vec::new(), Vec::new());

    let code = golden_local(&args, ctx, &mut out, &mut err).await;

    let all = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    assert_eq!(code, 0, "{all}");
    assert!(!all.contains("Accounts file is not"), "{all}");
    let root = scratch_project(&env.scratch).expect("the scratch project");
    let runs = Reader::open(&env.layout(&root).state_db())
        .unwrap()
        .runs()
        .unwrap();
    assert_eq!(runs[0].status, "succeeded", "{all}");
}

// ------------------------------------------------------------------ story 4.51 (DR-419; AD-32)

/// Every root record of the runtime base, by path, with its text, and the
/// root index's text: the projects this Mac knows.
type Known = (BTreeMap<PathBuf, String>, String);

impl Env {
    /// A project of the owner's, opened once on this Mac.
    fn real_project(&self) {
        let root = self.scratch.parent().unwrap().join("real");
        am_config::create_project_from_template(&sample(), &root, &ProjectId::mint().to_string())
            .unwrap();
        am_app::runtime::open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &am_app::runtime::OpenRequest {
                root,
                confirm_move: false,
                take_over: false,
            },
            &mut NoPrompt,
        )
        .unwrap();
    }

    fn known(&self) -> Known {
        let base = &self.places.base;
        let records = am_app::runtime::records(base)
            .into_iter()
            .map(|r| {
                let record = base.project(&r.project_id).root_record();
                (r.root.path, std::fs::read_to_string(record).unwrap())
            })
            .collect();
        let index = std::fs::read_to_string(base.root_index()).unwrap_or_default();
        (records, index)
    }

    /// The flow's one run in the journal of the scratch project at `root`,
    /// which `agentic status` also finds from the printed path.
    fn journaled(&self, root: &Path) -> am_store::RunRow {
        let mut runs = Reader::open(&self.layout(root).state_db())
            .unwrap()
            .runs()
            .unwrap();
        assert_eq!(runs.len(), 1, "{runs:#?}");
        let run = runs.remove(0);
        let args = ["--project".to_string(), root.display().to_string()];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        am_app::cli::status(&args, &self.places, &mut out, &mut err);
        let said = String::from_utf8_lossy(&out).into_owned();
        assert!(
            said.contains(&run.id),
            "{said}{}",
            String::from_utf8_lossy(&err)
        );
        run
    }
}

struct NoPrompt;

impl am_app::runtime::Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

/// The projects this Mac knows are exactly those from before, byte for byte,
/// after a run that succeeds, one whose model fails and one the owner
/// interrupts at the gate; each run's journal opens at the printed path.
#[tokio::test]
async fn no_ending_leaves_the_scratch_project_known() {
    for (what, code, status) in [
        ("succeeds", 0, "succeeded"),
        ("fails", 1, "failed"),
        ("interrupted", 1, "running"),
    ] {
        let env = env();
        env.real_project();
        let before = env.known();
        assert_eq!(before.0.len(), 1, "the owner's project");
        let model = match what {
            "fails" => Model::failing(),
            _ => Model::new(),
        };
        let term = match what {
            "interrupted" => {
                let term = FakeTerminal::new();
                term.interrupt();
                term
            }
            _ => env.owner_at_the_gate(),
        };
        let ctx = env.context(
            &term,
            fixed(model.providers()),
            ollama_up("ollama/tags.json"),
            vars(&[]),
        );

        let ran = env.golden(ctx).await;

        assert_eq!(ran.code, code, "{what}: {}", ran.all());
        assert!(model.calls() > 0, "{what}: the run started");
        assert_eq!(env.known(), before, "{what}: the known projects");
        let run = env.journaled(&ran.scratch());
        assert_eq!(run.status, status, "{what}: {}", ran.all());
        assert_eq!(env.known(), before, "{what}: `status` records nothing");
    }
}

/// Panics at the first look at a root once a project is known.
struct PanickingIdentity {
    inner: FakeProjectIdentity,
    places: Places,
}

impl am_domain::ProjectIdentity for PanickingIdentity {
    fn root(&self, root: &Path) -> Result<am_domain::RootIdentity, am_domain::IdentityError> {
        assert!(
            am_app::runtime::records(&self.places.base).is_empty(),
            "a bug, with the scratch project known"
        );
        self.inner.root(root)
    }
    fn locate(
        &self,
        recorded: &am_domain::RootIdentity,
    ) -> Result<am_domain::VolumeState, am_domain::IdentityError> {
        self.inner.locate(recorded)
    }
    fn mac_name(&self) -> Result<String, am_domain::IdentityError> {
        self.inner.mac_name()
    }
}

/// A panic leaves no scratch project known either.
#[test]
fn a_panic_leaves_no_scratch_project_known() {
    let env = env();
    let model = Model::new();
    let mut ctx = env.context(
        &FakeTerminal::new(),
        fixed(model.providers()),
        ollama_up("ollama/tags.json"),
        vars(&[]),
    );
    ctx.identity = Arc::new(PanickingIdentity {
        inner: FakeProjectIdentity::new("Test Mac"),
        places: env.places.clone(),
    });
    let seed = [
        "--seed-rows".to_string(),
        seed_fixture().to_string_lossy().into_owned(),
    ];

    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(env.golden_with(ctx, &seed))
            .code
    }));

    assert!(ran.is_err(), "it panicked: {ran:?}");
    assert!(scratch_project(&env.scratch).is_some());
    assert_eq!(env.known(), (BTreeMap::new(), String::new()));
}

/// The commands golden-local prints still work on a run that waits: the gate
/// opens the scratch project from its folder, with its journal, and the
/// owner's answer is taken.
#[tokio::test]
async fn the_printed_gate_command_still_decides_what_waits() {
    let env = env();
    let model = Model::new();
    let skipping = FakeTerminal::new();
    for _ in 0..200 {
        skipping.line("s");
    }
    let ctx = env.context(
        &skipping,
        fixed(model.providers()),
        ollama_up("ollama/tags.json"),
        vars(&[]),
    );
    let ran = env.golden(ctx).await;
    let root = ran.scratch();
    assert!(env.known().0.is_empty(), "{}", ran.all());
    assert_eq!(env.journaled(&root).status, "running");

    let gate = am_app::cli::GateContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(env.owner_at_the_gate()),
        providers: fixed(model.providers()),
        clock: am_testkit::FakeClock::at(CLOCK),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let args = ["--project".to_string(), root.display().to_string()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::gate(&args, gate, &mut out, &mut err).await;

    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    assert_eq!(code, 0, "{said}");
    assert_eq!(env.journaled(&root).status, "succeeded", "{said}");
}

// ------------------------------------------------------------------ story 4.57 (DR-451)

const BELL: char = '\u{7}';
/// What golden-local shows with the bell, just before a gate's first prompt.
const WAITS: &str = "golden-local waits for your answer with no time limit; Ctrl-C ends it.\n";
const FAILED: &str = "the run did not succeed";

impl Env {
    /// golden-local on the shipped `gated` workflow: a draft, a person's
    /// gate, then a step that runs only once the gate is answered.
    async fn gated(&self, ctx: GoldenContext) -> Ran {
        let template = am_testkit::fixture("projects/hand-offs");
        let args = vec![template.to_string_lossy().into_owned(), "gated".to_string()];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = golden_local(&args, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn on_fakes(&self, term: &FakeTerminal, model: &Arc<Model>) -> GoldenContext {
        self.context(
            term,
            fixed(model.providers()),
            ollama_up("ollama/tags.json"),
            vars(&[]),
        )
    }

    /// `agentic gate` on its own, with the words after `gate`.
    async fn plain_gate(&self, args: &[String], term: &FakeTerminal, model: &Arc<Model>) -> Ran {
        let ctx = am_app::cli::GateContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            providers: fixed(model.providers()),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: am_engine::limits::ExecLimits::new(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::gate(args, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    /// The open items of `kind` in the scratch project at `root`.
    fn open(&self, root: &Path, kind: &str) -> Vec<String> {
        Reader::open(&self.layout(root).state_db())
            .unwrap()
            .open_items()
            .unwrap()
            .into_iter()
            .filter(|i| i.kind.as_str() == kind)
            .map(|i| i.id)
            .collect()
    }

    /// The one open Review item of the scratch project at `root`.
    fn open_review(&self, root: &Path) -> String {
        let mut items = self.open(root, "review");
        assert_eq!(items.len(), 1, "{items:#?}");
        items.remove(0)
    }
}

fn no_limit(term: &FakeTerminal) {
    let limits = term.timeouts();
    assert!(!limits.is_empty(), "a prompt was shown");
    assert!(limits.iter().all(Option::is_none), "{limits:?}");
}

fn bells(term: &FakeTerminal) -> usize {
    term.shown().matches(BELL).count()
}

/// Every prompt of golden-local's gate has no time limit: the choice (asked
/// again after an empty line), a note, and the gate that opens again after
/// the return. The bell rings once per opened gate, just before its first
/// prompt, and a bell in the model's text rings nothing. An answer given
/// three hours later is recorded and the run goes on to its end.
#[tokio::test]
async fn golden_locals_gate_waits_without_a_limit_and_rings_once_per_opened_gate() {
    let env = env();
    let model = Model::saying(&format!("ding{BELL}"));
    let clock = am_testkit::FakeClock::at(CLOCK);
    let term = FakeTerminal::new();
    term.line(""); // answers nothing: the choice is asked again
    term.line("");
    term.line("r");
    term.line("Shorter, please.");
    term.line("");
    let later = clock.clone();
    term.line_and("a", move || {
        later.advance(jiff::SignedDuration::from_hours(3))
    });
    let mut ctx = env.on_fakes(&term, &model);
    ctx.clock = clock;

    let ran = env.gated(ctx).await;

    assert_eq!(ran.code, 0, "{}\n{}", ran.all(), term.shown());
    assert_eq!(env.journaled(&ran.scratch()).status, "succeeded");
    assert!(ran.out.contains("owner's checklist"), "{}", ran.out);
    assert_eq!(term.reads(), 6, "{}", term.shown());
    no_limit(&term);
    let shown = term.shown();
    assert_eq!(bells(&term), 2, "{shown}");
    for opened in shown.split(BELL).skip(1) {
        let prompt = opened.strip_prefix(WAITS).unwrap_or_else(|| {
            panic!("the bell comes with the waiting line: {opened}");
        });
        assert!(
            prompt.starts_with("Type a to approve, "),
            "then the first prompt: {prompt}"
        );
    }
    assert!(shown.contains("ding\\u{0007}"), "{shown}");
    assert!(!ran.all().contains(BELL), "{}", ran.all());
    assert!(env.known().0.is_empty(), "{:?}", env.known());
}

/// On the sample's own flow, whose gate also asks for the item's id typed
/// back, no prompt has a limit; the bell rings once, for the Review, not again
/// for the typed id, and never for the run's Drafts (story 4.58).
#[tokio::test]
async fn the_samples_gate_has_no_limit_on_the_typed_id_either() {
    let env = env();
    let model = Model::new();
    let term = env.owner_at_the_gate();

    let ran = env.golden(env.on_fakes(&term, &model)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(
        term.shown().contains("Type the item id "),
        "{}",
        term.shown()
    );
    no_limit(&term);
    let drafts = env.open(&ran.scratch(), "draft").len();
    assert!(drafts > 0, "the run wrote documents");
    assert_eq!(bells(&term), 1, "{}", term.shown());
}

/// Ctrl-C at the prompt, Ctrl-C after the answer and before it is written,
/// and the end of input each write nothing and leave the run waiting; the
/// last line says so and names the command, which then decides the item.
/// That command alone keeps its 10 minutes and does not ring.
#[tokio::test]
async fn ending_the_wait_leaves_the_run_waiting_and_names_the_command() {
    for what in ["Ctrl-C", "Ctrl-C before the write", "the end of input"] {
        let env = env();
        let model = Model::new();
        let term = FakeTerminal::new();
        match what {
            "Ctrl-C" => term.interrupt(),
            "Ctrl-C before the write" => {
                term.line("a");
                term.interrupt();
            }
            _ => {}
        }

        let ran = env.gated(env.on_fakes(&term, &model)).await;

        let said = ran.all();
        assert_eq!(ran.code, 1, "{what}: {said}");
        assert!(!said.contains(FAILED), "{what}: {said}");
        assert_eq!(bells(&term), 1, "{what}");
        no_limit(&term);
        let root = ran.scratch();
        assert!(env.known().0.is_empty(), "{what}: {:?}", env.known());
        assert_eq!(env.journaled(&root).status, "running", "{what}");
        let item = env.open_review(&root);
        let last = ran.err.lines().last().unwrap_or_default();
        assert!(
            last.contains(&format!("the run is waiting for you at Review item {item}")),
            "{what}: {last}"
        );
        let command = last
            .split('`')
            .find_map(|c| c.strip_prefix("agentic gate "))
            .unwrap_or_else(|| panic!("{what}: no command: {last}"));
        let args: Vec<String> = command.split(' ').map(str::to_string).collect();
        assert_eq!(args[0], item, "{what}: {last}");

        let idle = FakeTerminal::new();
        idle.time_out();
        let timed_out = env.plain_gate(&args, &idle, &model).await;
        assert_eq!(timed_out.code, 1, "{what}: {}", timed_out.all());
        assert!(
            timed_out
                .err
                .contains("nothing was typed within 10 minutes; nothing was written"),
            "{what}: {}",
            timed_out.err
        );
        assert_eq!(
            idle.timeouts(),
            [Some(std::time::Duration::from_secs(600))],
            "{what}"
        );
        assert_eq!(bells(&idle), 0, "{what}: {}", idle.shown());
        assert!(!idle.shown().contains(WAITS), "{what}");

        let answer = FakeTerminal::new();
        answer.line("a");
        let answered = env.plain_gate(&args, &answer, &model).await;
        assert_eq!(answered.code, 0, "{what}: {}", answered.all());
        assert_eq!(env.journaled(&root).status, "succeeded", "{what}");
    }
}

/// A long held version is shown in pages: the pause is the gate's first
/// prompt, so the bell comes just before it, and it has no limit either.
#[tokio::test]
async fn a_page_pause_has_no_limit_and_rings_as_the_first_prompt() {
    let env = env();
    let mut model = Arc::into_inner(Model::returning()).unwrap();
    model.work = FakeLlm::new(
        (0..40)
            .map(|_| ScriptedTurn::text("a line\n".repeat(60)).usage(400, 20))
            .collect(),
    );
    let term = FakeTerminal::new();
    term.line(""); // the next page
    term.interrupt();

    let ran = env.golden(env.on_fakes(&term, &Arc::new(model))).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(term.reads(), 2);
    no_limit(&term);
    let shown = term.shown();
    assert_eq!(bells(&term), 1, "{shown}");
    let opened = shown.split_once(WAITS).unwrap().1;
    assert!(opened.starts_with("  -- 40 of "), "{opened}");
}

/// Ctrl-C at an escalated Review item also exits 1 with the waiting words,
/// not with those of an item skipped until the answer loop ended. After the
/// Review was skipped, the open Drafts are not asked (story 4.58): the Review
/// is asked again, and Ctrl-C there names it.
#[tokio::test]
async fn ctrl_c_names_the_review_the_run_waits_at() {
    for (what, skipped) in [("at the first ask", false), ("after a skip", true)] {
        let env = env();
        let model = if skipped {
            Model::new()
        } else {
            Model::returning()
        };
        let term = FakeTerminal::new();
        if skipped {
            term.line("s");
        }
        term.interrupt();

        let ran = env.golden(env.on_fakes(&term, &model)).await;

        let said = ran.all();
        assert_eq!(ran.code, 1, "{what}: {said}");
        let item = env.open_review(&ran.scratch());
        assert!(
            said.contains(&format!("the run is waiting for you at Review item {item}")),
            "{what}: {said}"
        );
        assert!(!said.contains(FAILED), "{what}: {said}");
        assert!(!said.contains("answer loop"), "{what}: {said}");
        let root = ran.scratch();
        assert_eq!(term.reads(), 1 + usize::from(skipped), "{what}");
        assert_eq!(bells(&term), 1, "{what}: {}", term.shown());
        assert!(!env.open(&root, "draft").is_empty(), "setup: {what}");
        assert!(!term.shown().contains("Draft item "), "{what}");
    }
}

/// Story 4.58 (DR-462): once the answered gate let the run finish with only
/// Drafts open, golden-local ends well with no further prompt: exit 0, the
/// checklist, then one line for each Draft with the command that dismisses
/// it. The Drafts open at the gate were not asked before it, rang nothing and
/// are unchanged. `agentic gate` on its own still shows them, and the named
/// command dismisses its Draft.
#[tokio::test]
async fn a_finished_run_with_only_drafts_open_ends_well_and_names_each() {
    let env = env();
    let model = Model::new();
    let term = FakeTerminal::new();
    let later = term.clone();
    let (scratch, places) = (env.scratch.clone(), env.places.clone());
    let at_the_gate = Arc::new(Mutex::new(Vec::new()));
    let seen = at_the_gate.clone();
    term.line_and("a", move || {
        let root = scratch_project(&scratch).unwrap();
        let db = places.base.project(&project_id(&root)).state_db();
        let mut items = Reader::open(&db).unwrap().open_items().unwrap();
        let review = items.iter().find(|i| i.kind.as_str() == "review").unwrap();
        // Any later prompt meets the end of input.
        later.line(&review.id);
        items.retain(|i| i.kind.as_str() == "draft");
        *seen.lock().unwrap() = items;
    });

    let ran = env.golden(env.on_fakes(&term, &model)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(term.reads(), 2, "the choice and the id: {}", term.shown());
    assert_eq!(bells(&term), 1, "{}", term.shown());
    assert!(!term.shown().contains("Draft item "), "{}", term.shown());
    assert!(!ran.all().contains(FAILED), "{}", ran.all());
    let root = ran.scratch();
    let reader = Reader::open(&env.layout(&root).state_db()).unwrap();
    let before = at_the_gate.lock().unwrap().clone();
    assert!(!before.is_empty(), "setup: a Draft was open at the gate");
    for draft in before {
        assert_eq!(reader.inbox_item(&draft.id).unwrap(), Some(draft));
    }
    let drafts = env.open(&root, "draft");
    let (_, end) = ran.out.split_once("owner's checklist").unwrap();
    let mut commands = Vec::new();
    for id in &drafts {
        let lines: Vec<&str> = end.lines().filter(|l| l.contains(id.as_str())).collect();
        assert_eq!(lines.len(), 1, "one line for {id}: {end}");
        let command = lines[0]
            .split('`')
            .find_map(|c| c.strip_prefix("agentic gate "))
            .unwrap_or_else(|| panic!("no command: {}", lines[0]));
        assert!(lines[0].contains("Draft item "), "{}", lines[0]);
        assert_eq!(command, format!("{id} --project {}", root.display()));
        commands.push(command);
    }

    let looking = FakeTerminal::new();
    for _ in &drafts {
        looking.line("s");
    }
    let project = ["--project".to_string(), root.display().to_string()];
    let shown = env.plain_gate(&project, &looking, &model).await;
    assert_eq!(shown.code, 0, "{}", shown.all());
    for id in &drafts {
        assert!(looking.shown().contains(&format!("Draft item {id}")));
    }
    assert_eq!(env.open(&root, "draft"), drafts);

    let args: Vec<String> = commands[0].split(' ').map(str::to_string).collect();
    let dismissing = FakeTerminal::new();
    dismissing.line("d");
    let dismissed = env.plain_gate(&args, &dismissing, &model).await;
    assert_eq!(dismissed.code, 0, "{}", dismissed.all());
    assert_eq!(env.open(&root, "draft"), drafts[1..]);
}

/// The owner's terminal, on which another run of the scratch project fails
/// just before golden-local opens its gate, so a Failure item is open beside
/// the gate's Review.
struct FailureBeside {
    term: FakeTerminal,
    scratch: PathBuf,
    places: Places,
    done: std::sync::atomic::AtomicBool,
}

impl FailureBeside {
    /// `agentic run relay` on a model that fails, once a Review is open and
    /// nobody holds the project.
    fn fail_a_run(&self) {
        let Some(root) = scratch_project(&self.scratch) else {
            return;
        };
        let db = self.places.base.project(&project_id(&root)).state_db();
        let waits = Reader::open(&db)
            .and_then(|r| r.open_items())
            .is_ok_and(|items| items.iter().any(|i| i.kind.as_str() == "review"));
        if !waits || self.done.swap(true, Ordering::SeqCst) {
            return;
        }
        let ctx = RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: fixed(Model::failing().providers()),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: am_engine::limits::ExecLimits::new(),
            raw_stream: None,
        };
        let args = [
            "relay".to_string(),
            "--project".to_string(),
            root.display().to_string(),
        ];
        std::thread::spawn(move || {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(run(&args, ctx, &mut out, &mut err))
        })
        .join()
        .unwrap();
    }
}

impl am_domain::Terminal for FailureBeside {
    fn interactive(&self) -> bool {
        self.fail_a_run();
        self.term.interactive()
    }
    fn show(&mut self, text: &str) {
        self.term.show(text)
    }
    fn read_line(
        &mut self,
        timeout: Option<std::time::Duration>,
    ) -> Result<String, am_domain::TerminalError> {
        self.term.read_line(timeout)
    }
    fn discard_typed_ahead(&mut self) {
        self.term.discard_typed_ahead()
    }
    fn read_secret(&mut self) -> Result<am_domain::SecretString, am_domain::TerminalError> {
        self.term.read_secret()
    }
    fn interrupted(&mut self) -> bool {
        self.term.interrupted()
    }
}

/// Story 4.58 (owner, 2026-12-26): a succeeded run with an item other than a
/// Draft still open exits 1 and names it, without asking about it: only the
/// gate the run waits at is asked, and rings. The item stays open.
#[tokio::test]
async fn a_finished_run_with_another_kind_of_item_open_exits_one_and_names_it() {
    let env = env();
    let term = FakeTerminal::new();
    term.line("a");
    // Any later prompt would take this answer.
    term.line("d");
    let mut ctx = env.on_fakes(&term, &Model::new());
    ctx.terminal = Box::new(FailureBeside {
        term: term.clone(),
        scratch: env.scratch.clone(),
        places: env.places.clone(),
        done: false.into(),
    });

    let ran = env.gated(ctx).await;

    let shown = term.shown();
    assert_eq!(term.reads(), 1, "{shown}");
    assert!(shown.contains("Review item "), "{shown}");
    assert!(!shown.contains("Failure item "), "{shown}");
    assert_eq!(bells(&term), 1, "{shown}");
    no_limit(&term);
    let open = env.open(&ran.scratch(), "failure");
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(ran.code, 1, "{}", ran.all());
    let last = ran.err.lines().last().unwrap_or_default();
    let id = &open[0];
    let words = format!("the run succeeded, and Failure item {id} still waits");
    assert!(last.contains(&words), "{}", ran.all());
    let command = format!("`agentic gate {id} --project ");
    assert!(last.contains(&command), "{}", ran.all());
    assert!(!ran.all().contains(FAILED), "{}", ran.all());
}

/// DR-480: an interrupt that arrives while the run's last step is working,
/// and does not stop it. The step's model answers only once the gate has seen
/// the interrupt.
#[cfg(target_os = "macos")]
mod late_interrupt {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[derive(Default)]
    struct Signal {
        calls: AtomicUsize,
        sent: AtomicBool,
        seen: tokio::sync::Notify,
    }

    struct LastStep {
        model: Arc<Model>,
        signal: Arc<Signal>,
    }

    impl LlmProvider for LastStep {
        fn reports_off_this_mac(&self, _model: &str) -> bool {
            false
        }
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
            let answer = self.model.stream(request, cancel, sink);
            // The first call is the step before the gate, the second the one
            // after it; the interrupt is seen only once.
            if self.signal.calls.fetch_add(1, Ordering::SeqCst) != 1 {
                return answer;
            }
            let signal = self.signal.clone();
            Box::pin(async move {
                signal.sent.store(true, Ordering::SeqCst);
                signal.seen.notified().await;
                answer.await
            })
        }
    }

    struct Interrupted {
        term: FakeTerminal,
        signal: Arc<Signal>,
    }

    impl am_domain::Terminal for Interrupted {
        fn interactive(&self) -> bool {
            self.term.interactive()
        }
        fn show(&mut self, text: &str) {
            self.term.show(text)
        }
        fn read_line(
            &mut self,
            timeout: Option<std::time::Duration>,
        ) -> Result<String, am_domain::TerminalError> {
            self.term.read_line(timeout)
        }
        fn discard_typed_ahead(&mut self) {
            self.term.discard_typed_ahead()
        }
        fn read_secret(&mut self) -> Result<am_domain::SecretString, am_domain::TerminalError> {
            self.term.read_secret()
        }
        fn interrupted(&mut self) -> bool {
            let now = self.signal.sent.swap(false, Ordering::SeqCst);
            if now {
                self.signal.seen.notify_one();
            }
            now
        }
        /// Left to the stop watcher, which was asked for no stop.
        fn interrupt_was_terminate(&self) -> bool {
            true
        }
    }

    /// The gate ends with an error although the run succeeded: golden-local
    /// still exits 1, and says that the run succeeded.
    #[tokio::test]
    async fn a_gate_error_after_a_succeeded_run_does_not_say_the_run_failed() {
        // Story 12.43: a folder whose name holds shell characters.
        let env = env_with(pasted::ODD);
        let signal = Arc::new(Signal::default());
        let term = FakeTerminal::new();
        term.line("a");
        let provider = Arc::new(LastStep {
            model: Model::new(),
            signal: signal.clone(),
        });
        let providers: am_app::cli::Providers =
            Arc::new(move |_m: &ModelRef| Ok(provider.clone() as Arc<dyn LlmProvider>));
        let mut ctx = env.on_fakes(&term, &Model::new());
        ctx.providers = fixed(providers);
        ctx.terminal = Box::new(Interrupted { term, signal });

        let ran = env.gated(ctx).await;

        assert_eq!(env.journaled(&ran.scratch()).status, "succeeded");
        assert!(ran.err.contains("interrupted"), "setup: {}", ran.err);
        assert_eq!(ran.code, 1, "{}", ran.all());
        assert!(!ran.all().contains(FAILED), "{}", ran.all());
        let last = ran.err.lines().last().unwrap_or_default();
        assert!(last.contains("the run succeeded, but "), "{}", ran.all());
        let status = ["agentic", "status", "--project"];
        pasted::assert_suggests(last, &status, &ran.scratch(), &[]);
    }
}

/// A run that failed, at a model step or by the owner's reject, keeps
/// today's words and exit 1; so does a gate that was only skipped, which
/// rings once although golden-local asks it again.
#[tokio::test]
async fn a_failed_run_or_a_skipped_gate_keeps_todays_words() {
    for (what, model, lines, rung) in [
        ("a failed step", Model::failing(), vec![], 0),
        ("a reject", Model::new(), vec!["j", "reject"], 1),
        ("a skip", Model::new(), vec!["s"; 20], 1),
    ] {
        let env = env();
        let term = FakeTerminal::new();
        for line in lines {
            term.line(line);
        }

        let ran = env.gated(env.on_fakes(&term, &model)).await;

        assert_eq!(ran.code, 1, "{what}: {}", ran.all());
        assert!(ran.err.contains(FAILED), "{what}: {}", ran.err);
        assert!(
            !ran.all().contains("the run is waiting for you"),
            "{what}: {}",
            ran.all()
        );
        assert_eq!(bells(&term), rung, "{what}: {}", term.shown());
    }
}

impl Model {
    /// A model that answers every step with `text`.
    fn saying(text: &str) -> Arc<Model> {
        let says = || {
            FakeLlm::new(
                (0..10)
                    .map(|_| ScriptedTurn::text(text).usage(400, 20))
                    .collect(),
            )
        };
        Arc::new(Model {
            work: says(),
            review: says(),
            asked: Mutex::new(Vec::new()),
        })
    }

    /// A model whose every call fails for good.
    fn failing() -> Arc<Model> {
        let fails = || {
            FakeLlm::new(vec![ScriptedTurn::fail(ProviderError::Http {
                status: 400,
                body: "bad request".into(),
                retry_after_ms: None,
            })])
        };
        Arc::new(Model {
            work: fails(),
            review: fails(),
            asked: Mutex::new(Vec::new()),
        })
    }
}

// ------------------------------------------------------------------ story 4.13: the record

const RECORD: &str = "--record";
/// Put in the model's words and in the environment; never in the record.
const CONTENT_CANARY: &str = "canary-golden-words-4d13";
const KEY_CANARY: &str = "sk-canary-golden-4130-KEYK";

impl Env {
    fn record_path(&self, sha: &str) -> PathBuf {
        self.places
            .app_data
            .join(format!("golden-local/{sha}.json"))
    }

    fn record(&self, sha: &str) -> serde_json::Value {
        let path = self.record_path(sha);
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        serde_json::from_str(&text).unwrap()
    }

    /// golden-local `--record` on fakes, from `source`.
    async fn recorded(&self, model: &Arc<Model>, term: &FakeTerminal, source: SourceReader) -> Ran {
        let mut ctx = self.on_fakes(term, model);
        ctx.source = source;
        self.golden_with(ctx, &[RECORD]).await
    }
}

impl Model {
    /// The work succeeds; the reviews answer `reviews` in turn.
    fn reviewing(reviews: &[&str]) -> Arc<Model> {
        Arc::new(Model {
            work: FakeLlm::new(
                (0..40)
                    .map(|_| ScriptedTurn::text(CONTENT_CANARY).usage(400, 20))
                    .collect(),
            ),
            review: FakeLlm::new(
                reviews
                    .iter()
                    .map(|r| ScriptedTurn::text(*r).usage(300, 8))
                    .collect(),
            ),
            asked: Mutex::new(Vec::new()),
        })
    }
}

const APPROVES: &str = "{\"verdict\":\"approve\"}";
const RETURNS: &str = "{\"verdict\":\"return\",\"note\":\"Shorter, please.\"}";

/// A pass leaves one record, named by the commit: mode 600 in a folder of
/// mode 700, with the fields of the shared example and no other, and nothing
/// the model said, no key and no path.
#[tokio::test]
async fn a_pass_leaves_an_owner_only_record_of_the_commit() {
    let env = env();
    let model = Model::reviewing(&[APPROVES]);
    let mut ctx = env.on_fakes(&env.owner_at_the_gate(), &model);
    ctx.var = vars(&[
        (MODEL_VAR, DEFAULT_MODEL),
        ("ANTHROPIC_API_KEY", KEY_CANARY),
    ]);

    let ran = env.golden_with(ctx, &[RECORD]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let path = env.record_path(SHA);
    assert!(
        ran.out.contains(&path.display().to_string()),
        "it says where: {}",
        ran.out
    );
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    assert_eq!(made(path.parent().unwrap()), vec![path.clone()]);

    let record = env.record(SHA);
    let example: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(am_testkit::fixture("golden-local/record.json")).unwrap(),
    )
    .unwrap();
    let shape =
        |v: &serde_json::Value| -> Vec<(String, std::mem::Discriminant<serde_json::Value>)> {
            v.as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), std::mem::discriminant(v)))
                .collect()
        };
    assert_eq!(
        shape(&record),
        shape(&example),
        "the listed fields: {record}"
    );
    assert_eq!(record["sha"], SHA);
    assert_eq!(record["clean"], true);
    // The template by its path in the repository, never this Mac's.
    let template = sample()
        .strip_prefix(am_testkit::repo_root())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(record["template"], template);
    assert_eq!(record["workflow"], flow());
    assert_eq!(record["model"], DEFAULT_MODEL);
    assert_eq!(record["result"], "pass");
    let root = ran.scratch();
    let run = env.journaled(&root);
    assert_eq!(record["run_id"], run.id.as_str());

    // Every step that called a model, each branch apart, with no repair.
    let reader = Reader::open(&env.layout(&root).state_db()).unwrap();
    let called: BTreeSet<String> = reader
        .steps(&run.id)
        .unwrap()
        .into_iter()
        .filter(|s| !reader.calls_for_step(&s.id).unwrap().is_empty())
        .map(|s| match s.branch_key {
            Some(b) => format!("{}/{b}", s.step_key),
            None => s.step_key,
        })
        .collect();
    let repairs = record["repairs"].as_object().unwrap();
    assert_eq!(repairs.keys().cloned().collect::<BTreeSet<_>>(), called);
    assert!(called.len() > 5, "{called:?}");
    assert!(repairs.values().all(|n| *n == 0), "{record}");

    let text = std::fs::read_to_string(&path).unwrap();
    let scratch = root.display().to_string();
    for absent in [CONTENT_CANARY, KEY_CANARY, "sk-", scratch.as_str()] {
        assert!(!text.contains(absent), "{absent}: {text}");
    }
}

/// The key a call carries (put in its header as am-net puts one) is not in
/// the record of a run on the binary's own wiring.
#[tokio::test]
async fn the_record_of_a_wired_run_holds_no_key() {
    let env = env();
    let (ran, _) = env.wired_with(vars(&[]), &[RECORD]).await;
    let text = std::fs::read_to_string(env.record_path(SHA))
        .unwrap_or_else(|e| panic!("{e}: {}", ran.all()));
    assert!(!text.contains(HEADER_CANARY), "{text}");
    assert!(!text.contains("authorization"), "{text}");
}

/// Repairs are counted per step over its attempts: an unclear review
/// repaired once is 1; the same step repaired again in its next attempt is 2.
#[tokio::test]
async fn repairs_are_counted_per_step_over_its_attempts() {
    for (reviews, wanted) in [
        (&["Hm.", APPROVES][..], 1),
        (&["Hm.", RETURNS, "Hm.", APPROVES], 2),
    ] {
        let env = env();
        let ran = env
            .recorded(
                &Model::reviewing(reviews),
                &env.owner_at_the_gate(),
                source_at(SHA, true),
            )
            .await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        let record = env.record(SHA);
        let repaired: Vec<(&String, &serde_json::Value)> = record["repairs"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, n)| **n != 0)
            .collect();
        assert_eq!(repaired.len(), 1, "{record}");
        assert!(repaired[0].0.ends_with(".review"), "{record}");
        assert_eq!(*repaired[0].1, wanted, "{record}");
    }
}

/// A run that failed, that the owner left waiting or that waits at an
/// escalated Review (exit 0) is not a pass, and its record replaces an older
/// pass of the same commit.
#[tokio::test]
async fn a_run_that_did_not_pass_replaces_an_older_pass() {
    let skipping = FakeTerminal::new();
    for _ in 0..200 {
        skipping.line("s");
    }
    for (what, model, term, code) in [
        ("failed", Model::failing(), FakeTerminal::new(), 1),
        ("left waiting", Model::new(), FakeTerminal::new(), 1),
        ("escalated", Model::returning(), skipping, 0),
    ] {
        let env = env();
        let ran = env
            .recorded(
                &Model::new(),
                &env.owner_at_the_gate(),
                source_at(SHA, true),
            )
            .await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        assert_eq!(env.record(SHA)["result"], "pass");

        let ran = env.recorded(&model, &term, source_at(SHA, true)).await;

        assert_eq!(ran.code, code, "{what}: {}", ran.all());
        assert_eq!(env.record(SHA)["result"], "fail", "{what}");
    }
}

/// Review round 2: a review whose reply was still unclear after its one
/// repair never gave a valid answer, also when a later one approved.
#[tokio::test]
async fn a_review_unclear_after_its_repair_is_not_a_pass() {
    let env = env();
    let ran = env
        .recorded(
            &Model::reviewing(&["Hm.", "Hm.", APPROVES]),
            &env.owner_at_the_gate(),
            source_at(SHA, true),
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.record(SHA)["result"], "fail", "{}", ran.all());
    assert!(ran.err.contains(".review (no valid answer"), "{}", ran.err);
}

/// Review round 1: an older pass is gone from the moment a new run starts,
/// so a run that dies before it can write its record leaves none.
#[tokio::test]
async fn an_older_pass_is_gone_while_a_new_run_goes_on() {
    let env = env();
    let ran = env
        .recorded(
            &Model::new(),
            &env.owner_at_the_gate(),
            source_at(SHA, true),
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let path = env.record_path(SHA);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let source: SourceReader = {
        let (path, seen) = (path.clone(), seen.clone());
        // Read as golden-local starts, and after the run before its record.
        Arc::new(move || {
            seen.lock().unwrap().push(path.exists());
            Ok(SourceState {
                sha: SHA.into(),
                clean: true,
            })
        })
    };
    let ran = env
        .recorded(&Model::new(), &env.owner_at_the_gate(), source)
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(*seen.lock().unwrap(), [true, false]);
    assert!(path.exists());
}

/// Review round 1: a run that succeeded past a failed branch (the owner went
/// on with the finished ones) is not a pass: not every step gave a valid
/// answer. golden-local ends as before and names the branch.
#[tokio::test]
async fn a_run_that_went_on_past_a_failed_branch_is_not_a_pass() {
    let env = env();
    let mut work = vec![
        ScriptedTurn::text("Done.").usage(400, 20),
        ScriptedTurn::fail(ProviderError::Http {
            status: 400,
            body: "bad request".into(),
            retry_after_ms: None,
        }),
    ];
    work.extend((0..10).map(|_| ScriptedTurn::text("Done.").usage(400, 20)));
    let model = Arc::new(Model {
        work: FakeLlm::new(work),
        review: FakeLlm::new(vec![ScriptedTurn::text(APPROVES).usage(300, 8)]),
        asked: Mutex::new(Vec::new()),
    });
    let term = FakeTerminal::new();
    for line in ["answer", "continue_with_finished", ""] {
        term.line(line);
    }
    // The Owner's gate after it: approve, and the Review's id typed back.
    let (later, scratch, places) = (term.clone(), env.scratch.clone(), env.places.clone());
    term.line_and("a", move || {
        let root = scratch_project(&scratch).unwrap();
        let db = places.base.project(&project_id(&root)).state_db();
        let open = Reader::open(&db).unwrap().open_items().unwrap();
        let review = open.iter().find(|i| i.kind.as_str() == "review").unwrap();
        later.line(&review.id);
    });

    let ran = env.recorded(&model, &term, source_at(SHA, true)).await;

    let said = format!("{}\n{}", ran.all(), term.shown());
    assert_eq!(ran.code, 0, "{said}");
    assert_eq!(env.journaled(&ran.scratch()).status, "succeeded", "{said}");
    assert_eq!(env.record(SHA)["result"], "fail", "{said}");
    assert!(
        ran.err.contains("not every step succeeded") && ran.err.contains("(failed)"),
        "{}",
        ran.err
    );
}

/// The record says `clean` only when the tracked files were as committed,
/// at one commit, from the start to the end; a start that is not clean is
/// said at once.
#[tokio::test]
async fn a_changed_tree_or_a_moved_commit_is_not_clean() {
    let other = "9990000000000000000000000000000000000abc";
    for (what, source) in [
        (
            "at the start",
            sources(vec![Ok((SHA, false)), Ok((SHA, true))]),
        ),
        (
            "at the end",
            sources(vec![Ok((SHA, true)), Ok((SHA, false))]),
        ),
        (
            "a moved HEAD",
            sources(vec![Ok((SHA, true)), Ok((other, true))]),
        ),
        ("unreadable", sources(vec![Ok((SHA, true)), Err("no git")])),
    ] {
        let env = env();
        let ran = env
            .recorded(&Model::new(), &env.owner_at_the_gate(), source)
            .await;
        assert_eq!(ran.code, 0, "{what}: {}", ran.all());
        assert_eq!(env.record(SHA)["clean"], false, "{what}");
        assert!(!env.record_path(other).exists(), "{what}");
        assert_eq!(
            ran.err.contains("release-check` will refuse"),
            what == "at the start",
            "{what}: {}",
            ran.err
        );
    }
}

/// With a reviewer's model of its own, the record names both models.
#[tokio::test]
async fn a_reviewer_model_is_named_in_the_record() {
    let env = env();
    let model = Model::new();
    let mut ctx = env.on_fakes(&env.owner_at_the_gate(), &model);
    ctx.egress = ollama_up("ollama/tags.json");
    ctx.var = vars(&[(REVIEWER_VAR, DEFAULT_MODEL)]);
    let ran = env.golden_with(ctx, &[RECORD]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.record(SHA)["model"], DEFAULT_MODEL, "one model, once");

    let ctx = env.context(
        &env.owner_at_the_gate(),
        fixed(model.providers()),
        ollama_up("ollama/tags.json"),
        vars(&[(REVIEWER_VAR, BIG_MODEL)]),
    );
    let ran = env.golden_with(ctx, &[RECORD]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let named = env.record(SHA)["model"].as_str().unwrap().to_string();
    assert!(
        named.contains(DEFAULT_MODEL) && named.contains(BIG_MODEL),
        "{named}"
    );
}

/// Without `--record` nothing is written; with it and no readable commit,
/// nothing is made or sent; an option given twice is refused.
#[tokio::test]
async fn a_record_is_only_written_when_asked_for_and_possible() {
    let env = env();
    let model = Model::new();
    let ran = env
        .golden(env.on_fakes(&env.owner_at_the_gate(), &model))
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(!env.places.app_data.join("golden-local").exists());

    let env = self::env();
    let model = Model::new();
    let ran = env
        .recorded(
            &model,
            &env.owner_at_the_gate(),
            sources(vec![Err("no commit here")]),
        )
        .await;
    assert_ne!(ran.code, 0);
    assert!(ran.err.contains("no commit here"), "{}", ran.err);
    assert!(made(&env.scratch).is_empty(), "{:?}", made(&env.scratch));
    assert_eq!(model.calls(), 0);

    let ctx = env.on_fakes(&env.owner_at_the_gate(), &model);
    let ran = env.golden_with(ctx, &[RECORD, RECORD]).await;
    assert_eq!(ran.code, 2, "{}", ran.all());
    assert_eq!(model.calls(), 0);
}

/// A pass whose record cannot be written is said and exits 1: the release
/// gate would not see it.
#[tokio::test]
async fn a_pass_with_no_record_written_is_an_error() {
    let env = env();
    let records = env.places.app_data.join("golden-local");
    std::fs::create_dir_all(&records).unwrap();
    // Nothing can be made in it.
    std::fs::set_permissions(&records, std::fs::Permissions::from_mode(0o500)).unwrap();
    let ran = env
        .recorded(
            &Model::new(),
            &env.owner_at_the_gate(),
            source_at(SHA, true),
        )
        .await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("record was not written"), "{}", ran.err);
}

/// The real reader: HEAD's sha, clean with an untracked file, not clean with
/// a changed or a staged tracked file, and an error outside a repository.
#[test]
fn the_source_is_read_from_git() {
    let dir = tempfile::tempdir().unwrap();
    assert!(repo_state(dir.path()).is_err(), "no repository");
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir.path())
            .env_remove("GIT_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    git(&["init", "-q"]);
    std::fs::write(dir.path().join("a"), "1").unwrap();
    git(&["add", "a"]);
    git(&["commit", "-q", "-m", "c"]);
    let sha = git(&["rev-parse", "HEAD"]);
    std::fs::write(dir.path().join("untracked"), "1").unwrap();
    let state = repo_state(dir.path()).unwrap();
    assert_eq!((state.sha, state.clean), (sha.clone(), true));
    std::fs::write(dir.path().join("a"), "2").unwrap();
    assert!(!repo_state(dir.path()).unwrap().clean);
    git(&["add", "a"]);
    let state = repo_state(dir.path()).unwrap();
    assert_eq!((state.sha, state.clean), (sha, false));
}

/// A real Ctrl-C (SIGINT, macOS, as the stop watcher), in a process of its
/// own: a child re-executed from this test binary.
#[cfg(target_os = "macos")]
mod ctrl_c {
    use super::*;
    use am_testkit::crash::CrashChild;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    const DIR: &str = "AM_APP_GOLDEN_CHILD_DIR";
    const AT: &str = "AM_APP_GOLDEN_CHILD_AT";
    /// While a model call of the run streams.
    const IN_THE_RUN: &str = "in the run";
    /// While the scratch project is opened to record its files as made, with
    /// the project already known and no run started.
    const BEFORE_THE_RUN: &str = "before the run";

    /// Sends this process one SIGINT and gives it time to arrive.
    fn ctrl_c() {
        let pid = std::process::id().to_string();
        let sent = std::process::Command::new("/bin/kill")
            .args(["-INT", &pid])
            .status()
            .unwrap();
        assert!(sent.success());
        std::thread::sleep(Duration::from_millis(300));
    }

    struct Interrupting {
        model: FakeLlm,
        sent: AtomicBool,
    }

    impl LlmProvider for Interrupting {
        fn reports_off_this_mac(&self, _model: &str) -> bool {
            false
        }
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
            if !self.sent.swap(true, Ordering::SeqCst) {
                ctrl_c();
            }
            self.model.stream(request, cancel, sink)
        }
    }

    /// Presses Ctrl-C at the first look at a root once a project is known.
    struct InterruptingIdentity {
        inner: FakeProjectIdentity,
        places: Places,
        sent: AtomicBool,
    }

    impl am_domain::ProjectIdentity for InterruptingIdentity {
        fn root(&self, root: &Path) -> Result<am_domain::RootIdentity, am_domain::IdentityError> {
            if !am_app::runtime::records(&self.places.base).is_empty()
                && !self.sent.swap(true, Ordering::SeqCst)
            {
                ctrl_c();
            }
            self.inner.root(root)
        }
        fn locate(
            &self,
            recorded: &am_domain::RootIdentity,
        ) -> Result<am_domain::VolumeState, am_domain::IdentityError> {
            self.inner.locate(recorded)
        }
        fn mac_name(&self) -> Result<String, am_domain::IdentityError> {
            self.inner.mac_name()
        }
    }

    fn env_in(dir: &Path) -> Env {
        let home = dir.join("home");
        Env {
            _dir: tempfile::tempdir().unwrap(),
            places: Places::under(&home.join("Library/Application Support"), &home),
            scratch: dir.join("scratch"),
        }
    }

    /// Not a test of its own: the child, when [`DIR`] is set.
    #[test]
    fn child_entry() {
        let Ok(dir) = std::env::var(DIR) else {
            return;
        };
        let env = env_in(Path::new(&dir));
        let in_the_run = std::env::var(AT).unwrap() == IN_THE_RUN;
        let model = Arc::new(Interrupting {
            model: FakeLlm::new(vec![ScriptedTurn::hang()]),
            sent: AtomicBool::new(!in_the_run),
        });
        let providers: am_app::cli::Providers =
            Arc::new(move |_m: &ModelRef| Ok(model.clone() as Arc<dyn LlmProvider>));
        let mut ctx = env.context(
            &FakeTerminal::new(),
            fixed(providers),
            ollama_up("ollama/tags.json"),
            vars(&[]),
        );
        ctx.identity = Arc::new(InterruptingIdentity {
            inner: FakeProjectIdentity::new("Test Mac"),
            places: env.places.clone(),
            sent: AtomicBool::new(in_the_run),
        });
        let seed = [
            "--seed-rows".to_string(),
            seed_fixture().to_string_lossy().into_owned(),
        ];
        let ran = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(env.golden_with(ctx, &seed));
        std::fs::write(
            Path::new(&dir).join("done"),
            format!("{}\n{}", ran.code, ran.all()),
        )
        .unwrap();
    }

    #[test]
    fn leaves_no_scratch_project_known_whenever_it_comes() {
        for at in [IN_THE_RUN, BEFORE_THE_RUN] {
            let dir = tempfile::tempdir().unwrap();
            let env = env_in(dir.path());
            std::fs::create_dir_all(dir.path().join("home")).unwrap();
            std::fs::create_dir_all(&env.scratch).unwrap();

            let mut child = CrashChild::spawn(
                "ctrl_c::child_entry",
                &[
                    (DIR, dir.path().to_string_lossy().into_owned()),
                    (AT, at.to_string()),
                ],
            );
            let ended = child
                .wait_exit(Duration::from_secs(60))
                .expect("the child ends");

            let root = scratch_project(&env.scratch).expect("the scratch project");
            assert!(env.known().0.is_empty(), "{at}: {:?}", env.known());
            assert_eq!(env.known().1, "", "{at}: the root index");
            assert!(ended.success(), "{at}: {ended}: {}", child.output());
            let done = std::fs::read_to_string(dir.path().join("done")).unwrap();
            assert!(!done.starts_with("0\n"), "{at}: {done}");
            assert!(done.contains("interrupted"), "{at}: {done}");
            if at == IN_THE_RUN {
                // Kept as it was, for `agentic resume` (story 3.11).
                assert_eq!(env.journaled(&root).status, "running", "{done}");
            } else {
                let journal = Reader::open(&env.layout(&root).state_db()).unwrap();
                assert!(journal.runs().unwrap().is_empty(), "no run starts: {done}");
            }
        }
    }
}
