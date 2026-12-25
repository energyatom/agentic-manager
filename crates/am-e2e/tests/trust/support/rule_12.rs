//! Shared rig of the story 2.5 RULE-12 trust tests (keys never leave the
//! keychain; AD-17): the plan's canaries, a Keychain double that records
//! every call (`exists`, `get`, `set`, `delete`) and can refuse a read or
//! act in the gap before a store, a temporary HOME with one project opened
//! on this Mac, `agentic accounts` run in process with am-testkit's
//! `FakeTerminal` and a real `am_net::NetEgress` on the scripted resolver
//! and transport of `support/egress.rs`, and the checks that a key is in
//! no text (whole or as any 16-character fragment). No network, no real
//! model, no real Keychain. The tests pull this file in with
//! `#[path = "support/rule_12.rs"]` beside `support/egress.rs` as `net`.
//!
//! The API these tests pin is recorded in the story plan's Implementation
//! Notes, "API the tests fix" (tester, 2026-11-25).
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_app::accounts::EgressFactory;
#[path = "../../../../am-app/tests/support/account_desk.rs"]
mod account_desk;
use account_desk::accounts;
use am_app::cli::AccountsContext;
use am_app::runtime::{OpenRequest, Opened, Places, Prompt, open_project};
use am_domain::net::EgressDirectory;
use am_domain::{AuditSink, EgressClient, SecretError, SecretStore, SecretString};
use am_testkit::{FakeProjectIdentity, FakeSecretStore, FakeTerminal};

use crate::net::{Reply, ScriptedResolver, ScriptedTransport, roomy};

// ------------------------------------------------------------- canaries

/// Key-shaped (an Anthropic key's prefix): redacted by its shape alone.
/// Test-only; never a real key.
pub const KEY_A: &str = "sk-ant-api03-c25canaryA-0123456789abcdefABCDEF";
/// No known shape: only its registration redacts it.
pub const KEY_C: &str = "c25plainC-7f3a9e1b2c4d5e6f708192a3b4c5d6e7";
/// `KEY_C` with a `"` and a `\` inside (JSON and percent encoding change it).
pub const KEY_Q: &str = "c25plainC-7f3a9e1b\"2c4d5e6f\\708192a3b4c5d6e7";

/// The marker every redacted value becomes.
pub const REDACTED: &str = "[redacted]";

/// The Anthropic Account (`KEY_A`).
pub const ACCOUNT_A: &str = "anthropic-canary";
/// The OpenAI-compatible Account (`KEY_C`).
pub const ACCOUNT_C: &str = "compat-canary";
/// `compat-canary`'s endpoint, and the one `change` moves it to.
pub const COMPAT_URL: &str = "https://models.example/v1";
pub const COMPAT_URL_2: &str = "https://models2.example/v1";
pub const COMPAT_HOST: &str = "models.example";
pub const COMPAT_HOST_2: &str = "models2.example";

/// The URLs `accounts test` calls.
pub const ANTHROPIC_MESSAGES: &str = "https://api.anthropic.com/v1/messages";
pub const COMPAT_COMPLETIONS: &str = "https://models.example/v1/chat/completions";
pub const COMPAT_COMPLETIONS_2: &str = "https://models2.example/v1/chat/completions";

/// The length of a fragment a scan looks for.
pub const FRAGMENT: usize = 16;

const COMPANY: &str = "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n";

/// A seat on a reserved local Account: the project names neither canary
/// Account, so `remove` is never refused for a reference.
const SEAT: &str = "---\nschema_version: 2\nname: Alpha\nrole: Analyst\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nDo the work.\n";

// ------------------------------------------------------- text checks

/// Every `FRAGMENT`-character piece of `key` (by characters).
pub fn fragments(key: &str) -> Vec<String> {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() < FRAGMENT {
        return vec![key.to_string()];
    }
    chars
        .windows(FRAGMENT)
        .map(|w| w.iter().collect::<String>())
        .collect()
}

/// How `key` shows in `text`, if it does: `"whole"` or `"a 16-character
/// fragment"`. Never the value itself.
pub fn found_in(text: &str, key: &str) -> Option<&'static str> {
    if text.contains(key) {
        return Some("whole");
    }
    fragments(key)
        .iter()
        .any(|f| text.contains(f.as_str()))
        .then_some("a 16-character fragment")
}

