//! Story 2.14 (AD-15 *Change*, *Terminal*, *Open*, *Record*, *Key use*;
//! AD-13; AD-17): `agentic accounts change <id> [--provider P] [--base-url
//! U]`, the CLI's only way to confirm or re-confirm an Account. One test per
//! row of the story's I/O & Edge-Case Matrix, run in process through
//! `am_app::cli::accounts` with am-testkit's fakes (FakeTerminal,
//! FakeSecretStore behind a store that records every call and can refuse
//! `set`, FakeProjectIdentity) and a temporary HOME per test, on 2.12's
//! harness. `accounts test` after a change runs through a real
//! `am_net::NetEgress` on am-e2e's scripted resolver and transport, so each
//! hop and the key it carries are seen. Canary keys only; no network.
//!
//! Decisions these tests make (the plan leaves them to the build):
//!
//! - Prompts, in order: the sentence; the Account's id typed within 2
//!   minutes; then `yes` typed (any other answer writes nothing); then, on
//!   the new-key path only, the new key at the hidden prompt.
//! - Exit codes as `add`: 0 done, 1 refused (in words on `err`), 2 bad
//!   usage, 130 after Ctrl-C at a prompt.
//! - `account_changed` carries `old_provider`, `old_scheme`, `old_host`,
//!   `old_port` and `new_provider`, `new_scheme`, `new_host`, `new_port`
//!   (the key-use check already reads the `new_` ones), `key: stored` (the
//!   key state, unchanged) and `confirmation: typed_id_yes`.
//! - `account_removed` of a provider change or a first confirmation carries
//!   `reason: provider_change` (AD-15 *Record*, for both) and `key_for…`
//!   fields naming the new destination; the following `account_added`
//!   carries `replaces` (the old provider, scheme, host and port as
//!   `<provider> <scheme>://<host>:<port>`, or `none` when no live record
//!   existed) and `confirmation: typed_id_yes_new_key`.
//! - `list` says `unconfirmed` and `agentic accounts change <id>` on the
//!   line of an Account with no live confirmation record; `test` names
//!   `agentic accounts change <id>` when it refuses one.
//! - A crash after `account_removed` committed is the user writer's
//!   `BeforeRename` fail point (`am_app::runtime::testing::fail_writer_at`,
//!   keyed by the app data dir) on a provider change, whose file write comes
//!   after the record and the Keychain replacement.
//! - The Sentence row's change is a port change of a loopback Account: the
//!   matrix's `https://new.example/v1` is another host, which the pre-4.18
//!   row refuses while a reachable project names the Account.
//!
//! Written before the command exists.
//!
//! Story 5.5b (AD-15 *Retirement*): but for `change <id> --new-key` the
//! command is gone, and these words drive the Account card's desk
//! (`support/account_desk.rs`) by the same rules. What sent a person to
//! `agentic accounts change <id>` now names the card's `Confirm…`.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/widening.rs"]
mod widening_confirm;
use widening_confirm::ConfirmAll as _;
#[path = "support/not_mounted.rs"]
mod not_mounted;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[path = "support/account_desk.rs"]
mod account_desk;
use account_desk::accounts;
use am_app::cli::AccountsContext;
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_domain::net::EgressDirectory;
use am_domain::{
    Actor, AuditNote, AuditSink, EgressClient, HistoryEntry, HistoryKind, SecretError, SecretStore,
    SecretString,
};
use am_store::user::{UserReader, UserStore};
use am_testkit::{FakeProjectIdentity, FakeSecretStore, FakeTerminal};

/// am-e2e's RULE-9 fakes: a scripted resolver and a scripted per-hop
/// transport for a real `am_net::NetEgress` (no network).
#[path = "../../am-e2e/tests/trust/support/egress.rs"]
mod net_rig;

const CANARY: &str = "sk-ant-canary-change-0a1b2c3d4e5f-WXYZ";
const ROUTER_CANARY: &str = "sk-or-canary-change-1a2b3c4d-RTRT";
const NEW_CANARY: &str = "sk-new-canary-change-5e5e5e5e-NEWK";
/// Story 4.48: new keys of an `anthropic` Account, with its prefix.
const ROTATED: &str = "sk-ant-canary-rotated-7c7c7c7c-ROTA";
const SECOND_ROTATED: &str = "sk-ant-canary-again-8d8d8d8d-ROTB";
const USER_FILE: &str = "accounts.yaml";
const REMOTE_URL: &str = "https://openrouter.example/api/v1";
const NEW_REMOTE_URL: &str = "https://router2.example/api/v1";
const PROVIDER_URL: &str = "https://router.example/v1";
const LOOPBACK_URL: &str = "http://127.0.0.1:8080/v1";
const LOOPBACK_OTHER_PORT: &str = "http://127.0.0.1:9090/v1";
const YES: &str = "yes";
/// Story 5.5b: the card's button that confirms an Account, and where the
/// card is.
const CONFIRM: &str = "Confirm…";
const CARD: &str = "the Account card in Models & Costs";

/// `words` send the person to the card to confirm `id`, and name no form of
/// the command that is gone.
fn names_confirm(words: &str, id: &str) -> bool {
    let only_new_key = words.split("accounts change").skip(1).all(|after| {
        let flag = after.split_whitespace().nth(1);
        flag.is_some_and(|word| word.starts_with("--new-key"))
    });
    words.contains(CONFIRM)
        && words.contains(id)
        && only_new_key
        && !words.contains("--provider")
        && !words.contains("--base-url")
}

const COMPANY: &str = "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n";

/// A `tools.yaml` enabling one `transport: http` MCP server `id` at `url`.
fn http_tools(id: &str, url: &str) -> String {
    format!(
        "schema_version: 2\nmcp_servers:\n  - id: {id}\n    transport: http\n    url: {url}\n    version: 1.0.0\n    network: none\n    tools:\n      - name: list_notes\n        class: read\n"
    )
}

/// A seat on the reserved local Account whose fallback names `account`.
fn seat(account: &str) -> String {
    format!(
        "---\nschema_version: 2\nname: Alpha\nrole: Analyst\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\nfallback:\n  - account: {account}\n    model: example-large\n---\nDo the work.\n"
    )
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

// ------------------------------------------------------------------- env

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

impl Env {
    /// A project folder `name` holding `files`, opened once on this Mac (so
    /// it is in the runtime base's root records) and closed again.
    fn project(&self, name: &str, files: &[(&str, String)]) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        std::fs::create_dir_all(&root).unwrap();
        for (rel, text) in files {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let root = root.canonicalize().unwrap();
        let req = OpenRequest {
            root: root.clone(),
            confirm_move: false,
            take_over: false,
        };
        drop(
            open_project(
                &self.places,
                &FakeProjectIdentity::new("Test Mac"),
                &req,
                &mut NoPrompt,
            )
            .unwrap(),
        );
        root
    }

    /// A project whose seat names `account`.
    fn naming(&self, name: &str, account: &str) -> PathBuf {
        self.project(
            name,
            &[
                ("company.yaml", COMPANY.to_string()),
                ("seats/alpha.md", seat(account)),
            ],
        )
    }

    /// A project this Mac knows on a volume that is not mounted.
    fn unreachable(&self, name: &str, account: &str) -> String {
        let gone = self.naming(name, account);
        let text = gone.display().to_string();
        not_mounted::recorded_there(&self.places, &gone);
        std::fs::remove_dir_all(&gone).unwrap();
        text
    }

    fn app_data(&self) -> PathBuf {
        self.places.user.dir().to_path_buf()
    }

    fn accounts_path(&self) -> PathBuf {
        self.places.user.accounts_file()
    }

    fn user_text(&self) -> Option<String> {
        std::fs::read_to_string(self.accounts_path()).ok()
    }

    fn history(&self) -> Vec<HistoryEntry> {
        UserReader::open(&self.places.user)
            .unwrap()
            .config_history(None)
            .unwrap()
    }

    fn audit(&self) -> String {
        let reader = UserReader::open(&self.places.user).unwrap();
        let mut out = Vec::new();
        reader.export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn user_writer(&self) -> am_config::ConfigWriter {
        let guard = UserStore::locked(&self.places.user, Duration::from_secs(10)).unwrap();
        am_config::ConfigWriter::for_user_accounts(self.places.user.dir(), Arc::new(guard)).unwrap()
    }

    /// Everything a refused command must leave as it was.
    fn state(&self) -> (Option<String>, usize, String) {
        (self.user_text(), self.history().len(), self.audit())
    }
}

// ------------------------------------------------------------------- kit

/// What one command printed.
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
}

/// A Keychain that records every call (`get:<id>`, `set:<id>`,
/// `delete:<id>`, in order) and, when told, refuses `set` as a denied or
/// locked Keychain would.
struct Recording {
    inner: Arc<FakeSecretStore>,
    calls: Mutex<Vec<String>>,
    refuse_set: AtomicBool,
    refuse_delete: AtomicBool,
    /// Story 4.48: the process dies at this step (a panic): `before
    /// delete`, `after delete` or `after set`.
    crash_at: Mutex<Option<&'static str>>,
}

impl Recording {
    fn new(inner: &Arc<FakeSecretStore>) -> Arc<Recording> {
        Arc::new(Recording {
            inner: inner.clone(),
            calls: Mutex::new(Vec::new()),
            refuse_set: AtomicBool::new(false),
            refuse_delete: AtomicBool::new(false),
            crash_at: Mutex::new(None),
        })
    }

    fn crash_if(&self, step: &str) {
        let at = *self.crash_at.lock().unwrap();
        assert!(at != Some(step), "injected crash {step}");
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn gets(&self) -> usize {
        self.calls()
            .iter()
            .filter(|c| c.starts_with("get:"))
            .count()
    }
}

impl SecretStore for Recording {
    /// Story 2.5: recorded like every call (`exists:<id>`).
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
        if self.refuse_set.load(Ordering::SeqCst) {
            return Err(SecretError::Store("the keychain is locked".into()));
        }
        let done = self.inner.set(account, secret);
        self.crash_if("after set");
        done
    }
    /// Not recorded: `list`'s one search is of no Account (story 4.53).
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        self.inner.list_names()
    }
    fn delete(&self, account: &str) -> Result<(), SecretError> {
        self.calls.lock().unwrap().push(format!("delete:{account}"));
        if self.refuse_delete.load(Ordering::SeqCst) {
            return Err(SecretError::Store("the keychain is locked".into()));
        }
        self.crash_if("before delete");
        let done = self.inner.delete(account);
        self.crash_if("after delete");
        done
    }
}

/// The fakes one command runs with, on this Mac's Keychain.
struct Kit {
    term: FakeTerminal,
    keychain: Arc<FakeSecretStore>,
    store: Arc<Recording>,
}

impl Kit {
    fn new(term: FakeTerminal, keychain: &Arc<FakeSecretStore>) -> Kit {
        Kit {
            term,
            keychain: keychain.clone(),
            store: Recording::new(keychain),
        }
    }

    /// An interactive terminal with `typed` ready at its prompts.
    fn typing(keychain: &Arc<FakeSecretStore>, typed: &[&str]) -> Kit {
        let kit = Kit::new(FakeTerminal::new(), keychain);
        for line in typed {
            kit.term.line(line);
        }
        kit
    }

    fn calls(&self) -> Vec<String> {
        self.store.calls()
    }

    fn key(&self, account: &str) -> Option<String> {
        self.keychain
            .get(account)
            .unwrap()
            .map(|s| s.expose_secret().to_string())
    }

    async fn run(&self, env: &Env, args: &[&str]) -> Ran {
        let factory = Arc::new(
            move |_directory: Arc<dyn EgressDirectory>, _audit: Arc<dyn AuditSink>| {
                am_testkit::FakeEgress::new() as Arc<dyn EgressClient>
            },
        );
        let ctx = AccountsContext {
            places: env.places.clone(),
            identity: not_mounted::identity(),
            terminal: Box::new(self.term.clone()),
            secrets: self.store.clone(),
            egress: factory,
        };
        let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = accounts(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
            shown: self.term.shown(),
        }
    }
}

/// `agentic accounts add` as the owner runs it (typed id, then the key).
async fn add(
    env: &Env,
    keychain: &Arc<FakeSecretStore>,
    id: &str,
    provider: &str,
    base_url: Option<&str>,
    key: &str,
) {
    let mut args = vec!["add", id, "--provider", provider];
    if let Some(url) = base_url {
        args.extend(["--base-url", url]);
    }
    let kit = Kit::typing(keychain, &[id, key]);
    let ran = kit.run(env, &args).await;
    assert_eq!(ran.code, 0, "setup add {id}: {}", ran.all());
}

/// `router` (openai-compatible at openrouter.example) on this Mac.
async fn router(env: &Env, keychain: &Arc<FakeSecretStore>) {
    add(
        env,
        keychain,
        "router",
        "openai-compatible",
        Some(REMOTE_URL),
        ROUTER_CANARY,
    )
    .await;
}

/// `cloud` (anthropic) on this Mac.
async fn cloud(env: &Env, keychain: &Arc<FakeSecretStore>) {
    add(env, keychain, "cloud", "anthropic", None, CANARY).await;
}

