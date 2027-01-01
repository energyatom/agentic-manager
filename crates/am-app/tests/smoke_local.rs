//! Epic 3 story 26 (plan `story-weekly-local-smoke-test-plan.md`; AD-12,
//! AD-15, AD-32; DR-170, DR-234): `agentic smoke-local`, in process through
//! `am_app::smoke::smoke_local`, on a stream copy of nothing: the command
//! makes its own project from `fixtures/projects/smoke-local/`.
//!
//! Every row of the plan's I/O & Edge-Case Matrix has a test here:
//! first run, second run (and a second start while one waits, which
//! queues), no server, no tool-capable model, not a terminal, `CI` set,
//! the raw option off, on with an odd local reply (and a reply that is not
//! odd), on with a non-reserved Account, on with another project. The
//! adapter's own detection is `am-providers/tests/raw_stream.rs`; the file
//! writer's is the unit rows at the end; the repo scans are
//! `am-e2e/tests/trust/rule_smoke_local.rs`.
//!
//! The API these tests fix (decisions of the tester, 2026-12-01; the plan
//! leaves names and structure to the build):
//!
//! ```text
//! am_app::smoke::SMOKE_PROJECT_ID: &str            (a UUIDv7 text)
//! am_app::smoke::SmokeContext {
//!     places: Places, identity: Arc<dyn ProjectIdentity>,
//!     terminal: Box<dyn Terminal>, providers: ProvidersFactory,
//!     clock: Arc<dyn Clock>, limits: Arc<ExecLimits>,
//!     egress: Arc<dyn EgressClient>,       // the preflight's local discovery
//!     var: Arc<dyn Fn(&str) -> Option<String> + Send + Sync>, // `CI` and the raw option
//! }
//! am_app::smoke::smoke_local(ctx, out: &mut dyn Write, err: &mut dyn Write) -> i32
//! am_app::cli::RunContext { raw_stream: Option<Arc<dyn RawStreamSink>>, .. }
//! am_domain::RawStreamSink::odd(&self, account: &str, run_id: &str,
//!                               step_id: &str, bytes: &[u8])
//! am_domain::RuntimeLayout::raw_streams() -> PathBuf
//! am_app::raw_stream::FileRawStream::new(layout: RuntimeLayout)  // impl RawStreamSink
//! ```
//!
//! The smoke project lives at `<app support>/agentic-manager-smoke/project/`,
//! where `<app support>` is the parent of `Places::base`'s folder.
//!
//! No network, no real model, no Keychain. Written before the command
//! exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[path = "support/account_desk.rs"]
mod account_desk;
#[path = "support/first_load.rs"]
mod first_load;
#[path = "support/pasted.rs"]
mod pasted;
use account_desk::accounts;
use am_app::cli::{AccountsContext, GateContext, RunContext, fixed, gate, wired_providers};
use am_app::runtime::Places;
use am_app::smoke::{SMOKE_PROJECT_ID, SmokeContext, smoke_local};
use am_config::ModelRef;
use am_domain::net::EgressDirectory;
use am_domain::{
    AuditSink, BoxFuture, EgressClient, EgressError, HttpRequest, HttpResponse, LlmProvider,
    ProjectId, RawStreamSink, RuntimeLayout, SecretStore,
};
use am_store::Reader;
use am_testkit::{
    FakeEgress, FakeLlm, FakeProjectIdentity, FakeSecretStore, FakeTerminal, ScriptedTurn,
};
use first_load::run;

const CLOCK: &str = "2026-12-01T09:00:00Z";
/// Story 4.20 (AD-31): `local-ollama` calls go to Ollama's native chat API;
/// the compatible captures are replayed re-written as its NDJSON.
const OLLAMA_CHAT: &str = "/api/chat";
const RAW_OPTION: &str = "AGENTIC_SMOKE_RAW_STREAM";
/// The fixture's one table id: the stem of the one file under its `tables/`.
fn table() -> String {
    let dir = am_testkit::fixture("projects/smoke-local/tables");
    let mut stems: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let name = e.unwrap().file_name().to_string_lossy().into_owned();
            name.split('.').next().unwrap().to_string()
        })
        .collect();
    assert_eq!(stems.len(), 1, "{stems:?}");
    stems.remove(0)
}

fn insert() -> String {
    format!(
        r#"{{"table":"{}","data":{{"ref":"smoke-1","note":"the smoke test ran"}}}}"#,
        table()
    )
}
/// Put in a request header the way am-net puts a key there; never in a file.
const HEADER_CANARY: &str = "canary-smoke-header-4d1e-HDRK";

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

struct Env {
    dir: tempfile::TempDir,
    places: Places,
}

fn env() -> Env {
    env_in("home")
}

fn env_in(home: &str) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join(home);
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env { dir, places }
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

/// A fake that adds a credential header before delegating, the way am-net
/// adds a key: nothing the adapter sees, everything the request carries.
struct Keyed(Arc<FakeEgress>);

