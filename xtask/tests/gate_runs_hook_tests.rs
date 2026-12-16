//! DR-372 (owner, 2026-12-16): the gate and both CI jobs run the hook tests
//! (`.claude/hooks/test_*.py`). `just check` (which git's pre-commit and CI's
//! macOS job run) depends on a `hook-tests` recipe that runs every
//! `.claude/hooks/test_*.py` with python3; CI's Linux job runs the recipe
//! too. Written first.
#![forbid(unsafe_code)]

mod common;

use common::repo_root;

/// The body lines of `recipe` in the justfile (until the next unindented line).
fn recipe<'j>(justfile: &'j str, name: &str) -> Option<Vec<&'j str>> {
    let mut lines = justfile.lines();
    lines.find(|l| l.starts_with(&format!("{name}:")))?;
    Some(
        lines
            .take_while(|l| l.starts_with(' ') || l.starts_with('\t'))
            .map(str::trim)
            .collect(),
    )
}

#[test]
fn just_check_and_both_ci_jobs_run_the_hook_tests() {
    let justfile = std::fs::read_to_string(repo_root().join("justfile")).unwrap();
    let check = justfile
        .lines()
        .find(|l| l.starts_with("check:"))
        .expect("a check recipe");
    let deps: Vec<&str> = check["check:".len()..].split_whitespace().collect();
    assert!(
        deps.contains(&"hook-tests"),
        "`just check` runs hook-tests: {check}"
    );
    let body = recipe(&justfile, "hook-tests").expect("a hook-tests recipe");
    assert!(
        body.iter().any(|l| l.contains(".claude/hooks/test_*.py")),
        "the hook-tests recipe runs every .claude/hooks/test_*.py: {body:?}"
    );
    assert!(
        body.iter().any(|l| l.contains("python3 -I")),
        "the hook-tests recipe runs them with python3 -I: {body:?}"
    );
    let ci = std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).unwrap();
    assert!(
        ci.contains("run: just check"),
        "CI's macOS job runs just check"
    );
    assert!(
        ci.contains("run: just hook-tests"),
        "CI's Linux job runs just hook-tests"
    );
    // At least the three hook test files the recipe's glob must find.
    for t in [
        "test_check_before_commit.py",
        "test_check_cargo_target.py",
        "test_plan_gate.py",
    ] {
        assert!(
            repo_root().join(".claude/hooks").join(t).is_file(),
            "{t} exists"
        );
    }
}
