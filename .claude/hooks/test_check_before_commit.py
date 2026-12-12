# Run with: python3 -I .claude/hooks/test_check_before_commit.py
# Runs check_before_commit.py as a subprocess with a fake `just` first on
# PATH: the fake records where it ran and with which CARGO_TARGET_DIR, and
# exits with FAKE_JUST_RC. With FAKE_LOCK set it also records whether that
# lock file is held while it runs. The git pre-commit hook is run the same
# way. "Gated" means the hook ran `just check`; only git
# is used for real (a scratch repo and worktree), never cargo. Every hook runs
# from a scratch copy whose gate_lock.py reads a stubbed free disk space, so no
# test depends on this disk. A gated commit is one in the linked worktree: an
# agent's commit in the main checkout is refused (owner, 2026-12-13).
import contextlib
import fcntl
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HOOK = os.path.join(os.path.dirname(os.path.abspath(__file__)), "check_before_commit.py")
CONFIG = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "worktree-target-dir")
PRE_COMMIT = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(HOOK))), ".githooks", "pre-commit")
GATE_LOCK = os.path.join(os.path.dirname(HOOK), "gate_lock.py")
BUSY = "another gate is running in this target dir; retry when it ends"
WRAPPER = os.path.join(os.path.dirname(HOOK), "check-before-commit.sh")
JUSTFILE = os.path.join(os.path.dirname(PRE_COMMIT), "..", "justfile")
PLENTY = "10**15"
WORKTREE_DIR = "~/cargo-target/agentic-worktrees"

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
if [ -n "${FAKE_BYTES:-}" ]; then
    printf '\\377\\376 not utf-8\\n'
fi
if [ -n "${FAKE_LINGER:-}" ]; then
    sleep 20 >/dev/null 2>&1 &
    echo $! > "$FAKE_LINGER"
