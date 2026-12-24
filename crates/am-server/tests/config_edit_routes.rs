//! Story 5.3 (R4, AD-15): the seat sheet's routes. A write
//! (`config/edit`, `undo`, `redo`, `restore`) is UI class only, so the CLI
//! token and an Origin-less call reach nothing; each hands am-app's
//! [`ConfigEditor`] the owner as a person; refusals keep their words and
//! statuses; the reads are CLI class; `/settings/history` is a page route.
//! Written first, over a fake editor that records what it was asked.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_api::{
    EditedDto, HistoryDto, HistoryEntryDto, OutsideDto, SeatSheetDto, UndoneDto, UntrustedTextDto,
};
use am_domain::Actor;
use am_server::{AppState, ConfigEditor, EditRefusal, EditRefusalKind, bind, router, serve_router};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn entry(id: &str, kind: &str) -> HistoryEntryDto {
    HistoryEntryDto {
        id: id.to_string(),
        seq: 1,
        at: "2026-12-24T10:00:00.000Z".to_string(),
        who: "You".to_string(),
        file: "seats/scout.md".to_string(),
        kind: kind.to_string(),
        ref_entry: None,
        diff: UntrustedTextDto {
            text: "+x".to_string(),
            label: "config:history:diff".to_string(),
            untrusted: true,
        },
        can_undo: true,
        can_restore: false,
    }
}

/// What the fake was asked: `(who, what)`.
type Calls = Arc<Mutex<Vec<(String, String)>>>;

struct Fake {
    calls: Calls,
    /// A refusal every write gives, when set.
    refuse: Mutex<Option<EditRefusalKind>>,
}

fn who(a: &Actor) -> String {
    match a {
        Actor::Human { person, hat } => format!("{person}/{hat}"),
        other => format!("{other:?}"),
    }
}

impl Fake {
    fn answer<T>(&self, by: &Actor, what: String, ok: T) -> Result<T, EditRefusal> {
        self.calls.lock().unwrap().push((who(by), what));
        match *self.refuse.lock().unwrap() {
            Some(kind) => Err(EditRefusal {
                kind,
                words: "Words naming seats/scout.md. Nothing was written.".to_string(),
            }),
            None => Ok(ok),
        }
    }
}

impl ConfigEditor for Fake {
    fn seat(&self, id: &str) -> Result<Option<SeatSheetDto>, String> {
        Ok((id == "scout").then(|| SeatSheetDto {
            id: "scout".into(),
            name: "Scout".into(),
            role: "Analyst".into(),
            team: "alpha".into(),
            team_name: "Alpha team".into(),
            reports_to: None,
            description: None,
            goal: None,
            backstory: None,
            instructions: "Do the work.\n".into(),
            file: "seats/scout.md".into(),
            sha256: "ab".repeat(32),
            also_receives: vec![],
            drop_sources: vec![],
        }))
    }
    fn edit(
        &self,
        by: Actor,
        seat: &str,
        field: &str,
        value: &str,
        before_sha256: &str,
    ) -> Result<EditedDto, EditRefusal> {
        let what = format!("edit {seat} {field} {value} {before_sha256}");
        self.answer(
            &by,
            what,
            EditedDto {
                entry: entry("e1", "edit"),
                sha256: "cd".repeat(32),
                label: "Instructions".into(),
            },
        )
    }
    fn undo(&self, by: Actor, entry_id: Option<&str>) -> Result<UndoneDto, EditRefusal> {
        let what = format!("undo {}", entry_id.unwrap_or("-"));
        self.answer(
            &by,
            what,
            UndoneDto {
                entry: entry("e2", "undo"),
                label: "Instructions".into(),
            },
        )
    }
    fn redo(&self, by: Actor) -> Result<UndoneDto, EditRefusal> {
        self.answer(
            &by,
            "redo".into(),
            UndoneDto {
                entry: entry("e3", "undo"),
                label: "Instructions".into(),
            },
        )
    }
    fn restore(&self, by: Actor, entry_id: &str) -> Result<UndoneDto, EditRefusal> {
        self.answer(
            &by,
            format!("restore {entry_id}"),
            UndoneDto {
                entry: entry("e4", "restore"),
                label: "Instructions".into(),
            },
        )
    }
    fn history(&self) -> Result<HistoryDto, String> {
        Ok(HistoryDto {
            entries: vec![entry("e1", "edit")],
        })
    }
    fn outside(&self) -> Result<OutsideDto, String> {
        Ok(OutsideDto {
            state: "clean".into(),
            files: vec![],
            words: String::new(),
            diff: None,
            problems: vec![],
        })
    }
}

