//! Story 5.16 (AD-13, AD-15, AD-32): a server with no open project yet.
//! After the guard's own checks every route answers 409 `project_not_open`,
//! except the pages, the two sign-in exchanges, the event stream, `open`,
//! `status` and the wizard's read and create. The create goes through the
//! one port, `ProjectOpener`, as a person's, and the project it opens is
//! installed in the running server: the session stays signed in.
//!
//! The API pinned here (tester, 2026-12-26):
//!
//! ```text
//! trait ProjectOpener: Send + Sync {
//!     fn status(&self) -> ProjectStatusDto;
//!     fn wizard(&self) -> Result<WizardDto, CreateRefusal>;
//!     fn create(&self, state: &AppState, by: Actor, body: CreateCompanyBody)
//!         -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>>;
//!     fn complete(&self, by: Actor, step: u8) -> Result<ProjectStatusDto, CreateRefusal>;
//! }
//! CreateRefusal { kind: CreateRefusalKind, words: String }
//!     CompanyExists -> 409 company-exists,  OpenElsewhere -> 409 open-elsewhere,
//!     Invalid -> 422 invalid,               Failed -> 500, all with the words
//! AppStateBuilder::project_opener(Arc<dyn ProjectOpener>), ::pre_open(bool)
//! AppState::open_project(&self, AppStateBuilder)    // publishes project.updated
//! GET /api/v1/status, GET /api/v1/wizard,
//! POST /api/v1/wizard/company, POST /api/v1/wizard/complete   // 200 with the status
//! ```
//!
//! Written before any of it exists.
//!
//! Story 5.19 adds the decisions of a folder that stays closed:
//!
//! ```text
//! ProjectStatusDto.decision: Option<ProjectDecisionDto { kind, mac, since,
//!     folder, recordedId, foundId, actions, shown }>
//! ProjectOpener::check(&self, &AppState) -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>>
//! ProjectOpener::decide(&self, &AppState, by: Actor, ProjectActionDto, shown: String) -> the same
//! ProjectOpener::ignore(&self) -> Result<ProjectIgnoreDto { offer }, CreateRefusal>
//! ProjectOpener::add_ignore(&self, by: Actor) -> the same
//! CreateRefusalKind::DecisionChanged -> 409 decision-changed
//! POST /api/v1/project/check, POST /api/v1/project/decide (two calls, with a confirm token),
//! GET and POST /api/v1/project/ignore (an open project's)      // all UI class
//! ```
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_api::{
    CreateCompanyBody, OrgDto, ProjectActionDto, ProjectIgnoreDto, ProjectStatusDto, WizardDto,
};
use am_domain::{Actor, BoxFuture};
use am_server::{
    AppState, AppStateBuilder, BrowserLauncher, CreateRefusal, CreateRefusalKind, OrgSource,
    ProjectOpener, RouteClass, RouteSpec, bind, route_table, router, serve_router,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const NOT_OPEN: &str = "project_not_open";
const COMPANY: &str = r#"{"name":"Example","timezone":"Europe/Berlin","currency":"EUR"}"#;

/// What still answers with no open project, by method and path; every page
/// and exchange does too.
const OPEN_ROUTES: [(&str, &str); 7] = [
    ("POST", "/api/v1/project/check"),
    ("POST", "/api/v1/project/decide"),
    ("GET", "/api/v1/events"),
    ("POST", "/api/v1/open"),
    ("GET", "/api/v1/status"),
    ("GET", "/api/v1/wizard"),
    ("POST", "/api/v1/wizard/company"),
];

// ----------------------------------------------------------- fakes

fn not_open() -> Value {
    json!({ "project": "not-open", "folder": "/example/folder", "refusal": null, "step": 1, "decision": null })
}

fn opened(step: u8) -> Value {
    json!({ "project": "open", "folder": "/example/folder", "refusal": null, "step": step, "decision": null })
}

/// A folder another Mac has open, as the page is told.
fn held() -> Value {
    json!({
        "project": "not-open",
        "folder": "/example/folder",
        "refusal": "Studio Mac has it open.",
        "step": null,
        "decision": {
            "kind": "another-mac",
            "mac": "Studio Mac",
            "since": "2026-11-21T14:02:00.000Z",
            "folder": null,
            "recordedId": null,
            "foundId": null,
            "actions": ["open-here"],
            "waiting": null,
            "shown": "seen-1",
        },
    })
}

fn status(v: Value) -> ProjectStatusDto {
    serde_json::from_value(v).expect("a status")
}

fn wizard() -> Value {
    json!({
        "step": 1,
        "companyFile": "/example/folder/company.yaml",
        "timezone": "Europe/Berlin",
        "currency": "EUR",
        "currencies": ["EUR", "USD"],
        "builtIn": [{ "name": "Example tool", "provider": "Example provider", "state": "ready" }],
    })
}

struct Org;

impl OrgSource for Org {
    fn org(&self) -> Result<OrgDto, String> {
        Ok(OrgDto {
            company: "Example".to_string(),
            teams: Vec::new(),
            seats: Vec::new(),
            hats: Vec::new(),
            goals: Vec::new(),
            guidance: Vec::new(),
            company_sha256: String::new(),
        })
    }
}

#[derive(Default)]
struct Opener {
    asked: Mutex<Vec<(Actor, String)>>,
    refuse: Mutex<Option<CreateRefusalKind>>,
    now: Mutex<Option<Value>>,
}

impl Opener {
    fn refusal(&self) -> Option<CreateRefusal> {
        let kind = self.refuse.lock().unwrap().take()?;
        Some(CreateRefusal {
            kind,
            words: "These are the words for the owner.".into(),
        })
    }

    fn asked(&self) -> Vec<(Actor, String)> {
        self.asked.lock().unwrap().clone()
    }
}

impl ProjectOpener for Opener {
    fn status(&self) -> ProjectStatusDto {
        status(self.now.lock().unwrap().clone().unwrap_or_else(not_open))
    }

    fn wizard(&self) -> Result<WizardDto, CreateRefusal> {
        Ok(serde_json::from_value(wizard()).expect("a wizard"))
    }

    fn create(
        &self,
        state: &AppState,
        by: Actor,
        body: CreateCompanyBody,
    ) -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>> {
        let asked = format!("{} {} {}", body.name, body.timezone, body.currency);
        self.asked.lock().unwrap().push((by, asked));
        if let Some(r) = self.refusal() {
            return Box::pin(async move { Err(r) });
        }
        state.open_project(AppState::builder(state.port()).org_source(Arc::new(Org)));
        *self.now.lock().unwrap() = Some(opened(2));
        Box::pin(async move { Ok(status(opened(2))) })
    }

    fn complete(&self, by: Actor, step: u8) -> Result<ProjectStatusDto, CreateRefusal> {
        self.asked
            .lock()
            .unwrap()
            .push((by, format!("complete {step}")));
        if let Some(r) = self.refusal() {
            return Err(r);
        }
        Ok(status(opened(step + 1)))
    }

    fn check(&self, _: &AppState) -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>> {
        let answer = self.refusal().map_or_else(|| Ok(self.status()), Err);
        Box::pin(async move { answer })
    }

    fn decide(
        &self,
        state: &AppState,
        by: Actor,
        action: ProjectActionDto,
        shown: String,
    ) -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>> {
        let asked = format!("decide {action:?} {shown}");
        self.asked.lock().unwrap().push((by, asked));
        if let Some(r) = self.refusal() {
            return Box::pin(async move { Err(r) });
        }
        state.open_project(AppState::builder(state.port()).org_source(Arc::new(Org)));
        *self.now.lock().unwrap() = Some(opened(2));
        Box::pin(async move { Ok(status(opened(2))) })
    }

    fn ignore(&self) -> Result<ProjectIgnoreDto, CreateRefusal> {
        Ok(ProjectIgnoreDto { offer: true })
    }

    fn add_ignore(&self, by: Actor) -> Result<ProjectIgnoreDto, CreateRefusal> {
        self.asked.lock().unwrap().push((by, "add ignore".into()));
        match self.refusal() {
            Some(r) => Err(r),
            None => Ok(ProjectIgnoreDto { offer: false }),
        }
    }
}

#[derive(Default)]
struct Browser(Mutex<Vec<String>>);

impl BrowserLauncher for Browser {
    fn launch(&self, url: &str) -> Result<(), String> {
        self.0.lock().unwrap().push(url.to_string());
        Ok(())
    }
}

// ----------------------------------------------------------- the server

struct Resp {
    status: u16,
    head: String,
    body: String,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|e| panic!("not JSON ({e}):\n{}\n\n{}", self.head, self.body))
    }

    fn code(&self) -> String {
        self.json()["code"].as_str().unwrap_or_default().to_string()
    }
}

