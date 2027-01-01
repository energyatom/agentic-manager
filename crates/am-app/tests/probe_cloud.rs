//! Story 4.18d (PR 219 question 1 (a); PR 217 question 4; DR-276, DR-285;
//! AD-9, AD-15 *Key use*, AD-17, AD-31; DR-288): `agentic accounts probe`
//! on a cloud Account with a key. The probe calls it only when the
//! project is not held, the project's record (written only by a person's
//! approval) holds the Account's destination as it is now, the model is
//! priced and the company currency has a rate; each call is reserved in
//! `probe_spend` before it is sent and settled after; no file fixture is
//! sent to a model off this Mac. Every refusal reads no key, sends nothing
//! and stores nothing.
//!
//! On stream copies of `fixtures/projects/thinking-local` (seat `beta` on
//! `anthropic › claude-haiku-5-5`), the company currency set to USD and the
//! model priced in the copy. The Accounts command's egress factory hands a
//! `FakeEgress` replaying a recorded Anthropic stream (input 310, output 7
//! tokens). Canary keys only; no network, no real model. Written before
//! the change.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[path = "support/account_desk.rs"]
mod account_desk;
use account_desk::accounts;
#[path = "support/key_names.rs"]
mod key_names;
use am_app::cli::AccountsContext;
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_domain::net::EgressDirectory;
use am_domain::{AuditSink, EgressClient, SecretError, SecretStore, SecretString};
use am_store::{ApprovedDestination, GrantApproval, GrantReason};
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
use key_names::{CANARIES, files_under, places_of, refuses_a_key};

const ANTHROPIC_MESSAGES: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_CANARY: &str = "sk-ant-probe-cloud-canary-3c7e";
const MODEL: &str = "claude-haiku-5-5";
const PRICES: &str = "schema_version: 2\nupdated: 2026-11-25\nmodels:\n  - provider: anthropic\n    model: claude-haiku-5-5\n    input_usd_per_mtok: 0.1\n    output_usd_per_mtok: 0.5\n";

/// `(state, settled_micro_usd, input_tokens, output_tokens)`.
type SpendRow = (String, Option<i64>, Option<i64>, Option<i64>);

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
    async fn accounts_with(
        &self,
        args: &[&str],
        typed: &[&str],
        egress: Arc<FakeEgress>,
        secrets: Arc<dyn SecretStore>,
    ) -> Ran {
        let term = FakeTerminal::new();
        for line in typed {
            term.line(line);
        }
        let factory: am_app::accounts::EgressFactory = Arc::new(
            move |_directory: Arc<dyn EgressDirectory>, _audit: Arc<dyn AuditSink>| {
                egress.clone() as Arc<dyn EgressClient>
            },
        );
        let ctx = AccountsContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            secrets,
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
            .accounts_with(
                &["add", "anthropic", "--provider", "anthropic"],
                &["anthropic", ANTHROPIC_CANARY],
                FakeEgress::new(),
                self.keychain.clone(),
            )
            .await;
        assert_eq!(ran.code, 0, "setup: {}", ran.all());
    }

    /// A stream copy of thinking-local, its currency USD and the cloud
    /// model priced (unless `priced` is false); `company_tail` is added to
    /// company.yaml.
    fn project(&self, name: &str, priced: bool, company_tail: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        am_testkit::copy_tree(&am_testkit::fixture("projects/thinking-local"), &root);
        let company = root.join("company.yaml");
        let text = std::fs::read_to_string(&company).unwrap();
        std::fs::write(
            &company,
            format!(
                "{}{company_tail}",
                text.replace("currency: EUR", "currency: USD")
            ),
        )
        .unwrap();
        if priced {
            std::fs::create_dir_all(root.join("models")).unwrap();
            std::fs::write(root.join("models/prices.yaml"), PRICES).unwrap();
        }
        root.canonicalize().unwrap()
    }

    /// Opens the copy once and approves its files as the owner, recording
    /// `destinations`.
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

    async fn probe(&self, root: &Path, fake: &Arc<FakeEgress>) -> (Ran, Arc<Counting>) {
        self.probe_model(root, fake, MODEL).await
    }

    async fn probe_model(
        &self,
        root: &Path,
        fake: &Arc<FakeEgress>,
        model: &str,
    ) -> (Ran, Arc<Counting>) {
        let keychain = Arc::new(Counting {
            inner: self.keychain.clone(),
            reads: Mutex::new(Vec::new()),
        });
        let p = root.to_string_lossy().into_owned();
        let ran = self
            .accounts_with(
                &["probe", "anthropic", model, "--project", &p],
                &[],
                fake.clone(),
                keychain.clone(),
            )
            .await;
        (ran, keychain)
    }

    fn layout(&self, root: &Path) -> am_domain::RuntimeLayout {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        self.places.base.project(&id)
    }

    fn db(&self, root: &Path) -> Option<PathBuf> {
        let id = am_config::read_company(root).unwrap().project_id?;
        let db = self.places.base.project(&id).state_db();
        db.exists().then_some(db)
    }

    /// `(state, settled_micro_usd, input_tokens, output_tokens)` of each
    /// `probe_spend` row, in insert order.
    fn spend(&self, root: &Path) -> Vec<SpendRow> {
        let Some(db) = self.db(root) else {
            return Vec::new();
        };
        let conn =
            rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        let Ok(mut stmt) = conn.prepare(
            "SELECT state, settled_micro_usd, input_tokens, output_tokens FROM probe_spend ORDER BY created_at, rowid",
        ) else {
            return Vec::new();
        };
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn probes(&self, root: &Path) -> Vec<am_store::ProbeRow> {
        let Some(db) = self.db(root) else {
            return Vec::new();
        };
        am_store::Reader::open(&db)
            .unwrap()
            .latest_probes()
            .unwrap()
    }
}

