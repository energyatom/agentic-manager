//! RULE-9 trust test, story 2.6 (AD-12, AD-15 *Key use*, AD-48; owner Q2;
//! DR-092, DR-185, DR-193): `agentic run` reaches only the loopback
//! endpoint it pinned when the run was planned, never calls the Keychain,
//! and a reserved local Account's stamp says keyless while a credential on
//! its request is still refused first.
//!
//! The run goes through `am_app::cli::run` with the binary's own factory,
//! `am_app::cli::wired_providers`, over a real `am_net::NetEgress` built by
//! the test's `RunEgress` maker on the scripted resolver and transport of
//! `support/egress.rs`: every hop is seen and none leaves the process, so
//! no socket is opened to 127.0.0.1:1234, :11434 or anywhere. Every store
//! the factory hands the maker is wrapped in one that records each call.
//! The Accounts are made by `agentic accounts` on am-testkit's
//! FakeSecretStore. Canary values only; no network, no real model, no
//! Keychain. Written before the factory exists (tester, 2026-11-30).
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/egress.rs"]
mod net;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[path = "../../../am-app/tests/support/account_desk.rs"]
mod account_desk;
#[path = "support/first_load.rs"]
mod first_load;
use account_desk::accounts;
use am_app::cli::{AccountsContext, RunContext, RunEgress};
use am_app::egress::{LocalAccountsOnly, ProjectDirectory};
use am_app::runtime::Places;
use am_domain::net::EgressDirectory;
use am_domain::{
    AuditSink, AuthRef, AuthScheme, BoxFuture, Caller, EgressClient, EgressError, HttpRequest,
    HttpResponse, SecretError, SecretStore, SecretString,
};
use am_testkit::{CollectAudit, FakeEgress, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
use first_load::run;

/// Story 4.20 (AD-31): `local-ollama` calls go to Ollama's native chat API.
const OLLAMA_CHAT: &str = "http://127.0.0.1:11434/api/chat";
/// Story 3.10 (AD-31): the window read before each try on a reserved local
/// link, on the same pinned endpoint: the pulled models, then the loaded ones.
const OLLAMA_TAGS: &str = "http://127.0.0.1:11434/api/tags";
const OLLAMA_PS: &str = "http://127.0.0.1:11434/api/ps";
/// Review round 2 (owner, 2026-12-02): the model's num_ctx, the window
/// Ollama would reload it at (`POST` with exactly `{"model":…}`).
const OLLAMA_SHOW: &str = "http://127.0.0.1:11434/api/show";
const KEYLESS: &str = "llama";
const KEYLESS_URL: &str = "http://127.0.0.1:8080/v1";
const KEYLESS_CHAT: &str = "http://127.0.0.1:8080/v1/chat/completions";
const MOVED_URL: &str = "http://127.0.0.1:8081/v1";
const MOVED_CHAT: &str = "http://127.0.0.1:8081/v1/chat/completions";
const ANTHROPIC_CANARY: &str = "sk-ant-run-egress-canary-0c55";
/// A canary in the fake Keychain under a reserved Account's id: never read.
const RESERVED_CANARY: &str = "sk-run-egress-reserved-canary-91fa";
const NO_KEY_IN_RUNS: &str = "a run reads no key before epic 4 story 18";
const YES: &str = "yes";

fn sse(fixture: &str) -> net::Reply {
    net::Reply {
        status: 200,
        headers: vec![("content-type".into(), "text/event-stream".into())],
        chunks: vec![am_testkit::recorded(fixture)],
        head_delay: Duration::ZERO,
        stalls: false,
    }
}

/// A recorded JSON answer (story 3.10's discovery fixtures).
fn json(fixture: &str) -> net::Reply {
    net::Reply {
        status: 200,
        headers: vec![("content-type".into(), "application/json".into())],
        chunks: vec![am_testkit::recorded(fixture)],
        head_delay: Duration::ZERO,
        stalls: false,
    }
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn seat_on(name: &str, account: &str, model: &str) -> String {
    format!(
        "---\nschema_version: 2\nname: {name}\nrole: Writer\nteam: core\nmodel:\n  account: {account}\n  model: {model}\n---\nAnswer in as few words as the question needs.\n"
    )
}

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
        keychain: FakeSecretStore::with("local-ollama", RESERVED_CANARY),
    }
}

/// What one command printed.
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