type Headers = Vec<(&'static str, String)>;

async fn send(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&'static str, String)],
    body: &str,
) -> Resp {
    let mut s =
        format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{port}\r\n");
    for (k, v) in headers {
        s.push_str(&format!("{k}: {v}\r\n"));
    }
    s.push_str(&format!(
        "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ));
    let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    c.write_all(s.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut buf)).await;
    let text = String::from_utf8_lossy(&buf).to_string();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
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

struct Served {
    port: u16,
    state: AppState,
    opener: Arc<Opener>,
    browser: Arc<Browser>,
    session: Headers,
    token: Headers,
}

impl Served {
    async fn get(&self, path: &str) -> Resp {
        send(self.port, "GET", path, &self.session, "").await
    }

    async fn post(&self, path: &str, body: &str) -> Resp {
        send(self.port, "POST", path, &self.session, body).await
    }
}

async fn serve(builder: impl FnOnce(AppStateBuilder) -> AppStateBuilder) -> (u16, AppState) {
    let (listener, port) = bind(0).await.unwrap();
    let state = builder(AppState::builder(port)).build();
    let app = router(state.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, app, std::future::pending()).await;
    });
    (port, state)
}

async fn sign_in(port: u16, state: &AppState) -> Headers {
    let origin = format!("http://127.0.0.1:{port}");
    let code = state.issue_launch_code();
    let r = send(
        port,
        "POST",
        "/api/v1/session",
        &[("Origin", origin.clone())],
        &format!(r#"{{"code":"{code}"}}"#),
    )
    .await;
    assert_eq!(r.status, 200, "{}\n{}", r.head, r.body);
    let cookie = r
        .head
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.split(';').next().unwrap().trim().to_string())
        .expect("a cookie");
    let csrf = r.json()["csrf"].as_str().unwrap().to_string();
    vec![("Cookie", cookie), ("X-AM-CSRF", csrf), ("Origin", origin)]
}

/// A server with no open project, signed in.
async fn pre_open() -> Served {
    let opener = Arc::new(Opener::default());
    let browser = Arc::new(Browser::default());
    let (o, b) = (opener.clone(), browser.clone());
    let (port, state) =
        serve(move |s| s.project_opener(o).browser_launcher(b).pre_open(true)).await;
    let session = sign_in(port, &state).await;
    let token = vec![("X-AM-CLI-Token", state.cli_token().expose().to_string())];
    Served {
        port,
        state,
        opener,
        browser,
        session,
        token,
    }
}

fn concrete(path: &str) -> String {
    path.replace("{kind}", "document")
        .replace("{id}", "0190f5a8-0000-7000-8000-000000000000")
        .replace("{file}", "index-0000.js")
}

/// The routes of the table that wait for an open project.
fn waiting() -> Vec<RouteSpec> {
    let all: Vec<RouteSpec> = route_table()
        .into_iter()
        .filter(|s| matches!(s.class, RouteClass::UiClass | RouteClass::CliClass))
        .filter(|s| !OPEN_ROUTES.contains(&(s.method.as_str(), s.path.as_str())))
        .collect();
    assert!(all.len() > 30, "the table was read: {}", all.len());
    all
}

fn is_owner(a: &Actor) -> bool {
    matches!(a, Actor::Human { person, .. } if person == "owner")
}

// ----------------------------------------------------------- the 409 table

/// EMPTY_FOLDER: every project route of the table, from the page and, where
/// it may ask, from the CLI.
#[tokio::test]
async fn every_project_route_answers_project_not_open() {
    let s = pre_open().await;
    for route in waiting() {
        let path = concrete(&route.path);
        let r = send(s.port, &route.method, &path, &s.session, "{}").await;
        assert_eq!(r.status, 409, "{} {path}\n{}", route.method, r.body);
        assert_eq!(r.code(), NOT_OPEN, "{} {path}", route.method);
        assert!(r.json()["message"].as_str().is_some_and(|m| !m.is_empty()));
        if route.class == RouteClass::CliClass {
            let r = send(s.port, &route.method, &path, &s.token, "{}").await;
            assert_eq!(r.status, 409, "CLI {} {path}\n{}", route.method, r.body);
            assert_eq!(r.code(), NOT_OPEN);
        }
    }
    assert!(s.opener.asked().is_empty(), "no route reached the port");
}

/// The guard's own checks come first: whoever is not signed in learns
/// nothing about the project.
#[tokio::test]
async fn the_guard_still_answers_first() {
    let s = pre_open().await;
    let origin = [s.session[2].clone()];
    let cookie_only = [s.session[0].clone(), s.session[2].clone()];
    for route in waiting() {
        let path = concrete(&route.path);
        let r = send(s.port, &route.method, &path, &origin, "{}").await;
        assert_eq!(r.status, 401, "{} {path}\n{}", route.method, r.body);
        assert_eq!(r.code(), "session-required");
        let r = send(s.port, &route.method, &path, &cookie_only, "{}").await;
        assert_eq!(r.status, 403, "{} {path}\n{}", route.method, r.body);
        assert_eq!(r.code(), "csrf-required");
    }
    let foreign = [("Origin", "http://example.test".to_string())];
    let r = send(s.port, "GET", "/api/v1/org", &foreign, "").await;
    assert_eq!((r.status, r.code().as_str()), (403, "origin-not-allowed"));
    let r = s.get("/api/v1/no-such-route").await;
    assert_eq!((r.status, r.code().as_str()), (404, "not-found"));
    let r = s.get("/api/v1/wizard/company").await;
    assert_eq!((r.status, r.code().as_str()), (405, "method-not-allowed"));
}

#[tokio::test]
async fn pages_and_sign_in_answer_with_no_open_project() {
    let s = pre_open().await;
    for route in route_table() {
        if route.class == RouteClass::Page {
            let r = s.get(&concrete(&route.path)).await;
            assert_ne!(r.status, 409, "{}\n{}", route.path, r.body);
        }
    }
    // `pre_open` signed in by a launch code; a pairing code works as well.
    let Ok(code) = s.state.issue_pairing_code() else {
        panic!("a pairing code");
    };
    let origin = [s.session[2].clone()];
    let body = json!({ "code": code.expose() }).to_string();
    let r = send(s.port, "POST", "/api/v1/pair", &origin, &body).await;
    assert_eq!(r.status, 200, "{}", r.body);
}

#[tokio::test]
async fn the_event_stream_opens_with_no_open_project() {
    let s = pre_open().await;
    let mut c = TcpStream::connect(("127.0.0.1", s.port)).await.unwrap();
    let request = format!(
        "GET /api/v1/events HTTP/1.1\r\nConnection: Upgrade\r\nHost: 127.0.0.1:{}\r\nOrigin: {}\r\nCookie: {}\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: am.csrf.{}\r\n\r\n",
        s.port, s.session[2].1, s.session[0].1, s.session[1].1,
    );
    c.write_all(request.as_bytes()).await.unwrap();
    let mut first = [0u8; 12];
    tokio::time::timeout(Duration::from_secs(5), c.read_exact(&mut first))
        .await
        .expect("an answer")
        .unwrap();
    assert_eq!(&first, b"HTTP/1.1 101");
}

/// AD-32: `--no-browser` waits for `agentic open`, so it works before the
/// project is made; it stays the CLI token's alone and one per 10 s.
#[tokio::test]
async fn the_cli_opens_the_browser_with_no_open_project() {
    let s = pre_open().await;
    let r = s.post("/api/v1/open", "{}").await;
    assert_eq!((r.status, r.code().as_str()), (403, "cli-token-required"));
    let r = send(s.port, "POST", "/api/v1/open", &s.token, "{}").await;
    assert_eq!(r.status, 200, "{}", r.body);
    let urls = s.browser.0.lock().unwrap().clone();
    assert_eq!(urls.len(), 1);
    let at = format!("http://127.0.0.1:{}/#code=", s.port);
    let code = urls[0].strip_prefix(&at).expect("a sign-in link");
    assert!(!r.body.contains(code), "the code is not in the answer");
    let r = send(s.port, "POST", "/api/v1/open", &s.token, "{}").await;
    assert_eq!((r.status, r.code().as_str()), (429, "open-too-soon"));
    assert_eq!(s.browser.0.lock().unwrap().len(), 1);
}

// ----------------------------------------------------------- status and wizard

#[tokio::test]
async fn status_is_read_by_the_page_and_the_cli_and_the_wizard_by_the_page_alone() {
    let s = pre_open().await;
    for by in [&s.session, &s.token] {
        let r = send(s.port, "GET", "/api/v1/status", by, "").await;
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.json(), not_open());
    }
    let r = s.get("/api/v1/wizard").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), wizard());
    for (method, path) in [
        ("GET", "/api/v1/wizard"),
        ("POST", "/api/v1/wizard/company"),
        ("POST", "/api/v1/wizard/complete"),
    ] {
        let r = send(s.port, method, path, &s.token, COMPANY).await;
        assert_eq!((r.status, r.code().as_str()), (403, "ui-class-only"));
    }
    assert!(s.opener.asked().is_empty());
}