/// Panics, naming `what` and the form (never the key), when any of `keys`
/// is in `text` whole or as a 16-character fragment.
pub fn assert_free_of(what: &str, text: &str, keys: &[&str]) {
    for (n, key) in keys.iter().enumerate() {
        if let Some(form) = found_in(text, key) {
            panic!("{what}: key #{n} is there ({form})");
        }
    }
}

/// [`assert_free_of`] over bytes (a file).
pub fn bytes_free_of(what: &str, bytes: &[u8], keys: &[&str]) {
    for (n, key) in keys.iter().enumerate() {
        for piece in std::iter::once(key.to_string()).chain(fragments(key)) {
            if bytes.windows(piece.len()).any(|w| w == piece.as_bytes()) {
                panic!("{what}: key #{n} is there");
            }
        }
    }
}

/// Every regular file under `dir`, recursively (symlinks not followed).
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        let Ok(read) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in read.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => dirs.push(e.path()),
                Ok(t) if t.is_file() => out.push(e.path()),
                _ => {}
            }
        }
    }
    out.sort();
    out
}

/// No file under `dir` holds any of `keys`, whole or as a fragment.
pub fn assert_no_file_holds(dir: &Path, keys: &[&str]) {
    for file in files_under(dir) {
        let bytes = std::fs::read(&file).unwrap_or_default();
        bytes_free_of(&file.display().to_string(), &bytes, keys);
    }
}

// ---------------------------------------------------- encodings (tests)

const STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_SAFE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64_with(bytes: &[u8], alphabet: &[u8; 64], pad: bool) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(alphabet[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else if pad {
                out.push('=');
            }
        }
    }
    out
}

/// Standard base64 with padding (written here, apart from the scanner's
/// own encoder, so the positive control does not share its code).
pub fn base64_std(bytes: &[u8]) -> String {
    base64_with(bytes, STD, true)
}

/// URL-safe base64 without padding.
pub fn base64_url(bytes: &[u8]) -> String {
    base64_with(bytes, URL_SAFE, false)
}

