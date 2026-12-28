//! Story 5.1 (R15, AD-14, AD-29): the embedded UI is served under a strict
//! CSP whose `connect-src` is the loopback origin only, and the Org route
//! reads the company name and teams from `GET /api/v1/org`. Written first.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use am_api::{GoalDto, GuidanceDto, HatDto, OrgDto, SeatDto, TeamDto};
use am_server::{AppState, OrgSource, bind, router, serve_router};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

struct Resp {
    status: u16,
    head: String,
    body: String,
}

impl Resp {
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

async fn get(port: u16, path: &str, extra: &[(&str, String)]) -> Resp {
    let mut s = format!("GET {path} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{port}\r\n");
    for (k, v) in extra {
        s.push_str(&format!("{k}: {v}\r\n"));
    }
    s.push_str("\r\n");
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

struct Fixed(Result<OrgDto, String>);

impl OrgSource for Fixed {
    fn org(&self) -> Result<OrgDto, String> {
        self.0.clone()
    }
}

fn sample() -> OrgDto {
    OrgDto {
        company: "Example Co".to_string(),
        teams: vec![
            TeamDto {
                id: "alpha".to_string(),
                name: "Alpha team".to_string(),
                description: Some("Does the first thing".to_string()),
                parent: None,
                seat_count: 3,
            },
            TeamDto {
                id: "beta".to_string(),
                name: "Beta team".to_string(),
                description: None,
                parent: Some("alpha".to_string()),
                seat_count: 1,
            },
        ],
        // Story 5.2: the seats the org chart draws.
        seats: vec![SeatDto {
            id: "scout".to_string(),
            name: "Scout".to_string(),
            role: "Analyst".to_string(),
            team: "alpha".to_string(),
            reports_to: None,
            human: false,
            account: Some("local-lmstudio".to_string()),
            model: Some("example-local".to_string()),
            tint: Some("steel".to_string()),
            step_keys: vec!["gather".to_string()],
        }],
        // Story 5.8: the hats, the goals and notes in force and the hash an
        // edit of them carries back.
        hats: vec![HatDto {
            id: "ceo".to_string(),
            name: "CEO".to_string(),
            seat: Some("scout".to_string()),
        }],
        goals: vec![GoalDto {
            id: "g1".to_string(),
            label: "Goal G1".to_string(),
            text: "Ship it.".to_string(),
            team: None,
            target: Some("40".to_string()),
            period: Some("quarter".to_string()),
            ends: Some("2027-03-31".to_string()),
        }],
        guidance: vec![GuidanceDto {
            id: "n1".to_string(),
            label: "Note N1".to_string(),
            text: "Keep it short.".to_string(),
            team: Some("alpha".to_string()),
            seat: None,
            days_left: Some(30),
        }],
        company_sha256: "ab".repeat(32),
    }
}

/// A served router; with `source`, the Org source; and a session's headers.
async fn start(source: Option<Arc<dyn OrgSource>>) -> (u16, Vec<(&'static str, String)>) {
    let (listener, port) = bind(0).await.unwrap();
    let mut builder = AppState::builder(port);
    if let Some(source) = source {
        builder = builder.org_source(source);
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

/// The page and its files carry one strict policy (D5): nothing but this
/// origin, no inline script or style, no remote font, image or script, and
/// `connect-src` the loopback origin only (the page's own and its socket).
fn strict_csp(port: u16) -> String {
    format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'none'; connect-src 'self' ws://127.0.0.1:{port} ws://localhost:{port}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; object-src 'none'"
    )
}

#[tokio::test]
async fn the_page_is_served_under_the_strict_csp() {
    let (port, _) = start(None).await;
    let r = get(port, "/", &[]).await;
    assert!(
        r.status == 200 || r.status == 503,
        "the page (or, with no build, the worded refusal): {}",
        r.head
    );
    assert_eq!(r.header("content-security-policy"), Some(strict_csp(port)));
    assert_eq!(
        r.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(r.header("referrer-policy").as_deref(), Some("no-referrer"));
    let csp = r.header("content-security-policy").unwrap();
    assert!(!csp.contains("unsafe-"), "{csp}");
    assert!(!csp.contains("http:") && !csp.contains("https:"), "{csp}");
}

#[tokio::test]
async fn an_unbuilt_page_says_how_to_build_it_and_a_built_one_is_the_vite_index() {
    let (port, _) = start(None).await;
    let r = get(port, "/", &[]).await;
    if r.status == 503 {
        let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(v["code"], "ui-not-built");
        assert!(v["fix"].as_str().unwrap().contains("just web-build"), "{v}");
    } else {
        assert!(
            r.header("content-type")
                .is_some_and(|t| t.starts_with("text/html")),
            "{}",
            r.head
        );
        assert!(r.body.contains("<div id=\"root\">"), "{}", r.body);
        assert!(
            !r.body.contains("<script>"),
            "no inline script under the strict CSP:\n{}",
            r.body
        );
    }
}

#[tokio::test]
async fn an_unknown_asset_is_the_not_found_envelope_with_the_page_headers() {
    let (port, _) = start(None).await;
    let r = get(port, "/assets/no-such-file.js", &[]).await;
    assert_eq!(r.status, 404, "{}", r.head);
    let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(v["code"], "not-found");
    // A path that climbs out of the folder is just another unknown name.
    let r = get(port, "/assets/..%2Findex.html", &[]).await;
    assert_eq!(r.status, 404, "{}", r.head);
}

#[tokio::test]
async fn the_org_route_refuses_in_words_without_a_project() {
    let (port, auth) = start(None).await;
    let r = get(port, "/api/v1/org", &auth).await;
    assert_eq!(r.status, 503, "{}", r.head);
    let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(v["code"], "no-org-source");
    assert!(v["message"].as_str().is_some_and(|m| !m.is_empty()));
}

#[tokio::test]
async fn the_org_route_needs_a_sign_in() {
    let source: Arc<dyn OrgSource> = Arc::new(Fixed(Ok(sample())));
    let (port, _) = start(Some(source)).await;
    let r = get(port, "/api/v1/org", &[]).await;
    assert_eq!(r.status, 401, "{}", r.head);
}

#[tokio::test]
async fn the_org_route_answers_in_camel_case() {
    let source: Arc<dyn OrgSource> = Arc::new(Fixed(Ok(sample())));
    let (port, auth) = start(Some(source)).await;
    let r = get(port, "/api/v1/org", &auth).await;
    assert_eq!(r.status, 200, "{}\n{}", r.head, r.body);
    let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(
        v,
        serde_json::json!({
            "company": "Example Co",
            "teams": [
                { "id": "alpha", "name": "Alpha team", "description": "Does the first thing", "parent": null, "seatCount": 3 },
                { "id": "beta", "name": "Beta team", "description": null, "parent": "alpha", "seatCount": 1 }
            ],
            "seats": [
                {
                    "id": "scout", "name": "Scout", "role": "Analyst", "team": "alpha",
                    "reportsTo": null, "human": false, "account": "local-lmstudio",
                    "model": "example-local", "tint": "steel", "stepKeys": ["gather"]
                }
            ],
            "hats": [{ "id": "ceo", "name": "CEO", "seat": "scout" }],
            "goals": [
                {
                    "id": "g1", "label": "Goal G1", "text": "Ship it.", "team": null,
                    "target": "40", "period": "quarter", "ends": "2027-03-31"
                }
            ],
            "guidance": [
                {
                    "id": "n1", "label": "Note N1", "text": "Keep it short.",
                    "team": "alpha", "seat": null, "daysLeft": 30
                }
            ],
            "companySha256": "ab".repeat(32)
        })
    );
}

#[tokio::test]
async fn an_unreadable_config_is_a_conflict_in_words() {
    // The loader's text can carry an absolute path (review round 1, D6: no
    // path in the response): the answer is generic and keeps the detail out.
    let detail = "/Users/someone/Projects/acme/company.yaml: not valid";
    let source: Arc<dyn OrgSource> = Arc::new(Fixed(Err(detail.to_string())));
    let (port, auth) = start(Some(source)).await;
    let r = get(port, "/api/v1/org", &auth).await;
    assert_eq!(r.status, 409, "{}", r.head);
    let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(v["code"], "config-unreadable");
    let message = v["message"].as_str().unwrap();
    assert!(message.contains("config"), "{v}");
    assert!(v["fix"].as_str().unwrap().contains("agentic validate"));
    for leaked in ["/Users", "Projects", "acme", "company.yaml", "not valid"] {
        assert!(
            !r.body.contains(leaked),
            "the body leaks {leaked}: {}",
            r.body
        );
    }
}
