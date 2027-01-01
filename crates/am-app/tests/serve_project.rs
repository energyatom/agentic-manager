//! Stories 1.6 and 1.13: `agentic serve --project <path>` as the owner runs
//! it. Each test runs the real `agentic` binary (`CARGO_BIN_EXE_agentic`)
//! with HOME (and XDG_DATA_HOME) set to a temporary folder, so the runtime
//! base is temporary, over the platform's real identity adapter; it starts
//! from a stream copy of `fixtures/projects/valid` or a minimal project, and
//! checks output, exit codes, and the files and modes on disk. A clean stop
//! is SIGTERM to the pid in the project's marker. The rows that need the
//! identity fake or a fail point are in `runtime_open.rs`.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use am_app::runtime::Marker;
use am_domain::runtime::{OPEN_MARKER, RUNTIME_BASE_NAME, legacy_dir, open_marker};
use am_domain::{MacId, ProjectId, RuntimeBase, RuntimeLayout};
use am_store::SCHEMA_VERSION;

#[path = "support/account_desk.rs"]
mod account_desk;
#[path = "support/key_names.rs"]
mod key_names;

const WAIT: Duration = Duration::from_secs(60);
const COMPANY: &str = "schema_version: 1\nname: Example\ntimezone: UTC\ncurrency: EUR\n";

fn agentic_bin() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_agentic"))
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// A temporary HOME and a folder for projects.
struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("home")).unwrap();
        Env { dir }
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    /// The runtime base the binary resolves for this HOME.
    fn base(&self) -> RuntimeBase {
        let support = if cfg!(target_os = "macos") {
            self.home().join("Library/Application Support")
        } else {
            self.dir.path().join("xdg")
        };
        RuntimeBase::new(support.join(RUNTIME_BASE_NAME))
    }

    fn app_data(&self) -> PathBuf {
        self.base().dir().parent().unwrap().join("agentic-manager")
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(agentic_bin());
        c.args(args)
            .env("HOME", self.home())
            .env("XDG_DATA_HOME", self.dir.path().join("xdg"));
        c
    }

    /// A project folder `name` holding `company.yaml` only.
    fn project(&self, name: &str, company: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("company.yaml"), company).unwrap();
        root.canonicalize().unwrap()
    }

    /// A stream copy of `fixtures/projects/valid`.
    fn valid(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        am_testkit::copy_tree(&am_testkit::fixture("projects/valid"), &root);
        root.canonicalize().unwrap()
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = id_of(root).expect("the project has an id");
        self.base().project(&id)
    }

    fn serve(&self, project: &Path, extra: &[&str]) -> Serve {
        let mut args = vec!["serve", "--no-browser", "--port", "0", "--project"];
        let p = project.to_str().unwrap();
        args.push(p);
        args.extend_from_slice(extra);
        Serve::start(self.cmd(&args))
    }

    /// Runs serve expecting it to exit by itself: (status, stdout, stderr).
    fn serve_to_exit(&self, project: &Path, extra: &[&str]) -> (ExitStatus, String, String) {
        let mut args = vec!["serve", "--no-browser", "--port", "0", "--project"];
        args.push(project.to_str().unwrap());
        args.extend_from_slice(extra);
        let child = self
            .cmd(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        wait_exit(child)
    }

    /// Opens the project once and stops it cleanly; returns its id.
    fn open_once(&self, root: &Path) -> ProjectId {
        let mut s = self.serve(root, &[]);
        s.wait_serving();
        s.stop(root);
        id_of(root).unwrap()
    }
}