impl EgressClient for Keyed {
    fn send(&self, mut request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        request
            .headers
            .push(("authorization".into(), format!("Bearer {HEADER_CANARY}")));
        self.0.send(request)
    }
}

impl Env {
    fn smoke_dir(&self) -> PathBuf {
        self.places
            .base
            .dir()
            .parent()
            .unwrap()
            .join("agentic-manager-smoke")
    }

    fn project(&self) -> PathBuf {
        self.smoke_dir().join("project")
    }

    fn layout(&self) -> RuntimeLayout {
        self.places.base.project(&smoke_id())
    }

    fn reader_opt(&self) -> Option<Reader> {
        Reader::open(&self.layout().state_db()).ok()
    }

    fn reader(&self) -> Reader {
        Reader::open(&self.layout().state_db()).unwrap()
    }

    fn context(
        &self,
        terminal: &FakeTerminal,
        providers: am_app::cli::ProvidersFactory,
        egress: Arc<dyn EgressClient>,
        var: Vars,
    ) -> SmokeContext {
        SmokeContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(terminal.clone()),
            providers,
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: am_engine::limits::ExecLimits::new(),
            egress,
            var,
        }
    }

    async fn smoke(&self, ctx: SmokeContext) -> Ran {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = smoke_local(ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    /// A whole good run: Ollama up with a tool-capable model, `FakeLlm`
    /// serving every model, the owner approving at the gate.
    async fn good(&self, var: Vars) -> (Ran, Arc<FakeLlm>, Arc<FakeEgress>) {
        let llm = Arc::new(FakeLlm::new(vec![
            ScriptedTurn::text("writing").tool_call("table_write", &insert()),
            ScriptedTurn::text("wrote it"),
        ]));
        let served = llm.clone();
        let providers: am_app::cli::Providers =
            Arc::new(move |_m: &ModelRef| Ok(served.clone() as Arc<dyn LlmProvider>));
        let egress = ollama_up("ollama/tags.json");
        let term = FakeTerminal::new();
        term.line("a");
        let ctx = self.context(&term, fixed(providers), egress.clone(), var);
        let ran = self.smoke(ctx).await;
        (ran, llm, egress)
    }

    /// [`Env::good`] when the run's step reads a row an earlier run wrote
    /// (story 4.21): its Review is tainted, so after `a` the owner types the
    /// open Review item's id, read from the journal while the prompt waits.
    async fn good_typing_the_id(&self, var: Vars) -> (Ran, Arc<FakeLlm>, Arc<FakeEgress>) {
        let llm = Arc::new(FakeLlm::new(vec![
            ScriptedTurn::text("writing").tool_call("table_write", &insert()),
            ScriptedTurn::text("wrote it"),
        ]));
        let served = llm.clone();
        let providers: am_app::cli::Providers =
            Arc::new(move |_m: &ModelRef| Ok(served.clone() as Arc<dyn LlmProvider>));
        let egress = ollama_up("ollama/tags.json");
        let term = FakeTerminal::new();
        let typing = term.clone();
        let db = self.layout().state_db();
        term.line_and("a", move || {
            let item = Reader::open(&db)
                .unwrap()
                .open_items()
                .unwrap()
                .into_iter()
                .find(|i| i.taint.is_tainted())
                .expect("a tainted Review waits");
            typing.line(&item.id);
        });
        let ctx = self.context(&term, fixed(providers), egress.clone(), var);
        let ran = self.smoke(ctx).await;
        (ran, llm, egress)
    }

    /// The same, on the binary's own factory over `egress`, whose chat
    /// endpoint replays `stream` (a `fixtures/http/` file). The chat calls
    /// go through [`Keyed`].
    async fn wired(&self, stream: &str, var: Vars) -> (Ran, Arc<FakeEgress>) {
        let egress = ollama_up("ollama/tags.json");
        egress.replay_as_native(OLLAMA_CHAT, stream);
        self.wired_on(&egress, var).await
    }

    async fn wired_on(&self, egress: &Arc<FakeEgress>, var: Vars) -> (Ran, Arc<FakeEgress>) {
        // Story 3.10 (manager-approved, fixture only): the run's window read
        // goes to a recorded Ollama with the smoke's model loaded, as on a
        // live server once the smoke's run loads it; the calls go through
        // [`Keyed`] to `egress`.
        let keyed = am_testkit::Discovering::loaded(Arc::new(Keyed(egress.clone())));
        let maker = Arc::new(
            move |_d: Arc<dyn EgressDirectory>,
                  _s: Arc<dyn SecretStore>,
                  _a: Arc<dyn AuditSink>| { keyed.clone() as Arc<dyn EgressClient> },
        );
        let term = FakeTerminal::new();
        term.line("a");
        let ctx = self.context(&term, wired_providers(maker), egress.clone(), var);
        (self.smoke(ctx).await, egress.clone())
    }

    /// Every file under the project's raw-stream folder.
    fn raw_files(&self) -> Vec<PathBuf> {
        files_under(&self.layout().raw_streams())
    }
}

fn smoke_id() -> ProjectId {
    ProjectId::parse(SMOKE_PROJECT_ID).expect("SMOKE_PROJECT_ID is a project id")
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

/// The id is a constant UUIDv7 text (plan, Boundaries).
#[test]
fn the_smoke_project_id_is_a_constant_uuid_v7() {
    assert!(
        ProjectId::parse(SMOKE_PROJECT_ID).is_some(),
        "{SMOKE_PROJECT_ID}"
    );
    assert_eq!(SMOKE_PROJECT_ID.len(), 36);
    assert_eq!(
        SMOKE_PROJECT_ID.as_bytes()[14],
        b'7',
        "version 7: {SMOKE_PROJECT_ID}"
    );
}

/// Matrix row "First run" and the first acceptance criterion: on the smoke
/// fixture and `FakeLlm`, with the owner approving at the gate, the run
/// succeeds with one `table_write` row and its history. The project is made
/// from the fixture with the fixed id, outside the repository; the
/// checklist and the Keychain entry text are printed; every request went to
/// 127.0.0.1.
#[tokio::test]
async fn a_first_run_makes_the_project_runs_and_prints_the_checklist() {
    let env = env();
    assert!(!env.project().exists());

    let (ran, llm, egress) = env.good(vars(&[])).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let root = env.project();
    let company = am_config::read_company(&root).unwrap();
    assert_eq!(
        company
            .project_id
            .map(|id| env.places.base.project(&id).dir().to_path_buf()),
        Some(env.layout().dir().to_path_buf()),
        "company.yaml carries the fixed id"
    );
    assert!(
        std::fs::read_to_string(am_testkit::fixture("projects/smoke-local/company.yaml"))
            .unwrap()
            .find("project_id")
            .is_none(),
        "the fixture itself carries no id"
    );
    let table_file = format!("tables/{}.yaml", table());
    for file in [
        "seats/noter.md",
        table_file.as_str(),
        "workflows/smoke.yaml",
    ] {
        assert!(root.join(file).is_file(), "copied: {file}");
    }
    let reader = env.reader();
    let runs = reader.runs().unwrap();
    assert_eq!(runs.len(), 1, "{runs:#?}");
    assert_eq!(runs[0].status, "succeeded", "{}", ran.all());
    let rows = reader.table_rows_of(&table()).unwrap();
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(
        reader
            .row_history_of(&table(), &rows[0].row_id)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        llm.calls(),
        2,
        "the step's two turns; the gate calls no model"
    );
    only_loopback(&egress);
    let said = ran.all();
    assert!(said.to_lowercase().contains("checklist"), "{said}");
    assert!(
        said.contains("agentic-manager")
            && said.contains(&format!("backup-key:{SMOKE_PROJECT_ID}"))
            && said.contains("security delete-generic-password")
            && said.contains("9.10"),
        "the Keychain entry and how to delete it, from story 9.10: {said}"
    );
}

/// Matrix row "Second run": the same id and runtime folder are reused (both
/// runs are in one journal), the project is never overwritten (a file the
/// owner left in it stays), and a second start while one waits at its gate
/// queues (story 3.8).
#[tokio::test]
async fn a_second_run_reuses_the_project_and_the_runtime_folder() {
    let env = env();
    let (first, ..) = env.good(vars(&[])).await;
    assert_eq!(first.code, 0, "{}", first.all());
    let marker = env.project().join("owner-note.txt");
    std::fs::write(&marker, "kept").unwrap();
    let seat = env.project().join("seats/noter.md");
    let edited = format!(
        "{}\nOwner's edit.\n",
        std::fs::read_to_string(&seat).unwrap()
    );
    std::fs::write(&seat, &edited).unwrap();

    // Story 4.21 (superseded expectation): the second run's writing step
    // reads the row the first run wrote through its declared table, so it
    // is tainted, and its Review asks the owner to type the item's id after
    // `a` (owner condition 2 of story 3.4). The owner types it here.
    let (second, ..) = env.good_typing_the_id(vars(&[])).await;

    assert_eq!(second.code, 0, "{}", second.all());
    let runs = env.reader().runs().unwrap();
    let steps = env.reader().steps(&runs[0].id).unwrap();
    assert!(
        steps.iter().any(|s| s.taint.is_tainted()),
        "the second run's step read the first run's row: {steps:#?}"
    );
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "kept");
    assert_eq!(
        std::fs::read_to_string(&seat).unwrap(),
        edited,
        "never overwritten"
    );
    let runs = env.reader().runs().unwrap();
    assert_eq!(runs.len(), 2, "one journal, two runs: {runs:#?}");
    let runtime: Vec<_> = std::fs::read_dir(env.places.base.dir())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(
        runtime
            .iter()
            .any(|n| n.to_string_lossy() == SMOKE_PROJECT_ID),
        "one runtime folder named by the id: {runtime:?}"
    );
}

#[tokio::test]
async fn a_second_start_while_one_waits_at_its_gate_queues() {
    let env = env();
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("writing").tool_call("table_write", &insert()),
        ScriptedTurn::text("wrote it"),
    ]));
    let served = llm.clone();
    let providers: am_app::cli::Providers =
        Arc::new(move |_m: &ModelRef| Ok(served.clone() as Arc<dyn LlmProvider>));
    // The owner types nothing at the gate: the first command ends with its
    // run waiting.
    let term = FakeTerminal::new();
    let ctx = env.context(
        &term,
        fixed(providers.clone()),
        ollama_up("ollama/tags.json"),
        vars(&[]),
    );
    let first = env.smoke(ctx).await;
    assert_eq!(first.code, 1, "{}", first.all());
    let held = env.reader().runs().unwrap().remove(0);
    // Test correction (manager, 2026-12-01): a run held at a gate is
    // `running`; the held step is the one that is `waiting_human`.
    assert_eq!(held.status, "running");
    assert!(
        env.reader()
            .steps(&held.id)
            .unwrap()
            .iter()
            .any(|s| s.status == "waiting_human"),
        "the held step waits for a person"
    );

    let term = FakeTerminal::new();
    let ctx = env.context(
        &term,
        fixed(providers),
        ollama_up("ollama/tags.json"),
        vars(&[]),
    );
    let second = env.smoke(ctx).await;

    assert!(second.all().contains("queued behind"), "{}", second.all());
    assert_eq!(env.reader().runs().unwrap().len(), 2);
}