/// `agentic accounts <args>` with `typed` at the terminal's prompts.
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
    let ran = Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    };
    assert_eq!(ran.code, 0, "setup: accounts {args:?}: {}", ran.all());
    ran
}

impl Env {
    fn project(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        am_testkit::copy_tree(&am_testkit::fixture("projects/thinking-local"), &root);
        root.canonicalize().unwrap()
    }

    async fn add_keyless(&self) {
        accounts_cmd(
            &self.places,
            &self.keychain,
            &[
                "add",
                KEYLESS,
                "--provider",
                "openai-compatible",
                "--base-url",
                KEYLESS_URL,
                "--no-key",
            ],
            &[KEYLESS],
        )
        .await;
    }

    async fn add_anthropic(&self) {
        accounts_cmd(
            &self.places,
            &self.keychain,
            &["add", "anthropic", "--provider", "anthropic"],
            &["anthropic", ANTHROPIC_CANARY],
        )
        .await;
    }

    async fn run(&self, root: &Path, workflow: &str, egress: RunEgress) -> Ran {
        let ctx = RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: am_app::cli::wired_providers(egress),
            clock: am_testkit::FakeClock::at("2026-11-30T09:00:00Z"),
            limits: am_engine::limits::ExecLimits::new(),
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
        }
    }
}

/// A store that records every call, over the one the factory handed the
/// maker.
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

/// A real egress client per run on the scripted seams, and everything the
/// factory handed its maker.
struct Wire {
    transport: Arc<net::ScriptedTransport>,
    resolver: Arc<net::ScriptedResolver>,
    stores: Arc<Mutex<Vec<Arc<Recording>>>>,
    /// When set: before the first request is passed on, the keyless
    /// Account is moved to 8081 and confirmed (between plan and call).
    move_first: Option<(Places, Arc<FakeSecretStore>)>,
}

impl Wire {
    fn new() -> Wire {
        let transport = net::ScriptedTransport::new();
        transport.on(OLLAMA_CHAT, json("ollama/chat_native_plain.ndjson"));
        // Story 3.10: Ollama answers the window read with `qwen3.5:4b`
        // loaded (32,768), as a real server with the model loaded does.
        transport.on(OLLAMA_TAGS, json("ollama/tags.json"));
        transport.on(OLLAMA_PS, json("ollama/ps_loaded.json"));
        transport.on(OLLAMA_SHOW, json("ollama/show_num_ctx_32k.json"));
        transport.on(KEYLESS_CHAT, sse("ollama/chat_thinking.sse"));
        transport.on(MOVED_CHAT, sse("ollama/chat_thinking.sse"));
        Wire {
            transport,
            resolver: net::ScriptedResolver::standard(),
            stores: Arc::default(),
            move_first: None,
        }
    }

    fn egress(&self) -> RunEgress {
        let (transport, resolver, stores) = (
            self.transport.clone(),
            self.resolver.clone(),
            self.stores.clone(),
        );
        let move_first = self.move_first.clone();
        Arc::new(
            move |directory: Arc<dyn EgressDirectory>,
                  secrets: Arc<dyn SecretStore>,
                  audit: Arc<dyn AuditSink>| {
                let store = Arc::new(Recording {
                    inner: secrets,
                    calls: Mutex::new(Vec::new()),
                });
                stores.lock().unwrap().push(store.clone());
                let client: Arc<dyn EgressClient> = Arc::new(am_net::NetEgress::with_seams(
                    directory,
                    store,
                    audit,
                    am_net::Seams {
                        resolver: resolver.clone(),
                        transport: transport.clone(),
                        limits: net::roomy(),
                    },
                ));
                match &move_first {
                    Some((places, keychain)) => Arc::new(MovesFirst {
                        inner: client,
                        places: places.clone(),
                        keychain: keychain.clone(),
                        moved: Mutex::new(false),
                    }),
                    None => client,
                }
            },
        )
    }

    fn hops(&self) -> Vec<String> {
        self.transport.hops().into_iter().map(|h| h.url).collect()
    }

    fn store_calls(&self) -> Vec<String> {
        self.stores
            .lock()
            .unwrap()
            .iter()
            .flat_map(|s| s.calls.lock().unwrap().clone())
            .collect()
    }
}

struct MovesFirst {
    inner: Arc<dyn EgressClient>,
    places: Places,
    keychain: Arc<FakeSecretStore>,
    moved: Mutex<bool>,
}

