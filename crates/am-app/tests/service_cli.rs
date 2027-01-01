//! Epic 4 story 14 at the CLI (AD-13, AD-30, AD-32, AD-47): `agentic
//! service install|uninstall|status [--project <folder>]` registers
//! `agentic serve --project <path> --no-browser` as a per-user LaunchAgent,
//! and `agentic open` with no server running says how to start one.
//!
//! Every test here uses a temporary HOME and a fake service manager: none
//! touches the real `~/Library/LaunchAgents`, calls `launchctl` or reads
//! the keychain. The binary tests run with a temporary HOME and piped
//! input, so they are refused before anything is written.
//!
//! What these tests pin (written first, before the module exists):
//!
//! ```text
//! am_app::service::label(project_id: &str) -> String   // "app.agentic-manager.serve.<id>"
//! am_app::service::ServiceSpec { label, agentic: PathBuf, project: PathBuf, log: PathBuf }
//! am_app::service::plist(&ServiceSpec) -> String
//! am_app::service::Loaded { pid: Option<u32>, last_exit: Option<i32> }
//! am_app::service::ServiceManager: Send + Sync {
//!     fn load(&self, plist: &Path, label: &str) -> Result<(), String>;
//!     fn unload(&self, label: &str) -> Result<(), String>;
//!     fn query(&self, label: &str) -> Result<Option<Loaded>, String>;
//! }
//! am_app::service::parse_print(text: &str) -> Loaded
//! am_app::service::ServiceContext { places, launch_agents: PathBuf, agentic: PathBuf,
//!     manager: Arc<dyn ServiceManager>, interactive: bool }
//! am_app::service::service(args, ctx, out, err) -> i32
//! ```
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_app::service::{
    Loaded, ServiceContext, ServiceManager, ServiceSpec, label, parse_print, plist,
};
use am_testkit::FakeProjectIdentity;

#[cfg(target_os = "macos")]
#[path = "support/pasted.rs"]
mod pasted;

const PREFIX: &str = "app.agentic-manager.serve.";

fn agentic_bin() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_agentic"))
}

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

/// launchd as a map of loaded labels; every call recorded.
#[derive(Default)]
struct FakeLaunchd {
    loaded: Mutex<BTreeMap<String, Loaded>>,
    calls: Mutex<Vec<String>>,
    fail_load: Mutex<bool>,
}

impl ServiceManager for FakeLaunchd {
    fn load(&self, plist: &Path, label: &str) -> Result<(), String> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("load {} {label}", plist.display()));
        if *self.fail_load.lock().unwrap() {
            return Err("Bootstrap failed: 5: Input/output error".into());
        }
        assert!(plist.is_file(), "the plist is written before it is loaded");
        self.loaded.lock().unwrap().insert(
            label.to_string(),
            Loaded {
                pid: Some(4242),
                last_exit: None,
            },
        );
        Ok(())
    }
    fn unload(&self, label: &str) -> Result<(), String> {
        self.calls.lock().unwrap().push(format!("unload {label}"));
        self.loaded.lock().unwrap().remove(label);
        Ok(())
    }
    fn query(&self, label: &str) -> Result<Option<Loaded>, String> {
        Ok(self.loaded.lock().unwrap().get(label).cloned())
    }
}

impl FakeLaunchd {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

struct Env {
    _dir: tempfile::TempDir,
    home: PathBuf,
    places: Places,
    root: PathBuf,
    project_id: String,
    runtime: PathBuf,
    launchd: Arc<FakeLaunchd>,
}

impl Env {
    fn new() -> Env {
        Env::called("home", "one & <two>")
    }

    /// The home and the project folder with these names.
    fn called(home: &str, project: &str) -> Env {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join(home);
        std::fs::create_dir(&home).unwrap();
        let home = home.canonicalize().unwrap();
        let places = Places::under(&home.join("Library/Application Support"), &home);
        let root = dir.path().join("projects").join(project);
        am_testkit::copy_tree(&am_testkit::fixture("projects/one-step"), &root);
        let root = root.canonicalize().unwrap();
        let opened = open_project(
            &places,
            &FakeProjectIdentity::new("Test Mac"),
            &OpenRequest {
                root: root.clone(),
                confirm_move: false,
                take_over: false,
            },
            &mut NoPrompt,
        )
        .unwrap();
        let runtime = opened.layout.dir().to_path_buf();
        let project_id = opened.project_id.to_string();
        drop(opened);
        Env {
            _dir: dir,
            home,
            places,
            root,
            project_id,
            runtime,
            launchd: Arc::new(FakeLaunchd::default()),
        }
    }