/// `id` written to the user file by the app as `accounts migrate` leaves an
/// Account it could not confirm (story 2.13): its History entry and an
/// `account_listed` record (`confirmation: none`), no confirmation record.
fn listed_unconfirmed(env: &Env, id: &str) {
    let note = AuditNote {
        action: "config.widened".into(),
        target: id.into(),
        args: [
            ("kind", "account_listed"),
            ("file", USER_FILE),
            ("account", id),
            ("provider", "anthropic"),
            ("scheme", "https"),
            ("host", "api.anthropic.com"),
            ("port", "443"),
            ("references", ""),
            ("confirmation", "none"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect(),
    };
    let writer = env.user_writer();
    let now = am_config::accounts_file(env.places.user.dir());
    match now.sha256.as_deref() {
        Some(built_on) => writer
            .apply_with_audit_any(
                owner(),
                am_config::add_account_edit(
                    &now,
                    id,
                    "anthropic",
                    None,
                    None,
                    am_config::KeyState::Stored,
                ),
                built_on,
                vec![note],
            )
            .unwrap(),
        None => writer
            .create_any(
                owner(),
                am_config::ConfigCreate {
                    file: USER_FILE.into(),
                    bytes: am_config::new_accounts_file(
                        id,
                        "anthropic",
                        None,
                        None,
                        am_config::KeyState::Stored,
                    )
                    .unwrap(),
                    audit: vec![note],
                },
            )
            .unwrap(),
    };
}

// ------------------------------------------------------- test on the wire

/// What `accounts test` did through a real egress client: its exit code and
/// words, every hop the transport saw, and the Keychain reads.
struct Sent {
    code: i32,
    all: String,
    hops: Vec<net_rig::SeenHop>,
    gets: usize,
}

impl Sent {
    fn hosts(&self) -> Vec<String> {
        self.hops.iter().map(|h| h.url.clone()).collect()
    }

    /// True when some hop carried `key` in a header.
    fn carried(&self, key: &str) -> bool {
        self.hops
            .iter()
            .any(|h| h.headers.iter().any(|(_, v)| v.contains(key)))
    }
}

fn sse(fixture: &str) -> net_rig::Reply {
    net_rig::Reply {
        status: 200,
        headers: vec![("content-type".into(), "text/event-stream".into())],
        chunks: vec![am_testkit::recorded(fixture)],
        head_delay: Duration::ZERO,
        stalls: false,
    }
}

/// `agentic accounts test <id> <args>` from a pipe, with a real egress
/// client reading keys from `keychain`.
async fn test_on_wire(env: &Env, keychain: &Arc<FakeSecretStore>, id: &str, args: &[&str]) -> Sent {
    let store = Recording::new(keychain);
    let transport = net_rig::ScriptedTransport::new();
    transport.on(
        "https://api.anthropic.com/v1/messages",
        sse("anthropic/c1_count_stream.sse"),
    );
    for base in [
        REMOTE_URL,
        NEW_REMOTE_URL,
        PROVIDER_URL,
        "https://openrouter.example/v2",
    ] {
        transport.on(
            &format!("{base}/chat/completions"),
            sse("openai_compat/reasoning.sse"),
        );
    }
    let resolver = net_rig::ScriptedResolver::standard();
    resolver.answer("openrouter.example", &[net_rig::OTHER_IP]);
    resolver.answer("router2.example", &[net_rig::FILES_IP]);
    resolver.answer("router.example", &[net_rig::DOCS_IP]);
    let (client_store, client_transport) = (store.clone(), transport.clone());
    let factory: am_app::accounts::EgressFactory = Arc::new(
        move |directory: Arc<dyn EgressDirectory>, audit: Arc<dyn AuditSink>| {
            Arc::new(am_net::NetEgress::with_seams(
                directory,
                client_store.clone(),
                audit,
                am_net::Seams {
                    resolver: resolver.clone(),
                    transport: client_transport.clone(),
                    limits: net_rig::roomy(),
                },
            )) as Arc<dyn EgressClient>
        },
    );
    let ctx = AccountsContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::piped()),
        secrets: store.clone(),
        egress: factory,
    };
    let mut argv: Vec<String> = vec!["test".into(), id.into()];
    argv.extend(args.iter().map(|s| s.to_string()));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = accounts(&argv, ctx, &mut out, &mut err).await;
    Sent {
        code,
        all: format!(
            "{}\n{}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&err)
        ),
        hops: transport.hops(),
        gets: store.gets(),
    }
}

/// `accounts list` from a pipe: the line naming `id`.
async fn list_line(env: &Env, keychain: &Arc<FakeSecretStore>, id: &str) -> String {
    let kit = Kit::new(FakeTerminal::piped(), keychain);
    let ran = kit.run(env, &["list"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    ran.out
        .lines()
        .filter(|l| l.split_whitespace().next() == Some(id))
        .collect::<Vec<_>>()
        .join("\n")
}

// ------------------------------------------------------------ the readings

fn audit_lines(audit: &str, kind: &str) -> Vec<String> {
    audit
        .lines()
        .filter(|l| l.contains(&format!("\"kind\":\"{kind}\"")))
        .map(str::to_string)
        .collect()
}

/// The audit lines of `kind` for the Account `id`, oldest first.
fn records_of(audit: &str, kind: &str, id: &str) -> Vec<String> {
    audit_lines(audit, kind)
        .into_iter()
        .filter(|l| has(l, "account", id))
        .collect()
}

fn has(line: &str, key: &str, value: &str) -> bool {
    line.contains(&format!("\"{key}\":\"{value}\""))
}

fn seq_of(line: &str) -> i64 {
    let start = line.find("\"seq\":").unwrap() + 6;
    line[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap()
}

/// The text value of the first `"key":"…"` in `line`.
fn text_field(line: &str, key: &str) -> Option<String> {
    let start = line.find(&format!("\"{key}\":\""))? + key.len() + 4;
    let end = line[start..].find('"')?;
    Some(line[start..start + end].to_string())
}

/// Review fix G-record (AD-15 *Record*): the confirmation `note` (an audit
/// line) was committed in the same user-store transaction as the History
/// entry `entry_id`: the head entry right before its run of notes is that
/// entry's History commit (`config.edited`, `config.created`, …, never a
/// `config.recorded` head with no History entry of its own), at the same
/// time.
fn assert_committed_with(audit: &str, note: &str, entry_id: &str) {
    let lines: Vec<&str> = audit.lines().collect();
    let at = lines
        .iter()
        .position(|l| *l == note)
        .unwrap_or_else(|| panic!("the note is in the audit log: {note}"));
    let head = lines[..at]
        .iter()
        .rev()
        .find(|l| {
            let action = text_field(l, "action").unwrap_or_default();
            action != "config.widened" && action != "config.narrowed"
        })
        .unwrap_or_else(|| panic!("a head before {note}"));
    let action = text_field(head, "action").unwrap_or_default();
    assert_ne!(
        action, "config.recorded",
        "a confirmation never rides on a record-only head: {head}"
    );
    assert!(action.starts_with("config."), "{head}");
    assert!(
        has(head, "entry_id", entry_id),
        "the head is the History entry {entry_id}: {head}"
    );
    assert_eq!(
        text_field(head, "at"),
        text_field(note, "at"),
        "one transaction: {head} / {note}"
    );
}

/// Every file under `dir` with its bytes.
fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                stack.push(p);
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}

/// No key: none of `keys` is in any output, any file under the temporary
/// HOME or the projects (stores included), any History entry or any audit
/// entry.
fn assert_no_key_leaked(env: &Env, runs: &[&Ran], keys: &[&str]) {
    for key in keys {
        for ran in runs {
            assert!(!ran.all().contains(key), "printed: {}", ran.all());
        }
        for (path, bytes) in snapshot(env.dir.path()) {
            assert!(!contains(&bytes, key), "the key reached {}", path.display());
        }
        for e in env.history() {
            assert!(!format!("{e:?}").contains(key));
        }
        assert!(!env.audit().contains(key));
    }
}

// =================================================================== rows

/// Sentence: `change router --base-url <another port>`; a reachable project
/// names `router` in a seat and another root is unreachable. Before the id
/// prompt the sentence shows the old and the new provider and address side
/// by side, the reachable project with its seat file, and the other project
/// as not checked; the id prompt has 2 minutes, then `yes` is asked.
#[tokio::test]
async fn the_sentence_shows_old_and_new_and_every_reference() {
    let env = env();
    let keychain = FakeSecretStore::new();
    let here = env.naming("here", "router");
    let gone = env.unreachable("gone", "router");
    add(
        &env,
        &keychain,
        "router",
        "openai-compatible",
        Some(LOOPBACK_URL),
        ROUTER_CANARY,
    )
    .await;

    let kit = Kit::typing(&keychain, &["router", YES]);
    let ran = kit
        .run(
            &env,
            &["change", "router", "--base-url", LOOPBACK_OTHER_PORT],
        )
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let shown = &ran.shown;
    for part in [
        "router",
        "openai-compatible",
        "127.0.0.1",
        "8080",
        "9090",
        "seats/alpha.md",
        "not checked",
    ] {
        assert!(shown.contains(part), "the sentence shows {part}: {shown}");
    }
    assert!(
        shown.contains(&here.display().to_string()),
        "the reachable project: {shown}"
    );
    assert!(shown.contains(&gone), "the unreachable project: {shown}");
    assert_eq!(kit.term.reads(), 2, "the id, then yes");
    assert_eq!(
        kit.term.timeouts()[0],
        Some(Duration::from_secs(120)),
        "the id within 2 minutes"
    );
    assert!(
        kit.calls().is_empty(),
        "an address change: no Keychain call"
    );
}

/// Wrong answer: a wrong id, a right id and `no`, or no id within 2 minutes
/// writes nothing and makes no Keychain call; the old record still governs,
/// so `test` still reaches the old endpoint.
#[tokio::test]
async fn a_wrong_answer_writes_nothing_and_the_old_record_governs() {
    let env = env();
    let keychain = FakeSecretStore::new();
    router(&env, &keychain).await;
    let before = env.state();

    for typed in [
        vec!["routre", YES],
        vec!["router", "no"],
        vec!["router", "y"],
    ] {
        let kit = Kit::typing(&keychain, &typed);
        let ran = kit
            .run(&env, &["change", "router", "--base-url", NEW_REMOTE_URL])
            .await;
        assert_eq!(ran.code, 1, "{typed:?}: {}", ran.all());
        assert!(
            ran.shown.contains("router2.example"),
            "{typed:?}: the sentence was shown first: {}",
            ran.all()
        );
        assert!(kit.calls().is_empty(), "{typed:?}: {:?}", kit.calls());
        assert_eq!(env.state(), before, "{typed:?}: nothing written");
    }
    let kit = Kit::new(FakeTerminal::new(), &keychain);
    kit.term.time_out();
    let ran = kit
        .run(&env, &["change", "router", "--base-url", NEW_REMOTE_URL])
        .await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.all().contains("2 minutes"), "{}", ran.all());
    assert_eq!(env.state(), before);

    let sent = test_on_wire(&env, &keychain, "router", &["--model", "m"]).await;
    assert_eq!(sent.code, 0, "{}", sent.all);
    assert_eq!(sent.hops.len(), 1, "{:?}", sent.hosts());
    assert!(sent.hops[0].url.starts_with("https://openrouter.example/"));
    assert!(sent.carried(ROUTER_CANARY));
}

/// Address change: same provider, a new host, no project naming it; typed
/// id and `yes`. No Keychain call at all; History plus `account_changed`
/// (old and new values, key state unchanged, `typed_id_yes`, no key); `test`
/// then sends the same key to the new endpoint only.
#[tokio::test]
async fn an_address_change_makes_no_keychain_call_and_moves_the_same_key() {
    let env = env();
    let keychain = FakeSecretStore::new();
    router(&env, &keychain).await;
    let history = env.history().len();

    let kit = Kit::typing(&keychain, &["router", YES]);
    let ran = kit
        .run(&env, &["change", "router", "--base-url", NEW_REMOTE_URL])
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(
        kit.calls().is_empty(),
        "no Keychain call: {:?}",
        kit.calls()
    );
    assert_eq!(kit.term.echo_reads(), vec![true, true], "no key prompt");
    for part in ["openrouter.example", "router2.example"] {
        assert!(ran.shown.contains(part), "{part}: {}", ran.shown);
    }
    assert!(env.user_text().unwrap().contains(NEW_REMOTE_URL));
    let entries = env.history();
    assert_eq!(entries.len(), history + 1);
    assert_eq!(entries.last().unwrap().kind, HistoryKind::Edit);
    assert_eq!(entries.last().unwrap().actor, owner());
    let audit = env.audit();
    let changed = records_of(&audit, "account_changed", "router");
    assert_eq!(changed.len(), 1, "{audit}");
    for (key, value) in [
        ("old_provider", "openai-compatible"),
        ("old_scheme", "https"),
        ("old_host", "openrouter.example"),
        ("old_port", "443"),
        ("new_provider", "openai-compatible"),
        ("new_scheme", "https"),
        ("new_host", "router2.example"),
        ("new_port", "443"),
        ("key", "stored"),
        ("confirmation", "typed_id_yes"),
    ] {
        assert!(
            has(&changed[0], key, value),
            "{key}={value}: {}",
            changed[0]
        );
    }
    assert!(changed[0].contains("\"references\""), "{}", changed[0]);
    assert_eq!(records_of(&audit, "account_removed", "router").len(), 0);
    assert_eq!(records_of(&audit, "account_added", "router").len(), 1);
    assert_eq!(kit.key("router").as_deref(), Some(ROUTER_CANARY));

    let sent = test_on_wire(&env, &keychain, "router", &["--model", "m"]).await;
    assert_eq!(sent.code, 0, "{}", sent.all);
    assert_eq!(sent.hops.len(), 1, "{:?}", sent.hosts());
    assert!(
        sent.hops[0].url.starts_with("https://router2.example/"),
        "{:?}",
        sent.hosts()
    );
    assert!(sent.carried(ROUTER_CANARY), "the same key");
    assert_no_key_leaked(&env, &[&ran], &[ROUTER_CANARY]);
}

/// Provider change: `change cloud --provider openai-compatible --base-url
/// https://router.example/v1`; typed id, `yes`, a new key. `account_removed`
/// (`reason: provider_change`, naming the new destination) commits first;
/// the Keychain is `delete` then `set`, never `get`; then History plus
/// `account_added` (`typed_id_yes_new_key`, `replaces` the ended record).
/// `test` sends the new key to the new provider; the old canary reaches it
/// at no point and is in no file, row or output.
#[tokio::test]
async fn a_provider_change_removes_then_adds_with_a_new_key() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let first = records_of(&env.audit(), "account_added", "cloud");
    assert_eq!(first.len(), 1);
    let history = env.history().len();

    let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = kit
        .run(
            &env,
            &[
                "change",
                "cloud",
                "--provider",
                "openai-compatible",
                "--base-url",
                PROVIDER_URL,
            ],
        )
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        kit.calls(),
        vec!["delete:cloud".to_string(), "set:cloud".to_string()],
        "delete then set, never get"
    );
    assert_eq!(
        kit.term.echo_reads(),
        vec![true, true, false],
        "a hidden key prompt"
    );
    assert!(kit.term.echo(), "echo is back");
    let shown = ran.shown.to_lowercase();
    for part in [
        "anthropic",
        "api.anthropic.com",
        "openai-compatible",
        "router.example",
        "new key",
        "delete",
    ] {
        assert!(
            shown.contains(part),
            "the sentence says {part}: {}",
            ran.shown
        );
    }
    assert_eq!(kit.key("cloud").as_deref(), Some(NEW_CANARY));

    let audit = env.audit();
    let replaces = "anthropic https://api.anthropic.com:443".to_string();
    let removed = records_of(&audit, "account_removed", "cloud");
    assert_eq!(removed.len(), 1, "{audit}");
    assert!(
        has(&removed[0], "reason", "provider_change"),
        "{}",
        removed[0]
    );
    assert!(removed[0].contains("key_for"), "{}", removed[0]);
    assert!(removed[0].contains("router.example"), "{}", removed[0]);
    let added = records_of(&audit, "account_added", "cloud");
    assert_eq!(added.len(), 2, "{audit}");
    let new = &added[1];
    for (key, value) in [
        ("provider", "openai-compatible"),
        ("scheme", "https"),
        ("host", "router.example"),
        ("port", "443"),
        ("key", "stored"),
        ("confirmation", "typed_id_yes_new_key"),
        ("replaces", replaces.as_str()),
    ] {
        assert!(has(new, key, value), "{key}={value}: {new}");
    }
    assert!(
        seq_of(&removed[0]) < seq_of(new),
        "the removal commits first"
    );
    let entries = env.history();
    assert_eq!(entries.len(), history + 1);
    assert_eq!(entries.last().unwrap().kind, HistoryKind::Edit);
    let text = env.user_text().unwrap();
    assert!(text.contains("provider: openai-compatible"), "{text}");
    assert!(text.contains(PROVIDER_URL), "{text}");

    let sent = test_on_wire(&env, &keychain, "cloud", &["--model", "m"]).await;
    assert_eq!(sent.code, 0, "{}", sent.all);
    assert_eq!(sent.hops.len(), 1, "{:?}", sent.hosts());
    assert!(sent.hops[0].url.starts_with("https://router.example/"));
    assert!(sent.carried(NEW_CANARY), "the new key");
    assert!(!sent.carried(CANARY), "never the old key");
    assert_no_key_leaked(&env, &[&ran], &[CANARY, NEW_CANARY]);
}

