# Run with: python3 -I .claude/hooks/test_check_cargo_target.py
# Runs check_cargo_target.py as a subprocess; only git is used, never cargo.
import json
import os
import subprocess
import sys
import tempfile
import unittest

HOOK = os.path.join(os.path.dirname(os.path.abspath(__file__)), "check_cargo_target.py")
SHARED = "/shared-target/agentic-manager"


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
        cls.copy = os.path.join(t, "scratch-copy")
        os.makedirs(cls.main)
        os.makedirs(cls.copy)
        git("init", "-q", cwd=cls.main)
        git("commit", "-q", "--allow-empty", "-m", "x", cwd=cls.main)
        git("worktree", "add", "-q", "-b", "b", cls.wt, cwd=cls.main)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def run_hook(self, command, cwd=None, project=None, target=SHARED, home=None):
        env = {k: v for k, v in os.environ.items() if k != "CARGO_TARGET_DIR"}
        if home:
            env["HOME"] = home
        if target:
            env["CARGO_TARGET_DIR"] = target
        env["CLAUDE_PROJECT_DIR"] = project or self.main
        p = {"cwd": cwd or self.main, "tool_input": {"command": command}}
        r = subprocess.run([sys.executable, "-I", HOOK], input=json.dumps(p),
                           env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
        return r.returncode

    def test_main_checkout_allowed(self):
        self.assertEqual(self.run_hook("cargo test"), 0)
        self.assertEqual(self.run_hook("just check"), 0)

    def test_cd_to_copy_blocked(self):
        self.assertEqual(self.run_hook("cd %s && cargo test" % self.copy), 2)
        self.assertEqual(self.run_hook("cargo nextest run", cwd=self.copy), 2)

    def test_own_target_allowed(self):
        self.assertEqual(self.run_hook("cd %s && CARGO_TARGET_DIR=%s/target cargo test" % (self.copy, self.copy)), 0)
        self.assertEqual(self.run_hook("cd %s && export CARGO_TARGET_DIR=$PWD/target && cargo test" % self.copy), 0)
        self.assertEqual(self.run_hook("cargo test --target-dir t", cwd=self.copy), 0)

    def test_unset_target_counts_as_shared(self):
        self.assertEqual(self.run_hook("cargo test", cwd=self.copy, target=None), 2)

    def test_linked_worktree_blocked(self):
        self.assertEqual(self.run_hook("just check", cwd=self.wt), 2)
        self.assertEqual(self.run_hook("CARGO_TARGET_DIR=%s/target just check" % self.wt, cwd=self.wt), 0)

    def test_the_one_worktree_dir_is_allowed_in_a_worktree(self):
        # DR-326 (owner, 2026-12-12): builder worktrees build into
        # ~/cargo-target/agentic-worktrees, never the shared dir.
        home = os.path.join(os.path.realpath(self.tmp.name), "home")
        os.makedirs(home, exist_ok=True)
        wtd = os.path.join(home, "cargo-target", "agentic-worktrees")
        for cmd in ("CARGO_TARGET_DIR=~/cargo-target/agentic-worktrees just check",
                    "CARGO_TARGET_DIR=%s cargo nextest run" % wtd,
                    "export CARGO_TARGET_DIR=$HOME/cargo-target/agentic-worktrees && cargo test",
                    "cargo test --target-dir %s" % wtd):
            self.assertEqual(self.run_hook(cmd, cwd=self.wt, home=home), 0, cmd)

    def test_the_shared_dir_by_home_is_blocked_in_a_worktree(self):
        home = os.path.join(os.path.realpath(self.tmp.name), "home")
        os.makedirs(home, exist_ok=True)
        for cmd in ("CARGO_TARGET_DIR=~/cargo-target/agentic-manager just check",
                    "CARGO_TARGET_DIR=$HOME/cargo-target/agentic-manager just check",
                    "export CARGO_TARGET_DIR=${HOME}/cargo-target/agentic-manager && cargo test",
                    "CARGO_TARGET_DIR=%s/cargo-target/agentic-manager cargo test" % home):
            self.assertEqual(self.run_hook(cmd, cwd=self.wt, home=home), 2, cmd)

    def test_manifest_path_blocked(self):
        self.assertEqual(self.run_hook("cargo test --manifest-path %s/Cargo.toml" % self.copy), 2)
        self.assertEqual(self.run_hook("cargo -C %s test" % self.copy), 2)
        self.assertEqual(self.run_hook("just --working-directory %s check" % self.copy), 2)

    def test_non_rust_allowed(self):
        self.assertEqual(self.run_hook("git status", cwd=self.copy), 0)
        self.assertEqual(self.run_hook("echo cargo test", cwd=self.copy), 0)
        self.assertEqual(self.run_hook("(cd %s && ls); cargo test" % self.copy), 0)

    def test_commit_hook_path_unaffected(self):
        # Since the owner's 2026-12-13 rule git's pre-commit runs `just check`
        # with the worktree dir it sets itself; check_before_commit.py runs no
        # `just` at all.
        self.assertEqual(self.run_hook("git -C %s commit -m x" % self.wt), 0)
        self.assertEqual(self.run_hook('git commit -m "just cargo"', cwd=self.wt), 0)
        with open(os.path.join(os.path.dirname(HOOK), "check_before_commit.py")) as f:
            self.assertNotIn('["just", "check"]', f.read())
        root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(HOOK))))
        with open(os.path.join(root, ".githooks", "pre-commit")) as f:
            text = f.read()
        self.assertIn('CARGO_TARGET_DIR="$lock_dir"', text)
        self.assertIn('lock_dir="$wtd"', text)


if __name__ == "__main__":
    unittest.main()
