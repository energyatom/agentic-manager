//! Epic 3 story 13 (the story plan of ticket 3.13: Boundaries, Never and
//! the acceptance criteria; AD-12, AD-15, AD-32, AD-47; DR-112, DR-137,
//! DR-234): the repo scans of `agentic golden-local` and the coverage gate.
//!
//! - No CI workflow runs golden-local or names either of its variables
//!   (`AGENTIC_GOLDEN_MODEL`, `AGENTIC_GOLDEN_ACCOUNT`,
//!   `AGENTIC_GOLDEN_REVIEWER_MODEL`) or the raw-stream
//!   switch (`AGENTIC_GOLDEN_RAW_STREAM`); the owner runs it.
//! - The switch is read only in `crates/am-app/src/golden_local.rs` (and
//!   named in the owner's checklist); no UI, API route, config field or flag
//!   on `agentic run` names golden-local.
//! - golden-local never opens the secret store (no keychain read or write).
//! - The tainted-row seam (`am_app::run::testing::with_row_inputs`) is
//!   compiled only under am-app's `test-support` feature, which the binary
//!   never enables.
//! - The `agentic` binary dispatches `golden-local`; `just golden` runs the
//!   one golden test, `just golden-local` the command, `just coverage` the
//!   coverage; `just check` never runs golden-local.
//! - CI runs the coverage gate as its own Linux job: `cargo
//!   llvm-cov nextest` (0.9.2) and fails under 80% lines on am-engine and
//!   am-store (DR-112).
//! - The owner's checklist names the switch; the register closes DR-112 and
//!   DR-137.
//!
//! Written before the command exists. No network, no real model.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