#[tokio::test]
async fn a_server_with_no_opener_says_there_is_no_project() {
    let (port, state) = serve(|b| b).await;
    let session = sign_in(port, &state).await;
    let r = send(port, "GET", "/api/v1/status", &session, "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["project"], "none");
    // It is not the pre-open state: the routes answer as they did.
    let r = send(port, "GET", "/api/v1/health", &session, "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    let r = send(port, "POST", "/api/v1/wizard/company", &session, COMPANY).await;
    assert!(r.status >= 400, "{}", r.body);
    assert!(!r.code().is_empty());
}

/// CREATE, the server's half: a person's create, one event, and the same
/// session answers the project's routes.
#[tokio::test]
async fn a_create_opens_the_project_in_the_running_server() {
    let s = pre_open().await;
    let before = s.state.events().last_seq();
    let r = s.post("/api/v1/wizard/company", COMPANY).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), opened(2));
    let asked = s.opener.asked();
    assert_eq!(asked.len(), 1);
    assert!(is_owner(&asked[0].0), "{:?}", asked[0].0);
    assert_eq!(asked[0].1, "Example Europe/Berlin EUR");
    assert_eq!(s.state.events().last_seq(), before + 1, "project.updated");

    let r = s.get("/api/v1/org").await;
    assert_eq!(r.status, 200, "the same session: {}", r.body);
    assert_eq!(r.json()["company"], "Example");
    assert_eq!(s.get("/api/v1/health").await.status, 200);
    assert_eq!(s.get("/api/v1/status").await.json(), opened(2));

    let r = s.post("/api/v1/wizard/complete", r#"{"step":2}"#).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let asked = s.opener.asked();
    assert_eq!(asked[1].1, "complete 2");
    assert!(is_owner(&asked[1].0), "{:?}", asked[1].0);
}

/// APPEARED, OTHER_MAC, BAD_INPUT and FAULT as the page hears them; each
/// leaves the server waiting, and the next try works.
#[tokio::test]
async fn a_refused_create_keeps_its_words_and_the_project_stays_closed() {
    let s = pre_open().await;
    let before = s.state.events().last_seq();
    for (kind, status, code) in [
        (
            CreateRefusalKind::CompanyExists,
            409,
            Some("company-exists"),
        ),
        (
            CreateRefusalKind::OpenElsewhere,
            409,
            Some("open-elsewhere"),
        ),
        (CreateRefusalKind::Invalid, 422, Some("invalid")),
        (CreateRefusalKind::Failed, 500, None),
    ] {
        *s.opener.refuse.lock().unwrap() = Some(kind);
        let r = s.post("/api/v1/wizard/company", COMPANY).await;
        assert_eq!(r.status, status, "{}", r.body);
        if let Some(code) = code {
            assert_eq!(r.code(), code);
        }
        assert_eq!(r.json()["message"], "These are the words for the owner.");
        let r = s.get("/api/v1/org").await;
        assert_eq!((r.status, r.code().as_str()), (409, NOT_OPEN));
    }
    assert_eq!(s.state.events().last_seq(), before);
    let r = s.post("/api/v1/wizard/company", COMPANY).await;
    assert_eq!(r.status, 200, "{}", r.body);
}

// ------------------------------------------------- decisions (story 5.19)

const DECIDE: &str = "/api/v1/project/decide";

fn open_here(shown: &str, token: Option<&str>) -> String {
    let mut body = json!({ "action": "open-here", "shown": shown });
    if let Some(token) = token {
        body["confirmToken"] = json!(token);
    }
    body.to_string()
}

/// The session's event stream; the server's frames are not masked.
struct Socket {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl Socket {
    async fn open(s: &Served) -> Socket {
        let mut stream = TcpStream::connect(("127.0.0.1", s.port)).await.unwrap();
        let request = format!(
            "GET /api/v1/events HTTP/1.1\r\nConnection: Upgrade\r\nHost: 127.0.0.1:{}\r\nOrigin: {}\r\nCookie: {}\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: am.csrf.{}\r\n\r\n",
            s.port, s.session[2].1, s.session[0].1, s.session[1].1,
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut socket = Socket {
            stream,
            buf: Vec::new(),
        };
        loop {
            if let Some(i) = socket.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                socket.buf.drain(..i + 4);
                return socket;
            }
            socket.fill(socket.buf.len() + 1).await;
        }
    }

    async fn fill(&mut self, n: usize) {
        let mut tmp = [0u8; 4096];
        while self.buf.len() < n {
            let read = tokio::time::timeout(Duration::from_secs(5), self.stream.read(&mut tmp));
            let got = read.await.expect("a frame in time").unwrap();
            assert!(got > 0, "the stream closed");
            self.buf.extend_from_slice(&tmp[..got]);
        }
    }

    /// The next `confirm.token` frame's token.
    async fn token(&mut self) -> String {
        loop {
            self.fill(2).await;
            let (len, off) = match self.buf[1] & 0x7f {
                126 => {
                    self.fill(4).await;
                    (u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize, 4)
                }
                127 => panic!("no frame here is over 64 KiB"),
                n => (n as usize, 2),
            };
            self.fill(off + len).await;
            let payload: Vec<u8> = self.buf.drain(..off + len).skip(off).collect();
            let frame: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
            if frame["kind"] == "confirm.token" {
                return frame["data"]["token"].as_str().unwrap().to_string();
            }
        }
    }
}

/// A server whose folder another Mac has open, signed in.
async fn held_folder() -> Served {
    let s = pre_open().await;
    *s.opener.now.lock().unwrap() = Some(held());
    s
}

#[tokio::test]
async fn a_decision_is_two_calls_and_opens_the_project_in_the_running_server() {
    let s = held_folder().await;
    assert_eq!(s.get("/api/v1/status").await.json(), held());
    // With no live connection there is nowhere to send the token.
    let r = s.post(DECIDE, &open_here("seen-1", None)).await;
    assert_eq!(r.code(), "websocket-required", "{}", r.body);
    let mut socket = Socket::open(&s).await;
    let r = s.post(DECIDE, &open_here("seen-1", None)).await;
    assert_eq!(r.status, 202, "{}", r.body);
    assert!(s.opener.asked().is_empty(), "call 1 decides nothing");
    let token = socket.token().await;
    assert!(!r.body.contains(&token), "the token is not in the answer");
    let r = s.post(DECIDE, &open_here("seen-1", Some(&token))).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), opened(2));
    let asked = s.opener.asked();
    assert_eq!(asked.len(), 1);
    assert!(is_owner(&asked[0].0), "{:?}", asked[0].0);
    assert_eq!(asked[0].1, "decide OpenHere seen-1");
    assert_eq!(s.get("/api/v1/org").await.status, 200, "the same session");
}