pub fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hex_upper(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// Percent-encoding of every byte outside RFC 3986's unreserved set.
pub fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// `text` as it stands inside a JSON string (without the quotes).
pub fn json_escaped(text: &str) -> String {
    let quoted = serde_json::to_string(text).unwrap();
    quoted[1..quoted.len() - 1].to_string()
}

// ------------------------------------------------------------ keychain

/// The words a refusing Keychain answers with (stands in for Deny in the
/// macOS dialog, a locked Keychain or a store failure).
pub const DENIED: &str = "the user did not allow access (test double)";

/// A Keychain that records every call (`exists:<id>`, `get:<id>`,
/// `set:<id>`, `delete:<id>`, in order) over a `FakeSecretStore`, and,
/// when told, refuses every `get` (never `exists`), `delete` or `set`, or
/// runs something once right before a `set` reaches the store (another
/// process acting in that gap).
pub struct Recording {
    pub inner: Arc<FakeSecretStore>,
    calls: Mutex<Vec<String>>,
    pub refuse_get: AtomicBool,
    pub refuse_delete: AtomicBool,
    pub refuse_set: AtomicBool,
    before_set: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Recording {
    pub fn new(inner: &Arc<FakeSecretStore>) -> Arc<Recording> {
        Arc::new(Recording {
            inner: inner.clone(),
            calls: Mutex::new(Vec::new()),
            refuse_get: AtomicBool::new(false),
            refuse_delete: AtomicBool::new(false),
            refuse_set: AtomicBool::new(false),
            before_set: Mutex::new(None),
        })
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    /// How many calls of `kind` (`exists`, `get`, `set`, `delete`).
    pub fn count(&self, kind: &str) -> usize {
        let prefix = format!("{kind}:");
        self.calls()
            .iter()
            .filter(|c| c.starts_with(&prefix))
            .count()
    }

    pub fn clear(&self) {
        self.calls.lock().unwrap().clear();
    }

    /// `meanwhile` runs once, right before the next `set` reaches the store.
    pub fn before_set(&self, meanwhile: impl FnOnce() + Send + 'static) {
        *self.before_set.lock().unwrap() = Some(Box::new(meanwhile));
    }

    fn record(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }
}

impl SecretStore for Recording {
    fn exists(&self, account: &str) -> Result<bool, SecretError> {
        self.record(format!("exists:{account}"));
        self.inner.exists(account)
    }
    fn get(&self, account: &str) -> Result<Option<SecretString>, SecretError> {
        self.record(format!("get:{account}"));
        if self.refuse_get.load(Ordering::SeqCst) {
            return Err(SecretError::Store(DENIED.into()));
        }
        self.inner.get(account)
    }
    fn set(&self, account: &str, secret: SecretString) -> Result<(), SecretError> {
        self.record(format!("set:{account}"));
        if self.refuse_set.load(Ordering::SeqCst) {
            return Err(SecretError::Store(DENIED.into()));
        }
        let meanwhile = self.before_set.lock().unwrap().take();
        if let Some(meanwhile) = meanwhile {
            meanwhile();
        }
        self.inner.set(account, secret)
    }
    fn delete(&self, account: &str) -> Result<(), SecretError> {
        self.record(format!("delete:{account}"));
        if self.refuse_delete.load(Ordering::SeqCst) {
            return Err(SecretError::Store(DENIED.into()));
        }
        self.inner.delete(account)
    }
    /// Not recorded: `list`'s one search is of no Account (story 4.53).
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        self.inner.list_names()
    }
}

/// The stored value of `account` in `keychain`, for comparison only.
pub fn stored(keychain: &FakeSecretStore, account: &str) -> Option<String> {
    keychain
        .get(account)
        .unwrap()
        .map(|s| s.expose_secret().to_string())
}

// -------------------------------------------------------------- places

/// The open-time prompt: never asked.
pub struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

/// A temporary HOME with its places, and one project folder opened once
/// on this Mac (an id, a runtime folder, a store and a root record) and
/// closed again.
pub struct Env {
    pub dir: tempfile::TempDir,
    pub home: PathBuf,
    pub places: Places,
    pub root: PathBuf,
}

pub fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    let root = dir.path().join("projects").join("p");
    std::fs::create_dir_all(root.join("seats")).unwrap();
    std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
    std::fs::write(root.join("seats/alpha.md"), SEAT).unwrap();
    let root = root.canonicalize().unwrap();
    let env = Env {
        dir,
        home,
        places,
        root,
    };
    drop(env.open());
    env
}

impl Env {
    /// Opens the project (its store, runtime folder and config writer),
    /// held until the returned value drops.
    pub fn open(&self) -> Opened {
        open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &OpenRequest {
                root: self.root.clone(),
                confirm_move: false,
                take_over: false,
            },
            &mut NoPrompt,
        )
        .unwrap()
    }

    /// The three folders a leak scan reads: the app data dir, the runtime
    /// base (every project's runtime folder) and the project folder.
    pub fn scan_roots(&self) -> Vec<PathBuf> {
        vec![
            self.places.user.dir().to_path_buf(),
            self.places.base.dir().to_path_buf(),
            self.root.clone(),
        ]
    }

    /// The user Accounts file's text, if it exists.
    pub fn user_text(&self) -> Option<String> {
        std::fs::read_to_string(self.places.user.accounts_file()).ok()
    }

    /// The user store's audit log as JSON Lines, read-only.
    pub fn user_audit(&self) -> String {
        let reader = am_store::user::UserReader::open(&self.places.user).unwrap();
        let mut out = Vec::new();
        reader.export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }
}

// ---------------------------------------------------------------- wire

/// A real egress client's seams: the scripted resolver (every name the
/// tests call answers a public address) and the scripted transport, which
/// records every hop with its credential as the header it becomes.
pub struct Wire {
    pub resolver: Arc<ScriptedResolver>,
    pub transport: Arc<ScriptedTransport>,
}

pub fn wire() -> Wire {
    let resolver = ScriptedResolver::standard();
    resolver.answer(COMPAT_HOST, &[crate::net::OTHER_IP]);
    resolver.answer(COMPAT_HOST_2, &[crate::net::FILES_IP]);
    Wire {
        resolver,
        transport: ScriptedTransport::new(),
    }
}

/// A streamed reply from a recorded fixture.
pub fn sse(fixture: &str) -> Reply {
    Reply {
        status: 200,
        headers: vec![("content-type".into(), "text/event-stream".into())],
        chunks: vec![am_testkit::recorded(fixture)],
        head_delay: Duration::ZERO,
        stalls: false,
    }
}