    fn agents(&self) -> PathBuf {
        self.home.join("Library").join("LaunchAgents")
    }

    fn plist_path(&self) -> PathBuf {
        self.agents()
            .join(format!("{PREFIX}{}.plist", self.project_id))
    }

    fn label(&self) -> String {
        format!("{PREFIX}{}", self.project_id)
    }

    fn ctx(&self, interactive: bool) -> ServiceContext {
        ServiceContext {
            places: self.places.clone(),
            launch_agents: self.agents(),
            agentic: PathBuf::from("/Applications/Agentic Manager.app/Contents/MacOS/agentic"),
            manager: self.launchd.clone() as Arc<dyn ServiceManager>,
            interactive,
        }
    }

    fn run(&self, sub: &str, interactive: bool) -> (i32, String) {
        let args = vec![
            sub.to_string(),
            "--project".to_string(),
            self.root.to_string_lossy().into_owned(),
        ];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::service::service(&args, self.ctx(interactive), &mut out, &mut err);
        (
            code,
            format!(
                "{}{}",
                String::from_utf8_lossy(&out),
                String::from_utf8_lossy(&err)
            ),
        )
    }
}

fn spec() -> ServiceSpec {
    ServiceSpec {
        label: label("0193a1b2-0000-7000-8000-000000000000"),
        agentic: PathBuf::from("/Applications/Agentic Manager.app/Contents/MacOS/agentic"),
        project: PathBuf::from("/Users/someone/Projects/R&D <one>"),
        log: PathBuf::from(
            "/Users/someone/Library/Application Support/agentic-manager-projects/0193a1b2-0000-7000-8000-000000000000/logs/service.log",
        ),
    }
}

#[test]
fn the_label_names_the_project_id() {
    assert_eq!(
        label("0193a1b2-0000-7000-8000-000000000000"),
        "app.agentic-manager.serve.0193a1b2-0000-7000-8000-000000000000"
    );
}

/// The plist registers `agentic serve --project <path> --no-browser`, run
/// at load, restarted only after a crash, dataless files materialised, its
/// output in the log, and holds no secret and no environment.
#[test]
fn the_plist_holds_the_project_path_no_browser_and_no_secret() {
    let text = plist(&spec());
    for want in [
        "<key>Label</key>",
        "<string>app.agentic-manager.serve.0193a1b2-0000-7000-8000-000000000000</string>",
        "<key>ProgramArguments</key>",
        "<string>/Applications/Agentic Manager.app/Contents/MacOS/agentic</string>",
        "<string>serve</string>",
        "<string>--project</string>",
        "<string>/Users/someone/Projects/R&amp;D &lt;one&gt;</string>",
        "<string>--no-browser</string>",
        "<key>RunAtLoad</key>",
        "<key>KeepAlive</key>",
        "<key>Crashed</key>",
        "<key>MaterializeDatalessFiles</key>",
        "<key>StandardInPath</key>",
        "<string>/dev/null</string>",
        "<key>StandardOutPath</key>",
        "<key>StandardErrorPath</key>",
        "/logs/service.log</string>",
        "<key>Umask</key>",
        "<integer>63</integer>",
    ] {
        assert!(text.contains(want), "{want:?} missing from:\n{text}");
    }
    for never in [
        "EnvironmentVariables",
        "token",
        "Token",
        "secret",
        "SuccessfulExit",
        "R&D",
        "<one>",
    ] {
        assert!(!text.contains(never), "{never:?} in:\n{text}");
    }
    assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
}

/// macOS's own reader accepts the plist and reads back exactly the
/// arguments (on a temporary file; nothing is loaded).
#[cfg(target_os = "macos")]
#[test]
fn plutil_accepts_the_plist() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.plist");
    std::fs::write(&path, plist(&spec())).unwrap();
    let lint = Command::new("/usr/bin/plutil")
        .arg("-lint")
        .arg(&path)
        .output()
        .unwrap();
    assert!(lint.status.success(), "{lint:?}");
    let json = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(json.status.success(), "{json:?}");
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(
        v["ProgramArguments"],
        serde_json::json!([
            "/Applications/Agentic Manager.app/Contents/MacOS/agentic",
            "serve",
            "--project",
            "/Users/someone/Projects/R&D <one>",
            "--no-browser"
        ])
    );
    assert_eq!(v["RunAtLoad"], true);
    assert_eq!(v["KeepAlive"], serde_json::json!({"Crashed": true}));
    assert_eq!(v["MaterializeDatalessFiles"], true);
    assert_eq!(v["Umask"], 63);
    assert_eq!(v["StandardInPath"], "/dev/null");
}

