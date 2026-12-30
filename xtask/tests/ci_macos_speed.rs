//! Story 5.39 (DR-481): the required macOS job is faster and checks as much as
//! before. Its longest part is running the tests, and in the store's tests
//! most of that is SQLite compiled unoptimised, so the job lays
//! `.github/ci-cargo.toml` over the dev profile. These tests hold that file to
//! that one setting, keep the cache in step with it, and hold the job's list
//! of checks. Written first.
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
    // The macOS job ends where the supply-chain job starts (DR-572).
    let job = job.split("\n  supply:\n").next().unwrap();
    lines(job.split("\n  linux:\n").next().unwrap())
}

fn at(lines: &[String], want: &str) -> usize {
    lines
        .iter()
        .position(|l| l.contains(want))
        .unwrap_or_else(|| panic!("the macOS job has no `{want}`"))
}

/// Only the dependencies are optimised. Our own crates keep the dev profile,
/// and this file cannot turn off debug assertions or overflow checks, allow a
/// lint, or change what is tested.
#[test]
fn the_ci_profile_optimises_the_dependencies_and_sets_nothing_else() {
    assert_eq!(
        lines(&text(".github/ci-cargo.toml")),
        ["[profile.dev.package.\"*\"]", "opt-level = 2"]
    );
}

/// The profile is in place before cargo first runs, nothing else writes to
/// cargo's config, and the file's hash is in the cache key: an exact key match
/// is never saved again, so without it a changed profile would rebuild every
/// dependency until a manifest or the lock file next changed.
#[test]
fn the_macos_job_lays_the_profile_first_and_keys_its_cache_by_it() {
    let job = macos();
    // The runner has no ~/.cargo before cargo first runs (run 52372043079).
    let home: Vec<&String> = job.iter().filter(|l| l.contains(".cargo")).collect();
    assert_eq!(
        home,
        [
            "mkdir -p \"${CARGO_HOME:-$HOME/.cargo}\"",
            "cat .github/ci-cargo.toml >> \"${CARGO_HOME:-$HOME/.cargo}/config.toml\"",
        ],
        "only the profile is written to cargo's config, in a folder that exists"
    );
    let lay = at(&job, "cat .github/ci-cargo.toml >>");
    assert!(lay < at(&job, "cargo fetch --locked"));
    let cache = at(&job, "Swatinem/rust-cache@");
    assert!(lay < cache);
    // The whole step: its three lines, then the next step.
    assert_eq!(
        job[cache + 1..cache + 4],
        [
            "with:",
            "cache-on-failure: true",
            "key: ${{ hashFiles('.github/ci-cargo.toml') }}",
        ]
    );
    assert!(job[cache + 4].starts_with("- "), "{}", job[cache + 4]);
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
