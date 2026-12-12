//! Story 4.3, CI fix (owner ruling 2026-12-12; AD-13, AD-26): an owner
//! child (a stdio MCP server) starts with descriptors 0, 1 and 2 only, even
//! when the app inherited others without close-on-exec, as the Linux CI
//! runner's test process inherited fd 142.
//!
//! The permanent repro: this test process opens a pseudo-terminal pair
//! (`openpty` does not set close-on-exec, so both descriptors pass to every
//! child, like an inherited one), checks that a direct spawn does see them,
//! then starts a child the way `am-mcp` starts a stdio server:
//! `am_mcp::stdio_command` with the real `agentic` binary as the launcher.
//! The child is this test binary on this test (with [`MARKER`] set): it
//! lists its descriptors, leaving out only the listing's own (found by
//! number with a probe), and prints them. It must have exactly 0, 1 and 2.
#![forbid(unsafe_code)]
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use am_mcp::{Launcher, StdioSpec, stdio_command};

#[cfg(target_os = "linux")]
const FD_DIR: &str = "/proc/self/fd";
#[cfg(target_os = "macos")]
const FD_DIR: &str = "/dev/fd";

/// Set in the child's environment: it prints its descriptors and stops.
const MARKER: &str = "AM_TEST_EXEC_CLEAN_CHILD";
const TEST: &str = "a_descriptor_the_app_inherited_never_reaches_a_stdio_server";
const FLAGS: [&str; 4] = [TEST, "--exact", "--nocapture", "--test-threads=1"];

/// The child: its descriptors, the listing's own left out (the lowest free
/// number when the listing opens, found with a probe; the child opens
/// nothing meanwhile).
fn print_open_fds() {
    let probe = std::fs::File::open("/dev/null").unwrap();
    let listing = probe.as_raw_fd();
    drop(probe);
    let mut fds: Vec<i32> = std::fs::read_dir(FD_DIR)
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter(|fd| *fd != listing)
        .collect();
    fds.sort_unstable();
    println!("fds: {fds:?}");
}

fn listed(mut cmd: Command) -> Vec<i32> {
    let out = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .expect("the command starts");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{:?}: {stdout} {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    // libtest prints the test's name on the same line, before it.
    let list = stdout
        .split_once("fds: ")
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(list, _)| format!("{list}]"))
        .unwrap_or_else(|| panic!("the child's descriptors: {stdout}"));
    serde_json::from_str(&list).unwrap()
}

#[test]
fn a_descriptor_the_app_inherited_never_reaches_a_stdio_server() {
    if std::env::var_os(MARKER).is_some() {
        return print_open_fds();
    }
    let exe = std::env::current_exe().unwrap();
    let pty = nix::pty::openpty(None, None).expect("a pseudo-terminal pair");
    let planted = [pty.master.as_raw_fd(), pty.slave.as_raw_fd()];
    assert!(planted.iter().all(|fd| *fd > 2));

    // Control: a plain spawn passes them on (they are not close-on-exec).
    let mut direct = Command::new(&exe);
    direct.args(FLAGS).env(MARKER, "1");
    let seen = listed(direct);
    assert!(
        planted.iter().all(|fd| seen.contains(fd)),
        "the planted descriptors {planted:?} must reach a plain child: {seen:?}"
    );

    let cwd = tempfile::tempdir().unwrap();
    let spec = StdioSpec {
        id: "fixture".into(),
        launcher: Launcher {
            program: PathBuf::from(env!("CARGO_BIN_EXE_agentic")),
            args: Vec::new(),
        },
        command: exe.display().to_string(),
        args: FLAGS.map(str::to_string).to_vec(),
        env: vec![(MARKER.into(), "1".into())],
        cwd: cwd.path().to_path_buf(),
    };
    let fds = listed(stdio_command(&spec));
    assert_eq!(fds, vec![0, 1, 2], "planted {planted:?}");
    drop(pty);
}

#[test]
fn the_launcher_without_a_program_starts_nothing() {
    let out = Command::new(env!("CARGO_BIN_EXE_agentic"))
        .arg(am_mcp::EXEC_CLEAN)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
}
