//! Story 4.43 (DR-274; AD-15 *Key use*, AD-16, AD-31 as amended
//! 2026-12-04, AD-48): a run on a user-added Ollama Account.
//!
//! - With its destination recorded by a person (4.18b's record), a step on
//!   it calls Ollama's native `/api/chat` at that Account's own endpoint,
//!   sending `options.num_ctx` equal to the window its own `/api/ps`
//!   reports; nothing goes to `local-ollama`'s port, and no credential or
//!   Keychain read is used.
//! - With no destination recorded it is refused before any request, naming
//!   Reload (it is not given the keyless-loopback exemption).
//!
//! On stream copies of `fixtures/projects/thinking-local`, seat `alpha`
//! moved to the user-added Account `olla`. FakeEgress only; no network, no
//! real model, no key.
//!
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
use am_domain::{AuditSink, EgressClient, SecretError, SecretStore, SecretString};
use am_store::{ApprovedDestination, GrantApproval, GrantReason};
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
use first_load::run;

const BASE: &str = "http://127.0.0.1:11500";
const CHAT: &str = "http://127.0.0.1:11500/api/chat";
const CLOCK: &str = "2026-12-20T09:00:00Z";
const ALPHA_MODEL: &str = "account: local-ollama\n  model: qwen3.5:4b\nfallback:\n  - account: local-lmstudio\n    model: gpt-oss-20b\n  - account: anthropic\n    model: claude-haiku-5-5\n";

struct Env {
    dir: tempfile::TempDir,
    places: Places,
    keychain: Arc<FakeSecretStore>,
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

fn olla_at_11500() -> ApprovedDestination {
    ApprovedDestination {
        account_id: "olla".into(),
        provider: "ollama".into(),
        scheme: "http".into(),
        host: "127.0.0.1".into(),
        port: 11500,
        path: String::new(),
    }
}

/// A keychain that records each read.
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

impl Env {
    async fn add_olla(&self) {
        let term = FakeTerminal::new();
        term.line("olla");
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
        let argv: Vec<String> = ["add", "olla", "--provider", "ollama", "--base-url", BASE]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = accounts(&argv, ctx, &mut out, &mut err).await;
        assert_eq!(
            code,
            0,
            "setup: {}{}{}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&err),
            term.shown()
        );
    }

    /// A stream copy of thinking-local whose seat `alpha` runs on `olla`
    /// with no fallback.
    fn project(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        am_testkit::copy_tree(&am_testkit::fixture("projects/thinking-local"), &root);
        let seat = root.join("seats/alpha.md");
        let text = std::fs::read_to_string(&seat).unwrap();
        assert!(text.contains(ALPHA_MODEL), "the fixture's alpha: {text}");
        std::fs::write(
            &seat,
            text.replace(ALPHA_MODEL, "account: olla\n  model: qwen3.5:4b\n"),
        )
        .unwrap();
        root.canonicalize().unwrap()
    }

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

