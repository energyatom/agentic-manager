//! `agentic open [--item <id>]` (epic 4 story 14; AD-13): asks the running
//! `agentic serve` (found through its run file, `<app data>/serving/<pid>`)
//! with its CLI token to open the app in the default browser, landing on
//! the Inbox item when given. The server launches the browser itself with a
//! fresh launch code; that code never reaches this command, which prints
//! only the server's words.
//!
//! The request is one plain HTTP/1.1 POST to `127.0.0.1:<port>` over a
//! loopback socket: the CLI talking to its own server, not egress (am-net's
//! client refuses the app's own ports by design, AD-12), so no HTTP client
//! is built here.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

use crate::runtime::Places;

const USAGE: &str = "usage: agentic open [--item <Inbox item id>]";
const TOKEN_HEADER: &str = "X-AM-CLI-Token";
const ROUTE: &str = "/api/v1/open";
/// The bound on connecting, writing and reading.
const TIMEOUT: Duration = Duration::from_secs(10);
/// The most of the answer read.
const MAX_ANSWER: u64 = 64 * 1024;

const EXIT_OK: i32 = 0;
const EXIT_REFUSED: i32 = 1;
const EXIT_USAGE: i32 = 2;

/// What the command is given.
pub struct OpenContext {
    pub places: Places,
}

/// A lowercase canonical UUID (`8-4-4-4-12` hex digits).
fn is_item_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
        })
}

fn parse(args: &[String]) -> Result<Option<String>, String> {
    let mut item = None;
    let mut words = args.iter();
    while let Some(w) = words.next() {
        match w.as_str() {
            "--item" => match words.next() {
                Some(id) if is_item_id(id) => {
                    if item.replace(id.clone()).is_some() {
                        return Err("--item is given twice".into());
                    }
                }
                Some(_) => {
                    return Err(
                        "--item takes an Inbox item id (a lowercase UUID, as `agentic gate` lists it)"
                            .into(),
                    );
                }
                None => return Err("--item needs an Inbox item id".into()),
            },
            other => return Err(crate::run::unknown_option(other, &["--item"])),
        }
    }
    Ok(item)
}

/// `agentic open [--item <id>]`; the exit code (0 opened, 1 refused, 2
/// usage).
pub fn open(args: &[String], ctx: OpenContext, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    // `agentic` hands both writers through the redaction layer (AD-17).
    let item = match parse(args) {
        Ok(item) => item,
        Err(why) => {
            let _ = writeln!(err, "{USAGE}");
            let _ = writeln!(err, "agentic: {why}");
            return EXIT_USAGE;
        }
    };
    let servers = crate::runtime::running_servers(&ctx.places.app_data);
    let (pid, port) = match servers.as_slice() {
        [] => {
            let _ = writeln!(
                err,
                "agentic: no agentic server is running on this Mac; start one with `agentic serve --project <folder>`, or install the login service with `agentic service install --project <folder>`"
            );
            // Round 2 (owner check): where it looked, so a server started
            // under another HOME is easy to tell from none running.
            let _ = writeln!(
                err,
                "agentic: looked for a running server in {} (a server started under another HOME is not found here)",
                ctx.places.user.serving_dir().display()
            );
            return EXIT_REFUSED;
        }
        [one] => *one,
        many => {
            let list: Vec<String> = many
                .iter()
                .map(|(pid, port)| format!("pid {pid} on port {port}"))
                .collect();
            let _ = writeln!(
                err,
                "agentic: more than one agentic server is running ({}); stop all but the one to open, then run `agentic open` again; nothing was opened",
                list.join(", ")
            );
            return EXIT_REFUSED;
        }
    };
    let token_file = ctx.places.user.cli_token(pid);
    // Only hex digits (the token's shape) reach the header: a file holding
    // a line break or another character is refused, nothing sent.
    let token = match std::fs::read_to_string(&token_file) {
        Ok(t) if !t.trim().is_empty() && t.trim().bytes().all(|b| b.is_ascii_hexdigit()) => {
            t.trim().to_string()
        }
        Ok(t) if !t.trim().is_empty() => {
            let _ = writeln!(
                err,
                "agentic: the server's CLI token file {} holds something other than a token; restart the server, then run `agentic open` again; nothing was sent",
                token_file.display()
            );
            return EXIT_REFUSED;
        }
        _ => {
            let _ = writeln!(
                err,
                "agentic: the server (pid {pid}) has no CLI token file at {}; restart it, then run `agentic open` again",
                token_file.display()
            );
            return EXIT_REFUSED;
        }
    };
    let body = match &item {
        Some(id) => format!("{{\"item\":\"{id}\"}}"),
        None => "{}".to_string(),
    };
    let (status, answer) = match post(port, &token, &body) {
        Ok(r) => r,
        Err(why) => {
            let _ = writeln!(
                err,
                "agentic: cannot reach the server on 127.0.0.1:{port} (pid {pid}): {why}"
            );
            return EXIT_REFUSED;
        }
    };
    let v: serde_json::Value = serde_json::from_str(&answer).unwrap_or(serde_json::Value::Null);
    if status == 200 && v["opened"] == true {
        let words = v["words"]
            .as_str()
            .unwrap_or("The browser was asked to open the app.");
        let _ = writeln!(out, "agentic: {words}");
        return EXIT_OK;
    }
    let message = v["message"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| format!("the server answered {status}"));
    let _ = writeln!(err, "agentic: {message}");
    if let Some(fix) = v["fix"].as_str() {
        let _ = writeln!(err, "agentic: {fix}");
    }
    EXIT_REFUSED
}

