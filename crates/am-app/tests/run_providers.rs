//! Story 2.6 (R3; AD-9, AD-12, AD-15 *Key use*, AD-16, AD-19; owner Q1,
//! Q2, Q4, Q6; DR-092, DR-107, DR-185): the `agentic` binary's own provider
//! factory, `am_app::cli::wired_providers`, in `agentic run` and `agentic
//! gate`. Rows 17-29 of the plan's I/O & Edge-Case Matrix, on stream copies
//! of `fixtures/projects/thinking-local`: seat `alpha` on `local-ollama ›
//! qwen3.5:4b` with the fallbacks `local-lmstudio › gpt-oss-20b` and
//! `anthropic › claude-haiku-5-5`, seat `beta` on `anthropic ›
//! claude-haiku-5-5`, seat `gamma` with no model and the company default
//! `local-ollama › qwen3.5:4b`.
//!
//! The commands run in process through `am_app::cli::{run, gate,
//! accounts}` on am-testkit's fakes. The factory gets a test `RunEgress`
//! maker: it returns am-testkit's `FakeEgress` replaying the owner's
//! recorded Ollama stream, or a real `am_net::NetEgress` on am-e2e's
//! scripted resolver and transport (row 22), so no test opens a socket to
//! 127.0.0.1:1234 or :11434, or anywhere. Every `SecretStore` the factory
//! hands the maker is wrapped in a store that records each call: a run
//! reads no key (Q2), and the store it is handed refuses in the words of
//! `NoKeyInRuns`. Canary values only; no network, no real model, no
//! Keychain.
//!
//! What these tests pin (plan, "API the tests fix"):
//!
//! ```text
//! am_app::cli::RunEgress = Arc<dyn Fn(Arc<dyn EgressDirectory>,
//!     Arc<dyn SecretStore>, Arc<dyn AuditSink>) -> Arc<dyn EgressClient>>
//! am_app::cli::wired_providers(egress: RunEgress) -> ProvidersFactory
//! RunContext.providers / GateContext.providers: ProvidersFactory
//! RunRow.accounts_sha256: Option<String>
//! Reader::run_destinations(run_id) -> Vec<RunDestination>
//! ```
//!
//! Written before the factory exists (tester, 2026-11-30).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[path = "support/account_desk.rs"]
mod account_desk;
#[path = "support/first_load.rs"]
mod first_load;
use account_desk::accounts;
use am_app::cli::{AccountsContext, GateContext, RunContext, RunEgress, gate};
use am_app::runtime::Places;
use am_domain::net::EgressDirectory;
use am_domain::{
    AuditSink, BoxFuture, Caller, EgressClient, EgressError, HttpMethod, HttpRequest, HttpResponse,
    RuntimeLayout, SecretError, SecretStore, SecretString,
};
use am_store::{Reader, RunRow};
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
use first_load::run;
use sha2::{Digest, Sha256};

/// am-e2e's RULE-9 fakes: a scripted resolver and a scripted per-hop
/// transport for a real `am_net::NetEgress` (no network).
#[path = "../../am-e2e/tests/trust/support/egress.rs"]
mod net_rig;

/// Story 4.20 (AD-31): `local-ollama` runs through Ollama's native chat API.
const OLLAMA_CHAT: &str = "http://127.0.0.1:11434/api/chat";
const LMSTUDIO_CHAT: &str = "http://127.0.0.1:1234/v1/chat/completions";
const KEYLESS: &str = "llama";
const KEYLESS_URL: &str = "http://127.0.0.1:8080/v1";
const KEYLESS_CHAT: &str = "http://127.0.0.1:8080/v1/chat/completions";
const MOVED_URL: &str = "http://127.0.0.1:8081/v1";
const MOVED_CHAT: &str = "http://127.0.0.1:8081/v1/chat/completions";
/// The answer of `ollama/chat_native_plain.ndjson` (the manager's live
/// capture, story 4.20).
const ANSWER: &str = "OK";
/// Keys typed at the keyed adds (canaries; FakeSecretStore only).
const ANTHROPIC_CANARY: &str = "sk-ant-run-providers-canary-41c7";
const OPENAI_CANARY: &str = "sk-run-providers-openai-canary-55aa";
const ROUTER_CANARY: &str = "sk-run-providers-router-canary-7e02";
const LAB_CANARY: &str = "sk-run-providers-lab-canary-3d9b";
const YES: &str = "yes";
const CLOCK: &str = "2026-11-30T09:00:00Z";
/// What every refusal of `agentic run` ends with.
const NOT_STARTED: &str = "No run was started";
/// The words of the store a run is handed (Q2(a)).
const NO_KEY_IN_RUNS: &str = "a run reads no key before epic 4 story 18";

/// Row 19's words (Q2), exactly, as story 4.18b words them, before `. No
/// run was started`: the step, the Account, the model and the destination
/// (provider, scheme, host, port and the base URL's path; review round 1 of
/// PR 217).
fn cloud_refusal(step: &str, account: &str, model: &str, destination: &str) -> String {
    format!(
        "step `{step}` runs on the Account `{account}` (model {model}), whose calls go to {destination}; a person has not approved that destination for this project, so no key was read and nothing was sent. Review it in the app (Reload), which records where this project's Accounts send their calls"
    )
}

/// Story 3.8: a registry whose backoffs take no time (the waits are
/// `retries.rs`'s; these rows count requests).
struct NoWait;

impl am_engine::limits::Jitter for NoWait {
    fn below(&self, _ceiling: std::time::Duration) -> std::time::Duration {
        std::time::Duration::ZERO
    }
}

fn no_waits() -> Arc<am_engine::limits::ExecLimits> {
    am_engine::limits::ExecLimits::with_jitter(Arc::new(NoWait))
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

// ------------------------------------------------------------------- env

/// A temporary HOME with its places and this Mac's (fake) Keychain, which
/// only `agentic accounts` ever sees.
struct Env {
    dir: tempfile::TempDir,
    places: Places,
    keychain: Arc<FakeSecretStore>,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env {
        dir,
        places,
        keychain: FakeSecretStore::new(),
    }
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A seat file of the fixture's shape on `account › model`, with no
/// fallback.
fn seat_on(name: &str, account: &str, model: &str) -> String {
    format!(
        "---\nschema_version: 2\nname: {name}\nrole: Writer\nteam: core\nmodel:\n  account: {account}\n  model: {model}\n---\nAnswer in as few words as the question needs.\n"
    )
}

/// What one command printed.
#[derive(Debug, Clone)]
struct Ran {
    code: i32,
    out: String,
    err: String,
    shown: String,
}

impl Ran {
    fn all(&self) -> String {
        format!("{}\n{}\n{}", self.out, self.err, self.shown)
    }

    /// The id and status of the `run <id> <status>` line on stdout.
    fn run_line(&self) -> (String, String) {
        let line = self
            .out
            .lines()
            .find(|l| l.starts_with("run "))
            .unwrap_or_else(|| panic!("no `run <id> <status>` line: {}", self.all()));
        let words: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(words.len(), 3, "`run <id> <status>`: {line}");
        (words[1].to_string(), words[2].to_string())
    }

    fn no_run_line(&self) {
        assert!(
            !self.out.lines().any(|l| l.starts_with("run ")),
            "no run line: {}",
            self.all()
        );
    }
}

/// `agentic accounts <args>` as the owner runs it, `typed` ready at the
/// terminal's prompts, on this Mac's fake Keychain. Its egress client is a
/// FakeEgress with no route: no account command here sends anything.
async fn accounts_cmd(
    places: &Places,
    keychain: &Arc<FakeSecretStore>,
    args: &[&str],
    typed: &[&str],
) -> Ran {
    let term = FakeTerminal::new();
    for line in typed {
        term.line(line);
    }
    let factory: am_app::accounts::EgressFactory = Arc::new(
        |_directory: Arc<dyn EgressDirectory>, _audit: Arc<dyn AuditSink>| {
            FakeEgress::new() as Arc<dyn EgressClient>
        },
    );
    let ctx = AccountsContext {
        places: places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term.clone()),
        secrets: keychain.clone(),
        egress: factory,
    };
    let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = accounts(&argv, ctx, &mut out, &mut err).await;
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
        shown: term.shown(),
    }
}

