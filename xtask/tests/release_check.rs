//! Epic 4 story 13: `cargo xtask release-check` (`just release-check`), the
//! v0.1.0 release gate. Written first, from the plan's I/O matrix.
//!
//! Each test makes a small git repository in a temporary folder and runs the
//! built `xtask` in it, with a temporary HOME and stand-in `just` and `cargo`
//! programs first on PATH: they write down what they were asked and fail when
//! told to. The gate itself has no option and no test-only switch. One test
//! uses the real `cargo nextest` on a tiny crate, so a failing test in a file
//! nobody listed is really run into.
#![forbid(unsafe_code)]
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{repo_root, stderr, stdout, write};
use serde_json::{Value, json};

const TICKETS: &str = "_bmad-output/initiative-agentic-manager/tickets";
const REGISTER: &str = "docs/deferred-register.md";
const MANIFEST: &str = "crates/am-e2e/Cargo.toml";
const OWNER_CHECK: &str = "docs/owner-checks/4-13-v0-1-release.md";
const GOLDEN: &str = "SOME_VARIABLE=value just golden-local";
const REGISTER_HEAD: &str = "# Register\n\n## Register\n\n| Id | Kind | Source | Item | Decision | Target | Must close | Status |\n|----|------|--------|------|----------|--------|------------|--------|\n";
const CLOSED: &str = "| DR-001 | deferred | 4.12 | A thing. | Done. | 4.13 | yes | closed |\n";

struct Repo {
    dir: tempfile::TempDir,
}

