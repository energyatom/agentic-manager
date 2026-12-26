//! Story 5.5a (AD-15, AD-17): the Accounts routes, over a fake desk that
//! records what reached it. Adding and removing are UI class and two calls:
//! call 1 answers 202 with what is about to happen and sends a single-use
//! token on the session's own socket; call 2 repeats the request with it.
//! What does not match never reaches the desk's commit, and the token is
//! used up. A key is accepted only with a token, is handed on as a
//! `SecretString` and is in no answer. Written first.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_api::{
    AccountCardDto, AccountDoneDto, AccountUseDto, AccountsDto, MigrateEntryDto, MigrateOfferDto,
};
use am_domain::{Actor, BoxFuture};
use am_server::{
    AccountRefusal, AccountRefusalKind, AccountsDesk, AddAsk, AddPlanned, AppState, ChangeAsk,
    ChangeKey, ChangePlanned, KeyStep, MigrateAsk, MigratePlanned, NewKey, RemoveAsk,
    RemovePlanned, ReplaceAsk, ReplacePlanned, bind, router, serve_router,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

/// A canary, never a real key.
const KEY: &str = "sk-ant-api03-c55aCanary-0123456789abcdef";
const MASKED: &str = "sk-a…cdef";
const ADD: &str = "/api/v1/accounts/add";
const REMOVE: &str = "/api/v1/accounts/remove";
/// Story 5.21.
const REPLACE: &str = "/api/v1/accounts/replace-key";
/// Story 5.5b.
const CHANGE: &str = "/api/v1/accounts/change";
const MIGRATE: &str = "/api/v1/accounts/migrate";
const LIST: &str = "/api/v1/accounts";

/// Story 5.24.
fn health(id: &str) -> String {
    format!("{LIST}/{id}/health")
}

const CHANGE_SENTENCE: &str = "Changing the Account 'cloud' on this Mac, for every project.";
const MIGRATE_SENTENCE: &str = "Moving this project's Accounts to this Mac.";
const ROLLBACK_SENTENCE: &str = "Putting this project's old file back.";
const REPLACE_SENTENCE: &str = "Replacing the key of the Account 'cloud' on this Mac.";
const ADD_SENTENCE: &str = "Adding the Account 'cloud' on this Mac, for every project.";
const REMOVE_SENTENCE: &str = "Removing the Account 'cloud' from this Mac.";
const FINISH_SENTENCE: &str = "Finishing the removal of the Account 'cloud'.";

// ------------------------------------------------------------ the fake desk

struct Fake {
    calls: Mutex<Vec<String>>,
    /// The state the plans read: part of every binding, changed by a test
    /// to make the second call stale.
    state: Mutex<String>,
    /// Whether `plan_remove` says the removal was already confirmed.
    finish: Mutex<bool>,
    /// A refusal the plans give.
    refuse_plan: Mutex<Option<AccountRefusalKind>>,
    /// A refusal the commits give.
    refuse_commit: Mutex<Option<AccountRefusalKind>>,
}

fn who(a: &Actor) -> String {
    match a {
        Actor::Human { person, hat } => format!("{person}/{hat}"),
        other => format!("{other:?}"),
    }
}

fn refusal(kind: AccountRefusalKind) -> AccountRefusal {
    AccountRefusal {
        kind,
        words: "Words from the desk.".into(),
        fix: Some("A fix from the desk.".into()),
        details: Some(json!({ "usedBy": ["scout"] })),
    }
}

fn done(words: &str) -> AccountDoneDto {
    AccountDoneDto {
        id: "cloud".into(),
        words: words.into(),
        entry_id: Some("e1".into()),
        models: vec!["example-model".into()],
        key_check: Some("200".into()),
    }
}

impl Fake {
    fn new() -> Arc<Fake> {
        Arc::new(Fake {
            calls: Mutex::new(Vec::new()),
            state: Mutex::new("s0".into()),
            finish: Mutex::new(false),
            refuse_plan: Mutex::new(None),
            refuse_commit: Mutex::new(None),
        })
    }

    fn note(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }

    /// The commits (`add …`, `remove …`, `replace …`, `change …`, `migrate …`)
    /// that reached the desk.
    fn commits(&self) -> Vec<String> {
        let commits = ["add ", "remove ", "replace ", "change ", "migrate "];
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| commits.iter().any(|verb| c.starts_with(verb)))
            .cloned()
            .collect()
    }

    fn binding(&self, what: &str) -> String {
        format!("{what}@{}", self.state.lock().unwrap())
    }
}

fn add_words(ask: &AddAsk) -> String {
    format!(
        "{} {} {:?} {:?} no_key={}",
        ask.id, ask.provider, ask.name, ask.base_url, ask.no_key
    )
}

fn change_words(ask: &ChangeAsk) -> String {
    format!(
        "{} {:?} {:?} no_key={}",
        ask.id, ask.provider, ask.base_url, ask.no_key
    )
}

/// The file holds `cloud`, already on this Mac, and `spare`: a rename of
/// `spare` adds the new id instead.
fn migrate_words(ask: &MigrateAsk) -> String {
    format!("{:?} rollback={}", ask.renames, ask.rollback)
}

/// The key a commit was handed, in words.
fn key_words(key: &NewKey) -> &'static str {
    match &key.key {
        Some(k) if k.expose_secret() == KEY => "the key",
        Some(_) => "another key",
        None => "no key",
    }
}

impl AccountsDesk for Fake {
    fn cards(&self) -> BoxFuture<Result<AccountsDto, AccountRefusal>> {
        self.note("cards".into());
        Box::pin(async {
            Ok(AccountsDto {
                cards: vec![AccountCardDto {
                    id: "cloud".into(),
                    provider: "anthropic".into(),
                    // A key pasted by hand into the file's `name`.
                    name: format!("Cloud {KEY}"),
                    on_this_mac: false,
                    host: "api.anthropic.com".into(),
                    key: Some(MASKED.into()),
                    state: "ready".into(),
                    words: None,
                    models: vec!["example-model".into()],
                    used_by: vec![AccountUseDto {
                        place: "Scout".into(),
                        fix: "Change Scout's model, then remove".into(),
                    }],
                    action: None,
                    base_url: None,
                    can_change: true,
                    built_in: false,
                }],
                default_model: None,
                prices_updated: None,
                problem: None,
                migrate: Some(MigrateOfferDto {
                    words: "This project still has its old Accounts file.".into(),
                    rollback: false,
                }),
            })
        })
    }

    fn card_health(&self, id: String) -> BoxFuture<Result<AccountCardDto, AccountRefusal>> {
        self.note(format!("health {id}"));
        let refuse = *self.refuse_plan.lock().unwrap();
        Box::pin(async move {
            if let Some(kind) = refuse {
                return Err(refusal(kind));
            }
            Ok(AccountCardDto {
                id,
                provider: "openai-compatible".into(),
                // A key pasted by hand into the file's `name`.
                name: format!("Bench {KEY}"),
                on_this_mac: true,
                host: "127.0.0.1:8080".into(),
                key: None,
                state: "not-running".into(),
                words: Some("Start it, then Check again.".into()),
                models: Vec::new(),
                used_by: Vec::new(),
                action: Some("Check again".into()),
                base_url: Some("http://127.0.0.1:8080/v1".into()),
                can_change: true,
                built_in: false,
            })
        })
    }

    fn plan_change(&self, ask: ChangeAsk) -> Result<ChangePlanned, AccountRefusal> {
        let what = change_words(&ask);
        self.note(format!("plan_change {what}"));
        if let Some(kind) = *self.refuse_plan.lock().unwrap() {
            return Err(refusal(kind));
        }
        Ok(ChangePlanned {
            sentence: CHANGE_SENTENCE.into(),
            host_words: "Calls will go to api.openai.com".into(),
            from: "Anthropic · api.anthropic.com".into(),
            to: "OpenAI · api.openai.com".into(),
            key: if ask.no_key {
                ChangeKey::None
            } else if ask.base_url.is_some() {
                ChangeKey::Kept
            } else {
                ChangeKey::New
            },
            binding: self.binding(&what),
        })
    }

    fn change(
        &self,
        by: Actor,
        ask: ChangeAsk,
        binding: String,
        key: NewKey,
    ) -> BoxFuture<Result<AccountDoneDto, AccountRefusal>> {
        let what = change_words(&ask);
        let same = binding == self.binding(&what);
        self.note(format!(
            "change by {} {what} bound={same} with {} check={} looks_wrong_ok={}",
            who(&by),
            key_words(&key),
            key.check,
            key.looks_wrong_ok
        ));
        let refuse = *self.refuse_commit.lock().unwrap();
        Box::pin(async move {
            match refuse {
                Some(kind) => Err(refusal(kind)),
                None => Ok(done("The Account 'cloud' was changed.")),
            }
        })
    }

