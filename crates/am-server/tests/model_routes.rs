//! Story 5.4 (R4; AD-15, AD-31): the seat sheet's model routes, over a fake
//! desk that records what reached it.
//!
//! ```text
//! GET  /api/v1/seats/{id}/models      200 | 404 seat-not-found
//! POST /api/v1/seats/{id}/model       200 | 202, then 200 with the token
//! POST /api/v1/seats/{id}/test-model  200 | 409 test-refused, cost-changed,
//!                                     test-running
//! ```
//!
//! All three are UI class. A pick that widens takes a second call with a
//! single-use token, sent on the session's own socket and bound to the
//! seat, the slot, the choice, the file hash and the widening list; only
//! then does the desk get a consent, for exactly that list. Written first.
//!
//! Story 5.9 (R9, R10, R19; AD-15) adds the seat's access routes, over the
//! same client and a second fake desk:
//!
//! ```text
//! GET  /api/v1/seats/{id}/access      200 | 404 seat-not-found
//! POST /api/v1/seats/{id}/access      200 | 202, then 200 with the token
//! ```
//!
//! Story 5.10 (R3, R23; AD-15; DR-545) adds the org chart's changes and the
//! confirmed Undo and redo, over the same client:
//!
//! ```text
//! GET  /api/v1/roles                  200
//! GET  /api/v1/roles/{id}/models      200 | 404 role-not-found
//! GET  /api/v1/seats/{id}/removal     200 | 404 seat-not-found
//! POST /api/v1/org/change             200 | 202, then 200 with the token
//! POST /api/v1/config/undo, redo      200 | 202, then 200 with the token
//! ```
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_api::{
    EditedDto, FallbackDto, GoalEditBody, GuidanceEditBody, HistoryDto, HistoryEntryDto,
    KeptFileDto, ModelChipDto, ModelGroupDto, ModelPickerDto, ModelRefDto, ModelRowDto,
    ModelSetDto, ModelTestedDto, OrgChangeDto, OrgChangedDto, OutsideDto, PastedLinksDto, RolesDto,
    SeatAccessDto, SeatBudgetDto, SeatCardDto, SeatRemovalDto, SeatSheetDto, SeatTouchDto, SendDto,
    UndoneDto, UntrustedTextDto,
};
use am_domain::widening::{Widening, WideningConsent, WideningKind};
use am_domain::{Actor, BoxFuture};
use am_server::{
    AccessDesk, AppState, ConfigEditor, EditRefusal, EditRefusalKind, ModelDesk, ModelSlot,
    OrgDesk, OrgPlan, SetAccessAsk, SetAccessPlan, SetModelAsk, SetModelPlan, TestModelAsk,
    TestRefusal, TestRefusalKind, UndoPlan, bind, router, serve_router,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

const MODELS: &str = "/api/v1/seats/scout/models";
const SET: &str = "/api/v1/seats/scout/model";
const TEST: &str = "/api/v1/seats/scout/test-model";
/// The hash the seat was read at.
const SHA: &str = "aa11";
const SENTENCE: &str = "Lets seat scout call the Account cloud.";
const REVIEW: &str = "Nobody has approved where the Account cloud sends its calls.";

// ------------------------------------------------------------ the fake desk

#[derive(Default)]
struct Fake {
    /// The commits: every `set` and `test` that reached the desk.
    calls: Mutex<Vec<String>>,
    /// The widenings `plan_set` finds.
    widenings: Mutex<Vec<Widening>>,
    refuse_plan: Mutex<Option<EditRefusalKind>>,
    refuse_set: Mutex<Option<EditRefusalKind>>,
    refuse_test: Mutex<Option<TestRefusalKind>>,
}

fn who(a: &Actor) -> String {
    match a {
        Actor::Human { person, hat } => format!("{person}/{hat}"),
        other => format!("{other:?}"),
    }
}

fn named(value: &str, sentence: &str) -> Widening {
    Widening {
        kind: WideningKind::AccountNamed,
        file: "seats/scout.md".into(),
        subject: "scout".into(),
        value: value.into(),
        sentence: sentence.into(),
    }
}

fn row() -> ModelRowDto {
    ModelRowDto {
        account: "local-lmstudio".into(),
        model: "example-small".into(),
        recommended: Some("Recommended for Analyst".into()),
        cost: "Free (local)".into(),
        chips: vec![ModelChipDto {
            kind: "context".into(),
            words: "Context 32,768 (loaded)".into(),
            mark: "known".into(),
            source: "Known from LM Studio's own list".into(),
        }],
        files: Some("Files: text only".into()),
        warnings: vec!["May struggle with tool calls.".into()],
        test_cost: Some("Free (local)".into()),
        test_blocked: None,
    }
}

fn picker() -> ModelPickerDto {
    ModelPickerDto {
        seat: "scout".into(),
        seat_name: "Scout".into(),
        role: "Analyst".into(),
        human: false,
        before_sha256: SHA.into(),
        current: Some(row()),
        current_label: Some("LM Studio › example-small".into()),
        source: Some("company-default".into()),
        fallback: vec![FallbackDto {
            account: "cloud".into(),
            model: "example-large".into(),
            label: "Cloud › example-large".into(),
        }],
        warnings: Vec::new(),
        notes: vec!["A note.".into()],
        review: None,
        groups: vec![ModelGroupDto {
            account: "local-lmstudio".into(),
            label: "LM Studio".into(),
            on_this_mac: true,
            words: None,
            typed: false,
            rows: vec![row()],
        }],
    }
}

fn words_of(ask: &SetModelAsk) -> String {
    let slot = match ask.slot {
        ModelSlot::Model => "model",
        ModelSlot::Fallback => "fallback",
    };
    let choice = match &ask.choice {
        Some(c) => format!("{} › {}", c.account, c.model),
        None => "none".into(),
    };
    format!("{} {slot} {choice} at {}", ask.seat, ask.before_sha256)
}

impl Fake {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

fn edited(label: &str) -> EditedDto {
    EditedDto {
        entry: HistoryEntryDto {
            id: "e1".into(),
            seq: 1,
            at: "2026-12-25T10:00:00.000Z".into(),
            who: "You".into(),
            file: "seats/scout.md".into(),
            kind: "edit".into(),
            ref_entry: None,
            diff: UntrustedTextDto {
                text: "+x".into(),
                label: "config:history:diff".into(),
                untrusted: true,
            },
            can_undo: true,
            can_restore: false,
        },
        sha256: "bb22".into(),
        label: label.into(),
    }
}

/// Story 5.9: the access desk, over the same record of calls.
impl AccessDesk for Fake {
    fn access(&self, seat: &str) -> Result<Option<SeatAccessDto>, String> {
        Ok((seat == "scout").then(|| SeatAccessDto {
            seat: "scout".into(),
            seat_name: "Scout".into(),
            human: false,
            before_sha256: SHA.into(),
            groups: Vec::new(),
            library: Vec::new(),
            hosts: vec!["site-a.example".into()],
            budget: SeatBudgetDto {
                currency: "EUR".into(),
                per_run: Some(1_000_000),
                scheduled_per_run: None,
                per_week: None,
                per_month: None,
                stop_on_breach: false,
            },
            touch: SeatTouchDto {
                reads: Vec::new(),
                writes: Vec::new(),
                sends_out: vec![SendDto {
                    host: "site-a.example".into(),
                    what: "the addresses it asks for".into(),
                }],
                leaves: Vec::new(),
                never: Vec::new(),
                note: None,
                summary: "Can touch".into(),
            },
            card: SeatCardDto::default(),
        }))
    }

    fn keep_file(
        &self,
        by: Actor,
        seat: &str,
        name: &str,
        bytes: &[u8],
    ) -> Result<KeptFileDto, EditRefusal> {
        if let Some(kind) = *self.refuse_set.lock().unwrap() {
            return Err(EditRefusal {
                kind,
                words: "Words from the desk.".into(),
            });
        }
        self.calls.lock().unwrap().push(format!(
            "keep by {} {seat} {name} {} bytes",
            who(&by),
            bytes.len()
        ));
        Ok(KeptFileDto {
            file: name.into(),
            size: bytes.len() as u64,
        })
    }

    fn paste_links(
        &self,
        by: Actor,
        seat: &str,
        source: &str,
        text: &str,
    ) -> Result<PastedLinksDto, EditRefusal> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("links by {} {seat} {source} {text:?}", who(&by)));
        Ok(PastedLinksDto {
            file: "links-1.txt".into(),
            links: 1,
            not_allowed: vec!["far.example".into()],
            cannot_open: vec![],
        })
    }

    fn plan(&self, ask: &SetAccessAsk) -> Result<SetAccessPlan, EditRefusal> {
        if let Some(kind) = *self.refuse_plan.lock().unwrap() {
            return Err(EditRefusal {
                kind,
                words: "Words from the desk.".into(),
            });
        }
        Ok(SetAccessPlan {
            diff: "+  tables:\n".into(),
            words: "Changes what Scout can touch.".into(),
            effects: ask
                .changes
                .iter()
                .map(|c| format!("Effect of {c:?}."))
                .collect(),
            widenings: self.widenings.lock().unwrap().clone(),
        })
    }

    fn set(
        &self,
        by: Actor,
        ask: SetAccessAsk,
        consent: Option<WideningConsent>,
    ) -> Result<EditedDto, EditRefusal> {
        let found = self.widenings.lock().unwrap().clone();
        let consent = match &consent {
            None => "no consent",
            Some(c) if c.covers(&found) => "consent to the list",
            Some(_) => "consent to another list",
        };
        self.calls.lock().unwrap().push(format!(
            "access by {} {} {} changes at {} with {consent}",
            who(&by),
            ask.seat,
            ask.changes.len(),
            ask.before_sha256
        ));
        Ok(edited("Access"))
    }
}