    async fn run(&self, root: &Path, egress: RunEgress, keychain: Arc<dyn SecretStore>) -> Ran {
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
            "hello".to_string(),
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

/// The run's egress: every request to `fake` (no local server answers on
/// `local-ollama`'s port).
fn maker(fake: Arc<FakeEgress>) -> RunEgress {
    Arc::new(
        move |_directory: Arc<dyn EgressDirectory>,
              _secrets: Arc<dyn SecretStore>,
              _audit: Arc<dyn AuditSink>| { fake.clone() as Arc<dyn EgressClient> },
    )
}

/// With its destination recorded, the step calls only the Account's own
/// native `/api/chat`, with `num_ctx` equal to the window its own `/api/ps`
/// reports, and no credential or Keychain read.
#[tokio::test]
async fn a_recorded_ollama_account_is_called_natively_at_its_own_endpoint_with_num_ctx() {
    let env = env();
    env.add_olla().await;
    let root = env.project("recorded");
    env.approve(&root, vec![olla_at_11500()]);
    let fake = FakeEgress::new();
    fake.replay("http://127.0.0.1:11500/api/tags", "ollama/tags.json");
    fake.replay("http://127.0.0.1:11500/api/ps", "ollama/ps_loaded.json");
    fake.replay(CHAT, "ollama/chat_native_plain.ndjson");
    let keychain = Arc::new(Counting {
        inner: env.keychain.clone(),
        reads: Mutex::new(Vec::new()),
    });

    let ran = env.run(&root, maker(fake.clone()), keychain.clone()).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(ran.status().as_deref(), Some("succeeded"), "{}", ran.all());
    let requests = fake.requests();
    let chats: Vec<_> = requests.iter().filter(|r| r.url == CHAT).collect();
    assert_eq!(
        chats.len(),
        1,
        "{:?}",
        requests.iter().map(|r| &r.url).collect::<Vec<_>>()
    );
    let body = String::from_utf8_lossy(&chats[0].body).into_owned();
    assert!(body.contains("\"num_ctx\":32768"), "{body}");
    for r in &requests {
        assert!(
            r.url.starts_with("http://127.0.0.1:11500/"),
            "only the Account's endpoint: {}",
            r.url
        );
        assert!(r.auth.is_none(), "no credential: {}", r.url);
    }
    assert!(
        keychain.reads.lock().unwrap().is_empty(),
        "no Keychain read: {:?}",
        keychain.reads.lock().unwrap()
    );
}

/// Review round 1 (L2): an Ollama Account whose entry gained a
/// hand-written `secret_ref` is not called in a run: refused in words
/// before any Keychain read or request, even with its destination recorded.
#[tokio::test]
async fn a_keyed_ollama_account_is_refused_in_a_run_before_any_read() {
    let env = env();
    env.add_olla().await;
    let path = env.places.user.dir().join(am_config::USER_ACCOUNTS_FILE);
    let text = std::fs::read_to_string(&path).unwrap();
    let keyed = text.replace(
        &format!("base_url: {BASE}\n"),
        &format!("base_url: {BASE}\n    secret_ref: olla\n"),
    );
    assert_ne!(keyed, text, "the entry gains a secret_ref: {text}");
    std::fs::write(&path, keyed).unwrap();
    let root = env.project("keyed");
    env.approve(&root, vec![olla_at_11500()]);
    let fake = FakeEgress::new();
    fake.replay("http://127.0.0.1:11500/api/tags", "ollama/tags.json");
    fake.replay("http://127.0.0.1:11500/api/ps", "ollama/ps_loaded.json");
    fake.replay(CHAT, "ollama/chat_native_plain.ndjson");
    let keychain = Arc::new(Counting {
        inner: env.keychain.clone(),
        reads: Mutex::new(Vec::new()),
    });

    let ran = env.run(&root, maker(fake.clone()), keychain.clone()).await;

    assert_ne!(ran.code, 0, "{}", ran.all());
    // AD-15's confirmation check catches the hand edit first; the
    // Ollama-specific refusal stands behind it (see the plan's review
    // round 1 notes).
    let all = ran.all();
    assert!(
        all.contains("cannot be called") || all.contains("sends no credential"),
        "{all}"
    );
    assert!(all.contains("olla"), "{all}");
    assert!(fake.requests().is_empty(), "nothing sent");
    assert!(
        keychain.reads.lock().unwrap().is_empty(),
        "no Keychain read: {:?}",
        keychain.reads.lock().unwrap()
    );
}

/// With no destination recorded, the step is refused before any request,
/// naming the Account's destination and Reload.
#[tokio::test]
async fn an_unrecorded_ollama_account_is_refused_before_any_request() {
    let env = env();
    env.add_olla().await;
    let root = env.project("unrecorded");
    env.approve(&root, Vec::new());
    let fake = FakeEgress::new();
    fake.replay("http://127.0.0.1:11500/api/tags", "ollama/tags.json");
    fake.replay("http://127.0.0.1:11500/api/ps", "ollama/ps_loaded.json");
    fake.replay(CHAT, "ollama/chat_native_plain.ndjson");

    let ran = env
        .run(&root, maker(fake.clone()), env.keychain.clone())
        .await;

    assert_ne!(ran.code, 0, "{}", ran.all());
    let all = ran.all();
    for word in [
        "olla",
        "ollama at http://127.0.0.1:11500",
        "has not approved",
        "Reload",
    ] {
        assert!(all.contains(word), "{word}: {all}");
    }
    assert!(fake.requests().is_empty(), "nothing sent");
}
