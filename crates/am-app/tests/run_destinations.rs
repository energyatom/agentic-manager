//! Story 4.18b (AD-9, AD-12, AD-15 *Key use*, AD-16, AD-17; DR-093,
//! DR-100, DR-224, DR-236, DR-288, DR-205; owner, 2026-12-17): a run calls
//! a listed Account only when the project's record, written only by a
//! person's approval, holds that Account's destination as it is now; the
//! binary's factory reads the Keychain only for those Accounts. This lifts
//! `callable_before_4_18` behind the record.
//!
//! On stream copies of `fixtures/projects/thinking-local` (seat `beta` on
//! `anthropic › claude-haiku-5-5`, workflow `cloud`; seat `alpha` on
//! `local-ollama` with the fallbacks `local-lmstudio` and `anthropic`), the
//! company currency set to USD and the model priced in the copy.
//!
//! Pins (plan, Boundaries):
//!
//! ```text
//! am_app::cli::wired_providers_with_keys(egress: RunEgress, keychain: Arc<dyn SecretStore>)
//!     -> ProvidersFactory        // the binary's factory; the store a run's egress client
//!                                // is handed reads `keychain` only for Accounts whose
//!                                // recorded destination is theirs now
//! am_store::Writer::approve_grant_set_with_destinations(Actor, GrantApproval, Vec<ApprovedDestination>)
//! am_app::providers::off_this_mac(inner: Arc<dyn LlmProvider>) -> Arc<dyn LlmProvider>
//!     // (test-support) the guard on a listed Account off this Mac: a request
//!     // holding a file part is refused before anything is sent (DR-288)
//! ```
//!
//! Canary keys only (FakeSecretStore); no network, no real model.
//! Written before the change.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[path = "support/account_desk.rs"]
mod account_desk;
#[path = "support/first_load.rs"]
mod first_load;
use account_desk::accounts;
use am_app::cli::{AccountsContext, RunContext, RunEgress};
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_domain::net::EgressDirectory;
use am_domain::{
    AuditSink, CancelSignal, ChatRequest, EgressClient, EventSink, FilePart, Message, Part, Role,
    SecretError, SecretStore, SecretString, UntrustedData,
};
use am_store::{ApprovedDestination, GrantApproval, GrantReason};
use am_testkit::{FakeEgress, FakeLlm, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
use first_load::run;

#[path = "../../am-e2e/tests/trust/support/egress.rs"]
mod net_rig;

const ANTHROPIC_MESSAGES: &str = "https://api.anthropic.com/v1/messages";
const OLLAMA_CHAT: &str = "http://127.0.0.1:11434/api/chat";
const ANTHROPIC_CANARY: &str = "sk-ant-run-destinations-canary-9a4f";
const OTHER_CANARY: &str = "sk-run-destinations-other-canary-61bd";
const CLOCK: &str = "2026-12-17T09:00:00Z";
const PRICES: &str = "schema_version: 2\nupdated: 2026-11-25\nmodels:\n  - provider: anthropic\n    model: claude-haiku-5-5\n    input_usd_per_mtok: 0.1\n    output_usd_per_mtok: 0.5\n";

struct Env {
    dir: tempfile::TempDir,
    places: Places,
    keychain: Arc<FakeSecretStore>,
}

#[derive(Debug)]
struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl Ran {
    fn all(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }
    fn status(&self) -> Option<String> {
        self.out
            .lines()
            .find(|l| l.starts_with("run "))
            .and_then(|l| l.split_whitespace().nth(2))
            .map(str::to_string)
    }
}

struct No;

impl Prompt for No {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _q: &str) -> bool {
        false
    }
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

fn anthropic_at_443() -> ApprovedDestination {
    ApprovedDestination {
        account_id: "anthropic".into(),
        provider: "anthropic".into(),
        scheme: "https".into(),
        host: "api.anthropic.com".into(),
        port: 443,
        path: String::new(),
    }
}

impl Env {
    async fn accounts(&self, args: &[&str], typed: &[&str]) -> Ran {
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
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            secrets: self.keychain.clone(),
            egress: factory,
        };
        let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = accounts(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: format!("{}{}", String::from_utf8(err).unwrap(), term.shown()),
        }
    }

    async fn add_anthropic(&self) {
        let ran = self
            .accounts(
                &["add", "anthropic", "--provider", "anthropic"],
                &["anthropic", ANTHROPIC_CANARY],
            )
            .await;
        assert_eq!(ran.code, 0, "setup: {}", ran.all());
    }

    /// A stream copy of thinking-local, its currency USD and the cloud
    /// model priced.
    fn project(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        am_testkit::copy_tree(&am_testkit::fixture("projects/thinking-local"), &root);
        let company = root.join("company.yaml");
        let text = std::fs::read_to_string(&company).unwrap();
        std::fs::write(&company, text.replace("currency: EUR", "currency: USD")).unwrap();
        std::fs::create_dir_all(root.join("models")).unwrap();
        std::fs::write(root.join("models/prices.yaml"), PRICES).unwrap();
        root.canonicalize().unwrap()
    }

    /// Opens the copy once and approves its files as the owner, recording
    /// `destinations` (the test's own confirmation of a first load).
    fn approve(&self, root: &Path, destinations: Vec<ApprovedDestination>) {
        let req = OpenRequest {
            root: root.to_path_buf(),
            confirm_move: false,
            take_over: false,
        };
        let opened = open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &req,
            &mut No,
        )
        .expect("the copy opens");
        opened
            .store
            .writer()
            .approve_grant_set_with_destinations(
                am_domain::HumanActor::new("owner", "Owner").into(),
                GrantApproval {
                    reason: GrantReason::FirstLoad,
                    files: am_config::grant_files(root),
                    outside_edits: Vec::new(),
                    widened: Vec::new(),
                },
                destinations,
            )
            .expect("the owner approves");
    }

    async fn run(&self, root: &Path, workflow: &str, egress: RunEgress) -> Ran {
        self.run_with(root, workflow, egress, self.keychain.clone())
            .await
    }

    async fn run_with(
        &self,
        root: &Path,
        workflow: &str,
        egress: RunEgress,
        keychain: Arc<dyn SecretStore>,
    ) -> Ran {
        let ctx = RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: am_app::cli::wired_providers_with_keys(egress, keychain),
            clock: am_testkit::FakeClock::at(CLOCK),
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

/// What the factory handed each egress client: the store, kept.
#[derive(Default)]
struct Handed {
    stores: Mutex<Vec<Arc<dyn SecretStore>>>,
}

fn maker(client: Arc<dyn EgressClient>, handed: &Arc<Handed>) -> RunEgress {
    let handed = handed.clone();
    let client = am_testkit::Discovering::loaded(client);
    Arc::new(
        move |_directory: Arc<dyn EgressDirectory>,
              secrets: Arc<dyn SecretStore>,
              _audit: Arc<dyn AuditSink>| {
            handed.stores.lock().unwrap().push(secrets);
            client.clone()
        },
    )
}

/// A keychain that records each read and answers from `inner`.
struct Counting {
    inner: Arc<FakeSecretStore>,
    reads: Mutex<Vec<String>>,
}

impl SecretStore for Counting {
    fn exists(&self, account: &str) -> Result<bool, SecretError> {
        self.reads.lock().unwrap().push(format!("exists:{account}"));
        self.inner.exists(account)
    }
    fn get(&self, account: &str) -> Result<Option<SecretString>, SecretError> {
        self.reads.lock().unwrap().push(format!("get:{account}"));
        self.inner.get(account)
    }
    fn set(&self, account: &str, secret: SecretString) -> Result<(), SecretError> {
        self.inner.set(account, secret)
    }
    fn delete(&self, account: &str) -> Result<(), SecretError> {
        self.inner.delete(account)
    }
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        self.reads.lock().unwrap().push("list_names".into());
        self.inner.list_names()
    }
}

