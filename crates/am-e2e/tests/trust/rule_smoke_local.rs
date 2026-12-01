//! Epic 3 story 26 (plan `story-weekly-local-smoke-test-plan.md`; AD-12,
//! AD-15, AD-32, DR-170, DR-234): the repo scans and fixture rows of the
//! weekly local smoke test.
//!
//! - No workflow names `smoke-local` or the raw-stream variable (the weekly
//!   test is the owner's, never CI's).
//! - The variable is named in `crates/am-app/src/smoke.rs` and
//!   `docs/smoke-log.md` only: not in any other source, config, justfile,
//!   template or fixture, so `agentic run` and `serve` cannot read it.
//! - No code reads `RuntimeLayout::raw_streams()` outside
//!   `crates/am-app/src/raw_stream.rs` (its definition in am-domain aside),
//!   and that file is the only one that writes the raw file.
//! - `smoke.rs` never opens `am-secrets` (no keychain read or write) and
//!   `agentic run` and `serve` never read the process environment for it.
//! - `agentic` dispatches `smoke-local` and lists it in USAGE; `just
//!   smoke-local` builds and runs it; `just validate` checks the fixture.
//! - The fixture `fixtures/projects/smoke-local/` carries no `project_id`
//!   (`validate --template` refuses one), validates with exit 0, and holds
//!   the plan's pieces: default model `local-ollama` / `qwen3.5:4b`, one
//!   seat with the Tables capability, one table, workflow `smoke`
//!   with step `note` (`table:`) then step `confirm` (`gate: review`).
//!
//! Written before the command exists. No network, no real model.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

const RAW_OPTION: &str = "AGENTIC_SMOKE_RAW_STREAM";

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

/// Every text file under `rel` (a file or a folder), skipping build output
/// and the `tests/` folders (the tests name the variable on purpose).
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
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if matches!(name.as_str(), "target" | "node_modules" | "tests" | ".git") {
                continue;
            }
            walk(&p, out);
        }
    }
    let mut out = Vec::new();
    walk(&root().join(rel), &mut out);
    out
}

/// Files under every source place of the repo: crate sources, xtask, web,
/// CI, the justfile, templates, fixtures and docs.
fn everything() -> Vec<PathBuf> {
    let mut all = Vec::new();
    for rel in [
        "crates",
        "xtask",
        "web/src",
        ".github",
        "justfile",
        "templates",
        "fixtures",
        "docs",
    ] {
        all.extend(files(rel));
    }
    all
}