/// Crash after remove: the write of the user file fails after
/// `account_removed` committed. Every key use is refused (no Keychain read,
/// nothing sent) and `list` says unconfirmed, naming `change`; running
/// `change` again (a new key typed again) completes it and `test` sends.
#[tokio::test]
async fn a_crash_after_the_removal_leaves_the_account_refused_until_changed_again() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let file = env.user_text();
    let args = [
        "change",
        "cloud",
        "--provider",
        "openai-compatible",
        "--base-url",
        PROVIDER_URL,
    ];
    let app_data = env.app_data();
    am_app::runtime::testing::fail_writer_at(&app_data, Some(am_config::FailPoint::BeforeRename));
    let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = kit.run(&env, &args).await;
    am_app::runtime::testing::fail_writer_at(&app_data, None);

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(env.user_text(), file, "the file was not written");
    let audit = env.audit();
    assert_eq!(
        records_of(&audit, "account_removed", "cloud").len(),
        1,
        "{audit}"
    );
    assert_eq!(
        records_of(&audit, "account_added", "cloud").len(),
        1,
        "{audit}"
    );

    let sent = test_on_wire(&env, &keychain, "cloud", &[]).await;
    assert_eq!(sent.code, 1, "{}", sent.all);
    assert!(names_confirm(&sent.all, "cloud"), "{}", sent.all);
    assert_eq!(
        (sent.gets, sent.hops.len()),
        (0, 0),
        "no key read, nothing sent"
    );
    let line = list_line(&env, &keychain, "cloud").await;
    assert!(line.contains("unconfirmed"), "{line}");
    assert!(names_confirm(&line, "cloud"), "{line}");

    let again = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = again.run(&env, &args).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(again.calls().iter().all(|c| !c.starts_with("get:")));
    let sent = test_on_wire(&env, &keychain, "cloud", &["--model", "m"]).await;
    assert_eq!(sent.code, 0, "{}", sent.all);
    assert!(sent.hops[0].url.starts_with("https://router.example/"));
    assert!(sent.carried(NEW_CANARY) && !sent.carried(CANARY));
}

/// Keychain fails: `set` fails after `delete`. The command is refused in
/// words naming the Keychain; `account_removed` stands and no new
/// `account_added` is written, so the Account is refused (nothing sent)
/// until `change` is run again.
#[tokio::test]
async fn a_failing_keychain_leaves_the_account_refused_until_changed_again() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let file = env.user_text();
    let args = [
        "change",
        "cloud",
        "--provider",
        "openai-compatible",
        "--base-url",
        PROVIDER_URL,
    ];

    let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    kit.store.refuse_set.store(true, Ordering::SeqCst);
    let ran = kit.run(&env, &args).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("Keychain"), "worded: {}", ran.all());
    assert_eq!(
        kit.calls(),
        vec!["delete:cloud".to_string(), "set:cloud".to_string()]
    );
    assert_eq!(env.user_text(), file);
    let audit = env.audit();
    assert_eq!(records_of(&audit, "account_removed", "cloud").len(), 1);
    assert_eq!(records_of(&audit, "account_added", "cloud").len(), 1);
    let sent = test_on_wire(&env, &keychain, "cloud", &[]).await;
    assert_eq!(sent.code, 1, "{}", sent.all);
    assert_eq!((sent.gets, sent.hops.len()), (0, 0));
    let line = list_line(&env, &keychain, "cloud").await;
    assert!(line.contains("unconfirmed"), "{line}");

    let again = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = again.run(&env, &args).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let sent = test_on_wire(&env, &keychain, "cloud", &["--model", "m"]).await;
    assert_eq!(sent.code, 0, "{}", sent.all);
    assert!(sent.carried(NEW_CANARY));
    assert_no_key_leaked(&env, &[&ran], &[CANARY, NEW_CANARY]);
}

/// First confirmation: an Account `migrate` listed unconfirmed; `change
/// spare` with no flags takes the new-key path whatever flags are given:
/// `account_removed` (`reason: provider_change`), `delete` then `set`,
/// `account_added` (`typed_id_yes_new_key`, the file's values); `test` then
/// sends the new key. Before it, `test` is refused and `list` says
/// unconfirmed.
#[tokio::test]
async fn a_first_confirmation_takes_a_new_key() {
    let env = env();
    let keychain = FakeSecretStore::with("spare", CANARY);
    listed_unconfirmed(&env, "spare");
    let sent = test_on_wire(&env, &keychain, "spare", &[]).await;
    assert_eq!(sent.code, 1, "{}", sent.all);
    assert_eq!((sent.gets, sent.hops.len()), (0, 0));
    let line = list_line(&env, &keychain, "spare").await;
    assert!(line.contains("unconfirmed"), "{line}");
    let history = env.history().len();

    let kit = Kit::typing(&keychain, &["spare", YES, ROTATED]);
    let ran = kit.run(&env, &["change", "spare"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        kit.calls(),
        vec!["delete:spare".to_string(), "set:spare".to_string()]
    );
    assert_eq!(kit.key("spare").as_deref(), Some(ROTATED));
    assert!(ran.shown.contains("api.anthropic.com"), "{}", ran.shown);
    let audit = env.audit();
    let removed = records_of(&audit, "account_removed", "spare");
    assert_eq!(removed.len(), 1, "{audit}");
    assert!(
        has(&removed[0], "reason", "provider_change"),
        "{}",
        removed[0]
    );
    let added = records_of(&audit, "account_added", "spare");
    assert_eq!(added.len(), 1, "{audit}");
    for (key, value) in [
        ("provider", "anthropic"),
        ("host", "api.anthropic.com"),
        ("key", "stored"),
        ("confirmation", "typed_id_yes_new_key"),
    ] {
        assert!(has(&added[0], key, value), "{key}={value}: {}", added[0]);
    }
    assert!(
        !added[0].contains("\"replaces\":\"") || has(&added[0], "replaces", "none"),
        "no ended confirmation record to replace: {}",
        added[0]
    );
    // The file already held the values confirmed (review fix G-record,
    // 2026-11-23): the confirmation commits with a History entry whose
    // before equals its after, in the same transaction.
    let entries = env.history();
    assert_eq!(entries.len(), history + 1);
    let last = entries.last().unwrap();
    assert_eq!(last.before, last.after, "the file is unchanged");
    assert_committed_with(&audit, &added[0], &last.id);

    let sent = test_on_wire(&env, &keychain, "spare", &[]).await;
    assert_eq!(sent.code, 0, "{}", sent.all);
    assert!(sent.hops[0].url.starts_with("https://api.anthropic.com/"));
    assert!(sent.carried(ROTATED) && !sent.carried(CANARY));
    assert_no_key_leaked(&env, &[&ran], &[CANARY, ROTATED]);
}

/// A first confirmation also covers an Account whose record a `remove`
/// ended while it is in the file again (here: written back by a plain app
/// write with History and no record, as a reconciled intent leaves it):
/// `change` with no flags confirms the file's values with a new key.
#[tokio::test]
async fn an_account_whose_record_a_remove_ended_is_confirmed_by_change() {
    let env = env();
    let keychain = FakeSecretStore::new();
    let _p = env.naming("p", "local-ollama");
    cloud(&env, &keychain).await;
    let kit = Kit::typing(&keychain, &["cloud", YES]);
    let ran = kit.run(&env, &["remove", "cloud"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    {
        let writer = env.user_writer();
        let now = am_config::accounts_file(env.places.user.dir());
        writer
            .apply_with_audit_any(
                owner(),
                am_config::add_account_edit(
                    &now,
                    "cloud",
                    "anthropic",
                    None,
                    None,
                    am_config::KeyState::Stored,
                ),
                now.sha256.as_deref().unwrap(),
                Vec::new(),
            )
            .unwrap();
    }
    let sent = test_on_wire(&env, &keychain, "cloud", &[]).await;
    assert_eq!(sent.code, 1, "{}", sent.all);
    assert!(names_confirm(&sent.all, "cloud"), "{}", sent.all);

    let kit = Kit::typing(&keychain, &["cloud", YES, ROTATED]);
    let ran = kit.run(&env, &["change", "cloud"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        kit.calls(),
        vec!["delete:cloud".to_string(), "set:cloud".to_string()]
    );
    let removed = records_of(&env.audit(), "account_removed", "cloud");
    // Story 4.52: a removal records its start and its end.
    assert_eq!(removed.len(), 3);
    assert!(
        has(&removed[2], "reason", "provider_change"),
        "{}",
        removed[2]
    );
    let sent = test_on_wire(&env, &keychain, "cloud", &[]).await;
    assert_eq!(sent.code, 0, "{}", sent.all);
    assert!(sent.carried(ROTATED) && !sent.carried(CANARY));
}

/// Empty key: an empty answer at the key prompt writes nothing and makes no
/// Keychain call.
#[tokio::test]
async fn an_empty_key_writes_nothing() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let before = env.state();

    for empty in ["", "   "] {
        let kit = Kit::typing(&keychain, &["cloud", YES, empty]);
        let ran = kit
            .run(&env, &["change", "cloud", "--provider", "openai"])
            .await;
        assert_eq!(ran.code, 1, "{empty:?}: {}", ran.all());
        assert_eq!(kit.term.reads(), 3, "{empty:?}: the key prompt was reached");
        assert!(kit.calls().is_empty(), "{empty:?}: {:?}", kit.calls());
        assert_eq!(env.state(), before, "{empty:?}: nothing written");
        assert_eq!(kit.key("cloud").as_deref(), Some(CANARY));
    }
}

/// Echo: Ctrl-C at the hidden key prompt ends the command (130) with echo
/// restored; nothing is written and no Keychain call is made.
#[tokio::test]
async fn ctrl_c_at_the_key_prompt_restores_echo_and_writes_nothing() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let before = env.state();

    let kit = Kit::typing(&keychain, &["cloud", YES]);
    kit.term.interrupt();
    let ran = kit
        .run(&env, &["change", "cloud", "--provider", "openai"])
        .await;

    assert_eq!(ran.code, 130, "{}", ran.all());
    assert_eq!(kit.term.echo_reads(), vec![true, true, false]);
    assert!(kit.term.echo(), "echo restored");
    assert!(kit.calls().is_empty(), "{:?}", kit.calls());
    assert_eq!(env.state(), before);
}

/// Loopback to remote while named (story 4.45, DR-396: the interim refusal
/// is lifted behind 4.18b's hold, which `widening_accounts_change_move`
/// proves): a loopback Account named by a reachable project; an address
/// change and then a provider change to a remote endpoint each go through
/// after the typed id and `yes`, the sentence naming the project.
#[tokio::test]
async fn loopback_to_remote_goes_through_naming_the_reachable_project() {
    let env = env();
    let keychain = FakeSecretStore::new();
    let here = env.naming("here", "llama");
    add(
        &env,
        &keychain,
        "llama",
        "openai-compatible",
        Some(LOOPBACK_URL),
        ROUTER_CANARY,
    )
    .await;

    for args in [
        vec!["change", "llama", "--base-url", "https://remote.example/v1"],
        vec!["change", "llama", "--provider", "openai"],
    ] {
        let kit = Kit::typing(&keychain, &["llama", YES, NEW_CANARY]);
        let ran = kit.run(&env, &args).await;
        assert_eq!(ran.code, 0, "{args:?}: {}", ran.all());
        assert!(
            ran.shown.contains(&here.display().to_string()),
            "{args:?}: the sentence names the project: {}",
            ran.all()
        );
    }
    assert_eq!(
        records_of(&env.audit(), "account_changed", "llama").len(),
        1
    );
}

/// Other host while named (story 4.45, DR-396): a remote Account named by
/// a reachable project; a change to another host goes through naming the
/// project, and so does the same host with another path.
#[tokio::test]
async fn another_host_or_another_path_goes_through_naming_the_project() {
    let env = env();
    let keychain = FakeSecretStore::new();
    let here = env.naming("here", "router");
    router(&env, &keychain).await;

    let kit = Kit::typing(&keychain, &["router", YES]);
    let ran = kit
        .run(&env, &["change", "router", "--base-url", NEW_REMOTE_URL])
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(
        ran.shown.contains(&here.display().to_string()),
        "names the project: {}",
        ran.all()
    );
    assert!(kit.calls().is_empty(), "{:?}", kit.calls());

    let kit = Kit::typing(&keychain, &["router", YES]);
    let ran = kit
        .run(
            &env,
            &[
                "change",
                "router",
                "--base-url",
                "https://openrouter.example/v2",
            ],
        )
        .await;
    assert_eq!(ran.code, 0, "back, with another path: {}", ran.all());
    assert!(kit.calls().is_empty());
    assert_eq!(
        records_of(&env.audit(), "account_changed", "router").len(),
        2
    );
    assert!(
        env.user_text()
            .unwrap()
            .contains("https://openrouter.example/v2")
    );
    let sent = test_on_wire(&env, &keychain, "router", &["--model", "m"]).await;
    assert_eq!(sent.code, 0, "{}", sent.all);
    assert!(
        sent.hops[0]
            .url
            .starts_with("https://openrouter.example/v2/")
    );
}

/// Review round 1 of PR 238 (DR-312): "same endpoint" follows the
/// destination a project records (lowercased host, default port, trailing
/// `/` trimmed): a trailing-slash or host-case change reads "same
/// endpoint"; a change of the path reads "new endpoint".
#[tokio::test]
async fn a_slash_or_case_only_change_is_the_same_endpoint_but_a_path_change_is_not() {
    let env = env();
    let keychain = FakeSecretStore::new();
    router(&env, &keychain).await;

    let kit = Kit::typing(&keychain, &["router", YES]);
    let ran = kit
        .run(
            &env,
            &[
                "change",
                "router",
                "--base-url",
                "https://OpenRouter.example/api/v1/",
            ],
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.shown.contains("same endpoint"), "{}", ran.shown);
    assert!(!ran.shown.contains("new endpoint"), "{}", ran.shown);

    let kit = Kit::typing(&keychain, &["router", YES]);
    let ran = kit
        .run(
            &env,
            &[
                "change",
                "router",
                "--base-url",
                "https://openrouter.example/api/v2",
            ],
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.shown.contains("new endpoint"), "{}", ran.shown);
    assert!(!ran.shown.contains("same endpoint"), "{}", ran.shown);
}

/// Unreachable only: the only other project in the root index cannot be
/// reached; it is listed as not checked and the change proceeds (no
/// `--force` exists).
#[tokio::test]
async fn an_unreachable_project_is_listed_and_never_refuses() {
    let env = env();
    let keychain = FakeSecretStore::new();
    let gone = env.unreachable("gone", "router");
    router(&env, &keychain).await;

    let kit = Kit::typing(&keychain, &["router", YES]);
    let ran = kit
        .run(&env, &["change", "router", "--base-url", NEW_REMOTE_URL])
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.shown.contains(&gone), "{}", ran.shown);
    assert!(ran.shown.contains("not checked"), "{}", ran.shown);
    assert_eq!(
        records_of(&env.audit(), "account_changed", "router").len(),
        1
    );

    let kit = Kit::typing(&keychain, &["router", YES]);
    let ran = kit
        .run(
            &env,
            &["change", "router", "--base-url", REMOTE_URL, "--force"],
        )
        .await;
    assert_eq!(ran.code, 2, "there is no --force: {}", ran.all());
}

/// Hand edit: the provider or `base_url` edited by hand, no record: `test`
/// is refused before any Keychain read; `change` is refused as an outside
/// change naming the file, before any prompt and with no Keychain call.
#[tokio::test]
async fn a_hand_edit_is_refused_by_test_and_by_change() {
    let env = env();
    let keychain = FakeSecretStore::new();
    router(&env, &keychain).await;
    let written = env.user_text().unwrap();

    for edited in [
        written.replace(REMOTE_URL, NEW_REMOTE_URL),
        written
            .replace("provider: openai-compatible", "provider: openai")
            .replace(&format!("    base_url: {REMOTE_URL}\n"), ""),
    ] {
        assert_ne!(edited, written);
        std::fs::write(env.accounts_path(), &edited).unwrap();
        let history = env.history().len();

        let sent = test_on_wire(&env, &keychain, "router", &["--model", "m"]).await;
        assert_eq!(sent.code, 1, "{}", sent.all);
        assert_eq!((sent.gets, sent.hops.len()), (0, 0));

        let kit = Kit::typing(&keychain, &["router", YES, NEW_CANARY]);
        let ran = kit
            .run(&env, &["change", "router", "--base-url", NEW_REMOTE_URL])
            .await;
        assert_eq!(ran.code, 1, "{}", ran.all());
        assert!(ran.err.contains(USER_FILE), "names the file: {}", ran.all());
        assert_eq!(kit.term.reads(), 0, "refused before any prompt");
        assert!(kit.calls().is_empty());
        assert_eq!(env.history().len(), history);
        assert_eq!(env.user_text().unwrap(), edited);
        std::fs::write(env.accounts_path(), &written).unwrap();
    }
}

/// Undo: Undo of a provider change's History entry is refused by the
/// writer, naming the Account card (the old key is gone), and writes
/// nothing; Undo of a name edit still applies.
#[tokio::test]
async fn undo_of_a_provider_change_is_refused_and_of_a_name_edit_applies() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = kit
        .run(
            &env,
            &[
                "change",
                "cloud",
                "--provider",
                "openai-compatible",
                "--base-url",
                PROVIDER_URL,
            ],
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let change = env.history().pop().unwrap();
    let text = env.user_text();

    let err = env.user_writer().undo_any(owner(), &change.id).unwrap_err();
    assert!(err.to_string().contains(CARD), "{err}");
    assert_eq!(env.user_text(), text, "nothing written");
    let err = env
        .user_writer()
        .restore_any(owner(), &env.history()[0].id)
        .unwrap_err();
    assert!(err.to_string().contains(CARD), "{err}");
    assert_eq!(env.user_text(), text);

    let named = env
        .user_writer()
        .apply_any(
            owner(),
            am_config::ConfigEdit {
                file: USER_FILE.into(),
                ops: vec![am_config::EditOp::Set {
                    path: vec!["accounts".into(), "0".into(), "name".into()],
                    value: "Renamed".into(),
                }],
                body: None,
            },
        )
        .unwrap();
    let undone = env.user_writer().undo_any(owner(), &named.id).unwrap();
    assert_eq!(undone.kind, HistoryKind::Undo);
    assert_eq!(env.user_text(), text);
}

/// Changed since the sentence: while `change` waits at the id prompt,
/// another process edits the user file through the app. The fresh re-read
/// under `user.lock` refuses the command, to be run again; nothing of it is
/// written and no Keychain call is made.
#[tokio::test]
async fn a_file_changed_while_the_prompt_waits_refuses_the_change() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let places = env.places.clone();
    let kit = Kit::new(FakeTerminal::new(), &keychain);
    kit.term.line_and("cloud", move || {
        let guard = UserStore::locked(&places.user, Duration::from_secs(10)).unwrap();
        let writer =
            am_config::ConfigWriter::for_user_accounts(places.user.dir(), Arc::new(guard)).unwrap();
        writer
            .apply_any(
                owner(),
                am_config::ConfigEdit {
                    file: USER_FILE.into(),
                    ops: vec![am_config::EditOp::Set {
                        path: vec!["accounts".into(), "0".into(), "name".into()],
                        value: "Meanwhile".into(),
                    }],
                    body: None,
                },
            )
            .unwrap();
    });
    kit.term.line(YES);
    kit.term.line(NEW_CANARY);
    let audit = env.audit();

    let ran = kit
        .run(&env, &["change", "cloud", "--provider", "openai"])
        .await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("again"), "run it again: {}", ran.all());
    assert!(kit.calls().is_empty(), "{:?}", kit.calls());
    // The test's own edit at the prompt writes its History audit rows; the
    // command itself adds no confirmation record of any kind for `cloud`.
    let after = env.audit();
    for kind in ["account_removed", "account_added", "account_changed"] {
        assert_eq!(
            records_of(&after, kind, "cloud"),
            records_of(&audit, kind, "cloud"),
            "no new {kind} record"
        );
    }
    assert_eq!(kit.key("cloud").as_deref(), Some(CANARY));
}