/// Matrix row "No server": neither port answers. Exit 1, words naming
/// Ollama and LM Studio and a tool-capable model; nothing was sent beyond
/// 127.0.0.1; no model was called; the project was not made.
#[tokio::test]
async fn no_server_exits_one_naming_what_to_start() {
    let env = env();
    let egress = FakeEgress::new();
    let llm = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("never")]));
    let served = llm.clone();
    let providers: am_app::cli::Providers =
        Arc::new(move |_m: &ModelRef| Ok(served.clone() as Arc<dyn LlmProvider>));
    let term = FakeTerminal::new();
    let ctx = env.context(&term, fixed(providers), egress.clone(), vars(&[]));

    let ran = env.smoke(ctx).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let said = ran.all();
    assert!(
        said.contains("Ollama") && said.contains("LM Studio") && said.contains("tool"),
        "{said}"
    );
    only_loopback(&egress);
    assert_eq!(llm.calls(), 0);
    assert!(!env.project().exists(), "the project was not made");
}

/// Matrix row "No tool-capable model": the server is up with one model that
/// has no tools. Exit 1 naming the model seen and what to load; the project
/// was not made.
#[tokio::test]
async fn a_server_with_no_tool_capable_model_is_refused_naming_the_models() {
    let env = env();
    let egress = FakeEgress::new();
    egress.respond(
        "/api/tags",
        am_testkit::FakeResponse::json(
            200,
            r#"{"models":[{"name":"plain-model:1b","model":"plain-model:1b","capabilities":["completion"]}]}"#,
        ),
    );
    egress.replay("/api/ps", "ollama/ps_empty.json");
    let llm = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("never")]));
    let served = llm.clone();
    let providers: am_app::cli::Providers =
        Arc::new(move |_m: &ModelRef| Ok(served.clone() as Arc<dyn LlmProvider>));
    let term = FakeTerminal::new();
    let ctx = env.context(&term, fixed(providers), egress.clone(), vars(&[]));

    let ran = env.smoke(ctx).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let said = ran.all();
    assert!(
        said.contains("plain-model:1b"),
        "names the model seen: {said}"
    );
    assert!(said.contains("tool"), "says what to load: {said}");
    assert_eq!(llm.calls(), 0);
    only_loopback(&egress);
    assert!(!env.project().exists());
}