impl ModelDesk for Fake {
    fn models(&self, seat: &str) -> BoxFuture<Result<Option<ModelPickerDto>, String>> {
        let found = (seat == "scout").then(picker);
        Box::pin(async move { Ok(found) })
    }

    fn role_models(&self, role: &str) -> BoxFuture<Result<Option<ModelPickerDto>, String>> {
        let found = (role == "writer").then(picker);
        Box::pin(async move { Ok(found) })
    }

    fn plan_set(&self, _ask: &SetModelAsk) -> Result<SetModelPlan, EditRefusal> {
        if let Some(kind) = *self.refuse_plan.lock().unwrap() {
            return Err(EditRefusal {
                kind,
                words: "Words from the desk.".into(),
            });
        }
        Ok(SetModelPlan {
            diff: "+  account: cloud\n".into(),
            words: "Scout will run on Cloud › example-large.".into(),
            widenings: self.widenings.lock().unwrap().clone(),
        })
    }

    fn set(
        &self,
        by: Actor,
        ask: SetModelAsk,
        consent: Option<WideningConsent>,
    ) -> Result<ModelSetDto, EditRefusal> {
        let found = self.widenings.lock().unwrap().clone();
        let consent = match &consent {
            None => "no consent",
            Some(c) if c.covers(&found) => "consent to the list",
            Some(_) => "consent to another list",
        };
        self.calls.lock().unwrap().push(format!(
            "set by {} {} with {consent}",
            who(&by),
            words_of(&ask)
        ));
        if let Some(kind) = *self.refuse_set.lock().unwrap() {
            return Err(EditRefusal {
                kind,
                words: "Words from the desk.".into(),
            });
        }
        Ok(ModelSetDto {
            edited: edited("Model"),
            review: Some(REVIEW.into()),
        })
    }

    fn test(&self, by: Actor, ask: TestModelAsk) -> BoxFuture<Result<ModelTestedDto, TestRefusal>> {
        self.calls.lock().unwrap().push(format!(
            "test by {} {} {} › {} for {}",
            who(&by),
            ask.seat,
            ask.account,
            ask.model,
            ask.cost
        ));
        let refuse = *self.refuse_test.lock().unwrap();
        Box::pin(async move {
            match refuse {
                Some(kind) => Err(TestRefusal {
                    kind,
                    words: "Words from the desk.".into(),
                }),
                None => Ok(ModelTestedDto {
                    passed: true,
                    lines: vec!["Tool call passed".into(), "Schema output passed".into()],
                    sentence: "Both calls passed.".into(),
                    notes: Vec::new(),
                }),
            }
        })
    }
}

