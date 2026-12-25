//! Story 2.4 (R2, AD-31, AD-12): shared fakes of the local-discovery tests,
//! am-app's `tests/accounts_local.rs` and am-e2e's
//! `tests/trust/rule_09_local_discovery.rs`, which include this file by
//! `#[path]`.
//!
//! - [`LocalWire`] is a scripted per-hop transport (am-net's `Transport`
//!   seam) for the two reserved local ports. Each URL answers as scripted.
//!   Any other URL fails the way a connection to a port where nothing
//!   listens fails, so a stopped server is the default. Every hop is
//!   recorded with its address, headers (the credential included, as the
//!   header it becomes) and body.
//! - [`Lookups`] is a resolver that records every name and answers none:
//!   the reserved Accounts need no lookup.
//! - [`Recording`] is a Keychain that records every call.
//! - [`on_wire`] runs `agentic accounts <args>` in process, through a real
//!   `am_net::NetEgress` built with `with_seams` over the directory the
//!   command hands its factory, with am-net's production limits.
//!
//! No test opens a socket, builds `NetEgress::new` or reaches a real server:
//! on the owner's Mac, LM Studio or Ollama may be listening on 1234 or 11434
//! while the tests run. Canary values only, never a key.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[path = "../../../../am-app/tests/support/account_desk.rs"]
pub mod account_desk;
use account_desk::accounts;
use am_app::cli::AccountsContext;
use am_app::runtime::Places;
use am_domain::net::EgressDirectory;
use am_domain::{
    AuditSink, BodyChunks, BoxFuture, EgressClient, EgressError, HttpMethod, HttpResponse,
    SecretError, SecretStore, SecretString,
};
use am_net::{Hop, NetEgress, Resolver, Seams, Transport};
use am_testkit::{FakeProjectIdentity, FakeSecretStore, FakeTerminal};

/// `GET LMS /api/v1/models`: LM Studio's model list.
pub const LMS_MODELS: &str = "http://127.0.0.1:1234/api/v1/models";
/// `GET OLL /api/tags`: Ollama's pulled models.
pub const OLL_TAGS: &str = "http://127.0.0.1:11434/api/tags";
/// `GET OLL /api/ps`: Ollama's loaded models.
pub const OLL_PS: &str = "http://127.0.0.1:11434/api/ps";
/// The compatible adapter's call to LM Studio.
pub const LMS_CHAT: &str = "http://127.0.0.1:1234/v1/chat/completions";
/// `local-ollama`'s call: Ollama's native chat API (story 4.20, AD-31).
pub const OLL_CHAT: &str = "http://127.0.0.1:11434/api/chat";
/// How reqwest words a connection to a port where nothing listens.
pub const REFUSED: &str = "error sending request: client error (Connect): tcp connect error: Connection refused (os error 61)";

/// The LM Studio fixtures, built from the documented API (DR-216).
pub const LMS_LOADED: &str = "lmstudio/models_loaded.json";
pub const LMS_NONE_LOADED: &str = "lmstudio/models_none_loaded.json";
/// The Ollama fixtures, trimmed from the owner's capture (Q5); the empty
/// pulled list is derived from the captured one.
pub const OLL_TAGS_FIXTURE: &str = "ollama/tags.json";
pub const OLL_TAGS_EMPTY: &str = "ollama/tags_empty.json";
pub const OLL_PS_LOADED: &str = "ollama/ps_loaded.json";
pub const OLL_PS_EMPTY: &str = "ollama/ps_empty.json";
/// Review round 2 (V1): `tags.json` plus a derived embedding model.
pub const OLL_TAGS_EMBEDDING: &str = "ollama/tags_with_embedding.json";
/// Review round 2 (V3): LM Studio whose only loaded model is an embedding
/// model; (V4) one whose loaded instance's `id` differs from its `key`.
/// Both built from the documented API (DR-216).
pub const LMS_EMBEDDING_LOADED: &str = "lmstudio/models_embedding_loaded.json";
pub const LMS_INSTANCE_ID: &str = "lmstudio/models_instance_id.json";