/// Validation: the new provider and `base_url` pass 2.3's and 2.12's rules;
/// a refused value is refused in words (exit 1, not a usage error), never
/// echoed, with nothing written and no Keychain call.
#[tokio::test]
async fn a_refused_provider_or_address_is_never_echoed() {
    let env = env();
    let keychain = FakeSecretStore::new();
    router(&env, &keychain).await;
    let before = env.state();
    let pasted = "sk-or-pasted-canary-change-9q9q9q9q";
    let with_key = format!("https://user:{pasted}@router2.example/v1");

    for args in [
        vec![
            "change",
            "router",
            "--base-url",
            "http://router2.example/v1",
        ],
        vec!["change", "router", "--base-url", with_key.as_str()],
        vec!["change", "router", "--provider", "brave"],
        vec![
            "change",
            "router",
            "--provider",
            "anthropic",
            "--base-url",
            NEW_REMOTE_URL,
        ],
    ] {
        let kit = Kit::typing(&keychain, &["router", YES, NEW_CANARY]);
        let ran = kit.run(&env, &args).await;
        assert_eq!(ran.code, 1, "{args:?}: {}", ran.all());
        assert!(!ran.all().contains(pasted), "{args:?}: {}", ran.all());
        assert!(kit.calls().is_empty(), "{args:?}");
        assert_eq!(env.state(), before, "{args:?}");
    }
}

/// Usage (story 5.5b): of `change` only `<id> --new-key` is in it, and it
/// takes one id and no `--force`.
#[tokio::test]
async fn only_new_key_is_in_the_usage_and_takes_no_force() {
    let env = env();
    let keychain = FakeSecretStore::new();
    let kit = Kit::new(FakeTerminal::new(), &keychain);
    let ran = kit.run(&env, &["nonsense"]).await;
    assert_eq!(ran.code, 2);
    assert!(
        ran.err.contains("agentic accounts change <id> --new-key"),
        "{}",
        ran.err
    );
    assert_eq!(
        ran.err.matches("accounts change").count(),
        1,
        "no other form: {}",
        ran.err
    );
    for args in [
        vec!["change"],
        vec!["change", "a", "b"],
        vec!["change", "a", "--force"],
        vec!["change", "a", "--project", "/tmp"],
    ] {
        let ran = kit.run(&env, &args).await;
        assert_eq!(ran.code, 2, "{args:?}: {}", ran.all());
    }
    assert!(kit.calls().is_empty());
}

/// Loopback-HTTP MCP: a reachable project enables a `transport: http` MCP
/// server on this Mac (`http://127.0.0.1:<port>`, `https://localhost`,
/// `https://[::1]`): `change --new-key` is refused before any prompt, naming
/// the project and the server, with nothing written and no Keychain call;
/// `test` still runs. Stories 5.5a and 5.5b: the refusal stays with the
/// command line; an add, a change and a remove on the card, which has the
/// session and the token, are made.
#[tokio::test]
async fn a_loopback_http_mcp_server_refuses_the_account_commands() {
    for url in [
        "http://127.0.0.1:3001/mcp",
        "https://localhost/mcp",
        "https://[::1]:8443/mcp",
    ] {
        let env = env();
        let keychain = FakeSecretStore::new();
        cloud(&env, &keychain).await;
        let child = env.project(
            "child",
            &[
                ("company.yaml", COMPANY.to_string()),
                ("tools.yaml", http_tools("loop-notes", url)),
            ],
        );
        let before = env.state();
        let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
        let ran = kit.run(&env, &NEW_KEY).await;
        assert_eq!(ran.code, 1, "{url}: {}", ran.all());
        assert!(
            ran.err.contains(&child.display().to_string()),
            "{url}: names the project: {}",
            ran.all()
        );
        assert!(
            ran.err.contains("loop-notes"),
            "{url}: names the server: {}",
            ran.all()
        );
        assert_eq!(kit.term.reads(), 0, "{url}");
        assert!(kit.calls().is_empty(), "{url}");
        assert_eq!(env.state(), before, "{url}");
        let sent = test_on_wire(&env, &keychain, "cloud", &[]).await;
        assert_eq!(sent.code, 0, "{url}: test still runs: {}", sent.all);

        add(&env, &keychain, "cloud2", "anthropic", None, ROTATED).await;
        let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
        let ran = kit
            .run(&env, &["change", "cloud", "--provider", "openai"])
            .await;
        assert_eq!(ran.code, 0, "{url}: on the card: {}", ran.all());
        let kit = Kit::typing(&keychain, &["cloud", YES]);
        let ran = kit.run(&env, &["remove", "cloud"]).await;
        assert_eq!(ran.code, 0, "{url}: {}", ran.all());
    }
}

/// Remote HTTP MCP: a `transport: http` server at `https://mcp.example`
/// counts for none of the Account commands.
#[tokio::test]
async fn a_remote_http_mcp_server_refuses_no_account_command() {
    let env = env();
    let keychain = FakeSecretStore::new();
    let _remote = env.project(
        "remote",
        &[
            ("company.yaml", COMPANY.to_string()),
            (
                "tools.yaml",
                http_tools("far-notes", "https://mcp.example/mcp"),
            ),
        ],
    );
    cloud(&env, &keychain).await;
    add(&env, &keychain, "cloud2", "anthropic", None, ROTATED).await;

    let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = kit
        .run(
            &env,
            &[
                "change",
                "cloud",
                "--provider",
                "openai-compatible",
                "--base-url",
                PROVIDER_URL,
            ],
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());

    let kit = Kit::typing(&keychain, &["cloud2", YES]);
    let ran = kit.run(&env, &["remove", "cloud2"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
}

/// Not interactive: a pipe on stdin is refused in words naming the
/// terminal rule before anything is read or written, with no Keychain
/// call (since story 5.5b on `--new-key`, the form that is left).
#[tokio::test]
async fn change_from_a_pipe_is_refused_before_anything_is_read() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let before = env.state();

    let kit = Kit::new(FakeTerminal::piped(), &keychain);
    kit.term.line("cloud");
    kit.term.line(YES);
    kit.term.line(NEW_CANARY);
    let ran = kit.run(&env, &NEW_KEY).await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("interactive terminal"), "{}", ran.all());
    assert!(ran.err.contains("--new-key"), "{}", ran.all());
    assert_eq!(kit.term.reads(), 0);
    assert!(kit.calls().is_empty());
    assert_eq!(env.state(), before);
}

/// A reconciled write whose record never committed: the file write of a
/// provider change completes but its History commit does not (the
/// `AfterRename` fail point); the next lock records the History entry, and
/// the Account has no live record. Running `change` again with the same
/// values stores the new key and writes only the records, no History
/// entry.
#[tokio::test]
async fn a_reconciled_write_whose_record_never_committed_gets_only_the_record() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let args = [
        "change",
        "cloud",
        "--provider",
        "openai-compatible",
        "--base-url",
        PROVIDER_URL,
    ];
    let app_data = env.app_data();
    am_app::runtime::testing::fail_writer_at(&app_data, Some(am_config::FailPoint::AfterRename));
    let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = kit.run(&env, &args).await;
    am_app::runtime::testing::fail_writer_at(&app_data, None);
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        env.user_text().unwrap().contains(PROVIDER_URL),
        "the file was written"
    );

    let history = env.history().len();

    let again = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = again.run(&env, &args).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(again.key("cloud").as_deref(), Some(NEW_CANARY));
    let added = records_of(&env.audit(), "account_added", "cloud");
    assert!(
        has(added.last().unwrap(), "host", "router.example"),
        "{added:?}"
    );
    // Review fix G-record (2026-11-23): the reconciled entry, then the
    // record-only confirmation's own History entry (before equals after),
    // committed with the `account_added` in one transaction.
    let entries = env.history();
    assert_eq!(
        entries.len(),
        history + 2,
        "the reconciled entry, then the confirmation's entry"
    );
    let last = entries.last().unwrap();
    assert_eq!(
        last.after,
        env.user_text().unwrap().as_bytes(),
        "the file the first run wrote"
    );
    assert_eq!(last.before, last.after);
    assert_committed_with(&env.audit(), added.last().unwrap(), &last.id);
    let sent = test_on_wire(&env, &keychain, "cloud", &["--model", "m"]).await;
    assert_eq!(sent.code, 0, "{}", sent.all);
    assert!(sent.carried(NEW_CANARY));
}