fn wait_exit(mut child: Child) -> (ExitStatus, String, String) {
    let deadline = Instant::now() + WAIT;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let out = child.wait_with_output().unwrap();
            panic!(
                "serve did not exit: {}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    (
        out.status,
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn id_of(root: &Path) -> Option<ProjectId> {
    am_config::read_company(root).unwrap().project_id
}

fn marker(root: &Path) -> Marker {
    Marker::parse(&std::fs::read_to_string(open_marker(root)).unwrap()).unwrap()
}

fn kill(pid: u32, signal: &str) {
    let ok = Command::new("/bin/kill")
        .args([signal, &pid.to_string()])
        .status()
        .unwrap()
        .success();
    assert!(ok, "kill {signal} {pid}");
}

/// A running `agentic serve`; killed (SIGKILL) when dropped.
struct Serve {
    child: Child,
    lines: Receiver<String>,
    seen: Vec<String>,
}

impl Serve {
    fn start(mut cmd: Command) -> Serve {
        let child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Serve::reading(child)
    }

    fn reading(mut child: Child) -> Serve {
        let (tx, rx) = channel();
        let streams: Vec<Box<dyn Read + Send>> = [
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
            child
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        .collect();
        for stream in streams {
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
        Serve {
            child,
            lines: rx,
            seen: Vec::new(),
        }
    }

    /// Waits for the "serving on" line; returns the port.
    fn wait_serving(&mut self) -> u16 {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let port = line
                        .split("http://127.0.0.1:")
                        .nth(1)
                        .map(|p| p.trim().parse::<u16>().unwrap());
                    self.seen.push(line);
                    if let Some(port) = port {
                        return port;
                    }
                }
                Err(_) => panic!("serve never started; output so far: {:?}", self.seen),
            }
        }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    /// A clean stop: SIGTERM to the pid in the project's marker; exits 0.
    fn stop(&mut self, root: &Path) {
        let pid = marker(root).pid;
        assert_eq!(pid, self.pid());
        kill(pid, "-TERM");
        let deadline = Instant::now() + WAIT;
        let status = loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                break s;
            }
            assert!(Instant::now() < deadline, "serve did not stop");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(status.success(), "{status:?}");
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        self.kill();
    }
}

fn backups(layout: &RuntimeLayout) -> Vec<PathBuf> {
    match std::fs::read_dir(layout.backups_pre_migration()) {
        Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

// ------------------------------------------------------------ DR-250

/// DR-250 (owner, 2026-12-13): a second Ctrl-C while `agentic serve` is
/// stopping prints one line to stderr and changes nothing else. A request
/// whose body never arrives keeps the graceful stop waiting.
#[cfg(target_os = "macos")]
#[test]
fn a_second_ctrl_c_while_serve_is_stopping_says_so_and_changes_nothing() {
    const STILL_STOPPING: &str = "agentic: Stopping safely, please wait…";
    let e = Env::new();
    let root = e.valid("p");
    let mut serve = e.serve(&root, &[]);
    let port = serve.wait_serving();
    let mut held = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        held,
        "POST /api/v1/pair HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: 20\r\n\r\n{{"
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let pid = serve.pid();
    let said = |serve: &mut Serve, within: Duration| {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match serve.lines.recv_timeout(left) {
                Ok(line) => {
                    let found = line == STILL_STOPPING;
                    serve.seen.push(line);
                    if found {
                        return true;
                    }
                }
                Err(_) => return false,
            }
        }
    };

    kill(pid, "-INT");
    assert!(
        !said(&mut serve, Duration::from_millis(500)),
        "the first Ctrl-C prints no such line"
    );
    assert!(serve.child.try_wait().unwrap().is_none(), "still stopping");
    for _ in 0..2 {
        kill(pid, "-INT");
        assert!(
            said(&mut serve, Duration::from_secs(5)),
            "no line: {:?}",
            serve.seen
        );
    }
    assert!(serve.child.try_wait().unwrap().is_none(), "no force-quit");

    drop(held);
    let deadline = Instant::now() + WAIT;
    let status = loop {
        if let Some(status) = serve.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "serve did not stop");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(0));
    assert!(!open_marker(&root).exists(), "a clean close");
}

// ------------------------------------------------------------ 1.13

#[test]
fn serve_on_a_new_project_gives_it_an_id_and_a_runtime_folder_outside_it() {
    let e = Env::new();
    let root = e.valid("p");
    let before = std::fs::read_to_string(root.join("company.yaml")).unwrap();
    let files_before = names(&root);
    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    let created = format!("created at version {SCHEMA_VERSION}");
    assert!(
        serve.seen.iter().any(|l| l.contains(&created)),
        "{:?}",
        serve.seen
    );

    let id = id_of(&root).expect("an id was written");
    // After the schema_version line, whatever version the fixture is at.
    let version = before
        .lines()
        .find(|l| l.starts_with("schema_version:"))
        .unwrap()
        .to_string();
    assert_eq!(
        std::fs::read_to_string(root.join("company.yaml")).unwrap(),
        before.replacen(
            &format!("{version}\n"),
            &format!("{version}\nproject_id: {id}\n"),
            1
        ),
        "one line inserted, every other byte unchanged"
    );
    let layout = e.base().project(&id);
    assert_eq!(mode(layout.dir()), 0o700);
    for f in [layout.lock(), layout.state_db(), layout.root_record()] {
        assert_eq!(mode(&f), 0o600, "{}", f.display());
    }
    assert!(backups(&layout).is_empty());
    let mut want = files_before.clone();
    want.push(OPEN_MARKER.into());
    want.sort();
    assert_eq!(names(&root), want, "the project gains only the marker");
    let m = marker(&root);
    let mac = std::fs::read_to_string(e.app_data().join("mac-id")).unwrap();
    assert_eq!(m.mac_id, mac.trim(), "this Mac's random id, no hardware id");
    assert!(MacId::parse(&m.mac_id).is_some());
    assert_eq!(m.pid, serve.pid());

    // Story 2.2 review: the bound port is recorded, owner-only, in the
    // runtime folder (every egress client of the project refuses it), and
    // removed at a clean stop.
    let serving = serve
        .seen
        .iter()
        .find_map(|l| l.split("serving on http://127.0.0.1:").nth(1))
        .expect("the serving line")
        .trim()
        .to_string();
    assert_eq!(
        std::fs::read_to_string(layout.serve_port()).unwrap().trim(),
        serving
    );
    assert_eq!(mode(&layout.serve_port()), 0o600);

    let running = am_domain::runtime::AppDataLayout::new(e.app_data())
        .serving_dir()
        .join(serve.pid().to_string());
    assert_eq!(
        std::fs::read_to_string(&running).unwrap().trim(),
        serving,
        "the user-level record of running servers"
    );
    assert_eq!(mode(&running), 0o600);

    serve.stop(&root);
    assert!(
        !layout.serve_port().exists(),
        "the port file is gone after a clean stop"
    );
    assert!(
        !running.exists(),
        "the user-level record is gone after a clean stop"
    );
    assert_eq!(
        names(&root),
        files_before,
        "the marker is gone after a clean stop"
    );
    // History and audit landed in the new store, by System(runtime).
    let reader = am_store::Reader::open(&layout.state_db()).unwrap();
    let mut out = Vec::new();
    reader.export_audit_jsonl(&mut out).unwrap();
    let log = String::from_utf8(out).unwrap();
    let edited: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("\"action\":\"config.edited\""))
        .collect();
    assert_eq!(edited.len(), 1, "{log}");
    assert!(
        edited[0].contains(r#""actor":{"component":"runtime","kind":"system"}"#),
        "{}",
        edited[0]
    );
}

/// Story 5.16 (AD-32): an empty folder used to be refused; it is now served
/// for the first-run wizard, held by its marker, and no project is made
/// until the owner creates one (`serve_wizard.rs` has the rest).
#[test]
fn an_empty_folder_is_served_for_the_wizard_and_no_project_is_created() {
    let e = Env::new();
    let root = e.dir.path().join("empty");
    std::fs::create_dir(&root).unwrap();
    let mut serve = e.serve(&root, &[]);
    let port = serve.wait_serving();
    std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert_eq!(names(&root), vec![OPEN_MARKER]);
    assert_eq!(marker(&root).pid, serve.pid());
    let projects: Vec<String> = names(e.base().dir())
        .into_iter()
        .filter(|n| ProjectId::parse(n).is_some())
        .collect();
    assert!(projects.is_empty(), "{projects:?}");
    serve.stop(&root);
    assert!(names(&root).is_empty(), "the marker goes at a clean stop");
}

#[test]
fn a_copy_stays_closed_naming_both_folders_and_a_move_opens() {
    let e = Env::new();
    let a = e.project("a", COMPANY);
    let id = e.open_once(&a);
    let b = e.dir.path().join("projects/b");
    am_testkit::copy_tree(&a, &b);
    let b = b.canonicalize().unwrap();

    // Story 5.19: serve stays up with the reason, and the folder closed.
    let mut held = e.serve(&b, &[]);
    held.wait_serving();
    let said = held.wait_line("reason", |l| l.contains(&a.display().to_string()));
    assert!(said.contains(&b.display().to_string()), "{said}");
    assert!(!open_marker(&b).exists());
    held.stop_closed();

    // The original goes: the copy is now the project (a move).
    std::fs::remove_dir_all(&a).unwrap();
    let mut serve = e.serve(&b, &[]);
    serve.wait_serving();
    assert!(
        serve.seen.iter().any(|l| l.contains("moved")),
        "{:?}",
        serve.seen
    );
    assert_eq!(id_of(&b), Some(id));
    serve.stop(&b);
}

#[test]
fn serve_migrates_an_older_database_after_a_backup_and_prints_the_line() {
    let e = Env::new();
    let root = e.project("p", COMPANY);
    e.open_once(&root);
    let layout = e.layout(&root);
    let db = layout.state_db();
    std::fs::remove_file(&db).unwrap();
    let old = SCHEMA_VERSION - 1;
    am_store::testing::database_at_version(&db, old).unwrap();
    am_store::testing::insert_fixture_trigger(&db, "fixture-row").unwrap();

    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    let found = backups(&layout);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(mode(&found[0]), 0o600);
    let want = format!(
        "migrated from version {old} to {SCHEMA_VERSION}, backup: {}",
        found[0].display()
    );
    assert!(
        serve.seen.iter().any(|l| l.contains(&want)),
        "`{want}` missing from {:?}",
        serve.seen
    );
    serve.stop(&root);
    let reader = am_store::Reader::open(&db).unwrap();
    assert!(reader.trigger("fixture-row").unwrap().is_some());
}

#[test]
fn serve_keeps_a_project_with_a_newer_database_closed_and_says_why() {
    let e = Env::new();
    let root = e.project("p", COMPANY);
    e.open_once(&root);
    let db = e.layout(&root).state_db();
    std::fs::remove_file(&db).unwrap();
    let newer = SCHEMA_VERSION + 1;
    am_store::testing::database_at_version(&db, newer).unwrap();
    let before = std::fs::read(&db).unwrap();
    // Story 5.19: serve stays up, so that the page can say it too.
    let want = format!(
        "the database is version {newer}, newer than this app knows ({SCHEMA_VERSION}); update the app"
    );
    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    serve.wait_line("reason", |l| l.contains(&want));
    serve.stop_closed();
    assert_eq!(std::fs::read(&db).unwrap(), before);
    assert!(!open_marker(&root).exists());
}

#[test]
fn a_second_serve_on_the_same_project_is_refused_naming_the_holder() {
    let e = Env::new();
    let root = e.project("p", COMPANY);
    let mut first = e.serve(&root, &[]);
    let port = first.wait_serving();
    let lock = std::fs::read_to_string(e.layout(&root).lock()).unwrap();
    let field = |key: &str| {
        lock.lines()
            .find_map(|l| l.strip_prefix(&format!("{key}: ")))
            .unwrap_or_else(|| panic!("no {key} in lock file:\n{lock}"))
            .to_string()
    };
    let (status, out, err) = e.serve_to_exit(&root, &[]);
    assert!(!status.success(), "{out}{err}");
    assert!(!out.contains("serving on"), "{out}");
    for part in [
        format!("pid {}", first.pid()),
        field("host"),
        field("command"),
        field("started"),
    ] {
        assert!(err.contains(&part), "`{part}` missing from: {err}");
    }
    assert_eq!(
        field("host"),
        marker(&root).mac_name,
        "the host is the port's Mac name"
    );
    assert!(first.child.try_wait().unwrap().is_none());
    std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    first.stop(&root);
}

#[test]
fn a_stale_lock_and_marker_left_by_a_killed_serve_do_not_block() {
    let e = Env::new();
    let root = e.project("p", COMPANY);
    let mut first = e.serve(&root, &[]);
    first.wait_serving();
    let killed = first.pid();
    first.kill();
    assert_eq!(marker(&root).pid, killed, "SIGKILL leaves the marker");
    let mut second = e.serve(&root, &[]);
    second.wait_serving();
    let lock = std::fs::read_to_string(e.layout(&root).lock()).unwrap();
    assert!(lock.contains(&format!("pid: {}", second.pid())), "{lock}");
    assert_eq!(
        marker(&root).pid,
        second.pid(),
        "a gone pid's marker is replaced"
    );
    second.stop(&root);
}

#[test]
fn serve_refuses_a_runtime_folder_with_loose_permissions() {
    let e = Env::new();
    let root = e.project("p", COMPANY);
    e.open_once(&root);
    let dir = e.layout(&root).dir().to_path_buf();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (status, out, err) = e.serve_to_exit(&root, &[]);
    assert!(!status.success(), "{out}{err}");
    assert!(
        err.contains(&am_domain::shell::owner_only(&dir, "700")),
        "{err}"
    );
    assert!(!open_marker(&root).exists());
}

#[test]
fn a_legacy_folder_with_rows_moves_out_and_the_report_names_the_kept_folder() {
    let e = Env::new();
    let root = e.project("p", COMPANY);
    let old = legacy_dir(&root);
    std::fs::create_dir(&old).unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o700)).unwrap();
    let db = old.join("state.db");
    am_store::testing::database_at_version(&db, SCHEMA_VERSION - 1).unwrap();
    am_store::testing::insert_fixture_trigger(&db, "legacy-row").unwrap();
    std::fs::write(old.join(".gitignore"), "*\n").unwrap();

    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    let layout = e.layout(&root);
    assert!(!old.exists(), "no legacy folder left in the project");
    let line = serve
        .seen
        .iter()
        .find(|l| l.contains("legacy-agentic-"))
        .unwrap_or_else(|| panic!("{:?}", serve.seen))
        .clone();
    assert!(line.contains(&layout.dir().display().to_string()), "{line}");
    assert!(line.contains("delete it by hand"), "{line}");
    serve.stop(&root);
    let reader = am_store::Reader::open(&layout.state_db()).unwrap();
    assert!(reader.trigger("legacy-row").unwrap().is_some());
}

