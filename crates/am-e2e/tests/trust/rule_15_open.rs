//! RULE-15 trust test (epic 4 story 14; AD-13): `POST /api/v1/open`, which
//! `agentic open [--item <id>]` calls with the CLI token. The server issues
//! a fresh single-use launch code and hands the URL (code in the fragment)
//! to its browser launcher itself; the code is never returned to the
//! caller; one open per 10 s; each open, accepted or refused, is audited
//! (`browser.open`) without the code. Only the CLI token opens (a session
//! is refused); with no project the open cannot be audited, so nothing is
//! opened.
//!
//! What these tests pin (written first, before the route exists):
//!
//! ```text
//! am_server::BrowserLauncher: Send + Sync { fn launch(&self, url: &str) -> Result<(), String> }
//! AppStateBuilder::browser_launcher(self, Arc<dyn BrowserLauncher>) -> Self
//! POST /api/v1/open  CLI class, changes state; body {} | {"item": "<uuid>"}
//!   200 {"opened": true, "words": "..."}            (no code anywhere)
//!   403 cli-token-required (a session)
//!   400 item-invalid      (not a lowercase canonical UUID)
//!   404 item-not-found    (no such Inbox item)
//!   429 open-too-soon     (within 10 s of the last accepted open)
//!   409 no-project        (no project writer)
//! ```
//!
//! A fake launcher records each URL; the clock is am-testkit's FakeClock.
//! No network beyond 127.0.0.1; no browser is started.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/route_redaction.rs"]
mod route_redaction;

use std::sync::{Arc, Mutex};

use am_domain::{Clock, RuntimeLayout};
use am_server::{
    AppState, BrowserLauncher, FixtureRoute, RouteClass, bind, route_table, router_with_fixture,
    serve_router,
};
use am_store::{Reader, Store};
use am_testkit::FakeClock;
use server::{Resp, Rig, SESSION, T0, TOKEN_HEADER, envelope, secs};

const OPEN: &str = "/api/v1/open";

/// Records every URL it is asked to open; fails when told to.
#[derive(Default)]
struct FakeBrowser {
    urls: Mutex<Vec<String>>,
    fail: Mutex<bool>,
}

impl BrowserLauncher for FakeBrowser {
    fn launch(&self, url: &str) -> Result<(), String> {
        self.urls.lock().unwrap().push(url.to_string());
        if *self.fail.lock().unwrap() {
            Err("the test launcher failed".into())
        } else {
            Ok(())
        }
    }
}

impl FakeBrowser {
    fn urls(&self) -> Vec<String> {
        self.urls.lock().unwrap().clone()
    }
}

/// 3.2's rig with an open project whose writer the server holds, and the
/// fake browser as its launcher (`project: false`: neither).
async fn rig(project: bool) -> (Rig, Arc<FakeBrowser>) {
    let dir = tempfile::tempdir().unwrap();
    let clock = FakeClock::at(T0);
    let (listener, port) = bind(0).await.unwrap();
    let browser = Arc::new(FakeBrowser::default());
    let mut builder = AppState::builder(port)
        .clock(clock.clone() as Arc<dyn Clock>)
        .browser_launcher(browser.clone() as Arc<dyn BrowserLauncher>);
    let (store, runtime) = if project {
        let rt = dir.path().join("rt");
        std::fs::create_dir(&rt).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let layout = RuntimeLayout::at(rt);
        let store = Store::open(&layout.state_db()).unwrap();
        builder = builder
            .project_db(layout.state_db())
            .project_writer(store.writer());
        (Some(store), Some(layout))
    } else {
        (None, None)
    };
    let state = builder.build();
    let fixture = FixtureRoute::new();
    let router = router_with_fixture(state.clone(), fixture.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    (
        Rig {
            state,
            port,
            clock,
            fixture,
            store,
            runtime,
            dir,
        },
        browser,
    )
}

async fn open(rig: &Rig, body: &str) -> Resp {
    rig.send("POST", OPEN, &[(TOKEN_HEADER, rig.token())], body)
        .await
}

/// The launch code in a URL's fragment (`#code=<64 hex>[&item=<id>]`).
fn code_of(url: &str) -> String {
    let fragment = url.split_once('#').expect("a fragment").1;
    fragment
        .split('&')
        .find_map(|kv| kv.strip_prefix("code="))
        .expect("code= in the fragment")
        .to_string()
}

/// Every 64-hex word of `text` (a launch code's shape).
fn hex64_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_hexdigit())
        .filter(|w| w.len() == 64)
        .map(str::to_string)
        .collect()
}