// ============================================ review fixes (2026-11-23)

/// The provider change of `cloud` to openai-compatible at router.example.
const TO_ROUTER: [&str; 6] = [
    "change",
    "cloud",
    "--provider",
    "openai-compatible",
    "--base-url",
    PROVIDER_URL,
];

/// G-record (Quick 1, AD-15 *Record*): after a provider change the user
/// store's `account_added` for the id was committed in the same transaction
/// as the file's History entry: its head is that entry's History commit,
/// at the same time, and no `config.recorded` head comes before it.
#[tokio::test]
async fn a_provider_changes_confirmation_commits_with_its_history_entry() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;

    let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = kit.run(&env, &TO_ROUTER).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let audit = env.audit();
    let added = records_of(&audit, "account_added", "cloud");
    assert_eq!(added.len(), 2, "{audit}");
    let last = env.history().pop().unwrap();
    assert_eq!(last.kind, HistoryKind::Edit);
    assert_committed_with(&audit, &added[1], &last.id);
}

/// A note of `kind` for `id` (anthropic at api.anthropic.com).
fn note_of(kind: &str, id: &str) -> AuditNote {
    AuditNote {
        action: if kind == "account_removed" {
            "config.narrowed".into()
        } else {
            "config.widened".into()
        },
        target: id.into(),
        args: [
            ("kind", kind),
            ("file", USER_FILE),
            ("account", id),
            ("provider", "anthropic"),
            ("scheme", "https"),
            ("host", "api.anthropic.com"),
            ("port", "443"),
            ("new_provider", "anthropic"),
            ("new_scheme", "https"),
            ("new_host", "api.anthropic.com"),
            ("new_port", "443"),
            ("references", ""),
            ("key", "stored"),
            ("confirmation", "typed_id_yes_new_key"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect(),
    }
}

/// G-record (Adversarial 2): `UserStore::record_config_notes` writes only
/// non-granting kinds. An `account_added` or `account_changed` note is
/// refused and nothing is written; `account_removed` and `account_key_set`
/// are accepted.
#[tokio::test]
async fn record_config_notes_refuses_the_granting_kinds() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let after = env.history().pop().unwrap().after_sha256;
    let store = UserStore::locked(&env.places.user, Duration::from_secs(10)).unwrap();

    for kind in ["account_added", "account_changed"] {
        let before = env.audit();
        let result =
            store.record_config_notes(&owner(), USER_FILE, &after, &[note_of(kind, "cloud")]);
        assert!(result.is_err(), "{kind} is refused");
        assert_eq!(env.audit(), before, "{kind}: nothing written");
    }
    for kind in ["account_removed", "account_key_set"] {
        store
            .record_config_notes(&owner(), USER_FILE, &after, &[note_of(kind, "cloud")])
            .unwrap_or_else(|e| panic!("{kind} is accepted: {e}"));
        assert_eq!(records_of(&env.audit(), kind, "cloud").len(), 1, "{kind}");
    }
}

/// G-record (Quick 1): a `config.recorded` head carrying an
/// `account_added` is not read as a confirmation by the Key-use check:
/// `spare`, listed unconfirmed, stays refused before any Keychain read
/// whether or not the store took the forged record.
#[tokio::test]
async fn a_recorded_account_added_is_never_a_confirmation() {
    let env = env();
    let keychain = FakeSecretStore::with("spare", CANARY);
    listed_unconfirmed(&env, "spare");
    let after = env.history().pop().unwrap().after_sha256;
    {
        let store = UserStore::locked(&env.places.user, Duration::from_secs(10)).unwrap();
        let _ = store.record_config_notes(
            &owner(),
            USER_FILE,
            &after,
            &[note_of("account_added", "spare")],
        );
    }

    let sent = test_on_wire(&env, &keychain, "spare", &[]).await;
    assert_eq!(sent.code, 1, "{}", sent.all);
    assert_eq!(
        (sent.gets, sent.hops.len()),
        (0, 0),
        "no key read, nothing sent"
    );
}

/// Adversarial 1: a provider change cloud P (anthropic) to Q
/// (openai-compatible at router.example) replaces the Keychain entry, then
/// the file write fails before the rename. The refusal, `list` and `test`
/// name Confirm… on the card (story 5.5b; the flags before it); a
/// confirmation that names no destination then defaults to Q at R, its
/// sentence says the entry already holds a key typed for Q, and it never
/// confirms P.
#[tokio::test]
async fn an_interrupted_provider_change_finishes_at_its_new_destination() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let app_data = env.app_data();
    am_app::runtime::testing::fail_writer_at(&app_data, Some(am_config::FailPoint::BeforeRename));
    let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = kit.run(&env, &TO_ROUTER).await;
    am_app::runtime::testing::fail_writer_at(&app_data, None);

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(names_confirm(&ran.err, "cloud"), "{}", ran.err);
    // Quick 6 (as far as it is reachable here): the key was replaced, and
    // the words say so.
    assert!(!ran.err.contains("no key was stored"), "{}", ran.err);
    assert_eq!(kit.key("cloud").as_deref(), Some(NEW_CANARY));
    let line = list_line(&env, &keychain, "cloud").await;
    assert!(names_confirm(&line, "cloud"), "{line}");
    let sent = test_on_wire(&env, &keychain, "cloud", &[]).await;
    assert_eq!(sent.code, 1, "{}", sent.all);
    assert!(names_confirm(&sent.all, "cloud"), "{}", sent.all);
    assert_eq!((sent.gets, sent.hops.len()), (0, 0));

    let again = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = again.run(&env, &["change", "cloud"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let shown = ran.shown.to_lowercase();
    assert!(
        shown.contains("router.example"),
        "defaults to R: {}",
        ran.shown
    );
    assert!(
        shown.contains("already holds a key") && shown.contains("openai-compatible"),
        "says the entry holds a key typed for Q: {}",
        ran.shown
    );
    assert!(again.calls().iter().all(|c| !c.starts_with("get:")));
    let added = records_of(&env.audit(), "account_added", "cloud");
    let latest = added.last().unwrap();
    assert!(has(latest, "provider", "openai-compatible"), "{latest}");
    assert!(has(latest, "host", "router.example"), "{latest}");
    assert_eq!(
        added
            .iter()
            .filter(|l| has(l, "provider", "anthropic"))
            .count(),
        1,
        "P is never confirmed again: {added:?}"
    );
    assert!(env.user_text().unwrap().contains(PROVIDER_URL));
    let sent = test_on_wire(&env, &keychain, "cloud", &["--model", "m"]).await;
    assert_eq!(sent.code, 0, "{}", sent.all);
    assert!(sent.hops[0].url.starts_with("https://router.example/"));
    assert!(sent.carried(NEW_CANARY) && !sent.carried(CANARY));
}

/// G-keyfor (Quick 2, Adversarial 4): the Keychain `delete` fails during a
/// provider change, so the entry still holds P's key. After a `remove`, an
/// `add` of the id says the held key was last confirmed for P (anthropic at
/// api.anthropic.com), not for Q (router.example).
#[tokio::test]
async fn a_failed_delete_leaves_the_held_key_named_for_its_old_destination() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    kit.store.refuse_delete.store(true, Ordering::SeqCst);
    let ran = kit.run(&env, &TO_ROUTER).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(
        kit.key("cloud").as_deref(),
        Some(CANARY),
        "the old key stays"
    );

    // Story 4.52: only a removal that keeps the key leaves it there.
    let kit = Kit::typing(&keychain, &["cloud", YES]);
    let ran = kit.run(&env, &["remove", "cloud", "--keep-key"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());

    let kit = Kit::typing(&keychain, &["cloud", CANARY]);
    let ran = kit
        .run(&env, &["add", "cloud", "--provider", "anthropic"])
        .await;
    assert!(
        ran.shown.contains("last confirmed for provider anthropic"),
        "{}",
        ran.shown
    );
    assert!(!ran.shown.contains("router.example"), "{}", ran.shown);
}

/// Adversarial 5: an http MCP server reaching this Mac by any form the
/// loader accepts (unspecified addresses, IPv4-mapped, another 127/8
/// address, `localhost.` and `*.localhost`) makes `change --new-key` refuse,
/// naming the server, with nothing written. (On `add`, then on every
/// `change`, until stories 5.5a and 5.5b took them off the command line.)
#[tokio::test]
async fn every_form_of_a_loopback_http_mcp_server_refuses_new_key() {
    for url in [
        "https://0.0.0.0/mcp",
        "https://[::]/mcp",
        "https://[::ffff:127.0.0.1]/mcp",
        "https://127.0.0.2/mcp",
        "https://localhost./mcp",
        "https://x.localhost/mcp",
    ] {
        let env = env();
        let keychain = FakeSecretStore::new();
        let child = env.project(
            "child",
            &[
                ("company.yaml", COMPANY.to_string()),
                ("tools.yaml", http_tools("loop-notes", url)),
            ],
        );
        cloud(&env, &keychain).await;
        let before = env.state();
        let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
        let ran = kit.run(&env, &NEW_KEY).await;
        assert_eq!(ran.code, 1, "{url}: {}", ran.all());
        assert!(ran.err.contains("loop-notes"), "{url}: {}", ran.all());
        assert!(
            ran.err.contains(&child.display().to_string()),
            "{url}: {}",
            ran.all()
        );
        assert_eq!(kit.term.reads(), 0, "{url}");
        assert_eq!(env.state(), before, "{url}: nothing written");
    }
}

/// Adversarial 6: an `agentic serve` record for the new loopback port
/// appears while the prompt waits; the change is refused under the lock,
/// naming the port, with nothing written and no Keychain call.
#[tokio::test]
async fn a_server_on_the_new_port_since_the_sentence_refuses_the_change() {
    let env = env();
    let keychain = FakeSecretStore::new();
    add(
        &env,
        &keychain,
        "router",
        "openai-compatible",
        Some(LOOPBACK_URL),
        ROUTER_CANARY,
    )
    .await;
    let before = env.state();
    let serving = env.places.user.serving_dir();
    let kit = Kit::new(FakeTerminal::new(), &keychain);
    kit.term.line_and("router", move || {
        std::fs::create_dir_all(&serving).unwrap();
        std::fs::write(serving.join(std::process::id().to_string()), "9090\n").unwrap();
    });
    kit.term.line(YES);

    let ran = kit
        .run(
            &env,
            &["change", "router", "--base-url", LOOPBACK_OTHER_PORT],
        )
        .await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("9090"), "names the port: {}", ran.all());
    assert!(kit.calls().is_empty(), "{:?}", kit.calls());
    assert_eq!(env.state(), before, "nothing written");
}

// ======================================= follow-up review fixes (2026-11-23)

/// A key pasted into the path of a `--base-url` (a canary).
const PATH_CANARY: &str = "sk-ant-api03-pathcanary-0123456789abcdef";

/// Follow-up 1: `change cloud --provider openai-compatible --base-url
/// https://router.example/<key>/v1` with the id, `yes` and a new key is
/// refused before any record or Keychain call: no `account_removed`, no
/// `account_key_set`, the Keychain untouched. The pasted key is in no
/// output (the sentence included), no file, no audit entry, and not in
/// `list` or `test` afterwards; the old confirmation still governs.
#[tokio::test]
async fn a_key_pasted_into_the_base_url_is_refused_before_anything_is_recorded() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let before = env.state();
    let url = format!("https://router.example/{PATH_CANARY}/v1");

    let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = kit
        .run(
            &env,
            &[
                "change",
                "cloud",
                "--provider",
                "openai-compatible",
                "--base-url",
                url.as_str(),
            ],
        )
        .await;

    assert_eq!(
        ran.code,
        1,
        "{}",
        ran.all().replace(PATH_CANARY, "<canary>")
    );
    assert!(
        kit.calls().is_empty(),
        "no Keychain call: {:?}",
        kit.calls()
    );
    assert_eq!(kit.key("cloud").as_deref(), Some(CANARY));
    let audit = env.audit();
    assert_eq!(records_of(&audit, "account_removed", "cloud").len(), 0);
    assert_eq!(records_of(&audit, "account_key_set", "cloud").len(), 0);
    assert_eq!(env.state(), before, "nothing written");

    let line = list_line(&env, &keychain, "cloud").await;
    assert!(!line.contains(PATH_CANARY), "list: {line}");
    let sent = test_on_wire(&env, &keychain, "cloud", &[]).await;
    assert!(!sent.all.contains(PATH_CANARY), "test: {}", sent.all);
    assert_eq!(sent.code, 0, "the old confirmation governs: {}", sent.all);
    assert_no_key_leaked(&env, &[&ran], &[PATH_CANARY, NEW_CANARY]);
}

/// Follow-up 2. The race the review names (a removal committed between the
/// two pre-prompt reads of the live record and the latest sequence) needs a
/// hook between those reads, and none exists outside `src/`. This test
/// covers the nearest case it can build: while the id prompt of an address
/// change waits, another process commits a provider-change
/// `account_removed` for the id (no `account_key_set`). Under the lock the
/// change is refused, and no `account_changed` is written; the Account
/// stays with no live record (no key used).
#[tokio::test]
async fn an_address_change_is_refused_when_a_removal_commits_while_it_waits() {
    let env = env();
    let keychain = FakeSecretStore::new();
    router(&env, &keychain).await;
    let places = env.places.clone();
    let kit = Kit::new(FakeTerminal::new(), &keychain);
    kit.term.line_and("router", move || {
        let after = UserReader::open(&places.user)
            .unwrap()
            .config_history(None)
            .unwrap()
            .pop()
            .unwrap()
            .after_sha256;
        let store = UserStore::locked(&places.user, Duration::from_secs(10)).unwrap();
        let removed = AuditNote {
            action: "config.narrowed".into(),
            target: "router".into(),
            args: [
                ("kind", "account_removed"),
                ("file", USER_FILE),
                ("account", "router"),
                ("reason", "provider_change"),
                ("key_for_provider", "openai"),
                ("key_for_scheme", "https"),
                ("key_for_host", "api.openai.com"),
                ("key_for_port", "443"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        };
        store
            .record_config_notes(&owner(), USER_FILE, &after, &[removed])
            .unwrap();
    });
    kit.term.line(YES);

    let ran = kit
        .run(&env, &["change", "router", "--base-url", NEW_REMOTE_URL])
        .await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("again"), "{}", ran.all());
    assert!(kit.calls().is_empty(), "{:?}", kit.calls());
    let audit = env.audit();
    assert!(
        records_of(&audit, "account_changed", "router").is_empty(),
        "{audit}"
    );
    assert!(
        env.user_text().unwrap().contains(REMOTE_URL),
        "the file is unchanged"
    );
    let sent = test_on_wire(&env, &keychain, "router", &["--model", "m"]).await;
    assert_eq!(sent.code, 1, "{}", sent.all);
    assert_eq!((sent.gets, sent.hops.len()), (0, 0));
}

// ===================== story 4.48: `change <id> --new-key`, and the key shape

/// `cloud` (anthropic) with its key replaced.
const NEW_KEY: [&str; 3] = ["change", "cloud", "--new-key"];
/// What finishes an interrupted replacement of `cloud`'s key.
const FINISH: &str = "agentic accounts change cloud --new-key";

/// Runs the command on its own thread and tells whether it crashed there
/// (a panic injected by [`Recording::crash_at`]).
fn crashes(kit: &Kit, env: &Env, args: &[&str]) -> bool {
    std::thread::scope(|s| {
        s.spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(kit.run(env, args))
                .code
        })
        .join()
        .is_err()
    })
}