/// Story 5.10: the org desk, over the same record of calls.
impl OrgDesk for Fake {
    fn roles(&self) -> Result<RolesDto, String> {
        Ok(RolesDto { roles: Vec::new() })
    }

    fn removal(&self, seat: &str) -> Result<Option<SeatRemovalDto>, String> {
        Ok((seat == "scout").then(|| SeatRemovalDto {
            seat: "scout".into(),
            name: "Scout".into(),
            uses: vec!["Weekly, step gather".into()],
            before_sha256: SHA.into(),
        }))
    }

    fn plan(&self, change: &OrgChangeDto) -> Result<OrgPlan, EditRefusal> {
        if let Some(kind) = *self.refuse_plan.lock().unwrap() {
            return Err(EditRefusal {
                kind,
                words: "Words from the desk.".into(),
            });
        }
        let widenings = self.widenings.lock().unwrap().clone();
        let copy = matches!(change, OrgChangeDto::DuplicateSeat { .. });
        Ok(OrgPlan {
            diff: "+name: New\n".into(),
            words: "Changes the chart.".into(),
            effects: vec!["Makes a second seat.".into()],
            confirm: copy || !widenings.is_empty(),
            widenings,
        })
    }

    fn apply(
        &self,
        by: Actor,
        change: OrgChangeDto,
        consent: Option<WideningConsent>,
    ) -> Result<OrgChangedDto, EditRefusal> {
        let consent = self.consent(consent.as_ref());
        self.calls
            .lock()
            .unwrap()
            .push(format!("{change:?} by {} with {consent}", who(&by)));
        Ok(OrgChangedDto {
            edited: edited("Seat"),
            node: Some("seat:new".into()),
        })
    }
}

/// Story 5.10: Undo and redo alone; `config_edit_routes.rs` has the rest.
impl ConfigEditor for Fake {
    fn seat(&self, _: &str) -> Result<Option<SeatSheetDto>, String> {
        unimplemented!()
    }
    fn edit(&self, _: Actor, _: &str, _: &str, _: &str, _: &str) -> Result<EditedDto, EditRefusal> {
        unimplemented!()
    }
    fn set_goal(&self, _: Actor, _: GoalEditBody) -> Result<EditedDto, EditRefusal> {
        unimplemented!()
    }
    fn set_guidance(&self, _: Actor, _: GuidanceEditBody) -> Result<EditedDto, EditRefusal> {
        unimplemented!()
    }
    fn plan_undo(&self, entry_id: Option<&str>, redo: bool) -> Result<UndoPlan, EditRefusal> {
        Ok(UndoPlan {
            entry: entry_id.unwrap_or(if redo { "r1" } else { "u1" }).into(),
            diff: "+allowed_hosts:\n".into(),
            words: "Puts it back.".into(),
            widenings: self.widenings.lock().unwrap().clone(),
        })
    }
    fn undo(&self, by: Actor, entry_id: Option<&str>) -> Result<UndoneDto, EditRefusal> {
        Ok(self.undone(format!("undo {entry_id:?} by {}", who(&by))))
    }
    fn redo(&self, by: Actor) -> Result<UndoneDto, EditRefusal> {
        Ok(self.undone(format!("redo by {}", who(&by))))
    }
    fn undo_confirmed(
        &self,
        by: Actor,
        entry: &str,
        redo: bool,
        consent: &WideningConsent,
    ) -> Result<UndoneDto, EditRefusal> {
        let (what, consent) = (
            if redo { "redo" } else { "undo" },
            self.consent(Some(consent)),
        );
        Ok(self.undone(format!("{what} {entry} by {} with {consent}", who(&by))))
    }
    fn restore(&self, _: Actor, _: &str) -> Result<UndoneDto, EditRefusal> {
        unimplemented!()
    }
    fn history(&self) -> Result<HistoryDto, String> {
        unimplemented!()
    }
    fn outside(&self) -> Result<OutsideDto, String> {
        unimplemented!()
    }
}

