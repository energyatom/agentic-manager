//! `release-check` (story 4.13; AD-33 as amended; owner, 2026-12-27): whether
//! HEAD may be tagged v0.1.0. It runs in the git repository of the working
//! folder and takes no option at all, so nothing can be skipped.
//!
//! Every check runs even after one failed, the quick ones first:
//! 1. HEAD is `origin/main` as last pulled, and no tracked file is changed
//!    (untracked files, such as `.claude/worktrees/`, do not count);
//! 2. the owner's golden-local record of HEAD ([`RECORDS`]) is a pass of
//!    [`WORKFLOW`] of [`TEMPLATE`] on [`MODEL`] from unchanged files, at most one repair per step;
//! 3. the deferred register's release mode at gate 4.13;
//! 4. `just check`;
//! 5. every test file of am-e2e's `tests/trust/` and `tests/engine/`, found
//!    by reading the directory, never a list; a file that is no test target
//!    is a failure, since its tests would run nowhere;
//! 6. HEAD, the tracked files and the record again, as the checks take
//!    minutes. An untracked file in a source folder is a warning only.
//!
//! It names every failure and the next command. It only reads and tests: it
//! never starts golden-local or a model, asks the remote (git's credential
//! helper could open the key store), makes a tag or writes the register.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::{Failure, register, stories};

/// The gate story, whose due must-close rows the register refuses.
const GATE: &str = "4.13";
/// The one model the record must be made on (owner, 2026-12-27).
const MODEL: &str = "qwen3.5:9b";
/// Where golden-local leaves its records, under HOME
/// (`AppDataLayout::golden_records`; v0.1 is macOS only, AD-47).
const RECORDS: &str = "Library/Application Support/agentic-manager/golden-local";
const FIELDS: [&str; 8] = [
    "sha", "clean", "template", "workflow", "model", "run_id", "result", "repairs",
];
/// The one run that counts: this workflow of this template (owner,
/// 2026-12-27); golden-local records any shipped template's workflow.
const TEMPLATE: &str = "templates/samples/company-a";
const WORKFLOW: &str = "f1";
/// The owner's steps; the golden-local command is read from here, as its
/// variables are named only by golden-local itself.
const OWNER_CHECK: &str = "docs/owner-checks/4-13-v0-1-release.md";
const E2E: &str = "crates/am-e2e";
const PULL: &str = "git switch main && git pull --ff-only";
const TAG: &str = "git tag -a v0.1.0 -m \"Agentic Manager v0.1.0\"";
const PUSH: &str = "git push origin v0.1.0";

/// Runs every check; `Ok` holds the two tag commands.
pub fn run() -> Result<String, Failure> {
    let cwd = std::env::current_dir().map_err(|e| Failure::Setup(format!("no folder: {e}")))?;
    let root = PathBuf::from(git(&cwd, &["rev-parse", "--show-toplevel"]).map_err(Failure::Setup)?);
    let head = git(&root, &["rev-parse", "--verify", "HEAD"]).map_err(Failure::Setup)?;

    let mut findings: Vec<String> = Vec::new();
    // Each failed check's next command. The first is printed: the order is
    // the one to work in, the record last, as any fix makes a new commit.
    let mut next: Vec<String> = Vec::new();

    let tree = tree(&root, &head);
    report("HEAD and tracked files", &tree);
    if !tree.is_empty() {
        next.push(PULL.into());
    }
    findings.extend(tree);

    let (seen, record) = record(&head);
    println!(
        "HEAD {head} | golden-local record {}",
        seen.as_deref().unwrap_or("none")
    );
    report("golden-local record", &record);

    let rows = register_rows(&root);
    report("register", &rows);
    if !rows.is_empty() {
        next.push(format!("cargo xtask register --release --gate {GATE}"));
    }
    findings.extend(rows);

    let gate = start(&root, "just", &["check".to_string()]);
    let gate: Vec<String> = gate
        .err()
        .map(|why| format!("`just check` failed ({why})"))
        .into_iter()
        .collect();
    report("just check", &gate);
    if !gate.is_empty() {
        next.push("just check".into());
    }
    findings.extend(gate);

    for dir in ["trust", "engine"] {
        let (failed, command) = suite(&root, dir);
        report(&format!("{E2E}/tests/{dir}/"), &failed);
        if !failed.is_empty() {
            next.push(command);
        }
        findings.extend(failed);
    }

    // Again, naming only what was not so at the start.
    let late = |now: Vec<String>, named: &[String]| -> Vec<String> {
        now.into_iter()
            .filter(|f| !named.contains(f))
            .map(|f| format!("while the checks ran: {f}"))
            .collect()
    };
    let moved = match git(&root, &["rev-parse", "--verify", "HEAD"]) {
        Ok(now) if now == head => self::tree(&root, &head),
        Ok(now) => vec![format!("HEAD moved from {head} to {now}")],
        Err(why) => vec![why],
    };
    let moved = late(moved, &findings);
    report("HEAD and tracked files, again", &moved);
    if !moved.is_empty() {
        next.push(PULL.into());
    }
    findings.extend(moved);

    let replaced = late(self::record(&head).1, &record);
    report("golden-local record, again", &replaced);
    if !record.is_empty() || !replaced.is_empty() {
        next.push(golden_command(&root));
    }
    findings.extend(record);
    findings.extend(replaced);

    // Last, so it is seen: the checks may have used these, and the tag
    // would not hold them.
    for path in untracked(&root) {
        println!("warning: not in the commit: {path}");
    }

    match next.first() {
        None => Ok(format!(
            "{head} may be tagged. The owner tags it, after a look at any saved raw stream ({OWNER_CHECK}):\nnext: {TAG}\nnext: {PUSH}"
        )),
        Some(next) => {
            println!("next: {next}");
            Err(Failure::Findings(findings))
        }
    }
}