/// A keychain that refuses every read (DR-205).
struct Refusing;

impl SecretStore for Refusing {
    fn exists(&self, _account: &str) -> Result<bool, SecretError> {
        Err(SecretError::Store("the test keychain refuses".into()))
    }
    fn get(&self, _account: &str) -> Result<Option<SecretString>, SecretError> {
        Err(SecretError::Store("the test keychain refuses".into()))
    }
    fn set(&self, _account: &str, _secret: SecretString) -> Result<(), SecretError> {
        Err(SecretError::Store("the test keychain refuses".into()))
    }
    fn delete(&self, _account: &str) -> Result<(), SecretError> {
        Err(SecretError::Store("the test keychain refuses".into()))
    }
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        Err(SecretError::Store("the test keychain refuses".into()))
    }
}

/// With no recorded destination, a step on the cloud Account is refused
/// before any Keychain read or request, in words naming the destination
/// and Reload.
#[tokio::test]
async fn an_unrecorded_cloud_account_is_refused_before_any_key_or_request() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("unrecorded");
    env.approve(&root, Vec::new());
    let fake = FakeEgress::new();
    let handed = Arc::new(Handed::default());
    let keychain = Arc::new(Counting {
        inner: env.keychain.clone(),
        reads: Mutex::new(Vec::new()),
    });

    let ran = env
        .run_with(
            &root,
            "cloud",
            maker(fake.clone(), &handed),
            keychain.clone(),
        )
        .await;

    assert_ne!(ran.code, 0, "{}", ran.all());
    let all = ran.all();
    for word in [
        "anthropic",
        "api.anthropic.com:443",
        "has not approved",
        "Reload",
        "no key was read and nothing was sent",
    ] {
        assert!(all.contains(word), "{word}: {all}");
    }
    assert!(!all.contains("epic 4 story 18"), "{all}");
    assert!(fake.requests().is_empty(), "nothing sent");
    assert!(
        keychain.reads.lock().unwrap().is_empty(),
        "no Keychain read"
    );
}

/// With the destination recorded by the owner, the run calls the Account;
/// the store its egress client holds gives that Account's key and refuses
/// any other.
#[tokio::test]
async fn a_recorded_destination_lets_the_run_call_the_account_with_its_key_only() {
    let env = env();
    env.add_anthropic().await;
    env.keychain
        .set("other", SecretString::new(OTHER_CANARY.into()))
        .unwrap();
    let root = env.project("recorded");
    env.approve(&root, vec![anthropic_at_443()]);
    let fake = FakeEgress::new();
    fake.replay(ANTHROPIC_MESSAGES, "anthropic/c4_notes_txt.sse");
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "cloud", maker(fake.clone(), &handed)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(ran.status().as_deref(), Some("succeeded"), "{}", ran.all());
    let urls: Vec<String> = fake.requests().into_iter().map(|r| r.url).collect();
    assert_eq!(urls, vec![ANTHROPIC_MESSAGES.to_string()]);
    let stores = handed.stores.lock().unwrap();
    assert!(!stores.is_empty());
    for store in stores.iter() {
        let key = match store.get("anthropic") {
            Ok(Some(key)) => key,
            Ok(None) => panic!("the recorded Account's key is stored"),
            Err(e) => panic!("the recorded Account's key is read: {e}"),
        };
        assert_eq!(key.expose_secret(), ANTHROPIC_CANARY);
        let Err(refused) = store.get("other") else {
            panic!("an Account the run may not call is refused");
        };
        assert!(
            refused.to_string().contains("other"),
            "names the Account: {refused}"
        );
        assert!(
            store
                .set("anthropic", SecretString::new("x".into()))
                .is_err()
        );
        assert!(store.delete("anthropic").is_err());
        // Story 4.53 (AD-17): only `accounts list` lists the names.
        assert!(store.list_names().is_err());
    }
}

/// A keyless loopback Account's recorded destination that moved (another
/// port) holds the run, naming both.
#[tokio::test]
async fn a_moved_recorded_destination_holds_the_run() {
    let env = env();
    let ran = env
        .accounts(
            &[
                "add",
                "llama",
                "--provider",
                "openai-compatible",
                "--base-url",
                "http://127.0.0.1:8080/v1",
                "--no-key",
            ],
            &["llama"],
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let root = env.project("moved");
    let seat = root.join("seats/alpha.md");
    let text = std::fs::read_to_string(&seat).unwrap();
    std::fs::write(
        &seat,
        text.replace("account: local-ollama\n  model: qwen3.5:4b\nfallback:\n  - account: local-lmstudio\n    model: gpt-oss-20b\n  - account: anthropic\n    model: claude-haiku-5-5\n", "account: llama\n  model: llama-3\n"),
    )
    .unwrap();
    env.approve(
        &root,
        vec![ApprovedDestination {
            account_id: "llama".into(),
            provider: "openai-compatible".into(),
            scheme: "http".into(),
            host: "127.0.0.1".into(),
            port: 8080,
            path: "/v1".into(),
        }],
    );
    let ran = env
        .accounts(
            &["change", "llama", "--base-url", "http://127.0.0.1:8081/v1"],
            &["llama", "yes"],
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let fake = FakeEgress::new();
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "hello", maker(fake.clone(), &handed)).await;

    assert_ne!(ran.code, 0, "{}", ran.all());
    let all = ran.all();
    for word in ["llama", "127.0.0.1:8080", "127.0.0.1:8081", "Reload"] {
        assert!(all.contains(word), "{word}: {all}");
    }
    assert!(fake.requests().is_empty(), "nothing sent");
    // Story 4.55: this list names the dialog's button too.
    let reloader = env.reloader(&root);
    let dialog = reloader.check().unwrap_or_else(|r| panic!("{}", r.words));
    assert_eq!(dialog.widenings.len(), 1, "{:?}", dialog.widenings);
    let line = format!("{HOLD_LINE}: click 'Yes, allow this access'");
    assert!(all.contains(&line), "{all}");
    let hold = reloader.hold().unwrap();
    assert!(hold.words.contains(&line), "{}", hold.words);
}

/// DR-236: a seat whose model runs on this Mac never falls back to one off
/// it, even a recorded one: the cloud fallback is left out with a note.
#[tokio::test]
async fn a_local_primary_never_falls_back_to_a_recorded_cloud_account() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("fallback");
    env.approve(&root, vec![anthropic_at_443()]);
    let fake = FakeEgress::new();
    fake.replay(OLLAMA_CHAT, "ollama/chat_native_plain.ndjson");
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "hello", maker(fake.clone(), &handed)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let all = ran.all();
    let note = all
        .lines()
        .find(|l| l.contains("claude-haiku-5-5") && l.contains("left out"))
        .unwrap_or_else(|| panic!("no note on the cloud fallback: {all}"));
    assert!(note.contains("on this Mac"), "{note}");
    assert!(!note.contains("epic 4 story 18"), "{note}");
}