    fn plan_migrate(&self, ask: MigrateAsk) -> Result<MigratePlanned, AccountRefusal> {
        let what = migrate_words(&ask);
        self.note(format!("plan_migrate {what}"));
        if let Some(kind) = *self.refuse_plan.lock().unwrap() {
            return Err(refusal(kind));
        }
        if ask.rollback {
            return Ok(MigratePlanned {
                sentence: ROLLBACK_SENTENCE.into(),
                entries: Vec::new(),
                typed: vec!["rollback".into()],
                binding: self.binding(&what),
            });
        }
        let new_id = ask.renames.first().map(|(_, new)| new.clone());
        let row = |id: &str, new_id: Option<String>, outcome: &str| MigrateEntryDto {
            id: id.into(),
            new_id,
            destination: "Anthropic · api.anthropic.com".into(),
            outcome: outcome.into(),
            words: "Words for this entry.".into(),
        };
        Ok(MigratePlanned {
            sentence: MIGRATE_SENTENCE.into(),
            typed: vec![
                "work".into(),
                new_id.clone().unwrap_or_else(|| "spare".into()),
            ],
            entries: vec![
                row("cloud", None, "present"),
                row("work", None, "carried-over"),
                row("spare", new_id, "unconfirmed"),
            ],
            binding: self.binding(&what),
        })
    }

    fn migrate(
        &self,
        by: Actor,
        ask: MigrateAsk,
        binding: String,
    ) -> Result<AccountDoneDto, AccountRefusal> {
        let what = migrate_words(&ask);
        let same = binding == self.binding(&what);
        self.note(format!("migrate by {} {what} bound={same}", who(&by)));
        match *self.refuse_commit.lock().unwrap() {
            Some(kind) => Err(refusal(kind)),
            None => Ok(done("The old file was moved.")),
        }
    }

    fn plan_add(&self, ask: AddAsk) -> Result<AddPlanned, AccountRefusal> {
        self.note(format!("plan_add {}", add_words(&ask)));
        if let Some(kind) = *self.refuse_plan.lock().unwrap() {
            return Err(refusal(kind));
        }
        Ok(AddPlanned {
            sentence: ADD_SENTENCE.into(),
            host_words: "Calls will go to api.anthropic.com".into(),
            key: if ask.no_key {
                KeyStep::None
            } else {
                KeyStep::New
            },
            binding: self.binding(&add_words(&ask)),
        })
    }

    fn add(
        &self,
        by: Actor,
        ask: AddAsk,
        binding: String,
        key: NewKey,
    ) -> BoxFuture<Result<AccountDoneDto, AccountRefusal>> {
        let same = binding == self.binding(&add_words(&ask));
        let key_words = match &key.key {
            Some(k) if k.expose_secret() == KEY => "the key".to_string(),
            Some(_) => "another key".to_string(),
            None => "no key".to_string(),
        };
        self.note(format!(
            "add by {} {} bound={same} with {key_words} check={} looks_wrong_ok={}",
            who(&by),
            add_words(&ask),
            key.check,
            key.looks_wrong_ok
        ));
        let refuse = *self.refuse_commit.lock().unwrap();
        Box::pin(async move {
            match refuse {
                Some(kind) => Err(refusal(kind)),
                None => Ok(done("The Account 'cloud' was added.")),
            }
        })
    }

    fn plan_remove(&self, ask: RemoveAsk) -> Result<RemovePlanned, AccountRefusal> {
        let what = format!("{} keep={}", ask.id, ask.keep_key);
        self.note(format!("plan_remove {what}"));
        if let Some(kind) = *self.refuse_plan.lock().unwrap() {
            return Err(refusal(kind));
        }
        if *self.finish.lock().unwrap() {
            return Ok(RemovePlanned::Finish {
                sentence: FINISH_SENTENCE.into(),
                binding: self.binding(&what),
            });
        }
        Ok(RemovePlanned::Confirm {
            sentence: REMOVE_SENTENCE.into(),
            binding: self.binding(&what),
        })
    }

    fn remove(
        &self,
        by: Actor,
        ask: RemoveAsk,
        binding: String,
    ) -> Result<AccountDoneDto, AccountRefusal> {
        let what = format!("{} keep={}", ask.id, ask.keep_key);
        let same = binding == self.binding(&what);
        self.note(format!("remove by {} {what} bound={same}", who(&by)));
        match *self.refuse_commit.lock().unwrap() {
            Some(kind) => Err(refusal(kind)),
            None => Ok(done("The Account 'cloud' was removed.")),
        }
    }

    fn plan_replace(&self, ask: ReplaceAsk) -> Result<ReplacePlanned, AccountRefusal> {
        self.note(format!("plan_replace {}", ask.id));
        if let Some(kind) = *self.refuse_plan.lock().unwrap() {
            return Err(refusal(kind));
        }
        Ok(ReplacePlanned {
            sentence: REPLACE_SENTENCE.into(),
            host_words: "Calls will go to api.anthropic.com".into(),
            binding: self.binding(&ask.id),
        })
    }

    fn replace_key(
        &self,
        by: Actor,
        ask: ReplaceAsk,
        binding: String,
        key: NewKey,
    ) -> BoxFuture<Result<AccountDoneDto, AccountRefusal>> {
        let same = binding == self.binding(&ask.id);
        let key_words = match &key.key {
            Some(k) if k.expose_secret() == KEY => "the key",
            Some(_) => "another key",
            None => "no key",
        };
        self.note(format!(
            "replace by {} {} bound={same} with {key_words} check={} looks_wrong_ok={}",
            who(&by),
            ask.id,
            key.check,
            key.looks_wrong_ok
        ));
        let refuse = *self.refuse_commit.lock().unwrap();
        Box::pin(async move {
            match refuse {
                Some(kind) => Err(refusal(kind)),
                None => Ok(done("The key of 'cloud' was replaced.")),
            }
        })
    }
}

// --------------------------------------------------------------- the client

struct Resp {
    status: u16,
    head: String,
    body: String,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
    fn code(&self) -> String {
        self.json()["code"].as_str().unwrap_or_default().to_string()
    }
}

fn parse(text: &str) -> Resp {
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((text, ""));
    Resp {
        status: head
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
        head: head.to_string(),
        body: body.to_string(),
    }
}

type Headers = Vec<(&'static str, String)>;

async fn send(port: u16, method: &str, path: &str, extra: &Headers, body: &str) -> Resp {
    let mut s =
        format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{port}\r\n");
    for (k, v) in extra {
        s.push_str(&format!("{k}: {v}\r\n"));
    }
    if method == "POST" {
        s.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    s.push_str("\r\n");
    s.push_str(body);
    let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    c.write_all(s.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut buf)).await;
    parse(&String::from_utf8_lossy(&buf))
}

/// One browser session and, when connected, its socket.
struct Session {
    port: u16,
    headers: Headers,
}

/// The session's event stream; the server's frames are not masked.
struct Socket {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl Socket {
    async fn fill(&mut self, n: usize, deadline: Instant) -> bool {
        let mut tmp = [0u8; 4096];
        while self.buf.len() < n {
            match tokio::time::timeout_at(deadline, self.stream.read(&mut tmp)).await {
                Ok(Ok(got)) if got > 0 => self.buf.extend_from_slice(&tmp[..got]),
                _ => return false,
            }
        }
        true
    }

    /// The next `confirm.token` frame's data, if one comes within `wait`.
    async fn token(&mut self, wait: Duration) -> Option<Value> {
        let deadline = Instant::now() + wait;
        loop {
            if !self.fill(2, deadline).await {
                return None;
            }
            let (len, off) = match self.buf[1] & 0x7f {
                126 => {
                    if !self.fill(4, deadline).await {
                        return None;
                    }
                    (u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize, 4)
                }
                127 => panic!("no frame here is over 64 KiB"),
                n => (n as usize, 2),
            };
            if !self.fill(off + len, deadline).await {
                return None;
            }
            let payload: Vec<u8> = self.buf.drain(..off + len).skip(off).collect();
            let frame: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
            if frame["kind"] == "confirm.token" {
                return Some(frame["data"].clone());
            }
        }
    }
}

impl Session {
    async fn post(&self, path: &str, body: &Value) -> Resp {
        send(self.port, "POST", path, &self.headers, &body.to_string()).await
    }

    fn header(&self, name: &str) -> String {
        self.headers
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.clone())
            .unwrap()
    }

    async fn connect(&self) -> Socket {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        let request = format!(
            "GET /api/v1/events HTTP/1.1\r\nConnection: Upgrade\r\nHost: 127.0.0.1:{}\r\nOrigin: {}\r\nCookie: {}\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: am.csrf.{}\r\n\r\n",
            self.port,
            self.header("Origin"),
            self.header("Cookie"),
            self.header("X-AM-CSRF"),
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = Socket {
            stream,
            buf: Vec::new(),
        };
        let end = loop {
            if let Some(i) = socket.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            let more = socket.buf.len() + 1;
            assert!(socket.fill(more, deadline).await, "no answer to an upgrade");
        };
        let head = String::from_utf8_lossy(&socket.buf[..end]).to_string();
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        socket.buf.drain(..end);
        socket
    }

    /// Call 1 of `body` and the token its socket got.
    async fn token_for(&self, socket: &mut Socket, path: &str, body: &Value) -> String {
        let r = self.post(path, body).await;
        assert_eq!(r.status, 202, "{path}: {}\n{}", r.head, r.body);
        let frame = socket
            .token(Duration::from_secs(5))
            .await
            .expect("a confirm.token frame");
        assert_eq!(frame["requestId"], r.json()["requestId"]);
        frame["token"].as_str().unwrap().to_string()
    }
}

struct Served {
    port: u16,
    state: AppState,
    fake: Arc<Fake>,
}

async fn serve(with_desk: bool) -> Served {
    let (listener, port) = bind(0).await.unwrap();
    let fake = Fake::new();
    let mut builder = AppState::builder(port);
    if with_desk {
        builder = builder.accounts_desk(fake.clone());
    }
    let state = builder.build();
    let app = router(state.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, app, std::future::pending()).await;
    });
    Served { port, state, fake }
}