fn opens(rig: &Rig) -> Vec<serde_json::Value> {
    let r: Reader = rig.store.as_ref().unwrap().reader().unwrap();
    let mut out = Vec::new();
    r.export_audit_jsonl(&mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|e| e["action"] == "browser.open")
        .collect()
}

#[test]
fn the_open_route_is_cli_class_and_changes_state() {
    let spec = route_table()
        .into_iter()
        .find(|r| r.path == OPEN)
        .expect("POST /api/v1/open is in the route table");
    assert_eq!(spec.method, "POST");
    assert_eq!(spec.class, RouteClass::CliClass);
    assert!(spec.changes_state);
}

/// The server launches the browser with a code that exchanges once; the
/// answer to the caller holds no code; the open is audited without it.
#[tokio::test]
async fn the_server_launches_the_browser_with_a_code_the_caller_never_sees() {
    let (rig, browser) = rig(true).await;
    let r = open(&rig, "{}").await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(v["opened"], true, "{}", r.body);
    assert!(
        v["words"].as_str().is_some_and(|w| !w.trim().is_empty()),
        "the answer says what happened in words: {}",
        r.body
    );
    let urls = browser.urls();
    assert_eq!(urls.len(), 1, "one launch: {urls:?}");
    let url = &urls[0];
    assert!(
        url.starts_with(&format!("http://127.0.0.1:{}/#code=", rig.port)),
        "the served origin with the code in the fragment: {url}"
    );
    let code = code_of(url);
    assert_eq!(hex64_words(&code), vec![code.clone()], "a 64-hex code");
    assert!(
        !r.text().contains(&code) && hex64_words(&r.text()).is_empty(),
        "the response holds no code:\n{}",
        r.text()
    );
    // The code exchanges once for a session, and never again.
    let first = rig.exchange(SESSION, &code).await;
    assert_eq!(first.status, 200, "{}", first.text());
    let again = rig.exchange(SESSION, &code).await;
    envelope(&again, 401, "launch-code-invalid");
    // Audited, without the code or the URL.
    let entries = opens(&rig);
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["outcome"], "ok", "{}", entries[0]);
    let text = entries[0].to_string();
    assert!(
        !text.contains(&code) && !text.contains("#code"),
        "the audit entry holds no code: {text}"
    );
}

/// A second open within 10 s is refused in words, launches nothing, and is
/// audited as refused; after 10 s the next one opens.
#[tokio::test]
async fn a_second_open_within_ten_seconds_is_refused() {
    let (rig, browser) = rig(true).await;
    assert_eq!(open(&rig, "{}").await.status, 200);
    rig.clock.advance(secs(9));
    let r = open(&rig, "{}").await;
    let e = envelope(&r, 429, "open-too-soon");
    assert!(
        e.message.contains("10 s"),
        "the reason names the limit: {}",
        e.message
    );
    assert_eq!(browser.urls().len(), 1, "the refused open launched nothing");
    let entries = opens(&rig);
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(entries[1]["outcome"], "refused", "{}", entries[1]);
    rig.clock.advance(secs(2));
    assert_eq!(open(&rig, "{}").await.status, 200, "after 10 s it opens");
    assert_eq!(browser.urls().len(), 2);
    assert_eq!(opens(&rig).len(), 3);
}

/// Only the CLI token opens: a browser session is refused, nothing launched.
#[tokio::test]
async fn a_session_cannot_open() {
    let (rig, browser) = rig(true).await;
    let s = rig.sign_in().await;
    let mut h = s.auth();
    h.push(("Origin", rig.origin()));
    let r = rig.send("POST", OPEN, &h, "{}").await;
    envelope(&r, 403, "cli-token-required");
    assert!(browser.urls().is_empty());
}