// ---------------------------------------------------------------- answers

/// What a scripted URL sends back.
#[derive(Clone)]
pub enum Answer {
    /// A response head and its body, chunk by chunk.
    Reply {
        status: u16,
        headers: Vec<(String, String)>,
        chunks: Vec<Vec<u8>>,
    },
    /// The hop fails with these network words.
    Fails(String),
}

impl Answer {
    /// A body of `content_type`, in one chunk.
    pub fn body(status: u16, content_type: &str, body: &[u8]) -> Answer {
        Answer::Reply {
            status,
            headers: vec![("content-type".into(), content_type.into())],
            chunks: vec![body.to_vec()],
        }
    }

    pub fn json(status: u16, body: &str) -> Answer {
        Answer::body(status, "application/json", body.as_bytes())
    }

    /// A recorded file under `fixtures/http/`, 200, as JSON.
    pub fn fixture(rel: &str) -> Answer {
        Answer::body(200, "application/json", &am_testkit::recorded(rel))
    }

    /// A recorded stream under `fixtures/http/`, 200, as SSE.
    pub fn sse(rel: &str) -> Answer {
        Answer::body(200, "text/event-stream", &am_testkit::recorded(rel))
    }

    /// Story 4.20: a recorded compatible stream under `fixtures/http/`,
    /// 200, as Ollama's native NDJSON (`am_testkit::ollama_native_from_sse`,
    /// derived).
    pub fn native(rel: &str) -> Answer {
        Answer::body(
            200,
            "application/x-ndjson",
            &am_testkit::ollama_native_recorded(rel),
        )
    }

    /// Story 4.20: a test's own compatible stream, as native NDJSON.
    pub fn native_body(sse: &str) -> Answer {
        Answer::body(
            200,
            "application/x-ndjson",
            &am_testkit::ollama_native_from_sse(sse.as_bytes()),
        )
    }

    pub fn redirect(status: u16, location: &str) -> Answer {
        Answer::Reply {
            status,
            headers: vec![("location".into(), location.into())],
            chunks: Vec::new(),
        }
    }

    /// A 200 whose body arrives in these chunks.
    pub fn chunks(chunks: Vec<Vec<u8>>) -> Answer {
        Answer::Reply {
            status: 200,
            headers: vec![("content-type".into(), "application/json".into())],
            chunks,
        }
    }

    /// Nothing listens there.
    pub fn refused() -> Answer {
        Answer::Fails(REFUSED.into())
    }
}

// ------------------------------------------------------------- transport

/// One hop as the transport saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenHop {
    pub method: HttpMethod,
    pub url: String,
    pub addr: SocketAddr,
    /// Header names lowercased; the credential, when one was attached, as
    /// the header it becomes.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl SeenHop {
    /// True when the hop carries any credential-like header.
    pub fn carries_a_credential(&self) -> bool {
        self.headers.iter().any(|(k, _)| {
            [
                "authorization",
                "proxy-authorization",
                "x-api-key",
                "cookie",
            ]
            .contains(&k.as_str())
        })
    }

    /// `METHOD url`, for messages.
    pub fn line(&self) -> String {
        format!("{:?} {}", self.method, self.url)
    }
}

/// The two reserved local ports as a test scripts them.
#[derive(Default)]
pub struct LocalWire {
    answers: Mutex<HashMap<String, Answer>>,
    /// Story 2.7: answers a URL gives one per hop, in order, before its
    /// [`LocalWire::on`] answer (or a refused connection) takes over.
    queues: Mutex<HashMap<String, VecDeque<Answer>>>,
    hops: Mutex<Vec<SeenHop>>,
}

impl LocalWire {
    /// Nothing scripted: every hop fails as a refused connection.
    pub fn new() -> Arc<LocalWire> {
        Arc::new(LocalWire::default())
    }