/// Another Mac's marker refuses; `--take-over` without a terminal is
/// refused saying one is needed; on a terminal (under `script`) answered
/// Yes it opens.
#[test]
fn another_macs_marker_opens_only_after_take_over_on_a_terminal() {
    let e = Env::new();
    let root = e.project("p", COMPANY);
    e.open_once(&root);
    let other = format!(
        "mac_name: Studio Mac\nmac_id: {}\npid: 4242\nopened_at: 2026-11-20T10:00:00.000Z\n",
        MacId::mint()
    );
    std::fs::write(open_marker(&root), &other).unwrap();

    // Story 5.19: without the flag serve stays up and the page asks.
    let mut held = e.serve(&root, &[]);
    held.wait_serving();
    held.wait_line("reason", |l| l.contains("Studio Mac"));
    held.stop_closed();
    let (status, _, err) = e.serve_to_exit(&root, &["--take-over"]);
    assert!(!status.success());
    assert!(err.contains("need a terminal"), "{err}");
    assert_eq!(std::fs::read_to_string(open_marker(&root)).unwrap(), other);

    // On a terminal: `script` gives the child a pty; the answer is typed.
    let line = format!(
        "{} serve --no-browser --port 0 --project {} --take-over",
        agentic_bin().display(),
        root.display()
    );
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("/usr/bin/script");
        c.args(["-q", "/dev/null", "/bin/sh", "-c", &line]);
        c
    } else {
        let mut c = Command::new("script");
        c.args(["-qec", &line, "/dev/null"]);
        c
    };
    cmd.env("HOME", e.home())
        .env("XDG_DATA_HOME", e.dir.path().join("xdg"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut serve = Serve::reading(child);
    std::thread::sleep(Duration::from_millis(500));
    stdin.write_all(b"y\n").unwrap();
    stdin.flush().unwrap();
    serve.wait_serving();
    assert!(
        serve.seen.iter().any(|l| l.contains("Open it here anyway")),
        "{:?}",
        serve.seen
    );
    let m = marker(&root);
    assert_eq!(m.mac_name, marker_name_of_this_mac(&e));
    kill(m.pid, "-TERM");
    drop(stdin);
    let deadline = Instant::now() + WAIT;
    while open_marker(&root).exists() {
        assert!(Instant::now() < deadline, "the marker stayed");
        std::thread::sleep(Duration::from_millis(20));
    }
    let reader = am_store::Reader::open(&e.layout(&root).state_db()).unwrap();
    let mut out = Vec::new();
    reader.export_audit_jsonl(&mut out).unwrap();
    let log = String::from_utf8(out).unwrap();
    assert!(log.contains("\"action\":\"project.taken_over\""), "{log}");
}

/// The Mac name this Mac's marker shows (from a fresh open's lock record).
fn marker_name_of_this_mac(e: &Env) -> String {
    let probe = e.project("probe", COMPANY);
    let mut s = e.serve(&probe, &[]);
    s.wait_serving();
    let name = marker(&probe).mac_name;
    s.stop(&probe);
    name
}

// ------------------------------------------------------------ 1.6, 1.8

#[test]
fn serve_without_a_project_is_unchanged() {
    let e = Env::new();
    let dir = e.dir.path().join("cwd");
    std::fs::create_dir(&dir).unwrap();
    let mut child = e
        .cmd(&["serve", "--no-browser", "--port", "0"])
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    // Story 2.2 review: even with no project, the bound port is recorded
    // in the user-level folder of running servers, under the process id.
    let port = line
        .split("serving on http://127.0.0.1:")
        .nth(1)
        .unwrap_or_default()
        .trim()
        .to_string();
    let recorded = am_domain::runtime::AppDataLayout::new(e.app_data())
        .serving_dir()
        .join(child.id().to_string());
    let seen = std::fs::read_to_string(&recorded);
    let recorded_mode = mode(&recorded);
    let _ = child.kill();
    let _ = child.wait();
    assert!(line.contains("serving on http://127.0.0.1:"), "{line}");
    assert_eq!(
        seen.unwrap_or_default().trim(),
        port,
        "{}",
        recorded.display()
    );
    assert_eq!(recorded_mode, 0o600);
    assert!(names(&dir).is_empty());
    assert!(!e.base().dir().exists());
}

#[test]
fn serve_with_a_missing_project_folder_is_a_usage_error() {
    let e = Env::new();
    for args in [
        &["serve", "--no-browser", "--port", "0", "--project"][..],
        &["serve", "--project", "--no-browser", "--port", "0"][..],
        &["serve", "--no-browser", "--take-over"][..],
    ] {
        let out = e.cmd(args).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {err}");
        assert!(err.contains("usage: agentic serve"), "{err}");
        assert!(
            !String::from_utf8_lossy(&out.stdout).contains("serving on"),
            "{args:?}"
        );
    }
}

/// Story 1.8 (AD-16 startup rule): serve reconciles the config writer's
/// pending intents before it serves: one whose file holds its new bytes is
/// completed, one whose file does not is dropped, both audited by the system.
#[test]
fn serve_reconciles_interrupted_config_writes_at_start() {
    use am_domain::{Actor, ConfigHistory, HistoryKind, NewIntent};
    use sha2::{Digest, Sha256};

    let e = Env::new();
    let root = e.project("p", COMPANY);
    let id = e.open_once(&root);
    let company = std::fs::read(root.join("company.yaml")).unwrap();
    let layout = e.base().project(&id);
    let sha = |b: &[u8]| hex::encode(Sha256::digest(b));
    let new = [company.clone(), b"description: New\n".to_vec()].concat();
    // The file already holds the new bytes (a crash after the rename).
    std::fs::write(root.join("company.yaml"), &new).unwrap();
    let (done, dropped) = {
        let (store, _) = am_store::open_runtime(&layout, "seed".into()).unwrap();
        let history = am_store::StoreConfigHistory::new(&store).unwrap();
        let intent = |before: &[u8], after: &[u8]| NewIntent {
            file: "company.yaml".into(),
            kind: HistoryKind::Edit,
            ref_entry: None,
            before_sha256: sha(before),
            after_sha256: sha(after),
            before: before.to_vec(),
            after: after.to_vec(),
            diff: String::new(),
            audit: Vec::new(),
            tracked_before_sha256: None,
        };
        let owner = Actor::Human {
            person: "owner".into(),
            hat: "Owner".into(),
        };
        let done = history
            .begin_intent(owner.clone(), intent(&company, &new))
            .unwrap();
        let dropped = history
            .begin_intent(owner, intent(&new, b"schema_version: 1\n"))
            .unwrap();
        (done, dropped)
    };
    // Story 5.10: a file a stopped removal left aside, its name taken.
    let aside = root.join(".company.yaml.am-removing");
    std::fs::write(&aside, "Older.").unwrap();

    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    assert!(
        serve
            .seen
            .iter()
            .any(|l| l.contains(".company.yaml.am-removing") && l.contains("move it back")),
        "{:?}",
        serve.seen
    );
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), "Older.");
    assert!(
        serve.seen.iter().any(
            |l| l.contains("completed the interrupted write of company.yaml") && l.contains(&done)
        ),
        "{:?}",
        serve.seen
    );
    assert!(
        serve
            .seen
            .iter()
            .any(|l| l.contains("dropped the unwritten config change") && l.contains(&dropped)),
        "{:?}",
        serve.seen
    );
    serve.stop(&root);

    let (store, _) = am_store::open_runtime(&layout, "check".into()).unwrap();
    let history = am_store::StoreConfigHistory::new(&store).unwrap();
    assert!(history.pending_intents().unwrap().is_empty());
    let entries = history.entries(None).unwrap();
    assert!(entries.iter().any(|en| en.id == done), "{entries:?}");
    assert_eq!(std::fs::read(root.join("company.yaml")).unwrap(), new);
}

/// Story 12.1: a load the last process left running is ended when serve
/// starts, or its Source could never be loaded again.
#[test]
fn a_serve_start_ends_a_load_left_running() {
    use am_store::{LoadCommand, WriteCommand};
    let e = Env::new();
    let root = e.project("p", COMPANY);
    let layout = e.base().project(&e.open_once(&root));
    {
        let (store, _) = am_store::open_runtime(&layout, "seed".into()).unwrap();
        let owner = am_domain::Actor::Human {
            person: "owner".into(),
            hat: "Owner".into(),
        };
        let begin = LoadCommand::Begin {
            run_id: am_store::new_id(),
            step_run_id: am_store::new_id(),
            source_id: "listing".into(),
            origin: "manual".into(),
        };
        store
            .writer()
            .exec(owner, WriteCommand::Load(begin))
            .unwrap();
    }
    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    // Read while it serves: a clean stop would end the load too.
    let db = rusqlite::Connection::open_with_flags(
        layout.state_db(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let status: String = db
        .query_row("SELECT status FROM runs WHERE kind = 'load'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(status, "failed");
    drop(db);
    serve.stop(&root);
}

/// Story 12.30 (DR-579, AD-20): the server took a Stop everything and could
/// not write it down. Its drop folders hold too, for as long as its scheduler
/// does: until it is started again. The person is told that it was not saved.
#[test]
fn a_stop_that_could_not_be_saved_holds_the_drop_folders_until_a_restart() {
    use am_store::{GrantApproval, GrantReason, Reader};
    const SOURCE: &str = "kept";
    let e = Env::new();
    let root = e.dir.path().join("projects/p");
    am_testkit::copy_tree(&am_testkit::fixture("projects/drop-folder"), &root);
    let root = root.canonicalize().unwrap();
    let layout = e.base().project(&e.open_once(&root));
    let (store, _) = am_store::open_runtime(&layout, "seed".into()).unwrap();
    let confirmed = GrantApproval {
        reason: GrantReason::FirstLoad,
        files: am_config::grant_files(&root),
        outside_edits: Vec::new(),
        widened: Vec::new(),
    };
    let owner = am_domain::HumanActor::new("owner", "Owner");
    store
        .writer()
        .approve_grant_set(owner.into(), confirmed)
        .unwrap();
    drop(store);

    let put = |name: &str| {
        let path = layout.drop(SOURCE).join(name);
        // Not a kind that needs the parser.
        std::fs::write(&path, format!("\u{89}PNG {name}")).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .unwrap();
    };
    let reader = || Reader::open(&layout.state_db()).unwrap();
    let loads = || reader().load_runs(SOURCE).unwrap().len();
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + WAIT;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };

    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    until("the drop folder", &|| layout.drop(SOURCE).is_dir());
    put("before.png");
    until("the watch's first load", &|| loads() == 1);

    let db = rusqlite::Connection::open(layout.state_db()).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    )
    .unwrap();
    if cfg!(target_os = "macos") {
        let stop = ["stop", "--project", root.to_str().unwrap()];
        let ran = e.cmd(&stop).stdin(Stdio::null()).output().unwrap();
        let told = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(ran.status.code(), Some(1), "{told}");
        assert!(
            told.contains("its stop flag is not written yet (it holds until it restarts)"),
            "{told}"
        );
    } else {
        // AD-47: `agentic stop` asks a server only on macOS so far.
        let holder = am_store::lock_holder(&layout).unwrap();
        let request = am_store::StopRequest {
            pid: holder.pid,
            started_at: holder.started_at,
            runs: vec![],
            nonce: "nonce-test-1".into(),
        };
        let path = am_store::write_stop_request(&layout, &request).unwrap();
        until("the request to be taken", &|| !path.exists());
        std::thread::sleep(Duration::from_secs(1));
    }
    assert!(reader().global_stop().unwrap().is_none(), "it was saved");

    put("after.png");
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(loads(), 1, "a load started by itself after the stop");
    serve.stop(&root);

    db.execute_batch("DROP TRIGGER no_stop").unwrap();
    drop(db);
    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    until("the load after a restart", &|| loads() == 2);
    serve.stop(&root);
}

/// One request to the server on `port`: the status, the head and the body.
fn ask(
    port: u16,
    (method, path): (&str, &str),
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, String, String) {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(WAIT)).unwrap();
    let extra: String = headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}\r\n"))
        .collect();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut raw = String::new();
    s.read_to_string(&mut raw).unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, head.to_string(), body.to_string())
}

