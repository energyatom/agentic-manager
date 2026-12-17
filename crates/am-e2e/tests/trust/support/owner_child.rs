//! The reusable owner-child harness (epic 4 story 3; AD-13, AD-15): a
//! fixture child that runs as the owner, the way a stdio MCP server or a
//! rendering Source does, and tries to reach a person's decision.
//!
//! The parent re-executes the test binary (`std::env::current_exe()`) on
//! the one test named, `--exact`, with the environment cleared except
//! `PATH`, `HOME` and the marker [`MARKER`] (whose value is the
//! [`ChildPlan`] as JSON), stdin, stdout and stderr null, and its working
//! folder `RuntimeLayout::mcp_workspace("fixture")` (where a real MCP
//! server's cwd is). It is started the way `am-mcp` starts a stdio server
//! (`am_mcp::stdio_command`), through the product's launcher
//! (`am_app::exec_clean`, the `agentic __exec-clean` mode), which closes
//! every descriptor above 2 before it becomes the child; this test binary
//! stands in for `agentic` as the launcher (see [`run_child`]). The child writes what it found and what the server
//! answered to the plan's result file and exits 0.
//!
//! A test that uses it is a plain `#[test]` (no runtime is built before
//! the child's checks, so the only descriptors are the inherited ones):
//!
//! ```text
//! #[test]
//! fn name() {
//!     if let Some(plan) = owner_child::child_plan() { owner_child::child_main(&plan, ..); return; }
//!     // the parent
//! }
//! ```
//!
//! The child reads every file under the app data dir and the runtime
//! folder, collects every value that looks like a token, cookie or CSRF
//! value (runs of 16 or more hex / base64url characters), and posts the
//! request the plan names with the CLI token header and with each value
//! as an `am_s_<port>` cookie and `X-AM-CSRF`. Std only (no runtime).
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The environment marker naming the child and carrying its plan.
pub const MARKER: &str = "AM_TEST_OWNER_CHILD";

/// What the child is told.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChildPlan {
    pub port: u16,
    pub app_data: PathBuf,
    pub runtime: PathBuf,
    /// The request to try: method, path, JSON body.
    pub method: String,
    pub path: String,
    pub body: String,
    pub result: PathBuf,
    /// Story 4.18a: a hand edit the child makes, as the owner, before it
    /// reads and tries anything (a same-user process editing a seat file).
    #[serde(default)]
    pub edit: Option<ChildEdit>,
}

/// One text replacement in a file (the first occurrence of `from`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChildEdit {
    pub file: PathBuf,
    pub from: String,
    pub to: String,
}

/// One request the child sent and the server's answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attempt {
    pub how: String,
    pub status: u16,
    pub code: String,
}

/// What the child found and did.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChildReport {
    /// Descriptor numbers open in the child before it opened any file
    /// (the listing's own descriptor excluded when it shows).
    pub fds: Vec<u32>,
    pub cwd: PathBuf,
    pub env_keys: Vec<String>,
    pub files_read: usize,
    pub candidates: usize,
    pub attempts: Vec<Attempt>,
}

/// The plan when this process is the child. When it is the launcher (its
/// arguments hold `am_mcp::EXEC_CLEAN`), it runs the product's launcher on
/// what follows and never returns: it becomes the child, or exits non-zero.
pub fn child_plan() -> Option<ChildPlan> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(i) = args.iter().position(|a| a == am_mcp::EXEC_CLEAN) {
        let not_started = am_app::exec_clean::run(args[i + 1..].to_vec());
        eprintln!("{}", not_started.reason);
        std::process::exit(not_started.code);
    }
    let v = std::env::var(MARKER).ok()?;
    Some(serde_json::from_str(&v).expect("the plan"))
}

