//! Story 12.1 (AD-39): the Source routes the Connectors screens will use:
//! the list, a test that writes nothing and a load that answers with its
//! run at once. Written before the routes.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_api::{SourceDto, SourceTestDto, SourceTestPageDto};
use am_domain::BoxFuture;
use am_server::{AppState, SourceDesk, SourceRefusal, bind, router, serve_router};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

type Headers = Vec<(&'static str, String)>;

async fn call(port: u16, method: &str, path: &str, extra: &Headers) -> (u16, String) {
    let mut s = format!(
        "{method} {path} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n"
    );
    for (k, v) in extra {
        s.push_str(&format!("{k}: {v}\r\n"));
    }
    s.push_str("\r\n{}");
    let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    c.write_all(s.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut buf)).await;
    let text = String::from_utf8_lossy(&buf).to_string();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, format!("{head}\n{body}"))
}

fn json(answer: &str) -> serde_json::Value {
    serde_json::from_str(&answer[answer.find('{').unwrap()..]).unwrap()
}

#[derive(Default)]
struct Desk(Arc<Mutex<Vec<String>>>);

impl Desk {
    fn answer<T: Send + 'static>(
        &self,
        what: &str,
        id: String,
        ok: T,
    ) -> BoxFuture<Result<Option<T>, SourceRefusal>> {
        self.0.lock().unwrap().push(format!("{what} {id}"));
        Box::pin(async move {
            match id.as_str() {
                "listing" => Ok(Some(ok)),
                "inbox" => Err(SourceRefusal::Terminal("run it in a terminal".into())),
                "full" => Err(SourceRefusal::Refused("its limit of 2 a day".into())),
                _ => Ok(None),
            }
        })
    }
}

impl SourceDesk for Desk {
    fn list(&self) -> Result<Vec<SourceDto>, String> {
        Ok(vec![SourceDto {
            id: "listing".into(),
            connector: "http-reader".into(),
            owner_seat: "keeper".into(),
            table: Some("entries".into()),
            terms_checked: Some("2026-12-01".into()),
            last_load: None,
        }])
    }
    fn test(&self, id: String) -> BoxFuture<Result<Option<SourceTestDto>, SourceRefusal>> {
        let page = SourceTestPageDto {
            url: "https://docs.example.org/list".into(),
            outcome: "read".into(),
            why: None,
            rows: vec!["{\"ref\":\"e-1\"}".into()],
            total: 1,
            rejected: vec![],
        };
        self.answer("test", id, SourceTestDto { page, named: 1 })
    }
    fn load(&self, id: String) -> BoxFuture<Result<Option<String>, SourceRefusal>> {
        self.answer("load", id, "run-1".to_string())
    }
}

/// A served router and a session's headers.
async fn start(desk: Option<Arc<dyn SourceDesk>>) -> (u16, Headers) {
    let (listener, port) = bind(0).await.unwrap();
    let mut builder = AppState::builder(port);
    if let Some(desk) = desk {
        builder = builder.source_desk(desk);
    }
    let state = builder.build();
    let app = router(state.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, app, std::future::pending()).await;
    });
    let code = state.issue_launch_code();
    let origin = format!("http://127.0.0.1:{port}");
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let body = format!(r#"{{"code":"{code}"}}"#);
    s.write_all(
        format!(
            "POST /api/v1/session HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut buf)).await;
    let text = String::from_utf8_lossy(&buf).to_string();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let cookie = head
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.split(';').next().unwrap().trim().to_string())
        .expect("a cookie");
    let csrf = serde_json::from_str::<serde_json::Value>(body).unwrap()["csrf"]
        .as_str()
        .unwrap()
        .to_string();
    (
        port,
        vec![("Cookie", cookie), ("X-AM-CSRF", csrf), ("Origin", origin)],
    )
}

#[tokio::test]
async fn a_session_lists_tests_and_loads_a_source() {
    let desk = Desk::default();
    let asked = desk.0.clone();
    let (port, auth) = start(Some(Arc::new(desk))).await;
    let (status, answer) = call(port, "GET", "/api/v1/sources", &auth).await;
    assert_eq!(status, 200, "{answer}");
    let v = json(&answer);
    assert_eq!(v["sources"][0]["id"], "listing");
    assert_eq!(v["sources"][0]["ownerSeat"], "keeper");

    let (status, answer) = call(port, "POST", "/api/v1/sources/listing/test", &auth).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(json(&answer)["page"]["total"], 1);

    let (status, answer) = call(port, "POST", "/api/v1/sources/listing/load", &auth).await;
    assert_eq!(status, 202, "{answer}");
    assert_eq!(json(&answer)["runId"], "run-1");
    assert_eq!(*asked.lock().unwrap(), ["test listing", "load listing"]);
}

#[tokio::test]
async fn a_refusal_is_said_in_words() {
    let (port, auth) = start(Some(Arc::new(Desk::default()))).await;
    for verb in ["test", "load"] {
        let at = |id: &str| format!("/api/v1/sources/{id}/{verb}");
        assert_eq!(call(port, "POST", &at("nobody"), &auth).await.0, 404);
        let (status, answer) = call(port, "POST", &at("inbox"), &auth).await;
        assert_eq!(status, 403, "{answer}");
        assert_eq!(json(&answer)["code"], "terminal-required");
        let (status, answer) = call(port, "POST", &at("full"), &auth).await;
        assert_eq!(status, 409, "{answer}");
        assert!(answer.contains("its limit of 2 a day"), "{answer}");
    }
    let (port, auth) = start(None).await;
    assert_eq!(call(port, "GET", "/api/v1/sources", &auth).await.0, 503);
    assert_eq!(
        call(port, "POST", "/api/v1/sources/listing/load", &auth)
            .await
            .0,
        503
    );
}

/// A test and a load make requests to a website: a session's only.
#[tokio::test]
async fn nobody_without_a_session_starts_one() {
    let desk = Desk::default();
    let asked = desk.0.clone();
    let (port, auth) = start(Some(Arc::new(desk))).await;
    let no_csrf: Headers = auth
        .iter()
        .filter(|(k, _)| *k != "X-AM-CSRF")
        .cloned()
        .collect();
    for headers in [vec![], no_csrf] {
        for verb in ["test", "load"] {
            let path = format!("/api/v1/sources/listing/{verb}");
            let (status, answer) = call(port, "POST", &path, &headers).await;
            assert!([401, 403].contains(&status), "{answer}");
        }
    }
    assert!(asked.lock().unwrap().is_empty());
}