impl Served {
    async fn session(&self) -> Session {
        let origin = format!("http://127.0.0.1:{}", self.port);
        let code = self.state.issue_launch_code();
        let r = send(
            self.port,
            "POST",
            "/api/v1/session",
            &vec![("Origin", origin.clone())],
            &json!({ "code": code }).to_string(),
        )
        .await;
        assert_eq!(r.status, 200, "{}", r.body);
        let cookie = r
            .head
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.split(';').next().unwrap().trim().to_string())
            .expect("a cookie");
        let csrf = r.json()["csrf"].as_str().unwrap().to_string();
        Session {
            port: self.port,
            headers: vec![("Cookie", cookie), ("X-AM-CSRF", csrf), ("Origin", origin)],
        }
    }

    fn cli(&self) -> Headers {
        vec![(
            "X-AM-CLI-Token",
            self.state.cli_token().expose().to_string(),
        )]
    }
}

fn add_body() -> Value {
    json!({ "id": "cloud", "provider": "anthropic", "noKey": false })
}

/// What a person sends with the token to add `cloud`.
fn add_with(token: &str) -> Value {
    json!({ "confirmToken": token, "typedId": "cloud", "key": KEY })
}

fn remove_body() -> Value {
    json!({ "id": "cloud", "keepKey": false })
}

fn with(mut body: Value, more: Value) -> Value {
    for (k, v) in more.as_object().unwrap() {
        body[k] = v.clone();
    }
    body
}

fn no_store(r: &Resp, what: &str) {
    assert!(
        r.head
            .to_ascii_lowercase()
            .lines()
            .any(|l| l.starts_with("cache-control:") && l.contains("no-store")),
        "{what}: every Accounts answer is no-store:\n{}",
        r.head
    );
}

// --------------------------------------------------------------------- add

/// ADD_KEY: call 1 answers 202 with the sentence, the host and which key to
/// ask for, and not the token; call 2 hands the desk the owner, the same
/// request, its binding and the key, and answers what was done.
#[tokio::test]
async fn an_add_is_two_calls_and_the_key_comes_only_with_the_token() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;

    let first = session.post(ADD, &add_body()).await;
    assert_eq!(first.status, 202, "{}", first.body);
    no_store(&first, "call 1");
    let v = first.json();
    assert_eq!(v["sentence"], ADD_SENTENCE);
    assert_eq!(v["hostWords"], "Calls will go to api.anthropic.com");
    assert_eq!(v["key"], "new");
    assert!(v["expiresAt"].as_str().is_some(), "{v}");
    let frame = socket.token(Duration::from_secs(5)).await.expect("a token");
    let token = frame["token"].as_str().unwrap();
    assert!(
        !first.body.contains(token),
        "the token goes on the socket only"
    );
    assert!(s.fake.commits().is_empty(), "nothing is added by call 1");

    let second = session
        .post(
            ADD,
            &with(
                add_body(),
                json!({ "confirmToken": token, "typedId": "cloud", "key": KEY, "checkKey": true }),
            ),
        )
        .await;
    assert_eq!(second.status, 200, "{}", second.body);
    no_store(&second, "call 2");
    assert_eq!(second.json()["words"], "The Account 'cloud' was added.");
    assert_eq!(second.json()["entryId"], "e1");
    assert_eq!(second.json()["keyCheck"], "200");
    assert!(!second.body.contains(KEY));
    assert_eq!(
        s.fake.commits(),
        [
            "add by owner/Owner cloud anthropic None None no_key=false bound=true with the key check=true looks_wrong_ok=false"
        ]
    );
}

/// CHECK_SKIPPED and KEY_SHAPE's yes reach the desk as they were sent, and
/// a call that names neither asks for the check.
#[tokio::test]
async fn the_skip_and_the_wrong_prefix_yes_reach_the_desk_as_sent() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let skip = || json!({ "checkKey": false });
    for (first, more, want) in [
        (json!({}), json!({}), "check=true looks_wrong_ok=false"),
        (skip(), json!({}), "check=false looks_wrong_ok=false"),
        (
            skip(),
            json!({ "keyLooksWrongOk": true }),
            "check=false looks_wrong_ok=true",
        ),
    ] {
        let first = with(add_body(), first);
        let token = session.token_for(&mut socket, ADD, &first).await;
        let body = with(with(first, add_with(&token)), more);
        let r = session.post(ADD, &body).await;
        assert_eq!(r.status, 200, "{}", r.body);
        let last = s.fake.commits().pop().unwrap();
        assert!(last.ends_with(want), "{last}");
    }
}

/// AD-15 New-key check: the token is bound to whether the check is skipped.
/// One issued for a checked key does not confirm an unchecked one, nor the
/// other way round, and it is used up.
#[tokio::test]
async fn a_token_for_a_checked_key_does_not_skip_the_check() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    for (first, second) in [
        (json!({}), json!({ "checkKey": false })),
        (json!({ "checkKey": true }), json!({ "checkKey": false })),
        (json!({ "checkKey": false }), json!({ "checkKey": true })),
    ] {
        let asked = with(add_body(), first.clone());
        let token = session.token_for(&mut socket, ADD, &asked).await;
        let sent = with(with(asked.clone(), add_with(&token)), second);
        let r = session.post(ADD, &sent).await;
        assert_eq!(r.status, 403, "{first}: {}", r.body);
        assert_eq!(r.code(), "confirm-token-invalid");
        let r = session.post(ADD, &with(asked, add_with(&token))).await;
        assert_eq!(r.status, 403, "{first}: used up: {}", r.body);
    }
    assert!(s.fake.commits().is_empty(), "{:?}", s.fake.commits());
}

/// AD-15 Retirement: the card's add asks for the typed id beside the token,
/// and the server checks it. Missing or not exact: nothing reaches the desk,
/// the key is not repeated, the token is used up.
#[tokio::test]
async fn an_add_needs_the_id_typed_exactly() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    for typed in [Value::Null, json!(""), json!("clou"), json!("Cloud")] {
        let token = session.token_for(&mut socket, ADD, &add_body()).await;
        let body = with(
            with(add_body(), add_with(&token)),
            json!({ "typedId": typed }),
        );
        let r = session.post(ADD, &body).await;
        assert_eq!(r.status, 400, "{typed}: {}", r.body);
        assert!(r.body.contains("id typed exactly"), "{typed}: {}", r.body);
        assert!(!r.body.contains(KEY));
        no_store(&r, "a wrong id");
        let right = with(add_body(), add_with(&token));
        let r = session.post(ADD, &right).await;
        assert_eq!(r.status, 403, "{typed}: used up: {}", r.body);
    }
    assert!(s.fake.commits().is_empty(), "{:?}", s.fake.commits());
}

/// A key on call 1 is refused and dropped: nothing is planned with it, no
/// token is issued, and the answer does not repeat it.
#[tokio::test]
async fn a_key_on_the_first_call_is_refused_and_not_repeated() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;

    let r = session
        .post(ADD, &with(add_body(), json!({ "key": KEY })))
        .await;

    assert_eq!(r.status, 400, "{}", r.body);
    assert!(!r.body.contains(KEY) && !r.head.contains(KEY));
    no_store(&r, "a refused key");
    assert!(socket.token(Duration::from_millis(300)).await.is_none());
    assert!(s.fake.commits().is_empty());
}