    /// Both servers running (matrix row 1): LM Studio answers
    /// `models_loaded`, Ollama answers `tags` and `ps_loaded`.
    pub fn both_running() -> Arc<LocalWire> {
        let wire = LocalWire::new();
        wire.on(LMS_MODELS, Answer::fixture(LMS_LOADED));
        wire.on(OLL_TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
        wire.on(OLL_PS, Answer::fixture(OLL_PS_LOADED));
        wire
    }

    pub fn on(&self, url: &str, answer: Answer) {
        self.answers.lock().unwrap().insert(url.into(), answer);
    }

    /// Story 2.7: `url` answers each of `answers` in turn, one per hop
    /// (two chat calls get two answers); once they are used up, the URL
    /// answers as [`LocalWire::on`] scripted it, or refuses the connection.
    pub fn on_each(&self, url: &str, answers: Vec<Answer>) {
        self.queues
            .lock()
            .unwrap()
            .entry(url.into())
            .or_default()
            .extend(answers);
    }

    /// Story 4.20, review round 2: `local-ollama`'s chat answered with
    /// `answer`, and, unless already scripted, its window read answered by
    /// the recorded server with `qwen3.5:4b` loaded at 32,768 (a call is
    /// sent only with the window am-engine checked).
    pub fn on_ollama_chat(&self, answer: Answer) {
        let mut answers = self.answers.lock().unwrap();
        answers.insert(OLL_CHAT.into(), answer);
        answers
            .entry(OLL_TAGS.into())
            .or_insert_with(|| Answer::fixture(OLL_TAGS_FIXTURE));
        answers
            .entry(OLL_PS.into())
            .or_insert_with(|| Answer::fixture(OLL_PS_LOADED));
    }

    pub fn hops(&self) -> Vec<SeenHop> {
        self.hops.lock().unwrap().clone()
    }
}

impl Transport for LocalWire {
    fn send(&self, hop: Hop) -> BoxFuture<Result<HttpResponse, EgressError>> {
        let mut headers: Vec<(String, String)> = hop
            .headers
            .iter()
            .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
            .collect();
        if let Some(credential) = &hop.credential {
            headers.push((
                credential.header_name().to_string(),
                credential.header_value().expose_secret().to_string(),
            ));
        }
        self.hops.lock().unwrap().push(SeenHop {
            method: hop.method,
            url: hop.url.clone(),
            addr: hop.addr,
            headers,
            body: hop.body.clone(),
        });
        let queued = self
            .queues
            .lock()
            .unwrap()
            .get_mut(&hop.url)
            .and_then(VecDeque::pop_front);
        let answer = queued.unwrap_or_else(|| {
            self.answers
                .lock()
                .unwrap()
                .get(&hop.url)
                .cloned()
                .unwrap_or_else(Answer::refused)
        });
        Box::pin(async move {
            match answer {
                Answer::Fails(words) => Err(EgressError::Network(words)),
                Answer::Reply {
                    status,
                    headers,
                    chunks,
                } => Ok(HttpResponse {
                    status,
                    headers,
                    body: Box::new(Chunks(Mutex::new(chunks.into()))),
                }),
            }
        })
    }
}

/// A body served from memory, chunk by chunk.
struct Chunks(Mutex<VecDeque<Vec<u8>>>);

impl BodyChunks for Chunks {
    fn next(&self) -> BoxFuture<Option<Result<Vec<u8>, EgressError>>> {
        let chunk = self.0.lock().unwrap().pop_front();
        Box::pin(async move { chunk.map(Ok) })
    }
}

/// Records every name it is asked for and answers none.
#[derive(Default)]
pub struct Lookups(Mutex<Vec<String>>);

impl Lookups {
    pub fn names(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

impl Resolver for Lookups {
    fn lookup(&self, host: &str, _port: u16) -> BoxFuture<Result<Vec<IpAddr>, EgressError>> {
        self.0.lock().unwrap().push(host.to_string());
        let host = host.to_string();
        Box::pin(async move {
            Err(EgressError::Network(format!(
                "the test resolver answers no name ({host})"
            )))
        })
    }
}

// --------------------------------------------------------------- keychain

/// A Keychain that records every call (`exists:<id>`, `get:<id>`,
/// `set:<id>`, `delete:<id>`, in order).
pub struct Recording {
    inner: Arc<FakeSecretStore>,
    calls: Mutex<Vec<String>>,
}

impl Recording {
    pub fn new(inner: &Arc<FakeSecretStore>) -> Arc<Recording> {
        Arc::new(Recording {
            inner: inner.clone(),
            calls: Mutex::new(Vec::new()),
        })
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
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
    /// Not recorded: `list`'s one search is of no Account (story 4.53).
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        self.inner.list_names()
    }
}

// ------------------------------------------------------------------- home

/// A temporary HOME and its places.
pub struct Home {
    pub dir: tempfile::TempDir,
    pub places: Places,
}

pub fn home() -> Home {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Home { dir, places }
}

impl Home {
    /// Every file under the temporary folder (the user Accounts file,
    /// `user.db` and its siblings, every runtime folder) with its bytes.
    pub fn tree(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut all = BTreeMap::new();
        walk(self.dir.path(), &mut all);
        all
    }

    pub fn user_text(&self) -> Option<String> {
        std::fs::read_to_string(self.places.user.accounts_file()).ok()
    }

    /// The user store as a reader sees it: how many History entries it
    /// holds, and its audit export. (SQLite's `-wal` and `-shm` files
    /// change on a read-only open, so a write is found here, not by their
    /// bytes.)
    pub fn user_store(&self) -> (usize, String) {
        if !self.places.user.user_db().exists() {
            return (0, String::new());
        }
        let reader = am_store::user::UserReader::open(&self.places.user).unwrap();
        let history = reader.config_history(None).unwrap().len();
        let mut audit = Vec::new();
        reader.export_audit_jsonl(&mut audit).unwrap();
        (history, String::from_utf8(audit).unwrap())
    }
}

fn walk(dir: &Path, all: &mut BTreeMap<PathBuf, Vec<u8>>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, all);
        } else if let Ok(bytes) = std::fs::read(&path) {
            all.insert(path, bytes);
        }
    }
}