/// DR-205: with the destination recorded and the Keychain refusing, the
/// run names the Keychain and sends nothing to the Account.
#[tokio::test]
async fn a_keychain_refusal_is_named_and_nothing_is_sent() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("keychain");
    env.approve(&root, vec![anthropic_at_443()]);
    let transport = net_rig::ScriptedTransport::new();
    let resolver = net_rig::ScriptedResolver::standard();
    let egress: RunEgress = {
        let (transport, resolver) = (transport.clone(), resolver.clone());
        Arc::new(
            move |directory: Arc<dyn EgressDirectory>,
                  secrets: Arc<dyn SecretStore>,
                  audit: Arc<dyn AuditSink>| {
                Arc::new(am_net::NetEgress::with_seams(
                    directory,
                    secrets,
                    audit,
                    am_net::Seams {
                        resolver: resolver.clone(),
                        transport: transport.clone(),
                        limits: net_rig::roomy(),
                    },
                )) as Arc<dyn EgressClient>
            },
        )
    };

    let ran = env
        .run_with(&root, "cloud", egress, Arc::new(Refusing))
        .await;

    let all = ran.all();
    assert_ne!(ran.status().as_deref(), Some("succeeded"), "{all}");
    assert!(
        all.contains("the Keychain did not give the key"),
        "the Keychain is named: {all}"
    );
    let hops: Vec<String> = transport.hops().into_iter().map(|h| h.url).collect();
    assert!(
        !hops.iter().any(|u| u.contains("api.anthropic.com")),
        "nothing went to the Account: {hops:?}"
    );
}

fn request(parts: Vec<Part>) -> ChatRequest {
    ChatRequest {
        model: "claude-haiku-5-5".into(),
        system: Vec::new(),
        messages: vec![Message {
            role: Role::User,
            parts,
        }],
        tools: Vec::new(),
        max_output_tokens: 64,
        context_window: am_domain::CheckedWindow::no_window_checked(),
    }
}

struct NoCancel;
impl CancelSignal for NoCancel {
    fn is_cancelled(&self) -> bool {
        false
    }
    fn cancelled(&self) -> am_domain::BoxFuture<()> {
        Box::pin(std::future::pending())
    }
}

struct NoEvents;
impl EventSink for NoEvents {
    fn on_event(&self, _event: am_domain::StreamEvent) {}
}

/// DR-288: until epic 12's folder two-step, a request holding a file part
/// never reaches a listed Account off this Mac; zero bytes are sent.
#[tokio::test]
async fn a_file_part_never_reaches_an_account_off_this_mac() {
    let inner = Arc::new(FakeLlm::new(vec![am_testkit::ScriptedTurn::text("ok")]));
    let guarded = am_app::providers::off_this_mac(inner.clone());
    let file = UntrustedData::file(
        "report.pdf",
        FilePart {
            name: "report.pdf".into(),
            media_type: "application/pdf".into(),
            bytes: b"%PDF-1.4 canary".to_vec(),
        },
    );
    let with_file = request(vec![Part::Untrusted(file)]);
    let refused = guarded
        .check_file_parts(&with_file)
        .expect_err("a file part is refused");
    assert!(refused.to_string().contains("report.pdf"), "{refused}");
    assert!(refused.to_string().contains("off this Mac"), "{refused}");
    let streamed = guarded
        .stream(with_file, Arc::new(NoCancel), Arc::new(NoEvents))
        .await;
    assert!(streamed.is_err(), "the stream refuses too");
    assert_eq!(inner.calls(), 0, "nothing reached the provider");

    let plain = request(vec![Part::Untrusted(UntrustedData::text("note", "hello"))]);
    guarded
        .check_file_parts(&plain)
        .expect("no file part passes");
    assert!(guarded.reports_off_this_mac("claude-haiku-5-5"));
}

const TENANT_CANARY: &str = "sk-run-destinations-tenant-canary-c03e";
const TENANT_A: &str = "https://models.example.test/tenantA/v1";
const TENANT_B: &str = "https://models.example.test/tenantB/v1";

impl Env {
    /// The project's store, as the run opens it.
    fn db(&self, root: &Path) -> PathBuf {
        let id = am_config::read_company(root)
            .unwrap()
            .project_id
            .expect("the project was opened once");
        self.places.base.project(&id).state_db()
    }

    /// Seat `beta` (workflow `cloud`) on `account` › `model`.
    fn seat_beta_on(&self, root: &Path, account: &str, model: &str) {
        let seat = root.join("seats/beta.md");
        let text = std::fs::read_to_string(&seat).unwrap();
        let moved = text.replace(
            "account: anthropic\n  model: claude-haiku-5-5",
            &format!("account: {account}\n  model: {model}"),
        );
        assert_ne!(moved, text, "setup: the seat names its model");
        std::fs::write(&seat, moved).unwrap();
    }
}