/// Bodies that are not the command are refused before the desk, and a key
/// in one is not repeated by the reader's own words.
#[tokio::test]
async fn a_body_that_is_not_the_command_is_refused_and_not_repeated() {
    let s = serve(true).await;
    let session = s.session().await;
    let unknown = with(add_body(), json!({ "apiKey": KEY })).to_string();
    let not_text = with(add_body(), json!({ "key": [KEY] })).to_string();
    let as_bool = with(add_body(), json!({ "noKey": KEY })).to_string();
    let cut = format!(r#"{{"id":"cloud","key":"{KEY}"#);
    let bodies = ["", "{}", &unknown, &not_text, &as_bool, &cut];
    for body in bodies {
        for path in [ADD, REMOVE] {
            let r = send(s.port, "POST", path, &session.headers, body).await;
            assert_eq!(r.status, 400, "{path}: {}", r.body);
            assert!(!r.body.contains(KEY), "{path} repeats the key");
            no_store(&r, path);
        }
    }
    assert!(s.fake.calls.lock().unwrap().is_empty());
}

/// No live socket: 409 `websocket-required`, for both.
#[tokio::test]
async fn without_a_live_socket_no_token_is_issued() {
    let s = serve(true).await;
    let session = s.session().await;
    for (path, body) in [(ADD, add_body()), (REMOVE, remove_body())] {
        let r = session.post(path, &body).await;
        assert_eq!(r.status, 409, "{path}: {}", r.body);
        assert_eq!(r.code(), "websocket-required", "{path}");
        no_store(&r, path);
    }
    assert!(s.fake.commits().is_empty());
}

/// The token is bound to the exact request: any other field, the other
/// verb, another session or a second use is 403, reaches no commit, and
/// uses the token up.
#[tokio::test]
async fn a_token_is_good_for_its_own_request_once() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let changed = [
        json!({ "id": "other" }),
        json!({ "provider": "openai" }),
        json!({ "name": "Another" }),
        json!({ "baseUrl": "https://elsewhere.example/v1" }),
        json!({ "noKey": true }),
    ];
    for change in changed {
        let token = session.token_for(&mut socket, ADD, &add_body()).await;
        let mut body = with(
            add_body(),
            json!({ "confirmToken": token, "typedId": "cloud" }),
        );
        if change.get("noKey").is_none() {
            body["key"] = json!(KEY);
        }
        let r = session.post(ADD, &with(body.clone(), change.clone())).await;
        assert_eq!(r.status, 403, "{change}: {}", r.body);
        assert_eq!(r.code(), "confirm-token-invalid", "{change}");
        assert!(!r.body.contains(KEY));
        // Used up: the right request with it is refused too.
        body["key"] = json!(KEY);
        let r = session.post(ADD, &body).await;
        assert_eq!(r.status, 403, "{change}: {}", r.body);
    }

    // The other verb.
    let token = session.token_for(&mut socket, ADD, &add_body()).await;
    let r = session
        .post(
            REMOVE,
            &with(
                remove_body(),
                json!({ "confirmToken": token, "typedId": "cloud", "yes": true }),
            ),
        )
        .await;
    assert_eq!(r.status, 403, "{}", r.body);

    // Another session.
    let token = session.token_for(&mut socket, ADD, &add_body()).await;
    let other = s.session().await;
    let _other_socket = other.connect().await;
    let body = with(add_body(), add_with(&token));
    assert_eq!(other.post(ADD, &body).await.status, 403);

    // A token never issued.
    let body = with(add_body(), add_with("made-up"));
    assert_eq!(session.post(ADD, &body).await.status, 403);
    assert!(s.fake.commits().is_empty(), "{:?}", s.fake.commits());

    // One use.
    let token = session.token_for(&mut socket, ADD, &add_body()).await;
    let body = with(add_body(), add_with(&token));
    assert_eq!(session.post(ADD, &body).await.status, 200);
    assert_eq!(session.post(ADD, &body).await.status, 403);
    assert_eq!(s.fake.commits().len(), 1);
}

/// STALE: what the plan read changed between the calls. The commit is
/// refused (403 by the handler, or 409 when the desk finds it), never done
/// with the new state, and the token is used up.
#[tokio::test]
async fn a_changed_state_between_the_calls_is_refused() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let confirmed = json!({ "typedId": "cloud", "yes": true });
    for (path, first, more) in [
        (ADD, add_body(), json!({ "typedId": "cloud", "key": KEY })),
        (REMOVE, remove_body(), confirmed),
    ] {
        let token = session.token_for(&mut socket, path, &first).await;
        *s.fake.state.lock().unwrap() = format!("changed before {path}");
        *s.fake.refuse_commit.lock().unwrap() = Some(AccountRefusalKind::Changed);
        let second = with(with(first, more), json!({ "confirmToken": token }));
        let r = session.post(path, &second).await;
        assert!([403, 409].contains(&r.status), "{path}: {}", r.body);
        assert!(
            !s.fake.commits().iter().any(|c| c.contains("bound=true")),
            "{path}: {:?}",
            s.fake.commits()
        );
        *s.fake.refuse_commit.lock().unwrap() = None;
        let r = session.post(path, &second).await;
        assert_eq!(r.status, 403, "{path}: the token is used up: {}", r.body);
    }
}

// ------------------------------------------------------------------ remove

/// REMOVE_KEYED: the typed id, a yes and the token, then the desk once,
/// with the owner.
#[tokio::test]
async fn a_remove_needs_the_id_a_yes_and_the_token() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;

    let first = session.post(REMOVE, &remove_body()).await;
    assert_eq!(first.status, 202, "{}", first.body);
    assert_eq!(first.json()["sentence"], REMOVE_SENTENCE);
    no_store(&first, "call 1");
    let frame = socket.token(Duration::from_secs(5)).await.expect("a token");
    let r = session
        .post(
            REMOVE,
            &with(
                remove_body(),
                json!({ "confirmToken": frame["token"], "typedId": "cloud", "yes": true }),
            ),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["words"], "The Account 'cloud' was removed.");
    no_store(&r, "call 2");
    assert_eq!(
        s.fake.commits(),
        ["remove by owner/Owner cloud keep=false bound=true"]
    );
}

/// A wrong or missing id, a missing yes or a `false` one, with a valid
/// token: refused, the desk's commit not reached, the token used up. And
/// `keepKey` is part of what the token confirms.
#[tokio::test]
async fn a_wrong_id_or_no_yes_removes_nothing_and_uses_the_token_up() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    for more in [
        json!({}),
        json!({ "yes": true }),
        json!({ "typedId": "cloud" }),
        json!({ "typedId": "cloud", "yes": false }),
        json!({ "typedId": "clou", "yes": true }),
        json!({ "typedId": "Cloud", "yes": true }),
        json!({ "typedId": "cloud", "yes": true, "keepKey": true }),
    ] {
        let token = session.token_for(&mut socket, REMOVE, &remove_body()).await;
        let body = with(
            with(remove_body(), json!({ "confirmToken": token })),
            more.clone(),
        );
        let r = session.post(REMOVE, &body).await;
        assert!([400, 403].contains(&r.status), "{more}: {}", r.body);
        let right = with(
            remove_body(),
            json!({ "confirmToken": token, "typedId": "cloud", "yes": true }),
        );
        let r = session.post(REMOVE, &right).await;
        assert_eq!(r.status, 403, "{more}: used up: {}", r.body);
    }
    // No token at all, however complete the rest: call 1 again, not a remove.
    let r = session
        .post(
            REMOVE,
            &with(remove_body(), json!({ "typedId": "cloud", "yes": true })),
        )
        .await;
    assert_ne!(r.status, 200, "{}", r.body);
    assert!(s.fake.commits().is_empty(), "{:?}", s.fake.commits());
}

/// REMOVE_UNFINISHED (AD-15 Retirement): finishing a removal whose Account
/// has left the file takes the token alone. Call 1 commits nothing and says
/// that nothing is typed; call 2 needs the token, once, and no id or yes.
#[tokio::test]
async fn a_confirmed_removal_is_finished_with_the_token_alone() {
    let s = serve(true).await;
    *s.fake.finish.lock().unwrap() = true;
    let session = s.session().await;
    let mut socket = session.connect().await;

    let first = session.post(REMOVE, &remove_body()).await;
    assert_eq!(first.status, 202, "{}", first.body);
    assert_eq!(first.json()["sentence"], FINISH_SENTENCE);
    assert_eq!(first.json()["finish"], true, "{}", first.body);
    no_store(&first, "call 1");
    assert!(s.fake.commits().is_empty(), "call 1 is not the commit");
    let frame = socket.token(Duration::from_secs(5)).await.expect("a token");

    let made_up = with(remove_body(), json!({ "confirmToken": "made-up" }));
    let r = session.post(REMOVE, &made_up).await;
    assert_eq!(r.status, 403, "{}", r.body);
    assert!(s.fake.commits().is_empty(), "{:?}", s.fake.commits());

    let body = with(remove_body(), json!({ "confirmToken": frame["token"] }));
    let r = session.post(REMOVE, &body).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        s.fake.commits(),
        ["remove by owner/Owner cloud keep=false bound=true"]
    );
    assert_eq!(session.post(REMOVE, &body).await.status, 403, "one use");
    assert_eq!(s.fake.commits().len(), 1);
}

/// A token for finishing a removal confirms no whole removal, though the
/// rest is complete: the Account came back between the calls.
#[tokio::test]
async fn a_finishing_token_removes_no_account_that_came_back() {
    let s = serve(true).await;
    *s.fake.finish.lock().unwrap() = true;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let token = session.token_for(&mut socket, REMOVE, &remove_body()).await;
    *s.fake.finish.lock().unwrap() = false;
    let whole = json!({ "confirmToken": token, "typedId": "cloud", "yes": true });
    let r = session.post(REMOVE, &with(remove_body(), whole)).await;
    assert_eq!(r.status, 403, "{}", r.body);
    assert!(s.fake.commits().is_empty(), "{:?}", s.fake.commits());
}