/// Story 12.32 (DR-586, DR-589; AD-20): Stop all in the app when its flag
/// cannot be written. The answer says that the stop is in force now, was not
/// saved and will not hold after a restart; no schedule fires and no dropped
/// file is loaded until then. A stop saved later, and its release, do not end
/// it: the release, the app's state, `agentic status` and `agentic stop` all
/// say so.
#[test]
fn a_stop_all_in_the_app_that_could_not_be_saved_holds_until_a_restart() {
    use am_store::{GrantApproval, GrantReason, Reader};
    const SOURCE: &str = "kept";
    const STOP: &str = "/api/v1/stop";
    let e = Env::new();
    let root = e.dir.path().join("projects/p");
    am_testkit::copy_tree(&am_testkit::fixture("projects/drop-folder"), &root);
    std::fs::write(
        root.join("workflows/timed.yaml"),
        "schema_version: 2\nname: Timed\nteam: core\ndescription: One step on a schedule.\ntriggers:\n  - schedule:\n      cron: \"0 0 1 1 *\"\n      catch_up: once\nsteps:\n  - id: say\n    seat: keeper\n    instruction: Say hello in one line.\n",
    )
    .unwrap();
    let root = root.canonicalize().unwrap();
    let layout = e.base().project(&e.open_once(&root));
    let (store, _) = am_store::open_runtime(&layout, "seed".into()).unwrap();
    let confirmed = GrantApproval {
        reason: GrantReason::FirstLoad,
        files: am_config::grant_files(&root),
        outside_edits: Vec::new(),
        widened: Vec::new(),
    };
    let owner = am_domain::HumanActor::new("owner", "Owner");
    store
        .writer()
        .approve_grant_set(owner.into(), confirmed)
        .unwrap();
    drop(store);

    let put = |name: &str| {
        let path = layout.drop(SOURCE).join(name);
        // Not a kind that needs the parser.
        std::fs::write(&path, format!("\u{89}PNG {name}")).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .unwrap();
    };
    let reader = || Reader::open(&layout.state_db()).unwrap();
    let loads = || reader().load_runs(SOURCE).unwrap().len();
    // Why each due fire of the schedule started nothing.
    let skips = || -> Vec<String> {
        let mut out = Vec::new();
        reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .filter(|l| l.contains("trigger.") && l.contains("skipped"))
            .map(str::to_string)
            .collect()
    };
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + WAIT;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let status = || {
        let args = ["status", "--project", root.to_str().unwrap()];
        let ran = e.cmd(&args).stdin(Stdio::null()).output().unwrap();
        assert!(ran.status.success(), "{ran:?}");
        String::from_utf8(ran.stdout).unwrap()
    };

    let mut serve = e.serve(&root, &[]);
    let port = serve.wait_serving();
    until("the drop folder", &|| layout.drop(SOURCE).is_dir());
    put("before.png");
    until("the watch's first load", &|| loads() == 1);
    until("the schedule", &|| {
        !reader().schedules().unwrap().is_empty()
    });
    assert!(!status().contains("everything is stopped"), "{}", status());

    let db = rusqlite::Connection::open(layout.state_db()).unwrap();
    db.busy_timeout(WAIT).unwrap();
    // No run of the schedule's workflow is ever written, so no model is
    // asked; a start that is tried is a skip `not_started`.
    db.execute_batch(
        "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;
         CREATE TRIGGER no_run BEFORE INSERT ON runs WHEN NEW.workflow = 'timed'
         BEGIN SELECT RAISE(ABORT, 'test fault: no run'); END;",
    )
    .unwrap();
    let app_data = am_domain::runtime::AppDataLayout::new(e.app_data());
    let token = std::fs::read_to_string(app_data.cli_token(serve.pid())).unwrap();
    let by_token = [("X-AM-CLI-Token", token.trim())];

    let (code, _, said) = ask(port, ("POST", STOP), &by_token, "{}");
    assert_eq!(code, 500, "{said}");
    assert!(reader().global_stop().unwrap().is_none(), "it was saved");

    put("after.png");
    db.execute(
        "UPDATE triggers SET state = 'active', next_fire = ?1",
        [am_store::ts(
            am_store::now() - jiff::SignedDuration::from_secs(5),
        )],
    )
    .unwrap();
    until("the due fire", &|| !skips().is_empty());
    std::thread::sleep(Duration::from_secs(4));
    let held = skips()[0].contains("stopped");
    assert_eq!(
        (loads(), held),
        (1, true),
        "the loads, and whether the stop held the schedule: {:?}",
        skips()
    );
    for words in [
        "stop-not-persisted",
        "in force now",
        "could not be saved",
        "will not hold after a restart",
    ] {
        assert!(said.contains(words), "`{words}` in: {said}");
    }

    let (_, _, state) = ask(port, ("GET", STOP), &by_token, "");
    assert!(state.contains("\"held\":false"), "{state}");
    assert!(state.contains("\"heldUntilRestart\":true"), "{state}");
    let told = status();
    assert!(told.contains("could not be saved"), "{told}");
    assert!(told.contains("restart"), "{told}");
    assert!(!told.contains("--release"), "{told}");

    // A stop that is saved, on top of it.
    db.execute_batch("DROP TRIGGER no_stop").unwrap();
    let (code, _, said) = ask(port, ("POST", STOP), &by_token, "{}");
    assert_eq!(code, 200, "{said}");
    assert!(said.contains("could not be saved"), "{said}");
    let told = status();
    assert!(told.contains("--release"), "{told}");
    assert!(told.contains("could not be saved"), "{told}");
    if cfg!(target_os = "macos") {
        let stop = ["stop", "--project", root.to_str().unwrap()];
        let ran = e.cmd(&stop).stdin(Stdio::null()).output().unwrap();
        let told = String::from_utf8_lossy(&ran.stdout);
        assert_eq!(ran.status.code(), Some(0), "{told}");
        assert!(told.contains("could not be saved"), "{told}");
    }

    // Its release, as the person in the app.
    let (cookie, csrf) = signed_in(&mut serve, port);
    let origin = format!("http://127.0.0.1:{port}");
    let as_the_person = [
        ("Cookie", cookie.as_str()),
        ("X-AM-CSRF", csrf.as_str()),
        ("Origin", origin.as_str()),
    ];
    let release = ("POST", "/api/v1/stop/release");
    let (code, _, said) = ask(port, release, &as_the_person, "{}");
    assert_eq!(code, 200, "{said}");
    assert!(said.contains("\"held\":true"), "{said}");
    assert!(said.contains("still holds"), "{said}");
    assert!(said.contains("restart"), "{said}");
    assert!(reader().global_stop().unwrap().is_none(), "still saved");
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(loads(), 1, "the release let the drop folders go");
    let told = status();
    assert!(told.contains("could not be saved"), "{told}");
    let (code, _, said) = ask(port, release, &as_the_person, "{}");
    assert_eq!(code, 409, "{said}");
    assert!(said.contains("restart"), "{said}");
    serve.stop(&root);

    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    until("the load after a restart", &|| loads() == 2);
    let told = status();
    assert!(!told.contains("everything is stopped"), "{told}");
    serve.stop(&root);
}

/// Story 12.42 (DR-621): the stop could not be saved and the run in the queue
/// could not be cancelled. Until it is, the answer, the app's state, `agentic
/// status` and `agentic stop` say that it can start after a restart; the
/// running server cancels it by itself as soon as it can be written. A server
/// that ends before that says so in its log and on its error output.
#[test]
fn a_server_cancels_the_queued_runs_of_an_unsaved_stop_or_says_that_they_can_start() {
    use am_store::Reader;
    const STOP: &str = "/api/v1/stop";
    const CAN_START: &str = "can start after a restart";
    const ENDED: &str = "The server has ended";
    const NO_CANCEL: &str =
        "CREATE TRIGGER no_cancel BEFORE UPDATE ON runs WHEN NEW.status = 'cancelled'
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;";
    let e = Env::new();
    let root = e.dir.path().join("projects/p");
    am_testkit::copy_tree(&am_testkit::fixture("projects/drop-folder"), &root);
    std::fs::write(
        root.join("workflows/timed.yaml"),
        "schema_version: 2\nname: Timed\nteam: core\ndescription: One step on a schedule.\ntriggers:\n  - schedule:\n      cron: \"0 0 1 1 *\"\n      catch_up: once\nsteps:\n  - id: say\n    seat: keeper\n    instruction: Say hello in one line.\n",
    )
    .unwrap();
    let root = root.canonicalize().unwrap();
    let layout = e.base().project(&e.open_once(&root));
    let (store, _) = am_store::open_runtime(&layout, "seed".into()).unwrap();
    let confirmed = am_store::GrantApproval {
        reason: am_store::GrantReason::FirstLoad,
        files: am_config::grant_files(&root),
        outside_edits: Vec::new(),
        widened: Vec::new(),
    };
    let owner = am_domain::HumanActor::new("owner", "Owner");
    store
        .writer()
        .approve_grant_set(owner.into(), confirmed)
        .unwrap();
    drop(store);
    let reader = || Reader::open(&layout.state_db()).unwrap();
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + WAIT;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let status = || {
        let args = ["status", "--project", root.to_str().unwrap()];
        let ran = e.cmd(&args).stdin(Stdio::null()).output().unwrap();
        assert!(ran.status.success(), "{ran:?}");
        String::from_utf8(ran.stdout).unwrap()
    };
    let run = |id: &str| reader().run(id).unwrap().unwrap().status;

    let mut serve = e.serve(&root, &[]);
    let port = serve.wait_serving();
    until("the schedule", &|| {
        !reader().schedules().unwrap().is_empty()
    });
    let db = rusqlite::Connection::open(layout.state_db()).unwrap();
    db.busy_timeout(WAIT).unwrap();
    // One catch-up run of the active schedule, queued behind a run that goes
    // on, so nothing starts it.
    let queue = |id: &str| {
        db.execute(
            "INSERT INTO runs (id, workflow, origin, status, created_at, updated_at)
             VALUES (?1, 'timed', 'catch-up', 'queued', ?2, ?2)",
            [id, &am_store::ts(am_store::now())],
        )
        .unwrap();
        db.execute(
            "INSERT INTO fires (trigger_id, scheduled_for, fired_at, kind, run_id)
             SELECT id, ?2, ?2, 'catch_up', ?1 FROM triggers",
            [id, &am_store::ts(am_store::now())],
        )
        .unwrap();
    };
    db.execute_batch(
        "BEGIN IMMEDIATE;
         INSERT INTO runs (id, workflow, origin, status, created_at, updated_at)
         VALUES ('r-before', 'timed', 'manual', 'running', '2026-12-01T09:00:00.000Z', '2026-12-01T09:00:00.000Z');
         UPDATE triggers SET state = 'active', next_fire = '2099-01-01T00:00:00.000Z';
         CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;
         COMMIT;",
    )
    .unwrap();
    queue("r-one");
    db.execute_batch(NO_CANCEL).unwrap();
    let app_data = am_domain::runtime::AppDataLayout::new(e.app_data());
    let token = std::fs::read_to_string(app_data.cli_token(serve.pid())).unwrap();
    let by_token = [("X-AM-CLI-Token", token.trim())];
    let owed = || {
        let (_, _, state) = ask(port, ("GET", STOP), &by_token, "");
        state.contains("\"queuedCancelOwed\":true")
    };

    let waits = reader().queued_that_a_stop_cancels().unwrap();
    assert_eq!((run("r-one").as_str(), waits), ("queued", 1));

    let (code, _, said) = ask(port, ("POST", STOP), &by_token, "{}");
    assert_eq!(code, 500, "{said}");
    assert!(said.contains(CAN_START), "{said}");
    assert!(owed(), "the app's state does not say it");
    assert!(status().contains(CAN_START), "{}", status());
    if cfg!(target_os = "macos") {
        let stop = ["stop", "--project", root.to_str().unwrap()];
        let ran = e.cmd(&stop).stdin(Stdio::null()).output().unwrap();
        let told = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(ran.status.code(), Some(1), "{told}");
        assert!(told.contains(CAN_START), "{told}");
    }
    assert_eq!(run("r-one"), "queued");

    // The cancel can be written again, and nothing else is asked.
    db.execute_batch("DROP TRIGGER no_cancel").unwrap();
    until("the cancel", &|| run("r-one") == "cancelled");
    until("the state", &|| !owed());
    let told = status();
    assert!(told.contains("could not be saved"), "{told}");
    assert!(!told.contains(CAN_START), "{told}");

    // A second one, whose cancel never can be.
    queue("r-two");
    db.execute_batch(NO_CANCEL).unwrap();
    let (code, _, said) = ask(port, ("POST", STOP), &by_token, "{}");
    assert_eq!(code, 500, "{said}");
    serve.stop(&root);
    assert_eq!(run("r-two"), "queued");
    let shown: Vec<String> = serve.lines.iter().collect();
    let last = |lines: &str| {
        let line = lines.lines().find(|l| l.contains(ENDED));
        line.is_some_and(|l| l.contains(CAN_START))
    };
    assert!(last(&shown.join("\n")), "{shown:#?}");
    let log = std::fs::read_to_string(layout.logs().join(am_app::logging::LOG_FILE)).unwrap();
    assert!(last(&log), "{log}");
}