/// Review round 1 of PR 217 (item 1; DR-100): a keyed https Account moved
/// by its base URL's path only (`/tenantA/v1` to `/tenantB/v1`, the same
/// host and port) holds the run, naming both paths and Reload; no key is
/// read and nothing is sent.
#[tokio::test]
async fn a_keyed_account_moved_by_its_path_only_holds_the_run() {
    let env = env();
    let ran = env
        .accounts(
            &[
                "add",
                "tenant",
                "--provider",
                "openai-compatible",
                "--base-url",
                TENANT_A,
            ],
            &["tenant", TENANT_CANARY],
        )
        .await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
    let root = env.project("path-moved");
    env.seat_beta_on(&root, "tenant", "m1");
    env.approve(
        &root,
        vec![ApprovedDestination {
            account_id: "tenant".into(),
            provider: "openai-compatible".into(),
            scheme: "https".into(),
            host: "models.example.test".into(),
            port: 443,
            path: "/tenantA/v1".into(),
        }],
    );
    let ran = env
        .accounts(
            &["change", "tenant", "--base-url", TENANT_B],
            &["tenant", "yes"],
        )
        .await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
    let fake = FakeEgress::new();
    let handed = Arc::new(Handed::default());
    let keychain = Arc::new(Counting {
        inner: env.keychain.clone(),
        reads: Mutex::new(Vec::new()),
    });

    let ran = env
        .run_with(
            &root,
            "cloud",
            maker(fake.clone(), &handed),
            keychain.clone(),
        )
        .await;

    assert_ne!(ran.code, 0, "{}", ran.all());
    let all = ran.all();
    for word in [
        "tenant",
        "models.example.test:443/tenantA/v1",
        "models.example.test:443/tenantB/v1",
        "Reload",
    ] {
        assert!(all.contains(word), "{word}: {all}");
    }
    assert!(fake.requests().is_empty(), "nothing sent");
    assert!(
        keychain.reads.lock().unwrap().is_empty(),
        "no Keychain read"
    );
}

/// Review round 1 of PR 217 (item 9): on a project whose latest approved
/// version comes from before the destination record (its
/// `destinations_sha256` NULL), a start that would use a cloud Account is
/// held, in words naming the Account, its destination, the missing record
/// and Reload; no key is read and nothing is sent.
#[tokio::test]
async fn a_version_with_no_destination_record_holds_a_start_on_a_cloud_account() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("no-record");
    env.approve(&root, Vec::new());
    // The latest version as an older app wrote it: no destination hash.
    let c = rusqlite::Connection::open(env.db(&root)).unwrap();
    c.execute(
        "INSERT INTO approved_grant_sets (version, approved_at, actor, reason, hash, destinations_sha256) SELECT 2, approved_at, actor, reason, hash, NULL FROM approved_grant_sets WHERE version = 1",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO approved_grant_files (version, path, bytes) SELECT 2, path, bytes FROM approved_grant_files WHERE version = 1",
        [],
    )
    .unwrap();
    drop(c);
    let fake = FakeEgress::new();
    let handed = Arc::new(Handed::default());
    let keychain = Arc::new(Counting {
        inner: env.keychain.clone(),
        reads: Mutex::new(Vec::new()),
    });

    let ran = env
        .run_with(
            &root,
            "cloud",
            maker(fake.clone(), &handed),
            keychain.clone(),
        )
        .await;

    assert_ne!(ran.code, 0, "{}", ran.all());
    let all = ran.all();
    for word in [
        "before the app recorded where its Accounts send their calls",
        "the Account anthropic",
        "anthropic at https://api.anthropic.com:443",
        "Reload",
    ] {
        assert!(all.contains(word), "{word}: {all}");
    }
    assert!(
        !all.contains("has not approved that destination"),
        "held at the start, not refused per step: {all}"
    );
    // Story 4.55: this list names the dialog's button too.
    let reloader = env.reloader(&root);
    let dialog = reloader.check().unwrap_or_else(|r| panic!("{}", r.words));
    assert_eq!(dialog.widenings.len(), 1, "{:?}", dialog.widenings);
    assert!(
        all.contains(&format!("{HOLD_LINE}: click 'Yes, allow this access'")),
        "{all}"
    );
    assert!(fake.requests().is_empty(), "nothing sent");
    assert!(
        keychain.reads.lock().unwrap().is_empty(),
        "no Keychain read"
    );
}

/// Review round 1 of PR 217 (item 2; DR-288): a planned run on a recorded
/// cloud Account, its step handed a file part (the test-support seam
/// `am_app::providers::testing::with_inputs`), never sends it: the step's
/// provider, as `plan_of` wraps it, refuses before any request.
#[tokio::test]
async fn a_planned_run_on_a_recorded_cloud_account_never_sends_a_file_part() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("file-part");
    env.approve(&root, vec![anthropic_at_443()]);
    let fake = FakeEgress::new();
    fake.replay(ANTHROPIC_MESSAGES, "anthropic/c4_notes_txt.sse");
    let handed = Arc::new(Handed::default());
    let file = UntrustedData::file(
        "report.pdf",
        FilePart {
            name: "report.pdf".into(),
            media_type: "application/pdf".into(),
            bytes: b"%PDF-1.4 canary".to_vec(),
        },
    );

    let ran = am_app::providers::testing::with_inputs(
        vec![("only".to_string(), file.clone())],
        env.run(&root, "cloud", maker(fake.clone(), &handed)),
    )
    .await;

    let all = ran.all();
    assert_ne!(ran.status().as_deref(), Some("succeeded"), "{all}");
    assert!(
        all.contains("cannot read a file part") && all.contains("nothing was sent"),
        "the step's refusal: {all}"
    );
    assert!(
        fake.requests().is_empty(),
        "nothing was sent: {:?}",
        fake.requests()
            .into_iter()
            .map(|r| r.url)
            .collect::<Vec<_>>()
    );

    // Review round 2 of PR 217 (L2): the refusal is the off-Mac guard's,
    // not the adapter's own file check. The step's adapter, built as the
    // run builds it (the project's file facts on the Anthropic adapter),
    // takes this file; only the guard refuses it, naming the file and
    // "off this Mac", and it reports its calls off this Mac.
    let snapshot = am_config::load(&root)
        .unwrap()
        .snapshot
        .expect("the project loads");
    let adapter: Arc<dyn am_domain::LlmProvider> = Arc::new(
        am_app::providers::file_inputs_policy("anthropic", snapshot.capabilities())
            .apply_anthropic(am_providers::AnthropicProvider::new(
                FakeEgress::new() as Arc<dyn EgressClient>,
                "anthropic",
            )),
    );
    let with_file = request(vec![Part::Untrusted(file)]);
    adapter
        .check_file_parts(&with_file)
        .expect("the adapter alone takes this PDF, so it is not what refused it");
    let guarded = am_app::providers::off_this_mac(adapter);
    let refused = guarded
        .check_file_parts(&with_file)
        .expect_err("the guard refuses it");
    let words = match &refused {
        am_domain::ProviderError::Unsupported { message, .. } => message.clone(),
        other => panic!("a worded refusal: {other}"),
    };
    assert!(words.contains("report.pdf"), "{words}");
    assert!(words.contains("off this Mac"), "{words}");
    assert!(guarded.reports_off_this_mac("claude-haiku-5-5"));
}