/// REMOVE_BLOCKED, REMOVE_UNREACHABLE and every refused plan: the desk's
/// words, fix and details as they are, and no token.
#[tokio::test]
async fn a_refused_plan_keeps_its_words_and_issues_no_token() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    for (kind, status, code) in [
        (AccountRefusalKind::InUse, 409, "account-in-use"),
        (AccountRefusalKind::Unreachable, 409, "projects-unreachable"),
        (AccountRefusalKind::NotFound, 404, "account-not-found"),
        (AccountRefusalKind::Invalid, 400, "account-invalid"),
    ] {
        *s.fake.refuse_plan.lock().unwrap() = Some(kind);
        for (path, body) in [(ADD, add_body()), (REMOVE, remove_body())] {
            let r = session.post(path, &body).await;
            assert_eq!(r.status, status, "{path} {code}: {}", r.body);
            let v = r.json();
            assert_eq!(v["code"], code);
            assert_eq!(v["message"], "Words from the desk.");
            assert_eq!(v["fix"], "A fix from the desk.");
            assert_eq!(v["details"], json!({ "usedBy": ["scout"] }));
            no_store(&r, code);
        }
    }
    assert!(socket.token(Duration::from_millis(300)).await.is_none());
    assert!(s.fake.commits().is_empty());
}

/// Every refusal of a commit keeps its words under its own code.
#[tokio::test]
async fn a_refused_commit_keeps_its_words_and_its_status() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    for (kind, status, code) in [
        (AccountRefusalKind::Changed, 409, "account-changed"),
        (AccountRefusalKind::KeyShape, 422, "key-not-usable"),
        (AccountRefusalKind::KeyLooksWrong, 422, "key-looks-wrong"),
        (AccountRefusalKind::KeyMismatch, 409, "key-mismatch"),
        (AccountRefusalKind::KeyRefused, 422, "key-refused"),
        (AccountRefusalKind::Failed, 500, "account-failed"),
    ] {
        let token = session.token_for(&mut socket, ADD, &add_body()).await;
        *s.fake.refuse_commit.lock().unwrap() = Some(kind);
        let r = session.post(ADD, &with(add_body(), add_with(&token))).await;
        *s.fake.refuse_commit.lock().unwrap() = None;
        assert_eq!(r.status, status, "{code}: {}", r.body);
        assert_eq!(r.code(), code);
        assert_eq!(r.json()["message"], "Words from the desk.");
        assert!(!r.body.contains(KEY));
        no_store(&r, code);
    }
}

// ------------------------------------------------- replace a key (story 5.21)

fn replace_body() -> Value {
    json!({ "id": "cloud" })
}

/// What a person sends with the token to replace the key of `cloud`.
fn replace_with(token: &str) -> Value {
    json!({ "confirmToken": token, "typedId": "cloud", "yes": true, "key": KEY })
}

/// Call 1 answers 202 with the sentence and the host, and not the token;
/// call 2 hands the desk the owner, the same Account, its binding and the
/// key, checked unless it is said otherwise.
#[tokio::test]
async fn a_replacement_is_two_calls_and_the_key_comes_only_with_the_token() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;

    let first = session.post(REPLACE, &replace_body()).await;
    assert_eq!(first.status, 202, "{}", first.body);
    no_store(&first, "call 1");
    let v = first.json();
    assert_eq!(v["sentence"], REPLACE_SENTENCE);
    assert_eq!(v["hostWords"], "Calls will go to api.anthropic.com");
    let frame = socket.token(Duration::from_secs(5)).await.expect("a token");
    let token = frame["token"].as_str().unwrap();
    assert!(!first.body.contains(token), "it goes on the socket only");
    assert!(s.fake.commits().is_empty(), "call 1 replaces nothing");

    let body = with(replace_body(), replace_with(token));
    let second = session.post(REPLACE, &body).await;
    assert_eq!(second.status, 200, "{}", second.body);
    no_store(&second, "call 2");
    assert_eq!(second.json()["words"], "The key of 'cloud' was replaced.");
    assert_eq!(second.json()["keyCheck"], "200");
    assert!(!second.body.contains(KEY));
    assert_eq!(
        s.fake.commits(),
        ["replace by owner/Owner cloud bound=true with the key check=true looks_wrong_ok=false"]
    );
    assert_eq!(session.post(REPLACE, &body).await.status, 403, "one use");
    assert_eq!(s.fake.commits().len(), 1);
}

/// The choice about the check and the yes to an unusual key reach the desk
/// as sent; a token for one choice does not confirm the other.
#[tokio::test]
async fn a_replacements_token_is_bound_to_the_choice_about_the_check() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let skip = with(replace_body(), json!({ "checkKey": false }));
    let token = session.token_for(&mut socket, REPLACE, &skip).await;
    let sure = with(replace_with(&token), json!({ "keyLooksWrongOk": true }));
    let r = session.post(REPLACE, &with(skip.clone(), sure)).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let last = s.fake.commits().pop().unwrap();
    assert!(last.ends_with("check=false looks_wrong_ok=true"), "{last}");

    let checked = with(replace_body(), json!({ "checkKey": true }));
    for (first, second) in [
        (&skip, &checked),
        (&checked, &skip),
        (&replace_body(), &skip),
    ] {
        let token = session.token_for(&mut socket, REPLACE, first).await;
        for sent in [second, first] {
            let body = with(sent.clone(), replace_with(&token));
            let r = session.post(REPLACE, &body).await;
            assert_eq!(r.status, 403, "{first}, {sent}: {}", r.body);
            assert_eq!(r.code(), "confirm-token-invalid");
        }
    }
    assert_eq!(s.fake.commits().len(), 1);
}

/// AD-15 Key replacement: the id typed exactly and a yes, beside the token,
/// which is used up either way.
#[tokio::test]
async fn a_replacement_needs_the_id_typed_exactly_and_a_yes() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    for wrong in [
        json!({ "typedId": null }),
        json!({ "typedId": "clou" }),
        json!({ "typedId": "Cloud" }),
        json!({ "yes": null }),
        json!({ "yes": false }),
    ] {
        let token = session
            .token_for(&mut socket, REPLACE, &replace_body())
            .await;
        let whole = with(replace_body(), replace_with(&token));
        let r = session
            .post(REPLACE, &with(whole.clone(), wrong.clone()))
            .await;
        assert_eq!(r.status, 400, "{wrong}: {}", r.body);
        assert!(r.body.contains("id typed exactly and a yes"), "{}", r.body);
        assert!(!r.body.contains(KEY));
        no_store(&r, "a wrong id or yes");
        let r = session.post(REPLACE, &whole).await;
        assert_eq!(r.status, 403, "{wrong}: used up: {}", r.body);
    }
    assert!(s.fake.commits().is_empty(), "{:?}", s.fake.commits());
}

/// A key on call 1, and bodies that are not the command: refused before the
/// desk plans anything, with the key not repeated and no token sent.
#[tokio::test]
async fn a_replacement_that_cannot_be_read_is_refused_and_not_repeated() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let early = with(replace_body(), json!({ "key": KEY })).to_string();
    let unknown = with(replace_body(), json!({ "apiKey": KEY })).to_string();
    let not_text = with(replace_body(), json!({ "key": [KEY] })).to_string();
    let as_bool = with(replace_body(), json!({ "yes": KEY })).to_string();
    let cut = format!(r#"{{"id":"cloud","key":"{KEY}"#);
    for body in ["", "{}", &early, &unknown, &not_text, &as_bool, &cut] {
        let r = send(s.port, "POST", REPLACE, &session.headers, body).await;
        assert_eq!(r.status, 400, "{}", r.body);
        assert!(!r.body.contains(KEY) && !r.head.contains(KEY));
        no_store(&r, "a refused body");
    }
    assert!(socket.token(Duration::from_millis(300)).await.is_none());
    assert!(s.fake.calls.lock().unwrap().is_empty());
}

/// A token of another Account, another verb, another session, a changed
/// state or nobody: 403, and no commit.
#[tokio::test]
async fn a_replacement_takes_only_its_own_token() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let mut tokens = vec!["made-up".to_string()];
    for (path, first) in [
        (REPLACE, json!({ "id": "other" })),
        (ADD, add_body()),
        (REMOVE, remove_body()),
    ] {
        tokens.push(session.token_for(&mut socket, path, &first).await);
    }
    let other = s.session().await;
    let mut other_socket = other.connect().await;
    tokens.push(
        other
            .token_for(&mut other_socket, REPLACE, &replace_body())
            .await,
    );
    for token in &tokens {
        let body = with(replace_body(), replace_with(token));
        let r = session.post(REPLACE, &body).await;
        assert_eq!(r.status, 403, "{}", r.body);
        assert_eq!(r.code(), "confirm-token-invalid");
    }
    let token = session
        .token_for(&mut socket, REPLACE, &replace_body())
        .await;
    *s.fake.state.lock().unwrap() = "changed".into();
    let body = with(replace_body(), replace_with(&token));
    assert_eq!(session.post(REPLACE, &body).await.status, 403);
    assert!(s.fake.commits().is_empty(), "{:?}", s.fake.commits());
}

