//! Story 3.2 (AD-15): every route is declared once, in one table, with its
//! class (`Page`, `Exchange`, `UiClass`, `CliClass`) and whether it changes
//! state. This test fails if the router serves a path the table does not
//! hold, if a table entry is not served, or if a state-changing route
//! accepts GET or HEAD. Today's `/api/v1` routes are `health`, `runs`,
//! `runs/{id}` and `events` (all CLI class, reads) plus the `session` and
//! `pair` exchanges; the UI-class fixture route exists only when a test
//! builds the router with `router_with_fixture`. Written first. Story 3.4
//! adds the Inbox: `inbox` and `inbox/{id}` (CLI class, reads) and
//! `inbox/{id}/resolve` (UI class, POST). Story 4.1 adds the run start
//! `POST runs` (CLI class, changes state) and `schedules` (CLI class, a
//! read); its Q8 addendum adds `notices` (CLI class, a read). Story 4.3
//! adds `schedules/{id}/pause` and `schedules/{id}/resume` (CLI class,
//! POST). Story 4.33a adds `inbox/{id}/repropose` (UI class, POST); 4.33b adds
//! `inbox/{id}/undo-apply` and `inbox/{id}/own-edit` (UI class, POST).
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::time::Duration;

use am_server::{
    AppState, FixtureRoute, RouteClass, RouteSpec, bind, route_table, router_with_fixture,
    serve_router,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const METHODS: [&str; 6] = ["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH"];

fn spec(method: &str, path: &str, class: RouteClass, changes_state: bool) -> RouteSpec {
    RouteSpec {
        method: method.to_string(),
        path: path.to_string(),
        class,
        changes_state,
    }
}

/// The shipped table, exactly.
fn expected() -> Vec<RouteSpec> {
    vec![
        spec("GET", "/", RouteClass::Page, false),
        // Story 5.1: the built UI's hashed files (the spike's `/app.js`
        // went with the spike page).
        spec("GET", "/assets/{file}", RouteClass::Page, false),
        // Story 5.20: the held-project page, the same built page (the UI
        // routes to it; a reload there keeps the address).
        spec("GET", "/hold", RouteClass::Page, false),
        spec("POST", "/api/v1/session", RouteClass::Exchange, true),
        spec("POST", "/api/v1/pair", RouteClass::Exchange, true),
        spec("GET", "/api/v1/health", RouteClass::CliClass, false),
        spec("GET", "/api/v1/runs", RouteClass::CliClass, false),
        // Story 4.1 (owner answer 5): the run start, a CLI-class Human
        // route with an idempotency key, changes state.
        spec("POST", "/api/v1/runs", RouteClass::CliClass, true),
        // Story 4.1 (R1): the schedules, read back in words.
        spec("GET", "/api/v1/schedules", RouteClass::CliClass, false),
        // Story 4.3: a person pauses or resumes one schedule (CLI class,
        // changes state; the Human actor is the owner).
        spec(
            "POST",
            "/api/v1/schedules/{id}/pause",
            RouteClass::CliClass,
            true,
        ),
        spec(
            "POST",
            "/api/v1/schedules/{id}/resume",
            RouteClass::CliClass,
            true,
        ),
        // Story 4.4 (R6, AD-20): Stop everything and its release (the
        // release handler refuses the CLI token in words).
        spec("POST", "/api/v1/stop", RouteClass::CliClass, true),
        // Story 5.6: whether the stop holds and what it would end, and the
        // Costs view's sums, two reads.
        spec("GET", "/api/v1/stop", RouteClass::CliClass, false),
        spec("GET", "/api/v1/costs", RouteClass::CliClass, false),
        spec("POST", "/api/v1/stop/release", RouteClass::CliClass, true),
        // Story 4.1 Q8 addendum: open notices (not tied to a run), a read.
        spec("GET", "/api/v1/notices", RouteClass::CliClass, false),
        // Story 4.2 (AD-9): the caps' meters and 80% alerts, a read.
        spec("GET", "/api/v1/budgets", RouteClass::CliClass, false),
        // Story 5.7: the Workflows page, and the list with each workflow's
        // estimate and last run, a read.
        spec("GET", "/workflows", RouteClass::Page, false),
        spec("GET", "/api/v1/workflows", RouteClass::CliClass, false),
        // Story 5.1: the company name and teams the Org route lists, a read.
        spec("GET", "/api/v1/org", RouteClass::CliClass, false),
        // Story 4.32 (AD-39): a Source's drop-folder status, a read; the
        // held-file release, refused to every caller in its handler.
        spec(
            "GET",
            "/api/v1/sources/{id}/status",
            RouteClass::CliClass,
            false,
        ),
        spec(
            "POST",
            "/api/v1/sources/{id}/retry-held",
            RouteClass::CliClass,
            true,
        ),
        // Story 12.1 (AD-39): the project's Sources, a read; a test and a
        // load, which make requests to a website, by a session only.
        spec("GET", "/api/v1/sources", RouteClass::CliClass, false),
        spec(
            "POST",
            "/api/v1/sources/{id}/test",
            RouteClass::UiClass,
            true,
        ),
        spec(
            "POST",
            "/api/v1/sources/{id}/load",
            RouteClass::UiClass,
            true,
        ),
        spec("GET", "/api/v1/runs/{id}", RouteClass::CliClass, false),
        spec("GET", "/api/v1/events", RouteClass::CliClass, false),
        // Story 3.17: the lineage of an output, computed from the journal.
        spec(
            "GET",
            "/api/v1/lineage/{kind}/{id}",
            RouteClass::CliClass,
            false,
        ),
        // Story 3.4: the Inbox reads are CLI class; the resolve is UI class
        // (Question 4, an owner-approved deviation from the ticket's "CLI
        // class", 2026-11-24) and changes state.
        spec("GET", "/api/v1/inbox", RouteClass::CliClass, false),
        spec("GET", "/api/v1/inbox/{id}", RouteClass::CliClass, false),
        spec(
            "POST",
            "/api/v1/inbox/{id}/resolve",
            RouteClass::UiClass,
            true,
        ),
        spec(
            "POST",
            "/api/v1/inbox/{id}/repropose",
            RouteClass::UiClass,
            true,
        ),
        spec(
            "POST",
            "/api/v1/inbox/{id}/undo-apply",
            RouteClass::UiClass,
            true,
        ),
        spec(
            "POST",
            "/api/v1/inbox/{id}/own-edit",
            RouteClass::UiClass,
            true,
        ),
        // Story 4.18a (AD-15, AD-16): a person's Reload is UI-class and
        // changes state; the hold is read by the CLI too.
        spec("POST", "/api/v1/config/reload", RouteClass::UiClass, true),
        spec("GET", "/api/v1/config/hold", RouteClass::CliClass, false),
        // Story 5.33 (AD-7, AD-15): the files waiting for a config update are
        // read by the CLI too; only a person at the window accepts them.
        spec("GET", "/api/v1/config/updates", RouteClass::CliClass, false),
        spec("POST", "/api/v1/config/update", RouteClass::UiClass, true),
        // Story 4.11b (AD-15, AD-16, AD-38): import Proposals are read by
        // the CLI too; applying one is UI-class and changes state.
        spec("GET", "/api/v1/imports", RouteClass::CliClass, false),
        spec(
            "POST",
            "/api/v1/imports/{id}/apply",
            RouteClass::UiClass,
            true,
        ),
        // Story 5.11 (AD-13, AD-15, AD-38): a person opens a zip in the
        // window, which records an import Proposal, and reads its review;
        // neither is the CLI token's.
        spec(
            "POST",
            "/api/v1/imports/zip/{name}",
            RouteClass::UiClass,
            true,
        ),
        spec("GET", "/api/v1/imports/{id}", RouteClass::UiClass, false),
        // Story 4.14: `agentic open`, the CLI token only.
        spec("POST", "/api/v1/open", RouteClass::CliClass, true),
        // Story 5.3 (R4, AD-15): the seat sheet and Settings › History.
        // The sheet, History and the outside-change state are reads; every
        // write is a person's, UI class, and changes state.
        spec("GET", "/settings/history", RouteClass::Page, false),
        spec("GET", "/api/v1/seats/{id}", RouteClass::CliClass, false),
        spec("GET", "/api/v1/config/history", RouteClass::CliClass, false),
        spec("GET", "/api/v1/config/outside", RouteClass::CliClass, false),
        spec("POST", "/api/v1/config/edit", RouteClass::UiClass, true),
        spec("POST", "/api/v1/config/undo", RouteClass::UiClass, true),
        spec("POST", "/api/v1/config/redo", RouteClass::UiClass, true),
        spec("POST", "/api/v1/config/restore", RouteClass::UiClass, true),
        // Story 5.8 (R7, R8, AD-15): a CEO goal and a guidance note are a
        // person's edits of company.yaml.
        spec("POST", "/api/v1/config/goal", RouteClass::UiClass, true),
        spec("POST", "/api/v1/config/guidance", RouteClass::UiClass, true),
        // Story 5.5a (AD-15, AD-17): Models & Costs and its Accounts. The
        // read's class is the builder's to settle (UI class if the table
        // takes a UI-class read, else CLI class with the masked key left
        // out; accounts_api.rs holds both to that).
        spec("GET", "/models", RouteClass::Page, false),
        spec("GET", "/api/v1/accounts", accounts_read_class(), false),
        spec("POST", "/api/v1/accounts/add", RouteClass::UiClass, true),
        spec("POST", "/api/v1/accounts/remove", RouteClass::UiClass, true),
        // Story 5.21 (AD-15 *Key replacement*): a person replaces an
        // Account's key from its card.
        spec(
            "POST",
            "/api/v1/accounts/replace-key",
            RouteClass::UiClass,
            true,
        ),
        // Story 5.5b (AD-15 *Change*, *Migrate*): a person changes or
        // confirms an Account, or moves the open project's old file.
        spec("POST", "/api/v1/accounts/change", RouteClass::UiClass, true),
        spec(
            "POST",
            "/api/v1/accounts/migrate",
            RouteClass::UiClass,
            true,
        ),
        // Story 5.24: one keyless Account's card once its server was asked
        // for its models. A path of its own: `add` and `change` are Account
        // ids too.
        spec(
            "GET",
            "/api/v1/accounts/{id}/health",
            RouteClass::UiClass,
            false,
        ),
        // Story 5.4: the seat's Model picker, its change (a widening pick
        // takes a second, confirmed call) and "Test this model". The read
        // asks local servers and shows Accounts, so it is UI class too.
        spec(
            "GET",
            "/api/v1/seats/{id}/models",
            RouteClass::UiClass,
            false,
        ),
        spec(
            "POST",
            "/api/v1/seats/{id}/model",
            RouteClass::UiClass,
            true,
        ),
        spec(
            "POST",
            "/api/v1/seats/{id}/test-model",
            RouteClass::UiClass,
            true,
        ),
        // Story 5.9 (AD-15): what the seat can touch, and a person's changes
        // to its tools, hosts and caps (one that widens takes a second,
        // confirmed call). The read names Accounts, so it is UI class too.
        spec(
            "GET",
            "/api/v1/seats/{id}/access",
            RouteClass::UiClass,
            false,
        ),
        spec(
            "POST",
            "/api/v1/seats/{id}/access",
            RouteClass::UiClass,
            true,
        ),
        // Story 5.17 (AD-30, AD-35): a person adds a reference file, and
        // pastes links into a drop folder the seat owns.
        spec(
            "POST",
            "/api/v1/seats/{id}/reference/{name}",
            RouteClass::UiClass,
            true,
        ),
        spec(
            "POST",
            "/api/v1/seats/{id}/links",
            RouteClass::UiClass,
            true,
        ),
        // Story 5.10 (AD-15): the org chart's changes are a person's (one
        // that widens takes a second, confirmed call), with the three reads
        // its popover and its Remove dialog need.
        spec("GET", "/api/v1/roles", RouteClass::UiClass, false),
        spec(
            "GET",
            "/api/v1/roles/{id}/models",
            RouteClass::UiClass,
            false,
        ),
        spec(
            "GET",
            "/api/v1/seats/{id}/removal",
            RouteClass::UiClass,
            false,
        ),
        spec("POST", "/api/v1/org/change", RouteClass::UiClass, true),
        // Story 5.16 (AD-32): whether a project is open, for the CLI too;
        // the first-run wizard is the page's alone, and its create and its
        // step change state.
        spec("GET", "/api/v1/status", RouteClass::CliClass, false),
        spec("GET", "/api/v1/wizard", RouteClass::UiClass, false),
        spec("POST", "/api/v1/wizard/company", RouteClass::UiClass, true),
        spec("POST", "/api/v1/wizard/complete", RouteClass::UiClass, true),
        // Story 5.19 (AD-15, AD-32): the decisions of a folder that stays
        // closed, and the open report's .gitignore line, are the page's alone.
        spec("POST", "/api/v1/project/check", RouteClass::UiClass, true),
        spec("POST", "/api/v1/project/decide", RouteClass::UiClass, true),
        spec("GET", "/api/v1/project/ignore", RouteClass::UiClass, false),
        spec("POST", "/api/v1/project/ignore", RouteClass::UiClass, true),
    ]
}

/// The class the table gives the Accounts read: UI or CLI, nothing else.
fn accounts_read_class() -> RouteClass {
    let declared = route_table()
        .into_iter()
        .find(|s| s.method == "GET" && s.path == "/api/v1/accounts")
        .map(|s| s.class);
    match declared {
        Some(RouteClass::CliClass) => RouteClass::CliClass,
        _ => RouteClass::UiClass,
    }
}

fn key(s: &RouteSpec) -> (String, String) {
    (s.method.clone(), s.path.clone())
}

struct Resp {
    status: u16,
    head: String,
    body: String,
}

async fn send(port: u16, method: &str, path: &str, headers: &[(&str, String)], body: &str) -> Resp {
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

/// The error envelope's `code` (AD-14), asserting the shape.
fn code_of(r: &Resp) -> String {
    let v: serde_json::Value = serde_json::from_str(&r.body).unwrap_or_else(|e| {
        panic!(
            "an error is the JSON envelope ({e}):\n{}\n\n{}",
            r.head, r.body
        )
    });
    let obj = v.as_object().expect("an object");
    for k in obj.keys() {
        assert!(
            ["code", "message", "fix", "details"].contains(&k.as_str()),
            "unexpected field {k}: {}",
            r.body
        );
    }
    assert!(v["message"].as_str().is_some_and(|m| !m.is_empty()));
    v["code"].as_str().expect("a code").to_string()
}

/// A served router with the fixture route, and a session's headers
/// (cookie, CSRF, the served Origin).
async fn start() -> (u16, Vec<(&'static str, String)>) {
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::new(port);
    let router = router_with_fixture(state.clone(), FixtureRoute::new());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    let code = state.issue_launch_code();
    let origin = format!("http://127.0.0.1:{port}");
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
    let csrf = serde_json::from_str::<serde_json::Value>(&r.body).unwrap()["csrf"]
        .as_str()
        .unwrap()
        .to_string();
    (
        port,
        vec![("Cookie", cookie), ("X-AM-CSRF", csrf), ("Origin", origin)],
    )
}

/// A concrete path for a table path (`{id}` filled).
fn concrete(path: &str) -> String {
    path.replace("{id}", "0190f5a8-0000-7000-8000-000000000000")
        .replace("{file}", "index-0000.js")
}

/// The table holds today's routes exactly, each once; the fixture route
/// is UI class, changes state and is not in the shipped table.
#[test]
fn the_table_holds_exactly_the_shipped_routes() {
    let table = route_table();
    let keys: Vec<(String, String)> = table.iter().map(key).collect();
    let unique: BTreeSet<_> = keys.iter().cloned().collect();
    assert_eq!(unique.len(), keys.len(), "a route declared twice: {keys:?}");
    let want: BTreeSet<_> = expected().iter().map(key).collect();
    assert_eq!(unique, want);
    for s in expected() {
        let got = table.iter().find(|t| key(t) == key(&s)).unwrap();
        assert_eq!(got, &s);
    }
    let fixture = FixtureRoute::spec();
    assert_eq!(
        fixture,
        spec("POST", "/api/v1/fixture", RouteClass::UiClass, true)
    );
    assert!(
        !table.iter().any(|t| key(t) == key(&fixture)),
        "the fixture route never ships"
    );
}

/// No state-changing route accepts GET or HEAD, in the table and on the
/// wire (405 `method-not-allowed`, with a full session).
#[tokio::test]
async fn no_state_changing_route_accepts_get_or_head() {
    let mut all = route_table();
    all.push(FixtureRoute::spec());
    for s in &all {
        if s.changes_state {
            assert!(
                s.method != "GET" && s.method != "HEAD",
                "state-changing route on {}: {s:?}",
                s.method
            );
            assert!(
                ["POST", "PUT", "DELETE"].contains(&s.method.as_str()),
                "{s:?}"
            );
        }
    }
    let (port, auth) = start().await;
    // Story 4.1 (plan owner, 2026-12-12: test realigned to the pinned route
    // table): `POST /api/v1/runs` shares its path with the read route `GET
    // /api/v1/runs`, so GET and HEAD on that path are the read route's and
    // are checked by the read routes' rules; every other change route's
    // path still answers 405.
    let read_paths: Vec<&str> = all
        .iter()
        .filter(|s| !s.changes_state && s.method == "GET")
        .map(|s| s.path.as_str())
        .collect();
    let shared: Vec<&str> = all
        .iter()
        .filter(|s| s.changes_state && read_paths.contains(&s.path.as_str()))
        .map(|s| s.path.as_str())
        .collect();
    assert_eq!(
        shared,
        // Story 5.6 (DR-248): `GET /api/v1/stop` reads what a stop would end.
        // Story 5.19: and `/project/ignore` whether git could take the marker.
        // Story 5.9: and `/seats/{id}/access` what a seat has and can touch.
        vec![
            "/api/v1/runs",
            "/api/v1/stop",
            "/api/v1/seats/{id}/access",
            "/api/v1/project/ignore"
        ],
        "only the run start, the stop, a seat's access and the ignore line share a path"
    );
    for s in all
        .iter()
        .filter(|s| s.changes_state && !read_paths.contains(&s.path.as_str()))
    {
        let path = concrete(&s.path);
        let r = send(port, "GET", &path, &auth, "").await;
        assert_eq!(r.status, 405, "GET {path}:\n{}\n{}", r.head, r.body);
        assert_eq!(code_of(&r), "method-not-allowed");
        let r = send(port, "HEAD", &path, &auth, "").await;
        assert_eq!(r.status, 405, "HEAD {path}:\n{}", r.head);
    }
}

/// Every served route is in the table: each table entry answers its
/// method (not 404 or 405); every other method on a table path is 405;
/// paths the table does not hold, likely ones included, are 404
/// `not-found`; every error is the envelope.
#[tokio::test]
async fn every_served_route_is_in_the_table() {
    let mut all = route_table();
    all.push(FixtureRoute::spec());
    let (port, auth) = start().await;
    let paths: BTreeSet<String> = all.iter().map(|s| s.path.clone()).collect();
    for path in &paths {
        let declared: Vec<&RouteSpec> = all.iter().filter(|s| &s.path == path).collect();
        for m in METHODS {
            let is_declared = declared.iter().any(|s| s.method == m)
                // HEAD answers where GET is declared on a read.
                || (m == "HEAD" && declared.iter().any(|s| s.method == "GET" && !s.changes_state));
            let r = send(port, m, &concrete(path), &auth, "{}").await;
            if is_declared && path.starts_with("/assets/") && r.status == 404 {
                // Story 5.1: no such built file (the UI is not built here):
                // the route answered, with the envelope.
                if m != "HEAD" {
                    assert_eq!(code_of(&r), "not-found");
                }
            } else if is_declared {
                assert!(
                    r.status != 404 && r.status != 405,
                    "{m} {path} is in the table but answered {}:\n{}",
                    r.status,
                    r.head
                );
            } else {
                assert_eq!(r.status, 405, "{m} {path} is not declared:\n{}", r.head);
                if m != "HEAD" {
                    assert_eq!(code_of(&r), "method-not-allowed");
                }
            }
            if r.status >= 400 && m != "HEAD" {
                code_of(&r);
            }
        }
    }
    for path in [
        "/index.html",
        "/api",
        "/api/v1",
        "/api/v1/",
        "/api/v1/token",
        "/api/v1/cli-token",
        "/api/v1/pairing",
        "/api/v1/pairing-code",
        "/api/v1/pair/new",
        "/api/v1/launch",
        "/api/v1/launch-code",
        "/api/v1/sessions",
        "/api/v1/run",
        "/api/v1/runs/x/steps",
        "/api/v1/steps",
        "/api/v1/event",
        "/api/v1/debug",
        "/api/v1/test",
        "/api/v2/runs",
        "/api/v1/no-such-route",
    ] {
        for m in ["GET", "POST"] {
            let r = send(port, m, path, &auth, "{}").await;
            assert_eq!(
                r.status, 404,
                "{m} {path} is served but not in the table:\n{}",
                r.head
            );
            assert_eq!(code_of(&r), "not-found");
        }
    }
}

/// The shipped router has no fixture route: built with `AppState::new`,
/// the fixture path is 404.
#[tokio::test]
async fn the_shipped_router_has_no_fixture_route() {
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::new(port);
    let st = state.clone();
    tokio::spawn(async move {
        let _ = am_server::serve(listener, st, std::future::pending()).await;
    });
    let origin = format!("http://127.0.0.1:{port}");
    let r = send(port, "POST", "/api/v1/fixture", &[("Origin", origin)], "{}").await;
    assert_eq!(r.status, 404, "{}", r.head);
    assert_eq!(code_of(&r), "not-found");
}
