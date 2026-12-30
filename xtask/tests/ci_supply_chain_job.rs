//! DR-572: the macOS job overran its 60 minutes because `just supply-chain`
//! (cargo-deny, then cargo-audit, which downloads the advisory database) ran
//! after `just check` in the same job. Owner, 2026-12-30: it runs alone in a
//! small Linux job, with the advisory database cached for the day. These tests
//! hold that split: the Linux job runs the same recipe, retried, after a
//! daily cache restore, on the same docs-only rule as macOS, and the macOS job
//! no longer runs it. Written first.
#![forbid(unsafe_code)]

use std::path::Path;

fn ci() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    std::fs::read_to_string(root.join(".github/workflows/ci.yml")).expect("ci.yml")
}

/// The trimmed lines of a YAML text, comments and blank lines left out.
fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// One job of ci.yml, from its key to the next job's key.
fn job(key: &str) -> Vec<String> {
    let ci = ci();
    let start = format!("\n  {key}:\n");
    let rest = ci
        .split(&start)
        .nth(1)
        .unwrap_or_else(|| panic!("ci.yml has no `{key}` job"));
    let mut body = String::new();
    for line in rest.lines() {
        // The next job key sits at two spaces; its comment block starts there too.
        if line.starts_with("  ") && !line.starts_with("   ") && !line.trim_start().is_empty() {
            break;
        }
        body.push_str(line);
        body.push('\n');
    }
    lines(&body)
}

fn at(lines: &[String], want: &str) -> usize {
    lines
        .iter()
        .position(|l| l.contains(want))
        .unwrap_or_else(|| panic!("no `{want}` in {lines:#?}"))
}

#[test]
fn supply_chain_runs_in_its_own_linux_job_with_a_retry() {
    let job = job("supply");
    for want in [
        "name: Supply chain (just supply-chain)",
        "runs-on: ubuntu-24.04",
        "needs: changes",
        "run: bash .github/retry.sh just supply-chain",
    ] {
        assert!(
            job.iter().any(|l| l.trim_start_matches("- ") == want),
            "the supply job has no `{want}`"
        );
    }
    // The tools the recipe runs, at the versions the macOS job installed.
    let tools = job
        .iter()
        .find(|l| l.starts_with("tool:"))
        .expect("an install-action tool line");
    // The recipe's last line is `cargo nextest run -p xtask --run-ignored only`.
    for tool in [
        "just",
        "cargo-deny@0.21.0",
        "cargo-audit@0.23.0",
        "cargo-nextest@0.9.152",
    ] {
        assert!(tools.contains(tool), "{tools}");
    }
    // The checkout keeps no credential, crates are fetched locked and retried,
    // and the xtask test build is cached like the other Rust jobs.
    assert!(job.iter().any(|l| l == "persist-credentials: false"));
    assert!(
        job.iter()
            .any(|l| l == "run: bash .github/retry.sh cargo fetch --locked")
    );
    let rc = at(
        &job,
        "Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0",
    );
    assert!(rc < at(&job, "run: bash .github/retry.sh just supply-chain"));
    assert_eq!(job[rc + 1..rc + 3], ["with:", "cache-on-failure: true"]);
    assert!(job.iter().any(|l| l == "restore-keys: advisory-db-"));
}

/// The same rule as macOS: skipped on a docs-only pull request (a skipped job
/// reports success to a required check), run on everything else.
#[test]
fn the_supply_job_follows_the_docs_only_rule_and_has_its_own_timeout() {
    let job = job("supply");
    assert!(job.contains(
        &"if: ${{ !cancelled() && needs.changes.outputs.macos != 'false' }}".to_string()
    ));
    let timeout = job
        .iter()
        .find_map(|l| l.strip_prefix("timeout-minutes: "))
        .expect("a timeout");
    assert!(
        timeout.parse::<u32>().unwrap() <= 30,
        "a small job: {timeout}"
    );
}

/// The advisory database is restored before the recipe and its key holds the
/// day, so the first run of a day downloads it and the rest reuse it.
#[test]
fn the_advisory_database_is_cached_by_day_and_restored_before_the_run() {
    let job = job("supply");
    let day = at(&job, "date -u +%F");
    let cache = at(&job, "actions/cache@");
    let run = at(&job, "run: bash .github/retry.sh just supply-chain");
    assert!(day < cache && cache < run);
    assert!(
        job[cache].contains("# v"),
        "pinned by SHA with a version comment"
    );
    let sha = job[cache]
        .split('@')
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap();
    assert_eq!(sha.len(), 40, "pinned by commit SHA: {sha}");
    let step = &job[cache..run];
    assert!(
        step.iter().any(|l| l == "path: ~/.cargo/advisory-db"),
        "{step:#?}"
    );
    assert!(
        step.iter()
            .any(|l| l.starts_with("key: ") && l.contains("steps.day.outputs.day")),
        "{step:#?}"
    );
}

/// The macOS job keeps everything else and runs no supply-chain recipe.
#[test]
fn the_macos_job_no_longer_runs_supply_chain() {
    let job = job("macos");
    assert!(
        !job.iter().any(|l| l.contains("supply-chain")),
        "the macOS job still runs supply-chain"
    );
    assert!(job.iter().any(|l| l == "run: just check"));
}

/// Story 5.50: `just check` runs no cargo-deny or cargo-audit (their tests are
/// ignored there), so the macOS job does not install them; the supply job does.
#[test]
fn the_macos_job_installs_no_cargo_deny_or_cargo_audit() {
    let macos = job("macos");
    let tools = macos
        .iter()
        .find(|l| l.starts_with("tool:"))
        .expect("an install-action tool line");
    for gone in ["cargo-deny", "cargo-audit"] {
        assert!(
            !tools.contains(gone),
            "the macOS job installs {gone}: {tools}"
        );
    }
    // DR-583: just is pinned to the supply job's version, not left floating.
    assert_eq!(*tools, "tool: just@1.59.0,cargo-nextest@0.9.152");
    let supply = job("supply");
    let tools = supply
        .iter()
        .find(|l| l.starts_with("tool:"))
        .expect("an install-action tool line");
    for tool in ["cargo-deny@0.21.0", "cargo-audit@0.23.0"] {
        assert!(tools.contains(tool), "{tools}");
    }
}

/// Nothing else moved: the other jobs and their timeouts are as they were.
#[test]
fn no_timeout_was_raised() {
    let ci = ci();
    assert!(job("macos").contains(&"timeout-minutes: 60".to_string()));
    assert!(job("linux").contains(&"timeout-minutes: 45".to_string()));
    assert!(ci.contains("timeout-minutes: 5\n"));
}