/// `agentic accounts change <id> --base-url <url>` of a keyless Account,
/// confirmed with the typed id and `yes`.
async fn move_keyless(places: &Places, keychain: &Arc<FakeSecretStore>, id: &str, url: &str) {
    let ran = accounts_cmd(
        places,
        keychain,
        &["change", id, "--base-url", url],
        &[id, YES],
    )
    .await;
    assert_eq!(ran.code, 0, "setup: keyless change of {id}: {}", ran.all());
}

impl Env {
    /// A stream copy of `fixtures/projects/thinking-local` in the folder
    /// `name`, never opened on this Mac.
    fn project(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        am_testkit::copy_tree(&am_testkit::fixture("projects/thinking-local"), &root);
        root.canonicalize().unwrap()
    }

    async fn accounts(&self, args: &[&str], typed: &[&str]) -> Ran {
        accounts_cmd(&self.places, &self.keychain, args, typed).await
    }

    /// `agentic accounts add <id> --provider openai-compatible --base-url
    /// <url> --no-key`: only the id is typed.
    async fn add_keyless(&self, id: &str, url: &str) {
        let ran = self
            .accounts(
                &[
                    "add",
                    id,
                    "--provider",
                    "openai-compatible",
                    "--base-url",
                    url,
                    "--no-key",
                ],
                &[id],
            )
            .await;
        assert_eq!(ran.code, 0, "setup: keyless add of {id}: {}", ran.all());
    }

    /// A keyed `agentic accounts add` (the typed id, then the key).
    async fn add_keyed(&self, id: &str, provider: &str, extra: &[&str], key: &str) {
        let mut args = vec!["add", id, "--provider", provider];
        args.extend_from_slice(extra);
        let ran = self.accounts(&args, &[id, key]).await;
        assert_eq!(ran.code, 0, "setup: keyed add of {id}: {}", ran.all());
    }

    /// `anthropic` on this Mac, named `Anthropic` (the display name of
    /// row 24's note).
    async fn add_anthropic(&self) {
        self.add_keyed(
            "anthropic",
            "anthropic",
            &["--name", "Anthropic"],
            ANTHROPIC_CANARY,
        )
        .await;
    }

    async fn move_keyless(&self, id: &str, url: &str) {
        move_keyless(&self.places, &self.keychain, id, url).await;
    }

    /// The sha256 of this Mac's Accounts file as it is now.
    fn accounts_sha256(&self) -> String {
        sha256_hex(&std::fs::read(self.places.user.accounts_file()).unwrap())
    }

    fn layout(&self, root: &Path) -> Option<RuntimeLayout> {
        let id = am_config::read_company(root).ok()?.project_id?;
        Some(self.places.base.project(&id))
    }

    fn reader(&self, root: &Path) -> Reader {
        Reader::open(&self.layout(root).expect("opened").state_db()).unwrap()
    }

    /// Every run row, newest first; none before the store exists.
    fn runs(&self, root: &Path) -> Vec<RunRow> {
        match self.layout(root).map(|l| l.state_db()) {
            Some(db) if db.is_file() => Reader::open(&db).unwrap().runs().unwrap(),
            _ => Vec::new(),
        }
    }

    /// The project store's audit export, one line per entry.
    fn audit(&self, root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        self.reader(root).export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// `agentic run <workflow> --project <root>` on an interactive
    /// terminal, with the binary's factory over `egress`.
    async fn run(&self, root: &Path, workflow: &str, egress: RunEgress) -> Ran {
        let ctx = RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: am_app::cli::wired_providers(egress),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: no_waits(),
            raw_stream: None,
        };
        let argv = vec![
            workflow.to_string(),
            "--project".to_string(),
            root.to_string_lossy().into_owned(),
        ];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
            shown: String::new(),
        }
    }

    /// `agentic gate --project <root>` on `term`, with the binary's factory
    /// over `egress`.
    async fn gate(&self, root: &Path, term: &FakeTerminal, egress: RunEgress) -> Ran {
        let ctx = GateContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            providers: am_app::cli::wired_providers(egress),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: no_waits(),
            raw_stream: None,
        };
        let argv = vec!["--project".to_string(), root.to_string_lossy().into_owned()];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = gate(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
            shown: term.shown(),
        }
    }
}

// ------------------------------------------------------------------ wire

/// A store wrapper that records every call (`exists:<id>`, `get:<id>`,
/// `set:<id>`, `delete:<id>`) and passes it to the store the factory
/// handed the maker.
struct Recording {
    inner: Arc<dyn SecretStore>,
    calls: Mutex<Vec<String>>,
}

impl SecretStore for Recording {
    fn exists(&self, account: &str) -> Result<bool, SecretError> {
        self.calls.lock().unwrap().push(format!("exists:{account}"));
        self.inner.exists(account)
    }
    fn get(&self, account: &str) -> Result<Option<SecretString>, SecretError> {
        self.calls.lock().unwrap().push(format!("get:{account}"));
        self.inner.get(account)
    }
    fn set(&self, account: &str, secret: SecretString) -> Result<(), SecretError> {
        self.calls.lock().unwrap().push(format!("set:{account}"));
        self.inner.set(account, secret)
    }
    fn delete(&self, account: &str) -> Result<(), SecretError> {
        self.calls.lock().unwrap().push(format!("delete:{account}"));
        self.inner.delete(account)
    }
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        self.calls.lock().unwrap().push("list_names".into());
        self.inner.list_names()
    }
}

/// What the factory handed the maker: each store (wrapped) and each audit
/// sink, in order.
#[derive(Default)]
struct Handed {
    stores: Mutex<Vec<Arc<Recording>>>,
}

impl Handed {
    fn take(&self, secrets: Arc<dyn SecretStore>) -> Arc<Recording> {
        let recording = Arc::new(Recording {
            inner: secrets,
            calls: Mutex::new(Vec::new()),
        });
        self.stores.lock().unwrap().push(recording.clone());
        recording
    }

    /// Every call any handed store saw.
    fn calls(&self) -> Vec<String> {
        self.stores
            .lock()
            .unwrap()
            .iter()
            .flat_map(|s| s.calls.lock().unwrap().clone())
            .collect()
    }

    /// Q2(a): every store a run is handed refuses every call in the words
    /// of `NoKeyInRuns` (asked here, on the inner store, after the run).
    fn assert_refusing(&self) {
        let stores = self.stores.lock().unwrap();
        assert!(!stores.is_empty(), "the factory built an egress client");
        for store in stores.iter() {
            let words = match store.inner.get("local-ollama") {
                Err(e) => e.to_string(),
                Ok(_) => panic!("the store a run is handed answers no read"),
            };
            assert!(words.contains(NO_KEY_IN_RUNS), "{words}");
            for result in [
                store.inner.exists("anthropic").map(|_| ()),
                store
                    .inner
                    .set("anthropic", SecretString::new(ANTHROPIC_CANARY.into())),
                store.inner.delete("anthropic"),
            ] {
                let e = result.expect_err("every call refuses");
                assert!(e.to_string().contains(NO_KEY_IN_RUNS), "{e}");
            }
        }
    }
}

/// A `RunEgress` maker that hands back `client`, keeping what it was
/// handed. Story 3.10 (manager-approved, fixture only): the window read
/// goes to recorded local servers with the seats' models loaded
/// (`am_testkit::Discovering::loaded`); `client` sees the model calls.
fn maker(client: Arc<dyn EgressClient>, handed: &Arc<Handed>) -> RunEgress {
    maker_on(am_testkit::Discovering::loaded(client), handed)
}