/// Review round 1 of PR 217 (items 1 and 3): a keyed cloud Account the
/// record holds is in the run's allowed keys; once `agentic accounts
/// change` moves it (by its base URL's path alone), the next run's store
/// refuses its key, while the recorded Account the run calls keeps its
/// own.
#[tokio::test]
async fn a_keyed_account_whose_recorded_destination_moved_loses_its_key() {
    let env = env();
    env.add_anthropic().await;
    let ran = env
        .accounts(
            &[
                "add",
                "tenant",
                "--provider",
                "openai-compatible",
                "--base-url",
                TENANT_A,
            ],
            &["tenant", TENANT_CANARY],
        )
        .await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
    let root = env.project("keys");
    env.approve(
        &root,
        vec![
            anthropic_at_443(),
            ApprovedDestination {
                account_id: "tenant".into(),
                provider: "openai-compatible".into(),
                scheme: "https".into(),
                host: "models.example.test".into(),
                port: 443,
                path: "/tenantA/v1".into(),
            },
        ],
    );
    let keys_of_a_run = |handed: &Arc<Handed>| {
        let stores = handed.stores.lock().unwrap();
        assert!(!stores.is_empty(), "the run built its client");
        stores
            .iter()
            .map(|s| {
                let read = |id: &str| match s.get(id) {
                    Ok(Some(key)) => Some(key.expose_secret().to_string()),
                    Ok(None) => panic!("{id}: the key is stored"),
                    Err(_) => None,
                };
                (read("anthropic"), read("tenant"))
            })
            .collect::<Vec<_>>()
    };

    let fake = FakeEgress::new();
    fake.replay(ANTHROPIC_MESSAGES, "anthropic/c4_notes_txt.sse");
    let handed = Arc::new(Handed::default());
    let ran = env.run(&root, "cloud", maker(fake.clone(), &handed)).await;
    assert_eq!(ran.status().as_deref(), Some("succeeded"), "{}", ran.all());
    for (anthropic, tenant) in keys_of_a_run(&handed) {
        assert_eq!(anthropic.as_deref(), Some(ANTHROPIC_CANARY));
        assert_eq!(
            tenant.as_deref(),
            Some(TENANT_CANARY),
            "recorded as it is now: its key may be read"
        );
    }

    let ran = env
        .accounts(
            &["change", "tenant", "--base-url", TENANT_B],
            &["tenant", "yes"],
        )
        .await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
    let fake = FakeEgress::new();
    fake.replay(ANTHROPIC_MESSAGES, "anthropic/c4_notes_txt.sse");
    let handed = Arc::new(Handed::default());
    let ran = env.run(&root, "cloud", maker(fake.clone(), &handed)).await;
    assert_eq!(ran.status().as_deref(), Some("succeeded"), "{}", ran.all());
    for (anthropic, tenant) in keys_of_a_run(&handed) {
        assert_eq!(anthropic.as_deref(), Some(ANTHROPIC_CANARY));
        assert_eq!(tenant, None, "moved by its path: its key is never read");
    }
}

const GATEWAY_TOKEN: &str = "gwtok9f3a7c21b8e4d6058aa17";

/// Review round 2 of PR 217 (L1): a base URL whose path could hold a
/// gateway token is refused at `agentic accounts add`, and, hand-written
/// into this Mac's Accounts file, refuses the run naming the file and its
/// line; neither repeats the path, and nothing is recorded, read or sent.
#[tokio::test]
async fn a_base_url_path_holding_a_token_is_refused_and_never_repeated() {
    let env = env();
    let tokened = format!("https://models.example.test/{GATEWAY_TOKEN}/v1");
    let ran = env
        .accounts(
            &[
                "add",
                "tenant",
                "--provider",
                "openai-compatible",
                "--base-url",
                &tokened,
            ],
            &["tenant", TENANT_CANARY],
        )
        .await;
    assert_ne!(ran.code, 0, "refused: {}", ran.all());
    assert!(!ran.all().contains(GATEWAY_TOKEN), "{}", ran.all());
    assert!(ran.all().contains("path"), "{}", ran.all());

    let ran = env
        .accounts(
            &[
                "add",
                "tenant",
                "--provider",
                "openai-compatible",
                "--base-url",
                TENANT_A,
            ],
            &["tenant", TENANT_CANARY],
        )
        .await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
    let file = env.places.user.accounts_file();
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace(TENANT_A, &tokened)).unwrap();
    let root = env.project("token-path");
    env.seat_beta_on(&root, "tenant", "m1");
    env.approve(&root, Vec::new());
    let fake = FakeEgress::new();
    let handed = Arc::new(Handed::default());
    let keychain = Arc::new(Counting {
        inner: env.keychain.clone(),
        reads: Mutex::new(Vec::new()),
    });

    let ran = env
        .run_with(
            &root,
            "cloud",
            maker(fake.clone(), &handed),
            keychain.clone(),
        )
        .await;

    assert_ne!(ran.code, 0, "{}", ran.all());
    let all = ran.all();
    assert!(!all.contains(GATEWAY_TOKEN), "never repeated: {all}");
    assert!(
        all.contains("accounts.yaml:"),
        "names the file and line: {all}"
    );
    assert!(all.contains("base_url"), "{all}");
    assert!(fake.requests().is_empty(), "nothing sent");
    assert!(
        keychain.reads.lock().unwrap().is_empty(),
        "no Keychain read"
    );
    let recorded = am_store::Reader::open(&env.db(&root))
        .unwrap()
        .approved_destinations()
        .unwrap();
    assert!(recorded.is_empty(), "nothing recorded: {recorded:?}");
}

