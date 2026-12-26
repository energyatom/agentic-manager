//! Story 5.16 (AD-13, AD-32): `agentic serve --project <folder>` on a folder
//! with no company, as the owner runs it: the real `agentic` binary with a
//! temporary HOME, over the platform's own identity adapter and loopback
//! HTTP. It stays up, the wizard's create opens the project in the same
//! process with the same session, and a clean stop leaves only the project.
//!
//! No test asks for the Accounts or runs `agentic accounts`, `smoke-local`,
//! `golden-local`, `doctor` or `service`: those would reach this Mac's
//! Keychain, a model or launchd. The rows that need a fake or a fail point
//! are in `wizard_create.rs`. Written before the wizard exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use am_app::runtime::Marker;
use am_domain::runtime::{OPEN_MARKER, RUNTIME_BASE_NAME, open_marker};
use am_domain::{ProjectId, RuntimeBase, RuntimeLayout};
use serde_json::Value;

const WAIT: Duration = Duration::from_secs(60);
const COMPANY: &str = "schema_version: 1\nname: Example\ntimezone: UTC\ncurrency: EUR\n";
const CREATE: &str = r#"{"name":"Example","timezone":"Europe/Berlin","currency":"EUR"}"#;
const FOREIGN: &str = "mac_name: Other Mac\nmac_id: 0190f5a8-0000-7000-8000-00000000abcd\npid: 4242\nopened_at: 2026-12-25T10:00:00.000Z\n";

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("home")).unwrap();
        Env { dir }
    }

    fn base(&self) -> RuntimeBase {
        let support = if cfg!(target_os = "macos") {
            self.dir.path().join("home/Library/Application Support")
        } else {
            self.dir.path().join("xdg")
        };
        RuntimeBase::new(support.join(RUNTIME_BASE_NAME))
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_agentic"));
        c.args(args)
            .env("HOME", self.dir.path().join("home"))
            .env("XDG_DATA_HOME", self.dir.path().join("xdg"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }

    fn folder(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        std::fs::create_dir_all(&root).unwrap();
        root.canonicalize().unwrap()
    }

    fn serve_cmd(&self, root: &Path) -> Command {
        let root = root.to_str().unwrap();
        self.cmd(&["serve", "--no-browser", "--port", "0", "--project", root])
    }

    fn serve(&self, root: &Path) -> Serve {
        Serve::start(self.serve_cmd(root))
    }

    /// A second serve, which must end by itself: its status and words.
    fn serve_to_exit(&self, root: &Path) -> (ExitStatus, String) {
        finish(self.serve_cmd(root))
    }

    /// The runtime folders of projects under the base.
    fn runtime_folders(&self) -> Vec<String> {
        let Ok(rd) = std::fs::read_dir(self.base().dir()) else {
            return Vec::new();
        };
        rd.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| ProjectId::parse(n).is_some())
            .collect()
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = am_config::read_company(root).unwrap().project_id;
        self.base().project(&id.expect("the project has an id"))
    }
}

/// Runs `cmd` to its end (bounded): its status, and stdout with stderr.
fn finish(mut cmd: Command) -> (ExitStatus, String) {
    let mut child = cmd.spawn().unwrap();
    let deadline = Instant::now() + WAIT;
    let mut late = false;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            late = true;
            let _ = child.kill();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!late, "it did not end: {text}");
    (out.status, text)
}

/// A running `agentic serve`; killed (SIGKILL) when dropped.
struct Serve {
    child: Child,
    lines: Receiver<String>,
    port: u16,
    code: String,
}