fn replaying() -> Arc<FakeEgress> {
    let fake = FakeEgress::new();
    fake.replay(ANTHROPIC_MESSAGES, "anthropic/c4_notes_txt.sse");
    fake
}

/// The refusal every test below shares: exit 1, no Keychain read, nothing
/// sent, no probe stored and no spend reserved.
fn refused_with_nothing(env: &Env, root: &Path, ran: &Ran, fake: &FakeEgress, keys: &Counting) {
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(fake.requests().is_empty(), "nothing sent: {}", ran.all());
    assert!(
        keys.reads.lock().unwrap().is_empty(),
        "no Keychain read: {}",
        ran.all()
    );
    assert!(env.probes(root).is_empty(), "nothing stored");
    assert!(env.spend(root).is_empty(), "nothing reserved");
    assert!(!ran.all().contains("epic 4 story 18"), "{}", ran.all());
    assert!(!ran.all().contains(ANTHROPIC_CANARY));
}

/// A recorded, priced cloud Account is probed: two calls, each reserved
/// before it was sent and settled from the reply's usage; the probe is
/// stored; the claimed file chips are said as not probed, and no file
/// fixture is sent off this Mac.
#[tokio::test]
async fn a_recorded_priced_cloud_account_is_probed_through_the_ledger() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("recorded", true, "");
    env.approve(&root, vec![anthropic_at_443()]);
    let fake = replaying();

    let (ran, _keys) = env.probe(&root, &fake).await;

    // The recorded reply is prose, so the tool call part fails: a judged
    // probe, stored as failed (exit 1), as for any Account.
    let urls: Vec<String> = fake.requests().into_iter().map(|r| r.url).collect();
    assert_eq!(
        urls,
        vec![ANTHROPIC_MESSAGES.to_string(); 2],
        "{}",
        ran.all()
    );
    for r in fake.requests() {
        let body = String::from_utf8_lossy(&r.body).to_string();
        assert!(
            !body.contains("\"document\"") && !body.contains("\"image\""),
            "no file fixture off this Mac: {body}"
        );
    }
    let rows = env.probes(&root);
    assert_eq!(rows.len(), 1, "{}", ran.all());
    assert_eq!(rows[0].account_id, "anthropic");
    let spend = env.spend(&root);
    assert_eq!(spend.len(), 2, "one reservation per call: {spend:?}");
    for (state, usd, input, output) in &spend {
        assert_eq!(state, "settled");
        assert_eq!(*input, Some(310), "{spend:?}");
        assert!(output.is_some_and(|o| o > 0), "{spend:?}");
        assert!(usd.is_some_and(|u| u > 0), "{spend:?}");
    }
    let all = ran.all();
    assert!(all.contains("not probed"), "{all}");
    assert!(all.contains("off this Mac"), "{all}");
    assert!(!all.contains(ANTHROPIC_CANARY));
}