/// `launchctl print`'s pid and last exit code.
#[test]
fn launchctl_print_is_read_for_pid_and_last_exit() {
    let running = "gui/501/app.agentic-manager.serve.x = {\n\tactive count = 1\n\tpath = /Users/someone/Library/LaunchAgents/app.agentic-manager.serve.x.plist\n\ttype = LaunchAgent\n\tstate = running\n\n\tprogram = /usr/local/bin/agentic\n\tpid = 812\n\tlast exit code = (never exited)\n}\n";
    let l = parse_print(running);
    assert_eq!(l.pid, Some(812));
    assert_eq!(l.last_exit, None);
    let stopped =
        "gui/501/app.agentic-manager.serve.x = {\n\tstate = not running\n\tlast exit code = 1\n}\n";
    let l = parse_print(stopped);
    assert_eq!(l.pid, None);
    assert_eq!(l.last_exit, Some(1));
}

#[cfg(target_os = "macos")]
mod on_macos {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    /// Install writes the plist 0644 with the project's canonical path,
    /// creates the service log 0600 in the runtime folder's logs, and loads
    /// it; status then says it is running.
    #[test]
    fn install_writes_the_plist_and_loads_it() {
        let e = Env::new();
        let (code, said) = e.run("install", true);
        assert_eq!(code, 0, "{said}");
        let path = e.plist_path();
        assert!(path.is_file(), "{said}");
        assert_eq!(mode(&path), 0o644, "the plist is 0644");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("<string>--no-browser</string>"), "{text}");
        assert!(
            text.contains("one &amp; &lt;two&gt;"),
            "the canonical root: {text}"
        );
        let log = e.runtime.join("logs").join("service.log");
        assert!(log.is_file(), "the log is created before launchd opens it");
        assert_eq!(mode(&log), 0o600, "the log is owner-only");
        assert_eq!(mode(&e.runtime.join("logs")), 0o700);
        assert!(
            text.contains(&format!("<string>{}</string>", log.display())),
            "{text}"
        );
        assert_eq!(
            e.launchd.calls(),
            vec![format!("load {} {}", path.display(), e.label())]
        );
        assert!(said.contains("agentic open"), "it says how to open: {said}");
        let (code, said) = e.run("status", true);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("running (pid 4242)"), "{said}");
    }

    /// A second install is refused; nothing is written or loaded again.
    #[test]
    fn a_second_install_is_refused() {
        let e = Env::new();
        assert_eq!(e.run("install", true).0, 0);
        let before = std::fs::read_to_string(e.plist_path()).unwrap();
        let (code, said) = e.run("install", true);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("already installed"), "{said}");
        assert_eq!(std::fs::read_to_string(e.plist_path()).unwrap(), before);
        assert_eq!(e.launchd.calls().len(), 1, "loaded once");
    }

    /// A failed load leaves no plist behind and says why.
    #[test]
    fn a_failed_load_removes_the_plist() {
        let e = Env::new();
        *e.launchd.fail_load.lock().unwrap() = true;
        let (code, said) = e.run("install", true);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("Input/output error"), "{said}");
        assert!(!e.plist_path().exists(), "no plist left");
    }

    /// Piped input: install, uninstall and status are refused in words;
    /// nothing is written and launchd is never asked.
    #[test]
    fn piped_input_is_refused() {
        let e = Env::new();
        for sub in ["install", "uninstall", "status"] {
            let (code, said) = e.run(sub, false);
            assert_eq!(code, 1, "{sub}: {said}");
            assert!(said.contains("interactive terminal"), "{sub}: {said}");
        }
        assert!(!e.agents().exists(), "nothing written");
        assert!(e.launchd.calls().is_empty(), "launchd never asked");
    }

    /// Uninstall unloads and removes the plist; status then says it is not
    /// installed; a second uninstall removes nothing and says so.
    #[test]
    fn uninstall_unloads_and_removes_it() {
        let e = Env::new();
        assert_eq!(e.run("install", true).0, 0);
        let (code, said) = e.run("uninstall", true);
        assert_eq!(code, 0, "{said}");
        assert!(!e.plist_path().exists());
        assert_eq!(e.launchd.calls()[1], format!("unload {}", e.label()));
        let (code, said) = e.run("status", true);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("not installed"), "{said}");
        let (code, said) = e.run("uninstall", true);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("nothing was removed"), "{said}");
    }

    /// Status in words: installed but not loaded; loaded and not running,
    /// with the last exit code and the log; loaded with no plist.
    #[test]
    fn status_says_each_state_in_words() {
        let e = Env::new();
        assert_eq!(e.run("install", true).0, 0);
        e.launchd.loaded.lock().unwrap().clear();
        let (_, said) = e.run("status", true);
        assert!(said.contains("installed but not loaded"), "{said}");
        e.launchd.loaded.lock().unwrap().insert(
            e.label(),
            Loaded {
                pid: None,
                last_exit: Some(1),
            },
        );
        let (_, said) = e.run("status", true);
        assert!(said.contains("not running (last exit code 1)"), "{said}");
        assert!(said.contains("service.log"), "it names the log: {said}");
        std::fs::remove_file(e.plist_path()).unwrap();
        let (_, said) = e.run("status", true);
        assert!(said.contains("loaded but its file"), "{said}");
    }

    /// Story 12.43 (DR-622): every command the service's messages suggest
    /// takes its path as one plain argument; a path with a control
    /// character gets no command.
    #[test]
    fn suggested_commands_take_the_path_as_one_argument() {
        use crate::pasted::{CONTROL_NAMES, ODD, assert_suggests};
        let chmod =
            |p: &Path, mode| std::fs::set_permissions(p, PermissionsExt::from_mode(mode)).unwrap();
        for name in [ODD].into_iter().chain(CONTROL_NAMES) {
            let e = Env::called(name, name);
            let service = |sub| ["agentic", "service", sub, "--project"];
            let (_, said) = e.run("status", true);
            assert!(said.contains("is not installed"), "{said}");
            assert_suggests(&said, &service("install"), &e.root, &[]);

            // The log is refused first as a loose file, then as a folder.
            let logs = e.runtime.join("logs");
            std::fs::create_dir_all(&logs).unwrap();
            chmod(&logs, 0o700);
            let log = logs.join("service.log");
            std::fs::write(&log, "x").unwrap();
            chmod(&log, 0o644);
            let (code, said) = e.run("install", true);
            assert_eq!(code, 1, "{said}");
            assert_suggests(&said, &["chmod", "600"], &log, &[]);
            std::fs::remove_file(&log).unwrap();
            std::os::unix::fs::symlink(&e.root, &log).unwrap();
            let (code, said) = e.run("install", true);
            assert_eq!(code, 1, "{said}");
            assert_suggests(&said, &["rm"], &log, &[]);
            std::fs::remove_file(&log).unwrap();

            let (code, said) = e.run("install", true);
            assert_eq!(code, 0, "{said}");
            let serve = ["agentic", "serve", "--project"];
            let lines: Vec<&str> = said.lines().collect();
            assert_suggests(lines[0], &serve, &e.root, &["--no-browser"]);
            let last = lines.last().unwrap();
            assert_suggests(last, &service("uninstall"), &e.root, &[]);

            chmod(&e.agents(), 0o500);
            let (code, said) = e.run("uninstall", true);
            chmod(&e.agents(), 0o700);
            assert_eq!(code, 1, "{said}");
            assert_suggests(&said, &["rm"], &e.plist_path(), &[]);

            std::fs::remove_file(e.plist_path()).unwrap();
            let loaded = Loaded {
                pid: None,
                last_exit: None,
            };
            e.launchd.loaded.lock().unwrap().insert(e.label(), loaded);
            let (_, said) = e.run("status", true);
            assert!(said.contains("loaded but its file"), "{said}");
            assert_suggests(&said, &service("uninstall"), &e.root, &[]);

            let company = e.root.join("company.yaml");
            let text = std::fs::read_to_string(&company).unwrap();
            let id = format!("project_id: {}\n", e.project_id);
            assert!(text.contains(&id), "{text}");
            std::fs::write(&company, text.replace(&id, "")).unwrap();
            let (code, said) = e.run("status", true);
            assert_eq!(code, 1, "{said}");
            assert_suggests(&said, &serve, &e.root, &[]);
        }
    }

    /// A project never opened on this Mac has no runtime folder: install is
    /// refused, naming how to open it; nothing written.
    #[test]
    fn a_project_with_no_runtime_folder_is_refused() {
        let e = Env::new();
        std::fs::remove_dir_all(&e.runtime).unwrap();
        let (code, said) = e.run("install", true);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("agentic serve --project"), "{said}");
        assert!(!e.agents().exists());
    }
}

