//! Stories 5.39 and 5.41 (DR-481): the required macOS job is faster and checks
//! as much as before. Its longest part is running the tests, and in the
//! store's tests most of that is SQLite compiled unoptimised, so the
//! dependencies are compiled at `opt-level = 2`. Story 5.39 laid that over the
//! dev profile in CI only, through `.github/ci-cargo.toml`; story 5.41 moved
//! the setting into the workspace `Cargo.toml`, where the local gate and every
//! CI job share it. These tests hold the setting to that one place and one
//! value, and hold the job's list of checks.
#![forbid(unsafe_code)]

use std::path::Path;

fn text(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The trimmed lines of a YAML or TOML text, comments and blank lines left out.
fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// The macOS job of ci.yml.
fn macos() -> Vec<String> {
    let ci = text(".github/workflows/ci.yml");
    let job = ci.split("\n  macos:\n").nth(1).expect("a macos job");
    lines(job.split("\n  linux:\n").next().unwrap())
}

fn at(lines: &[String], want: &str) -> usize {
    lines
        .iter()
        .position(|l| l.contains(want))
        .unwrap_or_else(|| panic!("the macOS job has no `{want}`"))
}

/// The lines of one `[profile.dev...]` table of the workspace `Cargo.toml`.
fn profile(table: &str) -> Vec<String> {
    let manifest = text("Cargo.toml");
    let header = format!("\n[{table}]\n");
    let body = manifest
        .split(&header)
        .nth(1)
        .unwrap_or_else(|| panic!("Cargo.toml has no [{table}]"));
    lines(body.split("\n[").next().unwrap())
}

/// Only the dependencies are optimised, in the one place every build reads.
/// Our own crates keep the dev profile, and this table cannot turn off debug
/// assertions or overflow checks, allow a lint, or change what is tested. The
/// two named packages keep level 3, because a named package wins over `"*"`.
#[test]
fn the_workspace_profile_optimises_the_dependencies_and_sets_nothing_else() {
    assert_eq!(profile("profile.dev.package.\"*\""), ["opt-level = 2"]);
    assert_eq!(profile("profile.dev.package.pdf_oxide"), ["opt-level = 3"]);
    assert_eq!(profile("profile.dev.package.zlib-rs"), ["opt-level = 3"]);
}

/// The setting stands in one place: the CI-only file and the macOS job's own
/// writes to cargo's config are gone, and the cache step is the plain one.
/// `Swatinem/rust-cache` keys on the manifests, so a changed profile in the
/// workspace `Cargo.toml` already gives the macOS cache a new key.
#[test]
fn the_setting_is_not_laid_over_cargo_s_config_by_the_macos_job() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    assert!(!root.join(".github/ci-cargo.toml").exists());
    let job = macos();
    for line in &job {
        assert!(!line.contains("ci-cargo"), "{line}");
        assert!(!line.contains(".cargo"), "{line}");
    }
    let cache = at(&job, "Swatinem/rust-cache@");
    assert_eq!(
        job[cache + 1..cache + 3],
        ["with:", "cache-on-failure: true"]
    );
    assert!(job[cache + 3].starts_with("- "), "{}", job[cache + 3]);
}

/// Every check the job had before the story, in the same order, each one
/// failing the job.
#[test]
fn the_macos_job_still_runs_every_check() {
    let job = macos();
    let steps = [
        "name: macOS arm64 (just check)",
        "runs-on: macos-15",
        "run: just check",
        "run: bash .github/retry.sh just supply-chain",
        "run: just web-build",
        "run: cargo build -p am-app --bin agentic --bin agentic-extract",
        "grep -q '<div id=\"root\">' web/dist/index.html",
        "ls web/dist/assets/*.js >/dev/null",
        "grep -aq 'id=\"root\"' target/debug/agentic",
        "run: cargo xtask sign-helpers",
        "name: agentic-macos-arm64",
        "target/debug/agentic",
        "target/debug/agentic-extract",
        "if-no-files-found: error",
        "run: cargo clippy -p am-desktop --all-targets -- -D warnings",
    ];
    let mut last = 0;
    for step in steps {
        let here = job
            .iter()
            .position(|l| l == step || l.strip_prefix("- ") == Some(step))
            .unwrap_or_else(|| panic!("the macOS job no longer has `{step}`"));
        assert!(here >= last, "`{step}` moved");
        last = here;
    }
    // No step swallows its failure or sets a variable of its own (RUSTFLAGS,
    // a nextest or a profile setting), and none runs without `bash -e`.
    for line in &job {
        for word in [
            "continue-on-error",
            "||",
            "set +",
            "; true",
            "; :",
            "exit 0",
            "shell:",
            "env:",
            "GITHUB_ENV",
            "export ",
        ] {
            assert!(!line.contains(word), "`{word}` in the macOS job: {line}");
        }
    }
    assert!(!text(".github/workflows/ci.yml").contains("\ndefaults:"));
    // The job's own `if` (docs-only pull requests) is the only condition.
    let conditions = job
        .iter()
        .filter(|l| l.trim_start_matches("- ").starts_with("if:"));
    assert_eq!(conditions.count(), 1);
}

/// The variables every job sees set how cargo prints, fetches and where it
/// builds, never what a test build checks or which tests run.
#[test]
fn the_workflows_own_variables_change_no_check() {
    let ci = text(".github/workflows/ci.yml");
    let env = ci.split("\nenv:\n").nth(1).expect("a workflow env");
    let env = lines(env.split("\njobs:\n").next().unwrap());
    let names: Vec<&str> = env.iter().filter_map(|l| l.split(':').next()).collect();
    assert_eq!(
        names,
        [
            "CARGO_TERM_COLOR",
            "CARGO_TARGET_DIR",
            "RUST_TOOLCHAIN",
            "CARGO_NET_RETRY",
            "CARGO_HTTP_TIMEOUT",
            "RUSTUP_MAX_RETRIES",
        ]
    );
}