/// The CLI token, a session with no socket, and a server with no desk.
#[tokio::test]
async fn a_replacement_is_refused_to_the_cli_without_a_socket_and_without_a_desk() {
    let s = serve(true).await;
    for body in [
        replace_body(),
        with(replace_body(), replace_with("made-up")),
    ] {
        let r = send(s.port, "POST", REPLACE, &s.cli(), &body.to_string()).await;
        assert_eq!(r.status, 403, "{}", r.body);
        assert_eq!(r.code(), "ui-class-only");
        assert!(!r.body.contains(KEY));
    }
    assert!(s.fake.calls.lock().unwrap().is_empty());
    let r = s.session().await.post(REPLACE, &replace_body()).await;
    assert_eq!(r.status, 409, "{}", r.body);
    assert_eq!(r.code(), "websocket-required");
    assert!(s.fake.commits().is_empty());

    let none = serve(false).await;
    let r = none.session().await.post(REPLACE, &replace_body()).await;
    assert_eq!(r.status, 503, "{}", r.body);
    assert_eq!(r.code(), "no-accounts-desk");
}

/// The desk's refusals keep their words and status, of a plan and of a
/// commit.
#[tokio::test]
async fn a_refused_replacement_keeps_the_desks_words() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    for (kind, status, code) in [
        (AccountRefusalKind::NotFound, 404, "account-not-found"),
        (AccountRefusalKind::Invalid, 400, "account-invalid"),
    ] {
        *s.fake.refuse_plan.lock().unwrap() = Some(kind);
        let r = session.post(REPLACE, &replace_body()).await;
        assert_eq!((r.status, r.code().as_str()), (status, code));
        assert_eq!(r.json()["message"], "Words from the desk.");
    }
    assert!(socket.token(Duration::from_millis(300)).await.is_none());
    *s.fake.refuse_plan.lock().unwrap() = None;
    for (kind, status, code) in [
        (AccountRefusalKind::Changed, 409, "account-changed"),
        (AccountRefusalKind::KeyShape, 422, "key-not-usable"),
        (AccountRefusalKind::KeyLooksWrong, 422, "key-looks-wrong"),
        (AccountRefusalKind::KeyRefused, 422, "key-refused"),
        (AccountRefusalKind::Failed, 500, "account-failed"),
    ] {
        let token = session
            .token_for(&mut socket, REPLACE, &replace_body())
            .await;
        *s.fake.refuse_commit.lock().unwrap() = Some(kind);
        let body = with(replace_body(), replace_with(&token));
        let r = session.post(REPLACE, &body).await;
        *s.fake.refuse_commit.lock().unwrap() = None;
        assert_eq!((r.status, r.code().as_str()), (status, code));
        assert_eq!(r.json()["message"], "Words from the desk.");
        assert!(!r.body.contains(KEY));
        no_store(&r, code);
    }
}

// ------------------------------------------ change or confirm (story 5.5b)

/// Another provider, so a new key.
fn change_body() -> Value {
    json!({ "id": "cloud", "provider": "openai", "noKey": false })
}

/// What a person sends with the token to change `cloud`.
fn change_with(token: &str) -> Value {
    json!({ "confirmToken": token, "typedId": "cloud", "yes": true, "key": KEY })
}

/// Call 1 answers 202 with where the calls went and will go, and whether a
/// new key is asked for, and not the token; call 2 hands the desk the owner,
/// the same request, its binding and the key.
#[tokio::test]
async fn a_change_is_two_calls_and_shows_the_old_and_the_new_side_by_side() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;

    let first = session.post(CHANGE, &change_body()).await;
    assert_eq!(first.status, 202, "{}", first.body);
    no_store(&first, "call 1");
    let v = first.json();
    assert_eq!(v["sentence"], CHANGE_SENTENCE);
    assert_eq!(v["hostWords"], "Calls will go to api.openai.com");
    assert_eq!(v["from"], "Anthropic · api.anthropic.com");
    assert_eq!(v["to"], "OpenAI · api.openai.com");
    assert_eq!(v["key"], "new");
    assert!(v["expiresAt"].as_str().is_some(), "{v}");
    let frame = socket.token(Duration::from_secs(5)).await.expect("a token");
    let token = frame["token"].as_str().unwrap();
    assert!(!first.body.contains(token), "it goes on the socket only");
    assert!(s.fake.commits().is_empty(), "call 1 changes nothing");

    let body = with(change_body(), change_with(token));
    let second = session.post(CHANGE, &body).await;
    assert_eq!(second.status, 200, "{}", second.body);
    no_store(&second, "call 2");
    assert_eq!(second.json()["words"], "The Account 'cloud' was changed.");
    assert_eq!(second.json()["keyCheck"], "200");
    assert!(!second.body.contains(KEY));
    assert_eq!(
        s.fake.commits(),
        [
            "change by owner/Owner cloud Some(\"openai\") None no_key=false bound=true with the key check=true looks_wrong_ok=false"
        ]
    );
    assert_eq!(session.post(CHANGE, &body).await.status, 403, "one use");
    assert_eq!(s.fake.commits().len(), 1);
}

/// A new address keeps the key, a keyless server has none, and a plain
/// confirmation names neither provider nor address.
#[tokio::test]
async fn every_form_of_a_change_reaches_the_desk_as_sent() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let sent = json!({ "typedId": "cloud", "yes": true });
    for (body, key, want) in [
        (
            json!({ "id": "cloud", "provider": "openai-compatible", "baseUrl": "https://models.example/v2", "noKey": false }),
            "kept",
            "cloud Some(\"openai-compatible\") Some(\"https://models.example/v2\") no_key=false",
        ),
        (
            json!({ "id": "cloud", "provider": "openai-compatible", "baseUrl": "http://127.0.0.1:8080/v1", "noKey": true }),
            "none",
            "cloud Some(\"openai-compatible\") Some(\"http://127.0.0.1:8080/v1\") no_key=true",
        ),
        (
            json!({ "id": "cloud", "noKey": false }),
            "new",
            "cloud None None no_key=false",
        ),
    ] {
        let first = session.post(CHANGE, &body).await;
        assert_eq!(first.status, 202, "{want}: {}", first.body);
        assert_eq!(first.json()["key"], key, "{want}");
        let frame = socket.token(Duration::from_secs(5)).await.expect("a token");
        let more = with(sent.clone(), json!({ "confirmToken": frame["token"] }));
        let r = session.post(CHANGE, &with(body, more)).await;
        assert_eq!(r.status, 200, "{want}: {}", r.body);
        let last = s.fake.commits().pop().unwrap();
        assert!(last.contains(&format!("{want} bound=true")), "{last}");
        assert!(last.contains("with no key"), "{last}");
    }
}

/// The choice about the check, the provider, the address and the key switch
/// are what the token is for: with another one it is refused and used up.
#[tokio::test]
async fn a_changes_token_is_bound_to_all_that_was_asked() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let skip = with(change_body(), json!({ "checkKey": false }));
    let token = session.token_for(&mut socket, CHANGE, &skip).await;
    let sure = with(change_with(&token), json!({ "keyLooksWrongOk": true }));
    let r = session.post(CHANGE, &with(skip.clone(), sure)).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let last = s.fake.commits().pop().unwrap();
    assert!(last.ends_with("check=false looks_wrong_ok=true"), "{last}");

    for other in [
        json!({ "checkKey": false }),
        json!({ "provider": "anthropic" }),
        json!({ "baseUrl": "https://models.example/v1" }),
        json!({ "noKey": true }),
        json!({ "id": "other", "typedId": "other" }),
    ] {
        let token = session.token_for(&mut socket, CHANGE, &change_body()).await;
        let whole = with(change_body(), change_with(&token));
        for body in [with(whole.clone(), other.clone()), whole] {
            let r = session.post(CHANGE, &body).await;
            assert_eq!(r.status, 403, "{other}: {}", r.body);
            assert_eq!(r.code(), "confirm-token-invalid", "{other}");
        }
    }
    assert_eq!(s.fake.commits().len(), 1);
}

/// AD-15 Change: the id typed exactly and a yes, beside the token, which is
/// used up either way.
#[tokio::test]
async fn a_change_needs_the_id_typed_exactly_and_a_yes() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    for wrong in [
        json!({ "typedId": null }),
        json!({ "typedId": "clou" }),
        json!({ "typedId": "Cloud" }),
        json!({ "yes": null }),
        json!({ "yes": false }),
    ] {
        let token = session.token_for(&mut socket, CHANGE, &change_body()).await;
        let whole = with(change_body(), change_with(&token));
        let r = session
            .post(CHANGE, &with(whole.clone(), wrong.clone()))
            .await;
        assert_eq!(r.status, 400, "{wrong}: {}", r.body);
        assert!(!r.body.contains(KEY));
        no_store(&r, "a wrong id or yes");
        let r = session.post(CHANGE, &whole).await;
        assert_eq!(r.status, 403, "{wrong}: used up: {}", r.body);
    }
    assert!(s.fake.commits().is_empty(), "{:?}", s.fake.commits());
}

// ------------------------------------------- move the old file (story 5.5b)