/// [`maker`] over `client` as it is (its window reads included).
fn maker_on(client: Arc<dyn EgressClient>, handed: &Arc<Handed>) -> RunEgress {
    let handed = handed.clone();
    Arc::new(
        move |_directory: Arc<dyn EgressDirectory>,
              secrets: Arc<dyn SecretStore>,
              _audit: Arc<dyn AuditSink>| {
            handed.take(secrets);
            client.clone()
        },
    )
}

/// A FakeEgress that replays the owner's Ollama capture for `url`: the
/// native NDJSON for Ollama's own chat API (story 4.20), the compatible SSE
/// for any other endpoint.
fn replaying(url: &str) -> Arc<FakeEgress> {
    let fake = FakeEgress::new();
    if url == OLLAMA_CHAT {
        fake.replay(url, "ollama/chat_native_plain.ndjson");
    } else {
        fake.replay(url, "ollama/chat_thinking.sse");
    }
    fake
}

fn urls(fake: &FakeEgress) -> Vec<String> {
    fake.requests().into_iter().map(|r| r.url).collect()
}

/// An egress client whose every request fails as a local server that is
/// not answering (connection refused), recording each request.
#[derive(Default)]
struct Refusing {
    requests: Mutex<Vec<HttpRequest>>,
}

impl EgressClient for Refusing {
    fn send(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        self.requests.lock().unwrap().push(request);
        Box::pin(async { Err(EgressError::Network("connection refused".into())) })
    }
}

// ------------------------------------------------------------------ rows

/// Rows 17 and 47 (3.26's hand-off): a step whose seat is on the reserved
/// Account `local-ollama` runs through the binary's own factory: exactly one
/// `POST http://127.0.0.1:11434/v1/chat/completions` for the Account and
/// the seat, with no credential; the run succeeds with the answer only as
/// the step's output; the run pins this Mac's Accounts file and journals
/// the Account's destination; the store the maker was handed refuses every
/// call (`NoKeyInRuns`) and was never asked.
#[tokio::test]
async fn a_reserved_local_account_runs_through_am_net() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("local");
    let fake = replaying(OLLAMA_CHAT);
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "hello", maker(fake.clone(), &handed)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "succeeded", "{}", ran.all());
    let requests = fake.requests();
    assert_eq!(requests.len(), 1, "{:?}", urls(&fake));
    let request = &requests[0];
    assert_eq!(request.method, HttpMethod::Post);
    assert_eq!(request.url, OLLAMA_CHAT);
    assert_eq!(
        request.caller,
        Some(Caller::Account {
            account: "local-ollama".into(),
            seat: Some("alpha".into()),
        }),
        "AD-12: the request carries its seat and Account"
    );
    assert_eq!(request.auth, None, "no credential on a reserved Account");
    let body = String::from_utf8_lossy(&request.body);
    assert!(body.contains("\"model\":\"qwen3.5:4b\""), "{body}");

    let reader = env.reader(&root);
    let steps = reader.steps(&run_id).unwrap();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].status, "succeeded");
    // Story 4.20 (AD-31, DR-244): `num_ctx` is the window the call row
    // journals: the model is loaded at 32,768 and checked at 32,768.
    let calls = reader.calls_for_step(&steps[0].id).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].context_window, Some(32768));
    // Review round 1: the native reply's counts settle the call and
    // its ledger entry, as a compatible reply's do.
    assert!(calls[0].settled);
    assert_eq!(
        (calls[0].input_tokens, calls[0].output_tokens),
        (Some(13), Some(105))
    );
    let ledger = reader.ledger_for_run(&run_id).unwrap();
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger[0].state, "settled");
    assert!(body.contains("\"num_ctx\":32768"), "{body}");
    assert_eq!(steps[0].output.as_deref(), Some(ANSWER), "the answer only");
    let row = reader.run(&run_id).unwrap().unwrap();
    assert_eq!(
        row.accounts_sha256,
        Some(env.accounts_sha256()),
        "DR-092: the run pins this Mac's Accounts file"
    );
    // Story 3.8: destinations include every link the run may call: the
    // seat's model and its local fallback; the cloud fallback is left out
    // until 4.18 (Q4), so it is not a destination.
    let destinations = reader.run_destinations(&run_id).unwrap();
    assert_eq!(destinations.len(), 2, "{destinations:?}");
    let of = |id: &str| {
        destinations
            .iter()
            .find(|d| d.account_id == id)
            .unwrap_or_else(|| panic!("{id} in {destinations:?}"))
    };
    let d = of("local-ollama");
    assert_eq!(
        (
            d.account_id.as_str(),
            d.scheme.as_str(),
            d.host.as_str(),
            d.port,
            d.key_state.as_str()
        ),
        ("local-ollama", "http", "127.0.0.1", 11434, "none")
    );
    let f = of("local-lmstudio");
    assert_eq!((f.host.as_str(), f.port), ("127.0.0.1", 1234));
    assert!(!destinations.iter().any(|d| d.account_id == "anthropic"));

    assert!(handed.calls().is_empty(), "{:?}", handed.calls());
    handed.assert_refusing();
}

/// Row 18 (DR-092, AD-15 *Key use*): a seat on a keyless loopback Account
/// (`openai-compatible` at `http://127.0.0.1:8080/v1`, confirmed `--no-key`)
/// runs: the request goes to its endpoint with no credential, the run row
/// pins the sha256 of this Mac's Accounts file's bytes and journals
/// `openai-compatible http 127.0.0.1 8080 none`; no store call.
#[tokio::test]
async fn a_keyless_account_runs_pinned_and_journaled() {
    let env = env();
    env.add_keyless(KEYLESS, KEYLESS_URL).await;
    let root = env.project("keyless");
    write(
        &root,
        "seats/alpha.md",
        &seat_on("Alpha", KEYLESS, "qwen3.5:4b"),
    );
    let fake = replaying(KEYLESS_CHAT);
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "hello", maker(fake.clone(), &handed)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "succeeded", "{}", ran.all());
    assert_eq!(urls(&fake), vec![KEYLESS_CHAT.to_string()]);
    let request = &fake.requests()[0];
    assert_eq!(request.auth, None, "a keyless Account's call carries none");
    assert_eq!(
        request.caller,
        Some(Caller::Account {
            account: KEYLESS.into(),
            seat: Some("alpha".into()),
        })
    );
    let reader = env.reader(&root);
    let row = reader.run(&run_id).unwrap().unwrap();
    assert_eq!(row.accounts_sha256, Some(env.accounts_sha256()));
    let destinations = reader.run_destinations(&run_id).unwrap();
    assert_eq!(destinations.len(), 1, "{destinations:?}");
    let d = &destinations[0];
    assert_eq!(
        (
            d.account_id.as_str(),
            d.provider.as_str(),
            d.scheme.as_str(),
            d.host.as_str(),
            d.port,
            d.key_state.as_str()
        ),
        (
            KEYLESS,
            "openai-compatible",
            "http",
            "127.0.0.1",
            8080,
            "none"
        )
    );
    // The `run.created` entry names the pin (plan, API: its args gain
    // `accounts_sha256`).
    let created: Vec<String> = env
        .audit(&root)
        .into_iter()
        .filter(|l| l.contains("\"action\":\"run.created\""))
        .collect();
    assert_eq!(created.len(), 1, "{created:?}");
    assert!(
        created[0].contains(&env.accounts_sha256()),
        "{}",
        created[0]
    );
    assert!(handed.calls().is_empty(), "{:?}", handed.calls());
}