/// What `agentic serve` did about the browser at start (story 5.1, round 2,
/// owner check): it opens the app in the default browser, signed in, unless
/// `--no-browser`; the owner is told which, and what to do when it did not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServeBrowser {
    /// The browser was asked to open the app with a one-time launch code.
    Opened,
    /// `--no-browser`: nothing was opened and no launch code was issued.
    Skipped,
    /// The opener failed (its words); the unused code was taken back.
    Failed(String),
}

/// `agentic serve`'s browser step: opens the app through `launcher` unless
/// `no_browser`. The launch code goes only to the launcher, in the URL's
/// fragment ([`am_server::AppState::open_in_browser`]); it is never returned
/// or printed here.
pub fn open_app_for_serve(
    launcher: &dyn am_server::BrowserLauncher,
    state: &am_server::AppState,
    no_browser: bool,
) -> ServeBrowser {
    if no_browser {
        return ServeBrowser::Skipped;
    }
    match state.open_in_browser(launcher) {
        Ok(()) => ServeBrowser::Opened,
        Err(why) => ServeBrowser::Failed(why),
    }
}

impl ServeBrowser {
    /// The lines `agentic serve` prints, for the server on `port`.
    pub fn lines(&self, port: u16) -> Vec<String> {
        let by_hand = format!(
            "agentic: to sign in yourself, run `agentic open`, or open http://127.0.0.1:{port}/ and type the pairing code from this terminal"
        );
        match self {
            ServeBrowser::Opened => vec![
                "agentic: opened the app in your browser, signed in (its one-time code goes to the browser only, never to this terminal)".into(),
            ],
            ServeBrowser::Skipped => vec![format!(
                "agentic: not opening a browser (--no-browser); {}",
                by_hand.trim_start_matches("agentic: ")
            )],
            ServeBrowser::Failed(why) => vec![
                format!("agentic: could not open your browser: {why}"),
                by_hand,
            ],
        }
    }
}

/// The server side's browser launcher (AD-47 adapter): on macOS the OS's
/// `/usr/bin/open` with the URL as its one argument; elsewhere "not
/// supported on this platform yet".
pub struct SystemBrowser;

impl am_server::BrowserLauncher for SystemBrowser {
    #[cfg(target_os = "macos")]
    fn launch(&self, url: &str) -> Result<(), String> {
        let status = std::process::Command::new("/usr/bin/open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|e| format!("cannot run /usr/bin/open: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("/usr/bin/open exited with {status}"))
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn launch(&self, _url: &str) -> Result<(), String> {
        Err("opening a browser is not supported on this platform yet".into())
    }
}

/// Story 12.32: what the server that runs as `pid` answers to a GET of
/// `route` with its CLI token, asked as [`open`] asks and for no longer than
/// `timeout` a step.
pub(crate) fn get(
    places: &Places,
    pid: u32,
    route: &str,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    let (_, port) = crate::runtime::running_servers(&places.app_data)
        .into_iter()
        .find(|(p, _)| *p == pid)
        .ok_or("its port is not known")?;
    let token = std::fs::read_to_string(places.user.cli_token(pid)).unwrap_or_default();
    let token = token.trim();
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("it has no CLI token file that can be read".into());
    }
    match request(port, token, &format!("GET {route}"), "", timeout)? {
        (200, body) => serde_json::from_str(&body).map_err(|e| e.to_string()),
        (status, _) => Err(format!("it answered {status}")),
    }
}

/// One POST of `body` to the open route; `(status, body)`.
fn post(port: u16, token: &str, body: &str) -> Result<(u16, String), String> {
    request(port, token, &format!("POST {ROUTE}"), body, TIMEOUT)
}

/// One request (`what`: its method and route); `(status, body)`.
fn request(
    port: u16,
    token: &str,
    what: &str,
    body: &str,
    timeout: Duration,
) -> Result<(u16, String), String> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut s = TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    s.set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    let request = format!(
        "{what} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{TOKEN_HEADER}: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    s.take(MAX_ANSWER)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    parse_answer(&raw)
}

/// An HTTP/1.1 answer's status and body, read only by its Content-Length
/// (one, matching the body); a chunked or length-less answer is refused.
pub fn parse_answer(raw: &[u8]) -> Result<(u16, String), String> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "the answer was not HTTP".to_string())?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let body = &raw[split + 4..];
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| "the answer had no status".to_string())?;
    let mut lengths = head.lines().skip(1).filter_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("content-length")
            .then(|| v.trim().parse::<usize>().ok())
    });
    let length = match (lengths.next(), lengths.next()) {
        (Some(Some(n)), None) => n,
        _ => return Err("the answer had no single Content-Length".to_string()),
    };
    if body.len() != length {
        return Err(format!(
            "the answer's body is {} bytes, not the {length} it declared",
            body.len()
        ));
    }
    Ok((status, String::from_utf8_lossy(body).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn only_item_with_a_lowercase_uuid_is_taken() {
        assert_eq!(parse(&[]), Ok(None));
        let id = "0193a1b2-0000-7000-8000-000000000000".to_string();
        assert_eq!(parse(&["--item".into(), id.clone()]), Ok(Some(id)));
        assert!(parse(&["--item".into(), "../x".into()]).is_err());
        assert!(parse(&["--item".into()]).is_err());
        assert!(parse(&["extra".into()]).is_err());
    }
}