/// A token is for one use, one action and one reason as it was shown.
#[tokio::test]
async fn a_token_for_something_else_decides_nothing() {
    let s = held_folder().await;
    let mut two = held();
    two["decision"]["actions"] = json!(["open-here", "confirm-move"]);
    *s.opener.now.lock().unwrap() = Some(two.clone());
    let mut socket = Socket::open(&s).await;
    for (action, shown) in [("confirm-move", "seen-1"), ("open-here", "seen-2")] {
        two["decision"]["shown"] = json!("seen-1");
        *s.opener.now.lock().unwrap() = Some(two.clone());
        let r = s.post(DECIDE, &open_here("seen-1", None)).await;
        assert_eq!(r.status, 202, "{}", r.body);
        let token = socket.token().await;
        two["decision"]["shown"] = json!(shown);
        *s.opener.now.lock().unwrap() = Some(two.clone());
        let body = json!({ "action": action, "shown": shown, "confirmToken": token }).to_string();
        let r = s.post(DECIDE, &body).await;
        assert_eq!(
            (r.status, r.code().as_str()),
            (403, "confirm-token-invalid")
        );
        // It is used up now.
        two["decision"]["shown"] = json!("seen-1");
        *s.opener.now.lock().unwrap() = Some(two.clone());
        let r = s.post(DECIDE, &open_here("seen-1", Some(&token))).await;
        assert_eq!(
            (r.status, r.code().as_str()),
            (403, "confirm-token-invalid")
        );
    }
    assert!(s.opener.asked().is_empty());
}