/// Story 12.40 (DR-605): "Test this model" on an Account off this Mac asks
/// the same hold as the stop route sets, in the real server. The project was
/// never approved, which refuses the test right after the stop is asked: even
/// one that is let go on asks no Keychain and sends nothing.
#[tokio::test]
async fn a_paid_test_in_the_app_is_refused_after_a_stop_that_was_not_saved() {
    let e = Env::new();
    let root = project_with_a_paid_account(&e).await;
    let mut serve = e.serve(&root, &[]);
    let port = serve.wait_serving();
    let (cookie, csrf) = signed_in(&mut serve, port);
    let origin = format!("http://127.0.0.1:{port}");
    let person = [
        ("Cookie", cookie.as_str()),
        ("X-AM-CSRF", csrf.as_str()),
        ("Origin", origin.as_str()),
    ];
    let cost = shown_cost(&test_the_model(port, &person, ""));
    let before = test_the_model(port, &person, &cost);
    assert!(before.contains("is not probed"), "{before}");
    assert!(!before.contains("could not be saved"), "{before}");

    break_the_stop_flag(&e, &root);
    let (code, _, said) = ask(port, ("POST", "/api/v1/stop"), &person, "{}");
    assert_eq!(code, 500, "{said}");
    refused_until_a_restart(&test_the_model(port, &person, &cost));
    serve.stop(&root);
}

/// Story 12.48 (DR-634): the route of "Test this model" in the real server.
/// A key for a model is answered 409 in the app's words, and is not in the
/// answer, the server's output, its log, the open database, its WAL or the
/// audit export. The Account's host does not exist, and no key is stored.
#[tokio::test]
async fn a_key_named_as_the_model_of_a_test_is_refused_by_the_route() {
    let e = Env::new();
    let root = project_with_a_paid_account(&e).await;
    let mut serve = e.serve(&root, &[]);
    let port = serve.wait_serving();
    let (cookie, csrf) = signed_in(&mut serve, port);
    let origin = format!("http://127.0.0.1:{port}");
    let person = [
        ("Cookie", cookie.as_str()),
        ("X-AM-CSRF", csrf.as_str()),
        ("Origin", origin.as_str()),
    ];
    let layout = e.layout(&root);
    let mut said = Vec::new();
    for canary in key_names::CANARIES {
        for account in ["router", "no-such"] {
            let body = serde_json::json!({"account": account, "model": canary, "cost": ""});
            let route = ("POST", "/api/v1/seats/scout/test-model");
            let (code, head, words) = ask(port, route, &person, &body.to_string());
            said.push((canary, code, format!("{head}{words}")));
        }
    }
    assert!(layout.state_db().with_extension("db-wal").exists());
    let log = layout.logs().join(am_app::logging::LOG_FILE);
    assert!(log.exists(), "the log is among the files");
    let files = key_names::files_under(e.dir.path());
    for (canary, code, words) in said {
        let places = key_names::places_of(&files, Some(&layout.state_db()), canary);
        assert!(places.is_empty(), "{places:?}");
        assert_eq!(code, 409, "{words}");
        assert!(words.contains("test-refused"), "{words}");
        key_names::refuses_a_key(&words, canary);
    }
    serve.stop(&root);
    while let Ok(line) = serve.lines.recv_timeout(Duration::from_secs(1)) {
        serve.seen.push(line);
    }
    let printed = serve.seen.join("\n");
    assert!(!printed.contains("Q7z"), "{printed}");
}

/// Story 12.49 (DR-653): an approved copy of a config file that holds a key
/// as a model's name, put there as a project approved before this story has
/// it: the start and `agentic status` say how many and what to do, and never
/// the name. A project with none says nothing of it.
#[test]
fn a_start_and_status_count_the_keys_an_approved_copy_holds() {
    let e = Env::new();
    let root = e.valid("counted");
    e.open_once(&root);
    let status = |root: &Path| {
        let out = e
            .cmd(&["status", "--project", root.to_str().unwrap()])
            .output()
            .unwrap();
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    };
    let advice = "replace the key at its provider";
    assert!(!status(&root).contains(advice), "{}", status(&root));

    let mut files = am_config::grant_files(&root);
    let prices = files.get_mut("models/prices.yaml").unwrap();
    *prices = String::from_utf8(prices.clone())
        .unwrap()
        .replace("example-large", "vendor/sk-Q7zcanary9")
        .into_bytes();
    let store = am_store::Store::open(&e.layout(&root).state_db()).unwrap();
    store
        .writer()
        .approve_grant_set(
            am_domain::HumanActor::new("owner", "Owner").into(),
            am_store::GrantApproval {
                reason: am_store::GrantReason::FirstLoad,
                files,
                outside_edits: Vec::new(),
                widened: Vec::new(),
            },
        )
        .unwrap();
    drop(store);

    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    serve.stop(&root);
    while let Ok(line) = serve.lines.recv_timeout(Duration::from_secs(1)) {
        serve.seen.push(line);
    }
    for said in [serve.seen.join("\n"), status(&root)] {
        assert!(said.contains(advice), "{said}");
        assert!(said.contains("1 stored model name "), "{said}");
        assert!(!said.contains("Q7z"), "{said}");
    }
}

/// The lines the server in this process prints, and its project's writer.
static PRINTED: Mutex<String> = Mutex::new(String::new());
static WRITER: Mutex<Option<am_store::Writer>> = Mutex::new(None);

fn printed() -> String {
    PRINTED.lock().unwrap().clone()
}

fn print(text: &str) {
    PRINTED.lock().unwrap().push_str(text);
}

struct Printing;

