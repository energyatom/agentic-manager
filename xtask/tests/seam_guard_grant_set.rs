//! `cargo xtask seam-guard`, story 4.18a review round 1 of PR 213, finding
//! 4 (MEDIUM; AD-15, AD-16): the store's typed command that writes the
//! approved grant set, `Writer::approve_grant_set`, is named only in
//! am-store (its definition) and `crates/am-app/src/grant_hold.rs` (the
//! Reload's confirmation and the app's own create baselines), and in tests.
//! Any other shipped source naming it (a route, the run path, a
//! `cfg(test)` module of another crate) fails the guard, naming the file,
//! the line and `approve_grant_set`. Written before the seam exists.
//!
//! Pinned (tester, review round 1): a `SEAMS` entry for `approve_grant_set`
//! with homes `crates/am-store/src/` and `crates/am-app/src/grant_hold.rs`
//! (any place in a home may name it). The real tree passes
//! (`seam_guard.rs`'s `the_repository_never_names_the_test_constructor_in_shipped_code`).
#![forbid(unsafe_code)]

mod common;

use common::{stderr, stdout, write, xtask};

fn guard(root: &std::path::Path) -> std::process::Output {
    xtask(&["seam-guard", "--root", &root.to_string_lossy()])
}

const STORE: &str = "crates/am-store/src/lib.rs";
const STORE_DEFINITION: &str = "pub struct Writer;\nimpl Writer {\n    pub fn approve_grant_set(&self, by: Actor, approval: GrantApproval) -> Result<u32, StoreError> {\n        grant_set::apply_approve(by, approval)\n    }\n}\n";
const HOLD: &str = "crates/am-app/src/grant_hold.rs";
const HOLD_CALL: &str = "pub(crate) fn created_baseline(store: &Store, root: &Path) -> Result<u32, String> {\n    store.writer().approve_grant_set(crate::runtime::owner(), approval(root)).map_err(|e| e.to_string())\n}\n";

#[test]
fn shipped_code_naming_approve_grant_set_outside_the_store_and_the_hold_fails() {
    for (what, file, source) in [
        (
            "the run path",
            "crates/am-app/src/run.rs",
            "fn start(store: &Store) {\n    let _ = store.writer().approve_grant_set(owner(), approval());\n}\n",
        ),
        (
            "golden-local",
            "crates/am-app/src/golden_local.rs",
            "fn baseline(store: &Store) {\n    let _ = store\n        .writer()\n        .approve_grant_set(owner(), approval());\n}\n",
        ),
        (
            "a server route",
            "crates/am-server/src/reload.rs",
            "async fn reload(w: &am_store::Writer) {\n    let _ = w.approve_grant_set(person(), approval());\n}\n",
        ),
        (
            "a cfg(test) module of another crate",
            "crates/am-engine/src/run.rs",
            "#[cfg(test)]\nmod tests {\n    fn rig(w: &am_store::Writer) {\n        let _ = w.approve_grant_set(person(), approval());\n    }\n}\n",
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), STORE, STORE_DEFINITION);
        write(tmp.path(), HOLD, HOLD_CALL);
        write(tmp.path(), file, source);
        let out = guard(tmp.path());
        let err = stderr(&out);
        assert!(!out.status.success(), "{what}: must fail: {err}");
        assert!(err.contains(file), "{what}: names the file: {err}");
        assert!(
            err.contains("approve_grant_set"),
            "{what}: names approve_grant_set: {err}"
        );
    }

    // The store, the hold and the tests folders pass.
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), STORE, STORE_DEFINITION);
    write(
        tmp.path(),
        "crates/am-store/src/grant_set.rs",
        "//! See Writer::approve_grant_set.\npub(crate) fn apply_approve() {}\n",
    );
    write(tmp.path(), HOLD, HOLD_CALL);
    write(
        tmp.path(),
        "crates/am-e2e/tests/trust/support/grant.rs",
        "fn approve(store: &Store) {\n    let _ = store.writer().approve_grant_set(person(), approval());\n}\n",
    );
    write(
        tmp.path(),
        "crates/am-app/tests/support/first_load.rs",
        "fn confirm(store: &Store) {\n    let _ = store.writer().approve_grant_set(person(), approval());\n}\n",
    );
    let out = guard(tmp.path());
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
}