#[tokio::test]
async fn a_decision_on_what_is_no_longer_shown_or_not_offered_is_refused() {
    let s = held_folder().await;
    let mut socket = Socket::open(&s).await;
    for body in [
        open_here("seen-0", None),
        json!({ "action": "treat-as-new", "shown": "seen-1" }).to_string(),
    ] {
        let r = s.post(DECIDE, &body).await;
        assert_eq!((r.status, r.code().as_str()), (409, "decision-changed"));
    }
    // am-app reads it again under its lock, and may refuse then.
    let r = s.post(DECIDE, &open_here("seen-1", None)).await;
    assert_eq!(r.status, 202, "{}", r.body);
    let token = socket.token().await;
    *s.opener.refuse.lock().unwrap() = Some(CreateRefusalKind::DecisionChanged);
    let r = s.post(DECIDE, &open_here("seen-1", Some(&token))).await;
    assert_eq!((r.status, r.code().as_str()), (409, "decision-changed"));
    assert_eq!(r.json()["message"], "These are the words for the owner.");
    // A body that is not a decision reaches nobody, nor does one when
    // nothing waits.
    let n = s.opener.asked().len();
    for body in ["", "{}", r#"{"action":"delete","shown":"seen-1"}"#] {
        assert_eq!(s.post(DECIDE, body).await.status, 400, "{body}");
    }
    *s.opener.now.lock().unwrap() = Some(not_open());
    let r = s.post(DECIDE, &open_here("seen-1", None)).await;
    assert_eq!((r.status, r.code().as_str()), (409, "decision-changed"));
    assert_eq!(s.opener.asked().len(), n);
}

