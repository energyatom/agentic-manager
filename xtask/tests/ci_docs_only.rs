//! CI chore (owner, 2026-12-16): the `macOS arm64 (just check)` job is skipped
//! on a pull request whose changed files are all under `docs/` or
//! `_bmad-output/`, and stays on for every other change, for a push and for
//! any other event. `.github/docs_only.sh <event> <base>` prints `macos=true`
//! or `macos=false` and fails safe (true) when the file list cannot be
//! computed. The workflow keeps the Linux jobs (and the register check, which
//! runs in the Linux job) on every pull request. Written first.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repo with a seed commit, then one commit touching `files`; returns what
/// the script prints for `event` against `base` (`None` = the seed commit).
fn answer(files: &[&str], event: &str, base: Option<&str>) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("seed"), "x").unwrap();
    git(d, &["add", "-A"]);
    git(d, &["commit", "-q", "-m", "seed"]);
    let seed = git(d, &["rev-parse", "HEAD"]);
    for f in files {
        let p = d.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "y").unwrap();
    }
    git(d, &["add", "-A"]);
    git(d, &["commit", "-q", "--allow-empty", "-m", "change"]);
    let base = base.map(str::to_string).unwrap_or(seed);
    let out = Command::new("bash")
        .arg(repo_root().join(".github/docs_only.sh"))
        .args([event, &base])
        .current_dir(d)
        .output()
        .unwrap();
    assert!(out.status.success(), "script must always exit 0: {out:?}");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .last()
        .unwrap_or("")
        .to_string()
}

fn pr(files: &[&str]) -> String {
    answer(files, "pull_request", None)
}

#[test]
fn a_docs_only_pull_request_skips_macos() {
    assert_eq!(pr(&["docs/a.md", "_bmad-output/x/b.md"]), "macos=false");
}

#[test]
fn a_code_path_keeps_macos() {
    assert_eq!(pr(&["crates/am-engine/src/lib.rs"]), "macos=true");
}

#[test]
fn a_mixed_change_keeps_macos() {
    assert_eq!(pr(&["docs/a.md", "justfile"]), "macos=true");
}

#[test]
fn look_alike_prefixes_and_the_workflow_keep_macos() {
    assert_eq!(pr(&["docs-extra/a.md"]), "macos=true");
    assert_eq!(pr(&["_bmad-outputs/a.md"]), "macos=true");
    assert_eq!(pr(&[".github/workflows/ci.yml"]), "macos=true");
}

#[test]
fn a_push_or_any_other_event_keeps_macos() {
    assert_eq!(answer(&["docs/a.md"], "push", None), "macos=true");
    assert_eq!(
        answer(&["docs/a.md"], "workflow_dispatch", None),
        "macos=true"
    );
}

/// A pure rename out of source into docs/ lists only its destination under
/// rename detection, so the script must list both paths.
#[test]
fn a_rename_out_of_source_into_docs_keeps_macos() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(d.join("crates/x/src")).unwrap();
    std::fs::write(d.join("crates/x/src/x.rs"), "pub fn f() {}\n".repeat(20)).unwrap();
    git(d, &["add", "-A"]);
    git(d, &["commit", "-q", "-m", "seed"]);
    let seed = git(d, &["rev-parse", "HEAD"]);
    std::fs::create_dir_all(d.join("docs")).unwrap();
    git(d, &["mv", "crates/x/src/x.rs", "docs/x.rs"]);
    git(d, &["commit", "-q", "-m", "move"]);
    let out = Command::new("bash")
        .arg(repo_root().join(".github/docs_only.sh"))
        .args(["pull_request", &seed])
        .current_dir(d)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "macos=true");
}

#[test]
fn an_empty_change_list_keeps_macos() {
    assert_eq!(pr(&[]), "macos=true");
}

#[test]
fn an_unusable_base_fails_safe() {
    let zeros = "0".repeat(40);
    assert_eq!(
        answer(&["docs/a.md"], "pull_request", Some(&zeros)),
        "macos=true"
    );
    assert_eq!(
        answer(&["docs/a.md"], "pull_request", Some("")),
        "macos=true"
    );
}

fn job(text: &str, name: &str) -> String {
    let head = format!("\n  {name}:\n");
    let Some(start) = text.find(&head) else {
        return String::new();
    };
    let rest = &text[start + head.len()..];
    let mut end = rest.len();
    let mut pos = 0;
    for line in rest.split_inclusive('\n') {
        let top = line.starts_with("  ")
            && !line.starts_with("   ")
            && line.trim_end().ends_with(':')
            && !line.trim_start().starts_with('#');
        if top {
            end = pos;
            break;
        }
        pos += line.len();
    }
    rest[..end].to_string()
}

fn ci() -> String {
    std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).unwrap()
}

#[test]
fn the_changes_job_feeds_the_macos_job_which_runs_unless_explicitly_false() {
    let text = ci();
    let changes = job(&text, "changes");
    assert!(changes.contains("docs_only.sh"), "{changes}");
    assert!(changes.contains("fetch-depth: 0"), "{changes}");
    assert!(changes.contains("macos:"), "{changes}");
    let macos = job(&text, "macos");
    assert!(macos.contains("name: macOS arm64 (just check)"), "{macos}");
    assert!(macos.contains("needs: changes"), "{macos}");
    assert!(macos.contains("!cancelled()"), "{macos}");
    assert!(!macos.contains("always()"), "{macos}");
    assert!(
        macos.contains("needs.changes.outputs.macos != 'false'"),
        "{macos}"
    );
    // DR-572: `just supply-chain` moved out of the macOS job and keeps the
    // rule it had there, so the supply-chain job is gated the same way.
    let supply = job(&text, "supply");
    assert!(supply.contains("needs: changes"), "{supply}");
    assert!(
        supply.contains("needs.changes.outputs.macos != 'false'"),
        "{supply}"
    );
    assert_eq!(
        text.matches("needs.changes").count(),
        2,
        "only macOS and the supply-chain job are gated"
    );
}

/// Owner decision: push runs only on main; pull requests are covered by their
/// own pull_request run, which still reports every required check.
#[test]
fn push_is_limited_to_main_and_pull_requests_still_run() {
    let text = ci();
    let on = text
        .split("\non:\n")
        .nth(1)
        .and_then(|rest| rest.split("\npermissions:").next())
        .unwrap_or("");
    assert!(on.contains("  pull_request:\n"), "{on}");
    let push = on.split("  push:\n").nth(1).unwrap_or("");
    assert!(push.contains("branches: [main]"), "{on}");
}

#[test]
fn the_linux_jobs_always_run_and_the_linux_job_runs_the_register_check() {
    let text = ci();
    for name in ["linux", "coverage"] {
        let b = job(&text, name);
        assert!(!b.is_empty(), "{name} job found");
        assert!(!b.contains("needs.changes"), "{name}");
        assert!(!b.contains("\n    if:"), "{name}");
    }
    assert!(job(&text, "linux").contains("xtask register"));
}