// ---------------------------------------------------------------- commands

/// What one command did through a real egress client on [`LocalWire`].
pub struct Wired {
    pub code: i32,
    pub out: String,
    pub err: String,
    pub hops: Vec<SeenHop>,
    /// Every name the resolver was asked for.
    pub lookups: Vec<String>,
    /// Every Keychain call of the command and the client together.
    pub calls: Vec<String>,
    /// Every directory the command built a client over.
    pub directories: Vec<Arc<dyn EgressDirectory>>,
}

impl Wired {
    pub fn all(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }

    pub fn urls(&self) -> Vec<String> {
        self.hops.iter().map(|h| h.url.clone()).collect()
    }

    /// The `out` lines from the one starting with `id` up to the next line
    /// that is not indented (the Account's row and its model lines).
    pub fn row(&self, id: &str) -> Vec<String> {
        let lines: Vec<&str> = self.out.lines().collect();
        let Some(start) = lines
            .iter()
            .position(|l| l.split_whitespace().next() == Some(id))
        else {
            panic!("no row for {id}:\n{}", self.all());
        };
        let mut row = vec![lines[start].to_string()];
        row.extend(
            lines[start + 1..]
                .iter()
                .take_while(|l| l.starts_with(' '))
                .map(|l| l.to_string()),
        );
        row
    }
}