fn migrate_body() -> Value {
    json!({ "renames": [], "rollback": false })
}

fn renamed_body() -> Value {
    json!({ "renames": [{ "old": "spare", "new": "spare-old" }], "rollback": false })
}

fn migrate_with(token: &str, ids: &[&str]) -> Value {
    json!({ "confirmToken": token, "typedIds": ids, "yes": true })
}

/// Call 1 lists every entry and the ids to type; call 2 needs them all, in
/// that order, and a yes.
#[tokio::test]
async fn a_migrate_is_two_calls_with_every_id_typed_in_order() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;

    let first = session.post(MIGRATE, &renamed_body()).await;
    assert_eq!(first.status, 202, "{}", first.body);
    no_store(&first, "call 1");
    let v = first.json();
    assert_eq!(v["sentence"], MIGRATE_SENTENCE);
    assert_eq!(v["typed"], json!(["work", "spare-old"]));
    let rows = v["entries"].as_array().expect("a row for each entry");
    let outcomes: Vec<&str> = rows
        .iter()
        .map(|r| r["outcome"].as_str().unwrap())
        .collect();
    assert_eq!(outcomes, ["present", "carried-over", "unconfirmed"]);
    assert_eq!(
        rows[2],
        json!({
            "id": "spare",
            "newId": "spare-old",
            "destination": "Anthropic · api.anthropic.com",
            "outcome": "unconfirmed",
            "words": "Words for this entry.",
        })
    );
    assert!(rows[0]["newId"].is_null(), "{}", rows[0]);
    let frame = socket.token(Duration::from_secs(5)).await.expect("a token");
    let token = frame["token"].as_str().unwrap();
    assert!(!first.body.contains(token), "it goes on the socket only");
    assert!(s.fake.commits().is_empty(), "call 1 moves nothing");

    let body = with(renamed_body(), migrate_with(token, &["work", "spare-old"]));
    let r = session.post(MIGRATE, &body).await;
    assert_eq!(r.status, 200, "{}", r.body);
    no_store(&r, "call 2");
    assert_eq!(r.json()["words"], "The old file was moved.");
    assert_eq!(
        s.fake.commits(),
        ["migrate by owner/Owner [(\"spare\", \"spare-old\")] rollback=false bound=true"]
    );
    assert_eq!(session.post(MIGRATE, &body).await.status, 403, "one use");
    assert_eq!(s.fake.commits().len(), 1);
}

/// Any id missing, wrong, extra or out of order, or no yes: 400, the token is
/// used up and nothing reaches the desk.
#[tokio::test]
async fn a_migrate_needs_every_id_and_a_yes() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    for wrong in [
        json!({ "typedIds": null }),
        json!({ "typedIds": [] }),
        json!({ "typedIds": ["work"] }),
        json!({ "typedIds": ["spare", "work"] }),
        json!({ "typedIds": ["work", "Spare"] }),
        json!({ "typedIds": ["work", "spare", "cloud"] }),
        json!({ "typedIds": ["rollback"] }),
        json!({ "yes": null }),
        json!({ "yes": false }),
    ] {
        let token = session
            .token_for(&mut socket, MIGRATE, &migrate_body())
            .await;
        let whole = with(migrate_body(), migrate_with(&token, &["work", "spare"]));
        let r = session
            .post(MIGRATE, &with(whole.clone(), wrong.clone()))
            .await;
        assert_eq!(r.status, 400, "{wrong}: {}", r.body);
        no_store(&r, "wrong ids or yes");
        let r = session.post(MIGRATE, &whole).await;
        assert_eq!(r.status, 403, "{wrong}: used up: {}", r.body);
    }
    assert!(s.fake.commits().is_empty(), "{:?}", s.fake.commits());
}

/// Putting the old file back asks for the word `rollback`, and is not what a
/// migrate's token is for, nor the other way round.
#[tokio::test]
async fn a_rollback_is_typed_and_has_its_own_token() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let back = json!({ "renames": [], "rollback": true });

    let first = session.post(MIGRATE, &back).await;
    assert_eq!(first.status, 202, "{}", first.body);
    assert_eq!(first.json()["sentence"], ROLLBACK_SENTENCE);
    assert_eq!(first.json()["typed"], json!(["rollback"]));
    let frame = socket.token(Duration::from_secs(5)).await.expect("a token");
    let token = frame["token"].as_str().unwrap();
    let body = with(back.clone(), migrate_with(token, &["rollback"]));
    assert_eq!(session.post(MIGRATE, &body).await.status, 200);
    assert_eq!(
        s.fake.commits(),
        ["migrate by owner/Owner [] rollback=true bound=true"]
    );

    for (asked, sent, ids) in [
        (&migrate_body(), &back, &["rollback"][..]),
        (&back, &migrate_body(), &["work", "spare"]),
        (&migrate_body(), &renamed_body(), &["work", "spare-old"]),
    ] {
        let token = session.token_for(&mut socket, MIGRATE, asked).await;
        let body = with(sent.clone(), migrate_with(&token, ids));
        let r = session.post(MIGRATE, &body).await;
        assert_eq!(r.status, 403, "{asked}, {sent}: {}", r.body);
        assert_eq!(r.code(), "confirm-token-invalid");
    }
    assert_eq!(s.fake.commits().len(), 1);
}

// ------------------------------------------------ both (story 5.5b)