/// Matrix row "Not a terminal": refused by the existing owner gate before
/// anything is made (exit 2): no request, no project.
#[tokio::test]
async fn a_piped_terminal_is_refused_before_anything_is_made() {
    let env = env();
    let egress = ollama_up("ollama/tags.json");
    let providers: am_app::cli::Providers =
        Arc::new(move |_m: &ModelRef| Err("never asked".to_string()));
    let term = FakeTerminal::piped();
    let ctx = env.context(&term, fixed(providers), egress.clone(), vars(&[]));

    let ran = env.smoke(ctx).await;

    assert_eq!(ran.code, 2, "{}", ran.all());
    assert!(ran.all().contains("terminal"), "{}", ran.all());
    assert!(
        egress.requests().is_empty(),
        "nothing was asked of a server"
    );
    assert!(!env.smoke_dir().exists(), "nothing was made");
    assert_eq!(term.reads(), 0);
}

/// Matrix row "`CI` set": a non-empty `CI` refuses in words ("never run in
/// CI"), exit 2, before anything is made. An empty `CI` is not set.
#[tokio::test]
async fn ci_set_refuses_and_empty_ci_does_not() {
    let env = env();
    let egress = ollama_up("ollama/tags.json");
    let providers: am_app::cli::Providers =
        Arc::new(move |_m: &ModelRef| Err("never asked".to_string()));
    let term = FakeTerminal::new();
    let ctx = env.context(
        &term,
        fixed(providers),
        egress.clone(),
        vars(&[("CI", "true")]),
    );

    let ran = env.smoke(ctx).await;

    assert_eq!(ran.code, 2, "{}", ran.all());
    assert!(ran.all().contains("never run in CI"), "{}", ran.all());
    assert!(egress.requests().is_empty());
    assert!(!env.smoke_dir().exists());

    let (ran, ..) = env.good(vars(&[("CI", "")])).await;
    assert_eq!(ran.code, 0, "an empty CI is not set: {}", ran.all());
}