impl Write for Printing {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        print(&String::from_utf8_lossy(buf));
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `agentic serve` itself ([`am_app::serve`]) on `root`, in this process and
/// on a thread of its own, so that the test gets the project's writer.
fn serve_in_this_process(e: &Env, root: &Path) -> std::thread::JoinHandle<i32> {
    use am_testkit::{FakeEgress, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
    let places = places_of(e);
    let args = ["--no-browser", "--port", "0", "--project"].map(String::from);
    let args = [&args[..], &[root.to_str().unwrap().to_string()]].concat();
    std::thread::spawn(move || {
        let parts = am_app::serve::ServeParts {
            owner: am_app::cli::OwnerSide {
                places,
                identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
                terminal: Box::new(FakeTerminal::new()),
            },
            secrets: FakeSecretStore::new(),
            egress: Arc::new(|_, _, _| FakeEgress::new()),
            output: am_app::serve::ServeOutput {
                say: |line| print(&format!("{line}\n")),
                warn: |line| print(&format!("{line}\n")),
                stdout: || Box::new(Printing),
            },
            extend: |builder, _, _, store| {
                *WRITER.lock().unwrap() = Some(store.writer());
                builder
            },
            locale: Default::default,
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(am_app::serve::serve(&args, parts))
    })
}

/// A call of an external-effect tool that waits for a person: its item.
fn a_held_call(e: &Env, root: &Path, writer: &am_store::Writer) -> String {
    use am_store::{WriteCommand, new_id};
    let engine = || am_domain::Actor::System {
        component: "engine".into(),
    };
    let run_id = new_id();
    let create = WriteCommand::CreateRun {
        run_id: run_id.clone(),
        workflow: "gated".into(),
        origin: "manual".into(),
        steps: vec!["draft".into()],
        config_hash: None,
        accounts_sha256: None,
        destinations: vec![],
        branches: vec![],
        hand_offs: vec![],
    };
    writer.exec(engine(), create).unwrap();
    let reader = am_store::Reader::open(&e.layout(root).state_db()).unwrap();
    let step_run_id = reader.steps(&run_id).unwrap()[0].id.clone();
    let start = WriteCommand::StartAttempt {
        step_run_id: step_run_id.clone(),
        inputs: vec![],
        taint: am_domain::Taint::Clean,
        prompt: vec![],
        writes: am_store::AttemptWrites {
            seat: "scout".into(),
            table: None,
            document: None,
        },
        started_at: am_store::now(),
    };
    writer.exec(engine(), start).unwrap();
    let item = new_id();
    let hold = WriteCommand::HoldExternalCall {
        step_run_id,
        call: am_store::HeldCall {
            tool_call_id: new_id(),
            call_seq: 1,
            model_call_id: "call-1".into(),
            tool: "fixture_send".into(),
            host: Some("effect.invalid".into()),
            arguments_json: "{\"n\":1}".into(),
        },
        item: am_store::NewInboxItem {
            id: item.clone(),
            kind: am_domain::InboxKind::Approval,
            payload: None,
            taint: am_domain::Taint::Clean,
            title: "Approve the call?".into(),
            body: "Nothing was run.".into(),
            max_returns: None,
        },
    };
    writer.exec(engine(), hold).unwrap();
    item
}

/// Story 12.39 (DR-611; owner, 2027-01-01): the hold that the project's
/// writer sets is the one that Approve once and a paid test ask, through
/// `serve`'s own wiring. Only the writer is told of the stop here: no route
/// and no loop is, which would set the app's hold themselves and hide a
/// second one.
#[tokio::test]
async fn a_hold_the_writer_sets_refuses_approve_once_and_a_paid_test() {
    let e = Env::new();
    let root = project_with_a_paid_account(&e).await;
    let server = serve_in_this_process(&e, &root);
    let deadline = Instant::now() + WAIT;
    let pairing = |text: &str| {
        let line = text.lines().find(|l| l.contains("pairing code"))?;
        base32_words(line).into_iter().next()
    };
    let code = loop {
        if let Some(code) = pairing(&printed()) {
            break code;
        }
        assert!(
            Instant::now() < deadline && !server.is_finished(),
            "{}",
            printed()
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    let text = printed();
    let port = text.split_once("serving on http://127.0.0.1:").unwrap().1;
    let port: u16 = port.lines().next().unwrap().parse().unwrap();
    let (cookie, csrf) = paired(port, &code);
    let origin = format!("http://127.0.0.1:{port}");
    let person = [
        ("Cookie", cookie.as_str()),
        ("X-AM-CSRF", csrf.as_str()),
        ("Origin", origin.as_str()),
    ];
    let writer = WRITER.lock().unwrap().take().unwrap();
    let item = a_held_call(&e, &root, &writer);
    let approve = || {
        let path = format!("/api/v1/inbox/{item}/resolve");
        let body = "{\"decision\":\"approve_once\"}";
        let (code, _, said) = ask(port, ("POST", &path), &person, body);
        (code, said)
    };

    // Before the stop both are refused for other reasons (no such tool in
    // this server; a project never approved), so neither sends anything.
    let (_, said) = approve();
    assert!(said.contains("This call cannot be approved"), "{said}");
    let cost = shown_cost(&test_the_model(port, &person, ""));
    let before = test_the_model(port, &person, &cost);
    assert!(before.contains("is not probed"), "{before}");
    assert!(!before.contains("could not be saved"), "{before}");

    break_the_stop_flag(&e, &root);
    let owner = am_domain::HumanActor::new("owner", "Owner");
    let stop = am_store::WriteCommand::SetGlobalStop { nonce: None };
    writer.exec(owner.into(), stop).unwrap_err();

    // Both are asked before either is judged, so a failure names both.
    let (code, approved) = approve();
    let tested = test_the_model(port, &person, &cost);
    let holds = |said: &str| said.contains("could not be saved");
    assert_eq!(
        (code, holds(&approved), holds(&tested)),
        (409, true, true),
        "Approve once: {approved}\nthe paid test: {tested}"
    );
    assert!(approved.contains("stop-holds"), "{approved}");
    refused_until_a_restart(&tested);

    // The server gives up the store only when no writer is left.
    drop(writer);
    kill(std::process::id(), "-TERM");
    assert_eq!(server.join().unwrap(), 0, "{}", printed());
}

/// Story 12.41 (DR-613): that hold is also the one that the scheduler, the
/// run driver and the Sources ask, as `serve` wires them. Only the writer is
/// told of the stop.
#[tokio::test]
async fn a_hold_the_writer_sets_holds_the_scheduler_the_runs_and_the_sources() {
    use am_testkit::{FakeEgress, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
    let e = Env::new();
    let root = e.dir.path().join("projects/p");
    am_testkit::copy_tree(&am_testkit::fixture("projects/drop-folder"), &root);
    let root = root.canonicalize().unwrap();
    let yearly = "schedule:\n      cron: \"0 0 1 1 *\"\n      catch_up: once\n";
    let workflow = format!(
        "schema_version: 2\nname: Timed\nteam: core\ndescription: One step on a schedule.\ntriggers:\n  - {yearly}steps:\n  - id: say\n    seat: keeper\n    instruction: Say hello in one line.\n"
    );
    std::fs::write(root.join("workflows/timed.yaml"), workflow).unwrap();
    let source = root.join("sources/kept.yaml");
    let text = std::fs::read_to_string(&source).unwrap();
    std::fs::write(&source, format!("{text}trigger:\n    {yearly}")).unwrap();

    let places = places_of(&e);
    let identity = Arc::new(FakeProjectIdentity::new("Test Mac"));
    let request = am_app::runtime::OpenRequest {
        root: root.clone(),
        confirm_move: false,
        take_over: false,
    };
    let mut prompt = am_app::runtime::TerminalPrompt;
    let opened = am_app::runtime::open_project(&places, &*identity, &request, &mut prompt).unwrap();
    let parts = am_app::serve::ServeParts {
        owner: am_app::cli::OwnerSide {
            places,
            identity,
            terminal: Box::new(FakeTerminal::new()),
        },
        secrets: FakeSecretStore::new(),
        egress: Arc::new(|_, _, _| FakeEgress::new()),
        output: am_app::serve::ServeOutput {
            say: |_| {},
            warn: |_| {},
            stdout: || Box::new(std::io::sink()),
        },
        extend: |builder, _, _, _| builder,
        locale: Default::default,
    };
    let attached = am_app::serve::testing::attach(parts, &opened, &root).unwrap();
    let mut schedules = attached.schedules;
    // The config's schedules arrive.
    schedules.tick().await.unwrap();
    assert!(!schedules.held());

    break_the_stop_flag(&e, &root);
    let owner = am_domain::HumanActor::new("owner", "Owner");
    let stop = am_store::WriteCommand::SetGlobalStop { nonce: None };
    opened.store.writer().exec(owner.into(), stop).unwrap_err();
    let scheduler = schedules.held();

    // The scheduler's own hold would keep a due fire from the other two:
    // here alone it is taken away, so that each answers for itself.
    let mut schedules = schedules.holding(am_engine::scheduler::UnsavedStop::default());
    let due = am_store::ts(am_store::now() - jiff::SignedDuration::from_secs(5));
    let db = rusqlite::Connection::open(opened.layout.state_db()).unwrap();
    let set_due = "UPDATE triggers SET state = 'active', next_fire = ?1";
    let moved = db.execute(set_due, [due]).unwrap();
    assert_eq!(moved, 2, "the workflow's schedule and the Source's");
    schedules.tick().await.unwrap();
    let reader = opened.store.reader().unwrap();
    // Why the due fire of `workflow` started nothing.
    let skipped = |workflow: &str| -> Vec<String> {
        let rows = reader.schedules().unwrap();
        let row = rows.iter().find(|r| r.workflow == workflow).unwrap();
        let skips = reader.audit_args("trigger.skipped", &row.id).unwrap();
        skips.iter().map(|a| a["reason"].clone()).collect()
    };
    let stopped = vec!["stopped".to_string()];
    assert_eq!(
        (scheduler, skipped("timed"), skipped("source:kept")),
        (true, stopped.clone(), stopped),
        "the scheduler, the run driver and the Sources"
    );
    attached.sources.close().await;
}

/// Story 12.41 (DR-613): and the one of the drop folders and of the app's
/// state, in a running server and told as above.
#[test]
fn a_hold_the_writer_sets_holds_the_drop_folders_and_the_apps_state() {
    use am_store::{GrantApproval, GrantReason, Reader};
    const SOURCE: &str = "kept";
    let e = Env::new();
    let root = e.dir.path().join("projects/p");
    am_testkit::copy_tree(&am_testkit::fixture("projects/drop-folder"), &root);
    let root = root.canonicalize().unwrap();
    let server = serve_in_this_process(&e, &root);
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + WAIT;
        while !done() {
            assert!(
                Instant::now() < deadline && !server.is_finished(),
                "waiting for {what}: {}",
                printed()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    const SERVING: &str = "serving on http://127.0.0.1:";
    until("the server", &|| {
        printed()
            .split_once(SERVING)
            .is_some_and(|(_, rest)| rest.contains('\n'))
    });
    let text = printed();
    let port = text.split_once(SERVING).unwrap().1.lines().next().unwrap();
    let port: u16 = port.parse().unwrap();
    let app_data = am_domain::runtime::AppDataLayout::new(e.app_data());
    let token = std::fs::read_to_string(app_data.cli_token(std::process::id())).unwrap();
    let state_holds = || {
        let by_token = [("X-AM-CLI-Token", token.trim())];
        let (code, _, said) = ask(port, ("GET", "/api/v1/stop"), &by_token, "");
        assert_eq!(code, 200, "{said}");
        said.contains("\"heldUntilRestart\":true")
    };

    let writer = WRITER.lock().unwrap().take().unwrap();
    let owner = || am_domain::HumanActor::new("owner", "Owner");
    let confirmed = GrantApproval {
        reason: GrantReason::FirstLoad,
        files: am_config::grant_files(&root),
        outside_edits: Vec::new(),
        widened: Vec::new(),
    };
    writer.approve_grant_set(owner().into(), confirmed).unwrap();
    let layout = e.layout(&root);
    let put = |name: &str| {
        let path = layout.drop(SOURCE).join(name);
        // Not a kind that needs the parser.
        std::fs::write(&path, format!("\u{89}PNG {name}")).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .unwrap();
    };
    let loads = || {
        let reader = Reader::open(&layout.state_db()).unwrap();
        reader.load_runs(SOURCE).unwrap().len()
    };
    until("the drop folder", &|| layout.drop(SOURCE).is_dir());
    put("before.png");
    until("the watch's first load", &|| loads() == 1);
    assert!(!state_holds());

    break_the_stop_flag(&e, &root);
    let stop = am_store::WriteCommand::SetGlobalStop { nonce: None };
    writer.exec(owner().into(), stop).unwrap_err();

    put("after.png");
    std::thread::sleep(Duration::from_secs(4));
    // Both are asked before either is judged, so a failure names both.
    assert_eq!(
        (loads() == 1, state_holds()),
        (true, true),
        "whether the drop folders hold, and the app's state"
    );

    // The server gives up the store only when no writer is left.
    drop(writer);
    kill(std::process::id(), "-TERM");
    assert_eq!(server.join().unwrap(), 0, "{}", printed());
}

/// Story 12.41 (DR-613): nothing else in the server's code makes a hold of
/// its own. A hold made beside the store's is never set by a stop, so what
/// asks it goes on. The ones left are replaced before they are asked, or
/// belong to no open project.
#[test]
fn no_part_of_the_server_makes_a_hold_of_its_own() {
    const MADE: &str = "UnsavedStop::default()";
    const LEFT: [(&str, &str); 3] = [
        // A command in a terminal: it asks the running server itself.
        ("am-app/src/accounts/probe.rs", "the terminal's probe"),
        // `serve` gives it the store's (`ProjectSources::holding`).
        ("am-app/src/web_sources.rs", "before `holding`"),
        // No project is open yet; `serve` gives the store's with it.
        ("am-server/src/state.rs", "before a project"),
    ];
    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push(path);
            }
        }
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for part in ["am-app/src", "am-server/src"] {
        sources(&crates.join(part), &mut files);
    }
    let mut made: Vec<String> = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        // A file's tests are its last module.
        let code = text.split("\n#[cfg(test)]\nmod ").next().unwrap();
        let name = path.strip_prefix(crates).unwrap().display().to_string();
        made.extend(code.matches(MADE).map(|_| name.clone()));
    }
    made.sort();
    assert_eq!(made, LEFT.map(|(file, _)| file));
}

fn places_of(e: &Env) -> am_app::runtime::Places {
    am_app::runtime::Places::under(e.base().dir().parent().unwrap(), &e.home())
}

/// From here on the flag of a Stop everything cannot be written.
fn break_the_stop_flag(e: &Env, root: &Path) {
    let db = rusqlite::Connection::open(e.layout(root).state_db()).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    )
    .unwrap();
}

/// "Test this model" on the paid Account, with the cost the person was shown.
fn test_the_model(port: u16, person: &[(&str, &str)], cost: &str) -> String {
    let body = serde_json::json!({"account": "router", "model": "router-model", "cost": cost});
    let route = ("POST", "/api/v1/seats/scout/test-model");
    ask(port, route, person, &body.to_string()).2
}

fn shown_cost(said: &str) -> String {
    said.split_once("was shown: ")
        .and_then(|(_, rest)| rest.split_once(". Nothing was sent"))
        .unwrap_or_else(|| panic!("{said}"))
        .0
        .to_string()
}

fn refused_until_a_restart(held: &str) {
    assert!(held.contains("could not be saved"), "{held}");
    assert!(held.contains("restart `agentic serve`"), "{held}");
    assert!(!held.contains("--release"), "{held}");
}

/// A project, never approved, with a seat and a priced model on the Account
/// `router`, which is off this Mac.
async fn project_with_a_paid_account(e: &Env) -> PathBuf {
    use am_domain::net::EgressDirectory;
    use am_domain::{AuditSink, EgressClient};
    use am_testkit::{FakeEgress, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
    let root = e.project(
        "p",
        "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: USD\nteams:\n  - id: core\n    name: Core team\n",
    );
    for (file, text) in [
        (
            "seats/scout.md",
            "---\nschema_version: 2\nname: Scout\nrole: Analyst\nteam: core\n---\nDo the work.\n",
        ),
        (
            "models/prices.yaml",
            "schema_version: 2\nupdated: 2026-11-25\nmodels:\n  - provider: openai-compatible\n    model: router-model\n    input_usd_per_mtok: 7.0\n    output_usd_per_mtok: 33.0\n",
        ),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let term = FakeTerminal::new();
    for line in ["router", "canary-serve-router-91c2", "yes"] {
        term.line(line);
    }
    let ctx = am_app::cli::AccountsContext {
        places: places_of(e),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term.clone()),
        secrets: FakeSecretStore::new(),
        egress: Arc::new(|_: Arc<dyn EgressDirectory>, _: Arc<dyn AuditSink>| {
            FakeEgress::new() as Arc<dyn EgressClient>
        }),
    };
    let add = [
        "add",
        "router",
        "--provider",
        "openai-compatible",
        "--base-url",
        "https://router.invalid/v1",
    ]
    .map(String::from);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = account_desk::accounts(&add, ctx, &mut out, &mut err).await;
    assert_eq!(code, 0, "setup: {}", String::from_utf8_lossy(&err));
    root
}

/// Pairs a browser with `serve`'s printed code: its cookie and CSRF value.
fn signed_in(serve: &mut Serve, port: u16) -> (String, String) {
    let line = serve.wait_line("pairing code", |l| {
        l.contains("pairing code") && !base32_words(l).is_empty()
    });
    paired(port, &base32_words(&line)[0])
}

/// Pairs a browser with the server on `port`: its cookie and CSRF value.
fn paired(port: u16, code: &str) -> (String, String) {
    let (code, head, said) = ask(
        port,
        ("POST", "/api/v1/pair"),
        &[("Origin", &format!("http://127.0.0.1:{port}"))],
        &format!("{{\"code\":\"{code}\"}}"),
    );
    assert_eq!(code, 200, "{said}");
    let cookie = head
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
        .and_then(|l| l.split_once(':'))
        .and_then(|(_, v)| v.split(';').next())
        .unwrap()
        .trim();
    let body: serde_json::Value = serde_json::from_str(&said).unwrap();
    (
        cookie.to_string(),
        body["csrf"].as_str().unwrap().to_string(),
    )
}

/// Story 12.33 (DR-587, AD-13): a file copied into a drop folder while the
/// app is closed is usually readable by other users (0644). The next start
/// makes it owner-only itself, with its bytes and its time as they were, and
/// loads it.
#[test]
fn a_copied_file_in_a_drop_folder_is_made_owner_only_and_loaded() {
    use am_store::{GrantApproval, GrantReason, Reader};
    const SOURCE: &str = "kept";
    let e = Env::new();
    let root = e.dir.path().join("projects/p");
    am_testkit::copy_tree(&am_testkit::fixture("projects/drop-folder"), &root);
    let root = root.canonicalize().unwrap();
    let layout = e.base().project(&e.open_once(&root));
    let (store, _) = am_store::open_runtime(&layout, "seed".into()).unwrap();
    let confirmed = GrantApproval {
        reason: GrantReason::FirstLoad,
        files: am_config::grant_files(&root),
        outside_edits: Vec::new(),
        widened: Vec::new(),
    };
    let owner = am_domain::HumanActor::new("owner", "Owner");
    store
        .writer()
        .approve_grant_set(owner.into(), confirmed)
        .unwrap();
    drop(store);

    let folder = layout.drop(SOURCE);
    for dir in [layout.drops(), folder.clone()] {
        if !dir.exists() {
            std::fs::create_dir(&dir).unwrap();
        }
        std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o700)).unwrap();
    }
    let path = folder.join("copied.png");
    // Not a kind that needs the parser.
    let bytes = "\u{89}PNG copied";
    std::fs::write(&path, bytes).unwrap();
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o644)).unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
        .unwrap();
    drop(file);
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();

    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    assert_eq!(mode(&path), 0o600);
    assert_eq!(std::fs::read(&path).unwrap(), bytes.as_bytes());
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        modified
    );
    let deadline = Instant::now() + WAIT;
    let loads = || {
        Reader::open(&layout.state_db())
            .unwrap()
            .load_runs(SOURCE)
            .unwrap()
            .len()
    };
    while loads() == 0 {
        assert!(Instant::now() < deadline, "the copied file was not loaded");
        std::thread::sleep(Duration::from_millis(50));
    }
    serve.stop(&root);
}