/// `--item`: a known Inbox item lands in the fragment; a malformed one is
/// 400 and an unknown one 404, neither launching anything.
#[tokio::test]
async fn an_item_lands_in_the_fragment_and_a_bad_one_is_refused() {
    let (rig, browser) = rig(true).await;
    let bad = open(&rig, r#"{"item":"../etc"}"#).await;
    envelope(&bad, 400, "item-invalid");
    let upper = open(&rig, r#"{"item":"0193A1B2-0000-7000-8000-000000000000"}"#).await;
    envelope(&upper, 400, "item-invalid");
    let unknown = open(&rig, r#"{"item":"0193a1b2-0000-7000-8000-000000000000"}"#).await;
    envelope(&unknown, 404, "item-not-found");
    let extra = open(&rig, r#"{"item":null,"url":"http://evil.example"}"#).await;
    envelope(&extra, 400, "bad-request");
    assert!(browser.urls().is_empty(), "nothing launched");

    let planted = route_redaction::plant(&rig);
    let r = open(&rig, &format!(r#"{{"item":"{}"}}"#, planted.item)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let urls = browser.urls();
    assert_eq!(urls.len(), 1);
    assert!(
        urls[0].ends_with(&format!("&item={}", planted.item)),
        "{}",
        urls[0]
    );
}

/// With no project the open cannot be audited, so nothing is launched.
#[tokio::test]
async fn with_no_project_nothing_is_opened() {
    let (rig, browser) = rig(false).await;
    let r = open(&rig, "{}").await;
    envelope(&r, 409, "no-project");
    assert!(browser.urls().is_empty());
}

/// `agentic open` itself (am-app's command, on this test process's run
/// file and token file): it prints the server's words and never a code;
/// within 10 s it is refused with exit 1; `--item` reaches the fragment.
#[tokio::test]
async fn the_open_command_prints_words_and_never_a_code() {
    let (rig, browser) = rig(true).await;
    let places = am_app::runtime::Places::under(
        &rig.dir.path().join("support"),
        &rig.dir.path().join("home"),
    );
    am_app::runtime::record_serving(&places.app_data, rig.port).unwrap();
    am_app::serving::write_cli_token(&places, std::process::id(), &rig.state.cli_token()).unwrap();
    let run = |args: Vec<String>| {
        let places = places.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let code = am_app::open_cli::open(
                    &args,
                    am_app::open_cli::OpenContext { places },
                    &mut out,
                    &mut err,
                );
                (
                    code,
                    String::from_utf8(out).unwrap(),
                    String::from_utf8(err).unwrap(),
                )
            })
            .await
            .unwrap()
        }
    };
    let (code, out, err) = run(vec![]).await;
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Asked your default browser"), "{out}");
    let code_sent = code_of(&browser.urls()[0]);
    assert!(
        !out.contains(&code_sent) && !err.contains(&code_sent),
        "the command never prints the code"
    );
    let (code, _, err) = run(vec![]).await;
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("10 s"), "{err}");
    rig.clock.advance(secs(11));
    let planted = route_redaction::plant(&rig);
    let (code, out, err) = run(vec!["--item".into(), planted.item.clone()]).await;
    assert_eq!(code, 0, "{out}{err}");
    assert!(browser.urls()[1].ends_with(&format!("&item={}", planted.item)));
}

/// Round 1, L5: a CLI token file holding anything but the token's
/// characters (a line break, a header) is refused; no request is sent.
#[tokio::test]
async fn a_token_file_with_control_characters_is_refused() {
    let (rig, browser) = rig(true).await;
    let places = am_app::runtime::Places::under(
        &rig.dir.path().join("support"),
        &rig.dir.path().join("home"),
    );
    am_app::runtime::record_serving(&places.app_data, rig.port).unwrap();
    am_app::serving::write_cli_token(&places, std::process::id(), &rig.state.cli_token()).unwrap();
    let file = places.user.cli_token(std::process::id());
    std::fs::write(&file, format!("{}\r\nX-Other: 1\n", rig.token())).unwrap();
    let (code, err) = tokio::task::spawn_blocking(move || {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::open_cli::open(
            &[],
            am_app::open_cli::OpenContext { places },
            &mut out,
            &mut err,
        );
        (code, String::from_utf8(err).unwrap())
    })
    .await
    .unwrap();
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("CLI token file"), "{err}");
    assert!(browser.urls().is_empty(), "no request reached the server");
    assert!(opens(&rig).is_empty(), "nothing audited: nothing was asked");
}

/// A launcher failure is said in words, and its code is taken back.
#[tokio::test]
async fn a_failed_launch_takes_the_code_back() {
    let (rig, browser) = rig(true).await;
    *browser.fail.lock().unwrap() = true;
    let r = open(&rig, "{}").await;
    envelope(&r, 502, "browser-not-opened");
    let code = code_of(&browser.urls()[0]);
    let x = rig.exchange(SESSION, &code).await;
    envelope(&x, 401, "launch-code-invalid");
    assert!(hex64_words(&r.text()).is_empty(), "{}", r.text());
}