/// Story 4.18c (PR 217 Q13): a run journals the base URL path of each
/// Account it may call, as the approval record holds it.
#[tokio::test]
async fn a_run_journals_the_path_of_its_accounts_destination() {
    let env = env();
    let ran = env
        .accounts(
            &[
                "add",
                "tenant",
                "--provider",
                "openai-compatible",
                "--base-url",
                TENANT_A,
            ],
            &["tenant", TENANT_CANARY],
        )
        .await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
    let root = env.project("journal-path");
    std::fs::write(
        root.join("models/prices.yaml"),
        format!("{PRICES}  - provider: openai-compatible\n    model: m1\n    input_usd_per_mtok: 0.1\n    output_usd_per_mtok: 0.5\n"),
    )
    .unwrap();
    env.seat_beta_on(&root, "tenant", "m1");
    env.approve(
        &root,
        vec![ApprovedDestination {
            account_id: "tenant".into(),
            provider: "openai-compatible".into(),
            scheme: "https".into(),
            host: "models.example.test".into(),
            port: 443,
            path: "/tenantA/v1".into(),
        }],
    );
    let fake = FakeEgress::new();
    let handed = Arc::new(Handed::default());

    let ran = env.run(&root, "cloud", maker(fake.clone(), &handed)).await;

    let run_id = ran
        .out
        .lines()
        .find(|l| l.starts_with("run "))
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or_else(|| panic!("a run was created: {}", ran.all()))
        .to_string();
    let journaled = am_store::Reader::open(&env.db(&root))
        .unwrap()
        .run_destinations(&run_id)
        .unwrap();
    let tenant = journaled
        .iter()
        .find(|d| d.account_id == "tenant")
        .unwrap_or_else(|| panic!("tenant journaled: {journaled:?}"));
    assert_eq!(tenant.path, "/tenantA/v1");
    assert_eq!(tenant.host, "models.example.test");
}

/// A reloader whose hold says not held on its first read and held after:
/// an outside edit lands between the fresh hold and the close.
struct EditedMidSettle {
    reads: std::sync::atomic::AtomicUsize,
}

impl am_server::ConfigReloader for EditedMidSettle {
    fn check(&self) -> Result<am_server::ReloadPreview, am_server::ReloadRefusal> {
        unreachable!("settling never checks")
    }
    fn reload(
        &self,
        _by: am_domain::Actor,
        _files_hash: &str,
        _shown: &[am_domain::widening::Widening],
        _typed_source_ids: &[String],
    ) -> Result<am_api::ConfigReloadedDto, am_server::ReloadRefusal> {
        unreachable!("settling never reloads")
    }
    fn hold(&self) -> Result<am_api::ConfigHoldDto, String> {
        let n = self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(am_api::ConfigHoldDto {
            held: n > 0,
            first_load: false,
            widenings: Vec::new(),
            changed_files: Vec::new(),
            words: if n > 0 {
                "held: an edit landed after the check".into()
            } else {
                "Nothing is held".into()
            },
        })
    }
}

/// Verify of 27de355 (LOW 1): an outside edit landing between the fresh
/// hold that says not held and the close leaves a hold notice open (the
/// close is checked again after it is written, and the hold raised).
#[test]
fn an_edit_between_the_check_and_the_close_leaves_the_notice_open() {
    let dir = tempfile::tempdir().unwrap();
    let store = am_store::Store::open(&dir.path().join("state.db")).unwrap();
    am_app::grant_hold::notice_hold(&store, "held: before the Reload").unwrap();
    let reloader = EditedMidSettle {
        reads: std::sync::atomic::AtomicUsize::new(0),
    };
    am_app::grant_hold::settle_hold_notice(
        &reloader,
        &store,
        am_domain::HumanActor::new("owner", "Owner").into(),
    );
    let open: Vec<_> = store
        .reader()
        .unwrap()
        .open_notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == am_store::NOTICE_CONFIG_HELD)
        .collect();
    assert_eq!(
        open.len(),
        1,
        "the hold that stands keeps a notice: {open:?}"
    );
    assert!(
        matches!(open[0].detail.content(), am_domain::UntrustedContent::Text(t) if t.contains("an edit landed")),
        "{:?}",
        open[0].detail
    );
}

const HOLD_LINE: &str = "Review it in the app (Reload) before anything runs";

impl Env {
    /// The app's reloader over the project: what `agentic serve` says at
    /// startup, and what the confirmation dialog lists.
    fn reloader(&self, root: &Path) -> Arc<dyn am_server::ConfigReloader> {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        let store = Arc::new(am_store::Store::open(&self.db(root)).unwrap());
        am_app::grant_hold::reloader(&self.places, root, store, &id)
    }

    /// `agentic run cloud`, its words.
    async fn held_run(&self, root: &Path) -> String {
        let handed = Arc::new(Handed::default());
        let ran = self
            .run(root, "cloud", maker(FakeEgress::new(), &handed))
            .await;
        assert_ne!(ran.code, 0, "{}", ran.all());
        assert_eq!(ran.status(), None, "no run: {}", ran.all());
        ran.err
    }
}

/// Seat `beta` given `lines` at the top of its front matter by hand.
fn widen_beta(root: &Path, lines: &str) {
    let seat = root.join("seats/beta.md");
    let text = std::fs::read_to_string(&seat).unwrap();
    std::fs::write(&seat, text.replacen("---\n", &format!("---\n{lines}"), 1)).unwrap();
}

/// Story 4.55 (DR-431; AD-16): a hold that lists its changes names the
/// dialog's button, with the number the dialog shows for the same hold
/// (the web's `confirmLabel`), in `agentic run`'s refusal and in the hold
/// `agentic serve` prints. The dialog also lists an Account destination
/// not recorded yet, which the hold's own list does not, so its number
/// decides.
#[tokio::test]
async fn a_hold_that_lists_its_changes_names_the_dialogs_button() {
    const ONE_HOST: &str = "allowed_hosts:\n  - a.example.org\n";
    const THREE_HOSTS: &str =
        "allowed_hosts:\n  - a.example.org\n  - b.example.org\n  - c.example.org\n";
    for (name, recorded, lines, count, button) in [
        ("three", true, THREE_HOSTS, 3, "Yes, apply all 3"),
        ("one", true, ONE_HOST, 1, "Yes, allow this access"),
        ("unrecorded", false, ONE_HOST, 2, "Yes, apply all 2"),
    ] {
        let env = env();
        env.add_anthropic().await;
        let root = env.project(name);
        let destinations = if recorded {
            vec![anthropic_at_443()]
        } else {
            Vec::new()
        };
        env.approve(&root, destinations);
        widen_beta(&root, lines);

        let said = env.held_run(&root).await;

        let reloader = env.reloader(&root);
        let dialog = reloader.check().unwrap_or_else(|r| panic!("{}", r.words));
        assert_eq!(dialog.widenings.len(), count, "{name}: the dialog's list");
        let line = format!("{HOLD_LINE}: click '{button}'");
        assert!(
            said.contains(&format!("{line}. No run was started")),
            "{name}: {said}"
        );
        let hold = reloader.hold().unwrap();
        assert!(hold.held, "{name}: {hold:?}");
        assert!(hold.words.contains(&line), "{name}: {}", hold.words);
    }
}

/// The project's latest approved version as an older app wrote it: the same
/// files, no destination record (`destinations_sha256` NULL).
fn drop_destination_record(db: &Path) {
    let c = rusqlite::Connection::open(db).unwrap();
    for sql in [
        "INSERT INTO approved_grant_sets (version, approved_at, actor, reason, hash, destinations_sha256) SELECT 2, approved_at, actor, reason, hash, NULL FROM approved_grant_sets WHERE version = 1",
        "INSERT INTO approved_grant_files (version, path, bytes) SELECT 2, path, bytes FROM approved_grant_files WHERE version = 1",
    ] {
        c.execute(sql, []).unwrap();
    }
}