/// Rows 19 and 20 (Q2; owner, 2026-11-30: the words name epic 4 story 18):
/// a step on a cloud Account is refused before any run row, provider,
/// Keychain read or request: `anthropic`, `openai`, an `https`
/// openai-compatible Account and a keyed loopback Account (cloud by the
/// ticket's words). With `anthropic` not on this Mac, 3.7's words. Exit 1,
/// zero requests, no store call.
#[tokio::test]
async fn a_cloud_account_is_refused_before_any_keychain_read() {
    let env = env();

    // Row 20 first: `anthropic` is not on this Mac yet.
    let root = env.project("absent");
    let fake = FakeEgress::new();
    let handed = Arc::new(Handed::default());
    let ran = env.run(&root, "cloud", maker(fake.clone(), &handed)).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.err.contains("not one of this Mac's Accounts"),
        "3.7's words: {}",
        ran.all()
    );
    assert!(ran.err.contains(NOT_STARTED), "{}", ran.all());
    ran.no_run_line();
    assert!(env.runs(&root).is_empty(), "no run row");
    assert!(fake.requests().is_empty());
    assert!(handed.calls().is_empty(), "{:?}", handed.calls());

    env.add_anthropic().await;
    env.add_keyed("openai", "openai", &[], OPENAI_CANARY).await;
    env.add_keyed(
        "router",
        "openai-compatible",
        &["--base-url", "https://models.example/v1"],
        ROUTER_CANARY,
    )
    .await;
    env.add_keyed(
        "lab",
        "openai-compatible",
        &["--base-url", "http://127.0.0.1:9090/v1"],
        LAB_CANARY,
    )
    .await;

    for (account, model, destination) in [
        (
            "anthropic",
            "claude-haiku-5-5",
            "anthropic at https://api.anthropic.com:443",
        ),
        (
            "openai",
            "gpt-5-mini",
            "openai at https://api.openai.com:443/v1",
        ),
        (
            "router",
            "example-remote",
            "openai-compatible at https://models.example:443/v1",
        ),
        (
            "lab",
            "example-local",
            "openai-compatible at http://127.0.0.1:9090/v1",
        ),
    ] {
        let root = env.project(&format!("cloud-{account}"));
        if account != "anthropic" {
            write(&root, "seats/beta.md", &seat_on("Beta", account, model));
        }
        let fake = FakeEgress::new();
        let handed = Arc::new(Handed::default());

        let ran = env.run(&root, "cloud", maker(fake.clone(), &handed)).await;

        assert_eq!(ran.code, 1, "{account}: {}", ran.all());
        let words = format!(
            "{}. {NOT_STARTED}",
            cloud_refusal("only", account, model, destination)
        );
        assert!(
            ran.err.contains(&words),
            "{account}: row 19's words:\n{words}\n---\n{}",
            ran.all()
        );
        ran.no_run_line();
        assert!(env.runs(&root).is_empty(), "{account}: no run row");
        assert!(fake.requests().is_empty(), "{account}: zero requests");
        assert!(
            handed.calls().is_empty(),
            "{account}: no Keychain call: {:?}",
            handed.calls()
        );
        for canary in [ANTHROPIC_CANARY, OPENAI_CANARY, ROUTER_CANARY, LAB_CANARY] {
            assert!(!ran.all().contains(canary), "{account}: {}", ran.all());
        }
    }
}

/// Row 21 (AD-15 *Key use*): a keyless Account whose entry was edited by
/// hand (its address moved outside the app) is refused at plan time in Key
/// use's words, before any run row or request.
#[tokio::test]
async fn a_keyless_account_not_confirmed_is_refused() {
    let env = env();
    env.add_keyless(KEYLESS, KEYLESS_URL).await;
    let path = env.places.user.accounts_file();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("127.0.0.1:8080"), "{text}");
    std::fs::write(&path, text.replace("127.0.0.1:8080", "127.0.0.1:8082")).unwrap();
    let root = env.project("unconfirmed");
    write(
        &root,
        "seats/alpha.md",
        &seat_on("Alpha", KEYLESS, "qwen3.5:4b"),
    );
    let fake = FakeEgress::new();
    let handed = Arc::new(Handed::default());
    let words = am_app::key_use::check(&env.places, KEYLESS)
        .expect_err("the hand edit is not confirmed")
        .words(KEYLESS);

    let ran = env.run(&root, "hello", maker(fake.clone(), &handed)).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.err.contains(&words),
        "Key use's words:\n{words}\n---\n{}",
        ran.all()
    );
    assert!(ran.err.contains(NOT_STARTED), "{}", ran.all());
    ran.no_run_line();
    assert!(env.runs(&root).is_empty(), "no run row");
    assert!(fake.requests().is_empty());
    assert!(handed.calls().is_empty(), "{:?}", handed.calls());
}

/// The run's egress client, wrapped: before its first request is passed on,
/// the keyless Account is moved to 8081 and confirmed (`accounts change`),
/// so the move lands between the plan and the call.
struct MovesBeforeFirstSend {
    inner: Arc<dyn EgressClient>,
    places: Places,
    keychain: Arc<FakeSecretStore>,
    moved: Arc<Mutex<bool>>,
}

impl EgressClient for MovesBeforeFirstSend {
    fn send(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        let first = !std::mem::replace(&mut *self.moved.lock().unwrap(), true);
        let (inner, places, keychain) = (
            self.inner.clone(),
            self.places.clone(),
            self.keychain.clone(),
        );
        Box::pin(async move {
            if first {
                // `accounts` holds its writers across awaits, so it runs on
                // a thread of its own; the call waits for it.
                tokio::task::spawn_blocking(move || {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap()
                        .block_on(move_keyless(&places, &keychain, KEYLESS, MOVED_URL))
                })
                .await
                .unwrap();
            }
            inner.send(request).await
        })
    }
}

/// Rows 22 and 29 (DR-185, AD-12): the step's provider is built at plan
/// time on the endpoint that was priced; when the keyless Account moves to
/// 8081 (confirmed) between the plan and the call, the call still names
/// 8080, the real egress client refuses it (the confirmed endpoint is
/// 8081) with zero hops to either port, the step fails in words, and the
/// `egress.blocked` entry names the seat and the Account.
#[tokio::test]
async fn a_call_goes_only_to_the_endpoint_it_was_priced_on() {
    let env = env();
    env.add_keyless(KEYLESS, KEYLESS_URL).await;
    let root = env.project("moved");
    write(
        &root,
        "seats/alpha.md",
        &seat_on("Alpha", KEYLESS, "qwen3.5:4b"),
    );
    let transport = net_rig::ScriptedTransport::new();
    let resolver = net_rig::ScriptedResolver::standard();
    let handed = Arc::new(Handed::default());
    let egress: RunEgress = {
        let (transport, resolver, handed) = (transport.clone(), resolver.clone(), handed.clone());
        let (places, keychain) = (env.places.clone(), env.keychain.clone());
        Arc::new(
            move |directory: Arc<dyn EgressDirectory>,
                  secrets: Arc<dyn SecretStore>,
                  audit: Arc<dyn AuditSink>| {
                let store = handed.take(secrets);
                let net = Arc::new(am_net::NetEgress::with_seams(
                    directory,
                    store,
                    audit,
                    am_net::Seams {
                        resolver: resolver.clone(),
                        transport: transport.clone(),
                        limits: net_rig::roomy(),
                    },
                ));
                Arc::new(MovesBeforeFirstSend {
                    inner: net,
                    places: places.clone(),
                    keychain: keychain.clone(),
                    moved: Arc::new(Mutex::new(false)),
                }) as Arc<dyn EgressClient>
            },
        )
    };

    let ran = env.run(&root, "hello", egress).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "failed", "{}", ran.all());
    assert!(
        env.entry_is_on(MOVED_URL),
        "setup: the Account was moved to 8081 before the call"
    );
    let hops: Vec<String> = transport.hops().into_iter().map(|h| h.url).collect();
    assert!(hops.is_empty(), "zero hops to 8080 or 8081: {hops:?}");
    assert!(!hops.iter().any(|u| u == MOVED_CHAT || u == KEYLESS_CHAT));
    let step = &env.reader(&root).steps(&run_id).unwrap()[0];
    assert_eq!(step.status, "failed");
    assert!(!ran.err.trim().is_empty(), "the step fails in words");
    let blocked: Vec<String> = env
        .audit(&root)
        .into_iter()
        .filter(|l| l.contains("\"action\":\"egress.blocked\""))
        .collect();
    assert_eq!(blocked.len(), 1, "{blocked:#?}");
    assert!(blocked[0].contains("\"seat\":\"alpha\""), "{}", blocked[0]);
    assert!(
        blocked[0].contains(&format!("\"account\":\"{KEYLESS}\"")),
        "{}",
        blocked[0]
    );
    assert!(blocked[0].contains("\"port\":\"8080\""), "{}", blocked[0]);
    assert!(handed.calls().is_empty(), "{:?}", handed.calls());
}

