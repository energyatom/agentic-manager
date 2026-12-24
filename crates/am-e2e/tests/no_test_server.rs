//! Story 5.5a (owner, 2026-12-24): the browser tests' server is am-e2e's own
//! program, `agentic-e2e` (a Keychain in memory, answers from a file). It is
//! built only with am-e2e's feature `e2e-server`, which is never default and
//! which no crate turns on, and it does not compile without debug assertions.
//!
//! am-app's `no_test_server.rs` scans `agentic` for the server's marker line
//! and must not find it. With the feature on, this file runs the same scan on
//! `agentic-e2e` and must find it, so the first scan is known to look for
//! something that is there. The plain test run does not build that program;
//! CI's web job, which builds it for Playwright, runs this file with the
//! feature (`ci_scans_the_test_server_too`). Written first.
#![forbid(unsafe_code)]

#[cfg(feature = "e2e-server")]
#[path = "../../am-app/tests/support/test_server_marker.rs"]
mod test_server_marker;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

const FEATURE: &str = "e2e-server";
const PROGRAM: &str = "agentic-e2e";
/// The command CI runs, with the feature on.
const SCAN: &str = "cargo test -p am-e2e --features e2e-server --test no_test_server";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The workspace's own packages, as Cargo reads their manifests (offline).
fn packages() -> Vec<Value> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .arg("--offline")
        .current_dir(repo())
        .output()
        .expect("cargo metadata runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let meta: Value = serde_json::from_slice(&out.stdout).unwrap();
    meta["packages"].as_array().unwrap().clone()
}

/// The test server's target and the crate that builds it.
fn server(packages: &[Value]) -> (&str, &Value) {
    let found: Vec<(&str, &Value)> = packages
        .iter()
        .flat_map(|p| {
            let targets = p["targets"].as_array().unwrap().iter();
            targets.map(move |t| (p["name"].as_str().unwrap(), t))
        })
        .filter(|(_, t)| t["name"] == PROGRAM && t["kind"] == json!(["bin"]))
        .collect();
    assert_eq!(found.len(), 1, "one crate builds `{PROGRAM}`");
    found[0]
}

/// The same scan that finds nothing in `agentic` finds the marker here.
#[cfg(feature = "e2e-server")]
#[test]
fn the_same_scan_finds_the_marker_in_the_test_server() {
    let program = Path::new(env!("CARGO_BIN_EXE_agentic-e2e"));
    assert!(test_server_marker::program_holds_marker(program));
}

/// AD-15 *Test server*: it runs only on a home folder a test made in the
/// temporary folder. This repo's build folder stands in for a real home: it
/// is refused by name, before anything is written there.
#[cfg(feature = "e2e-server")]
#[test]
fn it_refuses_a_home_that_is_not_a_tests_own() {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("not-a-tests-home");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    // The second one starts in the temporary folder and leaves it.
    let up = std::fs::canonicalize(scratch.path())
        .unwrap()
        .components()
        .skip(1)
        .fold(scratch.path().to_path_buf(), |p, _| p.join(".."))
        .join(home.strip_prefix("/").unwrap());
    for (given, data) in [
        (home.clone(), scratch.path().to_path_buf()),
        (up, scratch.path().to_path_buf()),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_agentic-e2e"))
            // It would refuse the port and stop at once if it went on.
            .args(["serve", "--no-browser", "--project"])
            .env("HOME", &given)
            .env("XDG_DATA_HOME", &data)
            .env("AGENTIC_E2E_ANSWERS", scratch.path().join("answers.json"))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(2), "{said}");
        assert!(said.contains("temporary folder"), "{said}");
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 0, "{said}");
    }
}

/// AD-15 *Test server*: nothing answers for a person at a terminal, so it
/// takes no fake terminal.
#[test]
fn it_has_no_fake_terminal() {
    let packages = packages();
    let (_, server) = server(&packages);
    let source = read(Path::new(server["src_path"].as_str().unwrap()));
    assert!(!source.contains("FakeTerminal"));
}

/// The test above is compiled out of the plain run, so CI must run it.
#[test]
fn ci_scans_the_test_server_too() {
    let ci = read(&repo().join(".github/workflows/ci.yml"));
    let runs = |l: &str| !l.trim_start().starts_with('#') && l.contains(SCAN);
    assert!(ci.lines().any(runs), "a step of ci.yml runs `{SCAN}`");
}

/// `agentic-e2e` is am-e2e's, and Cargo builds it only with the feature.
#[test]
fn the_test_server_is_built_only_with_its_feature() {
    let packages = packages();
    let (owner, server) = server(&packages);
    assert_eq!(owner, "am-e2e");
    assert_eq!(server["required-features"], json!([FEATURE]));
}

/// Declared in am-e2e alone; no feature (`default` included) and no
/// dependency of any crate turns it on.
#[test]
fn the_feature_is_never_default_and_no_crate_enables_it() {
    let packages = packages();
    assert!(packages.len() > 10, "it read the workspace");
    let mut declared = Vec::new();
    for p in &packages {
        let name = p["name"].as_str().unwrap();
        for (feature, enables) in p["features"].as_object().unwrap() {
            if feature == FEATURE {
                declared.push(name);
            }
            for e in enables.as_array().unwrap() {
                // `e2e-server`, `am-e2e/e2e-server` or `am-e2e?/e2e-server`.
                let on = e.as_str().unwrap().rsplit('/').next();
                assert_ne!(on, Some(FEATURE), "{name}'s `{feature}` turns it on");
            }
        }
        for d in p["dependencies"].as_array().unwrap() {
            let asked = d["features"].as_array().unwrap();
            assert!(
                !asked.contains(&json!(FEATURE)),
                "{name} turns it on in {}",
                d["name"]
            );
        }
    }
    assert_eq!(declared, ["am-e2e"], "one crate declares `{FEATURE}`");
}

/// A build without debug assertions (a release) does not compile it.
#[test]
fn a_build_without_debug_assertions_refuses_it() {
    let packages = packages();
    let (_, server) = server(&packages);
    let source = read(Path::new(server["src_path"].as_str().unwrap()));
    let code: String = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .flat_map(str::split_whitespace)
        .collect();
    assert!(
        code.contains("#[cfg(not(debug_assertions))]compile_error!("),
        "`compile_error!` stands alone under `not(debug_assertions)`"
    );
}
