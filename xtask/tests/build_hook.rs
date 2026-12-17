//! The build hook refuses a commit while `just check` is red (story 1.2,
//! written first). A stub `just` on PATH plays the red or green check. The
//! hooks run from scratch copies whose `gate_lock.py` reads a stubbed free
//! disk space, against scratch repos: no test depends on this disk or on
//! which checkout runs it. Since the owner's 2026-12-13 rule only git's
//! pre-commit runs `just check`; the Claude hook never builds and only
//! refuses, at once, a commit that pre-commit would not gate.
#![forbid(unsafe_code)]

mod common;

use common::{repo_root, stderr, write};
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const CLAUDE_HOOK: &str = ".claude/hooks/check-before-commit.sh";
const GIT_HOOK: &str = ".githooks/pre-commit";

/// A temp bin folder whose `just` exits with `code` and records its args
/// (`calls`) and its working directory (`cwd`).
fn stub_just(code: i32) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "just",
        &format!(
            "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/calls\"\npwd -P > \"$(dirname \"$0\")/cwd\"\nprintf '%s' \"${{CARGO_TARGET_DIR-unset}}\" > \"$(dirname \"$0\")/target_dir\"\necho 'stub just: check result {code}' >&2\nexit {code}\n"
        ),
    );
    let status = Command::new("chmod")
        .arg("+x")
        .arg(dir.path().join("just"))
        .status()
        .unwrap();
    assert!(status.success());
    dir
}

fn path_with(bin: &Path) -> String {
    format!("{}:/usr/bin:/bin", bin.display())
}

fn calls(bin: &Path) -> String {
    std::fs::read_to_string(bin.join("calls")).unwrap_or_default()
}

const HELPER: &str = ".claude/hooks/gate_lock.py";
const PLAN_GATE: &str = ".claude/hooks/plan_gate.py";
const PLENTY: &str = "10**15";
const FIXED_JUST: &str = "/opt/homebrew/bin/just /usr/local/bin/just /usr/bin/just";

fn chmod_x(path: &Path) {
    let status = Command::new("chmod").arg("+x").arg(path).status().unwrap();
    assert!(status.success());
}

/// A copy of both hooks under `root`, with `root/.claude/worktree-target-dir`
/// holding `config` (None: no file). Its lock helper reads `free` (a Python
/// expression) as the free disk space.
fn hook_tree(root: &Path, config: Option<&str>, free: &str) {
    for file in [
        CLAUDE_HOOK,
        ".claude/hooks/check_before_commit.py",
        GIT_HOOK,
        HELPER,
        PLAN_GATE,
    ] {
        let mut text = std::fs::read_to_string(repo_root().join(file)).unwrap();
        if file == HELPER {
            let marker = "if __name__ == \"__main__\":";
            assert!(text.contains(marker), "the helper's entry point");
            text = text.replace(
                marker,
                &format!("def free_bytes(path):\n    return {free}\n\n\n{marker}"),
            );
        }
        if file == GIT_HOOK {
            // The pre-commit runs `just` only from fixed install locations,
            // never from PATH (owner decision 2, 2026-12-17); this copy runs
            // the stub named by AM_TEST_JUST instead.
            assert!(
                text.contains(FIXED_JUST),
                "the pre-commit's fixed just locations"
            );
            text = text.replace(FIXED_JUST, "\"$AM_TEST_JUST\"");
        }
        write(root, file, &text);
    }
    chmod_x(&root.join(CLAUDE_HOOK));
    chmod_x(&root.join(GIT_HOOK));
    if let Some(config) = config {
        write(root, ".claude/worktree-target-dir", config);
    }
}

/// A scratch repo with a linked worktree (git's pre-commit installed), a
/// hook tree and a HOME.
struct Scratch {
    _tmp: tempfile::TempDir,
    root: std::path::PathBuf,
    tree: std::path::PathBuf,
    main: std::path::PathBuf,
    linked: std::path::PathBuf,
    home: std::path::PathBuf,
    /// The main checkout's dir, as the inherited CARGO_TARGET_DIR.
    shared: String,
}