impl Env {
    /// Whether this Mac's Accounts file now names `url` for the keyless
    /// Account.
    fn entry_is_on(&self, url: &str) -> bool {
        am_config::accounts_file(self.places.user.dir())
            .accounts
            .into_iter()
            .find(|a| a.id == KEYLESS)
            .and_then(|a| a.base_url)
            .as_deref()
            == Some(url)
    }
}

/// Row 23 (DR-185): an `anthropic` Account whose `base_url` was written by
/// hand as `http://127.0.0.1:9000` is not priced as local (today it is
/// priced 0 by its loopback `base_url`): the run is refused in
/// `endpoint_of`'s words before any row or request.
#[tokio::test]
async fn locality_is_decided_by_the_endpoint() {
    let env = env();
    let dir = env.places.user.dir().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    set_mode(&dir, 0o700);
    let path = env.places.user.accounts_file();
    std::fs::write(
        &path,
        "schema_version: 2\naccounts:\n  - id: anthropic\n    provider: anthropic\n    name: Anthropic\n    base_url: http://127.0.0.1:9000\n    secret_ref: anthropic\n",
    )
    .unwrap();
    set_mode(&path, 0o600);
    let root = env.project("endpoint");
    write(
        &root,
        "seats/alpha.md",
        &seat_on("Alpha", "anthropic", "claude-haiku-5-5"),
    );
    let fake = FakeEgress::new();
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "hello", maker(fake.clone(), &handed)).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.err.contains("is not accepted for an anthropic Account"),
        "endpoint_of's words: {}",
        ran.all()
    );
    assert!(ran.err.contains(NOT_STARTED), "{}", ran.all());
    ran.no_run_line();
    assert!(env.runs(&root).is_empty(), "no run row");
    assert!(fake.requests().is_empty());
    assert!(handed.calls().is_empty(), "{:?}", handed.calls());
}

fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Row 24, superseded by story 3.8 (owner Q4 of 3.8): the seat's local
/// fallback is a link of the run (the run succeeds on the seat's own model,
/// so it is not called); the cloud fallback is left out until epic 4 story
/// 18 with one note before the run line, naming it; the old "not used until
/// epic 3 story 8" note is gone; no key is read.
#[tokio::test]
async fn runs_leave_a_cloud_fallback_out_until_4_18() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("fallbacks");
    let fake = replaying(OLLAMA_CHAT);
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "hello", maker(fake.clone(), &handed)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let note = "agentic: seat alpha: Alpha's fallback Anthropic › claude-haiku-5-5 is left out of this run";
    let line = ran
        .out
        .lines()
        .find(|l| l.starts_with(note))
        .unwrap_or_else(|| panic!("the 4.18 note on stdout:\n{note}\n---\n{}", ran.all()));
    // Story 4.18b (DR-236): the seat's own model is on this Mac.
    assert!(line.contains("never falls back to one off it"), "{line}");
    assert!(
        !line.contains("LM Studio"),
        "the local fallback is used: {line}"
    );
    assert!(!ran.all().contains("until epic 3 story 8"), "{}", ran.all());
    let note_at = ran.out.find(note).unwrap();
    let run_at = ran.out.find("\nrun ").expect("a run line");
    assert!(note_at < run_at, "the note comes before the run line");
    assert_eq!(urls(&fake), vec![OLLAMA_CHAT.to_string()]);
    assert!(handed.calls().is_empty(), "{:?}", handed.calls());
}

/// Story 3.8 review round 2, R8 (owner Q4; the manager's triage,
/// 2026-12-01): a fallback whose Account is not one of this Mac's (here
/// `anthropic`, never added) fails a plan-time check other than "cloud
/// before 4.18": it is left out with a note giving that real reason, never
/// the 4.18 wording; the run still starts on the seat's own model. Written
/// before the fix (tester, 2026-12-01).
#[tokio::test]
async fn a_fallback_not_on_this_mac_is_left_out_with_its_real_reason() {
    let env = env();
    let root = env.project("not-on-this-mac");
    let fake = replaying(OLLAMA_CHAT);
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "hello", maker(fake.clone(), &handed)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let line = ran
        .out
        .lines()
        .find(|l| l.starts_with("agentic: seat alpha:") && l.contains("claude-haiku-5-5"))
        .unwrap_or_else(|| panic!("a note for the left-out fallback:\n{}", ran.all()));
    assert!(
        line.contains("not one of this Mac's Accounts"),
        "the note gives the real reason: {line}"
    );
    assert!(
        !line.contains("epic 4 story 18"),
        "never the 4.18 wording: {line}"
    );
    assert_eq!(urls(&fake), vec![OLLAMA_CHAT.to_string()]);
    assert!(handed.calls().is_empty(), "{:?}", handed.calls());
}

/// Row 25, superseded by story 3.8: a stopped local server is a network
/// failure, which is transient: three tries on `local-ollama`, then the
/// switch to the local fallback `local-lmstudio` (also stopped here), three
/// tries there; the step fails with one Failure item in the engine's words
/// naming the next action. The cloud fallback is never called (4.18).
#[tokio::test]
async fn a_stopped_local_server_retries_then_switches_then_fails() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("stopped");
    // Story 3.10 (manager-approved): the stopped servers answer no window
    // read either; the models' `context_window` is declared, so each call
    // is checked against it capped at 4,096 and still meets the stopped
    // server (plan row 30), which is what this row is about.
    write(
        &root,
        "models/capabilities.yaml",
        "schema_version: 2\nmodels:\n  - provider: ollama\n    model: qwen3.5:4b\n    context_window: 32768\n  - provider: lmstudio\n    model: gpt-oss-20b\n    context_window: 32768\n",
    );
    // A capped window (4,096) holds no answer of the default 4,096 tokens,
    // so the step asks for 1,000 here.
    write(
        &root,
        "workflows/hello.yaml",
        "schema_version: 2\nname: Hello\nteam: core\ndescription: One step on the local thinking model.\nsteps:\n  - id: only\n    seat: alpha\n    instruction: Count from one to three in words, one word per line, and nothing else.\n    max_tokens: 1000\n",
    );
    let client = Arc::new(Refusing::default());
    let handed = Arc::new(Handed::default());

    let ran = env
        .run(
            &root,
            "hello",
            maker_on(am_testkit::Discovering::silent(client.clone()), &handed),
        )
        .await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "failed", "{}", ran.all());
    let requests: Vec<String> = client
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.url.clone())
        .collect();
    let mut want = vec![OLLAMA_CHAT.to_string(); 3];
    want.extend(vec![LMSTUDIO_CHAT.to_string(); 3]);
    assert_eq!(requests, want);
    let reader = env.reader(&root);
    assert_eq!(reader.steps(&run_id).unwrap()[0].status, "failed");
    let items = reader.inbox_items(&run_id).unwrap();
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(items[0].kind, am_domain::InboxKind::Failure);
    assert!(
        items[0].body.words().contains("Re-run step"),
        "{}",
        items[0].body.words()
    );
    assert!(handed.calls().is_empty(), "{:?}", handed.calls());
}