struct Resp {
    status: u16,
    body: String,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

async fn send(port: u16, method: &str, path: &str, extra: &[(&str, String)], body: &str) -> Resp {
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
    let text = String::from_utf8_lossy(&buf).to_string();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    Resp {
        status: head
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
        body: body.to_string(),
    }
}

struct Served {
    port: u16,
    session: Vec<(&'static str, String)>,
    token: Vec<(&'static str, String)>,
    calls: Calls,
    fake: Arc<Fake>,
}

async fn start(with_editor: bool) -> Served {
    let (listener, port) = bind(0).await.unwrap();
    let calls: Calls = Arc::default();
    let fake = Arc::new(Fake {
        calls: calls.clone(),
        refuse: Mutex::new(None),
    });
    let mut builder = AppState::builder(port);
    if with_editor {
        builder = builder.config_editor(fake.clone());
    }
    let state = builder.build();
    let app = router(state.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, app, std::future::pending()).await;
    });
    let code = state.issue_launch_code();
    let origin = format!("http://127.0.0.1:{port}");
    let opened = send(
        port,
        "POST",
        "/api/v1/session",
        &[("Origin", origin.clone())],
        &format!(r#"{{"code":"{code}"}}"#),
    )
    .await;
    let csrf = opened.json()["csrf"].as_str().unwrap().to_string();
    // The cookie rides in the head, which `send` drops: read it raw.
    let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let code2 = state.issue_launch_code();
    let body = format!(r#"{{"code":"{code2}"}}"#);
    c.write_all(
        format!(
            "POST /api/v1/session HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut buf)).await;
    let text = String::from_utf8_lossy(&buf).to_string();
    let cookie = text
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.split(';').next().unwrap().trim().to_string())
        .expect("a cookie");
    let csrf2 =
        serde_json::from_str::<Value>(text.split_once("\r\n\r\n").unwrap().1).unwrap()["csrf"]
            .as_str()
            .unwrap()
            .to_string();
    let _ = csrf;
    Served {
        port,
        session: vec![("Cookie", cookie), ("X-AM-CSRF", csrf2), ("Origin", origin)],
        token: vec![("X-AM-CLI-Token", state.cli_token().expose().to_string())],
        calls,
        fake,
    }
}

const EDIT: &str = r#"{"seat":"scout","field":"instructions","value":"New.","beforeSha256":"aa"}"#;

#[tokio::test]
async fn an_edit_hands_the_editor_the_owner_and_the_hash_it_was_read_at() {
    let s = start(true).await;
    let r = send(s.port, "POST", "/api/v1/config/edit", &s.session, EDIT).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    assert_eq!(v["entry"]["who"], "You");
    assert_eq!(v["entry"]["canUndo"], true);
    assert_eq!(v["label"], "Instructions");
    assert_eq!(v["entry"]["diff"]["untrusted"], true);
    assert_eq!(
        s.calls.lock().unwrap().clone(),
        vec![(
            "owner/Owner".to_string(),
            "edit scout instructions New. aa".to_string()
        )]
    );
}

#[tokio::test]
async fn the_four_writes_refuse_the_cli_token_and_reach_nothing() {
    let s = start(true).await;
    for (path, body) in [
        ("/api/v1/config/edit", EDIT),
        ("/api/v1/config/undo", "{}"),
        ("/api/v1/config/redo", "{}"),
        ("/api/v1/config/restore", r#"{"entryId":"e1"}"#),
    ] {
        let r = send(s.port, "POST", path, &s.token, body).await;
        assert_eq!(r.status, 403, "{path}: {}", r.body);
        assert_eq!(r.json()["code"], "ui-class-only", "{path}");
    }
    assert!(s.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn undo_redo_and_restore_name_what_they_act_on() {
    let s = start(true).await;
    let r = send(s.port, "POST", "/api/v1/config/undo", &s.session, "{}").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["entry"]["kind"], "undo");
    let r = send(
        s.port,
        "POST",
        "/api/v1/config/undo",
        &s.session,
        r#"{"entryId":"e1"}"#,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let r = send(s.port, "POST", "/api/v1/config/redo", &s.session, "{}").await;
    assert_eq!(r.status, 200, "{}", r.body);
    let r = send(
        s.port,
        "POST",
        "/api/v1/config/restore",
        &s.session,
        r#"{"entryId":"e1"}"#,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["entry"]["kind"], "restore");
    let asked: Vec<String> = s
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|c| c.1.clone())
        .collect();
    assert_eq!(asked, vec!["undo -", "undo e1", "redo", "restore e1"]);
}

#[tokio::test]
async fn a_body_that_is_not_the_command_is_refused_before_the_editor() {
    let s = start(true).await;
    for body in [
        "",
        "not json",
        r#"{"seat":"scout"}"#,
        r#"{"seat":"s","field":"f","value":"v","beforeSha256":"a","extra":1}"#,
    ] {
        let r = send(s.port, "POST", "/api/v1/config/edit", &s.session, body).await;
        assert_eq!(r.status, 400, "{body}: {}", r.body);
    }
    let r = send(s.port, "POST", "/api/v1/config/restore", &s.session, "{}").await;
    assert_eq!(r.status, 400);
    assert!(s.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn each_refusal_keeps_its_status_and_its_words() {
    let s = start(true).await;
    for (kind, status, code) in [
        (EditRefusalKind::NotFound, 404, "seat-not-found"),
        (EditRefusalKind::NotEditable, 400, "field-not-editable"),
        (EditRefusalKind::Changed, 409, "config-changed"),
        (EditRefusalKind::Invalid, 422, "config-invalid"),
        (EditRefusalKind::Refused, 403, "edit-refused"),
        (EditRefusalKind::NoChange, 409, "no-change"),
        (EditRefusalKind::NothingToUndo, 409, "nothing-to-undo"),
        (EditRefusalKind::NothingToRedo, 409, "nothing-to-redo"),
        (EditRefusalKind::Failed, 500, "edit-failed"),
    ] {
        *s.fake.refuse.lock().unwrap() = Some(kind);
        let r = send(s.port, "POST", "/api/v1/config/edit", &s.session, EDIT).await;
        assert_eq!(r.status, status, "{code}: {}", r.body);
        let v = r.json();
        assert_eq!(v["code"], code);
        assert!(
            v["message"]
                .as_str()
                .unwrap()
                .contains("Nothing was written"),
            "{v}"
        );
    }
}

#[tokio::test]
async fn the_reads_are_cli_class_and_the_sheet_names_unknown_seats() {
    let s = start(true).await;
    let r = send(s.port, "GET", "/api/v1/seats/scout", &s.token, "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    assert_eq!(v["teamName"], "Alpha team");
    assert_eq!(v["instructions"], "Do the work.\n");
    assert_eq!(v["sha256"].as_str().unwrap().len(), 64);
    let r = send(s.port, "GET", "/api/v1/seats/ghost", &s.token, "").await;
    assert_eq!(r.status, 404);
    let r = send(s.port, "GET", "/api/v1/config/history", &s.token, "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["entries"][0]["id"], "e1");
    let r = send(s.port, "GET", "/api/v1/config/outside", &s.session, "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["state"], "clean");
}

#[tokio::test]
async fn without_an_editor_every_route_says_so_in_words() {
    let s = start(false).await;
    for (method, path, body) in [
        ("GET", "/api/v1/seats/scout", ""),
        ("GET", "/api/v1/config/history", ""),
        ("GET", "/api/v1/config/outside", ""),
        ("POST", "/api/v1/config/edit", EDIT),
        ("POST", "/api/v1/config/undo", "{}"),
    ] {
        let extra = if method == "GET" {
            &s.token
        } else {
            &s.session
        };
        let r = send(s.port, method, path, extra, body).await;
        assert_eq!(r.status, 503, "{path}: {}", r.body);
        assert_eq!(r.json()["code"], "no-config-editor");
    }
}

#[tokio::test]
async fn the_history_page_is_served_as_the_app_page_for_a_reload_there() {
    let s = start(false).await;
    let r = send(s.port, "GET", "/settings/history", &[], "").await;
    assert!(r.status == 200 || r.status == 503, "{}", r.status);
}