/// Off macOS the command compiles and answers in words (AD-47).
#[cfg(not(target_os = "macos"))]
#[test]
fn off_macos_service_is_not_supported_yet() {
    let e = Env::new();
    for sub in ["install", "uninstall", "status"] {
        let (code, said) = e.run(sub, true);
        assert_eq!(code, 1, "{said}");
        assert!(
            said.contains("not supported on this platform yet"),
            "{said}"
        );
    }
    assert!(!e.agents().exists());
    assert!(e.launchd.calls().is_empty());
}

/// The binary, with a temporary HOME and piped input: `agentic service
/// install` is refused and writes nothing under that HOME's LaunchAgents.
#[test]
fn the_binary_refuses_service_install_from_piped_input() {
    let e = Env::new();
    let out = Command::new(agentic_bin())
        .args(["service", "install", "--project"])
        .arg(&e.root)
        .env("HOME", &e.home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(1), "{said}");
    #[cfg(target_os = "macos")]
    assert!(said.contains("interactive terminal"), "{said}");
    #[cfg(not(target_os = "macos"))]
    assert!(
        said.contains("not supported on this platform yet"),
        "{said}"
    );
    assert!(!e.agents().exists(), "nothing written");
}

/// `agentic open` with no server running says how to start one.
#[test]
fn open_with_no_server_says_how_to_start_one() {
    let e = Env::new();
    let out = Command::new(agentic_bin())
        .arg("open")
        .env("HOME", &e.home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("no agentic server is running"), "{said}");
    assert!(said.contains("agentic serve --project"), "{said}");
    assert!(said.contains("agentic service install"), "{said}");
    // Story 5.1, round 2 (owner check): it says where it looked, so a server
    // started under another HOME or build is easy to tell from "none running".
    let home = e.home.display().to_string();
    assert!(
        said.contains("looked for a running server in") && said.contains(&home),
        "{said}"
    );
}