/// Rows 26 and 27 (Q4(a)): a seat with no model runs on the company
/// default model, with row 2's note on stdout; without `default_model` the
/// run is refused as today ("has no model").
#[tokio::test]
async fn a_seat_with_no_model_runs_on_the_company_default() {
    let env = env();
    let root = env.project("default");
    let fake = replaying(OLLAMA_CHAT);
    let handed = Arc::new(Handed::default());

    let ran = env
        .run(&root, "nomodel", maker(fake.clone(), &handed))
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "succeeded", "{}", ran.all());
    let note = "agentic: seat gamma: Gamma has no model of its own, so it uses the company default model, Ollama › qwen3.5:4b.";
    assert!(
        ran.out.lines().any(|l| l == note),
        "row 2's note:\n{note}\n---\n{}",
        ran.all()
    );
    let requests = fake.requests();
    assert_eq!(requests.len(), 1, "{:?}", urls(&fake));
    assert_eq!(requests[0].url, OLLAMA_CHAT);
    assert!(
        String::from_utf8_lossy(&requests[0].body).contains("\"model\":\"qwen3.5:4b\""),
        "the default's model"
    );
    assert_eq!(
        requests[0].caller,
        Some(Caller::Account {
            account: "local-ollama".into(),
            seat: Some("gamma".into()),
        })
    );
    assert_eq!(
        env.reader(&root).steps(&run_id).unwrap()[0]
            .output
            .as_deref(),
        Some(ANSWER)
    );

    // Row 27: no default.
    let root = env.project("no-default");
    let company = std::fs::read_to_string(root.join("company.yaml")).unwrap();
    let without = company.replace(
        "default_model:\n  account: local-ollama\n  model: qwen3.5:4b\n",
        "",
    );
    assert_ne!(company, without, "setup: the default is removed");
    std::fs::write(root.join("company.yaml"), without).unwrap();
    let fake = FakeEgress::new();

    let ran = env
        .run(&root, "nomodel", maker(fake.clone(), &handed))
        .await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.err.contains("which has no model") && ran.err.contains("seats/gamma.md"),
        "today's refusal: {}",
        ran.all()
    );
    assert!(ran.err.contains(NOT_STARTED), "{}", ran.all());
    assert!(env.runs(&root).is_empty(), "no run row");
    assert!(fake.requests().is_empty());
}

/// Row 28 (DR-092): `agentic gate`'s continuation uses the binary's factory
/// too, and compares the destinations it would call with the ones the run
/// journaled: after the keyless Account moved to 8081 (confirmed), approve
/// is refused before any request and before anything is written; the item
/// stays open.
#[tokio::test]
async fn a_gate_continuation_refuses_a_moved_destination() {
    let env = env();
    env.add_keyless(KEYLESS, KEYLESS_URL).await;
    let root = env.project("gated");
    write(
        &root,
        "seats/alpha.md",
        &seat_on("Alpha", KEYLESS, "qwen3.5:4b"),
    );
    write(
        &root,
        "seats/owner.md",
        "---\nschema_version: 2\nname: Owner\nrole: Human seat\nteam: core\ndescription: The person who approves the work.\n---\nA person fills this seat.\n",
    );
    write(
        &root,
        "workflows/gated.yaml",
        "schema_version: 2\nname: Gated\nteam: core\nsteps:\n  - id: draft\n    seat: alpha\n    instruction: Write the first version.\n  - id: approve\n    seat: owner\n    instruction: Approve or return the version.\n    gate: review\n  - id: publish\n    seat: alpha\n    instruction: Prepare the approved version.\n",
    );
    let fake = replaying(KEYLESS_CHAT);
    fake.replay(MOVED_CHAT, "ollama/chat_thinking.sse");
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "gated", maker(fake.clone(), &handed)).await;
    assert_eq!(ran.code, 0, "setup: the run waits: {}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "waiting_human", "{}", ran.all());
    assert_eq!(urls(&fake), vec![KEYLESS_CHAT.to_string()]);
    let reader = env.reader(&root);
    let journaled = reader.run_destinations(&run_id).unwrap();
    assert_eq!(journaled.len(), 1, "{journaled:?}");
    assert_eq!(journaled[0].port, 8080);
    let item = reader.inbox_items(&run_id).unwrap()[0].id.clone();

    env.move_keyless(KEYLESS, MOVED_URL).await;
    let term = FakeTerminal::new();
    term.line("a");
    let ran = env.gate(&root, &term, maker(fake.clone(), &handed)).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.all()
            .contains("moved since the run started; nothing was sent"),
        "{}",
        ran.all()
    );
    assert!(
        ran.all().contains(KEYLESS),
        "names the Account: {}",
        ran.all()
    );
    assert_eq!(
        urls(&fake),
        vec![KEYLESS_CHAT.to_string()],
        "no request after the move"
    );
    let row = env.reader(&root).inbox_item(&item).unwrap().unwrap();
    assert_eq!(row.status, "open", "the item stays open");
    assert!(
        !env.audit(&root)
            .iter()
            .any(|l| l.contains("\"action\":\"inbox.resolved\"")),
        "no decision is written"
    );
    assert!(handed.calls().is_empty(), "{:?}", handed.calls());
}

/// Review round 1, W6 (C9; DR-092): a run with no Accounts pin and no
/// journaled destinations, as every run from before migration 0014 reads
/// once the store is upgraded (`accounts_sha256` NULL, no `run_accounts`
/// rows; am-store's `a_v13_store_with_a_run_upgrades_with_no_pin` shows the
/// upgrade), has nothing to compare: a gate continuation on it skips the
/// moved check and goes on to where the Account is confirmed now. The
/// waiting run is made here on the tests' `fixed` providers, which pin and
/// journal nothing, so it has exactly that shape (am-app has no SQLite
/// handle of its own to rewrite a store to version 13).
#[tokio::test]
async fn a_gate_continuation_on_a_run_from_before_the_pin_skips_the_moved_check() {
    let env = env();
    env.add_keyless(KEYLESS, KEYLESS_URL).await;
    let root = env.project("gated");
    write(
        &root,
        "seats/alpha.md",
        &seat_on("Alpha", KEYLESS, "qwen3.5:4b"),
    );
    write(
        &root,
        "seats/owner.md",
        "---\nschema_version: 2\nname: Owner\nrole: Human seat\nteam: core\ndescription: The person who approves the work.\n---\nA person fills this seat.\n",
    );
    write(
        &root,
        "workflows/gated.yaml",
        "schema_version: 2\nname: Gated\nteam: core\nsteps:\n  - id: draft\n    seat: alpha\n    instruction: Write the first version.\n  - id: approve\n    seat: owner\n    instruction: Approve or return the version.\n    gate: review\n  - id: publish\n    seat: alpha\n    instruction: Prepare the approved version.\n",
    );

    // The run waits at the gate with no pin and no destinations.
    let llm = Arc::new(am_testkit::FakeLlm::new(vec![
        am_testkit::ScriptedTurn::text("The first version."),
    ]));
    let served = llm.clone();
    let providers: am_app::cli::Providers = Arc::new(move |_m: &am_config::ModelRef| {
        Ok(served.clone() as Arc<dyn am_domain::LlmProvider>)
    });
    let ctx = RunContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(providers),
        clock: am_testkit::FakeClock::at(CLOCK),
        limits: no_waits(),
        raw_stream: None,
    };
    let argv = vec![
        "gated".to_string(),
        "--project".to_string(),
        root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&argv, ctx, &mut out, &mut err).await;
    let ran = Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
        shown: String::new(),
    };
    assert_eq!(ran.code, 0, "setup: the run waits: {}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "waiting_human", "{}", ran.all());
    let reader = env.reader(&root);
    let row: RunRow = reader.run(&run_id).unwrap().expect("the run");
    assert_eq!(row.accounts_sha256, None, "setup: no pin");
    assert!(
        reader.run_destinations(&run_id).unwrap().is_empty(),
        "setup: no destinations"
    );

    // The Account moves; approving goes on to its confirmed endpoint.
    env.move_keyless(KEYLESS, MOVED_URL).await;
    let fake = FakeEgress::new();
    fake.replay(MOVED_CHAT, "ollama/chat_thinking.sse");
    let handed = Arc::new(Handed::default());
    let term = FakeTerminal::new();
    term.line("a");
    let ran = env.gate(&root, &term, maker(fake.clone(), &handed)).await;

    assert!(
        !ran.all().contains("moved since the run started"),
        "no moved check on a run with nothing journaled: {}",
        ran.all()
    );
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        urls(&fake),
        vec![MOVED_CHAT.to_string()],
        "the continuation calls the Account where it is confirmed now"
    );
    let row = env.reader(&root).run(&run_id).unwrap().expect("the run");
    assert_eq!(row.status, "succeeded", "{}", ran.all());
}

