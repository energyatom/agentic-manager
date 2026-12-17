//! `cargo xtask seam-guard`, story 4.18a review round 2 of PR 213, finding
//! L2 (LOW; AD-15, AD-16): the app's own create baselines,
//! `grant_hold::baseline_created` and `grant_hold::created_baseline`
//! (which record a project the app just made as approved), are named only
//! in `crates/am-app/src/grant_hold.rs` (their definitions and the one
//! call between them), `crates/am-app/src/golden_local.rs` and
//! `crates/am-app/src/smoke.rs` (the two scratch projects the app makes),
//! and in tests. Any other shipped source naming either (a route, the run
//! path, the CLI's create, another crate) fails the guard, naming the
//! file, the line and the name. Written before the seam exists.
//!
//! Pinned (tester, review round 2): two `SEAMS` entries, `baseline_created`
//! and `created_baseline`, each with homes `crates/am-app/src/grant_hold.rs`,
//! `crates/am-app/src/golden_local.rs` and `crates/am-app/src/smoke.rs`
//! (any place in a home may name it). The real tree passes.
#![forbid(unsafe_code)]

mod common;

use common::{stderr, stdout, write, xtask};

fn guard(root: &std::path::Path) -> std::process::Output {
    xtask(&["seam-guard", "--root", &root.to_string_lossy()])
}

const HOLD: &str = "crates/am-app/src/grant_hold.rs";
const HOLD_SOURCE: &str = "pub(crate) fn baseline_created(places: &Places, root: &Path) -> Result<u32, String> {\n    created_baseline(&store(places), root)\n}\npub(crate) fn created_baseline(store: &Store, root: &Path) -> Result<u32, String> {\n    Ok(1)\n}\n";
const GOLDEN: &str = "crates/am-app/src/golden_local.rs";
const GOLDEN_CALL: &str = "fn scratch(places: &Places, root: &Path) {\n    let _ = crate::grant_hold::baseline_created(places, root);\n}\n";
const SMOKE: &str = "crates/am-app/src/smoke.rs";
const SMOKE_CALL: &str = "fn smoke(places: &Places, root: &Path) {\n    let _ = crate::grant_hold::baseline_created(places, root);\n}\n";

fn homes(root: &std::path::Path) {
    write(root, HOLD, HOLD_SOURCE);
    write(root, GOLDEN, GOLDEN_CALL);
    write(root, SMOKE, SMOKE_CALL);
}

#[test]
fn shipped_code_naming_a_create_baseline_outside_its_homes_fails() {
    for name in ["baseline_created", "created_baseline"] {
        for (what, file, source) in [
            (
                "the run path",
                "crates/am-app/src/run.rs",
                format!(
                    "fn start(places: &Places, root: &Path) {{\n    let _ = crate::grant_hold::{name}(places, root);\n}}\n"
                ),
            ),
            (
                "the CLI's create",
                "crates/am-app/src/cli/create.rs",
                format!(
                    "fn create(store: &Store, root: &Path) {{\n    let _ = grant_hold::{name}(store, root);\n}}\n"
                ),
            ),
            (
                "a server route",
                "crates/am-server/src/reload.rs",
                format!("async fn reload() {{\n    let _ = am_app::grant_hold::{name};\n}}\n"),
            ),
            (
                "a cfg(test) module of another am-app file",
                "crates/am-app/src/serving.rs",
                format!(
                    "#[cfg(test)]\nmod tests {{\n    fn rig(store: &Store, root: &Path) {{\n        let _ = crate::grant_hold::{name}(store, root);\n    }}\n}}\n"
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
fn the_hold_golden_local_smoke_and_tests_may_name_the_create_baselines() {
    let tmp = tempfile::tempdir().unwrap();
    homes(tmp.path());
    write(
        tmp.path(),
        "crates/am-app/tests/grant_baseline.rs",
        "fn made(store: &Store, root: &Path) {\n    let _ = created_baseline(store, root);\n    let _ = baseline_created(places(), root);\n}\n",
    );
    let out = guard(tmp.path());
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
}

#[test]
fn the_repository_names_the_create_baselines_only_in_their_homes() {
    let out = guard(&common::repo_root());
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
}