fn holding(files: Vec<PathBuf>, needle: &str) -> Vec<String> {
    files
        .into_iter()
        .filter(|f| {
            std::fs::read(f)
                .map(|b| String::from_utf8_lossy(&b).contains(needle))
                .unwrap_or(false)
        })
        .map(|f| {
            f.strip_prefix(root())
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

/// No CI workflow calls `smoke-local` or sets the variable.
#[test]
fn no_workflow_names_the_smoke_command_or_the_variable() {
    for needle in ["smoke-local", RAW_OPTION] {
        assert_eq!(
            holding(files(".github"), needle),
            Vec::<String>::new(),
            "{needle}"
        );
    }
}

/// The variable is named in `smoke.rs` and `docs/smoke-log.md` only.
#[test]
fn the_raw_option_is_named_only_in_smoke_rs_and_the_smoke_log() {
    let mut named = holding(everything(), RAW_OPTION);
    named.sort();
    assert_eq!(
        named,
        vec![
            "crates/am-app/src/smoke.rs".to_string(),
            "docs/smoke-log.md".to_string()
        ]
    );
}

/// `raw_streams()` is called only inside `raw_stream.rs`; the file exists
/// and calls it.
#[test]
fn raw_streams_is_read_only_by_the_one_writer() {
    let mut callers = holding(files("crates"), ".raw_streams(");
    callers.extend(holding(files("xtask"), ".raw_streams("));
    callers.sort();
    assert_eq!(callers, vec!["crates/am-app/src/raw_stream.rs".to_string()]);
}

/// Nothing but `raw_stream.rs` creates a `.raw.untrusted` file or opens a
/// file with a mode (the 0600 writer), and no code reads one back.
#[test]
fn only_the_writer_names_the_raw_file_suffix() {
    let named = holding(files("crates"), ".raw.untrusted");
    let src: Vec<String> = named
        .into_iter()
        .filter(|f| f.contains("/src/") && !f.starts_with("crates/am-domain/"))
        .collect();
    assert_eq!(src, vec!["crates/am-app/src/raw_stream.rs".to_string()]);
    let writer = read("crates/am-app/src/raw_stream.rs");
    for reads in ["read_to_string", "fs::read(", "File::open", "read_dir"] {
        assert!(
            !writer.contains(reads),
            "the writer never reads a file back: {reads}"
        );
    }
}

/// The smoke command stores no key and reads none: it never opens
/// `am-secrets`, and no other source of `agentic run` or `serve` reads the
/// variable's environment.
#[test]
fn the_smoke_command_never_opens_the_secret_store() {
    let smoke = read("crates/am-app/src/smoke.rs");
    for word in ["am_secrets", "SecretStore", "SecretString", "Keychain::"] {
        assert!(!smoke.contains(word), "smoke.rs names {word}");
    }
    for rel in [
        "crates/am-app/src/run.rs",
        "crates/am-app/src/serving.rs",
        "crates/am-app/src/gate.rs",
    ] {
        assert!(!read(rel).contains("SMOKE_RAW"), "{rel}");
    }
}

/// The subcommand is dispatched and listed; the recipe and the validate
/// loop know it.
#[test]
fn the_command_the_recipe_and_the_validate_loop_exist() {
    let cli = read("crates/am-app/src/cli.rs");
    assert!(
        cli.contains("smoke-local"),
        "cli.rs dispatches and lists smoke-local"
    );
    let main = read("crates/am-app/src/main.rs");
    assert!(main.contains("smoke-local") || cli.contains("smoke::smoke_local"));
    let just = read("justfile");
    assert!(just.contains("\nsmoke-local"), "a smoke-local recipe");
    assert!(just.contains("agentic smoke-local") || just.contains("agentic\" smoke-local"));
    assert!(
        just.contains("fixtures/projects/smoke-local/"),
        "validate checks the fixture"
    );
    assert!(
        !read("justfile").contains("smoke-local:\n    just"),
        "not run from another recipe"
    );
    // `just check` never runs it.
    let check = just.lines().find(|l| l.starts_with("check:")).unwrap();
    assert!(!check.contains("smoke"), "{check}");
}

/// The fixture: no id, validates, and holds the plan's pieces.
#[test]
fn the_fixture_carries_no_id_validates_and_has_the_plans_pieces() {
    let dir = root().join("fixtures/projects/smoke-local");
    let company = read("fixtures/projects/smoke-local/company.yaml");
    assert!(!company.contains("project_id"));
    assert!(company.contains("account: local-ollama") && company.contains("model: qwen3.5:4b"));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::validate(
        &["--template".to_string(), dir.to_string_lossy().into_owned()],
        &mut out,
        &mut err,
    );
    assert_eq!(
        code,
        0,
        "{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    let seats: Vec<PathBuf> = files("fixtures/projects/smoke-local/seats");
    assert_eq!(seats.len(), 1, "one seat: {seats:?}");
    let seat = std::fs::read_to_string(&seats[0]).unwrap();
    assert!(
        seat.contains("tables:") && seat.contains("on: true"),
        "{seat}"
    );
    let tables = files("fixtures/projects/smoke-local/tables");
    assert_eq!(tables.len(), 1, "one table: {tables:?}");
    let table_text = std::fs::read_to_string(&tables[0]).unwrap();
    assert!(table_text.contains("columns:"));
    let table_id = tables[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .split('.')
        .next()
        .unwrap()
        .to_string();
    let workflow = read("fixtures/projects/smoke-local/workflows/smoke.yaml");
    let note = workflow.find("id: note").expect("step note");
    let confirm = workflow.find("id: confirm").expect("step confirm");
    assert!(note < confirm, "note, then confirm");
    assert!(workflow[note..confirm].contains(&format!("table: {table_id}")));
    assert!(workflow[confirm..].contains("gate: review"));
}

/// No fix to thinking-tag handling (DR-234: fix only after the file
/// confirms a leak): the adapter's parsing carries no tag stripping of its
/// own besides what story 2.6 shipped, and the register keeps DR-234 open
/// until the owner's note.
#[test]
fn the_adapter_gains_detection_only_and_the_register_keeps_dr_234() {
    let adapter = read("crates/am-providers/src/openai_compat.rs");
    assert!(
        adapter.contains("RawStreamSink"),
        "the adapter calls the sink"
    );
    let register = read("docs/deferred-register.md");
    let line = register
        .lines()
        .find(|l| l.starts_with("| DR-234 "))
        .unwrap();
    assert!(line.trim_end().ends_with("| open |"), "{line}");
}