/// Story 4.20 (AD-31, D4; owner, 2026-12-04): with `qwen3.5:4b` not loaded,
/// the run reads its maximum (`/api/show`, 262,144), loads it at the
/// Accounts file's `local_windows` value for `local-ollama` (16,384) with
/// `options.num_ctx`, reads the window Ollama reports (review round 1:
/// here 12,288, not the size asked for), and the one `/api/chat` call sends
/// that window, the one its call row journals.
#[tokio::test]
async fn a_cold_ollama_model_loads_and_runs_at_the_local_window() {
    let env = env();
    let file = env.places.user.accounts_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        "schema_version: 2\naccounts: []\nlocal_windows:\n  local-ollama: 16384\n",
    )
    .unwrap();
    let root = env.project("cold");
    let calls = replaying(OLLAMA_CHAT);
    let cold = Arc::new(ColdOllama::new(calls.clone()).reporting(12288));
    let handed = Arc::new(Handed::default());

    let ran = env
        .run(&root, "hello", maker_on(cold.clone(), &handed))
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "succeeded", "{}", ran.all());
    let loads = cold.loads.lock().unwrap().clone();
    assert_eq!(
        loads,
        vec![r#"{"model":"qwen3.5:4b","options":{"num_ctx":16384}}"#.to_string()]
    );
    let requests = calls.requests();
    assert_eq!(requests.len(), 1, "{:?}", urls(&calls));
    let sent = String::from_utf8_lossy(&requests[0].body);
    assert!(sent.contains("\"num_ctx\":12288"), "{sent}");
    let reader = env.reader(&root);
    let steps = reader.steps(&run_id).unwrap();
    let rows = reader.calls_for_step(&steps[0].id).unwrap();
    assert_eq!(rows[0].context_window, Some(12288));
    assert_eq!(
        rows[0].context_source,
        Some(am_domain::local::WindowSource::LoadedOnDemand)
    );
}

/// Story 4.20 (D7): the same step on `local-lmstudio` sends the compatible
/// body, with no `num_ctx` and no `options`, though the engine checked it.
#[tokio::test]
async fn an_lm_studio_call_sends_no_window() {
    let env = env();
    let root = env.project("lmstudio");
    write(
        &root,
        "seats/alpha.md",
        &seat_on("Alpha", "local-lmstudio", "google/gemma-4-e4b"),
    );
    let fake = replaying(LMSTUDIO_CHAT);
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "hello", maker(fake.clone(), &handed)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let requests = fake.requests();
    assert_eq!(requests.len(), 1, "{:?}", urls(&fake));
    assert_eq!(requests[0].url, LMSTUDIO_CHAT);
    let body = String::from_utf8_lossy(&requests[0].body);
    assert!(
        !body.contains("num_ctx") && !body.contains("\"options\""),
        "{body}"
    );
    let (run_id, _) = ran.run_line();
    let reader = env.reader(&root);
    let steps = reader.steps(&run_id).unwrap();
    let rows = reader.calls_for_step(&steps[0].id).unwrap();
    assert_eq!(rows[0].context_window, Some(32768), "it was checked");
}

/// A Mac whose Ollama lists `qwen3.5:4b`, not loaded until a 2xx load,
/// then loaded at the `num_ctx` the load asked for; `/api/show` gives its
/// maximum (262,144). Every other request goes to `calls`.
struct ColdOllama {
    calls: Arc<FakeEgress>,
    discovery: Arc<FakeEgress>,
    loaded_at: Mutex<Option<u64>>,
    /// Each load request's body.
    loads: Mutex<Vec<String>>,
    /// The window `/api/ps` reports once loaded, else the size asked for.
    report: Option<u64>,
}

impl ColdOllama {
    fn new(calls: Arc<FakeEgress>) -> ColdOllama {
        let discovery = FakeEgress::new();
        discovery.replay("http://127.0.0.1:11434/api/tags", "ollama/tags.json");
        discovery.replay(
            "http://127.0.0.1:11434/api/show",
            "ollama/show_model_info.json",
        );
        discovery.replay(
            "http://127.0.0.1:11434/api/generate",
            "ollama/generate_load.json",
        );
        discovery.replay(
            "http://127.0.0.1:1234/api/v1/models",
            "lmstudio/models_loaded.json",
        );
        ColdOllama {
            calls,
            discovery,
            loaded_at: Mutex::new(None),
            loads: Mutex::new(Vec::new()),
            report: None,
        }
    }

    /// Reports `window` once loaded, whatever the load asked for.
    fn reporting(mut self, window: u64) -> ColdOllama {
        self.report = Some(window);
        self
    }
}

impl EgressClient for ColdOllama {
    fn send(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        let url = request.url.clone();
        if url == "http://127.0.0.1:11434/api/ps" {
            let body = match *self.loaded_at.lock().unwrap() {
                Some(n) => format!(
                    r#"{{"models":[{{"name":"qwen3.5:4b","model":"qwen3.5:4b","context_length":{n}}}]}}"#
                ),
                None => r#"{"models":[]}"#.to_string(),
            };
            let fake = FakeEgress::new();
            fake.respond(&url, am_testkit::FakeResponse::json(200, &body));
            return Box::pin(async move { fake.send(request).await });
        }
        if url == "http://127.0.0.1:11434/api/generate" {
            let body = String::from_utf8_lossy(&request.body).into_owned();
            let asked = body
                .split("\"num_ctx\":")
                .nth(1)
                .and_then(|rest| rest.split(['}', ',']).next())
                .and_then(|n| n.parse().ok());
            *self.loaded_at.lock().unwrap() = self.report.or(asked);
            self.loads.lock().unwrap().push(body);
        }
        if am_testkit::DISCOVERY_PATHS.iter().any(|p| url.ends_with(p)) {
            self.discovery.send(request)
        } else {
            self.calls.send(request)
        }
    }
}

/// Review round 1: a prompt over the window `local-ollama` reports
/// (a model loaded at 4,096) pauses the run with a Question, and no
/// `/api/chat` request is made: nothing is sent and nothing is cut.
#[tokio::test]
async fn a_prompt_over_the_ollama_window_pauses_and_sends_nothing() {
    let env = env();
    let root = env.project("over");
    let mut body = String::from("Answer briefly.\n");
    while body.len() < 20_000 {
        body.push_str("Keep every answer short and plain, one idea a line.\n");
    }
    write(
        &root,
        "seats/alpha.md",
        &format!(
            "---\nschema_version: 2\nname: Alpha\nrole: Writer\nteam: core\nmodel:\n  account: local-ollama\n  model: qwen3.5:4b\n---\n{body}"
        ),
    );
    let calls = replaying(OLLAMA_CHAT);
    let discovery = FakeEgress::new();
    discovery.replay("http://127.0.0.1:11434/api/tags", "ollama/tags.json");
    discovery.respond(
        "http://127.0.0.1:11434/api/ps",
        am_testkit::FakeResponse::json(
            200,
            r#"{"models":[{"name":"qwen3.5:4b","model":"qwen3.5:4b","context_length":4096}]}"#,
        ),
    );
    let client = Arc::new(am_testkit::Discovering {
        calls: calls.clone(),
        discovery,
    });
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "hello", maker_on(client, &handed)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let (run_id, status) = ran.run_line();
    assert_eq!(status, "waiting_human", "{}", ran.all());
    assert!(
        calls.requests().is_empty(),
        "no /api/chat request: {:?}",
        urls(&calls)
    );
    let items = env.reader(&root).inbox_items(&run_id).unwrap();
    assert!(
        items
            .iter()
            .any(|i| i.kind == am_domain::InboxKind::Question && i.body.words().contains("4,096")),
        "{items:#?}"
    );
}

