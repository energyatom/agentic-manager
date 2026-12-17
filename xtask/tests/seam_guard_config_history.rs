//! `cargo xtask seam-guard`, story 4.18a review round 2 of PR 213, finding
//! L4 (LOW; AD-15, AD-16): the History port's intent steps,
//! `ConfigHistory::begin_intent`, `ConfigHistory::begin_proposal_intent`
//! and `ConfigHistory::commit_entry` (each intent carries the
//! `tracked_before_sha256` the approved grant set follows), are called
//! only by the config writer (am-config), implemented only by the store
//! (am-store) and the test fake (am-testkit), and declared only in the
//! port (`crates/am-domain/src/config_history.rs`); tests may name them.
//! Any other shipped source naming one (am-app, a server route, the
//! engine, a `cfg(test)` module of another crate) fails the guard, naming
//! the file, the line and the name. Written before the seam exists.
//!
//! Pinned (tester, review round 2): three `SEAMS` entries,
//! `begin_intent`, `begin_proposal_intent` and `commit_entry`, each with
//! homes `crates/am-config/src/`, `crates/am-store/src/`,
//! `crates/am-testkit/src/` and `crates/am-domain/src/config_history.rs`
//! (any place in a home may name it). The real tree passes (no other
//! crate's src names them on head 63975ac).
#![forbid(unsafe_code)]

mod common;

use common::{stderr, stdout, write, xtask};

fn guard(root: &std::path::Path) -> std::process::Output {
    xtask(&["seam-guard", "--root", &root.to_string_lossy()])
}

const NAMES: [&str; 3] = ["begin_intent", "begin_proposal_intent", "commit_entry"];

fn homes(root: &std::path::Path) {
    write(
        root,
        "crates/am-domain/src/config_history.rs",
        "pub trait ConfigHistory {\n    fn begin_intent(&self, actor: Actor, intent: NewIntent) -> Result<String, HistoryError>;\n    fn begin_proposal_intent(&self, by: Actor, intent: NewIntent, proposal: String) -> Result<String, HistoryError>;\n    fn commit_entry(&self, actor: Actor, intent_id: String) -> Result<HistoryEntry, HistoryError>;\n}\n",
    );
    write(
        root,
        "crates/am-config/src/writer.rs",
        "fn step(h: &dyn ConfigHistory) {\n    let id = h.begin_intent(owner(), intent()).unwrap();\n    let _ = h.begin_proposal_intent(owner(), intent(), p());\n    let _ = h.commit_entry(owner(), id);\n}\n",
    );
    write(
        root,
        "crates/am-store/src/config_history.rs",
        "impl ConfigHistory for StoreConfigHistory {\n    fn begin_intent(&self, a: Actor, i: NewIntent) -> R<String> { todo() }\n    fn begin_proposal_intent(&self, a: Actor, i: NewIntent, p: String) -> R<String> { todo() }\n    fn commit_entry(&self, a: Actor, id: String) -> R<HistoryEntry> { todo() }\n}\n",
    );
    write(
        root,
        "crates/am-testkit/src/lib.rs",
        "impl ConfigHistory for InMemoryConfigHistory {\n    fn begin_intent(&self, a: Actor, i: NewIntent) -> R<String> { todo() }\n    fn begin_proposal_intent(&self, a: Actor, i: NewIntent, p: String) -> R<String> { todo() }\n    fn commit_entry(&self, a: Actor, id: String) -> R<HistoryEntry> { todo() }\n}\n",
    );
}

#[test]
fn shipped_code_naming_an_intent_step_outside_its_homes_fails() {
    for name in NAMES {
        for (what, file, source) in [
            (
                "the grant hold",
                "crates/am-app/src/grant_hold.rs",
                format!(
                    "fn record(h: &StoreConfigHistory) {{\n    let _ = h.{name}(owner(), intent());\n}}\n"
                ),
            ),
            (
                "a server route",
                "crates/am-server/src/reload.rs",
                format!(
                    "async fn reload(h: Arc<dyn ConfigHistory>) {{\n    let _ = h.{name}(person(), intent());\n}}\n"
                ),
            ),
            (
                "another impl of the port",
                "crates/am-engine/src/history.rs",
                format!(
                    "impl ConfigHistory for Mine {{\n    fn {name}(&self, a: Actor, i: NewIntent) -> R<String> {{ todo() }}\n}}\n"
                ),
            ),
            (
                "a cfg(test) module of another crate",
                "crates/am-server/src/config.rs",
                format!(
                    "#[cfg(test)]\nmod tests {{\n    fn rig(h: &dyn ConfigHistory) {{\n        let _ = h.{name}(person(), intent());\n    }}\n}}\n"
                ),
            ),
            (
                "elsewhere in am-domain",
                "crates/am-domain/src/widening.rs",
                format!(
                    "//! text\nfn f(h: &dyn ConfigHistory) {{\n    let _ = h.{name}(a(), i());\n}}\n"
                ),
            ),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            homes(tmp.path());
            write(tmp.path(), file, &source);
            let out = guard(tmp.path());
            let err = stderr(&out);
            assert!(!out.status.success(), "{name}, {what}: must fail: {err}");
            assert!(err.contains(file), "{name}, {what}: names the file: {err}");
            assert!(err.contains(name), "{name}, {what}: names {name}: {err}");
        }
    }
}

#[test]
fn the_writer_the_store_the_fake_the_port_and_tests_may_name_the_intent_steps() {
    let tmp = tempfile::tempdir().unwrap();
    homes(tmp.path());
    write(
        tmp.path(),
        "crates/am-e2e/tests/config_history.rs",
        "fn step(h: &dyn ConfigHistory) {\n    let id = h.begin_intent(owner(), intent()).unwrap();\n    let _ = h.begin_proposal_intent(owner(), intent(), p());\n    let _ = h.commit_entry(owner(), id);\n}\n",
    );
    write(
        tmp.path(),
        "crates/am-config/tests/writer.rs",
        "impl ConfigHistory for SaveDuringWrite {\n    fn begin_intent(&self, a: Actor, i: NewIntent) -> R<String> { self.inner.begin_intent(a, i) }\n    fn commit_entry(&self, a: Actor, id: String) -> R<HistoryEntry> { self.inner.commit_entry(a, id) }\n}\n",
    );
    let out = guard(tmp.path());
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
}

#[test]
fn the_repository_names_the_intent_steps_only_in_their_homes() {
    let out = guard(&common::repo_root());
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
}

/// Review round 1 of PR 217 (item 5): the startup reconcile,
/// `ConfigHistory::reconcile_intent`, completes an intent as `commit_entry`
/// does, so it has the same homes: named outside them, the guard fails.
#[test]
fn shipped_code_naming_the_reconcile_step_outside_its_homes_fails() {
    for (what, file) in [
        ("the grant hold", "crates/am-app/src/grant_hold.rs"),
        ("a server route", "crates/am-server/src/reload.rs"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        homes(tmp.path());
        write(
            tmp.path(),
            "crates/am-config/src/writer.rs",
            "fn settle(h: &dyn ConfigHistory) {\n    let _ = h.reconcile_intent(owner(), id());\n}\n",
        );
        write(
            tmp.path(),
            file,
            "fn settle(h: &dyn ConfigHistory) {\n    let _ = h.reconcile_intent(person(), id());\n}\n",
        );
        let out = guard(tmp.path());
        let err = stderr(&out);
        assert!(!out.status.success(), "{what}: must fail: {err}");
        assert!(err.contains(file), "{what}: names the file: {err}");
        assert!(err.contains("reconcile_intent"), "{what}: names it: {err}");
    }
}