// ------------------------------------------------------- raw stream rows

/// The odd capture: a stray `</think>` in `content` (2026-12-01).
const LEAK: &str = "ollama/chat_thinking_tag_leak.sse";
/// A thinking reply with no stray tag, repeat or empty answer.
const CLEAN: &str = "ollama/chat_thinking.sse";

/// Matrix row "Raw option off": the option is unset, set to `0` or empty,
/// and the reply is odd: nothing saved.
#[tokio::test]
async fn with_the_raw_option_off_nothing_is_saved() {
    for var in [
        vars(&[]),
        vars(&[(RAW_OPTION, "0")]),
        vars(&[(RAW_OPTION, "")]),
    ] {
        let env = env();
        let (ran, _) = env.wired(LEAK, var).await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        assert!(env.raw_files().is_empty(), "{:?}", env.raw_files());
    }
}

/// Matrix row "Raw option on, odd local reply": one file under the run's
/// runtime folder (`RuntimeLayout::raw_streams()`), its path printed, mode
/// 0600 in a 0700 folder, the first line a JSON header with `untrusted:
/// true`, the `.untrusted` suffix, response bytes only (no credential header
/// canary, none of the request's words).
#[tokio::test]
async fn with_the_raw_option_on_an_odd_reply_is_saved_as_one_untrusted_file() {
    let env = env();

    let (ran, egress) = env.wired(LEAK, vars(&[(RAW_OPTION, "1")])).await;

    assert_eq!(ran.code, 0, "the run is unaffected: {}", ran.all());
    let files = env.raw_files();
    assert_eq!(files.len(), 1, "{files:?}");
    let file = &files[0];
    assert!(file.starts_with(env.layout().raw_streams()));
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.ends_with(".raw.untrusted"), "{name}");
    let run_id = env.reader().runs().unwrap().remove(0).id;
    assert!(name.starts_with(&run_id), "<run>-<step>-<n>: {name}");
    assert!(
        ran.out.contains(&file.to_string_lossy().into_owned()),
        "the path is printed: {}",
        ran.all()
    );
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(file), 0o600);
    assert_eq!(mode(&env.layout().raw_streams()), 0o700);
    let text = String::from_utf8(std::fs::read(file).unwrap()).unwrap();
    let header = text.lines().next().unwrap().replace(' ', "");
    assert!(
        header.starts_with('{') && header.ends_with('}') && header.contains("\"untrusted\":true"),
        "first line is a JSON header marking it untrusted: {header}"
    );
    assert!(text.contains("\"done_reason\""), "the response bytes");
    assert!(text.contains("</think>"));
    assert!(!text.contains(HEADER_CANARY), "no credential");
    assert!(!text.contains("Write exactly one row"), "no request words");
    assert!(
        egress
            .requests()
            .iter()
            .any(|r| r.headers.iter().any(|(_, v)| v.contains(HEADER_CANARY))),
        "setup: the canary was on the request"
    );
}

/// A reply that is not odd saves nothing, with the option on.
#[tokio::test]
async fn with_the_raw_option_on_a_clean_reply_saves_nothing() {
    let env = env();

    let (ran, _) = env.wired(CLEAN, vars(&[(RAW_OPTION, "1")])).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(env.raw_files().is_empty(), "{:?}", env.raw_files());
}