/// Verify-only review (test gap 2): a keyed `openai-compatible` Account
/// with a typed `base_url` is probed when the record holds that base URL:
/// the adapter's endpoint is the one the record check passed.
#[tokio::test]
async fn a_recorded_compatible_account_with_a_base_url_is_probed() {
    const COMPAT_URL: &str = "https://router.example/v1/chat/completions";
    let env = env();
    let added = env
        .accounts_with(
            &[
                "add",
                "router",
                "--provider",
                "openai-compatible",
                "--base-url",
                "https://router.example/v1",
            ],
            &["router", "sk-router-probe-canary-7d1a"],
            FakeEgress::new(),
            env.keychain.clone(),
        )
        .await;
    assert_eq!(added.code, 0, "setup: {}", added.all());
    let root = env.project("compat", false, "");
    std::fs::create_dir_all(root.join("models")).unwrap();
    std::fs::write(
        root.join("models/prices.yaml"),
        "schema_version: 2\nupdated: 2026-11-25\nmodels:\n  - provider: openai-compatible\n    model: router-model\n    input_usd_per_mtok: 0.1\n    output_usd_per_mtok: 0.5\n",
    )
    .unwrap();
    env.approve(
        &root,
        vec![ApprovedDestination {
            account_id: "router".into(),
            provider: "openai-compatible".into(),
            scheme: "https".into(),
            host: "router.example".into(),
            port: 443,
            path: "/v1".into(),
        }],
    );
    let fake = FakeEgress::new();
    fake.replay(COMPAT_URL, "openai_compat/c4_notes_txt.sse");
    let p = root.to_string_lossy().into_owned();

    let ran = env
        .accounts_with(
            &["probe", "router", "router-model", "--project", &p],
            &[],
            fake.clone(),
            env.keychain.clone(),
        )
        .await;

    let urls: Vec<String> = fake.requests().into_iter().map(|r| r.url).collect();
    assert_eq!(urls, vec![COMPAT_URL.to_string(); 2], "{}", ran.all());
    assert_eq!(env.probes(&root).len(), 1, "{}", ran.all());
    let spend = env.spend(&root);
    assert_eq!(spend.len(), 2, "{spend:?}");
    for (state, _, input, _) in &spend {
        assert_eq!(state, "settled");
        assert_eq!(*input, Some(140), "{spend:?}");
    }
    assert!(!ran.all().contains("changed while the probe started"));
    assert!(!ran.all().contains("sk-router-probe-canary-7d1a"));
}

/// With no recorded destination, the probe is refused in the run's words
/// (the destination and Reload), with nothing read, sent or stored.
#[tokio::test]
async fn an_unrecorded_cloud_account_is_not_probed() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("unrecorded", true, "");
    env.approve(&root, Vec::new());
    let fake = replaying();

    let (ran, keys) = env.probe(&root, &fake).await;

    refused_with_nothing(&env, &root, &ran, &fake, &keys);
    for word in ["api.anthropic.com:443", "has not approved", "Reload"] {
        assert!(ran.all().contains(word), "{word}: {}", ran.all());
    }
}

/// A project with no approved grant set is held: no probe on a cloud
/// Account.
#[tokio::test]
async fn a_held_project_is_not_probed_on_a_cloud_account() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("held", true, "");
    let fake = replaying();

    let (ran, keys) = env.probe(&root, &fake).await;

    refused_with_nothing(&env, &root, &ran, &fake, &keys);
}

/// A model with no price cannot be reserved: refused. Story 4.54 (DR-430):
/// with no `models/prices.yaml` the words say the file is missing and
/// suggest copying `templates/prices.yaml` to it; with the file there but no
/// price for the model they are as before. No price file is written.
#[tokio::test]
async fn an_unpriced_cloud_model_is_not_probed() {
    for (name, file, words) in [
        (
            "no-file",
            None,
            "cannot be reserved (AD-9): models/prices.yaml is missing from this project; copy templates/prices.yaml to models/prices.yaml and check that it prices the model (`provider: anthropic`, `model: claude-haiku-5-5`, `input_usd_per_mtok` and `output_usd_per_mtok`, from the provider's price page). No key was read",
        ),
        (
            "unpriced",
            Some(PRICES.replace(MODEL, "example-other")),
            "cannot be reserved (AD-9): models/prices.yaml has no price for it; add it to models/prices.yaml (`provider: anthropic`, `model: claude-haiku-5-5`, `input_usd_per_mtok` and `output_usd_per_mtok`, from the provider's price page). No key was read",
        ),
    ] {
        let env = env();
        env.add_anthropic().await;
        let root = env.project(name, false, "");
        let prices = root.join("models/prices.yaml");
        if let Some(text) = &file {
            std::fs::create_dir_all(root.join("models")).unwrap();
            std::fs::write(&prices, text).unwrap();
        }
        env.approve(&root, vec![anthropic_at_443()]);
        let fake = replaying();

        let (ran, keys) = env.probe(&root, &fake).await;

        refused_with_nothing(&env, &root, &ran, &fake, &keys);
        assert!(ran.all().contains(words), "{name}: {}", ran.all());
        assert_eq!(std::fs::read_to_string(&prices).ok(), file, "{name}");
    }
}