impl Serve {
    /// Starts it and waits for its port and its pairing code.
    fn start(mut cmd: Command) -> Serve {
        let mut child = cmd.spawn().unwrap();
        let (tx, lines) = channel();
        let out: Box<dyn Read + Send> = Box::new(child.stdout.take().unwrap());
        let err: Box<dyn Read + Send> = Box::new(child.stderr.take().unwrap());
        for stream in [out, err] {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stream).lines() {
                    let Ok(line) = line else { break };
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut s = Serve {
            child,
            lines,
            port: 0,
            code: String::new(),
        };
        let deadline = Instant::now() + WAIT;
        let mut seen = Vec::new();
        while s.port == 0 || s.code.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(line) = s.lines.recv_timeout(left) else {
                panic!("serve never served; its output: {seen:?}");
            };
            if let Some(p) = line.split("serving on http://127.0.0.1:").nth(1) {
                s.port = p.trim().parse().unwrap();
            }
            if let Some(rest) = line.split("pairing code").nth(1)
                && let Some(code) = rest
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .find(|w| w.len() == 8 && w.chars().all(is_base32))
            {
                s.code = code.to_string();
            }
            seen.push(line);
        }
        s
    }

    fn running(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    /// A clean stop: SIGTERM; it exits 0.
    fn stop(&mut self) {
        let sent = Command::new("/bin/kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
        let deadline = Instant::now() + WAIT;
        while self.running() {
            assert!(Instant::now() < deadline, "serve did not stop");
            std::thread::sleep(Duration::from_millis(20));
        }
        let status = self.child.wait().unwrap();
        assert!(status.success(), "{status:?}");
    }

    fn pair(&self) -> Page {
        let origin = format!("http://127.0.0.1:{}", self.port);
        let mut page = Page {
            port: self.port,
            headers: vec![("Origin", origin)],
        };
        let r = page.send(
            "POST",
            "/api/v1/pair",
            &format!(r#"{{"code":"{}"}}"#, self.code),
        );
        assert_eq!(r.status, 200, "{}", r.body);
        let cookie = r
            .head
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.split(';').next().unwrap().trim().to_string())
            .expect("a cookie");
        let csrf = r.json()["csrf"].as_str().unwrap().to_string();
        page.headers.push(("Cookie", cookie));
        page.headers.push(("X-AM-CSRF", csrf));
        page
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn is_base32(c: char) -> bool {
    c.is_ascii_uppercase() || ('2'..='7').contains(&c)
}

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

    fn refused(&self, status: u16, code: &str) -> String {
        assert_eq!(self.status, status, "{}", self.body);
        assert_eq!(self.json()["code"], code, "{}", self.body);
        self.json()["message"].as_str().unwrap().to_string()
    }
}

/// The signed-in page.
struct Page {
    port: u16,
    headers: Vec<(&'static str, String)>,
}

impl Page {
    fn send(&self, method: &str, path: &str, body: &str) -> Resp {
        let mut s = format!(
            "{method} {path} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{}\r\n",
            self.port
        );
        for (k, v) in &self.headers {
            s.push_str(&format!("{k}: {v}\r\n"));
        }
        s.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        let mut c = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        c.write_all(s.as_bytes()).unwrap();
        let mut buf = Vec::new();
        let _ = c.read_to_end(&mut buf);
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

    fn get(&self, path: &str) -> Resp {
        self.send("GET", path, "")
    }

    fn status(&self) -> Value {
        let r = self.get("/api/v1/status");
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    }

    fn create(&self) -> Resp {
        self.send("POST", "/api/v1/wizard/company", CREATE)
    }
}

// ----------------------------------------------------------- the rows

/// EMPTY_FOLDER.
#[test]
fn an_empty_folder_is_served_with_the_wizard_at_step_one() {
    let e = Env::new();
    let root = e.folder("a");
    let mut serve = e.serve(&root);
    let page = serve.pair();
    let status = page.status();
    assert_eq!(status["project"], "not-open", "{status}");
    assert_eq!(status["step"], 1, "{status}");
    assert_eq!(status["refusal"], Value::Null, "{status}");
    assert_eq!(status["folder"], root.to_str().unwrap(), "{status}");
    page.get("/api/v1/org").refused(409, "project_not_open");

    let r = page.get("/api/v1/wizard");
    assert_eq!(r.status, 200, "{}", r.body);
    let wizard = r.json();
    assert_eq!(wizard["step"], 1, "{wizard}");
    let file = root.join("company.yaml");
    assert_eq!(wizard["companyFile"], file.to_str().unwrap(), "{wizard}");
    let currencies = wizard["currencies"].as_array().expect("the currencies");
    for code in ["EUR", "INR", "USD"] {
        assert!(currencies.contains(&code.into()), "{code}: {wizard}");
    }
    assert!(!currencies.contains(&"ZZZ".into()), "{wizard}");
    let built_in = wizard["builtIn"].as_array().unwrap();
    assert!(!built_in.is_empty(), "{wizard}");
    for b in built_in {
        assert!(
            b["name"].is_string() && b["provider"].is_string(),
            "{wizard}"
        );
        assert!(
            ["ready", "starting"].contains(&b["state"].as_str().unwrap()),
            "{wizard}"
        );
    }
    // Owner, 2026-12-26 (PR 294): not listed before it is built (12.18).
    for answer in [&wizard, &status] {
        let words = answer.to_string().to_lowercase();
        for absent in ["web search", "local search", "searxng"] {
            assert!(!words.contains(absent), "{absent}: {answer}");
        }
    }

    assert_eq!(names(&root), vec![OPEN_MARKER]);
    let text = std::fs::read_to_string(open_marker(&root)).unwrap();
    assert_eq!(Marker::parse(&text).unwrap().pid, serve.child.id());
    assert!(e.runtime_folders().is_empty(), "{:?}", e.runtime_folders());
    assert!(serve.running());

    serve.stop();
    assert!(names(&root).is_empty(), "a clean stop leaves nothing");
    assert!(e.runtime_folders().is_empty());
}

/// CREATE and RESTART.
#[test]
fn the_company_is_made_in_the_same_session_and_a_restart_goes_on_from_it() {
    let e = Env::new();
    let root = e.folder("a");
    let mut serve = e.serve(&root);
    let page = serve.pair();
    let r = page.create();
    assert_eq!(r.status, 200, "{}", r.body);

    let status = page.status();
    assert_eq!(status["project"], "open", "{status}");
    assert_eq!(status["step"], 2, "{status}");
    let r = page.get("/api/v1/org");
    assert_eq!(r.status, 200, "the same session: {}", r.body);
    assert_eq!(r.json()["company"], "Example");
    assert_eq!(names(&root), vec![OPEN_MARKER, "company.yaml"]);
    let layout = e.layout(&root);
    assert_eq!(e.runtime_folders().len(), 1);
    assert!(layout.state_db().exists());
    assert_eq!(
        std::fs::read_to_string(layout.serve_port()).unwrap().trim(),
        serve.port.to_string(),
        "the project's port record is written at the hand-over"
    );
    // It is made once.
    page.create().refused(409, "company-exists");

    let company = std::fs::read(root.join("company.yaml")).unwrap();
    serve.stop();
    assert_eq!(names(&root), vec!["company.yaml"]);
    assert!(!layout.serve_port().exists(), "one ordered stop");

    let mut again = e.serve(&root);
    let page = again.pair();
    let status = page.status();
    assert_eq!(status["project"], "open", "{status}");
    assert_eq!(status["step"], 2, "from the store: {status}");
    let hold = page.get("/api/v1/config/hold");
    assert_eq!(hold.status, 200, "{}", hold.body);
    assert_eq!(hold.json()["held"], false, "{}", hold.body);
    assert_eq!(std::fs::read(root.join("company.yaml")).unwrap(), company);

    let r = page.send("POST", "/api/v1/wizard/complete", r#"{"step":2}"#);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_ne!(page.status()["step"], 2, "step 2 is done");
    // This app has no step 3 yet: it is not recorded as done (read below).
    page.send("POST", "/api/v1/wizard/complete", r#"{"step":3}"#)
        .refused(422, "invalid");
    again.stop();
    // Read raw, so that this file builds before the reader's method exists.
    let db = rusqlite::Connection::open(layout.state_db()).unwrap();
    let mut rows = db
        .prepare("SELECT step FROM wizard_steps ORDER BY step")
        .unwrap();
    let steps: Vec<u8> = rows
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(steps, [1, 2]);
}

/// FAULT: an open project whose wizard steps cannot be read is still open.
#[test]
fn an_open_project_whose_steps_cannot_be_read_is_open_with_no_step() {
    let e = Env::new();
    let root = e.folder("a");
    let mut serve = e.serve(&root);
    let page = serve.pair();
    assert_eq!(page.create().status, 200);
    rusqlite::Connection::open(e.layout(&root).state_db())
        .unwrap()
        .execute_batch("DROP TABLE wizard_steps")
        .unwrap();
    let status = page.status();
    assert_eq!(status["project"], "open", "{status}");
    assert_eq!(status["refusal"], Value::Null, "{status}");
    assert_eq!(status["step"], Value::Null, "{status}");
    serve.stop();
}

/// A project that was never the wizard's shows no wizard.
#[test]
fn a_project_made_by_hand_is_open_with_no_step() {
    let e = Env::new();
    let root = e.folder("a");
    std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
    let mut serve = e.serve(&root);
    let status = serve.pair().status();
    assert_eq!(status["project"], "open", "{status}");
    assert_eq!(status["step"], Value::Null, "{status}");
    serve.stop();
}

/// APPEARED.
#[test]
fn a_company_that_appeared_is_refused_and_kept() {
    let e = Env::new();
    let root = e.folder("a");
    let mut serve = e.serve(&root);
    let page = serve.pair();
    std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
    let words = page.create().refused(409, "company-exists");
    assert!(words.contains("company.yaml"), "{words}");
    let kept = std::fs::read_to_string(root.join("company.yaml")).unwrap();
    assert_eq!(kept, COMPANY);
    assert!(e.runtime_folders().is_empty());
    let index = std::fs::read_to_string(e.base().root_index()).unwrap_or_default();
    assert!(!index.contains(root.to_str().unwrap()), "{index}");
    assert!(serve.running());
    serve.stop();
}

/// CONFIG_NO_COMPANY.
#[test]
fn a_folder_with_config_but_no_company_shows_a_refusal_and_no_step() {
    let e = Env::new();
    let root = e.folder("a");
    std::fs::create_dir(root.join("seats")).unwrap();
    std::fs::write(
        root.join("seats/alpha.md"),
        "---\nschema_version: 2\nname: Alpha\nrole: Analyst\nteam: core\n---\nRead.\n",
    )
    .unwrap();
    let mut serve = e.serve(&root);
    let page = serve.pair();
    let status = page.status();
    assert_eq!(status["project"], "not-open", "{status}");
    assert_eq!(status["step"], Value::Null, "{status}");
    let refusal = status["refusal"].as_str().unwrap_or_default();
    assert!(refusal.contains("company.yaml"), "{status}");
    for word in ["terminal", "command", "agentic "] {
        assert!(!refusal.to_lowercase().contains(word), "{word}: {refusal}");
    }
    let r = page.create();
    assert!((400..500).contains(&r.status), "{}: {}", r.status, r.body);
    assert!(!root.join("company.yaml").exists());
    assert!(e.runtime_folders().is_empty());
    serve.stop();
}

/// SECOND_SERVE.
#[test]
fn a_second_serve_of_a_held_folder_exits_naming_the_first() {
    let e = Env::new();
    let root = e.folder("a");
    let mut first = e.serve(&root);
    let pid = first.child.id().to_string();
    let (status, words) = e.serve_to_exit(&root);
    assert_eq!(status.code(), Some(1), "{words}");
    assert!(words.contains(&pid), "names the first process: {words}");
    assert!(!words.contains("serving on"), "{words}");

    // Also when `company.yaml` appeared meanwhile.
    std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
    let (status, words) = e.serve_to_exit(&root);
    assert_eq!(status.code(), Some(1), "{words}");
    assert!(words.contains(&pid), "names the first process: {words}");
    let kept = std::fs::read_to_string(root.join("company.yaml")).unwrap();
    assert_eq!(kept, COMPANY, "no id was written");
    assert!(e.runtime_folders().is_empty());

    assert!(first.running());
    let text = std::fs::read_to_string(open_marker(&root)).unwrap();
    assert_eq!(Marker::parse(&text).unwrap().pid, first.child.id());
    first.stop();
}

/// OTHER_MAC.
#[test]
fn a_folder_marked_open_on_another_mac_shows_step_one_and_refuses_the_create() {
    let e = Env::new();
    let root = e.folder("a");
    std::fs::write(open_marker(&root), FOREIGN).unwrap();
    let mut serve = e.serve(&root);
    let page = serve.pair();
    let status = page.status();
    assert_eq!(status["project"], "not-open", "{status}");
    assert_eq!(status["step"], 1, "{status}");
    let words = page.create().refused(409, "open-elsewhere");
    assert!(words.contains("Other Mac"), "{words}");
    serve.stop();
    assert_eq!(names(&root), vec![OPEN_MARKER]);
    let kept = std::fs::read_to_string(open_marker(&root)).unwrap();
    assert_eq!(kept, FOREIGN);
    assert!(e.runtime_folders().is_empty());
}

/// BAD_INPUT.
#[test]
fn bad_input_is_unprocessable_and_nothing_is_written() {
    let e = Env::new();
    let root = e.folder("a");
    let mut serve = e.serve(&root);
    let page = serve.pair();
    for body in [
        r#"{"name":" ","timezone":"UTC","currency":"EUR"}"#,
        r#"{"name":"Example","timezone":"Mars/Olympus","currency":"EUR"}"#,
        r#"{"name":"Example","timezone":"UTC","currency":"euro"}"#,
        r#"{"name":"Example","timezone":"UTC","currency":"ZZZ"}"#,
    ] {
        let r = page.send("POST", "/api/v1/wizard/company", body);
        assert!(!r.refused(422, "invalid").is_empty());
        assert_eq!(names(&root), vec![OPEN_MARKER]);
        assert!(e.runtime_folders().is_empty());
    }
    assert_eq!(page.create().status, 200);
    serve.stop();
}

/// Acceptance: only the wizard makes a company. The commands that would
/// reach the Keychain, a model or launchd are left out (see the top).
#[test]
fn no_command_makes_a_company_in_an_empty_folder() {
    let e = Env::new();
    let elsewhere = e.folder("department");
    let elsewhere = elsewhere.to_str().unwrap();
    let id = "0190f5a8-0000-7000-8000-000000000000";
    let out = e.dir.path().join("out");
    let out = out.to_str().unwrap();
    let commands: [&[&str]; 16] = [
        &["validate"],
        &["audit", "export", "."],
        &["run", "example"],
        &["status"],
        &["lineage", id],
        &["resume"],
        &["gate"],
        &["stop"],
        &["stop", "--release"],
        &["schedules", "list"],
        &["schedules", "resume", "example"],
        &["sources", "load", "example"],
        &["export", "core", "--out", out],
        &["import", elsewhere],
        &["open"],
        &["projects", "forget"],
    ];
    for args in commands {
        let root = e.folder("empty");
        let mut cmd = e.cmd(args);
        cmd.current_dir(&root);
        let (_, words) = finish(cmd);
        assert!(!root.join("company.yaml").exists(), "{args:?}: {words}");
        assert!(e.runtime_folders().is_empty(), "{args:?}: {words}");
    }
    // Serving the folder makes none either: that takes the owner's create.
    let root = e.folder("empty");
    let mut serve = e.serve(&root);
    serve.stop();
    assert!(names(&root).is_empty());
}