fn executable(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn target(dir: &str, name: &str) -> String {
    format!("\n[[test]]\nname = \"{name}\"\npath = \"tests/{dir}/{name}.rs\"\n")
}

impl Repo {
    /// A repository every check passes on, but with no golden-local record.
    fn new() -> Repo {
        let r = Repo {
            dir: tempfile::tempdir().unwrap(),
        };
        let root = r.root();
        write(
            &root,
            MANIFEST,
            &format!(
                "[package]\nname = \"am-e2e\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{}{}{}",
                target("trust", "rule_a"),
                target("trust", "rule_b"),
                target("engine", "flow_a"),
            ),
        );
        write(&root, "crates/am-e2e/src/lib.rs", "");
        for f in ["trust/rule_a", "trust/rule_b", "engine/flow_a"] {
            write(
                &root,
                &format!("crates/am-e2e/tests/{f}.rs"),
                "#[test]\nfn passes() {}\n",
            );
        }
        write(
            &root,
            "crates/am-e2e/tests/trust/support/server.rs",
            "// a rig, not a test file\n",
        );
        write(&root, REGISTER, &format!("{REGISTER_HEAD}{CLOSED}"));
        write(
            &root,
            &format!("{TICKETS}/tickets.toml"),
            "[[epic]]\nid = 4\nslug = \"epic-four\"\ntitle = \"Four\"\nrisk = \"low\"\n",
        );
        let story = |id: u32| {
            format!(
                "[[entry]]\nid = {id}\ntype = \"story\"\ntitle = \"S{id}\"\nafter = []\nhitl = false\nrisk = \"low\"\n\n"
            )
        };
        write(
            &root,
            &format!("{TICKETS}/epic-four/tickets/tickets.toml"),
            &format!("{}{}{}", story(12), story(13), story(14)),
        );
        write(
            &root,
            OWNER_CHECK,
            &format!("# Steps\n\n```bash\n{GOLDEN}\n```\n"),
        );
        let log = r.dir.path().join("log");
        let fail = r.dir.path().join("fail");
        for program in ["just", "cargo"] {
            // Fails when the file `fail` holds a word of its command line.
            executable(
                &r.bin().join(program),
                &format!(
                    "#!/bin/sh\necho \"{program} $*\" >> '{log}'\nfor w in {program} \"$@\"; do\n  if [ -f '{fail}' ] && grep -qxF -- \"$w\" '{fail}'; then exit 1; fi\ndone\nif [ -f '{hook}' ]; then . '{hook}'; fi\nexit 0\n",
                    log = log.display(),
                    fail = fail.display(),
                    hook = r.dir.path().join("hook").display(),
                ),
            );
        }
        r.git(&["init", "-q", "-b", "main"]);
        r.commit();
        r.pushed();
        r
    }

    /// [`Repo::new`] with a good record of HEAD.
    fn ready() -> Repo {
        let r = Repo::new();
        r.record(&r.good());
        r
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    fn bin(&self) -> PathBuf {
        self.dir.path().join("bin")
    }

    fn records(&self) -> PathBuf {
        self.dir
            .path()
            .join("home/Library/Application Support/agentic-manager/golden-local")
    }

    fn git(&self, args: &[&str]) -> String {
        std::fs::create_dir_all(self.root()).unwrap();
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(self.root())
            .env_remove("GIT_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
        stdout(&out).trim().to_string()
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "c"]);
    }

    /// `origin/main` is at HEAD.
    fn pushed(&self) {
        self.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    /// The shared example of a record (am-app's tests hold golden-local to
    /// its fields and their kinds), of HEAD.
    fn good(&self) -> Value {
        let mut record: Value =
            serde_json::from_str(&read("fixtures/golden-local/record.json")).unwrap();
        record["sha"] = json!(self.head());
        record
    }

    /// Writes `text` as the record of HEAD, mode 600.
    fn record_text(&self, text: &str) -> PathBuf {
        let path = self.records().join(format!("{}.json", self.head()));
        std::fs::create_dir_all(self.records()).unwrap();
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        path
    }

    fn record(&self, record: &Value) -> PathBuf {
        self.record_text(&record.to_string())
    }

    fn fail(&self, words: &str) {
        std::fs::write(self.dir.path().join("fail"), words).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_xtask"));
        let path = std::env::var("PATH").unwrap();
        c.arg("release-check")
            .args(args)
            .current_dir(self.root())
            .env("HOME", self.dir.path().join("home"))
            .env("PATH", format!("{}:{path}", self.bin().display()))
            .env_remove("GIT_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_WORK_TREE");
        c
    }

    fn run(&self) -> Output {
        self.command(&[]).output().unwrap()
    }

    fn asked(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

/// Exit 1, with every one of `words` on stderr, and no tag command offered.
#[track_caller]
fn refused(out: &Output, words: &[&str]) {
    let err = stderr(out);
    assert_eq!(out.status.code(), Some(1), "{}\n{err}", stdout(out));
    for w in words {
        assert!(err.contains(w), "`{w}` is not in:\n{err}");
    }
    assert!(!stdout(out).contains("git tag"), "{}", stdout(out));
    assert!(!err.contains("git tag"), "{err}");
}

/// The last line that starts with `next: `.
fn next(out: &Output) -> String {
    format!("{}\n{}", stdout(out), stderr(out))
        .lines()
        .filter_map(|l| l.strip_prefix("next: "))
        .next_back()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn a_good_commit_passes_and_the_tag_commands_come_next() {
    let r = Repo::ready();
    write(&r.root(), ".claude/worktrees/x/file", "untracked");
    let before = r.git(&["status", "--porcelain"]);
    let register = std::fs::read(r.root().join(REGISTER)).unwrap();

    let out = r.run();

    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        stdout(&out),
        stderr(&out)
    );
    let said = stdout(&out);
    let head = r.head();
    assert!(
        said.lines().any(|l| l.matches(head.as_str()).count() == 2),
        "HEAD's and the record's sha on one line: {said}"
    );
    let tag = said
        .find("git tag -a v0.1.0 -m \"Agentic Manager v0.1.0\"")
        .expect("the tag command");
    let push = said.find("git push origin v0.1.0").expect("the push");
    assert!(tag < push, "{said}");
    // The gate and both directories, and nothing else: no golden-local.
    assert_eq!(
        r.asked(),
        vec![
            "just check",
            "cargo nextest run -p am-e2e --test rule_a --test rule_b",
            "cargo nextest run -p am-e2e --test flow_a",
        ]
    );
    assert_eq!(r.git(&["tag", "--list"]), "", "it makes no tag");
    assert_eq!(r.git(&["status", "--porcelain"]), before);
    assert_eq!(std::fs::read(r.root().join(REGISTER)).unwrap(), register);
}

#[test]
fn a_commit_with_no_record_is_refused_and_an_older_records_sha_is_shown() {
    let r = Repo::new();
    let out = r.run();
    refused(&out, &["no golden-local record", &r.head()]);
    assert_eq!(next(&out), GOLDEN);

    r.record(&r.good());
    let old = r.head();
    r.commit();
    r.pushed();
    let out = r.run();
    refused(&out, &["no golden-local record"]);
    let head = r.head();
    assert!(
        stdout(&out)
            .lines()
            .any(|l| l.contains(&head) && l.contains(&old)),
        "both shas side by side: {}",
        stdout(&out)
    );
}

#[test]
fn a_record_that_does_not_prove_head_is_refused_with_its_reason() {
    let other = "0123456789012345678901234567890123456789";
    for (field, value, why) in [
        ("sha", json!(other), "another commit"),
        ("clean", json!(false), "changed tracked files"),
        ("clean", json!("yes"), "`clean`"),
        ("workflow", json!("f2"), "workflow f2 of"),
        (
            "template",
            json!("fixtures/templates/one"),
            "of fixtures/templates/one",
        ),
        ("workflow", json!(1), "`workflow`"),
        ("model", json!("qwen3.5:4b"), "qwen3.5:4b"),
        ("model", json!("qwen3.5:9b, reviewer x"), "reviewer x"),
        ("result", json!("fail"), "did not pass"),
        ("run_id", json!(""), "`run_id`"),
        ("repairs", json!({}), "names no step"),
        ("repairs", json!({"a": 1, "b": 2}), "2 repairs on step b"),
        ("repairs", json!({"a": -1}), "`repairs`"),
        ("repairs", json!({"a": 0.5}), "`repairs`"),
        ("note", json!("words"), "`note`"),
    ] {
        let r = Repo::new();
        let mut record = r.good();
        record[field] = value.clone();
        r.record(&record);
        let out = r.run();
        refused(&out, &[why]);
        assert!(
            stderr(&out).contains("FAILED with 1 finding"),
            "{field} {value}: {}",
            stderr(&out)
        );
        assert_eq!(next(&out), GOLDEN, "{field} {value}");
        if field == "sha" {
            let head = r.head();
            assert!(
                stdout(&out)
                    .lines()
                    .any(|l| l.contains(&head) && l.contains(other)),
                "{}",
                stdout(&out)
            );
        }
    }
}

#[test]
fn a_record_with_a_field_missing_or_no_json_is_refused() {
    for field in [
        "sha", "clean", "template", "workflow", "model", "run_id", "result", "repairs",
    ] {
        let r = Repo::new();
        let mut record = r.good();
        record.as_object_mut().unwrap().remove(field);
        r.record(&record);
        refused(&r.run(), &[&format!("`{field}`")]);
    }
    let r = Repo::new();
    r.record_text("{\"sha\": ");
    refused(&r.run(), &["not JSON"]);
}

#[test]
fn a_record_others_can_read_or_a_link_is_refused() {
    let r = Repo::ready();
    let path = r.records().join(format!("{}.json", r.head()));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    refused(&r.run(), &["mode 644", "600"]);

    let real = r.dir.path().join("elsewhere.json");
    std::fs::rename(&path, &real).unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&real, &path).unwrap();
    refused(&r.run(), &["not a plain file"]);
}

#[test]
fn a_changed_tracked_file_and_a_head_off_origin_main_are_refused() {
    let r = Repo::ready();
    write(&r.root(), "crates/am-e2e/src/lib.rs", "// changed\n");
    let out = r.run();
    refused(&out, &["crates/am-e2e/src/lib.rs"]);

    // Staged counts as changed too.
    r.git(&["add", "-A"]);
    refused(&r.run(), &["crates/am-e2e/src/lib.rs"]);

    r.commit();
    r.record(&r.good());
    let out = r.run();
    refused(&out, &["origin/main", &r.head()]);
    assert_eq!(next(&out), "git switch main && git pull --ff-only");

    r.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    refused(&r.run(), &["origin/main"]);
}

/// A merge or an edit while the checks run is seen at the end.
#[test]
fn a_tree_that_changes_while_the_checks_run_is_refused() {
    let r = Repo::ready();
    std::fs::write(
        r.dir.path().join("hook"),
        "echo '// late' >> crates/am-e2e/src/lib.rs\n",
    )
    .unwrap();
    refused(&r.run(), &["while the checks ran"]);
}

/// Review round 2: a changed file git was told not to look at is no clean
/// tree either.
#[test]
fn a_file_hidden_from_git_status_is_refused() {
    for flag in ["--assume-unchanged", "--skip-worktree"] {
        let r = Repo::ready();
        r.git(&["update-index", flag, "crates/am-e2e/src/lib.rs"]);
        write(&r.root(), "crates/am-e2e/src/lib.rs", "// changed\n");
        refused(&r.run(), &["hidden from git status", "src/lib.rs"]);
    }
}

/// Review round 2: with a file that has no target, the next command is one
/// that fails for it, not the run of the others.
#[test]
fn the_next_command_for_an_unlisted_file_is_the_gate() {
    let r = Repo::new();
    write(
        &r.root(),
        "crates/am-e2e/tests/trust/rule_new.rs",
        "#[test]\nfn passes() {}\n",
    );
    r.commit();
    r.pushed();
    r.record(&r.good());
    let out = r.run();
    refused(&out, &["no [[test]] target"]);
    assert_eq!(next(&out), "just check");
}

/// Review round 1: a later change is named also when an earlier one was.
#[test]
fn a_second_change_while_the_checks_run_is_named_too() {
    let r = Repo::ready();
    write(&r.root(), REGISTER, &format!("{REGISTER_HEAD}{CLOSED}\n"));
    std::fs::write(
        r.dir.path().join("hook"),
        "echo '// late' > crates/am-e2e/src/lib.rs\n",
    )
    .unwrap();
    let out = r.run();
    refused(&out, &[REGISTER, "while the checks ran", "src/lib.rs"]);
    assert!(
        stderr(&out).contains("FAILED with 2 finding(s)"),
        "{}",
        stderr(&out)
    );
}

/// Review round 1: a golden-local run that fails while the checks run
/// replaces the record, and the gate reads it again at the end.
#[test]
fn a_record_that_changes_while_the_checks_run_is_refused() {
    let r = Repo::ready();
    let path = r.records().join(format!("{}.json", r.head()));
    std::fs::write(
        r.dir.path().join("hook"),
        format!("rm -f '{}'\n", path.display()),
    )
    .unwrap();
    let out = r.run();
    refused(&out, &["while the checks ran", "no golden-local record"]);
    assert_eq!(next(&out), GOLDEN);
}

/// Review round 1: nextest's own variables (retries, a profile) cannot
/// loosen the runs.
#[test]
fn nextest_variables_do_not_reach_the_checks() {
    let r = Repo::ready();
    let seen = r.dir.path().join("seen");
    std::fs::write(
        r.dir.path().join("hook"),
        format!("env | grep '^NEXTEST_' >> '{}'\n", seen.display()),
    )
    .unwrap();
    let out = r
        .command(&[])
        .env("NEXTEST_RETRIES", "3")
        .env("NEXTEST_PROFILE", "loose")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), "");
}

/// Review round 1: an untracked file the checks could have read is said,
/// but is no failure (the ticket: untracked files do not fail the gate).
#[test]
fn an_untracked_source_file_is_a_warning() {
    let r = Repo::ready();
    write(&r.root(), "crates/am-e2e/src/forgotten.rs", "");
    write(&r.root(), ".claude/worktrees/x/file", "");
    let out = r.run();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let said = stdout(&out);
    assert!(
        said.contains("warning: not in the commit: crates/am-e2e/src/forgotten.rs"),
        "{said}"
    );
    assert!(!said.contains(".claude"), "{said}");
}

#[test]
fn a_failing_gate_or_directory_is_named() {
    let r = Repo::ready();
    r.fail("check\n");
    let out = r.run();
    refused(&out, &["`just check` failed"]);
    assert_eq!(next(&out), "just check");
    assert_eq!(r.asked().len(), 3, "the other checks still ran");

    let r = Repo::ready();
    r.fail("rule_b\n");
    let out = r.run();
    refused(&out, &["crates/am-e2e/tests/trust/"]);
    assert_eq!(
        next(&out),
        "cargo nextest run -p am-e2e --test rule_a --test rule_b"
    );

    let r = Repo::ready();
    r.fail("flow_a\n");
    refused(&r.run(), &["crates/am-e2e/tests/engine/"]);
}

/// A program that cannot be started is a failure, never a pass.
#[test]
fn a_missing_program_is_a_failure() {
    let r = Repo::ready();
    let only_git = r.dir.path().join("only-git");
    std::fs::create_dir(&only_git).unwrap();
    std::os::unix::fs::symlink("/usr/bin/git", only_git.join("git")).unwrap();
    let out = r.command(&[]).env("PATH", &only_git).output().unwrap();
    refused(&out, &["`just check`", "tests/trust/", "tests/engine/"]);
}

#[test]
fn a_test_file_listed_nowhere_is_named_and_an_empty_directory_refused() {
    let r = Repo::new();
    write(
        &r.root(),
        "crates/am-e2e/tests/engine/added.rs",
        "#[test]\nfn fails() { panic!() }\n",
    );
    r.commit();
    r.pushed();
    r.record(&r.good());
    refused(
        &r.run(),
        &["crates/am-e2e/tests/engine/added.rs", "no [[test]] target"],
    );

    let r = Repo::new();
    r.git(&["rm", "-q", "-r", "crates/am-e2e/tests/engine"]);
    r.commit();
    r.pushed();
    r.record(&r.good());
    refused(&r.run(), &["crates/am-e2e/tests/engine/"]);
}

/// The ticket's own words, with the real cargo: a failing test in a file
/// added to a directory and named nowhere but there fails the gate, before
/// and after it gets a target.
#[test]
fn a_failing_test_in_an_added_file_fails_the_real_run() {
    for listed in [false, true] {
        let r = Repo::new();
        let root = r.root();
        write(
            &root,
            "Cargo.toml",
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/am-e2e\"]\n",
        );
        write(
            &root,
            "crates/am-e2e/tests/trust/added.rs",
            "#[test]\nfn fails() { panic!(\"planted\") }\n",
        );
        if listed {
            let manifest = std::fs::read_to_string(root.join(MANIFEST)).unwrap();
            write(&root, MANIFEST, &(manifest + &target("trust", "added")));
        }
        write(&root, ".gitignore", "Cargo.lock\n");
        r.commit();
        r.pushed();
        r.record(&r.good());
        std::fs::remove_file(r.bin().join("cargo")).unwrap();

        let out = r
            .command(&[])
            // The toolchain needs the real home; the record is not reached.
            .env("HOME", std::env::var_os("HOME").unwrap())
            .env("CARGO_TARGET_DIR", r.dir.path().join("target"))
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();

        let err = stderr(&out);
        refused(&out, &["crates/am-e2e/tests/trust/"]);
        if listed {
            assert!(err.contains("planted"), "{err}");
        } else {
            assert!(err.contains("tests/trust/added.rs"), "{err}");
        }
        assert!(
            !err.contains("the tests of crates/am-e2e/tests/engine/"),
            "{err}"
        );
    }
}

#[test]
fn assumed_and_due_register_rows_are_named() {
    let r = Repo::new();
    write(
        &r.root(),
        REGISTER,
        &format!(
            "{REGISTER_HEAD}{CLOSED}\
             | DR-002 | deferred | 4.12 | A. | B. | 4.13 | no (assumed) | open |\n\
             | DR-003 | deferred | 4.12 | A. | B. | 4.13 | yes | open |\n\
             | DR-004 | deferred | 4.12 | A. | B. | owner | yes | open |\n\
             | DR-005 | deferred | 4.12 | A. | B. | 4.14 | yes | open |\n\
             | DR-006 | deferred | 4.12 | A. | B. | 4.12 | no | open |\n"
        ),
    );
    r.commit();
    r.pushed();
    r.record(&r.good());
    let out = r.run();
    refused(&out, &["DR-002", "DR-003", "DR-004", "with 3 finding(s)"]);
    let err = stderr(&out);
    assert!(!err.contains("DR-005") && !err.contains("DR-006"), "{err}");
    assert_eq!(next(&out), "cargo xtask register --release --gate 4.13");
}

#[test]
fn several_failures_are_all_named() {
    let r = Repo::new();
    write(
        &r.root(),
        REGISTER,
        &format!("{REGISTER_HEAD}| DR-003 | deferred | 4.12 | A. | B. | 4.13 | yes | open |\n"),
    );
    r.commit();
    write(&r.root(), "crates/am-e2e/src/lib.rs", "// changed\n");
    r.fail("check\nrule_a\nflow_a\n");
    let out = r.run();
    refused(
        &out,
        &[
            "origin/main",
            "crates/am-e2e/src/lib.rs",
            "`just check` failed",
            "tests/trust/",
            "tests/engine/",
            "DR-003",
            "no golden-local record",
        ],
    );
    assert_eq!(next(&out), "git switch main && git pull --ff-only");
}

#[test]
fn any_argument_is_refused_and_nothing_runs() {
    for args in [
        &["--skip"][..],
        &["--skip", "golden"],
        &["--root", "."],
        &["--force"],
        &["golden"],
    ] {
        let r = Repo::ready();
        let out = r.command(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("xtask release-check: "),
            "the task refuses it: {}",
            stderr(&out)
        );
        assert!(r.asked().is_empty(), "{args:?}: {:?}", r.asked());
    }
}

// ------------------------------------------------------------------ the real repository

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// `just release-check` is the task and nothing else, and no other recipe or
/// workflow runs it.
#[test]
fn the_recipe_runs_the_task_alone() {
    let just = read("justfile");
    let lines: Vec<&str> = just.lines().collect();
    let at = lines
        .iter()
        .position(|l| *l == "release-check:")
        .expect("a release-check recipe with no parameter");
    let body: Vec<&str> = lines[at + 1..]
        .iter()
        .take_while(|l| l.starts_with(' '))
        .map(|l| l.trim())
        .collect();
    assert_eq!(body, ["cargo xtask release-check"]);
    assert_eq!(
        just.lines()
            .filter(|l| !l.trim_start().starts_with('#') && l.contains("release-check"))
            .count(),
        2
    );
}

/// The gate's source starts git (reads only), `just check` and the tests;
/// it names no key store, network client or golden-local variable.
#[test]
fn the_gate_starts_only_what_it_should() {
    let source = read("xtask/src/release_check.rs");
    for word in [
        "security",
        "keychain",
        "fetch",
        "ls-remote",
        "curl",
        "AGENTIC_",
    ] {
        let code = source
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .any(|l| l.to_lowercase().contains(&word.to_lowercase()));
        assert!(!code, "release_check.rs names {word}");
    }
}

#[test]
fn the_workspace_version_is_0_1_0() {
    let manifest = read("Cargo.toml");
    let package = manifest
        .split("[workspace.package]")
        .nth(1)
        .and_then(|t| t.split("\n[").next())
        .unwrap();
    assert!(package.contains("\nversion = \"0.1.0\"\n"), "{package}");
}

/// Owner, 2026-12-27: the shell's and the UI's versions say the same.
#[test]
fn the_shell_and_the_ui_carry_the_workspace_version() {
    let json = |file: &str| -> Value { serde_json::from_str(&read(file)).unwrap() };
    let lock = json("web/package-lock.json");
    for (what, version) in [
        (
            "shell",
            &json("crates/am-desktop/tauri.conf.json")["version"],
        ),
        ("web/package.json", &json("web/package.json")["version"]),
        ("web/package-lock.json", &lock["version"]),
        ("the lock's own package", &lock["packages"][""]["version"]),
    ] {
        assert_eq!(version, "0.1.0", "{what}");
    }
}

/// The workflow the gate asks for is the one the recipe runs.
#[test]
fn the_recipe_runs_the_workflow_the_gate_asks_for() {
    let record: Value = serde_json::from_str(&read("fixtures/golden-local/record.json")).unwrap();
    let run = format!(
        " golden-local {} {} ",
        record["template"].as_str().unwrap(),
        record["workflow"].as_str().unwrap()
    );
    let justfile = read("justfile");
    assert!(justfile.lines().any(|l| l.contains(&run)), "{run}");
}

/// The owner's six commands, in the ticket's order, each on its own line.
#[test]
fn the_owner_check_gives_the_commands_in_order() {
    let note = read(OWNER_CHECK);
    let commands: Vec<&str> = note
        .lines()
        .filter(|l| {
            ["git ", "just ", "AGENTIC_"]
                .iter()
                .any(|start| l.starts_with(start))
        })
        .collect();
    assert_eq!(
        commands,
        [
            "git switch main",
            "git pull --ff-only",
            "AGENTIC_GOLDEN_MODEL=qwen3.5:9b AGENTIC_GOLDEN_RAW_STREAM=1 just golden-local",
            "just release-check",
            "git tag -a v0.1.0 -m \"Agentic Manager v0.1.0\"",
            "git push origin v0.1.0",
        ]
    );
    for words in ["othing merges to main", "raw stream", "DR-234"] {
        assert!(note.contains(words), "the note says {words}");
    }
}

#[test]
fn the_release_note_and_the_rollback_note_say_what_the_ticket_asks() {
    let note = read("docs/release-notes/v0.1.0.md");
    for words in [
        "₹",
        "can be edited",
        "OpenAI is not tested live",
        "LM Studio is not tested live",
        "app screens are partial",
        "sometimes repeat",
        "DR-234",
    ] {
        assert!(note.contains(words), "the release note says `{words}`");
    }
    let rollback = read("docs/rollback.md");
    for words in ["History", "Restore", "SM-2", "SM-3", "two weeks running"] {
        assert!(rollback.contains(words), "the rollback note says `{words}`");
    }
}