/// One line per check, as it ends.
fn report(check: &str, failed: &[String]) {
    match failed.len() {
        0 => println!("ok      {check}"),
        n => println!("FAILED  {check} ({n})"),
    }
}

/// git's trimmed output in `root`, or its words.
fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .current_dir(root);
    // The repository is the one at `root`, whatever a hook exported.
    for name in ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE"] {
        command.env_remove(name);
    }
    let out = command
        .output()
        .map_err(|e| format!("git cannot be started: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// Starts `program` in `root` with this terminal; `Err` says how it failed.
fn start(root: &Path, program: &str, args: &[String]) -> Result<(), String> {
    println!("running {program} {}", args.join(" "));
    let mut command = Command::new(program);
    command.args(args).current_dir(root);
    // nextest's settings in the environment (retries, a profile) could let
    // a failing test through.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("NEXTEST_") {
            command.env_remove(name);
        }
    }
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(status.to_string()),
        Err(e) => Err(format!("{program} cannot be started: {e}")),
    }
}

/// HEAD against `origin/main`, and every changed tracked file.
fn tree(root: &Path, head: &str) -> Vec<String> {
    let mut found = Vec::new();
    match git(root, &["rev-parse", "--verify", "refs/remotes/origin/main"]) {
        Ok(main) if main == head => {}
        Ok(main) => found.push(format!("HEAD {head} is not origin/main {main}")),
        Err(why) => found.push(format!("origin/main cannot be read: {why}")),
    }
    match git(root, &["status", "--porcelain", "--untracked-files=no"]) {
        Ok(changed) => found.extend(
            changed
                .lines()
                .map(|line| format!("tracked file changed: {}", line.trim())),
        ),
        Err(why) => found.push(why),
    }
    // A file marked assume-unchanged (a small letter) or skip-worktree (S)
    // is left out of the status, changed or not.
    match git(root, &["ls-files", "-v"]) {
        Ok(files) => found.extend(
            files
                .lines()
                .filter(|l| l.starts_with(|c: char| c == 'S' || c.is_ascii_lowercase()))
                .map(|l| {
                    format!(
                        "tracked file hidden from git status: {} (show it with `git update-index --no-assume-unchanged` or `--no-skip-worktree`)",
                        &l[2..]
                    )
                }),
        ),
        Err(why) => found.push(why),
    }
    found
}

/// Untracked files, ignored ones aside, in the folders the checks read.
fn untracked(root: &Path) -> Vec<String> {
    let mut args = vec!["ls-files", "--others", "--exclude-standard", "--"];
    args.extend(["crates", "xtask", "web", "templates", "fixtures"]);
    match git(root, &args) {
        Ok(paths) => paths.lines().map(str::to_string).collect(),
        Err(why) => vec![why],
    }
}

/// The register's release mode, as `cargo xtask register --release --gate`.
fn register_rows(root: &Path) -> Vec<String> {
    match register::run(&register::Inputs {
        register: root.join("docs/deferred-register.md"),
        tickets: root.join("_bmad-output/initiative-agentic-manager/tickets"),
        display_root: root.to_path_buf(),
        release: stories::parse_story(GATE),
    }) {
        Ok(_) => Vec::new(),
        Err(Failure::Findings(found)) => found,
        Err(Failure::Setup(why)) => vec![format!("the register cannot be checked: {why}")],
    }
}