/// Every file at any depth under `dir`.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files
}

/// Story 12.37 (DR-596, AD-13): the `.DS_Store` (0644) that Finder writes
/// directly in `drop/` does not keep the app from starting. The start makes
/// it owner-only, with its bytes as they were. The Source beside it loads its
/// own file, and nothing of the Finder file reaches the project's records.
#[test]
fn a_finder_file_directly_in_drop_does_not_block_the_start_and_is_never_loaded() {
    use am_store::{GrantApproval, GrantReason, Reader};
    const SOURCE: &str = "kept";
    const CANARY: &str = "finder-canary-7c21";
    let e = Env::new();
    let root = e.dir.path().join("projects/p");
    am_testkit::copy_tree(&am_testkit::fixture("projects/drop-folder"), &root);
    let root = root.canonicalize().unwrap();
    let layout = e.base().project(&e.open_once(&root));
    let (store, _) = am_store::open_runtime(&layout, "seed".into()).unwrap();
    let confirmed = GrantApproval {
        reason: GrantReason::FirstLoad,
        files: am_config::grant_files(&root),
        outside_edits: Vec::new(),
        widened: Vec::new(),
    };
    let owner = am_domain::HumanActor::new("owner", "Owner");
    store
        .writer()
        .approve_grant_set(owner.into(), confirmed)
        .unwrap();
    drop(store);

    for dir in [layout.drops(), layout.drop(SOURCE)] {
        if !dir.exists() {
            std::fs::create_dir(&dir).unwrap();
        }
        std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o700)).unwrap();
    }
    let finder = layout.drops().join(".DS_Store");
    // Not a kind that needs the parser.
    let dropped = layout.drop(SOURCE).join("copied.png");
    for (path, bytes) in [(&finder, CANARY), (&dropped, "\u{89}PNG copied")] {
        std::fs::write(path, bytes).unwrap();
        std::fs::set_permissions(path, PermissionsExt::from_mode(0o644)).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .unwrap();
    }

    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    assert_eq!(mode(&finder), 0o600);
    let deadline = Instant::now() + WAIT;
    let loads = || {
        Reader::open(&layout.state_db())
            .unwrap()
            .load_runs(SOURCE)
            .unwrap()
            .len()
    };
    while loads() == 0 {
        assert!(Instant::now() < deadline, "the copied file was not loaded");
        std::thread::sleep(Duration::from_millis(50));
    }
    serve.stop(&root);

    assert_eq!(std::fs::read(&finder).unwrap(), CANARY.as_bytes());
    let holding: Vec<PathBuf> = files_under(layout.dir())
        .into_iter()
        .filter(|path| {
            let bytes = std::fs::read(path).unwrap();
            bytes
                .windows(CANARY.len())
                .any(|part| part == CANARY.as_bytes())
        })
        .collect();
    assert_eq!(holding, [finder], "only the Finder file holds its bytes");
}