/// The empty-answer kind of odd reply (no content, no tool call).
#[tokio::test]
async fn with_the_raw_option_on_an_empty_answer_is_saved() {
    let env = env();
    let egress = ollama_up("ollama/tags.json");
    egress.respond(
        OLLAMA_CHAT,
        am_testkit::native_response(&am_testkit::ollama_native_from_sse(
            b"data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        )),
    );

    let (ran, _) = env.wired_on(&egress, vars(&[(RAW_OPTION, "1")])).await;

    // The step may fail in 2.6's words; the file is saved either way.
    let _ = ran;
    assert_eq!(env.raw_files().len(), 1, "{:?}", env.raw_files());
}

// ---------------------------------------------- the run's own wiring rows

/// What `RawStreamSink::odd` was called with.
#[derive(Default)]
#[allow(clippy::type_complexity)]
struct Recorder(Mutex<Vec<(String, String, String, Vec<u8>)>>);

impl RawStreamSink for Recorder {
    fn odd(&self, account: &str, run_id: &str, step_id: &str, bytes: &[u8]) {
        self.0.lock().unwrap().push((
            account.to_string(),
            run_id.to_string(),
            step_id.to_string(),
            bytes.to_vec(),
        ));
    }
}

impl Recorder {
    fn calls(&self) -> Vec<(String, String, String, Vec<u8>)> {
        self.0.lock().unwrap().clone()
    }
}

/// A stream copy of `fixtures/projects/thinking-local`, given `project_id`
/// when it is `Some`.
fn thinking_project(env: &Env, id: Option<&str>) -> PathBuf {
    let root = env.dir.path().join("projects").join("thinking");
    am_testkit::copy_tree(&am_testkit::fixture("projects/thinking-local"), &root);
    if let Some(id) = id {
        let file = root.join("company.yaml");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, format!("{text}project_id: {id}\n")).unwrap();
    }
    root.canonicalize().unwrap()
}

/// `agentic run hello` on `root` over the binary's factory on a FakeEgress
/// replaying `stream` at `chat_url_part`, with `sink` as the context's
/// raw-stream sink. Returns the exit code.
async fn run_hello(env: &Env, root: &Path, chat_url_part: &str, sink: &Arc<Recorder>) -> i32 {
    let egress = FakeEgress::new();
    if chat_url_part == OLLAMA_CHAT {
        egress.replay_as_native(chat_url_part, LEAK);
    } else {
        egress.replay(chat_url_part, LEAK);
    }
    // Story 3.10 (manager-approved, fixture only): the window read goes to
    // a recorded Ollama with the seat's model loaded.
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
        raw_stream: Some(sink.clone() as Arc<dyn RawStreamSink>),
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
    code
}

/// The sink the context holds reaches a reserved local Account's call when
/// the project's id is `SMOKE_PROJECT_ID`, with that Account's id and the
/// stream's bytes.
#[tokio::test]
async fn the_run_context_sink_reaches_a_reserved_account_in_the_smoke_project() {
    let env = env();
    let root = thinking_project(&env, Some(SMOKE_PROJECT_ID));
    let sink = Arc::new(Recorder::default());

    run_hello(&env, &root, OLLAMA_CHAT, &sink).await;

    let calls = sink.calls();
    assert_eq!(calls.len(), 1, "{} calls", calls.len());
    assert_eq!(calls[0].0, "local-ollama");
    assert!(String::from_utf8_lossy(&calls[0].3).contains("</think>"));
}

/// Matrix row "other project": the project's id differs, the sink is never
/// called.
#[tokio::test]
async fn another_project_never_reaches_the_sink() {
    let env = env();
    let root = thinking_project(&env, None);
    let sink = Arc::new(Recorder::default());

    run_hello(&env, &root, OLLAMA_CHAT, &sink).await;

    assert!(sink.calls().is_empty(), "{:?}", sink.calls().len());
}

/// Matrix row "keyed Account": a non-reserved Account (a keyless loopback
/// one, the only other Account `agentic run` calls) never reaches the sink,
/// even in the smoke project.
#[tokio::test]
async fn a_non_reserved_account_never_reaches_the_sink() {
    let env = env();
    let secrets: Arc<dyn SecretStore> = FakeSecretStore::new();
    let term = FakeTerminal::new();
    term.line("llama");
    let factory = Arc::new(
        move |_d: Arc<dyn EgressDirectory>, _a: Arc<dyn AuditSink>| {
            FakeEgress::new() as Arc<dyn EgressClient>
        },
    );
    let ctx = AccountsContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term),
        secrets,
        egress: factory,
    };
    let argv: Vec<String> = [
        "add",
        "llama",
        "--provider",
        "openai-compatible",
        "--base-url",
        "http://127.0.0.1:8080/v1",
        "--no-key",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = accounts(&argv, ctx, &mut out, &mut err).await;
    assert_eq!(code, 0, "setup: {}", String::from_utf8_lossy(&err));
    let root = thinking_project(&env, Some(SMOKE_PROJECT_ID));
    std::fs::write(
        root.join("seats/alpha.md"),
        "---\nschema_version: 2\nname: Alpha\nrole: Writer\nteam: core\ndescription: On a keyless Account.\nmodel:\n  account: llama\n  model: qwen3.5:4b\n---\nAnswer briefly.\n",
    )
    .unwrap();
    let sink = Arc::new(Recorder::default());

    run_hello(
        &env,
        &root,
        "http://127.0.0.1:8080/v1/chat/completions",
        &sink,
    )
    .await;

    assert!(sink.calls().is_empty());
}

// ------------------------------------------------- the file writer's rows