/// The two routes with a first body and what the person sends with a token.
fn both() -> [(&'static str, Value, Value); 2] {
    [
        (CHANGE, change_body(), change_with("made-up")),
        (
            MIGRATE,
            migrate_body(),
            migrate_with("made-up", &["work", "spare"]),
        ),
    ]
}

/// Bodies that are not the command, a key on call 1 and a field that names a
/// project: refused before the desk plans anything, nothing repeated.
#[tokio::test]
async fn a_change_or_migrate_that_cannot_be_read_is_refused_and_not_repeated() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let mut bodies: Vec<(&str, String)> = Vec::new();
    for (path, first, _) in both() {
        bodies.push((path, String::new()));
        bodies.push((path, "{}".into()));
        for more in [
            json!({ "apiKey": KEY }),
            json!({ "project": "/tmp/elsewhere" }),
            json!({ "projectId": "p-1" }),
            json!({ "path": "/tmp/elsewhere" }),
            json!({ "root": "/tmp/elsewhere" }),
            json!({ "yes": KEY }),
        ] {
            bodies.push((path, with(first.clone(), more).to_string()));
        }
    }
    bodies.push((
        CHANGE,
        with(change_body(), json!({ "key": KEY })).to_string(),
    ));
    bodies.push((
        CHANGE,
        with(change_body(), json!({ "key": [KEY] })).to_string(),
    ));
    bodies.push((
        MIGRATE,
        with(migrate_body(), json!({ "key": KEY })).to_string(),
    ));
    bodies.push((
        MIGRATE,
        json!({ "renames": [{ "old": "a", "new": "b", "key": KEY }], "rollback": false })
            .to_string(),
    ));
    bodies.push((MIGRATE, format!(r#"{{"renames":[["{KEY}","b"]]"#)));
    for (path, body) in &bodies {
        let r = send(s.port, "POST", path, &session.headers, body).await;
        assert_eq!(r.status, 400, "{path} {body}: {}", r.body);
        assert!(!r.body.contains(KEY) && !r.head.contains(KEY));
        assert!(!r.body.contains("elsewhere"), "{}", r.body);
        no_store(&r, "a refused body");
    }
    assert!(socket.token(Duration::from_millis(300)).await.is_none());
    assert!(s.fake.calls.lock().unwrap().is_empty());
}

/// No token, or one of another verb, another session, a changed state or
/// nobody: no commit.
#[tokio::test]
async fn a_change_and_a_migrate_take_only_their_own_token() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let other = s.session().await;
    let mut other_socket = other.connect().await;
    for (path, first, second) in both() {
        let mut tokens = vec!["made-up".to_string()];
        for (from, body) in [
            (ADD, add_body()),
            (REMOVE, remove_body()),
            (REPLACE, replace_body()),
            (CHANGE, change_body()),
            (MIGRATE, migrate_body()),
        ] {
            if from != path {
                tokens.push(session.token_for(&mut socket, from, &body).await);
            }
        }
        tokens.push(other.token_for(&mut other_socket, path, &first).await);
        let whole = with(first.clone(), second);
        for token in &tokens {
            let body = with(whole.clone(), json!({ "confirmToken": token }));
            let r = session.post(path, &body).await;
            assert_eq!(r.status, 403, "{path}: {}", r.body);
            assert_eq!(r.code(), "confirm-token-invalid", "{path}");
        }
        let token = session.token_for(&mut socket, path, &first).await;
        *s.fake.state.lock().unwrap() = format!("changed for {path}");
        let body = with(whole, json!({ "confirmToken": token }));
        let r = session.post(path, &body).await;
        assert_eq!(r.status, 403, "{path}: changed since: {}", r.body);
    }
    assert!(s.fake.commits().is_empty(), "{:?}", s.fake.commits());
}

/// The CLI token, a session with no socket, and a server with no desk.
#[tokio::test]
async fn a_change_and_a_migrate_are_refused_to_the_cli_and_without_a_socket() {
    let s = serve(true).await;
    for (path, first, second) in both() {
        for body in [first.clone(), with(first, second)] {
            let r = send(s.port, "POST", path, &s.cli(), &body.to_string()).await;
            assert_eq!(r.status, 403, "{path}: {}", r.body);
            assert_eq!(r.code(), "ui-class-only", "{path}");
            assert!(!r.body.contains(KEY));
            no_store(&r, path);
        }
    }
    assert!(s.fake.calls.lock().unwrap().is_empty());
    let session = s.session().await;
    for (path, first, _) in both() {
        let r = session.post(path, &first).await;
        assert_eq!(r.status, 409, "{path}: {}", r.body);
        assert_eq!(r.code(), "websocket-required", "{path}");
    }
    assert!(s.fake.commits().is_empty());
}

/// The desk's refusals keep their words and status, of a plan and of a
/// commit; a clash has its own code and carries its details.
#[tokio::test]
async fn a_refused_change_or_migrate_keeps_the_desks_words() {
    let s = serve(true).await;
    let session = s.session().await;
    let mut socket = session.connect().await;
    let (nothing, stale) = (AccountRefusalKind::NotFound, AccountRefusalKind::Changed);
    for (path, first, second) in both() {
        for (kind, status, code) in [
            (nothing, 404, "account-not-found"),
            (AccountRefusalKind::Invalid, 400, "account-invalid"),
            (AccountRefusalKind::Clash, 409, "account-clash"),
        ] {
            *s.fake.refuse_plan.lock().unwrap() = Some(kind);
            let r = session.post(path, &first).await;
            assert_eq!((r.status, r.code().as_str()), (status, code), "{path}");
            assert_eq!(r.json()["message"], "Words from the desk.");
            assert_eq!(r.json()["details"], json!({ "usedBy": ["scout"] }));
            no_store(&r, code);
        }
        *s.fake.refuse_plan.lock().unwrap() = None;
        for (kind, status, code) in [
            (stale, 409, "account-changed"),
            (AccountRefusalKind::Clash, 409, "account-clash"),
            (AccountRefusalKind::KeyRefused, 422, "key-refused"),
            (AccountRefusalKind::Failed, 500, "account-failed"),
        ] {
            let token = session.token_for(&mut socket, path, &first).await;
            *s.fake.refuse_commit.lock().unwrap() = Some(kind);
            let more = with(second.clone(), json!({ "confirmToken": token }));
            let r = session.post(path, &with(first.clone(), more)).await;
            *s.fake.refuse_commit.lock().unwrap() = None;
            assert_eq!((r.status, r.code().as_str()), (status, code), "{path}");
            assert_eq!(r.json()["message"], "Words from the desk.");
            assert!(!r.body.contains(KEY));
            no_store(&r, code);
        }
    }
}

// ------------------------------------------------------- who may ask, reads

/// CLI_TOKEN: the CLI token is refused on both writes, with or without a
/// token in the body, and nothing reaches the desk.
#[tokio::test]
async fn the_cli_token_adds_and_removes_nothing() {
    let s = serve(true).await;
    for (path, body) in [
        (ADD, add_body()),
        (
            ADD,
            with(add_body(), json!({ "confirmToken": "t", "key": KEY })),
        ),
        (REMOVE, remove_body()),
        (
            REMOVE,
            with(
                remove_body(),
                json!({ "confirmToken": "t", "typedId": "cloud", "yes": true }),
            ),
        ),
    ] {
        let r = send(s.port, "POST", path, &s.cli(), &body.to_string()).await;
        assert_eq!(r.status, 403, "{path}: {}", r.body);
        assert_eq!(r.code(), "ui-class-only", "{path}");
        assert!(!r.body.contains(KEY));
        no_store(&r, path);
    }
    assert!(s.fake.calls.lock().unwrap().is_empty());
}

/// The read answers the page its cards; whatever its class, the CLI token
/// never gets the masked key.
#[tokio::test]
async fn the_cards_are_read_and_the_cli_never_gets_the_masked_key() {
    let s = serve(true).await;
    let session = s.session().await;
    let r = send(s.port, "GET", LIST, &session.headers, "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    no_store(&r, "the read");
    let v = r.json();
    let card = &v["cards"][0];
    assert_eq!(card["id"], "cloud");
    assert_eq!(card["host"], "api.anthropic.com");
    assert_eq!(card["onThisMac"], false);
    assert_eq!(card["key"], MASKED);
    assert!(card["name"].as_str().unwrap().starts_with("Cloud "));
    assert!(!r.body.contains(KEY), "all else is redacted: {}", r.body);
    assert_eq!(card["usedBy"][0]["place"], "Scout");
    // Story 5.5b: whether the card offers Change…, the address it holds, and
    // the open project's old file.
    assert_eq!(card["canChange"], true, "{card}");
    assert!(card.get("baseUrl").is_some_and(Value::is_null), "{card}");
    assert_eq!(
        v["migrate"],
        json!({ "words": "This project still has its old Accounts file.", "rollback": false })
    );

    let r = send(s.port, "GET", LIST, &s.cli(), "").await;
    assert!([200, 403].contains(&r.status), "{}", r.body);
    assert!(!r.body.contains(MASKED), "{}", r.body);
    no_store(&r, "the CLI's read");

    let r = send(s.port, "GET", LIST, &Vec::new(), "").await;
    assert!([401, 403].contains(&r.status), "{}", r.body);
    no_store(&r, "an unknown caller's read");
}

/// Story 5.24: the card of one Account once its server was asked. The desk
/// is asked once for the id in the path, also when the id is a word that is
/// a path of its own beside it.
#[tokio::test]
async fn one_cards_health_is_asked_of_the_desk_by_its_id() {
    let s = serve(true).await;
    let session = s.session().await;
    for id in ["bench", "add", "remove", "change", "local-ollama"] {
        let r = send(s.port, "GET", &health(id), &session.headers, "").await;
        assert_eq!(r.status, 200, "{id}: {}", r.body);
        no_store(&r, id);
        let card = r.json();
        assert_eq!(card["id"], id);
        assert_eq!(card["state"], "not-running");
        assert_eq!(card["words"], "Start it, then Check again.");
        assert_eq!(card["action"], "Check again");
        assert_eq!(card["builtIn"], false, "{card}");
        assert!(card["name"].as_str().unwrap().starts_with("Bench "));
        assert!(!r.body.contains(KEY), "all is redacted: {}", r.body);
        let calls = std::mem::take(&mut *s.fake.calls.lock().unwrap());
        assert_eq!(calls, [format!("health {id}")]);
    }
}

/// KEYED and GONE: the desk's words under the refusal's own status.
#[tokio::test]
async fn a_refused_health_keeps_the_desks_words() {
    let s = serve(true).await;
    let session = s.session().await;
    for (kind, status, code) in [
        (AccountRefusalKind::NotFound, 404, "account-not-found"),
        (AccountRefusalKind::Invalid, 400, "account-invalid"),
        (AccountRefusalKind::Failed, 500, "account-failed"),
    ] {
        *s.fake.refuse_plan.lock().unwrap() = Some(kind);
        let r = send(s.port, "GET", &health("bench"), &session.headers, "").await;
        assert_eq!(r.status, status, "{code}: {}", r.body);
        assert_eq!(r.code(), code);
        assert_eq!(r.json()["message"], "Words from the desk.");
        no_store(&r, code);
    }
}

/// GUARD: the CLI token and a caller with no session are refused, and the
/// desk, which would send a request, is not reached.
#[tokio::test]
async fn a_cards_health_is_for_the_window_only() {
    let s = serve(true).await;
    let r = send(s.port, "GET", &health("bench"), &s.cli(), "").await;
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(r.code(), "ui-class-only");
    no_store(&r, "the CLI's");
    let r = send(s.port, "GET", &health("bench"), &Vec::new(), "").await;
    assert!([401, 403].contains(&r.status), "{}: {}", r.status, r.body);
    no_store(&r, "an unknown caller's");
    assert!(s.fake.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn without_a_desk_every_route_says_so_in_words() {
    let s = serve(false).await;
    let session = s.session().await;
    for (method, path, body) in [
        ("GET", LIST, String::new()),
        ("GET", "/api/v1/accounts/bench/health", String::new()),
        ("POST", ADD, add_body().to_string()),
        ("POST", REMOVE, remove_body().to_string()),
        ("POST", CHANGE, change_body().to_string()),
        ("POST", MIGRATE, migrate_body().to_string()),
    ] {
        let r = send(s.port, method, path, &session.headers, &body).await;
        assert_eq!(r.status, 503, "{path}: {}", r.body);
        assert_eq!(r.code(), "no-accounts-desk");
        no_store(&r, path);
    }
}

/// A reload at `/models` gets the app's page, as `/settings/history` does.
#[tokio::test]
async fn models_and_costs_is_served_as_the_app_page() {
    let s = serve(false).await;
    let r = send(s.port, "GET", "/models", &Vec::new(), "").await;
    assert!(r.status == 200 || r.status == 503, "{}", r.status);
}