impl EgressClient for MovesFirst {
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
                        .block_on(accounts_cmd(
                            &places,
                            &keychain,
                            &["change", KEYLESS, "--base-url", MOVED_URL],
                            &[KEYLESS, YES],
                        ))
                })
                .await
                .unwrap();
            }
            inner.send(request).await
        })
    }
}

/// Rows 17, 18 and 22: a run's calls go only to the loopback endpoint the
/// plan pinned, connected to 127.0.0.1 on its port and carrying no
/// credential: `local-ollama` to 127.0.0.1:11434; a keyless Account to
/// 127.0.0.1:8080; and when the keyless Account moves to 8081 between the
/// plan and the call, no hop at all (neither port).
#[tokio::test]
async fn a_run_reaches_only_its_pinned_loopback_endpoint() {
    let env = env();
    env.add_keyless().await;

    // Row 17: the reserved local Account.
    let root = env.project("local");
    let wire = Wire::new();
    let ran = env.run(&root, "hello", wire.egress()).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let hops = wire.transport.hops();
    // Story 3.10 (manager-approved): the window read (the pulled and the
    // loaded models), then the call; every hop to the one pinned endpoint,
    // no other host, no credential.
    assert_eq!(
        wire.hops(),
        // Story 4.20: a loaded model's window is used as reported, so
        // `/api/show` is not read for the window; the call is native, with
        // `num_ctx`. Story 4.17b (DR-359 (4)): the plan reads `/api/show`
        // once first, on the same pinned endpoint, for whether Ollama
        // reports the model as running elsewhere.
        vec![
            OLLAMA_SHOW.to_string(),
            OLLAMA_TAGS.to_string(),
            OLLAMA_PS.to_string(),
            OLLAMA_CHAT.to_string()
        ],
        "{}",
        ran.all()
    );
    for hop in &hops {
        assert_eq!(hop.addr.to_string(), "127.0.0.1:11434", "{}", hop.url);
        assert!(
            hop.url.starts_with("http://127.0.0.1:11434/"),
            "{}",
            hop.url
        );
        assert!(!hop.carries_a_credential(), "{:?}", hop.headers);
    }
    assert!(
        wire.resolver.all_lookups().is_empty(),
        "no name is resolved"
    );

    // Row 18: the keyless loopback Account.
    let root = env.project("keyless");
    write(
        &root,
        "seats/alpha.md",
        &seat_on("Alpha", KEYLESS, "qwen3.5:4b"),
    );
    let wire = Wire::new();
    let ran = env.run(&root, "hello", wire.egress()).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let hops = wire.transport.hops();
    assert_eq!(wire.hops(), vec![KEYLESS_CHAT.to_string()], "{}", ran.all());
    assert_eq!(hops[0].addr.to_string(), "127.0.0.1:8080");
    assert!(!hops[0].carries_a_credential(), "{:?}", hops[0].headers);

    // Row 22: moved between the plan and the call.
    let root = env.project("moved");
    write(
        &root,
        "seats/alpha.md",
        &seat_on("Alpha", KEYLESS, "qwen3.5:4b"),
    );
    let mut wire = Wire::new();
    wire.move_first = Some((env.places.clone(), env.keychain.clone()));
    let ran = env.run(&root, "hello", wire.egress()).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.out
            .lines()
            .any(|l| l.starts_with("run ") && l.ends_with(" failed")),
        "{}",
        ran.all()
    );
    assert!(
        wire.hops().is_empty(),
        "no hop to 8080 or 8081: {:?}",
        wire.hops()
    );
    assert!(wire.store_calls().is_empty(), "{:?}", wire.store_calls());
}

