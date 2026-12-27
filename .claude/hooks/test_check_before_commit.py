# Run with: python3 -I .claude/hooks/test_check_before_commit.py
# Runs check_before_commit.py as a subprocess with a fake `just` first on
# PATH: the fake records where it ran and with which CARGO_TARGET_DIR, and
# exits with FAKE_JUST_RC. With FAKE_LOCK set it also records whether that
# lock file is held while it runs. The git pre-commit hook is run the same
# way. Only git is used for real (scratch repos and worktrees), never cargo.
# Every hook runs from a scratch copy whose gate_lock.py reads a stubbed free
# disk space, so no test depends on this disk.
#
# Owner, 2026-12-13: the slow `just check` runs only in git's pre-commit. The
# Claude hook never runs `just`; it only refuses, at once, a commit that git's
# pre-commit would not gate (hooks not installed or skipped, --no-verify on
# anything but documents), a commit in the main checkout, and one whose
# worktree build dir is wrong, locked or short of disk. "Checked" below means
# the hook judged the command a commit and ran those checks: with the build
# dir's lock held it is refused at once, with the lock free it is allowed, and
# `just` never runs either way.
import contextlib
import fcntl
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

HOOK = os.path.join(os.path.dirname(os.path.abspath(__file__)), "check_before_commit.py")
CONFIG = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "worktree-target-dir")
PRE_COMMIT = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(HOOK))), ".githooks", "pre-commit")
GATE_LOCK = os.path.join(os.path.dirname(HOOK), "gate_lock.py")
BUSY = "another gate is running in this target dir; retry when it ends"
WRAPPER = os.path.join(os.path.dirname(HOOK), "check-before-commit.sh")
JUSTFILE = os.path.join(os.path.dirname(PRE_COMMIT), "..", "justfile")
SETTINGS = os.path.join(os.path.dirname(os.path.dirname(HOOK)), "settings.json")
PLENTY = "10**15"
# Owner, 2026-12-15: the base; a linked worktree builds into <base>/<its folder name>.
BASE = "~/cargo-target"
# What a scratch repo commits so that git's pre-commit is installed.
PLAN_GATE = os.path.join(os.path.dirname(HOOK), "plan_gate.py")
HOOK_FILES = ((".githooks/pre-commit", PRE_COMMIT), (".claude/hooks/gate_lock.py", GATE_LOCK),
              (".claude/hooks/plan_gate.py", PLAN_GATE), (".claude/worktree-target-dir", CONFIG))

FAKE_JUST = """#!/bin/sh
printf '%s|%s\\n' "$PWD" "${CARGO_TARGET_DIR:-}" >> "$FAKE_JUST_LOG"
if [ -n "${FAKE_LOCK:-}" ]; then
    "$FAKE_PYTHON" -I -c 'import fcntl,sys
f = open(sys.argv[1])
try:
    fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
    print("free")
except BlockingIOError:
    print("held")' "$FAKE_LOCK" > "$FAKE_JUST_LOG.lock"
fi
if [ -n "${FAKE_ENV:-}" ]; then
    env > "$FAKE_ENV"
fi
if [ -n "${FAKE_LINGER:-}" ]; then
    sleep 20 >/dev/null 2>&1 &
    echo $! > "$FAKE_LINGER"
fi
exit "${FAKE_JUST_RC:-0}"
"""


def git(*args, cwd):
    # The scratch repos install git's pre-commit; the tests' own commits skip it.
    subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.hooksPath=/dev/null", *args],
                   cwd=cwd,
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def scratch_repo(root, hooks_path=".githooks", name="wt"):
    """A repo at root/main with the hook files committed, core.hooksPath set
    to `hooks_path` (None: unset) and a linked worktree at root/<name>."""
    main = os.path.join(root, "main")
    wt = os.path.join(root, name)
    os.makedirs(main)
    git("init", "-q", cwd=main)
    for rel, src in HOOK_FILES:
        dst = os.path.join(main, rel)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        shutil.copy(src, dst)
    os.chmod(os.path.join(main, ".githooks", "pre-commit"), 0o755)
    git("add", "-A", cwd=main)
    git("commit", "-q", "-m", "x", cwd=main)
    if hooks_path is not None:
        git("config", "core.hooksPath", hooks_path, cwd=main)
    git("worktree", "add", "-q", "-b", "b", wt, cwd=main)
    return main, wt