/// No key of `id` is used, and every place that says so names
/// `change <id> --new-key`, never the flags of a provider change and never
/// a removal.
async fn refused_naming_new_key(env: &Env, keychain: &Arc<FakeSecretStore>, id: &str, at: &str) {
    let finish = format!("agentic accounts change {id} --new-key");
    let sent = test_on_wire(env, keychain, id, &["--model", "m"]).await;
    assert_eq!(sent.code, 1, "{at}: {}", sent.all);
    assert_eq!((sent.gets, sent.hops.len()), (0, 0), "{at}: no key used");
    let line = list_line(env, keychain, id).await;
    assert!(line.contains("unconfirmed"), "{at}: {line}");
    let checked = am_app::key_use::check(&env.places, id)
        .err()
        .unwrap_or_else(|| panic!("{at}: the key-use check refuses"))
        .words(id);
    for words in [&sent.all, &line, &checked] {
        assert!(words.contains(&finish), "{at}: {words}");
        assert!(!words.contains("--provider"), "{at}: {words}");
        assert!(!words.contains("--base-url"), "{at}: {words}");
        assert!(!words.contains("was removed"), "{at}: {words}");
    }
}

/// The app writes `id`'s entry with no confirmation record, as a write
/// whose record was never committed leaves it.
fn app_moves(env: &Env, id: &str, provider: &str, url: Option<&str>, key: am_config::KeyState) {
    let writer = env.user_writer();
    let now = am_config::accounts_file(env.places.user.dir());
    writer
        .apply_with_audit_any(
            owner(),
            am_config::change_account_edit(&now, id, provider, url, key).unwrap(),
            now.sha256.as_deref().unwrap(),
            Vec::new(),
        )
        .unwrap();
}

/// `change <id> --new-key` is refused before any prompt, with no Keychain
/// call and nothing written; gives its words.
async fn refused_before_any_prompt(
    env: &Env,
    keychain: &Arc<FakeSecretStore>,
    id: &str,
    at: &str,
) -> String {
    let before = env.state();
    let kit = Kit::typing(keychain, &[id, YES, ROTATED]);
    let ran = kit.run(env, &["change", id, "--new-key"]).await;
    assert_eq!(ran.code, 1, "{at}: {}", ran.all());
    assert_eq!(kit.term.reads(), 0, "{at}: no prompt");
    assert_eq!(ran.shown, "", "{at}: no sentence");
    assert!(kit.calls().is_empty(), "{at}: {:?}", kit.calls());
    assert_eq!(env.state(), before, "{at}: nothing written");
    ran.err
}

/// Row 1: the id and `yes`, then a new key: one delete, one set, no read of
/// the old key; the file and every project stay as they were; one History
/// entry and the records name the replacement; only the new key is sent.
#[tokio::test]
async fn a_new_key_replaces_only_the_key() {
    let env = env();
    let keychain = FakeSecretStore::new();
    let here = env.naming("here", "cloud");
    let gone = env.unreachable("gone", "cloud");
    cloud(&env, &keychain).await;
    let file = env.user_text();
    let project = snapshot(&here);
    let history = env.history().len();

    let kit = Kit::typing(&keychain, &["cloud", YES, ROTATED]);
    let ran = kit.run(&env, &NEW_KEY).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(kit.calls(), vec!["delete:cloud", "set:cloud"]);
    assert_eq!(kit.term.echo_reads(), vec![true, true, false]);
    assert_eq!(kit.term.timeouts()[0], Some(Duration::from_secs(120)));
    assert_eq!(kit.key("cloud").as_deref(), Some(ROTATED));
    for part in [
        "'cloud'",
        "anthropic",
        "api.anthropic.com",
        "seats/alpha.md",
        "not checked",
        "revoke",
        &here.display().to_string(),
        &gone,
    ] {
        assert!(ran.shown.contains(part), "{part}: {}", ran.shown);
    }
    assert!(!ran.shown.contains("held until"), "{}", ran.shown);
    let last = ran.out.lines().last().unwrap_or_default();
    assert!(
        last.contains("old key still works") && last.contains("revoke"),
        "{}",
        ran.out
    );

    assert_eq!(env.user_text(), file, "the Accounts file is byte-identical");
    assert_eq!(snapshot(&here), project, "the project is byte-identical");
    let entries = env.history();
    assert_eq!(entries.len(), history + 1);
    let entry = entries.last().unwrap();
    assert_eq!(entry.before, entry.after);
    assert_eq!(entry.actor, owner());

    let audit = env.audit();
    let removed = records_of(&audit, "account_removed", "cloud");
    let set = records_of(&audit, "account_key_set", "cloud");
    let added = records_of(&audit, "account_added", "cloud");
    assert_eq!((removed.len(), set.len(), added.len()), (1, 1, 2));
    assert!(has(&removed[0], "reason", "key_replaced"), "{}", removed[0]);
    for note in [&removed[0], &set[0]] {
        for (key, value) in [
            ("key_for_provider", "anthropic"),
            ("key_for_scheme", "https"),
            ("key_for_host", "api.anthropic.com"),
            ("key_for_port", "443"),
        ] {
            assert!(has(note, key, value), "{key}={value}: {note}");
        }
    }
    for (key, value) in [
        ("provider", "anthropic"),
        ("scheme", "https"),
        ("host", "api.anthropic.com"),
        ("port", "443"),
        ("key", "stored"),
        ("replaces", "anthropic https://api.anthropic.com:443"),
        ("confirmation", "typed_id_yes_new_key"),
    ] {
        assert!(has(&added[1], key, value), "{key}={value}: {}", added[1]);
    }
    assert!(seq_of(&removed[0]) < seq_of(&set[0]));
    assert!(seq_of(&set[0]) < seq_of(&added[1]));
    assert_committed_with(&audit, &added[1], &entry.id);

    let sent = test_on_wire(&env, &keychain, "cloud", &[]).await;
    assert_eq!(sent.code, 0, "{}", sent.all);
    assert!(sent.carried(ROTATED) && !sent.carried(CANARY));
    assert_no_key_leaked(&env, &[&ran], &[CANARY, ROTATED]);
}

/// Row 1, an `openai-compatible` Account: its address stays.
#[tokio::test]
async fn a_new_key_of_a_compatible_account_keeps_its_address() {
    let env = env();
    let keychain = FakeSecretStore::new();
    router(&env, &keychain).await;
    let file = env.user_text();
    let kit = Kit::typing(&keychain, &["router", YES, NEW_CANARY]);
    let ran = kit.run(&env, &["change", "router", "--new-key"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(kit.calls(), vec!["delete:router", "set:router"]);
    assert!(ran.shown.contains(REMOTE_URL), "{}", ran.shown);
    assert_eq!(env.user_text(), file);
    let sent = test_on_wire(&env, &keychain, "router", &["--model", "m"]).await;
    assert!(sent.hops[0].url.starts_with("https://openrouter.example/"));
    assert!(sent.carried(NEW_CANARY) && !sent.carried(ROUTER_CANARY));
}

/// Row 2: every way of not confirming, and a stdin that is no terminal.
#[tokio::test]
async fn a_refused_new_key_makes_no_keychain_call_and_writes_nothing() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let before = env.state();
    type Script = fn(&FakeTerminal);
    let ways: [(&str, i32, Script); 9] = [
        ("a wrong id", 1, |t| {
            t.line("clod");
            t.line(YES);
            t.line(ROTATED);
        }),
        ("no", 1, |t| {
            t.line("cloud");
            t.line("no");
            t.line(ROTATED);
        }),
        ("y", 1, |t| {
            t.line("cloud");
            t.line("y");
            t.line(ROTATED);
        }),
        ("the id times out", 1, |t| t.time_out()),
        ("Ctrl-C at the id", 130, |t| t.interrupt()),
        ("Ctrl-C at yes", 130, |t| {
            t.line("cloud");
            t.interrupt();
        }),
        ("Ctrl-C at the key", 130, |t| {
            t.line("cloud");
            t.line(YES);
            t.interrupt();
        }),
        ("Ctrl-C after the key", 130, |t| {
            t.line("cloud");
            t.line(YES);
            t.line(ROTATED);
            t.interrupt();
        }),
        ("an empty key", 1, |t| {
            t.line("cloud");
            t.line(YES);
            t.line("  ");
        }),
    ];
    for (what, code, script) in ways {
        let kit = Kit::new(FakeTerminal::new(), &keychain);
        script(&kit.term);
        let ran = kit.run(&env, &NEW_KEY).await;
        assert_eq!(ran.code, code, "{what}: {}", ran.all());
        assert!(kit.calls().is_empty(), "{what}: {:?}", kit.calls());
        assert_eq!(env.state(), before, "{what}: nothing written");
        assert!(kit.term.echo(), "{what}: echo is back");
    }
    let kit = Kit::new(FakeTerminal::piped(), &keychain);
    let ran = kit.run(&env, &NEW_KEY).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("interactive terminal"), "{}", ran.err);
    assert_eq!((kit.term.reads(), kit.calls().len()), (0, 0));
    assert_eq!(env.state(), before);
    let sent = test_on_wire(&env, &keychain, "cloud", &[]).await;
    assert!(sent.code == 0 && sent.carried(CANARY), "{}", sent.all);
}

/// Row 3: the process dies before the delete, after it, after the set
/// (before `account_key_set`), and in the last write (after that note).
#[tokio::test]
async fn a_crash_at_any_step_is_finished_by_the_same_command() {
    for at in [
        "before delete",
        "after delete",
        "after set",
        "before the rename",
        "after the rename",
    ] {
        let env = env();
        let keychain = FakeSecretStore::new();
        cloud(&env, &keychain).await;
        let file = env.user_text();
        let kit = Kit::typing(&keychain, &["cloud", YES, ROTATED]);
        let point = match at {
            "before the rename" => Some(am_config::FailPoint::BeforeRename),
            "after the rename" => Some(am_config::FailPoint::AfterRename),
            _ => None,
        };
        if point.is_some() {
            let app_data = env.app_data();
            am_app::runtime::testing::fail_writer_at(&app_data, point);
            let ran = kit.run(&env, &NEW_KEY).await;
            am_app::runtime::testing::fail_writer_at(&app_data, None);
            assert_eq!(ran.code, 1, "{at}: {}", ran.all());
            assert!(ran.err.contains(FINISH), "{at}: {}", ran.err);
            assert!(!ran.err.contains("--provider"), "{at}: {}", ran.err);
        } else {
            *kit.store.crash_at.lock().unwrap() = Some(at);
            assert!(crashes(&kit, &env, &NEW_KEY), "{at}: it crashed");
        }
        let audit = env.audit();
        assert_eq!(records_of(&audit, "account_removed", "cloud").len(), 1);
        assert_eq!(
            records_of(&audit, "account_key_set", "cloud").len(),
            usize::from(point.is_some()),
            "{at}"
        );
        refused_naming_new_key(&env, &keychain, "cloud", at).await;
        assert_eq!(env.user_text(), file, "{at}");

        let again = Kit::typing(&keychain, &["cloud", YES, SECOND_ROTATED]);
        let ran = again.run(&env, &NEW_KEY).await;
        assert_eq!(ran.code, 0, "{at}: {}", ran.all());
        assert_eq!(again.calls(), vec!["delete:cloud", "set:cloud"], "{at}");
        assert_eq!(env.user_text(), file, "{at}");
        let sent = test_on_wire(&env, &keychain, "cloud", &[]).await;
        assert_eq!(sent.code, 0, "{at}: {}", sent.all);
        assert!(sent.carried(SECOND_ROTATED), "{at}");
        assert!(!sent.carried(CANARY) && !sent.carried(ROTATED), "{at}");
        assert_no_key_leaked(&env, &[&ran], &[CANARY, ROTATED, SECOND_ROTATED]);
    }
}

/// Row 4: a Keychain that refuses the delete, or the set.
#[tokio::test]
async fn a_keychain_failure_names_new_key_as_the_way_to_finish() {
    for delete in [true, false] {
        let env = env();
        let keychain = FakeSecretStore::new();
        cloud(&env, &keychain).await;
        let kit = Kit::typing(&keychain, &["cloud", YES, ROTATED]);
        kit.store.refuse_delete.store(delete, Ordering::SeqCst);
        kit.store.refuse_set.store(!delete, Ordering::SeqCst);
        let ran = kit.run(&env, &NEW_KEY).await;
        assert_eq!(ran.code, 1, "{}", ran.all());
        assert!(ran.err.contains("Keychain"), "{}", ran.err);
        assert!(ran.err.contains(FINISH), "{}", ran.err);
        assert!(!ran.err.contains("--provider"), "{}", ran.err);
        refused_naming_new_key(&env, &keychain, "cloud", "a refusing Keychain").await;
        let again = Kit::typing(&keychain, &["cloud", YES, ROTATED]);
        let ran = again.run(&env, &NEW_KEY).await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        assert_no_key_leaked(&env, &[&ran], &[CANARY, ROTATED]);
    }
}

