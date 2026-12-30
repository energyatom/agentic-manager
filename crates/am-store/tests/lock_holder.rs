//! Story 3.11 review round 1, R2 and R3 (AD-20 as amended 2026-12-02,
//! AD-32): the project lock's record names what the holder runs and
//! whether a SIGTERM stops it gracefully. Only the holder marks its own
//! record, after its stop watcher is installed (`agentic run`, `resume`,
//! `gate`); `agentic serve` marks itself `serve`, never stoppable. A record
//! with no mark (any other command, or a holder before its watcher is in
//! place) reads as not stoppable, so `agentic stop` never signals it.
//!
//! The API pinned here (tests first, 2026-12-02):
//!
//! ```text
//! am_store::HolderRole { Run, Resume, Gate, Serve }
//! am_store::mark_holder(layout: &RuntimeLayout, role: HolderRole) -> Result<(), StoreError>
//! LockHolder { .., role: Option<String>, stoppable: bool }
//! ```
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::Path;

use am_domain::RuntimeLayout;
use am_store::{
    HolderRole, LockHolder, lock_holder, mark_holder, mark_source_holder, open_runtime,
};

const HOST: &str = "Test Mac (lock marks)";

fn layout(base: &Path) -> RuntimeLayout {
    RuntimeLayout::at(base.join("rt"))
}

fn holder(base: &Path) -> LockHolder {
    lock_holder(&layout(base)).expect("a readable record")
}

/// A record with no mark (as every open writes it) is not stoppable.
#[test]
fn an_unmarked_record_is_not_stoppable() {
    let dir = tempfile::tempdir().unwrap();
    let _store = open_runtime(&layout(dir.path()), HOST.into()).unwrap();
    let h = holder(dir.path());
    assert_eq!(h.pid, std::process::id());
    assert_eq!(h.role, None);
    assert!(!h.stoppable);
}

/// R2: each engine command marks its record with its name and stoppable;
/// pid, host and start time are kept as the open wrote them.
#[test]
fn run_resume_and_gate_mark_their_record_stoppable() {
    for (role, word) in [
        (HolderRole::Run, "run"),
        (HolderRole::Resume, "resume"),
        (HolderRole::Gate, "gate"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let _store = open_runtime(&layout(dir.path()), HOST.into()).unwrap();
        let before = holder(dir.path());

        mark_holder(&layout(dir.path()), role).unwrap();

        let after = holder(dir.path());
        assert_eq!(after.role.as_deref(), Some(word));
        assert!(after.stoppable, "{word}");
        assert_eq!(
            (after.pid, &after.host, &after.command, &after.started_at),
            (
                before.pid,
                &before.host,
                &before.command,
                &before.started_at
            ),
            "{word}: only the marks change"
        );
    }
}

/// R3: `agentic serve` names itself in the record and is never stoppable.
#[test]
fn serve_is_named_and_never_stoppable() {
    let dir = tempfile::tempdir().unwrap();
    let _store = open_runtime(&layout(dir.path()), HOST.into()).unwrap();

    mark_holder(&layout(dir.path()), HolderRole::Serve).unwrap();

    let h = holder(dir.path());
    assert_eq!(h.role.as_deref(), Some("serve"));
    assert!(!h.stoppable);
}

/// Story 12.31 (DR-550): a Source's load or test names the Source too, and
/// is stoppable only while it listens for the stop. No id adds a line.
#[test]
fn a_load_and_a_test_name_their_source() {
    for (role, word) in [(HolderRole::Load, "load"), (HolderRole::Test, "test")] {
        for listens in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let _store = open_runtime(&layout(dir.path()), HOST.into()).unwrap();
            assert_eq!(holder(dir.path()).source, None);

            mark_source_holder(
                &layout(dir.path()),
                role,
                "listing\nstoppable: yes",
                listens,
            )
            .unwrap();

            let h = holder(dir.path());
            assert_eq!(h.role.as_deref(), Some(word));
            assert_eq!(h.source.as_deref(), Some("listing stoppable: yes"));
            assert_eq!(h.stoppable, listens, "{word}");
        }
    }
}

/// Only the holder marks the record: with the lock not held, or a record
/// naming another process, nothing is written and the mark is refused.
#[test]
fn only_the_holder_marks_its_record() {
    let dir = tempfile::tempdir().unwrap();
    let l = layout(dir.path());
    {
        let _store = open_runtime(&l, HOST.into()).unwrap();
    }
    let left = std::fs::read_to_string(l.lock()).unwrap();
    assert!(mark_holder(&l, HolderRole::Run).is_err(), "no lock held");
    assert_eq!(std::fs::read_to_string(l.lock()).unwrap(), left);

    let _store = open_runtime(&l, HOST.into()).unwrap();
    let own = std::fs::read_to_string(l.lock()).unwrap();
    let forged = own.replace(&format!("pid: {}", std::process::id()), "pid: 4194303");
    std::fs::write(l.lock(), &forged).unwrap();
    assert!(
        mark_holder(&l, HolderRole::Run).is_err(),
        "a record naming another process"
    );
    assert_eq!(std::fs::read_to_string(l.lock()).unwrap(), forged);
}