const RAW_SWITCH: &str = "AGENTIC_GOLDEN_RAW_STREAM";
const MODEL_VAR: &str = "AGENTIC_GOLDEN_MODEL";
const ACCOUNT_VAR: &str = "AGENTIC_GOLDEN_ACCOUNT";
const REVIEWER_VAR: &str = "AGENTIC_GOLDEN_REVIEWER_MODEL";
const GOLDEN_LOCAL_RS: &str = "crates/am-app/src/golden_local.rs";
const CHECKLIST: &str = "docs/3.13-golden-local-checklist.md";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn read(rel: &str) -> String {
    let path = root().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Every file under `rel` (a file or a folder), skipping build output and
/// the `tests/` folders (the tests name the variables on purpose).
fn files(rel: &str) -> Vec<PathBuf> {
    fn walk(path: &Path, out: &mut Vec<PathBuf>) {
        if path.is_file() {
            out.push(path.to_path_buf());
            return;
        }
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        for e in entries.map(|e| e.unwrap()) {
            let name = e.file_name().to_string_lossy().into_owned();
            if matches!(name.as_str(), "target" | "node_modules" | "tests" | ".git") {
                continue;
            }
            walk(&e.path(), out);
        }
    }
    let mut out = Vec::new();
    walk(&root().join(rel), &mut out);
    out
}

/// The files of every source place but `docs/`: crate sources, xtask, web,
/// CI, the justfile, templates and fixtures.
fn sources() -> Vec<PathBuf> {
    let mut all = Vec::new();
    for rel in [
        "crates",
        "xtask",
        "web/src",
        ".github",
        "justfile",
        "templates",
        "fixtures",
    ] {
        all.extend(files(rel));
    }
    all
}

fn rel(path: &Path) -> String {
    path.strip_prefix(root())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn holding(files: Vec<PathBuf>, needle: &str) -> Vec<String> {
    let mut out: Vec<String> = files
        .into_iter()
        .filter(|f| {
            std::fs::read(f)
                .map(|b| String::from_utf8_lossy(&b).contains(needle))
                .unwrap_or(false)
        })
        .map(|f| rel(&f))
        .collect();
    out.sort();
    out
}

/// The body lines of the justfile recipe `name` (its indented lines).
fn recipe(justfile: &str, name: &str) -> Vec<String> {
    let mut lines = justfile.lines().skip_while(|l| {
        !l.split_once(':')
            .is_some_and(|(head, _)| head.split_whitespace().next() == Some(name))
    });
    let Some(_) = lines.next() else {
        return Vec::new();
    };
    lines
        .take_while(|l| l.starts_with(' ') || l.starts_with('\t'))
        .map(|l| l.trim().to_string())
        .collect()
}

/// The text of the CI job `name` (from its `  <name>:` line to the next
/// job's).
fn job(ci: &str, name: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in ci.lines() {
        let is_job = line.starts_with("  ")
            && !line.starts_with("   ")
            && line.trim_end().ends_with(':')
            && !line.trim().starts_with('#');
        if is_job {
            inside = line.trim() == format!("{name}:");
        }
        if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The job names under `jobs:`.
fn jobs(ci: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut under = false;
    for line in ci.lines() {
        if line.starts_with("jobs:") {
            under = true;
            continue;
        }
        if under && !line.starts_with(' ') && !line.trim().is_empty() {
            under = false;
        }
        if under
            && line.starts_with("  ")
            && !line.starts_with("   ")
            && line.trim_end().ends_with(':')
            && !line.trim().starts_with('#')
        {
            out.push(line.trim().trim_end_matches(':').to_string());
        }
    }
    out
}

fn sample() -> serde_json::Value {
    serde_json::from_str(&read("fixtures/templates/sample.json")).unwrap()
}

/// No CI workflow calls golden-local or sets any of its variables.
#[test]
fn no_workflow_names_golden_local_or_its_variables() {
    for needle in [
        "golden-local",
        "golden_local",
        RAW_SWITCH,
        MODEL_VAR,
        ACCOUNT_VAR,
        REVIEWER_VAR,
    ] {
        assert_eq!(
            holding(files(".github"), needle),
            Vec::<String>::new(),
            "{needle}"
        );
    }
}

/// The raw-stream switch is read only in `golden_local.rs` (no other source,
/// config, justfile, template or fixture names it), and the owner's
/// checklist names it.
#[test]
fn the_raw_switch_is_read_only_in_golden_local_rs() {
    assert_eq!(
        holding(sources(), RAW_SWITCH),
        vec![GOLDEN_LOCAL_RS.to_string()]
    );
    assert!(
        read(CHECKLIST).contains(RAW_SWITCH),
        "the checklist names the switch"
    );
}

/// The model and Account variables are read only in `golden_local.rs` among
/// the crate sources.
#[test]
fn the_model_variables_are_read_only_in_golden_local_rs() {
    for var in [MODEL_VAR, ACCOUNT_VAR, REVIEWER_VAR] {
        let named: Vec<String> = holding(files("crates"), var)
            .into_iter()
            .filter(|f| f.contains("/src/"))
            .collect();
        assert_eq!(named, vec![GOLDEN_LOCAL_RS.to_string()], "{var}");
    }
}

/// golden-local stores no key and reads none: it never opens `am-secrets`
/// (plan, Never: no keychain read or write in golden-local).
#[test]
fn golden_local_never_opens_the_secret_store() {
    let text = read(GOLDEN_LOCAL_RS);
    for word in [
        "am_secrets",
        "SecretStore",
        "SecretString",
        "Keychain::",
        "keychain(",
    ] {
        assert!(!text.contains(word), "golden_local.rs names {word}");
    }
}

/// No UI, API route, config field or flag on `agentic run` for golden-local
/// or its variables (plan, Never).
#[test]
fn no_ui_route_config_field_or_run_flag_names_golden_local() {
    let mut places = files("web/src");
    places.extend(files("crates/am-server/src"));
    places.extend(files("crates/am-api/src"));
    places.extend(files("crates/am-config/src"));
    for f in places {
        let text = String::from_utf8_lossy(&std::fs::read(&f).unwrap()).to_lowercase();
        assert!(!text.contains("golden"), "{} names golden-local", rel(&f));
    }
    let run = read("crates/am-app/src/run.rs");
    for word in ["golden-local", "AGENTIC_GOLDEN", "--raw"] {
        assert!(!run.contains(word), "run.rs names `{word}`");
    }
}

/// The tainted-row seam is compiled only under am-app's `test-support`
/// feature: `run.rs` declares its `testing` module right under that `cfg`,
/// the module holds `with_row_inputs`, the feature is no default, and no
/// shipped command names the seam.
#[test]
fn the_test_support_seam_is_compiled_out_of_the_binary() {
    let run = read("crates/am-app/src/run.rs");
    assert!(run.contains("fn with_row_inputs"), "the seam is in run.rs");
    let lines: Vec<&str> = run.lines().collect();
    let decls: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.trim_start().starts_with("pub mod testing"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(decls.len(), 1, "one `pub mod testing` in run.rs");
    let above: Vec<&str> = lines[..decls[0]]
        .iter()
        .rev()
        .map(|l| l.trim())
        .filter(|l| !l.starts_with("///") && !l.starts_with("//"))
        .take(1)
        .collect();
    assert_eq!(
        above,
        vec!["#[cfg(feature = \"test-support\")]"],
        "the module is compiled only under the feature"
    );
    let manifest = read("crates/am-app/Cargo.toml");
    let default = manifest
        .lines()
        .find(|l| l.trim_start().starts_with("default"))
        .unwrap_or_default();
    assert!(!default.contains("test-support"), "{default}");
    for rel in [
        "crates/am-app/src/main.rs",
        "crates/am-app/src/cli.rs",
        "crates/am-app/src/gate.rs",
        "crates/am-app/src/resume.rs",
        "crates/am-app/src/serving.rs",
        GOLDEN_LOCAL_RS,
    ] {
        assert!(
            !read(rel).contains("with_row_inputs"),
            "{rel} names the seam"
        );
    }
}

/// The binary dispatches `golden-local` and lists it; `just golden` runs
/// the one golden test, `just golden-local` the command on the sample's
/// flow, `just coverage` the coverage; `just check` never runs
/// golden-local, and no recipe runs it from another.
#[test]
fn the_command_and_the_recipes_exist() {
    let main = read("crates/am-app/src/main.rs");
    assert!(main.contains("\"golden-local\""), "main.rs dispatches it");
    let usage = main
        .lines()
        .find(|l| l.contains("usage: agentic serve"))
        .unwrap_or_default();
    assert!(usage.contains("agentic golden-local"), "listed in USAGE");
    let cli = read("crates/am-app/src/cli.rs");
    assert!(
        cli.contains("GoldenContext") && cli.contains("golden_local"),
        "cli.rs exports GoldenContext and golden_local"
    );

    let just = read("justfile");
    assert_eq!(
        recipe(&just, "golden"),
        vec!["cargo nextest run -p am-e2e --test golden_so_far --test golden_chain".to_string()],
        "`just golden` runs the golden flow and, from story 4.13, the chain"
    );
    let local = recipe(&just, "golden-local").join("\n");
    let s = sample();
    let folder = format!("templates/samples/{}", s["sample"].as_str().unwrap());
    let flow = s["report_flow"]["workflow"].as_str().unwrap();
    assert!(
        local.contains("golden-local") && local.contains(&folder) && local.contains(flow),
        "`just golden-local` runs the command on the sample's flow: {local}"
    );
    // Story 4.21 (DR-275): it seeds the scratch copy's table with the
    // labelled test rows of the fixture, named here, never in `crates/`.
    assert!(
        local.contains("--seed-rows fixtures/golden-local/rows.json"),
        "`just golden-local` passes the seed rows: {local}"
    );
    // Story 4.13: only this recipe asks for the release gate's record.
    assert!(
        local.ends_with(" --record"),
        "it asks for a record: {local}"
    );
    assert_eq!(just.matches("--record").count(), 1);
    let coverage = recipe(&just, "coverage").join("\n");
    assert!(coverage.contains("llvm-cov"), "{coverage}");
    let check = just.lines().find(|l| l.starts_with("check:")).unwrap();
    assert!(!check.contains("golden-local"), "{check}");
    assert!(!check.contains("coverage"), "{check}");
    for line in just.lines().filter(|l| l.trim_start().starts_with("just ")) {
        assert!(
            !line.contains("golden-local"),
            "run from another recipe: {line}"
        );
    }
}

/// DR-112 (owner, 2026-12-04): the coverage gate is its own parallel Linux
/// job, so the Linux portability job runs the tests once, within 45 minutes.
/// The coverage job frees runner disk, runs `cargo llvm-cov nextest`
/// (installed at 0.9.2) and fails under 80% of lines on am-engine and
/// am-store; it runs those steps only when am-engine, am-store or the CI file
/// changed, and otherwise passes so a required check never waits. The macOS
/// job still runs `just check`.
#[test]
fn ci_fails_the_coverage_job_under_80_percent_lines_on_engine_and_store() {
    let ci = read(".github/workflows/ci.yml");
    assert_eq!(
        jobs(&ci),
        vec![
            "changes".to_string(),
            "macos".to_string(),
            "supply".to_string(),
            "linux".to_string(),
            "web".to_string(),
            "coverage".to_string()
        ],
        "the jobs the owner's merge rule and ruleset count (owner, 2026-12-16: \
         `changes` decides whether macOS is skipped on a docs-only PR; story 5.1 \
         adds `web`, a new job the owner may add to the ruleset; DR-572 adds \
         `supply`, `just supply-chain` moved out of macOS, the same)"
    );
    let coverage = job(&ci, "coverage");
    assert!(
        coverage.contains(&format!("name: {COVERAGE_JOB_NAME}")),
        "{coverage}"
    );
    assert!(coverage.contains("cargo llvm-cov nextest"), "{coverage}");
    assert!(coverage.contains("cargo-llvm-cov@0.9.2"), "{coverage}");
    assert!(coverage.contains("--fail-under-lines 80"), "{coverage}");
    assert!(coverage.contains("--exclude am-desktop"), "{coverage}");
    assert!(coverage.contains("Free runner disk space"), "{coverage}");
    for path in ["crates/am-engine/", "crates/am-store/"] {
        assert!(coverage.contains(path), "the change filter names {path}");
    }
    assert!(
        !coverage.contains("\n    if:") && !ci.contains("paths:"),
        "no workflow or job-level skip: a skipped required check never reports"
    );
    let linux = job(&ci, "linux");
    assert!(
        !linux.contains("llvm-cov"),
        "the Linux job runs the tests once"
    );
    assert!(linux.contains("timeout-minutes: 45"), "{linux}");
    assert!(
        linux.contains("--exclude am-desktop"),
        "the Linux job still builds and tests every crate but am-desktop: {linux}"
    );
    let macos = job(&ci, "macos");
    assert!(macos.contains("run: just check"), "{macos}");
    assert!(!macos.contains("llvm-cov"), "coverage runs on Linux only");
}

/// PR #395's coverage job filled the runner disk twice, 3,474 of 5,856 tests
/// in. It removes more preinstalled software it never uses, before anything
/// is built, and the test processes of one binary share a few profile files
/// (`%4m`, merged under a lock) instead of leaving one file each (`%p`).
#[test]
fn the_coverage_job_frees_more_disk_and_shares_its_profile_files() {
    assert_coverage_job_saves_disk(".github/workflows/ci.yml");
}

/// Story 5.56 (DR-609): the weekly run is the same instrumented build on the
/// same runner, so it needs the same disk settings.
#[test]
fn the_weekly_coverage_job_frees_more_disk_and_shares_its_profile_files() {
    assert_coverage_job_saves_disk(".github/workflows/coverage-weekly.yml");
}

/// The `coverage` job of `workflow` removes the unused software before it
/// installs anything, and names its profile files with `%4m`.
fn assert_coverage_job_saves_disk(workflow: &str) {
    let text = read(workflow);
    let coverage = job(&text, "coverage");
    let free = coverage.find("- name: Free runner disk space").unwrap();
    let step = &coverage[free..];
    let step = &step[..step.find("- name: Rust toolchain").unwrap()];
    let removed: Vec<&str> = step
        .lines()
        .filter_map(|l| l.trim().strip_prefix("sudo rm -rf "))
        .flat_map(str::split_whitespace)
        .collect();
    for path in [
        "/usr/share/dotnet",
        "/usr/local/lib/android",
        "/opt/ghc",
        "/usr/local/.ghcup",
        "/opt/hostedtoolcache/CodeQL",
        "/usr/share/swift",
        "/usr/local/share/boost",
        "/usr/share/miniconda",
        "/usr/local/julia*",
        "/usr/lib/jvm",
        "/opt/az",
        "/opt/microsoft",
        "/usr/local/share/powershell",
        "/usr/local/lib/node_modules",
    ] {
        assert!(removed.contains(&path), "{path} is not removed: {step}");
    }
    assert!(
        step.contains(
            "if command -v docker >/dev/null; then docker system prune --all --force || true; fi"
        ),
        "docker images are removed where docker exists, and a failed prune never fails the job: {step}"
    );
    let gate = &coverage[coverage.find("- name: Line-coverage gate").unwrap()..];
    assert!(
        gate.contains("LLVM_PROFILE_FILE_NAME: agentic-manager-%4m.profraw"),
        "one profile file per test process fills the disk: {gate}"
    );
}

/// DR-273 (owner, 2026-12-04): a weekly coverage run on main backstops the
/// per-PR job's change filter. It runs the same gate on every crate's tests
/// with no change filter, on a schedule and on demand, never on a PR.
#[test]
fn a_weekly_coverage_run_on_main_backstops_the_change_filter() {
    let weekly = read(".github/workflows/coverage-weekly.yml");
    assert!(weekly.contains("schedule:"), "{weekly}");
    assert!(weekly.contains("- cron:"), "{weekly}");
    assert!(weekly.contains("workflow_dispatch:"), "{weekly}");
    assert!(!weekly.contains("pull_request"), "never on a PR: {weekly}");
    assert!(weekly.contains("ref: main"), "it measures main: {weekly}");
    assert!(weekly.contains("cargo llvm-cov nextest"), "{weekly}");
    assert!(weekly.contains("cargo-llvm-cov@0.9.2"), "{weekly}");
    assert!(weekly.contains("--fail-under-lines 80"), "{weekly}");
    assert!(weekly.contains("--exclude am-desktop"), "{weekly}");
    assert!(weekly.contains("Free runner disk space"), "{weekly}");
    assert!(
        !weekly.contains("steps.changes"),
        "no change filter: {weekly}"
    );
    assert!(
        weekly.contains("contents: read"),
        "read-only token: {weekly}"
    );
}

/// The coverage job's display name, which the owner adds to the ruleset.
const COVERAGE_JOB_NAME: &str = "Linux coverage gate (80% lines, am-engine and am-store)";

/// The owner's checklist names `just golden-local`, the model variables and
/// the switch, and no placeholder is left from before this story.
#[test]
fn the_checklist_names_the_command_and_its_variables() {
    let text = read(CHECKLIST);
    for word in [
        "just golden-local",
        MODEL_VAR,
        ACCOUNT_VAR,
        REVIEWER_VAR,
        RAW_SWITCH,
    ] {
        assert!(text.contains(word), "the checklist names {word}");
    }
    assert!(
        !text.contains("<RAW_STREAM_SWITCH_FROM_3.13>"),
        "the placeholder is filled"
    );
    assert!(
        !text.contains("is not in the `justfile` yet"),
        "the recipe exists now"
    );
    // Story 4.21: the checklist says the scratch copy's table holds seeded
    // test rows (tainted, Import) and the sample never does.
    assert!(
        text.contains("test rows"),
        "the checklist names the seeded test rows"
    );
}

/// The register closes DR-112 (the coverage gate) and DR-137 (the sample flow's gate)
/// with this story.
#[test]
fn the_register_closes_dr_112_and_dr_137() {
    let register = read("docs/deferred-register.md");
    for id in ["DR-112", "DR-137"] {
        let row = register
            .lines()
            .find(|l| l.starts_with(&format!("| {id} |")))
            .unwrap_or_else(|| panic!("{id} is in the register"));
        assert!(
            row.trim_end().ends_with("| closed |"),
            "{id} is closed: {row}"
        );
    }
}
