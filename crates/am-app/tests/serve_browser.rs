//! Story 5.1, review round 2 (owner check, 2026-12-21; AD-13, AD-47): what
//! `agentic serve` does about the browser. Without `--no-browser` it opens
//! the app in the owner's default browser signed in, with a fresh one-time
//! launch code in the URL fragment only; it says in words that it did, or why
//! it could not, and what to do instead; with `--no-browser` it opens nothing.
//! The browser is a fake opener (the port `am_server::BrowserLauncher`); no
//! real browser is started. Written first.
#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::Mutex;
use std::time::Duration;

use am_app::open_cli::{ServeBrowser, open_app_for_serve};
use am_server::{AppState, BrowserLauncher, bind, serve};

/// Records every URL it is asked to open; fails when told to.
#[derive(Default)]
struct FakeBrowser {
    urls: Mutex<Vec<String>>,
    fail: bool,
}

impl BrowserLauncher for FakeBrowser {
    fn launch(&self, url: &str) -> Result<(), String> {
        self.urls.lock().unwrap().push(url.to_string());
        if self.fail {
            Err("/usr/bin/open exited with exit status: 1".into())
        } else {
            Ok(())
        }
    }
}

/// A started server on a free port, and its state.
async fn started() -> (AppState, u16) {
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port).build();
    let served = state.clone();
    tokio::spawn(async move {
        let _ = serve(listener, served, std::future::pending::<()>()).await;
    });
    (state, port)
}

/// `POST /api/v1/session {code}` as the app's own page sends it (with its
/// Origin); `(status, body)`.
fn exchange(port: u16, code: &str) -> (u16, String) {
    let body = format!("{{\"code\":\"{code}\"}}");
    let mut s = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_secs(5),
    )
    .unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(
        s,
        "POST /api/v1/session HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).unwrap();
    let status = answer
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, answer)
}

/// The code of `http://127.0.0.1:<port>/#code=<code>`: only a fragment.
fn code_of(url: &str, port: u16) -> String {
    let prefix = format!("http://127.0.0.1:{port}/#code=");
    let code = url
        .strip_prefix(&prefix)
        .unwrap_or_else(|| panic!("the URL is not {prefix}<code>: {url}"));
    assert!(
        code.len() == 64
            && code
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "the code is 64 lowercase hex digits: {code}"
    );
    code.to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn serve_opens_the_browser_signed_in_with_the_code_in_the_fragment_only() {
    let (state, port) = started().await;
    let fake = FakeBrowser::default();

    let outcome = open_app_for_serve(&fake, &state, false);

    assert!(matches!(outcome, ServeBrowser::Opened), "{outcome:?}");
    let urls = fake.urls.lock().unwrap().clone();
    assert_eq!(urls.len(), 1, "one open: {urls:?}");
    let code = code_of(&urls[0], port);
    // The code is in the fragment and nowhere else in the URL.
    assert!(!urls[0].contains('?'), "no query: {}", urls[0]);
    assert_eq!(urls[0].matches(&code).count(), 1);
    // It says so, in words, and never prints the code.
    let lines = outcome.lines(port).join("\n");
    assert!(lines.contains("opened the app in your browser"), "{lines}");
    assert!(lines.contains("signed in"), "{lines}");
    assert!(!lines.contains(&code), "the code is never printed: {lines}");
    // The code really signs a browser in, once.
    let (status, answer) = tokio::task::spawn_blocking({
        let code = code.clone();
        move || exchange(port, &code)
    })
    .await
    .unwrap();
    assert_eq!(status, 200, "{answer}");
    assert!(answer.contains("\"csrf\""), "{answer}");
    let (again, _) = tokio::task::spawn_blocking(move || exchange(port, &code))
        .await
        .unwrap();
    assert_ne!(again, 200, "a launch code works once");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_browser_opens_nothing_and_says_what_to_do_instead() {
    let (state, port) = started().await;
    let fake = FakeBrowser::default();

    let outcome = open_app_for_serve(&fake, &state, true);

    assert!(matches!(outcome, ServeBrowser::Skipped), "{outcome:?}");
    assert!(fake.urls.lock().unwrap().is_empty(), "nothing was opened");
    let lines = outcome.lines(port).join("\n");
    assert!(lines.contains("--no-browser"), "{lines}");
    assert!(lines.contains("agentic open"), "{lines}");
    assert!(
        lines.contains(&format!("http://127.0.0.1:{port}/")),
        "{lines}"
    );
    assert!(lines.contains("pairing code"), "{lines}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_that_cannot_be_opened_is_said_and_its_code_is_taken_back() {
    let (state, port) = started().await;
    let fake = FakeBrowser {
        fail: true,
        ..FakeBrowser::default()
    };

    let outcome = open_app_for_serve(&fake, &state, false);

    assert!(matches!(outcome, ServeBrowser::Failed(_)), "{outcome:?}");
    let urls = fake.urls.lock().unwrap().clone();
    let code = code_of(&urls[0], port);
    let lines = outcome.lines(port).join("\n");
    assert!(lines.contains("could not open your browser"), "{lines}");
    assert!(lines.contains("/usr/bin/open exited"), "{lines}");
    assert!(lines.contains("agentic open"), "{lines}");
    assert!(lines.contains("pairing code"), "{lines}");
    assert!(!lines.contains(&code), "the code is never printed: {lines}");
    // The code was never delivered, so it is taken back (AD-13).
    let (status, _) = tokio::task::spawn_blocking(move || exchange(port, &code))
        .await
        .unwrap();
    assert_ne!(status, 200, "an undelivered launch code is void");
}