/// Round 1, M1: with stdout a regular file (the LaunchAgent's
/// `service.log`, or `> file`), `agentic serve` writes no pairing code
/// there, and says how to sign in instead.
#[cfg(unix)]
#[test]
fn serve_writes_no_pairing_code_into_a_log_file() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let root = dir.path().join("projects").join("p");
    am_testkit::copy_tree(&am_testkit::fixture("projects/valid"), &root);
    let root = root.canonicalize().unwrap();
    let log_path = dir.path().join("service.log");
    let log = std::fs::File::create(&log_path).unwrap();
    let mut child = Command::new(agentic_bin())
        .args(["serve", "--no-browser", "--port", "0", "--project"])
        .arg(&root)
        .env("HOME", &home)
        .env("XDG_DATA_HOME", dir.path().join("xdg"))
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log))
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let text = loop {
        let text = std::fs::read_to_string(&log_path).unwrap_or_default();
        // The line after the token file's: a pairing code, or (now) the
        // words saying how to sign in instead.
        if text.contains("CLI token for this launch")
            && (text.contains("agentic: pairing code ") || text.contains("agentic open"))
        {
            break text;
        }
        if let Some(status) = child.try_wait().unwrap() {
            panic!("serve ended ({status}): {text}");
        }
        assert!(
            std::time::Instant::now() < deadline,
            "serve never said how to sign in: {text}"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let _ = Command::new("/bin/kill")
        .args(["-TERM", &child.id().to_string()])
        .status();
    let _ = child.wait();
    let text = format!("{text}{}", std::fs::read_to_string(&log_path).unwrap());
    assert!(
        !text.contains("agentic: pairing code "),
        "a pairing code was written into the log:\n{text}"
    );
    assert!(text.contains("agentic open"), "how to sign in: {text}");
}

/// `agentic open --item` with a malformed id is a usage error.
#[test]
fn open_with_a_malformed_item_is_a_usage_error() {
    let e = Env::new();
    let out = Command::new(agentic_bin())
        .args(["open", "--item", "../x"])
        .env("HOME", &e.home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
}