/// `agentic accounts <args>` from a pipe, through a real `NetEgress`
/// (`with_seams`: `wire`, a resolver answering nothing, am-net's default
/// limits) over each directory the command builds, reading keys from
/// `keychain` through one recording store shared by the command and the
/// client.
pub async fn on_wire(
    home: &Home,
    keychain: &Arc<FakeSecretStore>,
    wire: &Arc<LocalWire>,
    args: &[&str],
) -> Wired {
    let store = Recording::new(keychain);
    let lookups = Arc::new(Lookups::default());
    let directories: Arc<Mutex<Vec<Arc<dyn EgressDirectory>>>> = Arc::default();
    let (client_store, client_lookups, client_wire, seen) = (
        store.clone(),
        lookups.clone(),
        wire.clone(),
        directories.clone(),
    );
    let factory: am_app::accounts::EgressFactory = Arc::new(
        move |directory: Arc<dyn EgressDirectory>, audit: Arc<dyn AuditSink>| {
            seen.lock().unwrap().push(directory.clone());
            Arc::new(NetEgress::with_seams(
                directory,
                client_store.clone(),
                audit,
                Seams {
                    resolver: client_lookups.clone(),
                    transport: client_wire.clone(),
                    limits: am_net::Limits::default(),
                },
            )) as Arc<dyn EgressClient>
        },
    );
    let ctx = AccountsContext {
        places: home.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::piped()),
        secrets: store.clone(),
        egress: factory,
    };
    let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = accounts(&argv, ctx, &mut out, &mut err).await;
    let directories = directories.lock().unwrap().clone();
    Wired {
        code,
        out: String::from_utf8_lossy(&out).to_string(),
        err: String::from_utf8_lossy(&err).to_string(),
        hops: wire.hops(),
        lookups: lookups.names(),
        calls: store.calls(),
        directories,
    }
}

/// `agentic accounts <args>` on an interactive terminal with `typed` ready
/// at its prompts and an egress client that answers nothing (setup only:
/// `add` sends nothing). Returns (exit code, every word printed).
pub async fn typed(
    home: &Home,
    keychain: &Arc<FakeSecretStore>,
    typed: &[&str],
    args: &[&str],
) -> (i32, String) {
    let term = FakeTerminal::new();
    for line in typed {
        term.line(line);
    }
    let factory: am_app::accounts::EgressFactory = Arc::new(
        |_directory: Arc<dyn EgressDirectory>, _audit: Arc<dyn AuditSink>| {
            am_testkit::FakeEgress::new() as Arc<dyn EgressClient>
        },
    );
    let ctx = AccountsContext {
        places: home.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term.clone()),
        secrets: keychain.clone(),
        egress: factory,
    };
    let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = accounts(&argv, ctx, &mut out, &mut err).await;
    let words = format!(
        "{}\n{}\n{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err),
        term.shown()
    );
    (code, words)
}

/// A keyed Account added through `agentic accounts add` (the id typed,
/// then the key; then `yes`, read only at the warning about a key without
/// its provider's prefix: these canaries have no key shape, so no redaction
/// hides a leak).
pub async fn add_keyed(
    home: &Home,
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
    let (code, words) = typed(home, keychain, &[id, key, "yes"], &args).await;
    assert_eq!(code, 0, "setup: keyed add of {id}: {words}");
}

/// A keyless Account added through `agentic accounts add --no-key` (only
/// the id typed).
pub async fn add_keyless(home: &Home, keychain: &Arc<FakeSecretStore>, id: &str, url: &str) {
    let args = [
        "add",
        id,
        "--provider",
        "openai-compatible",
        "--base-url",
        url,
        "--no-key",
    ];
    let (code, words) = typed(home, keychain, &[id], &args).await;
    assert_eq!(code, 0, "setup: keyless add of {id}: {words}");
}

/// The user list of matrix row 1: a keyed Anthropic Account `cloud` and a
/// keyless Account `llama` at `http://127.0.0.1:8080/v1`.
pub async fn row_1_accounts(home: &Home, keychain: &Arc<FakeSecretStore>, cloud_key: &str) {
    add_keyed(home, keychain, "cloud", "anthropic", None, cloud_key).await;
    add_keyless(home, keychain, "llama", "http://127.0.0.1:8080/v1").await;
}

/// True when `text` holds `word` as a whole word, ignoring case.
pub fn has_word(text: &str, word: &str) -> bool {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w == word)
}