/// Story 12.44 (DR-623, AD-13): the `.DS_Store` (0644) that Finder writes
/// directly in `drop-archive/` or in the runtime folder itself does not keep
/// the app from starting. The start makes it owner-only, with its bytes as
/// they were, and nothing of it reaches the project's records.
#[test]
fn a_finder_file_in_the_archive_or_runtime_folder_does_not_block_the_start() {
    const CANARY: &str = "finder-canary-44d0";
    let e = Env::new();
    let root = e.valid("p");
    let layout = e.base().project(&e.open_once(&root));
    let archives = layout.drop_archives();
    if !archives.exists() {
        std::fs::create_dir(&archives).unwrap();
    }
    std::fs::set_permissions(&archives, PermissionsExt::from_mode(0o700)).unwrap();
    for folder in [archives.as_path(), layout.dir()] {
        let finder = folder.join(".DS_Store");
        std::fs::write(&finder, CANARY).unwrap();
        std::fs::set_permissions(&finder, PermissionsExt::from_mode(0o644)).unwrap();

        let mut serve = e.serve(&root, &[]);
        serve.wait_serving();
        assert_eq!(mode(&finder), 0o600);
        serve.stop(&root);

        assert_eq!(std::fs::read(&finder).unwrap(), CANARY.as_bytes());
        let holding: Vec<PathBuf> = files_under(layout.dir())
            .into_iter()
            .filter(|path| {
                let bytes = std::fs::read(path).unwrap();
                bytes
                    .windows(CANARY.len())
                    .any(|part| part == CANARY.as_bytes())
            })
            .collect();
        assert_eq!(holding, [finder.as_path()], "only the Finder file holds it");
        std::fs::remove_file(&finder).unwrap();
    }
}

/// Story 12.34 (DR-590, AD-13): a file others can read (0644) is dropped and
/// loaded while the app runs. The load archives it owner-only, with its bytes
/// and its time as they were, so the next start is not refused.
#[test]
fn a_copied_file_loaded_while_serving_does_not_block_the_next_start() {
    use am_store::{GrantApproval, GrantReason};
    // Its cleanup is not set: the default, `archive`.
    const SOURCE: &str = "drops";
    let e = Env::new();
    let root = e.dir.path().join("projects/p");
    am_testkit::copy_tree(&am_testkit::fixture("projects/drop-folder"), &root);
    let root = root.canonicalize().unwrap();
    let layout = e.base().project(&e.open_once(&root));
    let (store, _) = am_store::open_runtime(&layout, "seed".into()).unwrap();
    let confirmed = GrantApproval {
        reason: GrantReason::FirstLoad,
        files: am_config::grant_files(&root),
        outside_edits: Vec::new(),
        widened: Vec::new(),
    };
    let owner = am_domain::HumanActor::new("owner", "Owner");
    store
        .writer()
        .approve_grant_set(owner.into(), confirmed)
        .unwrap();
    drop(store);
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + WAIT;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };

    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    until("the drop folder", &|| layout.drop(SOURCE).is_dir());
    // Written elsewhere and moved in, so that it is dropped whole. Not a
    // kind that needs the parser.
    let bytes = "\u{89}PNG copied";
    let outside = e.dir.path().join("copied.png");
    std::fs::write(&outside, bytes).unwrap();
    std::fs::set_permissions(&outside, PermissionsExt::from_mode(0o644)).unwrap();
    let old = std::time::SystemTime::now() - Duration::from_secs(60);
    let file = std::fs::File::options().write(true).open(&outside).unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    let modified = std::fs::metadata(&outside).unwrap().modified().unwrap();
    std::fs::rename(&outside, layout.drop(SOURCE).join("copied.png")).unwrap();

    let archived = layout.drop_archive(SOURCE).join("copied.png");
    until("the archived file", &|| archived.exists());
    serve.stop(&root);

    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    serve.stop(&root);
    assert_eq!(mode(&archived), 0o600);
    assert_eq!(std::fs::read(&archived).unwrap(), bytes.as_bytes());
    assert_eq!(
        std::fs::metadata(&archived).unwrap().modified().unwrap(),
        modified
    );
}

// ------------------------------------------------------------ 3.2

/// The 8-character RFC 4648 base32 words of `text` (pairing codes).
fn base32_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| {
            w.len() == 8
                && w.chars()
                    .all(|c| c.is_ascii_uppercase() || ('2'..='7').contains(&c))
        })
        .map(str::to_string)
        .collect()
}

impl Serve {
    /// A clean stop of a serve whose project never opened (story 5.19).
    fn stop_closed(mut self) {
        kill(self.pid(), "-TERM");
        let status = self.wait_exit();
        assert!(status.success(), "{status:?}: {:?}", self.seen);
    }

    /// Waits (bounded) until a line matching `pred` has been seen.
    fn wait_line(&mut self, what: &str, pred: impl Fn(&str) -> bool) -> String {
        if let Some(l) = self.seen.iter().find(|l| pred(l)) {
            return l.clone();
        }
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    self.seen.push(line.clone());
                    if pred(&line) {
                        return line;
                    }
                }
                Err(_) => panic!("no {what} line; output so far: {:?}", self.seen),
            }
        }
    }

    /// Waits (bounded) for the process to exit; its status.
    fn wait_exit(&mut self) -> ExitStatus {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                return s;
            }
            assert!(Instant::now() < deadline, "serve did not exit");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Story 3.2 review P2 (a): the real `agentic serve --no-browser` writes
/// `serving/<pid>.token` (0600, 64 hex digits) and prints a pairing code
/// and the token file's path, never the token's value.
#[test]
fn serve_writes_the_cli_token_owner_only_and_prints_a_pairing_code_and_its_path() {
    let e = Env::new();
    let root = e.valid("p");
    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    let token_file = am_domain::runtime::AppDataLayout::new(e.app_data()).cli_token(serve.pid());
    let shown = token_file.display().to_string();
    serve.wait_line("token path", |l| l.contains(&shown));
    let code_line = serve.wait_line("pairing code", |l| {
        l.contains("pairing code") && !base32_words(l).is_empty()
    });
    assert_eq!(base32_words(&code_line).len(), 1, "{code_line}");

    assert_eq!(mode(&token_file), 0o600);
    assert_eq!(mode(token_file.parent().unwrap()), 0o700);
    let value = std::fs::read_to_string(&token_file)
        .unwrap()
        .trim()
        .to_string();
    assert_eq!(value.len(), 64);
    assert!(value.chars().all(|c| c.is_ascii_hexdigit()));
    // Give any late output a moment, then check none holds the value.
    std::thread::sleep(Duration::from_millis(200));
    while let Ok(l) = serve.lines.try_recv() {
        serve.seen.push(l);
    }
    for l in &serve.seen {
        assert!(!l.contains(&value), "the token value was printed: {l}");
    }
    serve.stop(&root);
}

/// Story 3.2 review P2 (b): SIGINT ends serve cleanly; the token file and
/// both port records (the user-level one and the project's) are gone.
#[test]
fn sigint_stops_serve_and_removes_the_token_and_the_port_records() {
    let e = Env::new();
    let root = e.valid("p");
    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    let pid = serve.pid();
    let app = am_domain::runtime::AppDataLayout::new(e.app_data());
    let token_file = app.cli_token(pid);
    let record = app.serving_dir().join(pid.to_string());
    let layout = e.layout(&root);
    serve.wait_line("pairing code", |l| {
        l.contains("pairing code") && !base32_words(l).is_empty()
    });
    assert!(token_file.exists() && record.exists() && layout.serve_port().exists());

    kill(pid, "-INT");
    let status = serve.wait_exit();
    assert!(status.success(), "{status:?} {:?}", serve.seen);
    assert!(!token_file.exists(), "the token file is removed at exit");
    assert!(!record.exists(), "the user-level port record is removed");
    assert!(
        !layout.serve_port().exists(),
        "the project's port record is removed"
    );
}

/// Story 3.2 review P2 (c): with the app data dir at 0755, serve exits
/// non-zero naming the `chmod`, and nothing is created in `serving/`.
#[test]
fn a_loose_app_data_dir_stops_serve_before_anything_is_written() {
    let e = Env::new();
    let root = e.valid("p");
    let app_data = e.app_data();
    std::fs::create_dir_all(&app_data).unwrap();
    std::fs::set_permissions(&app_data, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (status, out, err) = e.serve_to_exit(&root, &[]);
    assert!(!status.success(), "{out}{err}");
    assert!(
        err.contains(&am_domain::shell::owner_only(&app_data, "700")),
        "{err}"
    );
    assert!(!out.contains("serving on"), "{out}");
    let serving = am_domain::runtime::AppDataLayout::new(app_data).serving_dir();
    let created: Vec<String> = if serving.exists() {
        names(&serving)
    } else {
        Vec::new()
    };
    assert!(created.is_empty(), "written to serving/: {created:?}");
}

/// Story 3.2 review P3: a token file left by a crashed serve
/// (`serving/<dead pid>.token`) is gone after a serve start; a live
/// process's token is kept.
#[test]
fn a_serve_start_prunes_a_dead_process_token_file() {
    let e = Env::new();
    let root = e.valid("p");
    let serving = am_domain::runtime::AppDataLayout::new(e.app_data()).serving_dir();
    std::fs::create_dir_all(&serving).unwrap();
    for p in [e.app_data(), serving.clone()] {
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let write = |name: String| {
        let p = serving.join(name);
        std::fs::write(&p, format!("{}\n", "0".repeat(64))).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        p
    };
    let dead = write("99999999.token".to_string());
    let live = write(format!("{}.token", std::process::id()));

    let mut serve = e.serve(&root, &[]);
    serve.wait_serving();
    serve.wait_line("pairing code", |l| {
        l.contains("pairing code") && !base32_words(l).is_empty()
    });
    assert!(!dead.exists(), "the dead process's token file is pruned");
    assert!(live.exists(), "a live process's token file is kept");
    serve.stop(&root);
}
