//! Story 3.11, owner answer of 2026-12-02 (verbatim): "Only a signal sent by
//! agentic stop ends a run for good and is recorded as my stop. Any other
//! signal, including Ctrl-C, SIGHUP and plain SIGTERM, leaves the run
//! interrupted and resumable, as in 3.9, and prints how to resume or stop
//! it. The stop marker is owner-only, tied to the run and process, and
//! single-use. Tests for each."
//!
//! The marker (the stop request) `agentic stop` writes before its SIGTERM,
//! in the project's runtime folder (`RuntimeLayout::stop_request(pid)`):
//! owner-only (0600), never through a link, naming the target pid, the
//! holder's start time (its lock record's), the run ids and a nonce. The
//! holder takes it at most once: it is consumed (renamed away, then
//! removed) before it is read, and accepted only when it is a regular
//! file, owner-only, owned by the user who owns the project's lock file,
//! fresh (written within 60 s), and names this pid, this start time and a
//! run this process drives.
//!
//! The API pinned here (tests first, 2026-12-02):
//!
//! ```text
//! am_domain::RuntimeLayout::stop_request(&self, pid: u32) -> PathBuf
//! am_store::StopRequest { pid: u32, started_at: String, runs: Vec<String>, nonce: String }
//! am_store::write_stop_request(layout: &RuntimeLayout, req: &StopRequest) -> Result<PathBuf, StoreError>
//! am_store::take_stop_request(layout: &RuntimeLayout, pid: u32, started_at: &str, run: &str) -> Option<String>
//!     // the accepted request's nonce (review round 2, N1: audited with the stop)
//! ```
//!
//! Not tested here: a marker owned by another user (making one needs root);
//! the check compares the marker's owner with the lock file's.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

use am_domain::RuntimeLayout;
use am_store::{StopRequest, open_runtime, take_stop_request, write_stop_request};

const HOST: &str = "Test Mac (stop request)";
const STARTED: &str = "2026-12-02T09:00:00.000Z";
const RUN: &str = "01a2340a-0000-7000-8000-000000000001";

fn layout(base: &Path) -> RuntimeLayout {
    RuntimeLayout::at(base.join("rt"))
}

fn request(pid: u32) -> StopRequest {
    StopRequest {
        pid,
        started_at: STARTED.into(),
        runs: vec![RUN.into()],
        nonce: "5f1c0e3a9b2d4c6e8a0b1c2d3e4f5a6b".into(),
    }
}

/// A runtime folder with its lock taken (the lock file's owner is the
/// owner the marker must have).
fn rig() -> (tempfile::TempDir, RuntimeLayout, am_store::Store) {
    let dir = tempfile::tempdir().unwrap();
    let l = layout(dir.path());
    let (store, _) = open_runtime(&l, HOST.into()).unwrap();
    (dir, l, store)
}

/// The marker is written owner-only in the runtime folder, named for its
/// pid; taken once by the matching holder it is accepted, then it is gone,
/// and a second take (reuse) is refused.
#[test]
fn a_matching_marker_is_accepted_once_then_gone() {
    let (_dir, l, _store) = rig();
    let path = write_stop_request(&l, &request(4242)).unwrap();
    assert_eq!(path, l.stop_request(4242));
    assert!(path.starts_with(l.dir()));
    let mode = std::fs::symlink_metadata(&path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);

    assert_eq!(
        take_stop_request(&l, 4242, STARTED, RUN).as_deref(),
        Some(request(4242).nonce.as_str()),
        "accepted, with its nonce"
    );
    assert!(!path.exists(), "used up");
    assert_eq!(
        take_stop_request(&l, 4242, STARTED, RUN),
        None,
        "never twice"
    );
}

/// A marker that names another start time (one left from an earlier
/// stop, read by a later process with the same pid) or another run is
/// refused; no marker for this pid is refused.
#[test]
fn a_marker_for_another_start_time_or_run_or_pid_is_refused() {
    let (_dir, l, _store) = rig();
    write_stop_request(&l, &request(4242)).unwrap();
    assert!(
        take_stop_request(&l, 4242, "2026-12-02T10:00:00.000Z", RUN).is_none(),
        "an earlier stop's marker, a later process"
    );
    write_stop_request(&l, &request(4242)).unwrap();
    assert!(take_stop_request(&l, 4242, STARTED, "another-run").is_none());
    write_stop_request(&l, &request(4242)).unwrap();
    assert!(
        take_stop_request(&l, 4343, STARTED, RUN).is_none(),
        "another pid"
    );
}

/// A marker with any group or other permission bit is refused.
#[test]
fn a_marker_with_group_or_other_permissions_is_refused() {
    for mode in [0o640, 0o604, 0o660, 0o644] {
        let (_dir, l, _store) = rig();
        let path = write_stop_request(&l, &request(4242)).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        assert!(
            take_stop_request(&l, 4242, STARTED, RUN).is_none(),
            "{mode:o}"
        );
    }
}

/// A marker that is a symlink (to a valid one elsewhere) is refused, and
/// writing a marker never follows a link at its place.
#[test]
fn a_marker_that_is_a_symlink_is_refused() {
    let (dir, l, _store) = rig();
    let elsewhere = layout(&dir.path().join("other"));
    std::fs::create_dir_all(elsewhere.dir()).unwrap();
    std::fs::set_permissions(elsewhere.dir(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let real = write_stop_request(&elsewhere, &request(4242)).unwrap();
    std::os::unix::fs::symlink(&real, l.stop_request(4242)).unwrap();

    assert!(
        take_stop_request(&l, 4242, STARTED, RUN).is_none(),
        "a link"
    );

    // Writing replaces the link with a file; the link's target is untouched.
    let before = std::fs::read_to_string(&real).unwrap();
    std::os::unix::fs::symlink(&real, l.stop_request(4242)).unwrap_or(());
    let written = write_stop_request(&l, &request(4242)).unwrap();
    let meta = std::fs::symlink_metadata(&written).unwrap();
    assert!(meta.file_type().is_file(), "a file, not a link");
    assert_eq!(std::fs::read_to_string(&real).unwrap(), before);
}

/// A marker written more than 60 s ago is stale and refused.
#[test]
fn a_stale_marker_is_refused() {
    let (_dir, l, _store) = rig();
    let path = write_stop_request(&l, &request(4242)).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(120))
        .unwrap();
    drop(file);
    assert!(take_stop_request(&l, 4242, STARTED, RUN).is_none());
}