impl Fake {
    fn consent(&self, consent: Option<&WideningConsent>) -> &'static str {
        match consent {
            None => "no consent",
            Some(c) if c.covers(&self.widenings.lock().unwrap()) => "consent to the list",
            Some(_) => "consent to another list",
        }
    }

    fn undone(&self, call: String) -> UndoneDto {
        self.calls.lock().unwrap().push(call);
        UndoneDto {
            entry: edited("Undo").entry,
            label: "Allowed hosts".into(),
        }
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

/// One browser session.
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
    async fn get(&self, path: &str) -> Resp {
        send(self.port, "GET", path, &self.headers, "").await
    }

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

async fn serve() -> Served {
    let (listener, port) = bind(0).await.unwrap();
    let fake = Arc::new(Fake::default());
    let state = AppState::builder(port)
        .model_desk(fake.clone())
        .access_desk(fake.clone())
        .org_desk(fake.clone())
        .config_editor(fake.clone())
        .build();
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

    /// The next plans widen by naming the Account `cloud`.
    fn widens(&self) {
        *self.fake.widenings.lock().unwrap() = vec![named("cloud", SENTENCE)];
    }
}

fn pick(account: &str, model: &str) -> Value {
    json!({
        "slot": "model",
        "choice": { "account": account, "model": model },
        "beforeSha256": SHA,
    })
}

fn cloud() -> Value {
    pick("cloud", "example-large")
}

fn with(mut body: Value, more: Value) -> Value {
    for (k, v) in more.as_object().unwrap() {
        body[k] = v.clone();
    }
    body
}

fn test_body() -> Value {
    json!({ "account": "cloud", "model": "example-large", "cost": "Up to 0.04 EUR" })
}

// ------------------------------------------------------------- the read

/// The picker reaches the page as the desk made it, in camelCase, and says
/// 404 for a seat there is not.
#[tokio::test]
async fn the_picker_is_read_as_the_desk_gives_it() {
    let s = serve().await;
    let session = s.session().await;
    let r = session.get(MODELS).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    assert_eq!(v["seatName"], "Scout");
    assert_eq!(v["beforeSha256"], SHA);
    assert_eq!(v["currentLabel"], "LM Studio › example-small");
    assert_eq!(v["source"], "company-default");
    assert_eq!(v["fallback"][0]["label"], "Cloud › example-large");
    assert_eq!(v["review"], Value::Null, "null, never left out");
    let group = &v["groups"][0];
    assert_eq!(group["onThisMac"], true);
    assert_eq!(group["words"], Value::Null);
    assert_eq!(group["typed"], false);
    let row = &group["rows"][0];
    assert_eq!(row["testCost"], "Free (local)");
    assert_eq!(row["testBlocked"], Value::Null);
    assert_eq!(row["files"], "Files: text only");
    assert_eq!(row["chips"][0]["mark"], "known");
    assert_eq!(row["chips"][0]["words"], "Context 32,768 (loaded)");

    let r = session.get("/api/v1/seats/nobody/models").await;
    assert_eq!(r.status, 404, "{}", r.body);
    assert_eq!(r.code(), "seat-not-found");
}

/// UI class: the CLI token opens none of the three, and nothing is done.
#[tokio::test]
async fn the_cli_token_is_refused_on_all_three() {
    let s = serve().await;
    let cli = vec![("X-AM-CLI-Token", s.state.cli_token().expose().to_string())];
    let local = pick("local-lmstudio", "example-small").to_string();
    for (method, path, body) in [
        ("GET", MODELS, String::new()),
        ("POST", SET, local),
        ("POST", TEST, test_body().to_string()),
    ] {
        let r = send(s.port, method, path, &cli, &body).await;
        assert_eq!(r.status, 403, "{path}: {}", r.body);
        assert_eq!(r.code(), "ui-class-only", "{path}");
    }
    assert!(s.fake.calls().is_empty());
}

// ------------------------------------------------------------- the pick

/// Row "Pick local": nothing widens, so one call applies it, by the owner,
/// with no consent; no socket is needed.
#[tokio::test]
async fn a_pick_that_widens_nothing_is_one_call() {
    let s = serve().await;
    let session = s.session().await;
    let r = session
        .post(SET, &pick("local-lmstudio", "example-small"))
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    assert_eq!(v["edited"]["sha256"], "bb22");
    assert_eq!(v["edited"]["entry"]["who"], "You");
    assert_eq!(v["review"], REVIEW);
    assert_eq!(
        s.fake.calls(),
        ["set by owner/Owner scout model local-lmstudio › example-small at aa11 with no consent"]
    );
}

/// Row "Pick cloud": call 1 answers 202 with the writer's sentence, as
/// untrusted text, and sets nothing; the token goes on the socket only;
/// call 2 with it sets once, with a consent to exactly that list.
#[tokio::test]
async fn a_widening_pick_is_two_calls() {
    let s = serve().await;
    s.widens();
    let session = s.session().await;
    let mut socket = session.connect().await;

    let first = session.post(SET, &cloud()).await;
    assert_eq!(first.status, 202, "{}", first.body);
    let v = first.json();
    let shown = &v["preview"]["widenings"];
    assert_eq!(shown.as_array().map(Vec::len), Some(1), "{v}");
    assert_eq!(shown[0]["text"], SENTENCE);
    assert_eq!(shown[0]["untrusted"], true);
    assert_eq!(v["preview"]["diff"]["untrusted"], true);
    let frame = socket.token(Duration::from_secs(5)).await.expect("a token");
    let token = frame["token"].as_str().unwrap();
    assert!(
        !first.body.contains(token),
        "the token is on the socket only"
    );
    assert!(s.fake.calls().is_empty(), "call 1 sets nothing");

    let second = session
        .post(SET, &with(cloud(), json!({ "confirmToken": token })))
        .await;
    assert_eq!(second.status, 200, "{}", second.body);
    assert_eq!(
        s.fake.calls(),
        ["set by owner/Owner scout model cloud › example-large at aa11 with consent to the list"]
    );
}

/// The token is good for its own seat, slot, choice and hash, once, in its
/// own session. Anything else is 403, sets nothing and uses the token up.
#[tokio::test]
async fn a_token_is_good_for_its_own_pick_once() {
    let s = serve().await;
    s.widens();
    let session = s.session().await;
    let mut socket = session.connect().await;
    for (path, change) in [
        (
            SET,
            json!({ "choice": { "account": "other", "model": "example-large" } }),
        ),
        (
            SET,
            json!({ "choice": { "account": "cloud", "model": "another" } }),
        ),
        (SET, json!({ "slot": "fallback" })),
        (SET, json!({ "beforeSha256": "cc33" })),
        ("/api/v1/seats/lead/model", json!({})),
    ] {
        let token = session.token_for(&mut socket, SET, &cloud()).await;
        let right = with(cloud(), json!({ "confirmToken": token }));
        let r = session
            .post(path, &with(right.clone(), change.clone()))
            .await;
        assert_eq!(r.status, 403, "{path} {change}: {}", r.body);
        assert_eq!(r.code(), "confirm-token-invalid", "{path} {change}");
        let r = session.post(SET, &right).await;
        assert_eq!(r.status, 403, "{path} {change}: used up: {}", r.body);
    }

    // Another session's token, and one never issued.
    let token = session.token_for(&mut socket, SET, &cloud()).await;
    let other = s.session().await;
    let _other_socket = other.connect().await;
    let body = with(cloud(), json!({ "confirmToken": token }));
    assert_eq!(other.post(SET, &body).await.status, 403);
    let body = with(cloud(), json!({ "confirmToken": "made-up" }));
    let r = session.post(SET, &body).await;
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(r.code(), "confirm-token-invalid");
    assert!(s.fake.calls().is_empty(), "{:?}", s.fake.calls());

    // One use.
    let token = session.token_for(&mut socket, SET, &cloud()).await;
    let body = with(cloud(), json!({ "confirmToken": token }));
    assert_eq!(session.post(SET, &body).await.status, 200);
    let r = session.post(SET, &body).await;
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(r.code(), "confirm-token-invalid");
    assert_eq!(s.fake.calls().len(), 1);
}

/// The token is bound to the widening list too: a list that grew between
/// the calls was not confirmed.
#[tokio::test]
async fn a_token_does_not_confirm_another_widening_list() {
    let s = serve().await;
    s.widens();
    let session = s.session().await;
    let mut socket = session.connect().await;
    let token = session.token_for(&mut socket, SET, &cloud()).await;
    let more = named("second", "Lets seat scout call the Account second.");
    s.fake.widenings.lock().unwrap().push(more);
    let body = with(cloud(), json!({ "confirmToken": token }));
    let r = session.post(SET, &body).await;
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(r.code(), "confirm-token-invalid");
    assert!(s.fake.calls().is_empty(), "{:?}", s.fake.calls());
}

/// Row "Pick cloud", its error: with no live socket no token is issued.
#[tokio::test]
async fn a_widening_pick_needs_a_live_socket() {
    let s = serve().await;
    s.widens();
    let session = s.session().await;
    let r = session.post(SET, &cloud()).await;
    assert_eq!(r.status, 409, "{}", r.body);
    assert_eq!(r.code(), "websocket-required");
    assert!(s.fake.calls().is_empty());
}

/// Row "Fallback": `choice: null` removes the first fallback, and is
/// refused on the model slot.
#[tokio::test]
async fn an_empty_choice_is_for_the_fallback_only() {
    let s = serve().await;
    let session = s.session().await;
    let none = |slot: &str| json!({ "slot": slot, "choice": null, "beforeSha256": SHA });
    let r = session.post(SET, &none("model")).await;
    assert_eq!(r.status, 400, "{}", r.body);
    assert!(s.fake.calls().is_empty());
    let r = session.post(SET, &none("fallback")).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        s.fake.calls(),
        ["set by owner/Owner scout fallback none at aa11 with no consent"]
    );
}