/// Row 5: an Account `migrate` left unconfirmed: the sentence shows where
/// the file sends its calls before the id is asked; then it is confirmed.
#[tokio::test]
async fn new_key_completes_a_first_confirmation() {
    let env = env();
    let keychain = FakeSecretStore::with("spare", CANARY);
    listed_unconfirmed(&env, "spare");
    let before = env.state();
    let kit = Kit::typing(&keychain, &["no"]);
    let ran = kit.run(&env, &["change", "spare", "--new-key"]).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.shown
            .contains("provider anthropic at https://api.anthropic.com:443"),
        "the file's destination, before the id: {}",
        ran.shown
    );
    assert_eq!(env.state(), before);

    let kit = Kit::typing(&keychain, &["spare", YES, ROTATED]);
    let ran = kit.run(&env, &["change", "spare", "--new-key"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(kit.calls(), vec!["delete:spare", "set:spare"]);
    let audit = env.audit();
    let removed = records_of(&audit, "account_removed", "spare");
    assert!(has(&removed[0], "reason", "key_replaced"), "{}", removed[0]);
    let added = records_of(&audit, "account_added", "spare");
    assert!(has(&added[0], "replaces", "none"), "{}", added[0]);
    let sent = test_on_wire(&env, &keychain, "spare", &[]).await;
    assert!(sent.code == 0 && sent.carried(ROTATED), "{}", sent.all);
    assert!(!sent.carried(CANARY));
}

/// Row 5: that finishing run interrupted in turn, before and after
/// `account_key_set`.
#[tokio::test]
async fn an_interrupted_first_confirmation_names_new_key() {
    for at in ["after delete", "after the note"] {
        let env = env();
        let keychain = FakeSecretStore::with("spare", CANARY);
        listed_unconfirmed(&env, "spare");
        let args = ["change", "spare", "--new-key"];
        let kit = Kit::typing(&keychain, &["spare", YES, ROTATED]);
        if at == "after delete" {
            *kit.store.crash_at.lock().unwrap() = Some(at);
            assert!(crashes(&kit, &env, &args), "{at}");
        } else {
            let app_data = env.app_data();
            let point = Some(am_config::FailPoint::BeforeRename);
            am_app::runtime::testing::fail_writer_at(&app_data, point);
            let ran = kit.run(&env, &args).await;
            am_app::runtime::testing::fail_writer_at(&app_data, None);
            assert_eq!(ran.code, 1, "{}", ran.all());
        }
        refused_naming_new_key(&env, &keychain, "spare", at).await;
        let again = Kit::typing(&keychain, &["spare", YES, ROTATED]);
        let ran = again.run(&env, &args).await;
        assert_eq!(ran.code, 0, "{at}: {}", ran.all());
    }
}

/// `router` and the unconfirmed `spare`, whose confirmation in the terminal
/// was cut in its last write: the id, `yes` and the key typed, the key
/// stored, the record pending.
async fn spare_cut_in_the_terminal() -> (Env, Arc<FakeSecretStore>) {
    let env = env();
    let keychain = FakeSecretStore::with("spare", CANARY);
    router(&env, &keychain).await;
    listed_unconfirmed(&env, "spare");
    let point = Some(am_config::FailPoint::AfterRename);
    am_app::runtime::testing::fail_writer_at(&env.app_data(), point);
    let cut = Kit::typing(&keychain, &["spare", YES, ROTATED]);
    let ran = cut.run(&env, &["change", "spare", "--new-key"]).await;
    am_app::runtime::testing::fail_writer_at(&env.app_data(), None);
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(cut.key("spare").as_deref(), Some(ROTATED), "stored");
    assert!(records_of(&env.audit(), "account_added", "spare").is_empty());
    (env, keychain)
}

/// The one pending write: its id, and the owner's words (DR-460) for `id`
/// with the time it was confirmed, in the zone the person reads.
fn pending_finish(env: &Env, id: &str) -> (String, String) {
    am_app::runtime::testing::display_zone(Some("Asia/Kolkata"));
    let zone = jiff::tz::TimeZone::get("Asia/Kolkata").unwrap();
    let reader = UserReader::open(&env.places.user).unwrap();
    let pending = reader.config_intents().unwrap();
    assert_eq!(pending.len(), 1, "one write waits");
    let at: jiff::Timestamp = pending[0].at.parse().unwrap();
    let at = at.to_zoned_datetime(zone);
    let words = format!(
        "Finished the key replacement for {id} that you confirmed in the terminal at {}",
        at.strftime("%H:%M on %-d %b %Y")
    );
    (pending[0].id.clone(), words)
}

/// Story 5.22, DR-460 (owner, 2026-12-26): a confirmation in the terminal
/// whose last write was cut is finished by whatever next takes this Mac's
/// Accounts lock, but never silently. That command or card says so once, also
/// when it is about another Account and when it is itself refused; the cut
/// write is one History entry, by the person who confirmed it; no key is named.
#[tokio::test]
async fn a_confirmation_cut_in_its_last_write_is_finished_and_said_by_the_next_lock() {
    let new_key: &[&str] = &["change", "router", "--new-key"];
    let settlers: [(&str, &[&str], &[&str], i32); 7] = [
        (
            "another Account's command",
            new_key,
            &["router", YES, SECOND_ROTATED],
            0,
        ),
        (
            "another Account's card",
            &["change", "router", "--base-url", NEW_REMOTE_URL],
            &["router", YES],
            0,
        ),
        (
            "its own command",
            &["change", "spare", "--new-key"],
            &["spare", YES, SECOND_ROTATED],
            0,
        ),
        (
            "its own card",
            &["change", "spare"],
            &["spare", YES, SECOND_ROTATED],
            0,
        ),
        // These are cut in their own last write, so they are refused.
        (
            "another Account's command, refused",
            new_key,
            &["router", YES, SECOND_ROTATED],
            1,
        ),
        (
            "another Account's card, refused",
            &["change", "router", "--base-url", NEW_REMOTE_URL],
            &["router", YES],
            1,
        ),
        (
            "another Account's card with a new key, refused",
            &["change", "router", "--provider", "anthropic"],
            &["router", YES, SECOND_ROTATED],
            1,
        ),
    ];
    for (what, args, typed, code) in settlers {
        let (env, keychain) = spare_cut_in_the_terminal().await;
        let sent = test_on_wire(&env, &keychain, "spare", &[]).await;
        assert!(sent.code == 1 && sent.gets == 0, "{what}: {}", sent.all);
        let (entry, words) = pending_finish(&env, "spare");
        assert!(env.history().iter().all(|e| e.id != entry), "{what}");

        let cut = (code != 0).then_some(am_config::FailPoint::AfterRename);
        am_app::runtime::testing::fail_writer_at(&env.app_data(), cut);
        let ran = Kit::typing(&keychain, typed).run(&env, args).await;
        am_app::runtime::testing::fail_writer_at(&env.app_data(), None);

        assert_eq!(ran.code, code, "{what}: {}", ran.all());
        let said = ran.all();
        assert_eq!(said.matches(&words).count(), 1, "{what}: {words}: {said}");
        for key in [CANARY, ROUTER_CANARY, ROTATED, SECOND_ROTATED] {
            let end = &key[key.len() - 4..];
            assert!(!said.contains(end), "{what}: names no key: {said}");
        }
        let history = env.history();
        let of_it: Vec<_> = history.iter().filter(|e| e.id == entry).collect();
        assert_eq!(of_it.len(), 1, "{what}: one History entry");
        assert_eq!(of_it[0].actor, owner(), "{what}");
        assert!(said.contains(&entry), "{what}: names the entry: {said}");
        let added = records_of(&env.audit(), "account_added", "spare");
        assert!(
            has(&added[0], "confirmation", "typed_id_yes_new_key"),
            "{what}: {added:?}"
        );

        let next = Kit::typing(&keychain, &["third", CANARY]);
        let add = ["add", "third", "--provider", "anthropic"];
        let ran = next.run(&env, &add).await;
        assert_eq!(ran.code, 0, "{what}: {}", ran.all());
        assert!(!ran.all().contains(&words), "{what}: said once");
        // A command cut in the terminal is itself said by the next one.
        assert_eq!(
            ran.all()
                .contains("Finished the key replacement for router"),
            what == "another Account's command, refused",
            "{what}: {}",
            ran.all()
        );
        // No key is used while any write is cut, so only now for them all.
        let sent = test_on_wire(&env, &keychain, "spare", &[]).await;
        assert_eq!(sent.code, 0, "{what}: {}", sent.all);
    }
}

/// DR-460: `projects forget` takes the same lock, so it says so too.
#[tokio::test]
async fn projects_forget_says_that_it_finished_a_cut_confirmation() {
    let (env, _keychain) = spare_cut_in_the_terminal().await;
    let root = env.naming("gone", "router");
    std::fs::rename(&root, root.with_extension("aside")).unwrap();
    let (entry, words) = pending_finish(&env, "spare");
    let term = FakeTerminal::new();
    term.line(YES);
    let ctx = am_app::cli::ProjectsContext {
        places: env.places.clone(),
        identity: not_mounted::identity(),
        terminal: Box::new(term),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());

    let code = am_app::cli::projects(&["forget".to_string()], ctx, &mut out, &mut err);

    let said = String::from_utf8([out, err].concat()).unwrap();
    assert_eq!(code, 0, "{said}");
    assert_eq!(said.matches(&words).count(), 1, "{words}: {said}");
    assert_eq!(env.history().iter().filter(|e| e.id == entry).count(), 1);
}

/// DR-460: only a confirmation in the terminal is said to be one. A key
/// replaced on the card and cut in the same place is finished as before.
#[tokio::test]
async fn a_change_cut_on_the_card_is_never_said_to_be_the_terminals() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    router(&env, &keychain).await;
    let point = Some(am_config::FailPoint::AfterRename);
    am_app::runtime::testing::fail_writer_at(&env.app_data(), point);
    let cut = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
    let ran = cut.run(&env, &TO_ROUTER).await;
    am_app::runtime::testing::fail_writer_at(&env.app_data(), None);
    assert_eq!(ran.code, 1, "{}", ran.all());

    let other = Kit::typing(&keychain, &["router", YES, ROTATED]);
    let ran = other.run(&env, &["change", "router", "--new-key"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let said = ran.all();
    assert!(said.contains("completed the interrupted write"), "{said}");
    assert!(!said.contains("in the terminal"), "{said}");
}

/// Row 6: the file names another provider, host, port or key state than the
/// live record.
#[tokio::test]
async fn a_moved_destination_is_never_confirmed_by_new_key() {
    use am_config::KeyState::{None as Keyless, Stored};
    let moves = [
        ("another provider", "openai", None, Stored),
        (
            "another host",
            "openai-compatible",
            Some("https://router2.example/api/v1"),
            Stored,
        ),
        (
            "another port",
            "openai-compatible",
            Some(LOOPBACK_OTHER_PORT),
            Stored,
        ),
        ("no key", "openai-compatible", Some(LOOPBACK_URL), Keyless),
    ];
    for (what, provider, url, key) in moves {
        let env = env();
        let keychain = FakeSecretStore::new();
        add(
            &env,
            &keychain,
            "llama",
            "openai-compatible",
            Some(LOOPBACK_URL),
            ROUTER_CANARY,
        )
        .await;
        app_moves(&env, "llama", provider, url, key);
        let err = refused_before_any_prompt(&env, &keychain, "llama", what).await;
        assert!(
            err.contains("provider openai-compatible at http://127.0.0.1:8080"),
            "{what}: what was confirmed: {err}"
        );
        assert!(
            names_confirm(&err, "llama"),
            "{what}: the way out is on the card: {err}"
        );
    }

    // The other key state: confirmed with no key, the file with one.
    let env = env();
    let keychain = FakeSecretStore::new();
    let kit = Kit::typing(&keychain, &["llama"]);
    let ran = kit
        .run(
            &env,
            &[
                "add",
                "llama",
                "--provider",
                "openai-compatible",
                "--base-url",
                LOOPBACK_URL,
                "--no-key",
            ],
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    app_moves(
        &env,
        "llama",
        "openai-compatible",
        Some(LOOPBACK_URL),
        Stored,
    );
    let err = refused_before_any_prompt(&env, &keychain, "llama", "a key").await;
    assert!(names_confirm(&err, "llama"), "{err}");
}

/// Row 6, as it really arises: an address change whose file write landed
/// and whose record did not.
#[tokio::test]
async fn an_unsettled_address_change_is_never_confirmed_by_new_key() {
    let env = env();
    let keychain = FakeSecretStore::new();
    router(&env, &keychain).await;
    let app_data = env.app_data();
    let point = Some(am_config::FailPoint::AfterRename);
    am_app::runtime::testing::fail_writer_at(&app_data, point);
    let kit = Kit::typing(&keychain, &["router", YES]);
    let ran = kit
        .run(&env, &["change", "router", "--base-url", NEW_REMOTE_URL])
        .await;
    am_app::runtime::testing::fail_writer_at(&app_data, None);
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(env.user_text().unwrap().contains(NEW_REMOTE_URL));
    let err = refused_before_any_prompt(&env, &keychain, "router", "unsettled").await;
    assert!(names_confirm(&err, "router"), "{err}");
}

/// Row 7: a provider change interrupted before and after its
/// `account_key_set` note, the file still at the old destination.
#[tokio::test]
async fn new_key_never_finishes_a_provider_change() {
    for noted in [false, true] {
        let env = env();
        let keychain = FakeSecretStore::new();
        cloud(&env, &keychain).await;
        let kit = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
        if noted {
            let app_data = env.app_data();
            let point = Some(am_config::FailPoint::BeforeRename);
            am_app::runtime::testing::fail_writer_at(&app_data, point);
            let ran = kit.run(&env, &TO_ROUTER).await;
            am_app::runtime::testing::fail_writer_at(&app_data, None);
            assert_eq!(ran.code, 1, "{}", ran.all());
        } else {
            kit.store.refuse_set.store(true, Ordering::SeqCst);
            let ran = kit.run(&env, &TO_ROUTER).await;
            assert_eq!(ran.code, 1, "{}", ran.all());
        }
        let at = format!("noted: {noted}");
        let err = refused_before_any_prompt(&env, &keychain, "cloud", &at).await;
        assert!(err.contains("router.example"), "{at}: {err}");
        assert!(names_confirm(&err, "cloud"), "{at}: {err}");
        let line = list_line(&env, &keychain, "cloud").await;
        assert!(!line.contains("--new-key"), "{at}: {line}");
        assert!(names_confirm(&line, "cloud"), "{at}: {line}");
        // The same change still finishes it.
        let again = Kit::typing(&keychain, &["cloud", YES, NEW_CANARY]);
        let ran = again.run(&env, &TO_ROUTER).await;
        assert_eq!(ran.code, 0, "{at}: {}", ran.all());
    }
}

/// Row 8: a reserved, a keyless, an `ollama` and an unknown Account.
#[tokio::test]
async fn new_key_is_refused_where_there_is_no_key_to_replace() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    for (id, args) in [
        (
            "bare",
            vec![
                "--provider",
                "openai-compatible",
                "--base-url",
                LOOPBACK_URL,
                "--no-key",
            ],
        ),
        (
            "olla",
            vec![
                "--provider",
                "ollama",
                "--base-url",
                "http://127.0.0.1:11999",
            ],
        ),
    ] {
        let kit = Kit::typing(&keychain, &[id]);
        let ran = kit.run(&env, &[vec!["add", id], args].concat()).await;
        assert_eq!(ran.code, 0, "setup {id}: {}", ran.all());
    }
    for (id, says) in [
        ("local-lmstudio", "reserved"),
        ("bare", "no key"),
        ("olla", "no key"),
        ("nobody", "no Account"),
    ] {
        let err = refused_before_any_prompt(&env, &keychain, id, id).await;
        assert!(err.contains(says), "{id}: {err}");
    }
}

/// Row 8: `--new-key` stands alone, and a key given on the command line is
/// never read or repeated.
#[tokio::test]
async fn new_key_takes_no_other_flag() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let before = env.state();
    for more in [
        vec!["--provider", "openai"],
        vec!["--base-url", PROVIDER_URL],
        vec!["--no-key"],
        vec!["--new-key"],
        vec!["pasted-value-c4p8zz"],
        vec!["--new-key=pasted-value-c4p8zz"],
    ] {
        let kit = Kit::typing(&keychain, &["cloud", YES, ROTATED]);
        let args = [NEW_KEY.to_vec(), more.clone()].concat();
        let ran = kit.run(&env, &args).await;
        assert_eq!(ran.code, 2, "{more:?}: {}", ran.all());
        assert_eq!((kit.term.reads(), kit.calls().len()), (0, 0), "{more:?}");
        assert_eq!(env.state(), before, "{more:?}");
        assert!(!ran.all().contains("c4p8zz"), "{more:?}: {}", ran.all());
        let said = ran.err.lines().last().unwrap_or_default();
        assert!(
            said.contains("--new-key") || said.contains("one Account id"),
            "{more:?}: {said}"
        );
    }
}

/// Review round 1, low 1: a key typed on the command line by mistake beside
/// `--new-key` (in place of the id, as an unknown option, before the flag,
/// in place of the verb) is never repeated. Redaction would not hide it: an
/// `openai-compatible` key has no known shape.
#[tokio::test]
async fn a_key_typed_on_the_command_line_beside_new_key_is_never_repeated() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let before = env.state();
    let key = "c4p8zz-typed-by-mistake-w7q1xx";
    let dashed = "-c4p8zz-typed-by-mistake-w7q1xx";
    let long = "--c4p8zz-typed-by-mistake-w7q1xx";
    let joined = "--new-key-c4p8zz-w7q1xx";
    for (args, code) in [
        (vec!["change", "--new-key", key], 1),
        (vec!["change", key, "--new-key"], 1),
        (vec!["change", "cloud", "--new-key", key], 2),
        (vec!["change", "cloud", "--new-key", dashed], 2),
        (vec!["change", "cloud", dashed, "--new-key"], 2),
        (vec!["change", "cloud", "--new-key", long], 2),
        (vec!["change", "cloud", joined], 2),
        (vec![key, "--new-key"], 2),
        (vec!["remove", "cloud", "--new-key", dashed], 2),
        (vec!["migrate", "--new-key", dashed], 2),
    ] {
        for word in &args {
            assert_redaction_hides_nothing_of(word);
        }
        let kit = Kit::typing(&keychain, &["cloud", YES, ROTATED]);
        let ran = kit.run(&env, &args).await;
        assert_eq!(ran.code, code, "{args:?}: {}", ran.all());
        for part in ["c4p8zz", "mistake", "w7q1xx"] {
            assert!(!ran.all().contains(part), "{args:?}: {}", ran.err);
        }
        assert!(ran.err.contains("not repeated"), "{args:?}: {}", ran.err);
        assert_eq!((kit.term.reads(), kit.calls().len()), (0, 0), "{args:?}");
        assert_eq!(env.state(), before, "{args:?}");
    }
}

