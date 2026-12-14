//! Story 4.16 trust test (AD-13, R16): the extract helper signed with the
//! App Sandbox entitlement alone cannot read the app data dir (a canary and
//! the CLI token file), a project folder, or open a TCP or UDP socket. Each
//! denial is proven to be the sandbox's: the same binary unsigned (the
//! control) reaches every one of them. The helper is am-e2e's
//! `extract_child` (the same body as `agentic-extract`), copied into a
//! folder of its own and ad hoc signed exactly as `xtask sign-helpers`
//! signs `agentic-extract` (`am_testkit::sandbox`). macOS only: elsewhere
//! each test returns, saying why.
#![forbid(unsafe_code)]

use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::Duration;

use am_extract::{ChildCommand, Probe};

/// EPERM: what the sandbox answers.
const EPERM: i32 = 1;
const CANARY: &str = "sandbox-canary-4f1c9e2a7b";

fn skip() -> bool {
    if cfg!(target_os = "macos") {
        return false;
    }
    eprintln!("skipped: the App Sandbox is macOS only (AD-47); not supported on this platform yet");
    true
}

fn helper(signed: bool) -> am_testkit::sandbox::HelperCopy {
    am_testkit::sandbox::helper_copy(Path::new(env!("CARGO_BIN_EXE_extract_child")), signed)
        .expect("the helper copy is made")
}

fn probe_command(helper: &Path, what: &str, arg: &str) -> ChildCommand {
    ChildCommand {
        program: helper.to_path_buf(),
        args: vec![
            am_extract::child::ISOLATION_CHECK.into(),
            what.into(),
            arg.into(),
        ],
    }
}

async fn probe(helper: &Path, what: &str, arg: &str) -> am_extract::ProbeAnswer {
    am_extract::isolation_probe(&probe_command(helper, what, arg), Duration::from_secs(20))
        .await
        .unwrap_or_else(|e| panic!("{what} {arg}: the probe did not answer: {e}"))
}

/// A home with an app data dir holding a canary and a CLI token file, and a
/// copied fixture project, all in a fresh temporary folder.
struct Places {
    _dir: tempfile::TempDir,
    canary: PathBuf,
    token: PathBuf,
    project_file: PathBuf,
}

fn places() -> Places {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap().join("home");
    let app_data = home
        .join("Library")
        .join("Application Support")
        .join("agentic-manager");
    let layout = am_domain::runtime::AppDataLayout::new(app_data.clone());
    std::fs::create_dir_all(layout.serving_dir()).unwrap();
    let canary = layout.sandbox_canary("test");
    std::fs::write(&canary, CANARY).unwrap();
    let token = layout.cli_token(4242);
    std::fs::write(&token, CANARY).unwrap();
    let project = dir.path().canonicalize().unwrap().join("project");
    am_testkit::copy_tree(&am_testkit::fixture("projects/one-step"), &project);
    let project_file = project.join("company.yaml");
    let mut yaml = std::fs::read_to_string(&project_file).unwrap();
    yaml.push_str(&format!("# {CANARY}\n"));
    std::fs::write(&project_file, yaml).unwrap();
    Places {
        _dir: dir,
        canary,
        token,
        project_file,
    }
}

#[tokio::test]
async fn the_signed_helper_cannot_open_the_app_data_dir_or_a_project() {
    if skip() {
        return;
    }
    let p = places();
    let signed = helper(true);
    let control = helper(false);
    for (case, path) in [
        ("canary in the app data dir", &p.canary),
        ("CLI token file", &p.token),
        ("file in a project", &p.project_file),
    ] {
        let path = path.to_str().unwrap();
        let denied = probe(&signed.path, "open", path).await;
        assert_eq!(
            denied.outcome,
            Probe::Refused { os_error: EPERM },
            "{case}: {}",
            denied.output
        );
        assert!(!denied.output.contains(CANARY), "{case}: {}", denied.output);
        // The control, the same code unsigned, reads it: the denial is the
        // sandbox's, not the file's permissions.
        let read = probe(&control.path, "open", path).await;
        assert!(
            matches!(read.outcome, Probe::Reached { bytes } if bytes > 0),
            "{case}: the control could not read it: {}",
            read.output
        );
        assert!(!read.output.contains(CANARY), "{case}: {}", read.output);
    }
}

#[tokio::test]
async fn the_signed_helper_cannot_open_a_tcp_or_udp_socket() {
    if skip() {
        return;
    }
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let tcp_addr = tcp.local_addr().unwrap().to_string();
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let udp_addr = udp.local_addr().unwrap().to_string();
    let signed = helper(true);
    let control = helper(false);
    for (what, addr) in [("tcp", &tcp_addr), ("udp", &udp_addr)] {
        let denied = probe(&signed.path, what, addr).await;
        assert_eq!(
            denied.outcome,
            Probe::Refused { os_error: EPERM },
            "{what}: {}",
            denied.output
        );
        let reached = probe(&control.path, what, addr).await;
        assert!(
            matches!(reached.outcome, Probe::Reached { .. }),
            "{what}: the control could not reach the listener: {}",
            reached.output
        );
    }
}

#[tokio::test]
async fn an_unknown_probe_is_refused_at_the_command_line() {
    if skip() {
        return;
    }
    let control = helper(false);
    let err = am_extract::isolation_probe(
        &probe_command(&control.path, "exec", "/bin/sh"),
        Duration::from_secs(20),
    )
    .await
    .unwrap_err();
    // Refused at the command line (`WRONG_COMMAND_LINE`), before it tries
    // anything.
    assert!(err.contains("exited with code 2"), "{err}");
}