/// A body that is not the command, or a typed model that is empty, over
/// 200 characters or holds a control character, never reaches a commit.
#[tokio::test]
async fn a_body_that_is_not_a_pick_is_refused() {
    let s = serve().await;
    let session = s.session().await;
    let bad = [
        String::new(),
        "{}".into(),
        "not json".into(),
        with(cloud(), json!({ "slot": "both" })).to_string(),
        with(cloud(), json!({ "field": "model" })).to_string(),
        pick("typed", "").to_string(),
        pick("typed", &"m".repeat(201)).to_string(),
        pick("typed", "a\nb").to_string(),
        pick("typed", "a\u{7f}b").to_string(),
    ];
    for body in bad {
        let r = send(s.port, "POST", SET, &session.headers, &body).await;
        assert_eq!(r.status, 400, "{body}: {}", r.body);
    }
    for body in ["", "{}", r#"{"account":"cloud","model":"example-large"}"#] {
        let r = send(s.port, "POST", TEST, &session.headers, body).await;
        assert_eq!(r.status, 400, "{body}: {}", r.body);
    }
    assert!(s.fake.calls().is_empty(), "{:?}", s.fake.calls());
    // 200 characters, counted as characters.
    let r = session.post(SET, &pick("typed", &"é".repeat(200))).await;
    assert_eq!(r.status, 200, "{}", r.body);
}

/// A test's Account and model are checked as a pick's are: a bad one never
/// reaches the desk.
#[tokio::test]
async fn a_test_of_a_bad_name_is_refused() {
    let s = serve().await;
    let session = s.session().await;
    let ask = |account: &str, model: &str| json!({ "account": account, "model": model, "cost": "Free (local)" });
    for bad in [
        ask("typed", ""),
        ask("typed", &"m".repeat(201)),
        ask("typed", "a\nb"),
        ask("typed", "a\u{7f}b"),
        ask("", "m"),
        ask("a\nb", "m"),
    ] {
        let r = session.post(TEST, &bad).await;
        assert_eq!(r.status, 400, "{bad}: {}", r.body);
    }
    assert!(s.fake.calls().is_empty(), "{:?}", s.fake.calls());
    let r = session.post(TEST, &ask("typed", &"é".repeat(200))).await;
    assert_eq!(r.status, 200, "{}", r.body);
}

/// The desk's refusals keep their words and get the sheet's own codes
/// (row "Pick local": a stale hash or an outside change is 409
/// `config-changed`), whether the plan or the write refuses.
#[tokio::test]
async fn a_refused_pick_answers_as_the_sheet_s_edits_do() {
    let s = serve().await;
    let session = s.session().await;
    let local = pick("local-lmstudio", "example-small");
    for (kind, status, code) in [
        (EditRefusalKind::NotFound, 404, "seat-not-found"),
        (EditRefusalKind::Changed, 409, "config-changed"),
        (EditRefusalKind::Invalid, 422, "config-invalid"),
        (EditRefusalKind::Refused, 403, "edit-refused"),
        (EditRefusalKind::NoChange, 409, "no-change"),
        (EditRefusalKind::Failed, 500, "edit-failed"),
    ] {
        for plan in [true, false] {
            *s.fake.refuse_plan.lock().unwrap() = plan.then_some(kind);
            *s.fake.refuse_set.lock().unwrap() = (!plan).then_some(kind);
            let r = session.post(SET, &local).await;
            assert_eq!(r.status, status, "{kind:?} plan={plan}: {}", r.body);
            assert_eq!(r.code(), code, "{kind:?} plan={plan}");
            assert!(r.body.contains("Words from the desk."), "{}", r.body);
            // A pick has no text field to change or keep.
            let fix = match kind {
                EditRefusalKind::Changed => {
                    "Reload the change made outside the app, then choose again."
                }
                EditRefusalKind::Invalid => "Choose another model, or fix the file it names.",
                _ => continue,
            };
            assert_eq!(r.json()["fix"], fix, "{kind:?} plan={plan}");
        }
    }
}

// ------------------------------------------------------------- the test

/// Test this model hands the desk the owner and the words shown, and
/// answers what it found.
#[tokio::test]
async fn a_test_reaches_the_desk_with_the_cost_shown() {
    let s = serve().await;
    let session = s.session().await;
    let r = session.post(TEST, &test_body()).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    assert_eq!(v["passed"], true);
    assert_eq!(v["lines"][0], "Tool call passed");
    assert_eq!(v["sentence"], "Both calls passed.");
    assert_eq!(
        s.fake.calls(),
        ["test by owner/Owner scout cloud › example-large for Up to 0.04 EUR"]
    );
}