// ------------------------------------- story 4.25, review round 1

/// The words `agentic resume` and `agentic gate` hold a run with when this
/// Mac's Accounts file is not the one it pinned.
const NOT_THE_PINNED_FILE: &str = "this Mac's Accounts file is not the one the run pinned";

impl Env {
    /// A project whose `gated` workflow writes on `account`, waits at a
    /// person's gate, then calls it again.
    fn gated_on(&self, account: &str) -> PathBuf {
        let root = self.project("gated");
        write(
            &root,
            "seats/alpha.md",
            &seat_on("Alpha", account, "qwen3.5:4b"),
        );
        write(
            &root,
            "seats/owner.md",
            "---\nschema_version: 2\nname: Owner\nrole: Human seat\nteam: core\ndescription: The person who approves the work.\n---\nA person fills this seat.\n",
        );
        write(
            &root,
            "workflows/gated.yaml",
            "schema_version: 2\nname: Gated\nteam: core\nsteps:\n  - id: draft\n    seat: alpha\n    instruction: Write the first version.\n  - id: approve\n    seat: owner\n    instruction: Approve or return the version.\n    gate: review\n  - id: publish\n    seat: alpha\n    instruction: Prepare the approved version.\n",
        );
        root
    }

    /// The item of `ran`'s run, which waits for a person.
    fn waiting_item(&self, root: &Path, ran: &Ran) -> (String, String) {
        assert_eq!(ran.code, 0, "setup: the run waits: {}", ran.all());
        let (run_id, status) = ran.run_line();
        assert_eq!(status, "waiting_human", "{}", ran.all());
        let item = self.reader(root).inbox_items(&run_id).unwrap()[0]
            .id
            .clone();
        (run_id, item)
    }

    /// `ran` refused the decision on `item`: both pins named, the item open,
    /// no decision written.
    fn assert_held(&self, root: &Path, ran: &Ran, item: &str, pins: &[&str]) {
        assert_eq!(ran.code, 1, "{}", ran.all());
        assert!(ran.all().contains(NOT_THE_PINNED_FILE), "{}", ran.all());
        for pin in pins {
            assert!(ran.all().contains(pin), "names {pin}: {}", ran.all());
        }
        assert!(ran.all().contains("`agentic stop`"), "{}", ran.all());
        let row = self.reader(root).inbox_item(item).unwrap().unwrap();
        assert_eq!(row.status, "open", "the item stays open");
        assert!(
            !self
                .audit(root)
                .iter()
                .any(|l| l.contains("\"action\":\"inbox.resolved\"")),
            "no decision is written"
        );
    }
}

/// AD-19 (amended 2026-12-07): a `call_timeouts` edit changes the pinned
/// file's hash, so a gate-waiting run does not continue, by approve or by
/// return, until the file is put back. The seat is on a reserved Account: a
/// listed one is already refused, as not confirmed, after a hand edit.
#[tokio::test]
async fn a_gate_continuation_refuses_an_edited_call_timeouts() {
    let env = env();
    write_accounts(&env.places, "");
    let root = env.gated_on("local-ollama");
    let fake = replaying(OLLAMA_CHAT);
    let handed = Arc::new(Handed::default());
    let ran = env.run(&root, "gated", maker(fake.clone(), &handed)).await;
    let (run_id, item) = env.waiting_item(&root, &ran);
    let pinned = env.accounts_sha256();
    write_accounts(&env.places, "call_timeouts:\n  local-ollama: 20m\n");
    let edited = env.accounts_sha256();

    for choice in ["a", "r"] {
        let term = FakeTerminal::new();
        term.line(choice);
        let ran = env.gate(&root, &term, maker(fake.clone(), &handed)).await;
        env.assert_held(&root, &ran, &item, &[&pinned, &edited]);
        assert_eq!(urls(&fake), vec![OLLAMA_CHAT.to_string()], "{choice}");
    }

    write_accounts(&env.places, "");
    let term = FakeTerminal::new();
    term.line("a");
    let ran = env.gate(&root, &term, maker(fake.clone(), &handed)).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let row = env.reader(&root).run(&run_id).unwrap().expect("the run");
    assert_eq!(row.status, "succeeded", "{}", ran.all());
}

/// A run that started with no Accounts file pinned that: a file made since
/// (here only to set a call limit) is a change too.
#[tokio::test]
async fn a_gate_continuation_refuses_an_accounts_file_made_since() {
    let env = env();
    let root = env.gated_on("local-ollama");
    let fake = replaying(OLLAMA_CHAT);
    let handed = Arc::new(Handed::default());
    let ran = env.run(&root, "gated", maker(fake.clone(), &handed)).await;
    let (_, item) = env.waiting_item(&root, &ran);
    write_accounts(&env.places, "call_timeouts:\n  local-ollama: 20m\n");

    let term = FakeTerminal::new();
    term.line("a");
    let ran = env.gate(&root, &term, maker(fake.clone(), &handed)).await;

    env.assert_held(&root, &ran, &item, &["none", &env.accounts_sha256()]);
    assert_eq!(urls(&fake), vec![OLLAMA_CHAT.to_string()]);
}

fn write_accounts(places: &Places, rest: &str) {
    let file = places.user.accounts_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, format!("schema_version: 2\naccounts: []\n{rest}")).unwrap();
}

/// A Question's answer that goes on with the run (Use fallback) is held the
/// same way.
#[tokio::test]
async fn an_answer_that_goes_on_refuses_an_edited_accounts_file() {
    let env = env();
    let root = env.project("over");
    let mut body = String::from("Answer briefly.\n");
    while body.len() < 20_000 {
        body.push_str("Keep every answer short and plain, one idea a line.\n");
    }
    write(
        &root,
        "seats/alpha.md",
        &format!(
            "---\nschema_version: 2\nname: Alpha\nrole: Writer\nteam: core\nmodel:\n  account: local-ollama\n  model: qwen3.5:4b\nfallback:\n  - account: local-ollama\n    model: qwen3.5:9b\n---\n{body}"
        ),
    );
    let calls = replaying(OLLAMA_CHAT);
    let discovery = FakeEgress::new();
    discovery.replay("http://127.0.0.1:11434/api/tags", "ollama/tags.json");
    discovery.respond(
        "http://127.0.0.1:11434/api/ps",
        am_testkit::FakeResponse::json(
            200,
            r#"{"models":[{"name":"qwen3.5:4b","model":"qwen3.5:4b","context_length":4096}]}"#,
        ),
    );
    let client = Arc::new(am_testkit::Discovering {
        calls: calls.clone(),
        discovery,
    });
    let handed = Arc::new(Handed::default());
    let ran = env
        .run(&root, "hello", maker_on(client.clone(), &handed))
        .await;
    let (_, item) = env.waiting_item(&root, &ran);
    write_accounts(&env.places, "call_timeouts:\n  local-ollama: 20m\n");

    let term = FakeTerminal::new();
    for line in ["answer", "f", ""] {
        term.line(line);
    }
    let ran = env.gate(&root, &term, maker_on(client, &handed)).await;

    env.assert_held(&root, &ran, &item, &["none", &env.accounts_sha256()]);
    assert!(calls.requests().is_empty(), "{:?}", urls(&calls));
}