/// The output a test reads has passed the redaction layer, which hides a
/// key shape and every `SecretString` value of 16 characters or more. True
/// for `value` once it was typed: none of it would be hidden, so an echo of
/// it shows (review round 1, low 3).
fn assert_redaction_hides_nothing_of(value: &str) {
    let line = format!("before {value} after");
    assert!(
        am_domain::redaction::redact(&line) == line,
        "redaction would hide an echo of {value:?}, so this test could not see one"
    );
}

/// Row 13: the Account's address changes while the id prompt waits.
#[tokio::test]
async fn a_move_while_new_key_waits_refuses_it() {
    let env = env();
    let keychain = FakeSecretStore::new();
    router(&env, &keychain).await;
    let places = env.places.clone();
    let kit = Kit::new(FakeTerminal::new(), &keychain);
    kit.term.line_and("router", move || {
        let guard = UserStore::locked(&places.user, Duration::from_secs(10)).unwrap();
        let writer =
            am_config::ConfigWriter::for_user_accounts(places.user.dir(), Arc::new(guard)).unwrap();
        let now = am_config::accounts_file(places.user.dir());
        writer
            .apply_with_audit_any(
                owner(),
                am_config::change_account_edit(
                    &now,
                    "router",
                    "openai-compatible",
                    Some(NEW_REMOTE_URL),
                    am_config::KeyState::Stored,
                )
                .unwrap(),
                now.sha256.as_deref().unwrap(),
                Vec::new(),
            )
            .unwrap();
    });
    kit.term.line(YES);
    kit.term.line(NEW_CANARY);
    let ran = kit.run(&env, &["change", "router", "--new-key"]).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("again"), "{}", ran.err);
    assert!(kit.calls().is_empty(), "{:?}", kit.calls());
    assert!(records_of(&env.audit(), "account_removed", "router").is_empty());
}

/// Row 14: nothing in the file to undo, and the old key is gone.
#[tokio::test]
async fn undo_of_a_key_replacement_is_refused() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let kit = Kit::typing(&keychain, &["cloud", YES, ROTATED]);
    let ran = kit.run(&env, &NEW_KEY).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let entry = env.history().pop().unwrap();
    let before = env.state();
    let err = env.user_writer().undo_any(owner(), &entry.id).unwrap_err();
    assert!(err.to_string().contains(CARD), "{err}");
    assert_eq!(env.state(), before, "nothing written");
}

/// Every prompt that takes a new key: its command, what is typed before the
/// key, and the Account.
fn key_prompts() -> [(Vec<&'static str>, Vec<&'static str>, &'static str); 5] {
    [
        (
            vec!["add", "fresh", "--provider", "anthropic"],
            vec!["fresh"],
            "fresh",
        ),
        (
            vec!["change", "cloud", "--provider", "openai"],
            vec!["cloud", YES],
            "cloud",
        ),
        (vec!["change", "spare"], vec!["spare", YES], "spare"),
        (NEW_KEY.to_vec(), vec!["cloud", YES], "cloud"),
        (
            vec!["change", "router", "--new-key"],
            vec!["router", YES],
            "router",
        ),
    ]
}

/// A Mac with `cloud` (anthropic), `router` (compatible) and `spare`
/// (anthropic, unconfirmed).
async fn three_accounts() -> (Env, Arc<FakeSecretStore>) {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    router(&env, &keychain).await;
    listed_unconfirmed(&env, "spare");
    (env, keychain)
}

/// Row 9: a value that holds whitespace, a control character or a quote is
/// no key, whatever the provider; nothing of it is printed.
#[tokio::test]
async fn a_pasted_command_line_is_refused_at_every_key_prompt() {
    let (env, keychain) = three_accounts().await;
    let before = env.state();
    for (args, typed, id) in key_prompts() {
        let held = keychain.get(id).unwrap().is_some();
        for pasted in [
            // Under 16 characters and no key shape: redaction hides none.
            "c4p8 r \"w7q1\" n",
            "c4p8 w7q1",
            "c4p8\"w7q1",
            "c4p8'w7q1",
            "c4p8`w7q1",
            "c4p8\u{201c}w7q1",
            "c4p8\tw7q1",
            "c4p8\u{1b}[200~w7q1",
            "c4p8\u{a0}w7q1",
        ] {
            let kit = Kit::typing(&keychain, &typed);
            kit.term.line(pasted);
            kit.term.line(YES);
            let ran = kit.run(&env, &args).await;
            assert_eq!(ran.code, 1, "{args:?}: refused");
            assert_eq!(kit.term.reads(), typed.len() + 1, "{args:?}: no more asked");
            assert!(
                kit.calls().iter().all(|c| c.starts_with("exists:")),
                "{args:?}: {:?}",
                kit.calls()
            );
            assert_eq!(env.state(), before, "{args:?}: nothing written");
            assert_eq!(keychain.get(id).unwrap().is_some(), held);
            assert_redaction_hides_nothing_of(pasted);
            for part in ["c4p8", "w7q1", "200~"] {
                assert!(!ran.all().contains(part), "{args:?}: {part} is printed");
            }
            assert!(ran.err.contains("not a key"), "{args:?}: {}", ran.err);
        }
    }
}

/// Review round 1, low 2: a character nobody can see (zero-width, bidi,
/// format, a byte-order mark) is refused the same way, inside or at an end
/// of the value: stored, the key would fail with nothing to show why, after
/// the old one was deleted.
#[tokio::test]
async fn an_invisible_character_is_refused_at_every_key_prompt() {
    let (env, keychain) = three_accounts().await;
    let before = env.state();
    for (args, typed, _) in key_prompts() {
        for hidden in [
            '\u{200B}',
            '\u{200D}',
            '\u{200E}',
            '\u{202E}',
            '\u{2060}',
            '\u{2066}',
            '\u{FEFF}',
            '\u{AD}',
            '\u{61C}',
            '\u{FE0F}',
            '\u{2800}',
            '\u{E0041}',
        ] {
            for value in [
                format!("c4p8{hidden}w7q1"),
                format!("sk-ant-c4p8{hidden}"),
                format!("{hidden}c4p8w7q1"),
            ] {
                let at = format!("{args:?} U+{:04X}", u32::from(hidden));
                let kit = Kit::typing(&keychain, &typed);
                kit.term.line(&value);
                kit.term.line(YES);
                let ran = kit.run(&env, &args).await;
                assert_eq!(ran.code, 1, "{at}: refused");
                assert_eq!(kit.term.reads(), typed.len() + 1, "{at}: no more asked");
                assert!(kit.calls().iter().all(|c| c.starts_with("exists:")), "{at}");
                assert_eq!(env.state(), before, "{at}: nothing written");
                assert_redaction_hides_nothing_of(&value);
                for part in ["c4p8", "w7q1"] {
                    assert!(!ran.all().contains(part), "{at}: {part} is printed");
                }
                assert!(ran.err.contains("invisible"), "{at}: {}", ran.err);
            }
        }
    }
}

/// Row 10: `anthropic` and `openai` keys without their prefix are stored
/// only after a typed `yes`, and the warning never repeats them.
#[tokio::test]
async fn an_unknown_prefix_is_stored_only_after_yes() {
    // Under 16 characters and no key shape: redaction hides none.
    let plain = "c4p8-plain-w7q1";
    let cases: [(Vec<&str>, Vec<&str>, &str, &str); 5] = [
        (
            vec!["add", "fresh", "--provider", "anthropic"],
            vec!["fresh"],
            "fresh",
            plain,
        ),
        (vec!["change", "spare"], vec!["spare", YES], "spare", plain),
        (NEW_KEY.to_vec(), vec!["cloud", YES], "cloud", plain),
        (
            vec!["change", "cloud", "--provider", "openai"],
            vec!["cloud", YES],
            "cloud",
            plain,
        ),
        // An Anthropic key is no OpenAI key.
        (
            vec!["add", "other", "--provider", "openai"],
            vec!["other"],
            "other",
            "sk-ant-c4p8",
        ),
    ];
    for (args, typed, id, key) in cases {
        let (env, keychain) = three_accounts().await;
        let before = env.state();
        for answer in ["no", "y", ""] {
            let kit = Kit::typing(&keychain, &typed);
            kit.term.line(key);
            kit.term.line(answer);
            let ran = kit.run(&env, &args).await;
            assert_eq!(ran.code, 1, "{args:?} {answer:?}: {}", ran.err);
            assert!(kit.calls().iter().all(|c| c.starts_with("exists:")));
            assert_eq!(env.state(), before, "{args:?} {answer:?}");
            assert!(!ran.all().contains("c4p8") && !ran.all().contains("w7q1"));
        }
        // A `yes` typed ahead (the rest of a paste) is no answer.
        let kit = Kit::typing(&keychain, &typed);
        kit.term.line(key);
        kit.term.type_ahead(YES);
        let ran = kit.run(&env, &args).await;
        assert_eq!(ran.code, 1, "{args:?}: a typed-ahead yes");
        assert_eq!(env.state(), before);
        let kit = Kit::typing(&keychain, &typed);
        kit.term.line(key);
        kit.term.interrupt();
        let ran = kit.run(&env, &args).await;
        assert_eq!(ran.code, 130, "{args:?}: Ctrl-C at the warning");
        assert_eq!(env.state(), before);

        let kit = Kit::typing(&keychain, &typed);
        kit.term.line(key);
        kit.term.line(YES);
        let ran = kit.run(&env, &args).await;
        assert_eq!(ran.code, 0, "{args:?}: {}", ran.err);
        assert!(ran.shown.contains("Warning"), "{args:?}: {}", ran.shown);
        assert!(!ran.all().contains("c4p8") && !ran.all().contains("w7q1"));
        assert!(kit.key(id).as_deref() == Some(key), "{args:?}: stored");
        assert_redaction_hides_nothing_of(key);
    }
}

/// Row 11: whitespace around a key is trimmed as before; a key with its
/// provider's prefix, and any `openai-compatible` key, is not warned about.
#[tokio::test]
async fn a_trailing_newline_is_trimmed_and_a_compatible_key_has_no_prefix_check() {
    let (env, keychain) = three_accounts().await;
    for (args, id, typed, stored) in [
        (
            NEW_KEY.to_vec(),
            "cloud",
            format!(" {ROTATED}\r\n"),
            ROTATED,
        ),
        (
            vec!["change", "router", "--new-key"],
            "router",
            "any-canary-for-a-server\n".to_string(),
            "any-canary-for-a-server",
        ),
        (
            vec!["change", "cloud", "--provider", "openai"],
            "cloud",
            format!("{NEW_CANARY}\n"),
            NEW_CANARY,
        ),
    ] {
        let kit = Kit::typing(&keychain, &[id, YES, &typed]);
        let ran = kit.run(&env, &args).await;
        assert_eq!(ran.code, 0, "{args:?}: {}", ran.err);
        assert_eq!(kit.term.reads(), 3, "{args:?}: no warning");
        assert!(!ran.shown.contains("Warning"), "{args:?}");
        assert!(kit.key(id).as_deref() == Some(stored), "{args:?}");
    }
}