/// Rows "Not judged", "Cost shown" and "Second test".
#[tokio::test]
async fn a_refused_test_is_a_409_with_its_own_code() {
    let s = serve().await;
    let session = s.session().await;
    for (kind, code) in [
        (TestRefusalKind::Refused, "test-refused"),
        (TestRefusalKind::CostChanged, "cost-changed"),
        (TestRefusalKind::Running, "test-running"),
    ] {
        *s.fake.refuse_test.lock().unwrap() = Some(kind);
        let r = session.post(TEST, &test_body()).await;
        assert_eq!(r.status, 409, "{code}: {}", r.body);
        assert_eq!(r.code(), code);
        assert!(r.body.contains("Words from the desk."), "{}", r.body);
    }
}

// ------------------------------------------------- story 5.9: the access

const ACCESS: &str = "/api/v1/seats/scout/access";

/// Three changes, as the sheet's batch sends them.
fn batch() -> Value {
    json!({
        "changes": [
            { "kind": "capability", "capability": "tables", "on": true },
            { "kind": "host", "host": "site-b.example", "on": true },
            { "kind": "cap", "cap": "per_week", "micro": 9_000_000 },
        ],
        "beforeSha256": SHA,
    })
}

/// The read reaches the page in camelCase, is the window's alone, and is
/// 404 for a seat there is not; the CLI token changes nothing either.
#[tokio::test]
async fn the_access_is_read_and_changed_by_the_window_only() {
    let s = serve().await;
    let session = s.session().await;
    let r = session.get(ACCESS).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    assert_eq!(v["beforeSha256"], SHA);
    assert_eq!(v["touch"]["sendsOut"][0]["host"], "site-a.example");
    assert_eq!(v["budget"]["scheduledPerRun"], Value::Null);
    let r = session.get("/api/v1/seats/nobody/access").await;
    assert_eq!((r.status, r.code().as_str()), (404, "seat-not-found"));

    let cli = vec![("X-AM-CLI-Token", s.state.cli_token().expose().to_string())];
    for (method, body) in [("GET", String::new()), ("POST", batch().to_string())] {
        let r = send(s.port, method, ACCESS, &cli, &body).await;
        assert_eq!(
            (r.status, r.code().as_str()),
            (403, "ui-class-only"),
            "{method}"
        );
    }
    assert!(s.fake.calls().is_empty());
}

/// Changes that widen nothing are one call, with no consent.
#[tokio::test]
async fn a_narrowing_change_is_one_call() {
    let s = serve().await;
    let session = s.session().await;
    let r = session.post(ACCESS, &batch()).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["sha256"], "bb22");
    assert_eq!(
        s.fake.calls(),
        ["access by owner/Owner scout 3 changes at aa11 with no consent"]
    );
}

/// The batch: one 202 listing one effect a change as untrusted text, one
/// token for them all on the socket only, one write with the consent.
#[tokio::test]
async fn a_batch_that_widens_takes_one_token() {
    let s = serve().await;
    s.widens();
    let session = s.session().await;
    let r = session.post(ACCESS, &batch()).await;
    assert_eq!((r.status, r.code().as_str()), (409, "websocket-required"));

    let mut socket = session.connect().await;
    let first = session.post(ACCESS, &batch()).await;
    assert_eq!(first.status, 202, "{}", first.body);
    let shown = first.json()["preview"]["widenings"].clone();
    assert_eq!(shown.as_array().map(Vec::len), Some(3), "{shown}");
    assert!(shown[0]["text"].as_str().unwrap().contains("tables"));
    assert_eq!(shown[0]["untrusted"], true);
    let frame = socket.token(Duration::from_secs(5)).await.expect("a token");
    let token = frame["token"].as_str().unwrap();
    assert!(!first.body.contains(token));
    assert!(s.fake.calls().is_empty(), "call 1 writes nothing");

    let body = with(batch(), json!({ "confirmToken": token }));
    let r = session.post(ACCESS, &body).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let again = session.post(ACCESS, &body).await;
    assert_eq!(
        (again.status, again.code().as_str()),
        (403, "confirm-token-invalid")
    );
    assert_eq!(
        s.fake.calls(),
        ["access by owner/Owner scout 3 changes at aa11 with consent to the list"]
    );
}

/// The token is good for its own seat, changes, order, hash and widening
/// list; anything else is 403, writes nothing and uses the token up.
#[tokio::test]
async fn a_token_is_good_for_its_own_changes_once() {
    let s = serve().await;
    s.widens();
    let session = s.session().await;
    let mut socket = session.connect().await;
    let changes = |at: usize, key: &str, value: Value| {
        let mut body = batch();
        body["changes"][at][key] = value;
        json!({ "changes": body["changes"] })
    };
    let mut turned = batch()["changes"].as_array().unwrap().clone();
    turned.reverse();
    for (path, change) in [
        (ACCESS, changes(0, "capability", json!("calculate"))),
        (ACCESS, changes(0, "provider", json!("tavily"))),
        (ACCESS, changes(1, "host", json!("*.example"))),
        (ACCESS, changes(2, "micro", json!(9_000_001))),
        (ACCESS, changes(2, "micro", Value::Null)),
        (ACCESS, json!({ "changes": turned })),
        (ACCESS, json!({ "beforeSha256": "cc33" })),
        ("/api/v1/seats/lead/access", json!({})),
        (SET, json!({})),
    ] {
        let token = session.token_for(&mut socket, ACCESS, &batch()).await;
        let right = with(batch(), json!({ "confirmToken": token }));
        let sent = if path == SET {
            with(cloud(), json!({ "confirmToken": token }))
        } else {
            with(right.clone(), change.clone())
        };
        let r = session.post(path, &sent).await;
        assert_eq!(r.status, 403, "{path} {change}: {}", r.body);
        assert_eq!(r.code(), "confirm-token-invalid", "{path} {change}");
        let r = session.post(ACCESS, &right).await;
        assert_eq!(r.status, 403, "{path} {change}: used up: {}", r.body);
    }
    let token = session.token_for(&mut socket, ACCESS, &batch()).await;
    let more = named("second", "Gives seat scout the tool second.");
    s.fake.widenings.lock().unwrap().push(more);
    let body = with(batch(), json!({ "confirmToken": token }));
    let r = session.post(ACCESS, &body).await;
    assert_eq!(
        r.code(),
        "confirm-token-invalid",
        "another list: {}",
        r.body
    );
    assert!(s.fake.calls().is_empty(), "{:?}", s.fake.calls());
}