/// `FileRawStream::odd` writes `<run>-<step>-<n>.raw.untrusted` in a 0700
/// folder, 0600, a JSON header line marking it untrusted, then the bytes
/// exactly; a second call for the same run and step is a new file, never an
/// overwrite.
#[test]
fn the_file_writer_makes_a_private_untrusted_file_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let layout = RuntimeLayout::at(dir.path().join("runtime"));
    let sink = am_app::raw_stream::FileRawStream::new(layout.clone());

    sink.odd("local-ollama", "run-1", "note", b"data: first\n\n");
    sink.odd("local-ollama", "run-1", "note", b"data: second\n\n");

    let mut files = files_under(&layout.raw_streams());
    files.sort();
    assert_eq!(files.len(), 2, "{files:?}");
    for file in &files {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("run-1-note-") && name.ends_with(".raw.untrusted"),
            "{name}"
        );
        assert_eq!(
            std::fs::metadata(file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert_eq!(
        std::fs::metadata(layout.raw_streams())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let texts: Vec<String> = files
        .iter()
        .map(|f| String::from_utf8(std::fs::read(f).unwrap()).unwrap())
        .collect();
    for text in &texts {
        let (header, rest) = text.split_once('\n').unwrap();
        assert!(
            header.replace(' ', "").contains("\"untrusted\":true"),
            "{header}"
        );
        assert!(
            rest == "data: first\n\n" || rest == "data: second\n\n",
            "{rest:?}"
        );
    }
    assert_ne!(texts[0], texts[1]);
}

/// A write failure is a warning, never a panic or an error to the run: the
/// folder cannot be made because a file is in its way.
#[test]
fn a_write_failure_is_survived() {
    let dir = tempfile::tempdir().unwrap();
    let layout = RuntimeLayout::at(dir.path().join("runtime"));
    std::fs::create_dir_all(layout.dir()).unwrap();
    std::fs::write(layout.raw_streams(), "in the way").unwrap();
    let sink = am_app::raw_stream::FileRawStream::new(layout.clone());

    sink.odd("local-ollama", "run-1", "note", b"data: x\n\n");

    assert_eq!(
        std::fs::read_to_string(layout.raw_streams()).unwrap(),
        "in the way"
    );
}

/// The shipped binary dispatches `smoke-local`: with stdin a pipe it is
/// refused by the owner gate before anything is made (exit 2, words naming
/// the terminal), HOME in a temporary folder. It is a subcommand, not a
/// flag of `run`.
#[test]
fn the_binary_dispatches_smoke_local_and_refuses_a_pipe() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_agentic"))
        .arg("smoke-local")
        .env("HOME", &home)
        .env("XDG_DATA_HOME", dir.path().join("xdg"))
        .env_remove("CI")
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
        !said.contains("usage: agentic\n"),
        "dispatched, not unknown: {said}"
    );
    assert!(
        !home
            .join("Library/Application Support/agentic-manager-smoke")
            .exists()
            && !dir.path().join("xdg/agentic-manager-smoke").exists(),
        "nothing was made"
    );
}

// ------------------------------------------------ review round 1 (2026-12-01)

/// Review 1: a server whose tool-capable model is not the fixture's own
/// default is refused, naming the models seen; nothing is made.
#[tokio::test]
async fn a_server_without_the_fixtures_default_model_is_refused() {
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
    let providers: am_app::cli::Providers =
        Arc::new(move |_m: &ModelRef| Err("never asked".to_string()));
    let term = FakeTerminal::new();
    let ctx = env.context(&term, fixed(providers), egress.clone(), vars(&[]));

    let ran = env.smoke(ctx).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let said = ran.all();
    assert!(
        said.contains("other-model:7b"),
        "names the models seen: {said}"
    );
    assert!(
        said.contains("qwen3.5:4b"),
        "names the fixture's model: {said}"
    );
    assert!(!env.project().exists());
}

/// Review 2: a start that queued behind a held run never reached the gate:
/// non-zero, and no success checklist.
#[tokio::test]
async fn a_queued_start_is_not_a_success_and_prints_no_checklist() {
    let env = env();
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("writing").tool_call("table_write", &insert()),
        ScriptedTurn::text("wrote it"),
    ]));
    let served = llm.clone();
    let providers: am_app::cli::Providers =
        Arc::new(move |_m: &ModelRef| Ok(served.clone() as Arc<dyn LlmProvider>));
    let term = FakeTerminal::new();
    let ctx = env.context(
        &term,
        fixed(providers.clone()),
        ollama_up("ollama/tags.json"),
        vars(&[]),
    );
    let first = env.smoke(ctx).await;
    assert_eq!(first.code, 1, "{}", first.all());
    assert!(
        !first.all().to_lowercase().contains("checklist"),
        "{}",
        first.all()
    );

    let term = FakeTerminal::new();
    term.line("a");
    let ctx = env.context(
        &term,
        fixed(providers),
        ollama_up("ollama/tags.json"),
        vars(&[]),
    );
    let second = env.smoke(ctx).await;

    assert!(second.all().contains("queued behind"), "{}", second.all());
    assert_ne!(second.code, 0, "{}", second.all());
    assert!(
        !second.all().to_lowercase().contains("checklist"),
        "{}",
        second.all()
    );
    assert_eq!(
        term.reads(),
        0,
        "no gate was asked for a run that never reached one"
    );
}