/// Runs every test file of `tests/<dir>/`; what failed, and its command.
fn suite(root: &Path, dir: &str) -> (Vec<String>, String) {
    let folder = format!("{E2E}/tests/{dir}/");
    let mut failed = Vec::new();
    let mut names: Vec<String> = match std::fs::read_dir(root.join(&folder)) {
        Ok(entries) => entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter_map(|name| Some(name.strip_suffix(".rs")?.to_string()))
            .collect(),
        Err(e) => {
            failed.push(format!("{folder} cannot be read: {e}"));
            Vec::new()
        }
    };
    names.sort();
    let manifest = std::fs::read_to_string(root.join(E2E).join("Cargo.toml")).unwrap_or_default();
    names.retain(|name| {
        let listed = manifest.contains(&format!("path = \"tests/{dir}/{name}.rs\""));
        if !listed {
            failed.push(format!(
                "{folder}{name}.rs has no [[test]] target in {E2E}/Cargo.toml, so its tests run nowhere"
            ));
        }
        listed
    });
    let mut args: Vec<String> = ["nextest", "run", "-p", "am-e2e"]
        .map(str::to_string)
        .to_vec();
    for name in &names {
        args.extend(["--test".to_string(), name.clone()]);
    }
    // For a file with no target or an empty folder the gate is the command
    // that fails; the run of the other files would pass.
    let mut command = "just check".to_string();
    if names.is_empty() {
        // With no `--test` nextest would run something else.
        if failed.is_empty() {
            failed.push(format!("{folder} holds no test file"));
        }
    } else if let Err(why) = start(root, "cargo", &args) {
        failed.push(format!("the tests of {folder} failed ({why})"));
        command = format!("cargo {}", args.join(" "));
    }
    (failed, command)
}

/// The record of `head`: the sha to show beside HEAD's, and what is wrong.
fn record(head: &str) -> (Option<String>, Vec<String>) {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return (None, vec!["HOME is not set".into()]);
    };
    let dir = home.join(RECORDS);
    let path = dir.join(format!("{head}.json"));
    let shown = path.display();
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (
                newest(&dir),
                vec![format!("no golden-local record of HEAD {head} ({shown})")],
            );
        }
        Err(e) => return (None, vec![format!("{shown} cannot be read: {e}")]),
    };
    if !meta.is_file() {
        return (None, vec![format!("{shown} is not a plain file")]);
    }
    let mut found = Vec::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        if mode != 0o600 {
            found.push(format!("{shown} has mode {mode:o}, not 600"));
        }
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => return (None, vec![format!("{shown} cannot be read: {e}")]),
    };
    let Ok(Value::Object(record)) = serde_json::from_str::<Value>(&text) else {
        found.push(format!("{shown} is not JSON holding a record"));
        return (None, found);
    };
    for field in record.keys().filter(|k| !FIELDS.contains(&k.as_str())) {
        found.push(format!(
            "the record holds `{field}`, which is no field of it"
        ));
    }
    let mut say = |bad: Option<String>| found.extend(bad);
    let words = |field: &str| record.get(field).and_then(Value::as_str);
    let odd = |field: &str| Some(format!("the record's `{field}` is missing or malformed"));

    let sha = words("sha").map(str::to_string);
    say(match sha.as_deref() {
        None => odd("sha"),
        Some(sha) if sha == head => None,
        Some(sha) => Some(format!(
            "the record is of another commit: {sha}, not {head}"
        )),
    });
    say(match record.get("clean").and_then(Value::as_bool) {
        None => odd("clean"),
        Some(true) => None,
        Some(false) => Some("the record was made with changed tracked files".into()),
    });
    match (words("template"), words("workflow")) {
        (Some(TEMPLATE), Some(WORKFLOW)) => {}
        (Some(template), Some(workflow)) => say(Some(format!(
            "the record is of workflow {workflow} of {template}, not {WORKFLOW} of {TEMPLATE}"
        ))),
        (template, workflow) => {
            for (field, value) in [("template", template), ("workflow", workflow)] {
                if value.is_none() {
                    say(odd(field));
                }
            }
        }
    }
    say(match words("model") {
        None => odd("model"),
        Some(MODEL) => None,
        Some(other) => Some(format!("the record was made on {other}, not {MODEL}")),
    });
    say(match words("run_id") {
        None | Some("") => odd("run_id"),
        Some(_) => None,
    });
    say(match words("result") {
        None => odd("result"),
        Some("pass") => None,
        Some(other) => Some(format!("the recorded run did not pass: {other}")),
    });
    match record.get("repairs").and_then(Value::as_object) {
        None => say(odd("repairs")),
        Some(steps) if steps.is_empty() => say(Some("the record names no step".into())),
        Some(steps) => {
            for (step, n) in steps {
                say(match n.as_u64() {
                    None => odd("repairs"),
                    Some(0 | 1) => None,
                    Some(n) => Some(format!(
                        "the record has {n} repairs on step {step}; at most one passes"
                    )),
                });
            }
        }
    }
    (sha, found)
}

/// The commit of the newest record in `dir`, by its file's name.
fn newest(dir: &Path) -> Option<String> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok()?;
            let sha = name.strip_suffix(".json")?.to_string();
            Some((e.metadata().ok()?.modified().ok()?, sha))
        })
        .max()
        .map(|(_, sha)| sha)
}

/// The golden-local command of the owner's steps.
fn golden_command(root: &Path) -> String {
    std::fs::read_to_string(root.join(OWNER_CHECK))
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|l| l.ends_with(" just golden-local"))
                .map(str::to_string)
        })
        .unwrap_or_else(|| format!("the golden-local step of {OWNER_CHECK}"))
}