/// An error answer with `body` (plain text, as a server may echo it).
pub fn error(status: u16, body: &str) -> Reply {
    Reply {
        status,
        headers: vec![("content-type".into(), "text/plain".into())],
        chunks: vec![body.as_bytes().to_vec()],
        head_delay: Duration::ZERO,
        stalls: false,
    }
}

impl Wire {
    /// Both Accounts answer a short streamed reply.
    pub fn answering(self) -> Wire {
        self.transport
            .on(ANTHROPIC_MESSAGES, sse("anthropic/c1_count_stream.sse"));
        self.transport
            .on(COMPAT_COMPLETIONS, sse("openai_compat/reasoning.sse"));
        self.transport
            .on(COMPAT_COMPLETIONS_2, sse("openai_compat/reasoning.sse"));
        self
    }

    /// What `AccountsContext::egress` builds: am-net's client over the
    /// directory the command built, reading keys from `secrets`.
    pub fn factory(&self, secrets: Arc<dyn SecretStore>) -> EgressFactory {
        let (resolver, transport) = (self.resolver.clone(), self.transport.clone());
        Arc::new(
            move |directory: Arc<dyn EgressDirectory>, audit: Arc<dyn AuditSink>| {
                Arc::new(am_net::NetEgress::with_seams(
                    directory,
                    secrets.clone(),
                    audit,
                    am_net::Seams {
                        resolver: resolver.clone(),
                        transport: transport.clone(),
                        limits: roomy(),
                    },
                )) as Arc<dyn EgressClient>
            },
        )
    }
}

// ----------------------------------------------------------------- kit

/// What one command printed.
pub struct Ran {
    pub code: i32,
    pub out: String,
    pub err: String,
    /// What it wrote to the terminal itself (prompts and sentences).
    pub shown: String,
}

impl Ran {
    pub fn all(&self) -> String {
        format!("{}\n{}\n{}", self.out, self.err, self.shown)
    }
}

/// The fakes one `agentic accounts` command runs with, on this Mac's
/// Keychain (`keychain`), through the recording double.
pub struct Kit {
    pub term: FakeTerminal,
    pub keychain: Arc<FakeSecretStore>,
    pub store: Arc<Recording>,
}

impl Kit {
    pub fn new(term: FakeTerminal, keychain: &Arc<FakeSecretStore>) -> Kit {
        Kit {
            term,
            keychain: keychain.clone(),
            store: Recording::new(keychain),
        }
    }

    /// An interactive terminal on which the owner types `lines`, in order
    /// (the id, a `yes`, a key at the hidden prompt).
    pub fn typing(keychain: &Arc<FakeSecretStore>, lines: &[&str]) -> Kit {
        let term = FakeTerminal::new();
        for line in lines {
            term.line(line);
        }
        Kit::new(term, keychain)
    }

    /// A pipe for stdin (`list` and `test` run with any stdin).
    pub fn piped(keychain: &Arc<FakeSecretStore>) -> Kit {
        Kit::new(FakeTerminal::piped(), keychain)
    }

    /// Runs `agentic accounts <args>` in process, the egress client built
    /// on `wire`.
    pub async fn run(&self, env: &Env, wire: &Wire, args: &[&str]) -> Ran {
        let ctx = AccountsContext {
            places: env.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(self.term.clone()),
            secrets: self.store.clone(),
            egress: wire.factory(self.store.clone()),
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

/// Adds `anthropic-canary` with `KEY_A` as the owner does.
pub async fn add_anthropic(env: &Env, keychain: &Arc<FakeSecretStore>, wire: &Wire) -> (Kit, Ran) {
    let kit = Kit::typing(keychain, &[ACCOUNT_A, KEY_A]);
    let ran = kit
        .run(env, wire, &["add", ACCOUNT_A, "--provider", "anthropic"])
        .await;
    (kit, ran)
}

/// Adds `compat-canary` at `COMPAT_URL` with `KEY_C` as the owner does.
pub async fn add_compat(env: &Env, keychain: &Arc<FakeSecretStore>, wire: &Wire) -> (Kit, Ran) {
    let kit = Kit::typing(keychain, &[ACCOUNT_C, KEY_C]);
    let ran = kit
        .run(
            env,
            wire,
            &[
                "add",
                ACCOUNT_C,
                "--provider",
                "openai-compatible",
                "--base-url",
                COMPAT_URL,
            ],
        )
        .await;
    (kit, ran)
}