/// Story 4.54: the shipped `templates/prices.yaml` copied into the project
/// prices the model, so the probe reserves and sends its calls.
#[tokio::test]
async fn the_shipped_price_file_copied_in_prices_the_probe() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("copied", false, "");
    std::fs::create_dir_all(root.join("models")).unwrap();
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/prices.yaml");
    std::fs::write(
        root.join("models/prices.yaml"),
        std::fs::read(shipped).unwrap(),
    )
    .unwrap();
    env.approve(&root, vec![anthropic_at_443()]);
    let fake = replaying();

    let (ran, _keys) = env.probe(&root, &fake).await;

    assert_eq!(fake.requests().len(), 2, "{}", ran.all());
    assert_eq!(env.spend(&root).len(), 2, "{}", ran.all());
}

/// Review round 1 (low 3): while Stop everything holds, a person's probe of
/// a cloud Account is refused before any Keychain read, with nothing sent
/// or stored.
#[tokio::test]
async fn a_cloud_probe_is_refused_while_stop_everything_holds() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("stopped", true, "");
    env.approve(&root, vec![anthropic_at_443()]);
    let db = env.db(&root).expect("approved");
    am_store::Store::open(&db)
        .unwrap()
        .writer()
        .exec(
            am_domain::HumanActor::new("owner", "Owner").into(),
            am_store::WriteCommand::SetGlobalStop { nonce: None },
        )
        .unwrap();
    let fake = replaying();

    let (ran, keys) = env.probe(&root, &fake).await;

    refused_with_nothing(&env, &root, &ran, &fake, &keys);
    // Story 12.40: a saved stop is answered in the words it always was.
    assert!(
        ran.all().contains(
            "the Account 'anthropic' is not probed: Stop everything holds; release it with `agentic stop --release`. No key was read, nothing was sent and nothing was stored"
        ),
        "{}",
        ran.all()
    );
}

/// Story 12.40: the project held as `agentic serve` holds it, in this
/// process, and a server on its recorded port that answers `GET
/// /api/v1/stop` with `state` (`None`: it closes the connection unanswered).
fn served(env: &Env, root: &Path, state: Option<&'static str>) -> am_app::runtime::Opened {
    use std::io::{Read as _, Write as _};
    let req = OpenRequest {
        root: root.to_path_buf(),
        confirm_move: false,
        take_over: false,
    };
    let identity = FakeProjectIdentity::new("Test Mac");
    let opened = open_project(&env.places, &identity, &req, &mut No).expect("the copy opens");
    am_store::mark_holder(&opened.layout, am_store::HolderRole::Serve).unwrap();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    am_app::runtime::record_serving(&env.places.app_data, port).unwrap();
    std::fs::write(
        env.places.user.cli_token(std::process::id()),
        "00".repeat(32),
    )
    .unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut asked = [0u8; 4096];
            let n = stream.read(&mut asked).unwrap_or(0);
            let Some(state) = state else { continue };
            assert!(asked[..n].starts_with(b"GET /api/v1/stop "));
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{state}",
                state.len()
            );
        }
    });
    opened
}

/// Story 12.40: the running server holds after a stop that could not be
/// saved, so the command is refused naming the restart that ends it, with
/// nothing read, reserved or sent. Once that server is gone it works.
#[tokio::test]
async fn a_cloud_probe_is_refused_while_the_server_holds_an_unsaved_stop() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("unsaved", true, "");
    env.approve(&root, vec![anthropic_at_443()]);
    let server = served(
        &env,
        &root,
        Some(r#"{"held":false,"heldUntilRestart":true}"#),
    );
    let fake = replaying();

    let (ran, keys) = env.probe(&root, &fake).await;

    refused_with_nothing(&env, &root, &ran, &fake, &keys);
    for words in [
        "in force now",
        "could not be saved",
        "will not hold after a restart",
        "restart `agentic serve`",
    ] {
        assert!(ran.all().contains(words), "`{words}`: {}", ran.all());
    }
    assert!(!ran.all().contains("--release"), "{}", ran.all());

    drop(server);
    let (ran, _keys) = env.probe(&root, &fake).await;
    assert_eq!(fake.requests().len(), 2, "{}", ran.all());
}