/// Story 5.28 (DR-440; AD-16): a hold lists exactly what the confirmation
/// dialog lists for the same files, a waiting Account destination included,
/// so the hold page can offer Review with the dialog's number.
#[tokio::test]
async fn a_hold_lists_what_the_dialog_lists() {
    const ONE_HOST: &str = "allowed_hosts:\n  - a.example.org\n";
    let moved = ApprovedDestination {
        host: "old.example.com".into(),
        ..anthropic_at_443()
    };
    for (name, recorded, no_record, lines, count) in [
        ("not-recorded", vec![anthropic_at_443()], true, "", 1),
        ("moved", vec![moved.clone()], false, "", 1),
        ("moved-and-host", vec![moved], false, ONE_HOST, 2),
        ("host-and-unrecorded", Vec::new(), false, ONE_HOST, 2),
    ] {
        let env = env();
        env.add_anthropic().await;
        let root = env.project(name);
        env.approve(&root, recorded);
        if no_record {
            drop_destination_record(&env.db(&root));
        }
        widen_beta(&root, lines);

        let reloader = env.reloader(&root);
        let dialog = reloader.check().unwrap_or_else(|r| panic!("{}", r.words));
        let hold = reloader.hold().unwrap();

        assert!(hold.held && !hold.first_load, "{name}: {hold:?}");
        let asked: Vec<&str> = dialog
            .widenings
            .iter()
            .map(|w| w.sentence.as_str())
            .collect();
        let listed: Vec<&str> = hold.widenings.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(listed, asked, "{name}");
        assert_eq!(listed.len(), count, "{name}: {listed:?}");
        assert!(
            listed
                .iter()
                .any(|t| t.contains("Account anthropic") && t.contains("api.anthropic.com")),
            "{name}: {listed:?}"
        );
        assert!(hold.widenings.iter().all(|w| w.untrusted), "{name}");
    }
}

/// Story 5.28 (its review): an outside change that widens nothing holds the
/// project by itself; when an unrecorded destination waits beside it, the
/// hold lists it, as the dialog does.
#[tokio::test]
async fn an_outside_change_beside_an_unrecorded_destination_lists_it() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("outside");
    env.approve(&root, Vec::new());
    let store = am_store::Store::open(&env.db(&root)).unwrap();
    let history = Arc::new(am_store::StoreConfigHistory::new(&store).unwrap());
    am_config::ConfigWriter::open(&root, history)
        .unwrap()
        .apply(
            am_domain::HumanActor::new("owner", "Owner").into(),
            am_config::ConfigEdit {
                file: "seats/beta.md".into(),
                ops: vec![am_config::EditOp::Set {
                    path: vec!["description".into()],
                    value: serde_json::json!("Answers in one line"),
                }],
                body: None,
            },
        )
        .expect("the app's own edit");
    let reloader = env.reloader(&root);
    assert!(!reloader.hold().unwrap().held, "nothing holds yet");
    let seat = root.join("seats/beta.md");
    let text = std::fs::read_to_string(&seat).unwrap();
    std::fs::write(&seat, text.replace("in one line", "briefly")).unwrap();

    let hold = reloader.hold().unwrap();

    assert!(hold.held, "{hold:?}");
    assert!(
        hold.words.contains("changed on disk outside the app"),
        "{}",
        hold.words
    );
    let dialog = reloader.check().unwrap_or_else(|r| panic!("{}", r.words));
    assert_eq!(dialog.widenings.len(), 1, "{:?}", dialog.widenings);
    let listed: Vec<&str> = hold.widenings.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(listed, [dialog.widenings[0].sentence.as_str()]);
}

/// Story 5.28: a hold whose destination record cannot be trusted, or whose
/// Reload is refused (here a `project_id` changed on disk), lists no
/// destination, because no confirmation clears it.
#[tokio::test]
async fn a_destination_hold_no_confirmation_clears_lists_nothing() {
    for name in ["spoiled", "other-id"] {
        let env = env();
        env.add_anthropic().await;
        let root = env.project(name);
        env.approve(&root, vec![anthropic_at_443()]);
        let reloader = env.reloader(&root);
        let db = env.db(&root);
        if name == "spoiled" {
            let c = rusqlite::Connection::open(&db).unwrap();
            c.execute(
                "INSERT INTO approved_destinations (version, account_id, provider, scheme, host, port, path) VALUES (1, 'extra', 'openai-compatible', 'https', 'api.example.net', 443, '')",
                [],
            )
            .unwrap();
        } else {
            let id = am_config::read_company(&root).unwrap().project_id.unwrap();
            let company = root.join("company.yaml");
            let text = std::fs::read_to_string(&company).unwrap();
            let other = "019a0000-0000-7000-8000-000000000001";
            std::fs::write(&company, text.replace(&id.to_string(), other)).unwrap();
            drop_destination_record(&db);
            assert!(reloader.check().is_err(), "the Reload is refused");
        }

        let hold = reloader.hold().unwrap();

        assert!(hold.held, "{name}: {hold:?}");
        assert!(hold.widenings.is_empty(), "{name}: {hold:?}");
        assert!(!hold.words.contains("click"), "{name}: {}", hold.words);
    }
}

/// Story 4.55: a first load that waits (the owner's own check) names the
/// button too.
#[tokio::test]
async fn a_first_load_names_the_dialogs_button() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("first");
    let req = OpenRequest {
        root: root.clone(),
        confirm_move: false,
        take_over: false,
    };
    drop(
        open_project(
            &env.places,
            &FakeProjectIdentity::new("Test Mac"),
            &req,
            &mut No,
        )
        .expect("the copy opens"),
    );

    let reloader = env.reloader(&root);
    let dialog = reloader.check().unwrap_or_else(|r| panic!("{}", r.words));
    let count = dialog.widenings.len();
    assert!(count > 1, "{:?}", dialog.widenings);
    let hold = reloader.hold().unwrap();
    assert!(hold.held && hold.first_load, "{hold:?}");
    assert!(
        hold.words
            .contains(&format!("{HOLD_LINE}: click 'Yes, apply all {count}'")),
        "{}",
        hold.words
    );
}