/// A body that is not the command never reaches the desk, and a refusal
/// keeps the desk's words.
#[tokio::test]
async fn a_body_that_is_not_changes_is_refused() {
    let s = serve().await;
    let session = s.session().await;
    let one = |change: Value| json!({ "changes": [change], "beforeSha256": SHA });
    for body in [
        json!({}),
        json!({ "changes": [], "beforeSha256": SHA }),
        one(json!({ "kind": "folder", "on": true })),
        one(json!({ "kind": "tool", "on": true })),
        one(json!({ "kind": "tool", "tool": "x", "on": true, "extra": 1 })),
        one(json!({ "kind": "cap", "cap": "per_run" })),
        with(batch(), json!({ "field": "x" })),
    ] {
        let r = session.post(ACCESS, &body).await;
        assert_eq!(r.status, 400, "{body}: {}", r.body);
    }
    let r = session
        .post(ACCESS, &json!({ "changes": vec![one(json!({}))["changes"][0].clone(); 65], "beforeSha256": SHA }))
        .await;
    assert_eq!(r.status, 400, "{}", r.body);
    *s.fake.refuse_plan.lock().unwrap() = Some(EditRefusalKind::Changed);
    let r = session.post(ACCESS, &batch()).await;
    assert_eq!((r.status, r.code().as_str()), (409, "config-changed"));
    assert!(r.body.contains("Words from the desk."), "{}", r.body);
    assert!(s.fake.calls().is_empty());
}

/// Story 5.17: the card's changes are the same list, each its own kind.
#[tokio::test]
async fn the_cards_changes_are_kinds_of_the_same_list() {
    let s = serve().await;
    let session = s.session().await;
    let changes = json!([
        { "kind": "link-folder", "path": "files/inputs" },
        { "kind": "folder-access", "folder": "inputs", "write": true },
        { "kind": "unlink-folder", "folder": "old" },
        { "kind": "text-fallback", "on": true },
        { "kind": "skill", "skill": "plain", "on": true },
        { "kind": "add-link", "title": "One", "url": "https://site-a.example/" },
        { "kind": "remove-link", "url": "https://site-a.example/x" },
        { "kind": "reference", "file": "a.md", "on": false },
    ]);
    let body = json!({ "changes": changes, "beforeSha256": SHA });
    let r = session.post(ACCESS, &body).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(s.fake.calls().len(), 1);
}

/// Story 5.17: a reference file is the request's own bytes, named in the
/// path, from the window alone; one too large never reaches the desk.
#[tokio::test]
async fn a_reference_file_is_sent_as_its_own_bytes() {
    let s = serve().await;
    let session = s.session().await;
    let path = "/api/v1/seats/scout/reference/guide%20one.md";
    let r = send(s.port, "POST", path, &session.headers, "Read me.").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "file": "guide one.md", "size": 8 }));
    // Larger than any other route takes.
    let large = "x".repeat(3 * 1024 * 1024);
    let r = send(s.port, "POST", path, &session.headers, &large).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        s.fake.calls(),
        [
            "keep by owner/Owner scout guide one.md 8 bytes",
            "keep by owner/Owner scout guide one.md 3145728 bytes"
        ]
    );
    let declared = 33 * 1024 * 1024;
    let mut headers = session.headers.clone();
    headers.push(("X-Padding", "1".into()));
    let r = declared_body(s.port, path, &headers, declared).await;
    assert_eq!((r.status, r.code().as_str()), (413, "file-too-large"));
    *s.fake.refuse_set.lock().unwrap() = Some(EditRefusalKind::Invalid);
    let r = send(s.port, "POST", path, &session.headers, "x").await;
    assert_eq!((r.status, r.code().as_str()), (422, "config-invalid"));

    let cli = vec![("X-AM-CLI-Token", s.state.cli_token().expose().to_string())];
    let r = send(s.port, "POST", path, &cli, "x").await;
    assert_eq!((r.status, r.code().as_str()), (403, "ui-class-only"));
    assert_eq!(s.fake.calls().len(), 2);
}

/// A POST that declares `len` bytes and sends them until it is answered.
async fn declared_body(port: u16, path: &str, extra: &Headers, len: usize) -> Resp {
    let mut head = format!(
        "POST {path} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {len}\r\n"
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    c.write_all(head.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut buf)).await;
    parse(&String::from_utf8_lossy(&buf))
}

/// Story 5.17: pasted links go to one Source, by the person.
#[tokio::test]
async fn pasted_links_reach_the_desk() {
    let s = serve().await;
    let session = s.session().await;
    let path = "/api/v1/seats/scout/links";
    let body = json!({ "source": "drop", "text": "https://far.example/" });
    let r = session.post(path, &body).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["notAllowed"], json!(["far.example"]));
    assert_eq!(
        s.fake.calls(),
        ["links by owner/Owner scout drop \"https://far.example/\""]
    );
    for bad in [json!({}), with(body, json!({ "folder": "/tmp" }))] {
        assert_eq!(session.post(path, &bad).await.status, 400);
    }
}

// ------------------------------------------- the org chart's changes (5.10)

const CHANGE: &str = "/api/v1/org/change";
const UNDO: &str = "/api/v1/config/undo";
const REDO: &str = "/api/v1/config/redo";

fn create_seat(name: &str) -> Value {
    json!({ "change": {
        "kind": "create-seat", "name": name, "role": "writer", "team": "core",
        "reportsTo": null, "model": null,
    } })
}

fn copy() -> Value {
    json!({ "change": { "kind": "duplicate-seat", "seat": "scout" } })
}