/// Story 12.43 (DR-622): the commands a smoke run that did not finish names
/// take its folder as one plain argument; a folder with a control character
/// gets no command.
#[tokio::test]
async fn the_commands_of_an_unfinished_smoke_run_paste_as_they_are() {
    use pasted::{CONTROL_NAMES, ODD, assert_suggests};
    for name in [ODD].into_iter().chain(CONTROL_NAMES) {
        let env = env_in(name);
        let turns = || {
            let llm = Arc::new(FakeLlm::new(vec![
                ScriptedTurn::text("writing").tool_call("table_write", &insert()),
                ScriptedTurn::text("wrote it"),
            ]));
            let providers: am_app::cli::Providers =
                Arc::new(move |_m: &ModelRef| Ok(llm.clone() as Arc<dyn LlmProvider>));
            env.context(
                &FakeTerminal::new(),
                fixed(providers),
                ollama_up("ollama/tags.json"),
                vars(&[]),
            )
        };
        let root = env.project();
        let status = ["agentic", "status", "--project"];
        // The first run waits at its gate; the second queues behind it.
        let first = env.smoke(turns()).await;
        let (_, end) = first.err.split_once("smoke-local: not finished").unwrap();
        assert_suggests(end, &status, &root, &[]);
        let second = env.smoke(turns()).await;
        let (_, end) = second.err.split_once("did not reach its gate").unwrap();
        assert_suggests(end, &["agentic", "gate", "--project"], &root, &[]);
        assert_suggests(end, &status, &root, &[]);
    }
}

/// Review 3: a smoke project whose company.yaml lacks the fixed id is
/// refused in words naming the folder to delete.
#[tokio::test]
async fn a_smoke_project_without_the_fixed_id_is_refused() {
    let env = env();
    am_testkit::copy_tree(&am_testkit::fixture("projects/smoke-local"), &env.project());
    let providers: am_app::cli::Providers =
        Arc::new(move |_m: &ModelRef| Err("never asked".to_string()));
    let term = FakeTerminal::new();
    let ctx = env.context(
        &term,
        fixed(providers),
        ollama_up("ollama/tags.json"),
        vars(&[]),
    );

    let ran = env.smoke(ctx).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let said = ran.all();
    assert!(
        said.contains("delete") && said.contains(&env.project().to_string_lossy().into_owned()),
        "{said}"
    );
    assert!(env.reader_opt().is_none(), "nothing was run");
}

/// Review 4: a queued run that `agentic gate` starts when the held run ends
/// reaches the raw-stream sink the context holds.
#[tokio::test]
async fn the_gate_continuation_and_the_queued_start_it_makes_reach_the_sink() {
    let env = env();
    let root = env.dir.path().join("projects").join("smoke");
    am_config::create_project_from_template(
        &am_testkit::fixture("projects/smoke-local"),
        &root,
        SMOKE_PROJECT_ID,
    )
    .unwrap();
    let root = root.canonicalize().unwrap();
    let argv = |words: &[&str]| -> Vec<String> {
        words
            .iter()
            .map(|w| w.to_string())
            .chain(["--project".to_string(), root.to_string_lossy().into_owned()])
            .collect()
    };
    // Two starts on a fake model: the first waits at its gate, the second queues.
    for _ in 0..2 {
        let llm = Arc::new(FakeLlm::new(vec![
            ScriptedTurn::text("writing").tool_call("table_write", &insert()),
            ScriptedTurn::text("wrote it"),
        ]));
        let providers: am_app::cli::Providers =
            Arc::new(move |_m: &ModelRef| Ok(llm.clone() as Arc<dyn LlmProvider>));
        let ctx = RunContext {
            places: env.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: fixed(providers),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: am_engine::limits::ExecLimits::new(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv(&["smoke"]), ctx, &mut out, &mut err).await;
        assert_eq!(
            code,
            0,
            "{}{}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&err)
        );
    }
    // The owner approves the first at the gate; the queued one then starts on
    // the binary's factory, whose chat endpoint leaks a thinking tag.
    let egress = FakeEgress::new();
    egress.replay_as_native(OLLAMA_CHAT, LEAK);
    // Story 3.10 (manager-approved, fixture only): the window read goes to
    // a recorded Ollama with the seat's model loaded.
    let egress = am_testkit::Discovering::loaded(egress);
    let maker = Arc::new(
        move |_d: Arc<dyn EgressDirectory>, _s: Arc<dyn SecretStore>, _a: Arc<dyn AuditSink>| {
            egress.clone() as Arc<dyn EgressClient>
        },
    );
    let term = FakeTerminal::new();
    term.line("a");
    let sink = Arc::new(Recorder::default());
    let ctx = GateContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term),
        providers: wired_providers(maker),
        clock: am_testkit::FakeClock::at(CLOCK),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: Some(sink.clone() as Arc<dyn RawStreamSink>),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let _ = gate(&argv(&[]), ctx, &mut out, &mut err).await;

    assert_eq!(
        sink.calls().len(),
        1,
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
}