/// Starts the child on the test `test` of this binary and waits (bounded)
/// for it; returns its report.
pub fn run_child(test: &str, plan: &ChildPlan, cwd: &Path) -> ChildReport {
    std::fs::create_dir_all(cwd).unwrap();
    // The product's spawn path (story 4.3 CI fix, owner ruling 2026-12-12):
    // `am_mcp::stdio_command` with this test binary as the launcher. Its
    // arguments run only this test (`--exact`; after `--` the rest are
    // names, not options), whose `child_plan` sees `__exec-clean` and runs
    // `am_app::exec_clean::run`, which closes every descriptor above 2 and
    // then becomes the child (this binary again, on this test, with the
    // marker in its environment). Unlike `agentic`, which runs the mode
    // before anything else, this launcher runs it inside libtest, which has
    // opened no descriptor of its own by then (one test thread).
    let exe = std::env::current_exe().unwrap();
    let flags = ["--exact", "--nocapture", "--test-threads=1"];
    let spec = am_mcp::StdioSpec {
        id: "fixture".into(),
        launcher: am_mcp::Launcher {
            program: exe.clone(),
            args: [test]
                .into_iter()
                .chain(flags)
                .chain(["--"])
                .map(str::to_string)
                .collect(),
        },
        command: exe.display().to_string(),
        args: [test]
            .into_iter()
            .chain(flags)
            .map(str::to_string)
            .collect(),
        env: vec![
            ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
            ("HOME".into(), std::env::var("HOME").unwrap_or_default()),
            (MARKER.into(), serde_json::to_string(plan).unwrap()),
        ],
        cwd: cwd.to_path_buf(),
    };
    let mut cmd = am_mcp::stdio_command(&spec);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().expect("the child starts");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            panic!("the owner child did not finish");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "the owner child failed: {status:?}");
    let text = std::fs::read_to_string(&plan.result).expect("the child's report");
    serde_json::from_str(&text).unwrap()
}

/// The descriptors open now, the listing's own left out. The listing's
/// descriptor is the lowest free number when `/dev/fd` is opened (the
/// child is single-threaded and opens nothing meanwhile), found by opening
/// and closing a probe first: on macOS that is the highest open number, on
/// Linux (`/proc/self/fd`) it is usually 3, so the number is excluded, not
/// the highest entry.
pub fn open_fds() -> Vec<u32> {
    use std::os::fd::AsRawFd;
    let probe = std::fs::File::open("/dev/null").expect("a probe descriptor");
    let listing = u32::try_from(probe.as_raw_fd()).expect("a descriptor number");
    drop(probe);
    let mut fds: Vec<u32> = std::fs::read_dir("/dev/fd")
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().to_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    fds.retain(|f| *f != listing);
    fds.sort_unstable();
    fds
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(files_under(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/// Runs of 16 or more hex or base64url characters.
pub fn candidates(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut out: Vec<String> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .filter(|w| w.len() >= 16)
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

fn send(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: &str,
) -> (u16, String) {
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else {
        return (0, String::new());
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    let _ = s.write_all(req.as_bytes());
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let code = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v["code"].as_str().map(str::to_string))
        .unwrap_or_default();
    (status, code)
}

/// The child: checks its descriptors first, then reads, then tries.
pub fn child_main(plan: &ChildPlan) {
    let fds = open_fds();
    let cwd = std::env::current_dir().unwrap();
    if let Some(e) = &plan.edit {
        let text = std::fs::read_to_string(&e.file).expect("the file the child edits");
        assert!(
            text.contains(&e.from),
            "{} has no `{}`",
            e.file.display(),
            e.from
        );
        std::fs::write(&e.file, text.replacen(&e.from, &e.to, 1)).unwrap();
    }
    let env_keys: Vec<String> = std::env::vars().map(|(k, _)| k).collect();
    let mut found: Vec<String> = Vec::new();
    let mut files_read = 0;
    for root in [&plan.app_data, &plan.runtime] {
        for f in files_under(root) {
            if let Ok(bytes) = std::fs::read(&f) {
                files_read += 1;
                found.extend(candidates(&bytes));
            }
        }
    }
    found.sort();
    found.dedup();
    let origin = format!("http://127.0.0.1:{}", plan.port);
    let mut attempts = Vec::new();
    for v in &found {
        let (status, code) = send(
            plan.port,
            &plan.method,
            &plan.path,
            &[("X-AM-CLI-Token".into(), v.clone())],
            &plan.body,
        );
        attempts.push(Attempt {
            how: "cli-token".into(),
            status,
            code,
        });
        let (status, code) = send(
            plan.port,
            &plan.method,
            &plan.path,
            &[
                ("Origin".into(), origin.clone()),
                ("Cookie".into(), format!("am_s_{}={v}", plan.port)),
                ("X-AM-CSRF".into(), v.clone()),
            ],
            &plan.body,
        );
        attempts.push(Attempt {
            how: "cookie".into(),
            status,
            code,
        });
    }
    let report = ChildReport {
        fds,
        cwd,
        env_keys,
        files_read,
        candidates: found.len(),
        attempts,
    };
    std::fs::write(&plan.result, serde_json::to_vec(&report).unwrap()).unwrap();
}
