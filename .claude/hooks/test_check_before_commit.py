# Run with: python3 -I .claude/hooks/test_check_before_commit.py
# Runs check_before_commit.py as a subprocess with a fake `just` first on
# PATH: the fake records where it ran and with which CARGO_TARGET_DIR, and
# exits with FAKE_JUST_RC. With FAKE_LOCK set it also records whether that
# lock file is held while it runs. The git pre-commit hook is run the same
# way. "Gated" means the hook ran `just check`; only git
# is used for real (a scratch repo and worktree), never cargo.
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
BUSY = "another gate is running in the shared worktree dir; retry when it ends"
SHARED = "/shared-target/agentic-manager"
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

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def setUp(self):
        for path in (self.log, self.log + ".lock"):
            if os.path.exists(path):
                os.remove(path)

    def hook_env(self, rc=0, extra=None):
        env = {k: v for k, v in os.environ.items() if k != "CARGO_TARGET_DIR"}
        env["CARGO_TARGET_DIR"] = SHARED
        env["HOME"] = self.home
        env["CLAUDE_PROJECT_DIR"] = self.main
        env["PATH"] = self.bin + os.pathsep + env.get("PATH", "/usr/bin:/bin")
        env["FAKE_JUST_LOG"] = self.log
        env["FAKE_JUST_RC"] = str(rc)
        env["FAKE_PYTHON"] = sys.executable
        env.update(extra or {})
        return env

    def run_hook(self, tool_input, rc=0, cwd=None, hook=HOOK, full=False, extra=None):
        env = self.hook_env(rc, extra)
        if isinstance(tool_input, str):
            tool_input = {"command": tool_input}
        p = {"cwd": cwd or self.main, "tool_input": tool_input}
        r = subprocess.run([sys.executable, "-I", hook], input=json.dumps(p), env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
        return (r.returncode, r.stderr) if full else r.returncode

    def hook_with_config(self, name, config):
        """A copy of the hook in its own .claude/hooks/ whose
        .claude/worktree-target-dir holds `config` (None: no file)."""
        root = os.path.join(self.t, "hooks-" + name)
        os.makedirs(os.path.join(root, ".claude", "hooks"), exist_ok=True)
        hook = os.path.join(root, ".claude", "hooks", "check_before_commit.py")
        shutil.copy(HOOK, hook)
        if os.path.exists(GATE_LOCK):
            shutil.copy(GATE_LOCK, os.path.join(os.path.dirname(hook), "gate_lock.py"))
        conf = os.path.join(root, ".claude", "worktree-target-dir")
        if os.path.exists(conf):
            os.remove(conf)
        if config is not None:
            with open(conf, "w") as f:
                f.write(config)
        return hook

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

    def assert_gated(self, tool_input, where=None):
        self.setUp()
        self.assertEqual(self.run_hook(tool_input, rc=0), 0, tool_input)
        runs = self.gate_runs()
        self.assertEqual(len(runs), 1, "not gated: %r" % (tool_input,))
        self.assertEqual(os.path.realpath(runs[0][0]), os.path.realpath(where or self.main))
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
        self.assert_gated("git --git-dir=.git --work-tree=. commit -m y")
        self.assert_gated("git --git-dir .git commit -m y")

    def test_commit_with_dash_c_dir_gates_that_tree(self):
        self.assert_gated("git -C %s commit -m x" % self.main, where=self.main)

    def test_commit_inside_a_chain_pipe_or_lines(self):
        self.assert_gated("cargo fmt && git add -A && git commit -m x")
        self.assert_gated("cargo fmt; git commit -m x || echo failed")
        self.assert_gated("true || git commit -m x")
        self.assert_gated("cargo fmt\ngit commit -m x")
        self.assert_gated("git commit -F - <<'EOF'\nStory 3.12\nEOF")
        self.assert_gated("git commit -m x | tee out.log")

    def test_commit_in_a_subshell(self):
        self.assert_gated("(cd crates && git commit -m x)")
        self.assert_gated("echo $(git commit -m x)")
        self.assert_gated("echo `git commit -m x`")
        self.assert_gated("{ git commit -m x; }")

    def test_commit_through_a_shell_or_eval(self):
        self.assert_gated("bash -c \"git add . && git commit -m x\"")
        self.assert_gated("sh -lc 'git commit -m x'")
        self.assert_gated("zsh -c 'cd x; git -c a=b commit'")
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
        self.assert_gated("cat <<EOF\ngit commit -m x")

    def test_a_substitution_inside_double_quotes_still_runs(self):
        self.assert_gated("echo \"$(git commit -m x)\"")
        self.assert_gated("echo \"`git commit -m x`\"")
        self.assert_not_gated("echo \"$(git rev-parse HEAD)\"")

    def test_shell_options_before_dash_c(self):
        self.assert_gated("bash -o pipefail -c 'git commit -m x'")
        self.assert_gated("bash --norc -e -c 'git commit -m x'")
        self.assert_not_gated("bash -c 'gh run list --commit abc'")

    def test_unparseable_command_holding_the_words_is_gated(self):
        self.assert_gated("git commit -m \"unterminated")

    def test_no_command_field_falls_back_to_the_words(self):
        self.assert_gated({"input": "git commit -m x"})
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

    def test_the_main_checkout_keeps_the_shared_target(self):
        self.run_hook("git commit -m x")
        runs = self.gate_runs()
        self.assertEqual(runs, [(self.main, SHARED)])

    def test_the_main_checkout_ignores_a_missing_or_bad_config(self):
        for name, config in (("missing", None), ("empty", ""), ("shared", SHARED)):
            self.setUp()
            hook = self.hook_with_config("main-" + name, config)
            self.assertEqual(self.run_hook("git commit -m x", hook=hook), 0, name)
            self.assertEqual(self.gate_runs(), [(self.main, SHARED)], name)

    def assert_worktree_refused(self, name, config, why):
        self.setUp()
        hook = self.hook_with_config(name, config)
        rc, err = self.run_hook("git -C %s commit -m x" % self.wt, hook=hook, full=True)
        self.assertEqual(rc, 2, "%s: %s" % (name, err))
        self.assertEqual(self.gate_runs(), [], "%s: the gate ran anyway" % name)
        self.assertIn(why, err, name)

    def test_a_worktree_dir_equal_to_the_shared_dir_is_refused(self):
        self.assert_worktree_refused("inherited", SHARED + "\n", "shared")
        self.assert_worktree_refused("inherited-slash", SHARED + "/", "shared")
        self.assert_worktree_refused("default", "~/cargo-target/agentic-manager\n", "shared")
        self.assert_worktree_refused("default-abs", os.path.join(self.home, "cargo-target", "agentic-manager"),
                                     "shared")
        self.assert_worktree_refused("just-default", "~/Library/Caches/agentic-manager/target", "shared")
        link = os.path.join(self.t, "link-to-shared")
        if not os.path.lexists(link):
            os.symlink(SHARED, link)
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

    def test_the_main_checkout_takes_no_lock(self):
        with self.lock_held():
            self.assertEqual(self.run_hook("git commit -m x"), 0)
        self.assertEqual(self.gate_runs(), [(self.main, SHARED)])
        os.remove(self.lock_path())
        self.assertEqual(self.run_hook("git commit -m x"), 0)
        self.assertFalse(os.path.exists(self.lock_path()))

    # The git pre-commit hook, run from a copy of its tree.
    def pre_commit(self, cwd, rc=0, extra=None, helper=True):
        root = os.path.join(self.t, "git-hook" if helper else "git-hook-no-helper")
        os.makedirs(os.path.join(root, ".githooks"), exist_ok=True)
        os.makedirs(os.path.join(root, ".claude", "hooks"), exist_ok=True)
        shutil.copy(PRE_COMMIT, os.path.join(root, ".githooks", "pre-commit"))
        if helper and os.path.exists(GATE_LOCK):
            shutil.copy(GATE_LOCK, os.path.join(root, ".claude", "hooks", "gate_lock.py"))
        shutil.copy(CONFIG, os.path.join(root, ".claude", "worktree-target-dir"))
        r = subprocess.run(["/bin/sh", os.path.join(root, ".githooks", "pre-commit")], cwd=cwd,
                           env=self.hook_env(rc, extra), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                           universal_newlines=True)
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

    def test_pre_commit_in_the_main_checkout_takes_no_lock(self):
        with self.lock_held():
            rc, err = self.pre_commit(self.main)
        self.assertEqual(rc, 0, err)
        self.assertEqual(self.gate_runs(), [(self.main, SHARED)])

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

    def test_main_checkout_with_no_verify_is_gated(self):
        self.assert_gated("git commit --no-verify -m x")
        self.assert_gated("git -C %s commit -n -m x" % self.main)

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
        env = dict(os.environ, PATH=self.bin + os.pathsep + os.environ.get("PATH", ""),
                   FAKE_JUST_LOG=self.log)
        r = subprocess.run([sys.executable, "-I", HOOK], input="not json", env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
        self.assertEqual(r.returncode, 2)


if __name__ == "__main__":
    unittest.main()