/// Story 12.40: a server that holds nothing, or does not answer, still has
/// the project open, so the command is refused as before and sends nothing.
#[tokio::test]
async fn a_cloud_probe_is_refused_while_a_server_has_the_project_open() {
    for (name, state) in [
        (
            "not-held",
            Some(r#"{"held":false,"heldUntilRestart":false}"#),
        ),
        ("silent", None),
    ] {
        let env = env();
        env.add_anthropic().await;
        let root = env.project(name, true, "");
        env.approve(&root, vec![anthropic_at_443()]);
        let _server = served(&env, &root, state);
        let fake = replaying();

        let (ran, keys) = env.probe(&root, &fake).await;

        refused_with_nothing(&env, &root, &ran, &fake, &keys);
        assert!(ran.all().contains("already open"), "{name}: {}", ran.all());
    }
}

/// Review round 1 (low 6): a call the provider refuses has no usage, so it
/// settles at its full reservation (it counts in full).
#[tokio::test]
async fn a_failed_cloud_call_settles_at_its_full_reservation() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("failing", true, "");
    env.approve(&root, vec![anthropic_at_443()]);
    let fake = FakeEgress::new();
    fake.respond(
        ANTHROPIC_MESSAGES,
        am_testkit::FakeResponse::json(400, "{\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"no\"}}"),
    );

    let (ran, _keys) = env.probe(&root, &fake).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        !fake.requests().is_empty(),
        "the call was sent: {}",
        ran.all()
    );
    let spend = env.spend(&root);
    assert!(!spend.is_empty(), "{}", ran.all());
    let db = env.db(&root).unwrap();
    let conn =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let unequal: i64 = conn
        .query_row(
            "SELECT count(*) FROM probe_spend WHERE state <> 'settled' OR settled_micro_usd IS NOT reserved_micro_usd OR input_tokens IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        unequal, 0,
        "every call settled at its reservation: {spend:?}"
    );
    assert!(!ran.all().contains(ANTHROPIC_CANARY));
}