/// Row 19 (Q2(a)): no run path calls the Keychain. The store the factory
/// hands the maker refuses every call in `NoKeyInRuns`'s words, and a
/// recording wrapper sees no call on a local run, a keyless run or a cloud
/// refusal (which builds nothing and sends nothing); the fake Keychain's
/// canaries are in no output.
#[tokio::test]
async fn a_run_never_calls_the_keychain() {
    let env = env();
    env.add_keyless().await;
    env.add_anthropic().await;

    let keyless = env.project("keyless");
    write(
        &keyless,
        "seats/alpha.md",
        &seat_on("Alpha", KEYLESS, "qwen3.5:4b"),
    );
    for (root, workflow, code) in [
        (env.project("local"), "hello", 0),
        (keyless, "hello", 0),
        (env.project("cloud"), "cloud", 1),
    ] {
        let wire = Wire::new();
        let ran = env.run(&root, workflow, wire.egress()).await;
        assert_eq!(ran.code, code, "{workflow}: {}", ran.all());
        assert!(
            wire.store_calls().is_empty(),
            "{workflow}: no Keychain call: {:?}",
            wire.store_calls()
        );
        for canary in [ANTHROPIC_CANARY, RESERVED_CANARY] {
            assert!(!ran.all().contains(canary), "{workflow}: {}", ran.all());
            assert!(
                !wire
                    .transport
                    .hops()
                    .iter()
                    .any(|h| h.headers.iter().any(|(_, v)| v.contains(canary))),
                "{workflow}: no canary on the wire"
            );
        }
        if workflow == "cloud" {
            assert!(
                // Story 4.18b: no person approved its destination.
                ran.err
                    .contains("a person has not approved that destination"),
                "{workflow}: {}",
                ran.all()
            );
            assert!(wire.hops().is_empty(), "{workflow}: {:?}", wire.hops());
        }
        for store in wire.stores.lock().unwrap().iter() {
            let words = match store.inner.get("anthropic") {
                Err(e) => e.to_string(),
                Ok(_) => panic!("{workflow}: the store a run is handed reads nothing"),
            };
            assert!(words.contains(NO_KEY_IN_RUNS), "{workflow}: {words}");
            let e = store
                .inner
                .exists("anthropic")
                .expect_err("exists refuses too");
            assert!(e.to_string().contains(NO_KEY_IN_RUNS), "{e}");
        }
        if code == 0 {
            assert!(
                !wire.stores.lock().unwrap().is_empty(),
                "{workflow}: the factory built a client"
            );
        }
    }
}

/// Row 46 (DR-193): the reserved local Accounts' stamp says keyless
/// (`keyed: false`) from both directories, which is true; a request for a
/// reserved Account that carries a credential reference is still refused
/// first (`credential_is_callers`, words unchanged), before any Keychain
/// read and with no hop.
#[tokio::test]
async fn reserved_stamps_say_keyless_and_credentials_stay_refused() {
    let env = env();
    for id in ["local-lmstudio", "local-ollama"] {
        let project = ProjectDirectory::for_accounts(&env.places)
            .account_stamp(id)
            .expect("a reserved Account is answered");
        assert!(!project.keyed, "ProjectDirectory: {id} is keyless");
        let local = LocalAccountsOnly::for_this_mac(&env.places)
            .account_stamp(id)
            .expect("a reserved Account is answered");
        assert!(!local.keyed, "LocalAccountsOnly: {id} is keyless");
        assert_eq!(project.endpoint, local.endpoint);
    }

    let store = Arc::new(Recording {
        inner: env.keychain.clone(),
        calls: Mutex::new(Vec::new()),
    });
    let transport = net::ScriptedTransport::new();
    let audit = CollectAudit::new();
    let client = am_net::NetEgress::with_seams(
        Arc::new(LocalAccountsOnly::for_this_mac(&env.places)),
        store.clone(),
        audit.clone(),
        am_net::Seams {
            resolver: net::ScriptedResolver::standard(),
            transport: transport.clone(),
            limits: net::roomy(),
        },
    );
    let mut request = HttpRequest::post_json(OLLAMA_CHAT, b"{}".to_vec());
    request.auth = Some(AuthRef {
        scheme: AuthScheme::Bearer,
        account_id: "local-ollama".into(),
    });
    request.caller = Some(Caller::Account {
        account: "local-ollama".into(),
        seat: Some("alpha".into()),
    });

    let refused = am_domain::EgressClient::send(&client, request)
        .await
        .err()
        .expect("refused");

    assert!(
        refused
            .to_string()
            .contains(am_net::NOT_THE_CALLERS_CREDENTIAL),
        "{refused}"
    );
    assert!(store.calls.lock().unwrap().is_empty(), "no Keychain call");
    assert!(transport.hops().is_empty(), "no hop");
    assert!(!refused.to_string().contains(RESERVED_CANARY));
    let events = audit.events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].action, "egress.blocked");
    assert_eq!(
        events[0].args.get("seat").map(String::as_str),
        Some("alpha")
    );
}