fn scratch() -> Scratch {
    scratch_with(PLENTY)
}

fn scratch_with(free: &str) -> Scratch {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (main, linked) = scratch_repo_with_linked_worktree(&root);
    let tree = root.join("hooks");
    let config = std::fs::read_to_string(repo_root().join(".claude/worktree-target-dir")).unwrap();
    hook_tree(&tree, Some(&config), free);
    let home = root.join("home");
    let shared = root.join("shared/cache").display().to_string();
    Scratch {
        _tmp: tmp,
        root,
        tree,
        main,
        linked,
        home,
        shared,
    }
}

impl Scratch {
    /// The command for the hook at `hook`, run in `tree`, as a person would
    /// run it (no CLAUDECODE).
    fn command(&self, hook: &Path, tree: &Path, bin: &Path) -> Command {
        let mut command = Command::new(hook);
        command
            .env("PATH", path_with(bin))
            .env("AM_TEST_JUST", bin.join("just"))
            .env("CLAUDE_PROJECT_DIR", &self.main)
            .env("CARGO_TARGET_DIR", &self.shared)
            .env("HOME", &self.home)
            .env_remove("CLAUDECODE")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .current_dir(tree);
        command
    }

    fn claude_hook_raw(&self, bin: &Path, payload: &str) -> Output {
        let mut child = self
            .command(&self.tree.join(CLAUDE_HOOK), &self.linked, bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the Claude hook script exists and is executable");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn claude_hook(&self, bin: &Path, cwd: &Path, command: &str) -> Output {
        let payload = serde_json::json!({
            "session_id": "s",
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "cwd": cwd,
            "tool_input": { "command": command, "description": "x" },
        });
        self.claude_hook_raw(bin, &payload.to_string())
    }

    fn git_hook(&self, tree: &Path, bin: &Path) -> Output {
        self.command(&self.tree.join(GIT_HOOK), tree, bin)
            .output()
            .expect("the git pre-commit hook exists and is executable")
    }
}

/// `command` in a linked worktree, through the Claude hook.
fn run_claude_hook(bin: &Path, command: &str) -> Output {
    let s = scratch();
    s.claude_hook(bin, &s.linked, command)
}

fn run_claude_hook_raw(bin: &Path, payload: &str) -> Output {
    scratch().claude_hook_raw(bin, payload)
}

/// Owner, 2026-12-13: the Claude hook never runs `just check`, red or
/// green; git's pre-commit is the gate.
#[test]
fn claude_hook_never_runs_just_check() {
    for code in [0, 1] {
        let bin = stub_just(code);
        let out = run_claude_hook(bin.path(), "git add -A && git commit -m \"story\"");
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(calls(bin.path()).is_empty(), "the Claude hook ran just");
    }
}

#[test]
fn claude_hook_refuses_a_commit_in_a_folder_that_is_no_checkout() {
    let bin = stub_just(0);
    let out = run_claude_hook(bin.path(), "git -C /some/worktree commit -m x");
    assert_eq!(out.status.code(), Some(2), "exit 2 blocks the tool call");
}

#[test]
fn claude_hook_refuses_a_commit_beside_other_commands() {
    let bin = stub_just(0);
    for command in [
        "cargo fmt\ngit commit -m x",
        "git config core.hooksPath /dev/null && git commit -m x",
    ] {
        let out = run_claude_hook(bin.path(), command);
        assert_eq!(out.status.code(), Some(2), "{command}: {}", stderr(&out));
        assert!(stderr(&out).contains("alone"), "{}", stderr(&out));
    }
}

/// A scratch whose repo has no core.hooksPath: git's pre-commit would not
/// run, so every commit is refused, and that shows the hook read it as one.
#[test]
fn claude_hook_refuses_a_commit_when_git_hooks_are_not_installed() {
    let bin = stub_just(0);
    let s = scratch();
    git_in(&s.main, &["config", "--unset", "core.hooksPath"]);
    for command in [
        "git commit -m x",
        "git\tcommit -m x",
        "git commit --no-verify -m x",
    ] {
        let out = s.claude_hook(bin.path(), &s.linked, command);
        assert_eq!(out.status.code(), Some(2), "{command}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("just install-hooks"),
            "{}",
            stderr(&out)
        );
    }
    git_in(&s.main, &["config", "core.hooksPath", "/dev/null"]);
    let out = s.claude_hook(bin.path(), &s.linked, "git commit -m x");
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(calls(bin.path()).is_empty(), "nothing was built");
}

#[test]
fn claude_hook_refuses_skipping_git_hooks_on_code() {
    let bin = stub_just(0);
    let s = scratch();
    write(&s.linked, "src.rs", "x\n");
    for (command, why) in [
        ("git commit --no-verify -m x", "documents-only"),
        ("git commit -n -m x", "documents-only"),
        ("git commit --no-verif -m x", "plain form"),
        ("JUST_DRY_RUN=true git commit -m x", "plain form"),
        ("F=-n; git commit $F -m x", "plain form"),
        (
            "git -c core.hooksPath=/dev/null commit -m x",
            "skip git's hooks",
        ),
        (
            "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.hooksPath GIT_CONFIG_VALUE_0=/dev/null git commit -m x",
            "skip git's hooks",
        ),
    ] {
        let out = s.claude_hook(bin.path(), &s.linked, command);
        assert_eq!(out.status.code(), Some(2), "{command}: {}", stderr(&out));
        assert!(stderr(&out).contains(why), "{command}: {}", stderr(&out));
    }
    std::fs::remove_file(s.linked.join("src.rs")).unwrap();
    write(&s.linked, "docs/a.md", "x\n");
    let out = s.claude_hook(bin.path(), &s.linked, "git commit --no-verify -m x");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(calls(bin.path()).is_empty(), "nothing was built");
}

#[test]
fn claude_hook_blocks_git_c_with_a_quoted_path_with_spaces() {
    let bin = stub_just(1);
    let out = run_claude_hook(bin.path(), "git -C \"/a/[17] b c\" commit -m x");
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
}

#[test]
fn claude_hook_blocks_an_unreadable_payload() {
    let bin = stub_just(0);
    let out = run_claude_hook_raw(bin.path(), "not json {");
    assert_eq!(out.status.code(), Some(2), "unreadable payload blocks");
    assert!(
        stderr(&out).contains("not readable JSON"),
        "{}",
        stderr(&out)
    );
    assert!(calls(bin.path()).is_empty(), "did not run just check");
}

#[test]
fn claude_hook_blocks_a_payload_without_tool_input_text() {
    let bin = stub_just(0);
    let out = run_claude_hook_raw(bin.path(), "{\"tool_name\":\"Bash\",\"tool_input\":{}}");
    assert_eq!(out.status.code(), Some(2), "no tool_input text blocks");
    assert!(
        stderr(&out).contains("no tool_input text"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn claude_hook_judges_the_commit_in_the_payload_cwd() {
    let bin = stub_just(0);
    let s = scratch();
    let out = s.claude_hook(bin.path(), &s.linked, "git commit -m x");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let out = s.claude_hook(bin.path(), &s.main, "git commit -m x");
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(calls(bin.path()).is_empty(), "nothing was built");
}

#[test]
fn claude_hook_refuses_a_commit_in_the_main_checkout() {
    let bin = stub_just(0);
    let s = scratch();
    let quoted = s.main.display().to_string();
    for (cwd, command) in [
        (&s.main, "git commit -m x".to_string()),
        (&s.main, "git commit --no-verify -m x".to_string()),
        (&s.linked, format!("git -C \"{quoted}\" commit -m x")),
        (&s.linked, format!("cd \"{quoted}\" && git commit -m x")),
    ] {
        let out = s.claude_hook(bin.path(), cwd, &command);
        assert_eq!(out.status.code(), Some(2), "{command}: {}", stderr(&out));
        assert!(stderr(&out).contains("worktree"), "{}", stderr(&out));
    }
    assert!(calls(bin.path()).is_empty(), "nothing was built");
}

#[test]
fn both_hooks_refuse_to_build_on_a_low_disk() {
    let bin = stub_just(0);
    let s = scratch_with("32 * 10**9");
    let claude = s.claude_hook(bin.path(), &s.linked, "git commit -m x");
    assert_eq!(claude.status.code(), Some(2), "{}", stderr(&claude));
    let linked = s.git_hook(&s.linked, bin.path());
    let main = s.git_hook(&s.main, bin.path());
    for out in [claude, linked, main] {
        assert!(!out.status.success());
        assert!(stderr(&out).contains("32.0 GB free"), "{}", stderr(&out));
        assert!(stderr(&out).contains("50 GB"), "{}", stderr(&out));
    }
    assert!(calls(bin.path()).is_empty(), "nothing was built");
}

/// Git silently skips a hook that is not executable, and the tests above run
/// copies they make executable themselves.
#[test]
fn the_hooks_are_executable() {
    use std::os::unix::fs::PermissionsExt as _;
    for hook in [CLAUDE_HOOK, GIT_HOOK] {
        let mode = std::fs::metadata(repo_root().join(hook))
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(mode & 0o111, 0, "{hook} is executable");
    }
}

#[test]
fn the_git_hooks_default_target_dir_is_the_justfiles() {
    let justfile = std::fs::read_to_string(repo_root().join("justfile")).unwrap();
    assert!(justfile.contains("env_var(\"HOME\") + \"/Library/Caches/agentic-manager/target\""));
    let hook = std::fs::read_to_string(repo_root().join(GIT_HOOK)).unwrap();
    assert!(hook.contains("lock_dir=\"$HOME/Library/Caches/agentic-manager/target\""));
}

fn git_in(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
}

/// The scratch worktree's own build dir under `home` (owner, 2026-12-15):
/// `<base>/<worktree folder name>`, the base named in
/// `.claude/worktree-target-dir` (`~/cargo-target`); the scratch worktree's
/// folder is `linked`.
fn worktree_dir(home: &Path) -> String {
    home.join("cargo-target/linked").display().to_string()
}

#[test]
fn the_repo_names_the_worktree_base_for_both_hooks() {
    let text = std::fs::read_to_string(repo_root().join(".claude/worktree-target-dir"))
        .expect(".claude/worktree-target-dir exists");
    assert_eq!(text.trim(), "~/cargo-target");
}

/// The Claude hook probes the worktree's own dir's lock (never waits on it)
/// and leaves it free.
#[test]
fn claude_hook_probes_the_worktrees_own_dir_lock() {
    let s = scratch();
    let bin = stub_just(0);
    let lock = format!("{}.lock", worktree_dir(&s.home));
    std::fs::create_dir_all(s.home.join("cargo-target")).unwrap();
    let file = std::fs::File::create(&lock).unwrap();
    file.try_lock().unwrap();
    let out = s.claude_hook(bin.path(), &s.linked, "git commit -m x");
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("another gate is running"),
        "{}",
        stderr(&out)
    );
    file.unlock().unwrap();
    let out = s.claude_hook(bin.path(), &s.linked, "git commit -m x");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    file.try_lock().expect("the probe left the lock free");
    assert!(calls(bin.path()).is_empty(), "nothing was built");
}

fn target_dir_seen(bin: &Path) -> String {
    std::fs::read_to_string(bin.join("target_dir")).unwrap()
}

/// A scratch repo (`main`) with a linked worktree (`linked`), both canonical.
fn scratch_repo_with_linked_worktree(scratch: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let main = scratch.join("main");
    std::fs::create_dir(&main).unwrap();
    git_in(&main, &["init", "-q"]);
    // git's pre-commit installed as `just install-hooks` does it, with the
    // files it runs and reads committed.
    for file in [GIT_HOOK, HELPER, PLAN_GATE, ".claude/worktree-target-dir"] {
        let text = std::fs::read_to_string(repo_root().join(file)).unwrap();
        write(&main, file, &text);
    }
    chmod_x(&main.join(GIT_HOOK));
    git_in(&main, &["add", "-A"]);
    git_in(&main, &["commit", "-q", "-m", "init"]);
    git_in(&main, &["config", "core.hooksPath", ".githooks"]);
    let linked = scratch.join("linked");
    git_in(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            linked.to_str().unwrap(),
        ],
    );
    (main.canonicalize().unwrap(), linked.canonicalize().unwrap())
}

/// The plan gate's own cases (DR-360): git's pre-commit refuses story source
/// without pasted failing output, or changed after the plan was finished.
#[test]
fn the_plan_gate_refuses_what_it_should() {
    let out = Command::new("python3")
        .arg(repo_root().join(".claude/hooks/test_plan_gate.py"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn git_pre_commit_uses_the_worktrees_own_dir_in_a_linked_worktree() {
    let s = scratch();
    let bin = stub_just(0);
    let out = s.git_hook(&s.linked, bin.path());
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(target_dir_seen(bin.path()), worktree_dir(&s.home));
    // A person's commit in the main checkout keeps the inherited dir.
    let out = s.git_hook(&s.main, bin.path());
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(target_dir_seen(bin.path()), s.shared);
}

#[test]
fn git_pre_commit_refuses_an_agent_in_the_main_checkout() {
    let s = scratch();
    let bin = stub_just(0);
    let out = s
        .command(&s.tree.join(GIT_HOOK), &s.main, bin.path())
        .env("CLAUDECODE", "1")
        .output()
        .unwrap();
    assert!(!out.status.success(), "refused");
    assert!(stderr(&out).contains("worktree"), "{}", stderr(&out));
    assert!(calls(bin.path()).is_empty(), "nothing was built");
}

#[test]
fn git_pre_commit_refuses_a_missing_empty_or_shared_worktree_dir() {
    let s = scratch();
    let shared = s.home.join("cargo-target/agentic-manager");
    std::fs::create_dir_all(&shared).unwrap();
    let link = s.root.join("link-to-shared");
    std::os::unix::fs::symlink(&shared, &link).unwrap();
    let shared_abs = shared.display().to_string();
    let link_abs = link.display().to_string();
    let old = s.home.join("cargo-target/agentic-worktrees");
    let old_abs = old.display().to_string();
    let cases: [(&str, Option<&str>, &str); 12] = [
        ("missing", None, "cannot read"),
        ("empty", Some(""), "empty"),
        ("blank", Some("  \n\n"), "empty"),
        ("two-lines", Some("/a/b\n/c/d\n"), "one line"),
        ("relative", Some("cargo-target/x\n"), "absolute"),
        ("dots", Some("/a/../b\n"), ".."),
        ("shared", Some("~/cargo-target/agentic-manager\n"), "shared"),
        ("shared-abs", Some(&shared_abs), "shared"),
        ("symlink", Some(&link_abs), "shared"),
        (
            "just-default",
            Some("~/Library/Caches/agentic-manager/target/"),
            "shared",
        ),
        ("old-shared", Some(&old_abs), "shared"),
        ("root", Some("/"), "root"),
    ];
    for (name, config, why) in cases {
        let root = s.root.join(format!("hook-{name}"));
        hook_tree(&root, config, PLENTY);
        let hook = root.join(GIT_HOOK);
        let bin = stub_just(0);
        let out = s.command(&hook, &s.linked, bin.path()).output().unwrap();
        assert!(!out.status.success(), "{name}: refused");
        assert!(stderr(&out).contains(why), "{name}: {}", stderr(&out));
        assert!(calls(bin.path()).is_empty(), "{name}: the gate did not run");
        // A person in the main checkout keeps the inherited environment,
        // config or not.
        let bin = stub_just(0);
        let out = s.command(&hook, &s.main, bin.path()).output().unwrap();
        assert!(out.status.success(), "{name} in main: {}", stderr(&out));
        assert_eq!(target_dir_seen(bin.path()), s.shared, "{name} in main");
    }
}

#[test]
fn git_pre_commit_uses_a_good_config_copy() {
    let s = scratch();
    // The lock file is made beside the dir, so it must be a writable place.
    let base = s.root.join("else/wt-target").display().to_string();
    let other = format!("{base}/linked");
    let root = s.root.join("hook-good");
    hook_tree(&root, Some(&format!("  {base}  \n")), PLENTY);
    let bin = stub_just(0);
    let out = s
        .command(&root.join(GIT_HOOK), &s.linked, bin.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(target_dir_seen(bin.path()), other);
}

#[test]
fn claude_hook_ignores_other_commands() {
    let bin = stub_just(1);
    let out = run_claude_hook(bin.path(), "git status && cargo check");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(calls(bin.path()).is_empty(), "did not run just check");
}

#[test]
fn claude_settings_register_the_hook_for_bash_and_the_terminal() {
    let text = std::fs::read_to_string(repo_root().join(".claude/settings.json"))
        .expect(".claude/settings.json exists");
    let v: serde_json::Value = serde_json::from_str(&text).expect("valid JSON");
    let entries = v["hooks"]["PreToolUse"]
        .as_array()
        .expect("PreToolUse hooks");
    let found = entries.iter().any(|e| {
        e["matcher"] == "Bash|mcp__terminal__run_in_terminal"
            && e["hooks"].as_array().is_some_and(|hs| {
                hs.iter().any(|h| {
                    h["command"]
                        .as_str()
                        .is_some_and(|c| c.contains("check-before-commit.sh"))
                })
            })
    });
    assert!(
        found,
        "the Bash and terminal PreToolUse hook runs {CLAUDE_HOOK}: {text}"
    );
}

/// An instant hook needs no 1800 s; a hook past the harness timeout is
/// cancelled and the command runs, so the timeout stays well above the
/// hook's own 60 s deadline, after which it refuses.
#[test]
fn claude_settings_give_the_commit_hook_a_short_timeout() {
    let text = std::fs::read_to_string(repo_root().join(".claude/settings.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let timeouts: Vec<u64> = v["hooks"]["PreToolUse"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|e| e["hooks"].as_array().cloned().unwrap_or_default())
        .filter(|h| {
            h["command"]
                .as_str()
                .is_some_and(|c| c.contains("check-before-commit.sh"))
        })
        .filter_map(|h| h["timeout"].as_u64())
        .collect();
    assert_eq!(timeouts, vec![300], "{text}");
    let hook =
        std::fs::read_to_string(repo_root().join(".claude/hooks/check_before_commit.py")).unwrap();
    assert!(
        hook.contains("\nDEADLINE = 60\n"),
        "the hook's own deadline"
    );
    assert!(
        !hook.contains("\"just\", \"check\""),
        "the Claude hook never runs just check"
    );
}

#[test]
fn git_pre_commit_refuses_when_check_is_red() {
    let bin = stub_just(1);
    let s = scratch();
    let out = s.git_hook(&s.linked, bin.path());
    assert!(!out.status.success(), "red check refuses the commit");
    assert!(calls(bin.path()).contains("check"), "ran just check");
}

#[test]
fn git_pre_commit_allows_when_check_is_green() {
    let bin = stub_just(0);
    let s = scratch();
    let out = s.git_hook(&s.linked, bin.path());
    assert!(out.status.success(), "{}", stderr(&out));
}