fi
exit "${FAKE_JUST_RC:-0}"
"""


def git(*args, cwd):
    subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args], cwd=cwd,
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


class Hook(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        t = os.path.realpath(cls.tmp.name)
        cls.main = os.path.join(t, "main")
        cls.wt = os.path.join(t, "wt")
        cls.bin = os.path.join(t, "bin")
        cls.log = os.path.join(t, "just.log")
        cls.home = os.path.join(t, "home")
        cls.t = t
        # The main checkout's shared dir, as the inherited CARGO_TARGET_DIR.
        cls.shared = os.path.join(t, "shared-target", "agentic-manager")
        os.makedirs(cls.home)
        os.makedirs(cls.main)
        os.makedirs(cls.bin)
        git("init", "-q", cwd=cls.main)
        git("commit", "-q", "--allow-empty", "-m", "x", cwd=cls.main)
        git("worktree", "add", "-q", "-b", "b", cls.wt, cwd=cls.main)
        just = os.path.join(cls.bin, "just")
        with open(just, "w") as f:
            f.write(FAKE_JUST)
        os.chmod(just, 0o755)
        with open(CONFIG) as f:
            cls.repo_config = f.read()

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def setUp(self):
        for path in (self.log, self.log + ".lock"):
            if os.path.exists(path):
                os.remove(path)

    def hook_env(self, rc=0, extra=None):
        env = {k: v for k, v in os.environ.items() if k != "CARGO_TARGET_DIR"}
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

    def run_hook(self, tool_input, rc=0, cwd=None, hook=None, full=False, extra=None, tool="Bash"):
        hook = hook or self.tree("default", self.repo_config)
        env = self.hook_env(rc, extra)
        if isinstance(tool_input, str):
            tool_input = {"command": tool_input}
        p = {"tool_name": tool, "cwd": cwd or self.wt, "tool_input": tool_input}
        r = subprocess.run([sys.executable, "-I", hook], input=json.dumps(p), env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
        return (r.returncode, r.stderr) if full else r.returncode

    def tree(self, name, config, free=PLENTY, helper=True):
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
        shutil.copy(PRE_COMMIT, os.path.join(root, ".githooks", "pre-commit"))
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

    def worktree_dir(self):
        return os.path.join(self.home, "cargo-target", "agentic-worktrees")

    def gate_runs(self):
        if not os.path.exists(self.log):
            return []
        with open(self.log) as f:
            return [tuple(line.rstrip("\n").split("|", 1)) for line in f if line.strip()]

    def assert_not_gated(self, tool_input):
        self.setUp()
        self.assertEqual(self.run_hook(tool_input, rc=1), 0, tool_input)
        self.assertEqual(self.gate_runs(), [], "gated, though no git commit runs: %r" % (tool_input,))

    def assert_refused(self, tool_input, why="worktree", cwd=None, extra=None):
        """Blocked without any build, whatever the gate would have said."""
        self.setUp()
        rc, err = self.run_hook(tool_input, cwd=cwd, full=True, extra=extra)
        self.assertEqual(rc, 2, "%r: %s" % (tool_input, err))
        self.assertEqual(self.gate_runs(), [], "built anyway: %r" % (tool_input,))
        self.assertIn(why, err, tool_input)

    def assert_gated(self, tool_input, where=None):
        self.setUp()
        self.assertEqual(self.run_hook(tool_input, rc=0), 0, tool_input)
        runs = self.gate_runs()
        self.assertEqual(len(runs), 1, "not gated: %r" % (tool_input,))
        self.assertEqual(os.path.realpath(runs[0][0]), os.path.realpath(where or self.wt))
        os.remove(self.log)
        # And a red gate blocks it.
        self.assertEqual(self.run_hook(tool_input, rc=1), 2, tool_input)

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
        self.assert_gated("GIT_AUTHOR_NAME=x FOO=1 git commit -m x")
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
            self.assert_refused(command)
        # An absolute -C places the commit whatever the shell's folder is.
        self.assert_gated("cd %s && git -C %s commit -m y" % (self.main, self.wt))

    def test_commit_with_dash_c_dir_gates_that_tree(self):
        self.assert_gated("git -C %s commit -m x" % self.wt, where=self.wt)

    def test_commit_inside_a_chain_pipe_or_lines(self):
        self.assert_gated("cargo fmt && git add -A && git commit -m x")
        self.assert_gated("cargo fmt; git commit -m x || echo failed")
        self.assert_gated("true || git commit -m x")
        self.assert_gated("cargo fmt\ngit commit -m x")
        self.assert_gated("git commit -F - <<'EOF'\nStory 3.12\nEOF")
        self.assert_gated("git commit -m x | tee out.log")

    def test_commit_in_a_subshell(self):
        self.assert_refused("(cd crates && git commit -m x)", "cannot tell")
        self.assert_gated("echo $(git commit -m x)")
        self.assert_gated("echo `git commit -m x`")
        self.assert_gated("{ git commit -m x; }")

    def test_commit_through_a_shell_or_eval(self):
        self.assert_gated("bash -c \"git add . && git commit -m x\"")
        self.assert_gated("sh -lc 'git commit -m x'")
        self.assert_gated("zsh -c 'git -c a=b commit'")
        self.assert_refused("zsh -c 'cd x; git -c a=b commit'", "cannot tell")
        self.assert_gated("eval \"git commit -m x\"")
        self.assert_gated("eval git commit -m x")
        self.assert_gated("xargs git commit -m x < /dev/null")

    def test_a_multi_line_message_is_one_commit(self):
        self.assert_gated("git commit -m \"first line\n\nCo-Authored-By: x\"")
        self.assert_gated("git commit -m \"$(cat <<'EOF'\nStory 3.12: sweep\n\nCo-Authored-By: x\nEOF\n)\"")

    def test_a_here_document_is_data_unless_a_shell_reads_it(self):
        self.assert_not_gated("gh pr create --title t --body \"$(cat <<'EOF'\nRun the git commit hook tests\nEOF\n)\"")
        self.assert_not_gated("python3 - <<'EOF'\nprint('it\\'s git commit text')\nEOF\ngit diff --stat")
        self.assert_not_gated("cat <<EOF > notes.txt\ngit commit -m x\nEOF")
        self.assert_gated("bash <<'EOF'\ngit commit -m x\nEOF")
        self.assert_gated("cat <<EOF\nnotes\nEOF\ngit commit -m x")
        # A here-document that never ends cannot be read: the words decide.
        self.assert_refused("cat <<EOF\ngit commit -m x", "cannot tell")

    def test_a_substitution_inside_double_quotes_still_runs(self):
        self.assert_gated("echo \"$(git commit -m x)\"")
        self.assert_gated("echo \"`git commit -m x`\"")
        self.assert_not_gated("echo \"$(git rev-parse HEAD)\"")

    def test_shell_options_before_dash_c(self):
        self.assert_gated("bash -o pipefail -c 'git commit -m x'")
        self.assert_gated("bash --norc -e -c 'git commit -m x'")
        self.assert_not_gated("bash -c 'gh run list --commit abc'")

    def test_unparseable_command_holding_the_words_is_refused(self):
        self.assert_refused("git commit -m \"unterminated", "cannot tell")

    def test_no_command_field_falls_back_to_the_words(self):
        self.assert_refused({"input": "git commit -m x"}, "cannot tell")
        self.assert_not_gated({"input": "ls -la"})

    # The worktree CARGO_TARGET_DIR rerouting (2026-12-01), since DR-326
    # (owner, 2026-12-12) to the one worktree dir named in
    # .claude/worktree-target-dir, never the shared dir.
    def test_the_repo_names_the_one_worktree_dir(self):
        with open(CONFIG) as f:
            self.assertEqual(f.read().strip(), WORKTREE_DIR)

    def test_a_worktree_commit_builds_into_the_shared_worktree_dir(self):
        self.run_hook("git -C %s commit -m x" % self.wt)
        runs = self.gate_runs()
        self.assertEqual(len(runs), 1)
        self.assertEqual(os.path.realpath(runs[0][0]), os.path.realpath(self.wt))
        self.assertEqual(runs[0][1], self.worktree_dir())

    # Owner, 2026-12-13: an agent never runs the gate in the main checkout.
    def test_an_agent_commit_in_the_main_checkout_is_refused(self):
        for command in ("git commit -m x", "git commit --no-verify -m x",
                        "git -C %s commit -n -m x" % self.main):
            self.assert_refused(command, cwd=self.main)
        self.assert_refused("git -C %s commit -m x" % self.main)

    def test_one_main_commit_refuses_the_whole_command_before_any_build(self):
        self.assert_refused("git -C %s commit -m a && git -C %s commit -m b" % (self.wt, self.main))

    def test_a_folder_that_is_no_checkout_is_refused(self):
        self.assert_refused("git commit -m x", cwd=self.t)

    def test_the_overnight_compound_command_builds_nothing(self):
        # A here-document write and a documents-only commit in one command
        # that the hook cannot read.
        command = ("cat > notes.md <<'END-OF-FILE'\nit's a note\nEND-OF-FILE\n"
                   "git -C %s commit --no-verify -m x" % self.wt)
        for cwd in (self.main, self.wt):
            self.assert_refused(command, "cannot tell", cwd=cwd)

    def assert_worktree_refused(self, name, config, why):
        self.setUp()
        hook = self.hook_with_config(name, config)
        rc, err = self.run_hook("git -C %s commit -m x" % self.wt, hook=hook, full=True)
        self.assertEqual(rc, 2, "%s: %s" % (name, err))
        self.assertEqual(self.gate_runs(), [], "%s: the gate ran anyway" % name)
        self.assertIn(why, err, name)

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

    def test_a_missing_empty_or_unreadable_worktree_dir_is_refused(self):
        self.assert_worktree_refused("missing", None, "cannot read")
        self.assert_worktree_refused("empty", "", "empty")
        self.assert_worktree_refused("blank", "  \n\n", "empty")
        self.assert_worktree_refused("two-lines", "/a/b\n/c/d\n", "one line")
        self.assert_worktree_refused("relative", "cargo-target/x", "absolute")
        self.assert_worktree_refused("dots", "/a/../shared-target/agentic-manager", "..")

    def test_a_good_config_copy_builds_into_it(self):
        self.setUp()
        other = os.path.join(self.t, "somewhere", "else", "wt-target")
        hook = self.hook_with_config("good", "  %s  \n" % other)
        self.assertEqual(self.run_hook("git -C %s commit -m x" % self.wt, hook=hook), 0)
        self.assertEqual([r[1] for r in self.gate_runs()], [other])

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
            rc, err = self.worktree_commit()
        self.assertEqual(rc, 2, err)
        self.assertIn(BUSY, err)
        self.assertEqual(self.gate_runs(), [])

    def test_the_lock_is_held_during_the_run_and_free_after_it(self):
        for just_rc, hook_rc in ((0, 0), (1, 2)):
            self.setUp()
            rc, err = self.worktree_commit(rc=just_rc, extra={"FAKE_LOCK": self.lock_path()})
            self.assertEqual(rc, hook_rc, err)
            self.assertEqual(self.lock_seen_by_just(), "held")
            self.assert_lock_free()

    def test_a_process_left_behind_by_the_gate_does_not_keep_the_lock(self):
        pid_file = os.path.join(self.t, "linger.pid")
        rc, err = self.worktree_commit(extra={"FAKE_LINGER": pid_file})
        with open(pid_file) as f:
            pid = int(f.read())
        try:
            self.assertEqual(rc, 0, err)
            self.assert_lock_free()
        finally:
            os.kill(pid, 9)

    def test_a_lock_that_cannot_be_made_refuses(self):
        with self.lock_path_is_a_folder():
            rc, err = self.worktree_commit()
        self.assertEqual(rc, 2, err)
        self.assertIn("cannot lock", err)
        self.assertEqual(self.gate_runs(), [])

    def test_a_missing_lock_helper_refuses(self):
        hook = self.hook_with_config("no-helper", WORKTREE_DIR)
        os.remove(os.path.join(os.path.dirname(hook), "gate_lock.py"))
        rc, err = self.worktree_commit(hook=hook)
        self.assertEqual(rc, 2, err)
        self.assertIn("cannot lock", err)
        self.assertEqual(self.gate_runs(), [])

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
        tools = os.path.join(self.t, "tools-no-python")
        if not os.path.isdir(tools):
            os.makedirs(tools)
            for name in ("git", "grep", "sed", "dirname"):
                os.symlink(shutil.which(name), os.path.join(tools, name))
            shutil.copy(os.path.join(self.bin, "just"), os.path.join(tools, "just"))
        rc, err = self.pre_commit(self.wt, extra={"PATH": tools})
        self.assertEqual(rc, 1, err)
        self.assertIn("python3", err)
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
        self.assertEqual(self.gate_runs(), [])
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

    def test_exactly_the_limit_builds(self):
        hook = self.tree("disk-ok", self.repo_config, free="50 * 10**9")
        self.assertEqual(self.run_hook("git -C %s commit -m x" % self.wt, hook=hook), 0)
        self.assertEqual(len(self.gate_runs()), 1)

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
        terminal = "mcp__terminal__run_in_terminal"
        for command in ("git commit -m x", "git commit --no-verify -m x", "git -C . commit -m x"):
            self.setUp()
            rc, err = self.run_hook(command, full=True, tool=terminal)
            self.assertEqual(rc, 2, "%r: %s" % (command, err))
            self.assertIn("cannot tell", err)
            self.assertEqual(self.gate_runs(), [])
        self.setUp()
        self.assertEqual(self.run_hook("git -C %s commit -m x" % self.wt, tool=terminal), 0)
        self.assertEqual(len(self.gate_runs()), 1)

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
        self.assert_gated("git -C %s commit -m \"Hooks: refuse `git` in main\"" % self.wt)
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
    def test_gate_output_that_is_not_utf8_blocks(self):
        for just_rc in (0, 1):
            self.setUp()
            rc, err = self.run_hook("git -C %s commit -m x" % self.wt, rc=just_rc, full=True,
                                    extra={"FAKE_BYTES": "1"})
            self.assertEqual(rc, 2, err)
            self.assertIn("UTF-8", err)

    def test_an_unexpected_exception_blocks(self):
        rc, err = self.run_hook("git -C 'a\x00b' commit -m x", full=True)
        self.assertEqual(rc, 2, err)
        self.assertEqual(self.gate_runs(), [])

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
        self.assertEqual(self.run_hook("git -C %s commit --no-verify -m x" % self.wt, hook=hook, rc=1), 0)
        self.assertEqual(self.gate_runs(), [])

    # Documents-only commits in a linked worktree with --no-verify (AGENTS.md
    # "Documents-only worktrees"): the git pre-commit hook honours the flag, so
    # this hook does too, but only when every changed path is a document.
    def dirty(self, *rel, delete=False):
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

    def test_docs_only_no_verify_in_a_worktree_is_not_gated(self):
        self.wt_case("docs/a.md", "_bmad-output/x/b.md")
        self.assert_not_gated("git -C %s commit --no-verify -m x" % self.wt)
        self.assert_not_gated("git -C %s commit -n -m x" % self.wt)

    def test_short_flag_clusters_with_n_are_no_verify(self):
        self.wt_case("docs/a.md")
        self.assert_not_gated("git -C %s commit -nm msg" % self.wt)
        self.assert_not_gated("git -C %s commit -anm msg" % self.wt)

    def test_the_message_is_not_read_as_a_flag(self):
        self.wt_case("docs/a.md")
        self.assert_gated("git -C %s commit -m -n" % self.wt, where=self.wt)
        self.assert_gated("git -C %s commit -m '--no-verify'" % self.wt, where=self.wt)

    def test_docs_only_without_no_verify_is_gated(self):
        self.wt_case("docs/a.md")
        self.assert_gated("git -C %s commit -m x" % self.wt, where=self.wt)

    def test_one_code_file_anywhere_gates(self):
        self.wt_case("docs/a.md", "crates/am-x/src/lib.rs")
        self.assert_gated("git -C %s commit --no-verify -m x" % self.wt, where=self.wt)
        self.wt_case("docs/a.md", ".claude/hooks/x.py")
        self.assert_gated("git -C %s commit --no-verify -m x" % self.wt, where=self.wt)

    def test_lookalike_prefixes_gate(self):
        self.wt_case("docs-other/a.md")
        self.assert_gated("git -C %s commit --no-verify -m x" % self.wt, where=self.wt)
        self.wt_case("_bmad-output-x/a.md")
        self.assert_gated("git -C %s commit --no-verify -m x" % self.wt, where=self.wt)

    def test_add_then_commit_in_one_command_reads_the_unstaged_state(self):
        self.wt_case("docs/a.md")
        self.assert_not_gated("git -C %s add -A && git -C %s commit --no-verify -m x" % (self.wt, self.wt))
        self.wt_case("docs/a.md", "src.rs")
        self.assert_gated("git -C %s add -A && git -C %s commit --no-verify -m x" % (self.wt, self.wt),
                          where=self.wt)

    def test_empty_status_is_gated(self):
        self.clean_wt()
        self.assert_gated("git -C %s commit --no-verify -m x" % self.wt, where=self.wt)

    def test_two_commits_one_without_no_verify_is_gated(self):
        self.wt_case("docs/a.md")
        self.assert_gated("git -C %s commit --no-verify -m a && git -C %s commit -m b" % (self.wt, self.wt),
                          where=self.wt)

    def test_tracked_docs_deleted_or_renamed_to_code_gates(self):
        self.clean_wt()
        self.dirty("docs/a.md")
        subprocess.run(["git", "-C", self.wt, "add", "docs/a.md"], check=True)
        git("commit", "-q", "-m", "d", cwd=self.wt)
        try:
            os.rename(os.path.join(self.wt, "docs/a.md"), os.path.join(self.wt, "a.md"))
            subprocess.run(["git", "-C", self.wt, "add", "-A"], check=True)
            self.assert_gated("git -C %s commit --no-verify -m x" % self.wt, where=self.wt)
        finally:
            subprocess.run(["git", "-C", self.wt, "reset", "-q", "--hard", "HEAD~1"], check=True)

    def test_odd_paths_gate(self):
        self.wt_case("docs/we ird\"q.md")
        self.assert_gated("git -C %s commit --no-verify -m x" % self.wt, where=self.wt)

    def test_a_docs_only_worktree_commit_still_builds_into_the_worktree_dir_when_gated(self):
        self.wt_case("docs/a.md")
        self.run_hook("git -C %s commit -m x" % self.wt)
        self.assertEqual(self.gate_runs()[0][1], self.worktree_dir())

    def test_unreadable_payload_blocks(self):
        env = self.hook_env()
        r = subprocess.run([sys.executable, "-I", HOOK], input="not json", env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
        self.assertEqual(r.returncode, 2)


if __name__ == "__main__":
    unittest.main()