/// AD-15: the command-line token reaches no decision, open or not.
#[tokio::test]
async fn the_cli_token_decides_nothing() {
    let s = held_folder().await;
    for (method, path) in [
        ("POST", DECIDE),
        ("POST", "/api/v1/project/check"),
        ("GET", "/api/v1/project/ignore"),
        ("POST", "/api/v1/project/ignore"),
    ] {
        let r = send(s.port, method, path, &s.token, &open_here("seen-1", None)).await;
        assert_eq!((r.status, r.code().as_str()), (403, "ui-class-only"));
    }
    assert!(s.opener.asked().is_empty());
    assert_eq!(s.get("/api/v1/status").await.json(), held());
}

#[tokio::test]
async fn check_again_answers_the_status_and_the_ignore_line_is_an_open_projects() {
    let s = held_folder().await;
    let r = s.post("/api/v1/project/check", "{}").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), held());
    let r = s.get("/api/v1/project/ignore").await;
    assert_eq!((r.status, r.code().as_str()), (409, NOT_OPEN));
    let r = s.post("/api/v1/project/ignore", "{}").await;
    assert_eq!((r.status, r.code().as_str()), (409, NOT_OPEN));

    let s = pre_open().await;
    let r = s.post("/api/v1/wizard/company", COMPANY).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let r = s.get("/api/v1/project/ignore").await;
    assert_eq!((r.status, r.json()), (200, json!({ "offer": true })));
    let r = s.post("/api/v1/project/ignore", "{}").await;
    assert_eq!((r.status, r.json()), (200, json!({ "offer": false })));
    let asked = s.opener.asked();
    assert_eq!(asked[1].1, "add ignore");
    assert!(is_owner(&asked[1].0));
}

#[tokio::test]
async fn a_body_that_is_not_the_three_fields_reaches_nobody() {
    let s = pre_open().await;
    for body in [
        "",
        "{}",
        "[]",
        r#"{"name":"Example"}"#,
        r#"{"name":"Example","timezone":"UTC","currency":"EUR","default_model":"x"}"#,
    ] {
        let r = s.post("/api/v1/wizard/company", body).await;
        assert!([400, 422].contains(&r.status), "{body}: {}", r.status);
        assert!(!r.code().is_empty());
    }
    assert!(s.opener.asked().is_empty());
}