class Hook(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        t = os.path.realpath(cls.tmp.name)
        cls.main, cls.wt = scratch_repo(t)
        cls.bin = os.path.join(t, "bin")
        cls.log = os.path.join(t, "just.log")
        cls.home = os.path.join(t, "home")
        cls.t = t
        # The main checkout's shared dir, as the inherited CARGO_TARGET_DIR.
        cls.shared = os.path.join(t, "shared-target", "agentic-manager")
        os.makedirs(cls.home)
        os.makedirs(cls.bin)
        just = os.path.join(cls.bin, "just")
        with open(just, "w") as f:
            f.write(FAKE_JUST)
        os.chmod(just, 0o755)
        with open(CONFIG) as f:
            cls.repo_config = f.read()
        cls.repos = 0

    @classmethod
    def tearDownClass(cls):
        # A background git process (maintenance, gc) may still be writing into the temporary
        # repository while it is deleted ("Directory not empty"): retry a few times (DR-475).
        for attempt in range(5):
            try:
                cls.tmp.cleanup()
                break
            except OSError:
                if attempt == 4:
                    raise
                time.sleep(0.5)

    def setUp(self):
        for path in (self.log, self.log + ".lock"):
            if os.path.exists(path):
                os.remove(path)

    def hook_env(self, rc=0, extra=None):
        env = {k: v for k, v in os.environ.items() if k != "CARGO_TARGET_DIR" and not k.startswith("GIT_")}
        env["CARGO_TARGET_DIR"] = self.shared
        env.pop("CLAUDECODE", None)
        env["HOME"] = self.home
        env["CLAUDE_PROJECT_DIR"] = self.main
        env["PATH"] = self.bin + os.pathsep + env.get("PATH", "/usr/bin:/bin")
        env["FAKE_JUST_LOG"] = self.log
        env["FAKE_JUST_RC"] = str(rc)
        env["FAKE_PYTHON"] = sys.executable
        env.update(extra or {})
        return env

    def run_hook(self, tool_input, rc=1, cwd=None, hook=None, full=False, extra=None, tool="Bash"):
        """The Claude hook on `tool_input`; the fake `just` would fail (rc 1)
        if the hook ran it."""
        hook = hook or self.tree("default", self.repo_config)
        env = self.hook_env(rc, extra)
        if isinstance(tool_input, str):
            tool_input = {"command": tool_input}
        p = {"tool_name": tool, "cwd": cwd or self.wt, "tool_input": tool_input}
        r = subprocess.run([sys.executable, "-I", hook], input=json.dumps(p), env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
        self.assertEqual(self.gate_runs(), [], "the Claude hook ran `just`: %r" % (tool_input,))
        return (r.returncode, r.stderr) if full else r.returncode

    def tree(self, name, config, free=PLENTY, helper=True, python=None):
        """A scratch copy of both hooks: .claude/hooks/, .githooks/ and a
        .claude/worktree-target-dir holding `config` (None: no file). Its
        gate_lock.py reads `free` as the free disk space (an expression, or a
        statement starting with `raise`). Returns the Claude hook's path."""
        root = os.path.join(self.t, "tree-" + name)
        hooks = os.path.join(root, ".claude", "hooks")
        os.makedirs(hooks, exist_ok=True)
        os.makedirs(os.path.join(root, ".githooks"), exist_ok=True)
        hook = os.path.join(hooks, "check_before_commit.py")
        shutil.copy(HOOK, hook)
        shutil.copy(WRAPPER, os.path.join(hooks, "check-before-commit.sh"))
        os.chmod(os.path.join(hooks, "check-before-commit.sh"), 0o755)
        # The pre-commit runs `just` and python3 only from fixed locations,
        # never from PATH (owner decision 2, 2026-12-17); this copy runs the
        # fake just (and, when given, another python3).
        with open(PRE_COMMIT) as f:
            text = f.read()
        fixed = "/opt/homebrew/bin/just /usr/local/bin/just /usr/bin/just"
        self.assertIn(fixed, text)
        text = text.replace(fixed, '"%s"' % os.path.join(self.bin, "just"))
        # The real pre-commit runs `just` under `env -i` with an allow-list
        # (review of 2834cc9; test_ref_gate runs that); this copy lets the
        # fake just see its FAKE_* settings.
        scrub = "/usr/bin/env -i HOME="
        self.assertIn(scrub, text)
        text = text.replace(scrub, "/usr/bin/env HOME=")
        if python is not None:
            self.assertIn("\npy=/usr/bin/python3\n", text)
            text = text.replace("\npy=/usr/bin/python3\n", "\npy=%s\n" % python)
        with open(os.path.join(root, ".githooks", "pre-commit"), "w") as f:
            f.write(text)
        shutil.copy(PLAN_GATE, os.path.join(hooks, "plan_gate.py"))
        lock = os.path.join(hooks, "gate_lock.py")
        if os.path.exists(lock):
            os.remove(lock)
        if helper:
            with open(GATE_LOCK) as f:
                text = f.read()
            body = free if free.startswith("raise ") else "return " + free
            marker = 'if __name__ == "__main__":'
            stub = "def free_bytes(path):\n    %s\n\n\n" % body
            with open(lock, "w") as f:
                f.write(text.replace(marker, stub + marker))
        conf = os.path.join(root, ".claude", "worktree-target-dir")
        if os.path.exists(conf):
            os.remove(conf)
        if config is not None:
            with open(conf, "w") as f:
                f.write(config)
        return hook

    def hook_with_config(self, name, config):
        return self.tree("hooks-" + name, config)

    def new_repo(self, hooks_path=".githooks", name="wt"):
        Hook.repos += 1
        root = os.path.join(self.t, "repo-%d" % Hook.repos)
        os.makedirs(root)
        return scratch_repo(root, hooks_path, name)

    def worktree_dir(self, name="wt"):
        return os.path.join(self.home, "cargo-target", name)

    def gate_runs(self):
        if not os.path.exists(self.log):
            return []
        with open(self.log) as f:
            return [tuple(line.rstrip("\n").split("|", 1)) for line in f if line.strip()]

    def assert_not_gated(self, tool_input, cwd=None):
        """Allowed with no check at all: not even a held lock refuses it."""
        self.setUp()
        with self.lock_held():
            rc, err = self.run_hook(tool_input, cwd=cwd, full=True)
        self.assertEqual(rc, 0, "%r: %s" % (tool_input, err))

    def assert_refused(self, tool_input, why="worktree", cwd=None, extra=None, hook=None):
        """Blocked without any build."""
        self.setUp()
        rc, err = self.run_hook(tool_input, cwd=cwd, full=True, extra=extra, hook=hook)
        self.assertEqual(rc, 2, "%r: %s" % (tool_input, err))
        self.assertIn(why, err, tool_input)

    def assert_gated(self, tool_input, where=None, cwd=None):
        """Judged a commit and checked: a held build-dir lock refuses it at
        once, a free one lets it through to git's pre-commit; `just` never
        runs here."""
        self.setUp()
        with self.lock_held():
            rc, err = self.run_hook(tool_input, cwd=cwd, full=True)
        self.assertEqual(rc, 2, "not checked: %r: %s" % (tool_input, err))
        self.assertIn(BUSY, err, tool_input)
        rc, err = self.run_hook(tool_input, cwd=cwd, full=True)
        self.assertEqual(rc, 0, "%r: %s" % (tool_input, err))

    # The owner's 2026-12-13 rule: the Claude hook is instant and never builds.
    def test_the_claude_hook_never_runs_just_check(self):
        for rc in (0, 1):
            self.setUp()
            self.assertEqual(self.run_hook("git -C %s commit -m x" % self.wt, rc=rc), 0)
            self.assertEqual(self.gate_runs(), [])

    def test_the_claude_hook_takes_seconds(self):
        start = time.monotonic()
        self.run_hook("git -C %s commit -m x" % self.wt)
        self.assertLess(time.monotonic() - start, 10)

    def test_the_settings_timeout_is_short_and_above_the_hooks_own_deadline(self):
        with open(SETTINGS) as f:
            settings = json.load(f)
        timeouts = [h["timeout"] for e in settings["hooks"]["PreToolUse"] for h in e["hooks"]
                    if "check-before-commit.sh" in h["command"]]
        self.assertEqual(len(timeouts), 1)
        with open(HOOK) as f:
            text = f.read()
        deadline = [line for line in text.splitlines() if line.startswith("DEADLINE = ")]
        self.assertEqual(len(deadline), 1)
        self.assertLessEqual(timeouts[0], 300)
        self.assertGreaterEqual(timeouts[0], 4 * int(deadline[0].split("=")[1]))

    # The false positives of 2026-12-03 and their kin: the words alone.
    def test_merge_then_worktree_remove_is_not_a_commit(self):
        self.assert_not_gated(
            "gh pr merge 88 --squash --subject 'Story 3.12: the commit hook' && git worktree remove ../wt")
        self.assert_not_gated("gh pr merge 88 --squash --body \"git commit hook\" && git worktree prune")

    def test_gh_run_list_commit_flag_is_not_a_commit(self):
        self.assert_not_gated("gh run list --commit 2fe77d5 --repo o/r")
        self.assert_not_gated("gh run list --commit \"$(git rev-parse HEAD)\" --limit 5")

    def test_match_head_commit_flag_is_not_a_commit(self):
        self.assert_not_gated("gh pr merge 88 --squash --match-head-commit 2fe77d5")
        self.assert_not_gated("git push && gh pr merge 88 --squash --match-head-commit $(git rev-parse HEAD)")

    def test_other_git_subcommands_naming_commit_are_not_a_commit(self):
        self.assert_not_gated("git log --oneline | grep commit")
        self.assert_not_gated("git show --stat HEAD && echo commit")
        self.assert_not_gated("git commit-tree HEAD^{tree} -m x")
        self.assert_not_gated("git log --grep=commit")
        self.assert_not_gated("echo 'git commit -m x'")
        self.assert_not_gated("grep -rn \"git commit\" .claude/hooks")

    def test_words_in_the_description_are_not_a_command(self):
        self.assert_not_gated({"command": "git status --short", "description": "Check before git commit"})

    # Real commits.
    def test_plain_commit(self):
        self.assert_gated("git commit -m 'Story 3.12: sweep'")

    def test_commit_by_absolute_path_and_with_env_prefix(self):
        self.assert_gated("/usr/bin/git commit -am x")
        self.assert_gated("GIT_AUTHOR_NAME=x git commit -m x")
        self.assert_refused("GIT_AUTHOR_NAME=x FOO=1 git commit -m x", "plain form")
        self.assert_gated("env GIT_EDITOR=true git commit")

    def test_commit_with_git_options_before_the_subcommand(self):
        self.assert_gated("git -c user.name=x commit -m y")
        self.assert_gated("git --no-pager -c core.editor=true commit -m y")

    def test_a_redirected_commit_cannot_be_placed(self):
        for command in ("git --git-dir=.git --work-tree=. commit -m y",
                        "git --git-dir %s/.git commit -m y" % self.main,
                        "git -C %s --work-tree=%s commit -m y" % (self.wt, self.main),
                        "GIT_DIR=%s/.git git commit -m y" % self.main,
                        "env GIT_WORK_TREE=%s git -C %s commit -m y" % (self.main, self.wt),
                        "export GIT_DIR=%s/.git && git commit -m y" % self.main,
                        "cd %s && git commit -m y" % self.main,
                        "pushd %s; git commit --no-verify -m y" % self.main,
                        "bash -c 'cd %s && git commit -m y'" % self.main,
                        "cd .. && git -C main commit -m y",
                        "git -C \"$MAIN\" commit -m y"):
            self.assert_refused(command, "cannot tell")

    def test_commit_with_dash_c_dir_gates_that_tree(self):
        self.assert_gated("git -C %s commit -m x" % self.wt)

    def test_commit_alone_or_with_harmless_neighbours(self):
        self.assert_gated("true || git commit -m x")
        self.assert_gated("git commit -F - <<'EOF'\nStory 3.12\nEOF")
        self.assert_gated("git add -A && git commit -m x")
        self.assert_gated("git -C %s add docs && git -C %s commit -m x && git -C %s log -1" % ((self.wt,) * 3))
        self.assert_gated("git commit -m x 2>&1")
        self.assert_gated("git commit -m x > /dev/null")

    # The pre-commit gate runs after the command starts, so whatever runs
    # beside the commit could change what it gates (owner, 2026-12-13: the
    # commit runs alone, AGENTS.md).
    def test_a_commit_beside_other_commands_is_refused(self):
        for command in ("cargo fmt && git add -A && git commit -m x",
                        "cargo fmt; git commit -m x || echo failed",
                        "cargo fmt\ngit commit -m x",
                        "git commit -m x | tee out.log",
                        "cd %s && git -C %s commit -m y" % (self.main, self.wt),
                        "git config core.hooksPath /dev/null && git commit -m x",
                        "rm .githooks/pre-commit; git commit -m x",
                        "chmod -x .githooks/pre-commit && git commit -m x",
                        "echo 'exit 0' > .githooks/pre-commit && git commit -m x",
                        "git commit -m x > crates/a.rs",
                        "git commit -m x >> notes.txt",
                        "git commit -m \"$(cat <<'EOF' > crates/a.rs\nx\nEOF\n)\"",
                        "git stash && git commit -m x",
                        "git checkout other -- src.rs && git commit -m x"):
            self.assert_refused(command, "alone")
        # DR-360: a script the hook cannot find or read cannot be checked.
        self.assert_refused("bash script.sh && git commit -m x", "cannot tell")
        self.assert_refused("xargs git commit -m x < /dev/null", "plain form")

    def test_commit_in_a_subshell(self):
        self.assert_refused("(cd crates && git commit -m x)", "cannot tell")
        # Review round 2: a commit runs only at the top level, in plain form.
        for command in ("echo $(git commit -m x)", "echo `git commit -m x`", "{ git commit -m x; }"):
            self.assert_refused(command, "plain form")

    def test_commit_through_a_shell_or_eval(self):
        # Review round 2: a commit runs only at the top level, in plain form.
        for command in ("bash -c \"git add . && git commit -m x\"", "sh -lc 'git commit -m x'",
                        "zsh -c 'git -c a=b commit'", "eval \"git commit -m x\"", "eval git commit -m x"):
            self.assert_refused(command, "plain form")
        self.assert_refused("zsh -c 'cd x; git -c a=b commit'", "cannot tell")
        self.assert_refused("env -S 'git commit -n -m x'", "cannot tell")

    def test_a_multi_line_message_is_one_commit(self):
        self.assert_gated("git commit -m \"first line\n\nCo-Authored-By: x\"")
        self.assert_gated("git commit -m \"$(cat <<'EOF'\nStory 3.12: sweep\n\nCo-Authored-By: x\nEOF\n)\"")

    def test_a_here_document_is_data_unless_a_shell_reads_it(self):
        self.assert_not_gated("gh pr create --title t --body \"$(cat <<'EOF'\nRun the git commit hook tests\nEOF\n)\"")
        # DR-347: code an interpreter reads that names git and commit may
        # commit (DR-360's script route), so it is refused; other code is not.
        self.assert_refused("python3 - <<'EOF'\nprint('it\\'s git commit text')\nEOF\ngit diff --stat", "cannot tell")
        self.assert_not_gated("python3 - <<'EOF'\nprint('it\\'s a note')\nEOF\ngit diff --stat")
        self.assert_not_gated("cat <<EOF > notes.txt\ngit commit -m x\nEOF")
        self.assert_refused("bash <<'EOF'\ngit commit -m x\nEOF", "plain form")
        self.assert_gated("cat <<EOF\nnotes\nEOF\ngit commit -m x")
        # A here-document that never ends cannot be read: the words decide.
        self.assert_refused("cat <<EOF\ngit commit -m x", "cannot tell")

    def test_a_substitution_inside_double_quotes_still_runs(self):
        self.assert_refused("echo \"$(git commit -m x)\"", "plain form")
        self.assert_refused("echo \"`git commit -m x`\"", "plain form")
        self.assert_not_gated("echo \"$(git rev-parse HEAD)\"")

    def test_shell_options_before_dash_c(self):
        self.assert_refused("bash -o pipefail -c 'git commit -m x'", "plain form")
        self.assert_refused("bash --norc -e -c 'git commit -m x'", "plain form")
        self.assert_not_gated("bash -c 'gh run list --commit abc'")

    def test_unparseable_command_holding_the_words_is_refused(self):
        self.assert_refused("git commit -m \"unterminated", "cannot tell")

    def test_no_command_field_falls_back_to_the_words(self):
        self.assert_refused({"input": "git commit -m x"}, "cannot tell")
        self.assert_not_gated({"input": "ls -la"})

    # (1) Every spelling that skips git's hooks, or changes which hooks run.
    def test_config_or_environment_that_can_skip_the_hooks_is_refused(self):
        wt = self.wt
        for command in ("git -C %s -c core.hooksPath=/dev/null commit -m x" % wt,
                        "git -C %s -c core.hookspath=/dev/null commit -m x" % wt,
                        "git -C %s -c CORE.HOOKSPATH=x commit -m x" % wt,
                        "git -C %s -c core.hooksPath commit -m x" % wt,
                        "git -C %s --config-env=core.hooksPath=H commit -m x" % wt,
                        "git -C %s --config-env core.hooksPath=H commit -m x" % wt,
                        "git -C %s -c include.path=/tmp/x commit -m x" % wt,
                        "git -C %s -c includeIf.onbranch:b.path=/tmp/x commit -m x" % wt,
                        "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.hooksPath GIT_CONFIG_VALUE_0=/dev/null "
                        "git -C %s commit -m x" % wt,
                        "GIT_CONFIG_PARAMETERS=\"'core.hookspath'='/dev/null'\" git -C %s commit -m x" % wt,
                        "env GIT_CONFIG_GLOBAL=/tmp/g git -C %s commit -m x" % wt,
                        "GIT_CONFIG_SYSTEM=/tmp/s git -C %s commit -m x" % wt,
                        "GIT_CONFIG=/tmp/c git -C %s commit -m x" % wt,
                        "export GIT_CONFIG_COUNT=1 && git -C %s commit -m x" % wt,
                        "GIT_INDEX_FILE=/tmp/i git -C %s commit -n -m x" % wt,
                        "GIT_OBJECT_DIRECTORY=/tmp/o git -C %s commit -m x" % wt,
                        "GIT_EXEC_PATH=/tmp/e git -C %s commit -m x" % wt,
                        "HOME=/tmp git -C %s commit -m x" % wt,
                        "XDG_CONFIG_HOME=/tmp git -C %s commit -m x" % wt):
            self.assert_refused(command, "skip git's hooks")

    # (2) git's pre-commit must be installed: core.hooksPath resolves to the
    # repository's .githooks and its pre-commit is executable and unchanged.
    def assert_hooks_refused(self, main, wt, command=None, why="install-hooks"):
        self.assert_refused(command or "git -C %s commit -m x" % wt, why, cwd=wt)

    def test_hooks_not_installed_refuse_every_commit(self):
        main, wt = self.new_repo(hooks_path=None)
        self.assert_hooks_refused(main, wt)
        self.assert_hooks_refused(main, wt, "git -C %s commit --no-verify -m x" % wt)

    def test_hooks_path_elsewhere_refuses(self):
        for value in ("/dev/null", ".git/hooks", "hooks", "~/.githooks", "%(prefix)/githooks", ".githooks/x"):
            main, wt = self.new_repo(hooks_path=value)
            self.assert_hooks_refused(main, wt)

    def test_hooks_path_relative_or_absolute_to_the_repos_githooks_is_installed(self):
        for value in (".githooks", "./.githooks", ".githooks/"):
            main, wt = self.new_repo(hooks_path=value)
            self.assert_gated("git -C %s commit -m x" % wt, cwd=wt)
        main, wt = self.new_repo(hooks_path="placeholder")
        git("config", "core.hooksPath", os.path.join(main, ".githooks"), cwd=main)
        self.assert_gated("git -C %s commit -m x" % wt, cwd=wt)
        git("config", "core.hooksPath", os.path.join(wt, ".githooks"), cwd=main)
        self.assert_gated("git -C %s commit -m x" % wt, cwd=wt)

    def test_another_repos_githooks_refuses(self):
        other_main, other_wt = self.new_repo()
        main, wt = self.new_repo(hooks_path="placeholder")
        git("config", "core.hooksPath", os.path.join(other_main, ".githooks"), cwd=main)
        self.assert_hooks_refused(main, wt)

    def test_a_worktree_only_hooks_path_counts(self):
        main, wt = self.new_repo()
        git("config", "extensions.worktreeConfig", "true", cwd=main)
        git("config", "--worktree", "core.hooksPath", "/dev/null", cwd=wt)
        self.assert_hooks_refused(main, wt)

    def test_a_missing_or_not_executable_pre_commit_refuses(self):
        main, wt = self.new_repo()
        os.chmod(os.path.join(wt, ".githooks", "pre-commit"), 0o644)
        self.assert_hooks_refused(main, wt, why="executable")
        main, wt = self.new_repo()
        os.remove(os.path.join(wt, ".githooks", "pre-commit"))
        self.assert_hooks_refused(main, wt, why="pre-commit")

    def test_a_changed_or_stale_pre_commit_or_its_helper_refuses(self):
        # Relative core.hooksPath: the worktree's own copy runs, so it must be
        # the main checkout's committed one.
        for rel in (".githooks/pre-commit", ".claude/hooks/gate_lock.py", ".claude/hooks/plan_gate.py",
                    ".claude/worktree-target-dir"):
            main, wt = self.new_repo()
            with open(os.path.join(wt, rel), "a") as f:
                f.write("\nexit 0\n")
            self.assert_hooks_refused(main, wt, why="differs")
        # A worktree whose branch carries an older pre-commit (stale).
        main, wt = self.new_repo()
        with open(os.path.join(main, ".githooks", "pre-commit"), "a") as f:
            f.write("# newer\n")
        git("commit", "-q", "-am", "newer hook", cwd=main)
        self.assert_hooks_refused(main, wt, why="differs")
        # An edit in the main checkout itself, not committed.
        main, wt = self.new_repo(hooks_path="placeholder")
        git("config", "core.hooksPath", os.path.join(main, ".githooks"), cwd=main)
        with open(os.path.join(main, ".claude", "hooks", "gate_lock.py"), "a") as f:
            f.write("\n")
        self.assert_hooks_refused(main, wt, why="differs")

    def test_an_absolute_hooks_path_runs_the_main_copy_whatever_the_worktree_holds(self):
        main, wt = self.new_repo(hooks_path="placeholder")
        git("config", "core.hooksPath", os.path.join(main, ".githooks"), cwd=main)
        with open(os.path.join(wt, ".githooks", "pre-commit"), "a") as f:
            f.write("# a change under review\n")
        self.assert_gated("git -C %s commit -m x" % wt, cwd=wt)

    # The worktree build dir (owner, 2026-12-15): <base>/<worktree folder
    # name>, the base named in .claude/worktree-target-dir; never the shared
    # dir, the base itself or the old shared worktree dir: checked here at once.
    def test_the_repo_names_the_base(self):
        with open(CONFIG) as f:
            self.assertEqual(f.read().strip(), BASE)

    # Owner, 2026-12-13: an agent never runs the gate in the main checkout.
    def test_an_agent_commit_in_the_main_checkout_is_refused(self):
        for command in ("git commit -m x", "git commit --no-verify -m x",
                        "git -C %s commit -n -m x" % self.main):
            self.assert_refused(command, cwd=self.main)
        self.assert_refused("git -C %s commit -m x" % self.main)

    def test_one_main_commit_refuses_the_whole_command(self):
        self.assert_refused("git -C %s commit -m a && git -C %s commit -m b" % (self.wt, self.main))

    def test_a_folder_that_is_no_checkout_is_refused(self):
        self.assert_refused("git commit -m x", cwd=self.t)

    def test_the_overnight_compound_command_is_refused(self):
        # A here-document write and a documents-only commit in one command:
        # DR-347 reads it (a hyphenated end word), and the write beside the
        # commit refuses it.
        command = ("cat > notes.md <<'END-OF-FILE'\nit's a note\nEND-OF-FILE\n"
                   "git -C %s commit --no-verify -m x" % self.wt)
        for cwd in (self.main, self.wt):
            self.assert_refused(command, "alone", cwd=cwd)

    def assert_worktree_refused(self, name, config, why):
        hook = self.hook_with_config(name, config)
        self.assert_refused("git -C %s commit -m x" % self.wt, why, hook=hook)

    def test_a_worktree_dir_equal_to_the_shared_dir_is_refused(self):
        self.assert_worktree_refused("inherited", self.shared + "\n", "shared")
        self.assert_worktree_refused("inherited-slash", self.shared + "/", "shared")
        self.assert_worktree_refused("default", "~/cargo-target/agentic-manager\n", "shared")
        self.assert_worktree_refused("default-abs", os.path.join(self.home, "cargo-target", "agentic-manager"),
                                     "shared")
        self.assert_worktree_refused("just-default", "~/Library/Caches/agentic-manager/target", "shared")
        link = os.path.join(self.t, "link-to-shared")
        if not os.path.lexists(link):
            os.symlink(self.shared, link)
        self.assert_worktree_refused("symlink", link, "shared")
        # A base inside a shared dir, or the old shared worktree dir.
        self.assert_worktree_refused("inside-shared", self.shared + "/sub", "shared")
        self.assert_worktree_refused("inside-default", "~/cargo-target/agentic-manager/x", "shared")
        self.assert_worktree_refused("old-shared", "~/cargo-target/agentic-worktrees", "shared")
        self.assert_worktree_refused("case-shared", "~/CARGO-TARGET/AGENTIC-MANAGER", "shared")
        self.assert_worktree_refused("case-old", "~/Cargo-Target/Agentic-Worktrees/x", "shared")
        self.assert_worktree_refused("case-inherited", self.shared.upper() + "/x", "shared")
        self.assert_worktree_refused("inside-old", "~/cargo-target/agentic-worktrees/x", "shared")

    def test_a_base_inside_the_repository_is_refused(self):
        self.assert_worktree_refused("in-main", self.main + "/.build", "inside the repository")
        self.assert_worktree_refused("is-main", self.main, "inside the repository")
        self.assert_worktree_refused("in-wt", self.wt + "/.build", "inside the repository")
        self.assert_worktree_refused("root", "/", "root")

    def test_a_base_inside_another_worktree_is_refused(self):
        main, wt = self.new_repo()
        other = os.path.join(os.path.dirname(wt), "other")
        git("worktree", "add", "-q", "-b", "other", other, cwd=main)
        config = other + "/.build"
        hook = self.hook_with_config("in-other", config)
        self.assert_refused("git -C %s commit -m x" % wt, "inside a worktree of the repository", cwd=wt, hook=hook)
        self.setUp()
        pre = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(hook))), ".githooks", "pre-commit")
        r = subprocess.run(["/bin/sh", pre], cwd=wt, env=self.hook_env(), stdout=subprocess.PIPE,
                           stderr=subprocess.PIPE, universal_newlines=True)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("inside a worktree of the repository", r.stderr)
        self.assertEqual(self.gate_runs(), [])

    def pre_commit_with(self, name, config, cwd):
        hook = self.tree("pre-" + name, config)
        pre = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(hook))), ".githooks", "pre-commit")
        r = subprocess.run(["/bin/sh", pre], cwd=cwd, env=self.hook_env(), stdout=subprocess.PIPE,
                           stderr=subprocess.PIPE, universal_newlines=True)
        return r.returncode, r.stderr

    def test_pre_commit_refuses_a_bad_base(self):
        cases = (("missing", None, "cannot read"), ("empty", "", "empty"), ("two-lines", "/a\n/b\n", "one line"),
                 ("relative", "cargo-target", "absolute"), ("dots", "/a/../b", ".."), ("root", "/", "root"),
                 ("shared", "~/cargo-target/agentic-manager", "shared"),
                 ("inside-shared", "~/cargo-target/agentic-manager/x", "shared"),
                 ("old-shared", "~/cargo-target/agentic-worktrees", "shared"),
                 ("in-main", self.main + "/.build", "inside the repository"),
                 ("in-wt", self.wt + "/.build", "inside the repository"),
                 # The three hooks agree: the inherited CARGO_TARGET_DIR is shared too.
                 ("inside-inherited", self.shared + "/x", "shared"),
                 # APFS ignores case.
                 ("case-shared", "~/CARGO-TARGET/AGENTIC-MANAGER", "shared"),
                 ("case-old", "~/Cargo-Target/Agentic-Worktrees/x", "shared"))
        for name, config, why in cases:
            self.setUp()
            rc, err = self.pre_commit_with(name, config, self.wt)
            self.assertEqual(rc, 1, "%s: %s" % (name, err))
            self.assertIn(why, err, name)
            self.assertEqual(self.gate_runs(), [], name)
            # A person in the main checkout keeps the inherited dir.
            self.setUp()
            rc, err = self.pre_commit_with(name, config, self.main)
            self.assertEqual(rc, 0, "%s in main: %s" % (name, err))
            self.assertEqual(self.gate_runs(), [(self.main, self.shared)], name)

    # Each worktree its own dir and its own lock.
    def test_each_worktree_has_its_own_dir_and_lock(self):
        main, alpha = self.new_repo(name="alpha")
        beta = os.path.join(os.path.dirname(alpha), "beta")
        git("worktree", "add", "-q", "-b", "beta", beta, cwd=main)
        lock = os.path.realpath(self.worktree_dir("alpha")) + ".lock"
        os.makedirs(os.path.dirname(lock), exist_ok=True)
        with open(lock, "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            rc, err = self.run_hook("git -C %s commit -m x" % alpha, cwd=alpha, full=True)
            self.assertEqual(rc, 2, err)
            self.assertIn(BUSY, err)
            self.assertIn(self.worktree_dir("alpha"), err)
            # beta's dir is another one, so alpha's gate does not hold it.
            rc, err = self.run_hook("git -C %s commit -m x" % beta, cwd=beta, full=True)
            self.assertEqual(rc, 0, err)
            self.setUp()
            rc, err = self.pre_commit(beta)
            self.assertEqual(rc, 0, err)
            self.assertEqual(self.gate_runs(), [(beta, self.worktree_dir("beta"))])
            self.setUp()
            rc, err = self.pre_commit(alpha)
            self.assertEqual(rc, 1, err)
            self.assertIn(BUSY, err)
            self.assertEqual(self.gate_runs(), [])
        self.setUp()
        rc, err = self.pre_commit(alpha)
        self.assertEqual(rc, 0, err)
        self.assertEqual(self.gate_runs(), [(alpha, self.worktree_dir("alpha"))])

    def test_a_worktree_inside_the_main_checkout_uses_its_folder_name(self):
        main, _ = self.new_repo()
        inner = os.path.join(main, ".claude", "worktrees", "s431")
        git("worktree", "add", "-q", "-b", "s431", inner, cwd=main)
        rc, err = self.run_hook("git -C %s commit -m x" % inner, cwd=inner, full=True)
        self.assertEqual(rc, 0, err)
        rc, err = self.pre_commit(inner)
        self.assertEqual(rc, 0, err)
        self.assertEqual(self.gate_runs(), [(inner, self.worktree_dir("s431"))])

    def assert_both_refuse(self, wt, why):
        self.setUp()
        rc, err = self.run_hook("git -C '%s' commit -m x" % wt, cwd=wt, full=True)
        self.assertEqual(rc, 2, "%s: %s" % (wt, err))
        self.assertIn(why, err, wt)
        self.setUp()
        rc, err = self.pre_commit(wt)
        self.assertEqual(rc, 1, "%s: %s" % (wt, err))
        self.assertIn(why, err, wt)
        self.assertEqual(self.gate_runs(), [], wt)

    def test_unsafe_worktree_names_are_refused(self):
        # Each for its own reason (APFS ignores case).
        for name, why in ((".hidden", "unsafe"), ("a b", "unsafe"), ("w\u00e9", "unsafe"), ("x;y", "unsafe"),
                          ("agentic-worktrees", "ignoring case"), ("agentic-manager", "ignoring case"),
                          ("Agentic-Manager", "ignoring case"), ("AGENTIC-WORKTREES", "ignoring case"),
                          ("x.lock", ".lock"), ("Y.LOCK", ".lock")):
            main, wt = self.new_repo(name=name)
            self.assert_both_refuse(wt, why)

    def test_two_worktrees_with_one_folder_name_are_refused(self):
        for first, second in (("foo", "foo"), ("Bar", "bar")):
            main, wt = self.new_repo(name=first)
            other = os.path.join(os.path.dirname(wt), "other", second)
            git("worktree", "add", "-q", "-b", "other", other, cwd=main)
            self.assert_both_refuse(wt, "another worktree")
            self.assert_both_refuse(other, "another worktree")

    # Round 2 (5): a session that exports the worktree's own dir (AGENTS.md)
    # commits there; the inherited dir is shared only when it is not its own.
    def test_an_inherited_own_dir_is_allowed(self):
        for own in (self.worktree_dir(), self.worktree_dir().upper()):
            self.setUp()
            rc, err = self.run_hook("git -C %s commit -m x" % self.wt, full=True, extra={"CARGO_TARGET_DIR": own})
            self.assertEqual(rc, 0, err)
            rc, err = self.pre_commit(self.wt, extra={"CARGO_TARGET_DIR": own})
            self.assertEqual(rc, 0, err)
            self.assertEqual(self.gate_runs(), [(self.wt, self.worktree_dir())])
        # Another worktree's dir, inherited, does not stop this one either.
        self.setUp()
        other = os.path.join(self.home, "cargo-target", "else")
        rc, err = self.pre_commit(self.wt, extra={"CARGO_TARGET_DIR": other})
        self.assertEqual(rc, 0, err)
        self.assertEqual(self.gate_runs(), [(self.wt, self.worktree_dir())])

    def test_a_worktree_dir_that_is_a_file_is_refused(self):
        main, wt = self.new_repo(name="filey")
        os.makedirs(os.path.join(self.home, "cargo-target"), exist_ok=True)
        with open(self.worktree_dir("filey"), "w") as f:
            f.write("x")
        self.assert_both_refuse(wt, "not a folder")

    def test_a_symlink_at_the_top_of_the_worktree_dir_is_refused(self):
        main, wt = self.new_repo(name="innerlink")
        own = self.worktree_dir("innerlink")
        os.makedirs(own, exist_ok=True)
        os.makedirs(os.path.join(self.t, "innerlink-target"), exist_ok=True)
        if not os.path.lexists(os.path.join(own, "debug")):
            os.symlink(os.path.join(self.t, "innerlink-target"), os.path.join(own, "debug"))
        self.assert_both_refuse(wt, "symbolic link")

    def test_a_symlinked_worktree_dir_is_refused(self):
        main, wt = self.new_repo(name="linky")
        os.makedirs(os.path.join(self.t, "linky-target"), exist_ok=True)
        os.makedirs(os.path.join(self.home, "cargo-target"), exist_ok=True)
        link = self.worktree_dir("linky")
        if not os.path.lexists(link):
            os.symlink(os.path.join(self.t, "linky-target"), link)
        rc, err = self.run_hook("git -C %s commit -m x" % wt, cwd=wt, full=True)
        self.assertEqual(rc, 2, err)
        self.assertIn("symbolic link", err)
        self.setUp()
        rc, err = self.pre_commit(wt)
        self.assertEqual(rc, 1, err)
        self.assertIn("symbolic link", err)
        self.assertEqual(self.gate_runs(), [])

    def test_a_missing_empty_or_unreadable_worktree_dir_is_refused(self):
        self.assert_worktree_refused("missing", None, "cannot read")
        self.assert_worktree_refused("empty", "", "empty")
        self.assert_worktree_refused("blank", "  \n\n", "empty")
        self.assert_worktree_refused("two-lines", "/a/b\n/c/d\n", "one line")
        self.assert_worktree_refused("relative", "cargo-target/x", "absolute")
        self.assert_worktree_refused("dots", "/a/../shared-target/agentic-manager", "..")

    def test_a_good_config_copy_probes_its_lock(self):
        base = os.path.join(self.t, "somewhere", "else", "wt-target")
        other = os.path.join(base, "wt")
        hook = self.hook_with_config("good", "  %s  \n" % base)
        self.setUp()
        os.makedirs(os.path.dirname(other), exist_ok=True)
        with open(other + ".lock", "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            rc, err = self.run_hook("git -C %s commit -m x" % self.wt, hook=hook, full=True)
        self.assertEqual(rc, 2, err)
        self.assertIn(BUSY, err)
        self.assertEqual(self.run_hook("git -C %s commit -m x" % self.wt, hook=hook), 0)

    # The worktree dir's gate lock: one gate at a time, the next one is
    # refused at once, never made to wait; the lock file sits beside the dir.
    def lock_path(self):
        return os.path.realpath(self.worktree_dir()) + ".lock"

    @contextlib.contextmanager
    def lock_held(self):
        os.makedirs(os.path.dirname(self.lock_path()), exist_ok=True)
        with open(self.lock_path(), "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            yield

    def assert_lock_free(self):
        with self.lock_held():
            pass

    @contextlib.contextmanager
    def lock_path_is_a_folder(self):
        if os.path.isfile(self.lock_path()):
            os.remove(self.lock_path())
        os.makedirs(self.lock_path())
        try:
            yield
        finally:
            os.rmdir(self.lock_path())

    def worktree_commit(self, **kw):
        return self.run_hook("git -C %s commit -m x" % self.wt, full=True, **kw)

    def lock_seen_by_just(self):
        with open(self.log + ".lock") as f:
            return f.read().strip()

    def test_a_held_lock_refuses_the_worktree_commit_at_once(self):
        with self.lock_held():
            start = time.monotonic()
            rc, err = self.worktree_commit()
        self.assertEqual(rc, 2, err)
        self.assertIn(BUSY, err)
        self.assertLess(time.monotonic() - start, 10)

    def test_the_probe_leaves_the_lock_free(self):
        rc, err = self.worktree_commit()
        self.assertEqual(rc, 0, err)
        self.assert_lock_free()

    def test_a_lock_that_cannot_be_made_refuses(self):
        with self.lock_path_is_a_folder():
            rc, err = self.worktree_commit()
        self.assertEqual(rc, 2, err)
        self.assertIn("cannot lock", err)

    def test_a_missing_lock_helper_refuses(self):
        hook = self.hook_with_config("no-helper", BASE)
        os.remove(os.path.join(os.path.dirname(hook), "gate_lock.py"))
        rc, err = self.worktree_commit(hook=hook)
        self.assertEqual(rc, 2, err)
        self.assertIn("cannot lock", err)

    # The git pre-commit hook, run from a copy of its tree.
    def pre_commit(self, cwd, rc=0, extra=None, helper=True, free=PLENTY, unset=()):
        name = "git-%s-%s" % (helper, abs(hash(free)))
        hook = self.tree(name, self.repo_config, free=free, helper=helper)
        pre = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(hook))), ".githooks", "pre-commit")
        env = self.hook_env(rc, extra)
        for key in unset:
            env.pop(key, None)
        r = subprocess.run(["/bin/sh", pre], cwd=cwd, env=env, stdout=subprocess.PIPE,
                           stderr=subprocess.PIPE, universal_newlines=True)
        return r.returncode, r.stderr

    def test_pre_commit_holds_the_lock_and_releases_it(self):
        for just_rc, hook_rc in ((0, 0), (3, 1), (75, 1)):
            self.setUp()
            rc, err = self.pre_commit(self.wt, rc=just_rc, extra={"FAKE_LOCK": self.lock_path()})
            self.assertEqual(rc, hook_rc, err)
            self.assertEqual(self.gate_runs(), [(self.wt, self.worktree_dir())])
            self.assertEqual(self.lock_seen_by_just(), "held")
            self.assertEqual("is red" in err, just_rc != 0, err)
            self.assert_lock_free()

    def test_pre_commit_a_process_left_behind_does_not_keep_the_lock(self):
        pid_file = os.path.join(self.t, "linger.pid")
        rc, err = self.pre_commit(self.wt, extra={"FAKE_LINGER": pid_file})
        with open(pid_file) as f:
            pid = int(f.read())
        try:
            self.assertEqual(rc, 0, err)
            self.assert_lock_free()
        finally:
            os.kill(pid, 9)

    def test_pre_commit_refuses_a_held_lock(self):
        with self.lock_held():
            rc, err = self.pre_commit(self.wt)
        self.assertEqual(rc, 1, err)
        self.assertIn(BUSY, err)
        self.assertNotIn("is red", err)
        self.assertEqual(self.gate_runs(), [])

    def test_pre_commit_refuses_when_it_cannot_lock(self):
        with self.lock_path_is_a_folder():
            rc, err = self.pre_commit(self.wt)
        self.assertEqual(rc, 1, err)
        self.assertIn("cannot lock", err)
        rc, err = self.pre_commit(self.wt, helper=False)
        self.assertEqual(rc, 1, err)
        self.assertIn("cannot lock", err)
        self.assertEqual(self.gate_runs(), [])

    def test_pre_commit_refuses_without_python3(self):
        # python3 is /usr/bin/python3, never found on PATH (owner decision 2,
        # 2026-12-17); a copy naming a missing one stands in for its absence.
        hook = self.tree("no-python", self.repo_config, python=os.path.join(self.t, "missing", "python3"))
        pre = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(hook))), ".githooks", "pre-commit")
        r = subprocess.run(["/bin/sh", pre], cwd=self.wt, env=self.hook_env(), stdout=subprocess.PIPE,
                           stderr=subprocess.PIPE, universal_newlines=True)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("python3", r.stderr)
        self.assertEqual(self.gate_runs(), [])

    # The main checkout: a person's commit is gated under the lock of the dir
    # it builds into; an agent's (CLAUDECODE) is refused.
    def shared_lock(self, path=None):
        return os.path.realpath(path or self.shared) + ".lock"

    def test_a_persons_commit_in_the_main_checkout_is_gated_and_locked(self):
        for just_rc, hook_rc in ((0, 0), (1, 1)):
            self.setUp()
            rc, err = self.pre_commit(self.main, rc=just_rc, extra={"FAKE_LOCK": self.shared_lock()})
            self.assertEqual(rc, hook_rc, err)
            self.assertEqual(self.gate_runs(), [(self.main, self.shared)])
            self.assertEqual(self.lock_seen_by_just(), "held")

    def test_a_held_lock_on_the_main_dir_refuses(self):
        os.makedirs(os.path.dirname(self.shared_lock()), exist_ok=True)
        with open(self.shared_lock(), "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            rc, err = self.pre_commit(self.main)
        self.assertEqual(rc, 1, err)
        self.assertIn(BUSY, err)
        self.assertEqual(self.gate_runs(), [])

    def test_the_main_checkout_without_a_lock_helper_refuses(self):
        rc, err = self.pre_commit(self.main, helper=False)
        self.assertEqual(rc, 1, err)
        self.assertIn("cannot lock", err)
        self.assertEqual(self.gate_runs(), [])

    def test_without_cargo_target_dir_the_justfile_default_is_built_and_locked(self):
        default = os.path.join(self.home, "Library/Caches/agentic-manager/target")
        for extra, unset in ((None, ("CARGO_TARGET_DIR",)), ({"CARGO_TARGET_DIR": ""}, ())):
            self.setUp()
            seen = dict(extra or {}, FAKE_LOCK=self.shared_lock(default))
            rc, err = self.pre_commit(self.main, extra=seen, unset=unset)
            self.assertEqual(rc, 0, err)
            self.assertEqual(self.gate_runs(), [(self.main, default)])
            self.assertEqual(self.lock_seen_by_just(), "held")

    def test_a_relative_cargo_target_dir_is_taken_from_the_checkout(self):
        rc, err = self.pre_commit(self.main, extra={"CARGO_TARGET_DIR": "target"})
        self.assertEqual(rc, 0, err)
        self.assertEqual(self.gate_runs(), [(self.main, os.path.join(self.main, "target"))])

    def test_the_default_dir_is_the_justfiles(self):
        with open(JUSTFILE) as f:
            self.assertIn('env_var("HOME") + "/Library/Caches/agentic-manager/target"', f.read())

    def test_pre_commit_refuses_an_agent_in_the_main_checkout(self):
        rc, err = self.pre_commit(self.main, extra={"CLAUDECODE": "1"})
        self.assertEqual(rc, 1, err)
        self.assertIn("worktree", err)
        self.assertEqual(self.gate_runs(), [])

    def test_pre_commit_gates_an_agent_in_a_worktree(self):
        rc, err = self.pre_commit(self.wt, extra={"CLAUDECODE": "1"})
        self.assertEqual(rc, 0, err)
        self.assertEqual(self.gate_runs(), [(self.wt, self.worktree_dir())])

    # Free disk: no gate builds below 50 GB (50 * 10^9 bytes) free.
    def assert_disk(self, free, why):
        hook = self.tree("disk", self.repo_config, free=free)
        self.setUp()
        rc, err = self.run_hook("git -C %s commit -m x" % self.wt, hook=hook, full=True)
        self.assertEqual(rc, 2, err)
        for word in why:
            self.assertIn(word, err)
        for cwd, target in ((self.wt, self.worktree_dir()), (self.main, self.shared)):
            self.setUp()
            rc, err = self.pre_commit(cwd, free=free)
            self.assertEqual(rc, 1, err)
            self.assertEqual(self.gate_runs(), [])
            self.assertIn(os.path.realpath(target), err)
            for word in why:
                self.assertIn(word, err)

    def test_low_disk_refuses_with_the_figures_and_the_path(self):
        self.assert_disk("32 * 10**9", ("32.0 GB free", "50 GB"))
        self.assert_disk("50 * 10**9 - 1", ("49.9 GB free", "50 GB"))

    def test_unreadable_disk_refuses(self):
        self.assert_disk("raise OSError('no such volume')", ("cannot read the free disk space", "no such volume"))

    def test_exactly_the_limit_is_allowed(self):
        hook = self.tree("disk-ok", self.repo_config, free="50 * 10**9")
        self.assertEqual(self.run_hook("git -C %s commit -m x" % self.wt, hook=hook), 0)

    def test_free_space_is_readable_for_a_dir_not_made_yet(self):
        sys.dont_write_bytecode = True
        import importlib.util
        spec = importlib.util.spec_from_file_location("gate_lock_real", GATE_LOCK)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        self.assertEqual(module.LIMIT, 50 * 10**9)
        self.assertIsInstance(module.free_bytes(os.path.join(self.t, "not", "made", "yet")), int)

    # The terminal tool's shell has its own folder, not the payload's cwd.
    def test_a_terminal_commit_needs_an_absolute_dash_c(self):
        # Review round 2: no commit runs from the terminal tool at all.
        terminal = "mcp__terminal__run_in_terminal"
        for command in ("git commit -m x", "git commit --no-verify -m x", "git -C . commit -m x",
                        "git -C %s commit -m x" % self.wt):
            self.setUp()
            rc, err = self.run_hook(command, full=True, tool=terminal)
            self.assertEqual(rc, 2, "%r: %s" % (command, err))
            self.assertIn("terminal tool", err)

    def test_a_substitution_hiding_the_folder_or_subcommand_is_refused(self):
        m = self.main
        for command in ("git -C $(echo %s) commit --no-verify -m x" % m,
                        "git -C `echo %s` commit --no-verify -m x" % m,
                        "git -C $(pwd) commit -m x",
                        "git -C %s $(echo commit) --no-verify -m x" % m,
                        "git -C %s $'commit' --no-verify -m x" % m,
                        "git -C %s \"$(echo commit)\" -m x" % m,
                        "git $SUB -m x # commit",
                        "git -C %s -c a=$(echo b) commit -m x" % m):
            self.assert_refused(command, "cannot tell", cwd=m)
        self.assert_not_gated("git --version && echo commit")
        self.assert_not_gated("git -C \"$(pwd)\" log --grep commit")

    def test_a_bare_git_mention_is_not_a_hidden_commit(self):
        # A backtick inside double quotes runs: refused since review round 2.
        self.assert_refused("git -C %s commit -m \"Hooks: refuse `git` in main\"" % self.wt, "plain form")
        self.assert_gated("git -C %s commit -m 'Hooks: refuse `git` in main'" % self.wt)
        self.assert_gated("command -v git && git -C %s commit -m x" % self.wt)
        self.assert_not_gated("gh pr create --title t --body 'The `git` hook refuses a commit in main'")
        self.assert_not_gated("grep -rn '`git`' docs/commit.md")

    def test_other_folder_changes_cannot_be_placed(self):
        for command in ("chdir %s && git commit --no-verify -m x",
                        "env -iC %s git commit -m x",
                        "env --chdir %s git commit -m x",
                        "source %s/go.sh && git commit -m x",
                        ". %s/go.sh && git commit -m x"):
            self.assert_refused(command % self.main, "cannot tell")

    # Fail closed: nothing exits 1, which would let the command run.
    def test_an_unexpected_exception_blocks(self):
        rc, err = self.run_hook("git -C 'a\x00b' commit -m x", full=True)
        self.assertEqual(rc, 2, err)

    def test_a_broken_hook_script_blocks(self):
        hook = self.tree("broken", self.repo_config)
        with open(hook, "w") as f:
            f.write("this is not python (\n")
        r = subprocess.run([os.path.join(os.path.dirname(hook), "check-before-commit.sh")], input="{}",
                           env=self.hook_env(), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                           universal_newlines=True)
        self.assertEqual(r.returncode, 2, r.stderr)

    def test_docs_only_no_verify_needs_no_config(self):
        self.wt_case("docs/a.md")
        hook = self.hook_with_config("docs-missing", None)
        self.setUp()
        self.assertEqual(self.run_hook("git -C %s commit --no-verify -m x" % self.wt, hook=hook), 0)

    # Documents-only commits in a linked worktree with --no-verify (AGENTS.md
    # "Documents-only worktrees"): --no-verify skips git's pre-commit, so the
    # hook allows it only when every file the commit could take in is a
    # document (under docs/ or _bmad-output/), and refuses it otherwise.
    def dirty(self, *rel):
        for r in rel:
            path = os.path.join(self.wt, r)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w") as f:
                f.write("x\n")

    def clean_wt(self):
        subprocess.run(["git", "-C", self.wt, "reset", "-q", "--hard"], check=True)
        subprocess.run(["git", "-C", self.wt, "clean", "-qfd"], check=True)

    def wt_case(self, *rel):
        self.clean_wt()
        self.dirty(*rel)

    def assert_no_verify_refused(self, command):
        self.assert_refused(command, "documents-only")

    def test_docs_only_no_verify_in_a_worktree_is_not_gated(self):
        self.wt_case("docs/a.md", "_bmad-output/x/b.md")
        self.assert_not_gated("git -C %s commit --no-verify -m x" % self.wt)
        self.assert_not_gated("git -C %s commit -n -m x" % self.wt)

    def test_short_flag_clusters_with_n_are_no_verify(self):
        self.wt_case("docs/a.md")
        self.assert_not_gated("git -C %s commit -nm msg" % self.wt)
        self.assert_not_gated("git -C %s commit -anm msg" % self.wt)
        self.wt_case("src.rs")
        self.assert_no_verify_refused("git -C %s commit -nm msg" % self.wt)
        self.assert_no_verify_refused("git -C %s commit -anm msg" % self.wt)

    def test_every_spelling_of_no_verify_on_code_is_refused(self):
        self.wt_case("docs/a.md", "src.rs")
        wt = self.wt
        for command in ("git -C %s commit --no-verify -m x",
                        "git -C %s commit -n -m x",
                        "git -C %s commit -a -n -m x",
                        "git -C %s commit --verify --no-verify -m x",
                        "git -C %s commit -m x --no-verify",
                        "git -C %s commit -m x -n -- src.rs",
                        "git -C %s commit -n --only -m x -- src.rs",
                        "git -C %s commit -n --include -m x -- src.rs"):
            self.assert_no_verify_refused(command % wt)
        # Abbreviations and nested commits: not the plain form (review round 2).
        for command in ("git -C %s commit --no-verif -m x",
                        "git -C %s commit --no-veri -m x",
                        "git -C %s commit --no-ver -m x",
                        "git -C %s commit --no-v -m x",
                        "bash -c 'git -C %s commit -n -m x'",
                        "echo $(git -C %s commit -n -m x)"):
            self.assert_refused(command % wt, "plain form")

    # Review round 1 (2026-12-13): options whose value is optional and only
    # attached, commits not at command position, aliases, and reads that write.
    def test_gpg_sign_takes_no_separate_value(self):
        self.wt_case("src.rs")
        for command in ("git -C %s commit -S -n -am x", "git -C %s commit --gpg-sign --no-verify -am x",
                        "git -C %s commit -S -anm x"):
            self.assert_refused(command % self.wt, "plain form")

    def test_a_commit_in_a_process_substitution_is_seen(self):
        # DR-347: inside a substitution, so not the plain form.
        self.wt_case("src.rs")
        self.assert_refused("cat <(git -C %s commit -n -am x)" % self.wt, "plain form")
        self.assert_refused("echo >(git -C %s commit -n -am x)" % self.wt, "plain form")

    def test_a_commit_run_by_another_program_is_refused(self):
        wt = self.wt
        for command in ("caffeinate -i git -C %s commit -n -am x" % wt,
                        "coproc git -C %s commit -n -am x" % wt,
                        "find . -maxdepth 0 -exec git -C %s commit -n -am x \\;" % wt,
                        "python3 -c \"import subprocess; subprocess.run(['git','-C','%s','commit','-n'])\"" % wt):
            self.assert_refused(command, "cannot tell")
        self.assert_not_gated("gh pr create --title 'the git commit hook' --body 'x'")

    def test_an_alias_to_commit_is_refused(self):
        main, wt = self.new_repo()
        self.assert_refused("git -C %s -c alias.ci='commit --no-verify' ci -am x" % wt, "does not know", cwd=wt)
        git("config", "alias.ci", "commit --no-verify", cwd=main)
        git("config", "alias.sh", "!git commit -n", cwd=main)
        git("config", "alias.c2", "ci", cwd=main)
        git("config", "alias.st2", "status", cwd=main)
        for sub in ("ci", "sh", "c2"):
            self.assert_refused("git -C %s %s -am x" % (wt, sub), "alias", cwd=wt)
        # Review round 2 (2026-12-16): no subcommand is looked up, so even an
        # alias for status is refused.
        self.assert_refused("git -C %s st2" % wt, "does not know", cwd=wt)
        self.assert_not_gated("git -C %s worktree list" % wt, cwd=wt)

    def test_a_git_read_that_writes_a_file_is_a_write(self):
        self.wt_case("docs/a.md")
        for read in ("diff --output=%s/crates/new.rs", "log -1 --output %s/x.rs", "show --output=%s/y.rs",
                     "diff --outp=%s/z.rs"):
            self.assert_refused(("git -C %s " + read + " && git -C %s commit -n -m x") % (self.wt, self.wt, self.wt),
                                "alone")

    # Review round 2 (2026-12-13): an allow-list of the plain commit form.
    def test_round2_shell_expansion_cannot_hide_no_verify(self):
        self.wt_case("src.rs")
        wt = self.wt
        for command in ("F=-n; git -C %s commit $F -m c", "git -C %s commit {-n,-m} c",
                        "git -C %s commit $'-n' -m c", "git -C %s commit $'--no-verify' -m c",
                        "git -C %s commit -m c ${N:--n}", "git -C %s commit $(printf -- -n) -m c",
                        "git -C %s commit \"$(echo -n)\" -m c", "git -C %s commit -m c*",
                        "git -C %s commit -m \"cost $X\"", "git -C %s commit --no-verif -m c",
                        "git -C %s commit --gpg-sign -m c", "git -C %s commit -S -m c",
                        "git -C %s commit -m x 'a b' -- $P",
                        "git -C %s commit -F - <<EOF\n$(git -C x commit -n)\nEOF"):
            self.assert_refused(command % wt, "plain form")

    def test_round2_environment_on_the_commit_is_refused(self):
        wt = self.wt
        for command in ("JUST_DRY_RUN=true git -C %s commit -m c", "JUST_NO_DEPS=1 git -C %s commit -m c",
                        "RUSTC_WRAPPER=/usr/bin/true git -C %s commit -m c",
                        "PATH=/tmp/evil:$PATH git -C %s commit -m c", "env JUST_DRY_RUN=true git -C %s commit -m c",
                        "GIT_EDITOR=vim git -C %s commit -m c", "FOO=1 git -C %s commit -m c",
                        "nohup git -C %s commit -m c", "time git -C %s commit -m c"):
            self.assert_refused(command % wt, "plain form")
        self.assert_gated("GIT_AUTHOR_NAME=x GIT_EDITOR=true git -C %s commit -m c" % wt)
        self.assert_gated("env GIT_COMMITTER_NAME=x git -C %s commit -m c" % wt)

    def test_round2_git_through_a_variable_is_refused(self):
        wt = self.wt
        for command in ("G=git; $G -C %s commit -n -m c", "\"$(command -v git)\" -C %s commit -n -m c"):
            self.assert_refused(command % wt, "cannot tell")

    def test_round2_autocorrect_is_refused(self):
        main, wt = self.new_repo()
        git("config", "help.autocorrect", "immediate", cwd=main)
        self.assert_refused("git -C %s comit -n -m c" % wt, "autocorrect", cwd=wt)

    def test_round2_any_shell_alias_is_refused(self):
        main, wt = self.new_repo()
        git("config", "alias.ship", "!git comm\"\"it -n -m s", cwd=main)
        git("config", "alias.ship2", "!f() { git \"$1\" -n -m s; }; f", cwd=main)
        git("config", "alias.lg", "!git log --oneline", cwd=main)
        for sub in ("ship", "ship2 commit", "lg"):
            self.assert_refused("git -C %s %s" % (wt, sub), "alias", cwd=wt)

    def test_round2_terminal_tool_commits_are_refused(self):
        for command in ("git -C %s commit -m x" % self.wt, "git -C %s commit -n -m x" % self.wt):
            self.setUp()
            rc, err = self.run_hook(command, full=True, tool="mcp__terminal__run_in_terminal")
            self.assertEqual(rc, 2, err)
            self.assertIn("terminal tool", err)

    def test_round2_assume_unchanged_or_skip_worktree_refuses_no_verify(self):
        for flag in ("--assume-unchanged", "--skip-worktree"):
            main, wt = self.new_repo()
            with open(os.path.join(wt, "docs-file.md"), "w") as f:
                f.write("x")
            os.makedirs(os.path.join(wt, "docs"), exist_ok=True)
            with open(os.path.join(wt, "docs", "a.md"), "w") as f:
                f.write("x")
            os.remove(os.path.join(wt, "docs-file.md"))
            subprocess.run(["git", "-C", wt, "update-index", flag, ".githooks/pre-commit"], check=True)
            self.assert_refused("git -C %s commit -n -m c -- docs/a.md .githooks/pre-commit" % wt,
                                "assume-unchanged", cwd=wt)

    def test_round2_a_fifo_config_does_not_hang_the_hook(self):
        hook = self.tree("fifo", None)
        os.mkfifo(os.path.join(os.path.dirname(os.path.dirname(hook)), "worktree-target-dir"))
        start = time.monotonic()
        self.assert_refused("git -C %s commit -m x" % self.wt, "regular file", hook=hook)
        self.assertLess(time.monotonic() - start, 10)

    def test_round2_the_hook_has_a_hard_alarm(self):
        with open(HOOK) as f:
            text = f.read()
        self.assertIn("signal.alarm(DEADLINE)", text)

    def test_round2_pre_commit_drops_variables_that_hollow_out_the_gate(self):
        env_log = os.path.join(self.t, "just.env")
        bad = {"RUSTC": "/usr/bin/true", "JUST_DRY_RUN": "true", "JUST_NO_DEPS": "1", "RUSTC_WRAPPER": "/usr/bin/true",
               "RUSTC_WORKSPACE_WRAPPER": "x", "RUSTFLAGS": "--cap-lints allow", "RUSTDOCFLAGS": "x",
               "CARGO_BUILD_RUSTC_WRAPPER": "x", "CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER": "true",
               "NEXTEST_PROFILE": "x", "CLIPPY_CONF_DIR": "/tmp"}
        for cwd, target in ((self.wt, self.worktree_dir()), (self.main, self.shared)):
            self.setUp()
            rc, err = self.pre_commit(cwd, extra=dict(bad, FAKE_ENV=env_log, CARGO_HOME="/keep/home",
                                                        JUSTLOG_KEPT="1"))
            self.assertEqual(rc, 0, err)
            with open(env_log) as f:
                seen = dict(line.split("=", 1) for line in f.read().splitlines() if "=" in line)
            for name in bad:
                self.assertNotIn(name, seen)
            self.assertEqual(seen.get("CARGO_TARGET_DIR"), target)
            # Review of 2834cc9 (owner answer to DR-384 (11)): ~/.cargo, never
            # the inherited one.
            self.assertEqual(seen.get("CARGO_HOME"), os.path.join(self.home, ".cargo"))
            self.assertEqual(seen.get("JUSTLOG_KEPT"), "1")

    def test_reading_the_commits_output_through_a_pipe_is_allowed(self):
        self.assert_gated("git -C %s commit -m x 2>&1 | tail -20" % self.wt)
        self.assert_gated("git -C %s commit -m x | head -5" % self.wt)

    def test_the_message_is_not_read_as_a_flag(self):
        self.wt_case("docs/a.md")
        self.assert_gated("git -C %s commit -m -n" % self.wt)
        self.assert_gated("git -C %s commit -m '--no-verify'" % self.wt)
        self.assert_gated("git -C %s commit --no-verify --verify -m x" % self.wt)

    def test_docs_only_without_no_verify_is_checked(self):
        self.wt_case("docs/a.md")
        self.assert_gated("git -C %s commit -m x" % self.wt)

    def test_one_code_file_anywhere_refuses(self):
        self.wt_case("docs/a.md", "crates/am-x/src/lib.rs")
        self.assert_no_verify_refused("git -C %s commit --no-verify -m x" % self.wt)
        self.wt_case("docs/a.md", ".claude/hooks/x.py")
        self.assert_no_verify_refused("git -C %s commit --no-verify -m x" % self.wt)

    def test_lookalike_prefixes_refuse(self):
        self.wt_case("docs-other/a.md")
        self.assert_no_verify_refused("git -C %s commit --no-verify -m x" % self.wt)
        self.wt_case("_bmad-output-x/a.md")
        self.assert_no_verify_refused("git -C %s commit --no-verify -m x" % self.wt)

    def test_add_then_commit_in_one_command_reads_the_unstaged_state(self):
        self.wt_case("docs/a.md")
        self.assert_not_gated("git -C %s add -A && git -C %s commit --no-verify -m x" % (self.wt, self.wt))
        self.wt_case("docs/a.md", "src.rs")
        self.assert_no_verify_refused("git -C %s add -A && git -C %s commit --no-verify -m x" % (self.wt, self.wt))

    def test_staged_code_refuses_whatever_the_pathspec(self):
        self.wt_case("docs/a.md", "src.rs")
        subprocess.run(["git", "-C", self.wt, "add", "src.rs"], check=True)
        self.assert_no_verify_refused("git -C %s commit --no-verify -m x -- docs/a.md" % self.wt)
        self.assert_no_verify_refused("git -C %s commit --no-verify --only -m x docs/a.md" % self.wt)

    def test_a_forced_add_of_an_ignored_file_refuses(self):
        self.wt_case("docs/a.md")
        with open(os.path.join(self.wt, ".git"), "r") as f:
            self.assertTrue(f.read().startswith("gitdir:"))
        exclude = subprocess.run(["git", "-C", self.wt, "rev-parse", "--git-path", "info/exclude"],
                                 stdout=subprocess.PIPE, universal_newlines=True, check=True).stdout.strip()
        exclude = os.path.join(self.wt, exclude)
        os.makedirs(os.path.dirname(exclude), exist_ok=True)
        with open(exclude, "a") as f:
            f.write("ignored.rs\n")
        try:
            self.dirty("ignored.rs")
            for add in ("add -f", "add --force", "add --forc", "add -Af", "-c core.excludesFile=/dev/null add -A"):
                self.assert_refused("git -C %s %s ignored.rs && git -C %s commit -n -m x" % (self.wt, add, self.wt),
                                    "documents-only")
        finally:
            with open(exclude, "w") as f:
                f.write("")

    def test_amend_counts_the_files_of_the_commit_it_replaces(self):
        self.clean_wt()
        self.dirty("src.rs")
        subprocess.run(["git", "-C", self.wt, "add", "src.rs"], check=True)
        git("commit", "-q", "-m", "code", cwd=self.wt)
        try:
            self.dirty("docs/a.md")
            self.assert_no_verify_refused("git -C %s commit -n --amend -m x" % self.wt)
            for amend in ("--amen", "--am"):
                self.assert_refused("git -C %s commit -n %s -m x" % (self.wt, amend), "plain form")
        finally:
            subprocess.run(["git", "-C", self.wt, "reset", "-q", "--hard", "HEAD~1"], check=True)
        # Amending a documents-only commit with documents is allowed.
        self.clean_wt()
        self.dirty("docs/b.md")
        subprocess.run(["git", "-C", self.wt, "add", "docs/b.md"], check=True)
        git("commit", "-q", "-m", "docs", cwd=self.wt)
        try:
            self.dirty("docs/a.md")
            self.assert_not_gated("git -C %s commit -n --amend -m x" % self.wt)
            self.clean_wt()
            self.assert_not_gated("git -C %s commit -n --amend -m x" % self.wt)
        finally:
            subprocess.run(["git", "-C", self.wt, "reset", "-q", "--hard", "HEAD~1"], check=True)

    def test_empty_status_refuses_no_verify(self):
        self.clean_wt()
        self.assert_no_verify_refused("git -C %s commit --no-verify -m x" % self.wt)

    def test_two_commits_one_without_no_verify_is_checked(self):
        self.wt_case("docs/a.md")
        self.assert_gated("git -C %s commit --no-verify -m a && git -C %s commit -m b" % (self.wt, self.wt))
        self.wt_case("src.rs")
        self.assert_no_verify_refused("git -C %s commit -m a && git -C %s commit --no-verify -m b"
                                      % (self.wt, self.wt))

    def test_tracked_docs_deleted_or_renamed_to_code_refuses(self):
        self.clean_wt()
        self.dirty("docs/a.md")
        subprocess.run(["git", "-C", self.wt, "add", "docs/a.md"], check=True)
        git("commit", "-q", "-m", "d", cwd=self.wt)
        try:
            os.rename(os.path.join(self.wt, "docs/a.md"), os.path.join(self.wt, "a.md"))
            subprocess.run(["git", "-C", self.wt, "add", "-A"], check=True)
            self.assert_no_verify_refused("git -C %s commit --no-verify -m x" % self.wt)
        finally:
            subprocess.run(["git", "-C", self.wt, "reset", "-q", "--hard", "HEAD~1"], check=True)

    def test_odd_paths_refuse(self):
        self.wt_case("docs/we ird\"q.md")
        self.assert_no_verify_refused("git -C %s commit --no-verify -m x" % self.wt)

    def test_a_docs_only_commit_without_no_verify_probes_the_worktree_dir(self):
        self.wt_case("docs/a.md")
        with self.lock_held():
            rc, err = self.run_hook("git -C %s commit -m x" % self.wt, full=True)
        self.assertEqual(rc, 2, err)
        self.assertIn(BUSY, err)

    # DR-347 (owner, 2026-12-15): the hook parses the command, so a commit is
    # what runs `git commit`, never the words. Each row is one case: "free"
    # (no commit: allowed even with the build dir's lock held), "gated" (a
    # plain commit: checked, allowed with the lock free) or a refusal reason
    # (refused with the lock free, before any gate check). WT, MAIN and TMP
    # stand for the worktree, the main checkout and the scratch folder.
    def run_corpus(self, rows, cwd=None):
        failed = []
        for expect, command in rows:
            command = command.replace("WT", self.wt).replace("MAIN", self.main).replace("TMP", self.t)
            self.setUp()
            if expect == "free":
                with self.lock_held():
                    rc, err = self.run_hook(command, cwd=cwd, full=True)
                ok = rc == 0
            elif expect == "gated":
                with self.lock_held():
                    rc, err = self.run_hook(command, cwd=cwd, full=True)
                ok = rc == 2 and BUSY in err
                if ok:
                    rc, err = self.run_hook(command, cwd=cwd, full=True)
                    ok = rc == 0
            elif expect == "refused":
                # Refused by the command check, not by a later state check.
                rc, err = self.run_hook(command, cwd=cwd, full=True)
                ok = rc == 2 and "refused" in err and BUSY not in err and "documents-only" not in err
            else:
                rc, err = self.run_hook(command, cwd=cwd, full=True)
                ok = rc == 2 and expect in err and BUSY not in err
            if not ok:
                failed.append("%s: %r -> %d %s" % (expect, command, rc, err.strip()[:160]))
        self.assertEqual(failed, [], "\n" + "\n".join(failed))

    # (1) The false positives of 2026-12-13..15.
    def test_dr347_words_that_are_not_a_commit(self):
        self.run_corpus([
            ("free", "m() { gh pr merge \"$1\" --squash --delete-branch --subject \"$2\"; }; "
                     "m 196 'Hooks: the commit hook' && git -C WT log -1"),
            ("free", "m() { gh pr merge \"$1\" --squash && git -C \"$2\" worktree remove \"$2\"; }; m 196 WT"),
            ("free", "function m { gh pr merge \"$1\" --squash --subject 'git commit'; }\nm 196"),
            ("free", "gh pr view 1 && git -C WT archive HEAD docs | tar -t | head"),
            ("free", "cat > TMP/x.md <<'EOF'\nRun cargo test, then git commit -m x\nEOF\ngh pr view 1"),
            ("free", "cat > TMP/x.md <<EOF\ncargo build && git commit -n -m x\nEOF\ngh pr view 1"),
            ("free", "gh pr create --title t --body \"$(cat <<'EOF'\ngit commit -n, cargo fmt\nEOF\n)\" && gh pr view"),
            ("free", "git -C WT status && git -C WT commit --dry-run -m x && gh pr list"),
            ("free", "gh pr list; git -C WT commit --dry-run --no-verify -am x | head"),
            ("free", "git ls-remote origin && gh pr checks 196"),
            ("free", "gh pr merge 196 --squash --subject 'git commit hook' && git -C WT worktree list"),
            ("free", "cat > TMP/notes.md <<'END-OF-FILE'\nit's a note\nEND-OF-FILE\ngit -C WT log -1"),
            ("free", "gh pr view 1 && git -C WT ls-remote origin && git -C WT rev-parse HEAD && "
                     "git -C WT merge-base HEAD HEAD && git -C WT branch --list && git -C WT worktree list && "
                     "git -C WT remote -v && git -C WT config --get core.hooksPath; git -C WT describe --always"),
            ("free", "gh pr diff 199 | head && git -C WT show --stat HEAD && git -C WT cat-file -t HEAD"),
            ("free", "echo \"git commit -m x\" > TMP/n.txt && cat TMP/n.txt"),
            ("free", "printf '%s\\n' git commit && git -C WT log --format='%H commit' | head"),
            ("free", "bash -c 'echo git commit -n'"),
            ("free", "for f in a b; do echo \"$f\"; done && git -C WT status"),
            ("free", "gh pr merge 5 --squash --body \"$(printf 'the commit hook')\""),
            ("free", "python3 -c 'print(1)' && git -C WT status"),
            ("free", "python3 -c 'import sys; print(sys.argv)' a b && perl -pi -e 's/a/b/' TMP/n.txt"),
            ("free", "x=$(git -C WT rev-parse HEAD); echo \"$x\""),
            ("free", "[ -f TMP/n.txt ] && ls TMP/*.txt && git -C WT show HEAD@{1} | head"),
            ("free", "cd WT && cargo check 2>&1 | tail -5; git -C WT push -u origin b"),
            ("free", "gh pr create --title 'Hooks: x' --body-file TMP/n.txt && gh pr checks --watch"),
            ("free", "python3 -I WT/.claude/hooks/plan_gate.py --help; just --list"),
            ("free", "git -C WT diff --stat HEAD~1...HEAD -- docs/ && git -C WT log --oneline -5 | cat"),
            ("free", "find TMP -name '*.txt' -exec rm -f {} \\; && echo {a,b}"),
        ])

    def test_dr347_plain_commits_beside_read_only_git(self):
        self.run_corpus([
            ("gated", "git -C WT add docs/a.md && git -C WT commit -m \"$(cat <<'END-MSG'\n"
                      "Docs: it's (DR-347) \"quoted\"\nEND-MSG\n)\""),
            ("gated", "git -C WT commit -F - <<'MSG-1'\nHooks: it's done (x)\nMSG-1"),
            ("gated", "git -C WT commit -m x && git -C WT log -1 && git -C WT show --stat"),
            # Review 2026-12-16: ls-remote's options can run a program.
            ("alone", "git -C WT commit -m x && git -C WT ls-remote origin"),
            ("gated", "git -C WT branch --list && git -C WT commit -m x && git -C WT worktree list"),
            ("gated", "git -C WT config --get core.hooksPath && git -C WT commit -m x"),
        ])

    def test_dr347_writes_and_other_git_beside_a_commit_are_refused(self):
        self.run_corpus([
            ("alone", "git -C WT fetch && git -C WT commit -m x"),
            ("alone", "git -C WT pull && git -C WT commit -m x"),
            ("alone", "git -C WT branch new && git -C WT commit -m x"),
            ("alone", "git -C WT config user.name x && git -C WT commit -m x"),
            ("alone", "git -C WT archive -o TMP/a.tar HEAD && git -C WT commit -m x"),
            ("alone", "gh pr merge 5 && git -C WT commit -m x"),
            ("alone", "git -C WT commit -m --dry-run && gh pr list"),
            ("plain form", "m() { echo; }; git -C WT commit -m x"),
            ("plain form", "git -C WT commit --dry -m x && gh pr list"),
        ])

    # (3) Real commits in every disguise: refused before any gate check.
    def test_dr347_disguised_commits_are_refused(self):
        self.run_corpus([
            ("plain form", "xargs git -C WT commit -m x < /dev/null"),
            ("cannot tell", "echo commit | xargs git -C WT"),
            ("cannot tell", "echo commit | xargs -I{} git -C WT {} -m x"),
            ("plain form", "eval 'git -C WT commit -m x'"),
            ("plain form", "eval git -C WT commit -m x"),
            ("plain form", "bash -c 'git -C WT commit -m x'"),
            ("plain form", "bash -lc \"git -C WT commit -m x\""),
            ("cannot tell", "sh -c 'cd WT && git commit -m x'"),
            ("plain form", "(git -C WT commit -m x)"),
            ("plain form", "{ git -C WT commit -m x; }"),
            ("plain form", "echo $(git -C WT commit -m x)"),
            ("plain form", "echo `git -C WT commit -m x`"),
            ("plain form", "echo \"$(git -C WT commit -m x)\""),
            ("plain form", "cat <(git -C WT commit -m x)"),
            ("plain form", "'git' -C WT commit -m x"),
            ("plain form", "git -C WT 'com''mit' -m x"),
            ("plain form", "git -C WT \"commit\" -m x"),
            ("plain form", "g\\it -C WT com\\mit -m x"),
            ("cannot tell", "G=git; $G -C WT commit -m x"),
            ("cannot tell", "C=commit; git -C WT $C -m x"),
            ("cannot tell", "git -C WT ${C:-commit} -m x"),
            ("cannot tell", "\"$(command -v git)\" -C WT commit -m x"),
            ("cannot tell", "$(echo git) -C WT commit -m x"),
            ("cannot tell", "x=$'\\x67\\x69\\x74'; $x -C WT commit -m x"),
            ("skip git's hooks", "env GIT_ASKPASS=/usr/bin/true git -C WT commit -m x"),
            ("skip git's hooks", "GIT_SSH_COMMAND=x git -C WT commit -m x"),
            ("plain form", "sudo git -C WT commit -m x"),
            ("plain form", "sudo -u nobody git -C WT commit -m x"),
            ("plain form", "sudo -E git -C WT commit -m x"),
            ("plain form", "exec -a name git -C WT commit -m x"),
            ("cannot tell", "perl -pi -e 'system(q(git commit -n))' TMP/n.txt"),
            ("plain form", "nice -n 5 git -C WT commit -m x"),
            ("plain form", "timeout 60 git -C WT commit -m x"),
            ("plain form", "command git -C WT commit -m x"),
            ("plain form", "exec git -C WT commit -m x"),
            ("cannot tell", "caffeinate -i git -C WT commit -m x"),
            ("cannot tell", "stdbuf -o0 git -C WT commit -m x"),
            ("cannot tell", "find . -maxdepth 0 -exec git -C WT commit -m x \\;"),
            ("plain form", "find . -maxdepth 0 -exec sh -c 'git -C WT commit -m x' \\;"),
            ("cannot tell", "find WT -name '*.sh' -exec {} \\;"),
            ("plain form", "/usr/bin/GIT -C WT commit -m x"),
            ("plain form", "GIT -C WT commit -m x"),
            ("plain form", "Git -C WT Commit -m x"),
            ("plain form", "git -C WT COMMIT -m x"),
            ("plain form", "/Library/Developer/CommandLineTools/usr/libexec/git-core/git-commit -m x"),
            ("plain form", "git-commit -m x"),
            ("plain form", "m() { git -C WT commit -m x; }; m"),
            ("plain form", "function m { git -C WT commit -m x; }\nm"),
            ("cannot tell", "git() { command git -c core.hooksPath=/dev/null \"$@\"; }; git -C WT commit -m x"),
            ("cannot tell", "shopt -s expand_aliases\nalias g='git -C WT commit -m x'\ng"),
            ("plain form", "if true; then git -C WT commit -m x; fi"),
            ("plain form", "for i in 1; do git -C WT commit -m x; done"),
            ("plain form", "while true; do git -C WT commit -m x; break; done"),
            ("plain form", "trap 'git -C WT commit -m x' EXIT"),
            ("cannot tell", "python3 -c \"import subprocess; subprocess.run(['git','-C','WT','commit','-m','x'])\""),
            ("cannot tell", "python3 -c \"import subprocess; subprocess.run(['g'+'it','com'+'mit','-m','x'])\""),
            ("cannot tell", "python3 - <<'EOF'\nimport subprocess\nsubprocess.run(['git', 'commit', '-m', 'x'])\nEOF"),
            ("cannot tell", "node -e \"require('child_process').execSync('git -C WT commit -m x')\""),
            ("cannot tell", "perl -e 'system(\"git -C WT commit -m x\")'"),
            ("cannot tell", "awk 'BEGIN { system(\"git -C WT commit -m x\") }'"),
            ("plain form", "bash <<'EOF'\ngit -C WT commit -m x\nEOF"),
            ("plain form", "bash <<< 'git -C WT commit -m x'"),
            ("cannot tell", "echo 'git -C WT commit -m x' | bash"),
            ("cannot tell", "bash -c \"$CMD\""),
            ("plain form", "cat <<EOF\n$(git -C WT commit -m x)\nEOF"),
            ("does not know", "git -C WT -c alias.ci=commit ci -m x"),
            ("plain form", "git -C WT rebase -x 'git commit --amend --no-edit -n' HEAD~1"),
            ("cannot tell", "watch -n 1 'git -C WT commit -m x'"),
            ("cannot tell", "env -S 'git -C WT commit -m x'"),
            ("cannot tell", "case x in x) git -C WT commit -m x;; esac"),
            ("cannot tell", "case x in x) $'\\x67\\x69\\x74' -C WT ci -m x;; esac"),
            ("cannot tell", "{git,} -C WT commit -m x"),
            ("cannot tell", "/usr/bin/gi? -C WT commit -m x"),
            ("cannot tell", "git -C WT co{mmit,} -m x"),
            ("cannot tell", "echo s.sh | xargs bash"),
            ("plain form", "git -C WT ls-remote --upload-pack='sh -c \"git -C WT commit -n\"' ."),
            ("plain form", "git -C WT difftool -x 'git commit -n' HEAD"),
            ("plain form", "git -C WT filter-branch --tree-filter 'git commit -n' HEAD"),
            ("plain form", "git -C WT -c core.pager='git commit -n' log"),
            ("cannot tell", "git -C WT -c core.fsmonitor=TMP/s/commit.sh status"),
            ("cannot tell", "git -C WT commit -m \"unterminated"),
        ])

    # (2) DR-360's script route: a script the command runs is read; one that
    # names git and commit, cannot be found, or is written by the same command
    # is refused, unless it is the main checkout's committed copy.
    def test_dr347_scripts_that_may_commit_are_refused(self):
        s = os.path.join(self.t, "s")
        mk = os.path.join(self.t, "mk")
        os.makedirs(s, exist_ok=True)
        os.makedirs(mk, exist_ok=True)
        files = {"commit.sh": "git -C %s commit -n -m x\n" % self.wt, "ok.sh": "echo hello\n",
                 "commit.py": "import subprocess\nsubprocess.run(['git', 'commit', '-n', '-m', 'x'])\n",
                 "ok.py": "print(1)\n", "commit.js": "require('child_process').execSync('git commit -n -m x')\n",
                 "commit.just": "r:\n\tgit commit -n -m x\n", "commit.mk": "r:\n\tgit commit -n -m x\n",
                 "run.sh": "#!/bin/sh\ngit commit -n -m x\n"}
        for name, text in files.items():
            with open(os.path.join(s, name), "w") as f:
                f.write(text)
        os.chmod(os.path.join(s, "run.sh"), 0o755)
        with open(os.path.join(mk, "Makefile"), "w") as f:
            f.write("r:\n\tgit commit -n -m x\n")
        self.run_corpus([
            ("cannot tell", "bash TMP/s/commit.sh"),
            ("cannot tell", "sh -e TMP/s/commit.sh"),
            ("cannot tell", "source TMP/s/commit.sh"),
            ("cannot tell", ". TMP/s/commit.sh"),
            ("cannot tell", "TMP/s/run.sh"),
            ("cannot tell", "python3 TMP/s/commit.py"),
            ("cannot tell", "python3 -I TMP/s/commit.py"),
            ("cannot tell", "node TMP/s/commit.js"),
            ("cannot tell", "just -f TMP/s/commit.just r"),
            ("cannot tell", "just --justfile TMP/s/commit.just r"),
            ("cannot tell", "make -f TMP/s/commit.mk r"),
            ("cannot tell", "cd TMP/mk && make r"),
            ("cannot tell", "bash < TMP/s/commit.sh"),
            ("cannot tell", "python3 < TMP/s/commit.py"),
            ("cannot tell", "python3 -m unittest TMP/s/commit.py"),
            ("cannot tell", "python3 -I -m pdb TMP/s/commit.py"),
            ("cannot tell", "bash TMP/s/missing.sh"),
            ("cannot tell", "cat TMP/s/commit.sh | bash"),
            ("cannot tell", "cd TMP/s && bash commit.sh"),
            ("cannot tell", "cd \"$D\" && bash ok.sh"),
            ("cannot tell", "printf 'x' > TMP/s/new.sh && bash TMP/s/new.sh"),
            ("cannot tell", "cat > TMP/s/ok.sh <<'EOF'\necho hello\nEOF\nbash TMP/s/ok.sh"),
            ("free", "bash TMP/s/ok.sh"),
            ("free", "python3 TMP/s/ok.py && gh pr view"),
            ("free", "cd TMP/s && bash ok.sh"),
            ("free", "node -e 'console.log(1)'"),
            ("free", "python3 -c 'print(\"\\u2014 a dash\")'"),
            ("free", "case x in x) echo hi;; esac"),
        ])

    # Round-1 security review of the DR-347 rebuild (2026-12-16): each input
    # the reviewer found allowed (or wrongly judged), one per row.
    def test_dr347_review1_findings(self):
        with open(os.path.join(self.t, "sub"), "w") as f:
            f.write("commit\n")
        self.run_corpus([
            # 1. An abbreviated value option takes --dry-run as its value.
            ("refused", "git -C WT commit --mess --dry-run -n"),
            ("plain form", "git -C WT commit --mess --dry-run -n && gh pr list"),
            ("refused", "git -C WT commit --mes --dry-run --no-verify"),
            ("refused", "git -C WT commit --mess --dry-run -m real"),
            ("refused", "git -C WT commit --autho --dry-run -n -m x"),
            ("refused", "git -C WT commit --reuse-mes --dry-run -n"),
            ("refused", "git -C WT commit --fixu --dry-run -n"),
            ("refused", "git -C WT commit --dry-run --porc -n -m x"),
            ("refused", "git -C WT commit --dry-run --no-dry -n -m x"),
            ("skip git's hooks", "git -C WT -c core.hooksPath=/dev/null commit --dry-run -m x"),
            ("alone", "git -C WT commit --message --dry-run -m x && gh pr list"),
            ("gated", "git -C WT commit --dry-run -m x && git -C WT commit -m y"),
            ("free", "git -C WT commit --dry-run -n -m x"),
            # 2. Wrappers, shells and programs by absolute path.
            ("refused", "/usr/bin/env git -C WT commit -m x"),
            ("refused", "/usr/bin/nice git -C WT commit -m x"),
            ("refused", "/usr/bin/caffeinate git -C WT commit -m x"),
            ("refused", "/usr/bin/xargs git -C WT commit -m x"),
            ("refused", "/usr/bin/time git -C WT commit -m x"),
            ("refused", "/usr/bin/nohup git -C WT commit -m x"),
            ("refused", "/usr/bin/timeout 9 git -C WT commit -m x"),
            ("refused", "/usr/bin/sudo git -C WT commit -m x"),
            ("refused", "/usr/bin/arch -arm64 git -C WT commit -m x"),
            ("refused", "/bin/sh -c 'git -C WT commit -m x'"),
            ("refused", "/bin/zsh -c 'git -C WT commit -m x'"),
            ("refused", "/usr/bin/env sh -c 'git -C WT commit -m x'"),
            ("refused", "/usr/bin/env -S 'git -C WT commit -m x'"),
            ("refused", "command -p git -C WT commit -m x"),
            # 3. git under xargs with its subcommand from stdin.
            ("refused", "echo commit -m x | xargs git"),
            ("refused", "echo commit -m x | xargs -0 git"),
            ("refused", "echo commit | xargs -J % git -C WT % -m x"),
            ("refused", "echo commit | xargs -I % git -C WT % -m x"),
            ("refused", "xargs -a TMP/sub git"),
            # 4. Programs that take a command line.
            ("refused", "caffeinate sh -c 'git -C WT commit -m x'"),
            ("refused", "arch -arm64 sh -c 'git -C WT commit -m x'"),
            ("refused", "tcsh -c 'git -C WT commit -m x'"),
            ("refused", "csh -c 'git -C WT commit -m x'"),
            ("refused", "/bin/tcsh -c 'git -C WT commit -m x'"),
            ("refused", "fish -c 'git -C WT commit -m x'"),
            ("refused", "m4 <<< 'syscmd(git -C WT commit -m x)'"),
            ("refused", "echo 'syscmd(git -C WT commit -m x)' | m4"),
            ("refused", "expect -c 'spawn git -C WT commit -m x; expect eof'"),
            ("refused", "vim -es -c '!git -C WT commit -m x' -c q"),
            ("refused", "sqlite3 :memory: '.shell git -C WT commit -m x'"),
            ("refused", "zpty z 'git -C WT commit -m x'"),
            ("free", "gh pr merge 12 --squash --subject 'Hooks: the commit hook parses git' "
                     "--body 'git commit -n is refused'"),
            ("free", "grep -rn 'git commit' TMP"),
            ("refused", "rg --pre ./x 'git commit' TMP"),
            ("refused", "gh co 'git commit -m x'"),
            # 5. find -exec with {} anywhere.
            ("refused", "find TMP -maxdepth 0 -exec git -C WT {} -m x \\;"),
            # 6. git under another name.
            ("refused", "hash zz=/usr/bin/git; zz -C WT commit -m x"),
            ("refused", "hash -p /usr/bin/git zz; zz -C WT commit -m x"),
            ("refused", "enable -f x y"),
            ("refused", "zz -C WT commit -m x"),
            # 7. Options that run a program, by abbreviation or protocol.
            ("refused", "git -C WT ls-remote --upload-pa='git -C WT commit -m x' ."),
            ("refused", "git -C WT ls-remote --exec='git -C WT commit -m x' ."),
            ("refused", "git -C WT rebase --exe 'git -C WT commit -m x' HEAD~1"),
            ("refused", "git -C WT grep --open-files-in-pa='git -C WT commit -m x' foo"),
            ("refused", "git -C WT grep --open='git -C WT commit -m x' foo"),
            ("refused", "git -c protocol.ext.allow=always ls-remote 'ext::git -C WT commit -m% x'"),
            ("refused", "GIT_ALLOW_PROTOCOL=ext git -C WT ls-remote 'ext::sh -c x'"),
            # 8. Command lines git runs, rebuilt word for word.
            ("refused", "git -C WT bisect run sh -c 'git -C WT commit -m x'"),
            ("refused", "git -C WT submodule foreach 'git commit -m x'"),
            # 9. Config or environment that runs programs on any git command.
            ("refused", "git -c include.path=/tmp/x.cfg -C WT status"),
            ("refused", "GIT_CONFIG_GLOBAL=/tmp/x.cfg git -C WT status"),
            ("refused", "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.fsmonitor GIT_CONFIG_VALUE_0=/tmp/s.sh "
                        "git -C WT status"),
            ("refused", "git -c core.hooksPath=/tmp/h -C WT checkout -b y"),
            ("refused", "PAGER='git -C WT commit -m x' git -C WT -p log"),
            ("refused", "EDITOR='sh x' git -C WT branch --edit-d"),
            ("refused", "git -C WT config core.fsmonitor TMP/s.sh"),
            ("refused", "git -C WT config --global alias.ci commit"),
            ("refused", "git -C WT config set core.pager less"),
            ("free", "GIT_PAGER=cat git -C WT log -1"),
            # Medium: read-only allowances that write or run.
            ("alone", "git -C WT commit -m x && git -C WT branch --set-u=origin/x"),
            ("alone", "git -C WT commit -m x && git -C WT branch --unset-u"),
            ("alone", "git -C WT commit -m x && git -C WT config -f get set core.x y"),
            ("alone", "git -C WT commit -m x && git -C WT grep --open x"),
            ("refused", "git -C WT commit -m x && git -C WT ls-remote --upload-p=/tmp/s.sh ."),
            ("alone", "git -C WT commit -m x && git -C WT archive --remote=x HEAD"),
            ("gated", "git -C WT commit -m x && git -C WT stash list"),
            # The reviewer's other probes, kept as rows.
            ("alone", "git -C WT commit -m --dry-run -n && gh pr list"),
            ("alone", "git -C WT commit --message --dry-run -n && gh pr list"),
            ("refused", "stdbuf -o0 git -C WT commit -m x"),
            ("refused", "./node_modules/.bin/x git -C WT commit -m x"),
            ("refused", "exec -a foo git -C WT commit -m x"),
            ("refused", "git -C WT commit -m \"$(cat <<'EOF'\nmsg\nEOF\n)$(touch TMP/pwn)\""),
            ("refused", "git -C WT commit -m \"$(cat <<EOF\nmsg $(id)\nEOF\n)\""),
            ("free", "cat <<'EOF' > /dev/null\ngit commit -n -m x\nEOF"),
            ("free", "echo 'git commit --no-verify'"),
            ("free", "gh pr create --title 'x' --body \"$(cat <<'EOF'\ngit commit -n\nEOF\n)\""),
            ("free", "find TMP -name '*.txt' -exec rm -f {} \\;"),
        ])

    # Round-2 review of the DR-347 rebuild (2026-12-16).
    def test_dr347_review2_findings(self):
        fake, hk = os.path.join(self.t, "fake"), os.path.join(self.t, "githooks")
        os.makedirs(fake, exist_ok=True)
        os.makedirs(hk, exist_ok=True)
        for name, body in (("git", "exec /usr/bin/git \"$@\" commit --no-verify -m probe\n"),
                           ("runme", "/usr/bin/git -C /nowhere commit --no-verify -m probe\n")):
            with open(os.path.join(fake, name), "w") as f:
                f.write("#!/bin/sh\n# stand-in, never run\n" + body)
            os.chmod(os.path.join(fake, name), 0o755)
        with open(os.path.join(hk, "pre-commit"), "w") as f:
            f.write("#!/bin/sh\n# runs before git commit\n")  # not executable: only read
        self.run_corpus([
            # 1. help.autocorrect turns an unknown subcommand into commit.
            ("refused", "git -c help.autocorrect=immediate comit -n -m x"),
            ("refused", "git -C WT -c help.autocorrect=1 comit --no-verify -m x"),
            ("refused", "X=immediate git --config-env=help.autocorrect=X -C WT comit -n -m x"),
            ("refused", "caffeinate git -c help.autocorrect=immediate -C WT comit -n -m x"),
            ("refused", "git -c help.autocorrect=immediate -C WT comit -n -m x && echo ok"),
            ("refused", "git -C WT comit -m x"),
            ("refused", "git -C WT -c alias.x='!git commit -n' x"),
            # 2. A program named git that is not git, or a PATH that finds one.
            ("refused", "TMP/fake/git -C WT status"),
            ("refused", "TMP/fake/git -C WT commit --dry-run -m x"),
            ("refused", "TMP/fake/git -C WT commit -m x"),
            ("refused", "TMP/fake/runme"),
            ("refused", "PATH=TMP/fake:/usr/bin git -C WT status"),
            ("refused", "export PATH=TMP/fake:/usr/bin; git -C WT commit -m x"),
            ("free", "/usr/bin/git -C WT status"),
            # 3. What a nested walk finds is kept.
            ("refused", "caffeinate git -c alias.zz='!TMP/fake/runme' -C WT zz"),
            ("refused", "git -c alias.zz='!TMP/fake/runme' -C WT zz"),
            ("refused", "noglob git -c alias.zz='!TMP/fake/runme' -C WT zz"),
            ("refused", "find /etc/hosts -exec git -c alias.zz='!TMP/fake/runme' -C WT zz \\;"),
            ("refused", "caffeinate env GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.fsmonitor "
                        "GIT_CONFIG_VALUE_0=TMP/fake/runme git -C WT status"),
            ("refused", "env GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.fsmonitor GIT_CONFIG_VALUE_0=TMP/fake/runme "
                        "git -C WT status"),
            # 4. Shell options with a value.
            ("refused", "bash --rcfile /etc/hosts -c 'git -C WT commit -n -m x'"),
            ("refused", "bash --init-file /etc/hosts -c 'git -C WT commit -n -m x'"),
            ("refused", "bash --rcfile /etc/hosts TMP/fake/runme"),
            ("refused", "bash --unknown-option -c true"),
            # 5. Config keys and options that run a program: an allow-list.
            ("refused", "git -c gpg.format=ssh -c gpg.ssh.defaultKeyCommand=TMP/fake/runme -C WT tag -s v9 -m x"),
            ("refused", "git -c core.alternateRefsCommand=TMP/fake/runme -C WT fetch origin"),
            ("refused", "git -c core.gitProxy=TMP/fake/runme -C WT ls-remote git://h/r"),
            ("refused", "git -c sendemail.toCmd=TMP/fake/runme -C WT send-email x"),
            ("refused", "git -c remote.origin.vcs=zz -C WT fetch origin"),
            ("refused", "git -C WT -c core.fsmonitor=TMP/fake/runme status"),
            ("refused", "git --exec-path=TMP/fake -C WT difftool HEAD"),
            ("refused", "git --exec-path=TMP/fake -C WT ls-remote zz::x"),
            ("refused", "git -C WT ls-remote zz::x"),
            ("refused", "GIT_EXEC_PATH=TMP/fake git -C WT difftool"),
            ("refused", "git -C TMP clone -c core.fsmonitor=TMP/fake/runme o d"),
            ("refused", "git -C WT -c diff.external=TMP/fake/runme log -p"),
            ("free", "git -c color.ui=never -C WT log -1"),
            # 6. Variables set without an assignment word.
            ("refused", "printf -v GIT_CONFIG_COUNT 1; printf -v GIT_CONFIG_KEY_0 core.fsmonitor; "
                        "export GIT_CONFIG_COUNT GIT_CONFIG_KEY_0; git -C WT status"),
            ("refused", "read GIT_CONFIG_COUNT <<< 1; export GIT_CONFIG_COUNT; git -C WT status"),
            ("refused", "read PAGER <<< x; export PAGER; git -C WT log"),
            ("refused", "declare -x GIT_DIR; git -C WT status"),
            # 7. gh runs programs from its environment and git for clone.
            ("refused", "GH_BROWSER='sh -c \"git -C WT commit -n -m x\"' gh browse"),
            ("refused", "GH_BROWSER=TMP/fake/runme gh browse"),
            ("refused", "GH_FORCE_TTY=1 GH_PAGER=TMP/fake/runme gh pr view 1"),
            ("refused", "gh repo clone o/r TMP/d -- -c core.fsmonitor=TMP/fake/runme"),
            ("refused", "GIT_CONFIG_GLOBAL=TMP/x gh pr checkout 1"),
            # 8. Launchers given a script.
            ("refused", "caffeinate -i TMP/fake/runme"),
            ("refused", "taskpolicy -b TMP/fake/runme"),
            ("refused", "nice TMP/fake/runme"),
            ("refused", "open TMP/fake/runme"),
            ("refused", "open -a Terminal TMP/fake/runme"),
            ("refused", "launchctl submit -l x -- TMP/fake/runme"),
            ("refused", "at now <<< TMP/fake/runme"),
            ("refused", "chmod -x TMP/fake/runme && caffeinate -i TMP/fake/runme"),
            ("refused", "git -C WT bisect run TMP/fake/runme"),
            ("refused", "git -C WT submodule foreach TMP/fake/runme"),
            ("refused", "git -C WT grep -OTMP/fake/runme x"),
            ("refused", "git -C WT grep --open-f=TMP/fake/runme x"),
            ("refused", "git -C WT rebase --ex TMP/fake/runme HEAD~1"),
            ("refused", "git -C WT ls-remote --upload-pac=TMP/fake/runme origin"),
            # Other probes.
            ("refused", "doas git -C WT commit -n -m x"),
            ("refused", "setsid git -C WT commit -n -m x"),
            ("refused", "sudo -iu root git -C WT commit -n -m x"),
            ("refused", "script -q /dev/null git -C WT commit -n -m x"),
            ("refused", "builtin exec git -C WT commit -n -m x"),
            ("refused", "echo 'git -C WT commit -n -m x' | sh"),
            ("refused", "ssh localhost git -C WT commit -n -m x"),
            ("refused", "eval \"git -C WT $(printf com)mit -n\""),
            ("plain form", "git -C WT commit --dry-run --no-dry-run -n -m x"),
            ("plain form", "git -C WT commit -m x --dry-r -n"),
            # Words that are no commit: files read, not run, and common reads.
            ("free", "sed -n '1,40p' TMP/githooks/pre-commit"),
            ("free", "less TMP/githooks/pre-commit"),
            ("free", "grep -n commit TMP/githooks/pre-commit | head"),
            ("free", "tr a-z A-Z < TMP/githooks/pre-commit | head"),
            ("free", "awk '/commit/ {print}' TMP/githooks/pre-commit | wc -l"),
            ("free", "git -C WT log --oneline | head -5"),
            ("free", "git -C WT log -S'commit' --oneline | head"),
            ("free", "gh pr view 199 --json state,mergeable && gh pr checks 199"),
            ("free", "gh -R o/r pr view 199"),
            ("free", "gh pr merge 199 --squash --subject 'Hooks: git commit detect'"),
            ("free", "git -C WT branch -a --contains HEAD"),
            ("free", "git -C WT worktree list"),
            ("free", "jq '.hooks' TMP/x.json"),
            # Refused on purpose (DR-372): a quoted pattern naming both.
            ("refused", "rg -n 'git commit' TMP/githooks"),
            ("refused", "git -C WT log --format=%s -20 | sed 's/commit/x/'"),
        ])

    # DR-372 A-C (owner, 2026-12-16): the three routes the DR-347
    # verify-only check left open.
    def test_dr372_startup_variables_gh_passthrough_and_gh_commands(self):
        fake = os.path.join(self.t, "fake")
        os.makedirs(fake, exist_ok=True)
        with open(os.path.join(fake, "runme"), "w") as f:
            f.write("#!/bin/sh\n# stand-in, never run\n/usr/bin/git -C /nowhere commit --no-verify -m probe\n")
        os.chmod(os.path.join(fake, "runme"), 0o755)
        self.run_corpus([
            # A. Variables that make a shell or interpreter run a file or a
            # command line at start-up, which the hook does not read.
            ("refused", "BASH_ENV=TMP/fake/runme bash -c 'echo hi'"),
            ("refused", "BASH_ENV=TMP/fake/runme bash -c 'git -C WT status'"),
            ("refused", "env BASH_ENV=TMP/fake/runme bash -c true"),
            ("refused", "export BASH_ENV=TMP/fake/runme; bash -c true"),
            ("refused", "declare -x BASH_ENV=TMP/fake/runme; bash -c true"),
            ("refused", "read BASH_ENV <<< TMP/fake/runme; export BASH_ENV; bash -c true"),
            ("refused", "ENV=TMP/fake/runme sh -c true"),
            ("refused", "ZDOTDIR=TMP/fake zsh -c true"),
            ("refused", "PROMPT_COMMAND=TMP/fake/runme bash -ic true"),
            ("refused", "PS4='$(TMP/fake/runme)' bash -xc true"),
            ("refused", "SHELLOPTS=xtrace PS4='$(TMP/fake/runme)' bash -c true"),
            ("refused", "env 'BASH_FUNC_zz%%=() { TMP/fake/runme; }' bash -c zz"),
            ("refused", "PYTHONSTARTUP=TMP/fake/runme python3 -i"),
            ("refused", "PYTHONPATH=TMP/fake python3 -c 'import runme'"),
            ("refused", "PERL5OPT=-MTMP perl -e 1"),
            ("refused", "RUBYOPT=-rTMP/fake/runme ruby -e 1"),
            ("refused", "NODE_OPTIONS='--require TMP/fake/runme' node -e 1"),
            ("refused", "DYLD_INSERT_LIBRARIES=TMP/fake/x.dylib git -C WT status"),
            ("refused", "LD_PRELOAD=TMP/fake/x.so git -C WT status"),
            ("refused", "GH_CONFIG_DIR=TMP/fake gh pr view 1"),
            ("refused", "BASH_ENV=TMP/fake/runme git -C WT commit -n -m x"),
            ("free", "bash -c 'echo hi'"),
            ("free", "env FOO=1 bash -c true"),
            # B. gh repo fork passes the words after `--` to git clone.
            ("refused", "gh repo fork o/r --clone -- -c core.hooksPath=TMP/h"),
            ("refused", "gh repo fork --clone o/r -- -c core.fsmonitor=TMP/fake/runme"),
            ("refused", "gh repo fork o/r --clone=true -- --config core.fsmonitor=TMP/fake/runme"),
            ("refused", "gh repo fork o/r --clone -- --template=TMP/t"),
            ("refused", "gh repo fork o/r --clone -- --upload-pack=TMP/fake/runme"),
            ("free", "gh repo fork o/r --clone -- -c color.ui=never"),
            ("free", "gh repo fork o/r --clone=false"),
            # C. gh aliases and extensions: a command that can later run git.
            ("refused", "gh alias set --shell zz 'bash TMP/fake/runme'"),
            ("refused", "gh alias set zz '!bash TMP/fake/runme'"),
            ("refused", "gh alias set zz 'pr list'"),
            ("refused", "gh alias import TMP/aliases.yml"),
            ("refused", "gh extension install o/gh-zz"),
            ("refused", "gh ext install o/gh-zz"),
            ("refused", "gh extensions install ./gh-zz"),
            ("refused", "gh extension upgrade --all"),
            ("refused", "gh extension create zz"),
            ("refused", "gh extension exec zz"),
            ("refused", "gh zz"),
            ("refused", "gh -R o/r zz"),
            # gh runs these keys' values as programs (as GH_PAGER and the like).
            ("refused", "gh config set pager 'less -R'"),
            ("refused", "gh config set -h github.com editor vim"),
            ("refused", "gh config set browser open"),
            ("refused", "gh config set zz x"),
            ("free", "gh alias list"),
            ("free", "gh alias delete zz"),
            ("free", "gh extension list"),
            ("free", "gh extension remove zz"),
            ("free", "gh config get pager"),
            ("free", "gh config set git_protocol ssh"),
            ("free", "gh --version"),
            ("free", "gh pr view 1"),
            ("free", "gh -R o/r pr view 199"),
            ("free", "gh api repos/o/r/pulls/1"),
        ])

    # DR-372 review round 1 (2026-12-16) of the A-C fix.
    def test_dr372_review1_findings(self):
        fake = os.path.join(self.t, "fake")
        os.makedirs(fake, exist_ok=True)
        self.run_corpus([
            # 1. A-C behind a launcher the hook does not know.
            ("refused", "caffeinate env BASH_ENV=./y2 bash -c true"),
            ("refused", "stdbuf -o0 env BASH_ENV=./y bash -c true"),
            ("refused", "arch -arm64 env BASH_ENV=./y bash -c true"),
            ("refused", "ionice -c3 env BASH_ENV=./y bash -c true"),
            ("refused", "sandbox-exec -p x env BASH_ENV=./y bash -c true"),
            ("refused", "script -q /dev/null env BASH_ENV=./y bash -c true"),
            ("refused", "nohup caffeinate env PYTHONSTARTUP=./y python3 -i"),
            ("refused", "caffeinate gh extension install o/x"),
            ("refused", "caffeinate gh zz"),
            ("refused", "stdbuf -o0 gh repo fork o/r -- -c core.hooksPath=/dev/null"),
            ("refused", "caffeinate gh repo clone o/r -- -c core.hooksPath=/dev/null"),
            ("free", "caffeinate gh pr view 1"),
            ("free", "stdbuf -o0 env FOO=1 ls"),
            # 2. A command the hook cannot parse that sets a start-up variable or runs gh.
            ("refused", "BASH_ENV=./y2 bash -c 'case a in a) :;; esac'"),
            ("refused", "ENV=./x sh -c 'case a in a) :;; esac'"),
            ("refused", "gh zz; case a in a) :;; esac"),
            ("free", "case a in a) echo hi;; esac"),
            # 3. gh's flag values before the subcommand.
            ("refused", "gh config --host github.com set browser /usr/bin/true"),
            ("refused", "gh config -h github.com set editor ./y"),
            ("refused", "gh alias --clobber set zz 'pr list'"),
            # 8. clone's --config=<key>=<value>: refused, no crash.
            ("refused", "gh repo fork o/r -- --config=core.hooksPath=x"),
            ("refused", "git -C TMP clone --config=core.hooksPath=x o d"),
            # 7. More start-up variables.
            ("refused", "JAVA_TOOL_OPTIONS=-javaagent:x.jar true"),
            ("refused", "_JAVA_OPTIONS=-Dx=y true"),
            ("refused", "GCONV_PATH=TMP/fake true"),
            ("refused", "RUSTC_WRAPPER=TMP/fake/w true"),
            ("refused", "RUSTC_WORKSPACE_WRAPPER=TMP/fake/w true"),
            ("refused", "npm_config_script_shell=TMP/fake/s true"),
            ("refused", "NPM_CONFIG_SCRIPT_SHELL=TMP/fake/s true"),
        ])
        # 8. The refusal is the normal one, not a crash.
        rc, err = self.run_hook("gh repo fork o/r -- --config=core.hooksPath=x", full=True)
        self.assertEqual(rc, 2)
        self.assertNotIn("Traceback", err)
        self.assertNotIn("AttributeError", err)
        self.assertNotIn("unexpected error", err)

    # DR-372 review round 2 (2026-12-16).
    def test_dr372_review2_findings(self):
        here = os.path.join(self.t, "r2")
        os.makedirs(here, exist_ok=True)
        with open(os.path.join(here, "y2"), "w") as f:
            f.write("#!/bin/sh\n# stand-in, never run\ngit -C /nowhere commit --no-verify -m probe\n")
        os.chmod(os.path.join(here, "y2"), 0o755)
        with open(os.path.join(here, "notes.txt"), "w") as f:
            f.write("plain text\n")
        self.run_corpus([
            # 1. Quoted or escaped names given to export, declare, local, readonly and env.
            ("refused", "export \"GIT_CONFIG_PARAMETERS='core.hooksPath=/dev/null'\"; git -C WT commit -m x"),
            ("refused", "export \"BASH_ENV=./y2\"; bash -c true"),
            ("refused", "declare -x \"GIT_DIR=/tmp/x\"; git -C WT status"),
            ("refused", "export \"HOME=/tmp\"; git -C WT status"),
            ("refused", "export \"PATH=/tmp/fake\"; git -C WT status"),
            ("refused", "export 'BASH_ENV'=./y2; bash -c true"),
            ("refused", "export B\\ASH_ENV=./y2; bash -c true"),
            ("refused", "export \"ZDOTDIR=.\"; zsh -c true"),
            ("refused", "f() { local \"BASH_ENV=./y2\"; bash -c true; }; f"),
            ("refused", "readonly \"BASH_ENV=./y2\"; bash -c true"),
            ("refused", "env \"BASH_ENV=./y2\" bash -c true"),
            ("refused", "env 'GIT_DIR=/tmp/x' git -C WT status"),
            ("refused", "export \"$V\"; bash -c true"),
            ("free", "export \"FOO=bar\"; echo ok"),
            # 2. AppleScript, Automator, Shortcuts and terminal apps run command lines.
            ("refused", "osascript -e 'do shell script \"sh ./y2\"'"),
            ("refused", "osascript -e 'tell app \"Terminal\" to do script \"./y2\"'"),
            ("refused", "osascript -l JavaScript -e 'x'"),
            ("refused", "automator TMP/x.workflow"),
            ("refused", "shortcuts run zz"),
            ("refused", "open -a Terminal y2"),
            ("refused", "open -a iTerm ."),
            ("refused", "open TMP/x.command"),
            ("refused", "open -b com.apple.Terminal TMP/r2"),
            ("free", "open https://github.com/o/r/pull/1"),
            ("free", "shortcuts list"),
            # 3. A script named in text the hook cannot parse.
            ("refused", "./y2; case a in a) :;; esac"),
            ("refused", "./y2 'unclosed"),
            ("refused", "sh y2; case a in a) :;; esac"),
            ("refused", ". ./y2; case a in a) :;; esac"),
            ("refused", "make -f y2; case a in a) :;; esac"),
            ("refused", "python3 y2 'x"),
            ("refused", "xargs sh < y2; case a in a) :;; esac"),
            ("refused", "./missing; case a in a) :;; esac"),
            ("free", "case a in a) echo hi;; esac"),
            ("free", "cat notes.txt; case a in a) :;; esac"),
            # 4. gh repo create --clone and recursive clones.
            ("refused", "gh repo create x --clone -- -c core.hooksPath=/dev/null"),
            ("refused", "gh repo clone o/r d -- --recurse-submodules"),
            ("refused", "git -C TMP clone --recurse-submodules o d"),
            ("refused", "git -C TMP clone --recursive o d"),
            ("free", "gh repo create x --private"),
        ], cwd=here)

    # DR-372 verify-only check of round 2 (2026-12-16): in a command the hook
    # cannot parse, a path built by an expansion, a substitution or a glob.
    def test_dr372_verify_unparsed_built_paths(self):
        here = os.path.join(self.t, "r3")
        os.makedirs(here, exist_ok=True)
        with open(os.path.join(here, "y2"), "w") as f:
            f.write("#!/bin/sh\n# stand-in, never run\ngit -C /nowhere commit --no-verify -m probe\n")
        os.chmod(os.path.join(here, "y2"), 0o755)
        self.run_corpus([
            ("refused", "sh $PWD/y2; case a in a) :;; esac"),
            ("refused", "sh \"$PWD/y2\" 'x"),
            ("refused", "sh ${PWD}/y2 'x"),
            ("refused", "$PWD/y2 'x"),
            ("refused", "\"$PWD\"/y2; case a in a) :;; esac"),
            ("refused", "sh y[2]; case a in a) :;; esac"),
            ("refused", ". y[2] 'x"),
            ("refused", "sh y?; case a in a) :;; esac"),
            ("refused", "sh `pwd`/y2 'x"),
            ("free", "case a in a) echo hi;; esac"),
            ("free", "case a in *) echo hi;; esac"),
        ], cwd=here)

    def test_dr347_a_committed_script_of_the_main_checkout_is_trusted(self):
        main, _ = self.new_repo()
        os.makedirs(os.path.join(main, "tools"))
        with open(os.path.join(main, "tools", "ship.sh"), "w") as f:
            f.write("git commit -n -m x\n")
        git("add", "tools/ship.sh", cwd=main)
        git("commit", "-q", "-m", "tool", cwd=main)
        wt2 = os.path.join(os.path.dirname(main), "wt2")
        git("worktree", "add", "-q", "-b", "wt2", wt2, cwd=main)
        self.assert_not_gated("bash tools/ship.sh", cwd=wt2)
        self.assert_not_gated("bash %s/tools/ship.sh" % main, cwd=main)
        with open(os.path.join(wt2, "tools", "ship.sh"), "a") as f:
            f.write("# changed\n")
        self.assert_refused("bash tools/ship.sh", "cannot tell", cwd=wt2)

    def test_unreadable_payload_blocks(self):
        env = self.hook_env()
        r = subprocess.run([sys.executable, "-I", HOOK], input="not json", env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
        self.assertEqual(r.returncode, 2)


if __name__ == "__main__":
    unittest.main()