/// A change the desk asks nothing for is one call, by the owner; one that
/// widens, and a copy that widens nothing, take the token.
#[tokio::test]
async fn an_org_change_is_one_call_or_confirmed() {
    let s = serve().await;
    let session = s.session().await;
    let r = session.post(CHANGE, &create_seat("New")).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["node"], "seat:new");
    let calls = s.fake.calls();
    assert!(
        calls[0].ends_with("by owner/Owner with no consent"),
        "{calls:?}"
    );

    let mut socket = session.connect().await;
    let r = session.post(CHANGE, &copy()).await;
    assert_eq!(r.status, 202, "{}", r.body);
    let shown = &r.json()["preview"]["widenings"][0];
    assert_eq!(
        (&shown["text"], &shown["untrusted"]),
        (&json!("Makes a second seat."), &json!(true))
    );
    assert_eq!(s.fake.calls().len(), 1, "call 1 writes nothing");
    let frame = socket.token(Duration::from_secs(5)).await.unwrap();
    let body = with(copy(), json!({ "confirmToken": frame["token"] }));
    assert_eq!(session.post(CHANGE, &body).await.status, 200);

    s.widens();
    let token = session
        .token_for(&mut socket, CHANGE, &create_seat("New"))
        .await;
    let body = with(create_seat("New"), json!({ "confirmToken": token }));
    assert_eq!(session.post(CHANGE, &body).await.status, 200);
    let calls = s.fake.calls();
    assert_eq!(calls.len(), 3);
    assert!(calls[2].ends_with("with consent to the list"), "{calls:?}");
}

/// Matrix 11: an Undo or a redo that widens nothing is one call; one that
/// widens names its sentences first and is written with the consent.
#[tokio::test]
async fn an_undo_that_widens_is_two_calls() {
    let s = serve().await;
    let session = s.session().await;
    assert_eq!(session.post(UNDO, &json!({})).await.status, 200);
    assert_eq!(session.post(REDO, &json!({})).await.status, 200);
    s.widens();
    let mut socket = session.connect().await;
    for (path, ask, call) in [
        (UNDO, json!({}), "undo u1"),
        (UNDO, json!({ "entryId": "e7" }), "undo e7"),
        (REDO, json!({}), "redo r1"),
    ] {
        let before = s.fake.calls().len();
        let r = session.post(path, &ask).await;
        assert_eq!(r.status, 202, "{}", r.body);
        assert_eq!(r.json()["preview"]["widenings"][0]["text"], SENTENCE);
        assert_eq!(s.fake.calls().len(), before, "call 1 writes nothing");
        let frame = socket.token(Duration::from_secs(5)).await.unwrap();
        let body = with(ask, json!({ "confirmToken": frame["token"] }));
        let r = session.post(path, &body).await;
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(
            s.fake.calls().last().unwrap(),
            &format!("{call} by owner/Owner with consent to the list")
        );
        let r = session.post(path, &body).await;
        assert_eq!(r.code(), "confirm-token-invalid", "one use: {}", r.body);
    }
}

/// A token is good for its own change alone, once, and only on its own
/// command; a list that grew meanwhile was not confirmed.
#[tokio::test]
async fn an_org_token_is_good_for_its_own_change_once() {
    let s = serve().await;
    s.widens();
    let session = s.session().await;
    let mut socket = session.connect().await;
    for (path, other) in [
        (CHANGE, create_seat("Other")),
        (CHANGE, copy()),
        (UNDO, json!({})),
        (REDO, json!({})),
        (SET, cloud()),
    ] {
        let ask = create_seat("New");
        let token = session.token_for(&mut socket, CHANGE, &ask).await;
        for (path, body) in [(path, &other), (CHANGE, &ask)] {
            let body = with(body.clone(), json!({ "confirmToken": token }));
            let r = session.post(path, &body).await;
            assert_eq!(r.status, 403, "{path}: {}", r.body);
            assert_eq!(r.code(), "confirm-token-invalid", "{path}");
        }
    }
    for (path, ask) in [(CHANGE, copy()), (UNDO, json!({}))] {
        let token = session.token_for(&mut socket, path, &ask).await;
        let more = named("more", "Gives seat scout the tool more.");
        s.fake.widenings.lock().unwrap().push(more);
        let body = with(ask, json!({ "confirmToken": token }));
        assert_eq!(session.post(path, &body).await.status, 403, "{path}");
    }
    assert!(s.fake.calls().is_empty(), "{:?}", s.fake.calls());
}

/// The CLI token opens none of the routes, a body that is no change never
/// reaches the desk, and a refusal keeps its words.
#[tokio::test]
async fn an_org_change_is_the_pages_alone() {
    let s = serve().await;
    let cli = vec![("X-AM-CLI-Token", s.state.cli_token().expose().to_string())];
    let session = s.session().await;
    for path in [
        "/api/v1/roles",
        "/api/v1/roles/writer/models",
        "/api/v1/seats/scout/removal",
    ] {
        let r = send(s.port, "GET", path, &cli, "").await;
        assert_eq!(r.code(), "ui-class-only", "{path}");
        assert_eq!(session.get(path).await.status, 200, "{path}");
    }
    for (path, code) in [
        ("/api/v1/roles/nobody/models", "role-not-found"),
        ("/api/v1/seats/nobody/removal", "seat-not-found"),
    ] {
        let r = session.get(path).await;
        assert_eq!((r.status, r.code().as_str()), (404, code));
    }
    let body = create_seat("New").to_string();
    let r = send(s.port, "POST", CHANGE, &cli, &body).await;
    assert_eq!(r.code(), "ui-class-only");
    for body in [
        json!({}),
        json!({ "change": { "kind": "delete-all" } }),
        json!({ "change": { "kind": "duplicate-seat", "seat": "scout", "extra": 1 } }),
        with(copy(), json!({ "field": "x" })),
    ] {
        assert_eq!(session.post(CHANGE, &body).await.status, 400, "{body}");
    }
    *s.fake.refuse_plan.lock().unwrap() = Some(EditRefusalKind::Invalid);
    let r = session.post(CHANGE, &create_seat("New")).await;
    assert_eq!((r.status, r.code().as_str()), (422, "config-invalid"));
    assert!(r.body.contains("Words from the desk."), "{}", r.body);
    assert!(s.fake.calls().is_empty(), "{:?}", s.fake.calls());
}

/// The desk takes the choice as the page sent it (the shared DTO).
#[test]
fn a_choice_is_an_account_and_a_model() {
    let c: ModelRefDto =
        serde_json::from_value(json!({ "account": "cloud", "model": "example-large" })).unwrap();
    assert_eq!(
        (c.account.as_str(), c.model.as_str()),
        ("cloud", "example-large")
    );
}