/// Story 4.49 (DR-421, DR-424): a probe the provider refuses for the key,
/// the model or the credit says so in `accounts test`'s sentence and stores
/// nothing, as nothing was learnt about the model; the call is still
/// settled. Any other error is its status and message. No part of a masked
/// key, and no raw JSON, is in the output or the project's store.
#[tokio::test]
async fn a_refused_cloud_probe_says_why_in_one_sentence_and_stores_nothing() {
    let env = env();
    env.add_anthropic().await;
    for (n, (status, kind, message, words)) in [
        (
            401,
            "authentication_error",
            "invalid x-api-key sk-ant-Q7z...w9Kx",
            "Anthropic refused the key of the Account 'anthropic' (HTTP 401): it is wrong, revoked or expired. Replace it with `agentic accounts change anthropic --new-key`; nothing was stored",
        ),
        (
            404,
            "not_found_error",
            "model: claude-haiku-5-5",
            "Anthropic has no model 'claude-haiku-5-5' for the Account 'anthropic' (HTTP 404): it does not exist any more, or this Account has no access to it. Name another model; nothing was stored",
        ),
        (
            402,
            "billing_error",
            "Pay sk-ant-Q7z****w9Kx",
            "the Account 'anthropic' has no credit at Anthropic, or its billing needs attention (HTTP 402). Check the billing page at Anthropic, then run this again; nothing was stored",
        ),
        (
            500,
            "api_error",
            "Broken for sk-ant-Q7z****w9Kx",
            "HTTP 500: Broken for [redacted]; nothing was stored",
        ),
        (
            429,
            "rate_limit_error",
            "Slow down",
            "HTTP 429: Slow down; nothing was stored",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let root = env.project(&format!("refused-{n}"), true, "");
        env.approve(&root, vec![anthropic_at_443()]);
        let fake = FakeEgress::new();
        fake.respond(
            ANTHROPIC_MESSAGES,
            am_testkit::FakeResponse::json(
                status,
                &format!(
                    r#"{{"type":"error","error":{{"type":"{kind}","message":"{message}"}}}}"#
                ),
            ),
        );

        let (ran, _keys) = env.probe(&root, &fake).await;

        assert_eq!(ran.code, 1, "{status}: {}", ran.all());
        assert!(ran.all().contains(words), "{status}: {}", ran.all());
        assert!(!ran.all().contains(['{', '}']), "{status}: {}", ran.all());
        assert!(env.probes(&root).is_empty(), "{status}: nothing stored");
        let spend = env.spend(&root);
        assert!(
            !spend.is_empty() && spend.iter().all(|s| s.0 == "settled"),
            "{status}: {spend:?}"
        );
        let store = std::fs::read(env.db(&root).unwrap()).unwrap();
        for piece in ["Q7z", "w9Kx"] {
            assert!(!ran.all().contains(piece), "{status}: {}", ran.all());
            assert!(!String::from_utf8_lossy(&store).contains(piece));
        }
    }
}

/// Story 12.48 (DR-634): a key typed as the model is refused on a cloud
/// Account too, also when `prices.yaml` lists it: no Keychain read, nothing
/// sent, reserved or stored, and no byte of it in this Mac's files.
#[tokio::test]
async fn a_key_typed_as_the_model_of_a_cloud_account_reserves_nothing() {
    let env = env();
    env.add_anthropic().await;
    let mut kept = Vec::new();
    let mut said = Vec::new();
    for (n, canary) in CANARIES.into_iter().enumerate() {
        for (m, status) in [400, 200].into_iter().enumerate() {
            let root = env.project(&format!("key-{n}-{m}"), false, "");
            std::fs::create_dir_all(root.join("models")).unwrap();
            let prices = PRICES.replace(MODEL, canary);
            std::fs::write(root.join("models/prices.yaml"), prices).unwrap();
            env.approve(&root, vec![anthropic_at_443()]);
            let fake = match status {
                200 => replaying(),
                _ => FakeEgress::new(),
            };
            fake.respond("https://", am_testkit::FakeResponse::json(status, "{}"));
            let layout = env.layout(&root);
            let before = files_under(layout.dir());

            let (ran, keys) = env.probe_model(&root, &fake, canary).await;

            let mut stands = files_under(layout.dir());
            // What the approval of the price list left is not the probe's.
            stands.retain(|path, bytes| before.get(path) != Some(bytes));
            kept.push((
                canary,
                keys.reads.lock().unwrap().len(),
                fake.requests().len(),
                env.spend(&root).len(),
                env.probes(&root).len(),
                places_of(&stands, None, canary),
            ));
            said.push((ran.code, ran.all(), canary));
        }
    }
    // Keychain reads, calls sent, calls reserved, probes stored, and where the
    // key stands.
    let none = |canary| (canary, 0, 0, 0, 0, Vec::<String>::new());
    let want: Vec<_> = CANARIES
        .into_iter()
        .flat_map(|canary| [none(canary), none(canary)])
        .collect();
    assert_eq!(kept, want);
    for (code, words, canary) in said {
        assert_eq!(code, 1, "{words}");
        refuses_a_key(&words, canary);
    }
}

/// Review round 1 (low 6): the usage words no longer say a cloud Account
/// waits for epic 4 story 18.
#[tokio::test]
async fn the_usage_no_longer_says_a_cloud_account_waits() {
    let env = env();
    let ran = env
        .accounts_with(&[], &[], FakeEgress::new(), env.keychain.clone())
        .await;
    let all = ran.all();
    assert!(all.contains("agentic accounts probe"), "{all}");
    assert!(!all.contains("epic 4 story 18"), "{all}");
}

/// A company week cap the first call's reservation would pass refuses it
/// before anything is sent; nothing is stored.
#[tokio::test]
async fn a_probe_over_the_company_week_sends_nothing() {
    let env = env();
    env.add_anthropic().await;
    let root = env.project("capped", true, "budget:\n  per_week: 0\n");
    env.approve(&root, vec![anthropic_at_443()]);
    let fake = replaying();

    let (ran, _keys) = env.probe(&root, &fake).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(fake.requests().is_empty(), "nothing sent: {}", ran.all());
    assert!(env.probes(&root).is_empty(), "nothing stored");
    assert!(env.spend(&root).is_empty(), "nothing reserved");
    assert!(ran.all().contains("company week"), "{}", ran.all());
}