/// Story 4.55: a hold whose record cannot be read lists no change, so its
/// words are as before and name no button.
#[tokio::test]
async fn a_hold_whose_record_cannot_be_read_names_no_button() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("unreadable");
    env.approve(&root, vec![anthropic_at_443()]);
    widen_beta(&root, "allowed_hosts:\n  - a.example.org\n");
    let c = rusqlite::Connection::open(env.db(&root)).unwrap();
    // The table is append-only: a next version whose hash is not its files'.
    c.execute(
        "INSERT INTO approved_grant_sets (version, approved_at, actor, reason, hash, destinations_sha256) SELECT 2, approved_at, actor, reason, printf('%064d', 0), destinations_sha256 FROM approved_grant_sets WHERE version = 1",
        [],
    )
    .unwrap();
    drop(c);

    let said = env.held_run(&root).await;

    assert!(said.contains("cannot be trusted"), "{said}");
    assert!(
        said.contains(&format!("{HOLD_LINE}. No run was started")),
        "{said}"
    );
    let hold = env.reloader(&root).hold().unwrap();
    assert!(hold.held, "{hold:?}");
    assert!(hold.words.contains(HOLD_LINE), "{}", hold.words);
    // Story 5.28: with no approved files to compare with, no file is named.
    assert!(hold.changed_files.is_empty(), "{hold:?}");
    for words in [&said, &hold.words] {
        assert!(
            !words.contains("click") && !words.contains("Yes, "),
            "{words}"
        );
    }
}

/// Story 4.55 (its review, finding 1): the Reload refuses a project whose
/// `project_id` changed on disk, so no dialog opens; the Inbox's pin check
/// and the startup line name no button for it.
#[tokio::test]
async fn a_hold_whose_reload_is_refused_names_no_button() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("other-id");
    env.approve(&root, vec![anthropic_at_443()]);
    let id = am_config::read_company(&root).unwrap().project_id.unwrap();
    let reloader = env.reloader(&root);
    let store = am_store::Store::open(&env.db(&root)).unwrap();
    let pin = am_app::serving::pin_check(&env.places, &root, &store);
    widen_beta(&root, "allowed_hosts:\n  - a.example.org\n");
    let company = root.join("company.yaml");
    let text = std::fs::read_to_string(&company).unwrap();
    let other = "019a0000-0000-7000-8000-000000000001";
    std::fs::write(&company, text.replace(&id.to_string(), other)).unwrap();
    assert!(reloader.check().is_err(), "the Reload is refused");

    let pinned = pin.current_snapshot().expect_err("held");
    let hold = reloader.hold().unwrap();

    assert!(hold.held, "{hold:?}");
    assert!(pinned.contains(HOLD_LINE), "{pinned}");
    for words in [&pinned, &hold.words] {
        assert!(!words.contains("click"), "{words}");
    }
    // Story 5.28: no confirmation clears it, so the page gets nothing to
    // review. The words say why the Reload is refused, do not send the
    // person to it, and repeat no sentence of the project's files (the page
    // shows those only in its untrusted list).
    assert!(hold.widenings.is_empty(), "{hold:?}");
    assert!(
        hold.words.contains("company.yaml's project_id on disk")
            && hold.words.contains("Put that right by hand first"),
        "{}",
        hold.words
    );
    for not in [HOLD_LINE, "a.example.org", "takes it in with Reload"] {
        assert!(!hold.words.contains(not), "{not}: {}", hold.words);
    }
}

/// Story 4.55: the dialog also lists what an outside change of this Mac's
/// Accounts file widens, so the button's number counts it.
#[tokio::test]
async fn the_button_counts_the_accounts_files_outside_change() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("accounts-too");
    env.approve(&root, vec![anthropic_at_443()]);
    widen_beta(&root, "allowed_hosts:\n  - a.example.org\n");
    let file = env.places.user.accounts_file();
    let text = std::fs::read_to_string(&file).unwrap();
    let more = "  - id: by-hand\n    provider: openai-compatible\n    base_url: http://127.0.0.1:8099/v1\n";
    std::fs::write(&file, format!("{}\n{more}", text.trim_end())).unwrap();

    let said = env.held_run(&root).await;

    let dialog = env.reloader(&root).check();
    let count = dialog
        .unwrap_or_else(|r| panic!("{}", r.words))
        .widenings
        .len();
    assert!(count > 1, "the host and the Account: {count}");
    assert!(
        said.contains(&format!("{HOLD_LINE}: click 'Yes, apply all {count}'")),
        "{said}"
    );
}

/// Story 4.18c (ticket 18: "the Inbox ... say[s] why"): the app raises one
/// `config_held` notice for a hold, its words stored as untrusted detail;
/// while it is open, another hold adds none; once a person dismissed it, the
/// next hold raises a new one.
#[test]
fn the_hold_is_one_open_notice_in_the_inbox() {
    let dir = tempfile::tempdir().unwrap();
    let store = am_store::Store::open(&dir.path().join("state.db")).unwrap();
    let words = "the project's config on disk grants more than a person approved on this Mac:\n- Lets beta search the web.\nReview it in the app (Reload) before anything runs";

    assert_eq!(am_app::grant_hold::notice_hold(&store, words), Ok(()));
    assert_eq!(am_app::grant_hold::notice_hold(&store, words), Ok(()));
    let open = store.reader().unwrap().open_notices().unwrap();
    assert_eq!(open.len(), 1, "{open:?}");
    let n = &open[0];
    assert_eq!(n.kind, am_store::NOTICE_CONFIG_HELD);
    assert!(n.title.contains("outside the app"), "{}", n.title);
    assert!(n.body.contains("Reload"), "{}", n.body);
    assert_eq!(n.detail.label(), format!("notice:{}", n.id));
    assert!(
        matches!(n.detail.content(), am_domain::UntrustedContent::Text(t) if t.contains("Lets beta search the web"))
    );

    // Review round 1 of PR 219 (item 2): another hold while it is open
    // refreshes that notice's detail; still one notice, the same id.
    let other = "the project's config on disk grants more than a person approved on this Mac:\n- Lets beta fetch pages.\nReview it in the app (Reload) before anything runs";
    assert_eq!(am_app::grant_hold::notice_hold(&store, other), Ok(()));
    let open = store.reader().unwrap().open_notices().unwrap();
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].id, n.id);
    assert!(
        matches!(open[0].detail.content(), am_domain::UntrustedContent::Text(t) if t.contains("Lets beta fetch pages"))
    );

    store
        .writer()
        .exec(
            am_domain::HumanActor::new("owner", "Owner").into(),
            am_store::WriteCommand::DismissNotice {
                notice_id: n.id.clone(),
            },
        )
        .unwrap();
    assert_eq!(am_app::grant_hold::notice_hold(&store, words), Ok(()));
    let open = store.reader().unwrap().open_notices().unwrap();
    assert_eq!(open.len(), 1);
    assert_ne!(open[0].id, n.id, "a new notice after the dismissal");
}
