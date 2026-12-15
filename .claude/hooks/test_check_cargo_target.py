# Run with: python3 -I .claude/hooks/test_check_cargo_target.py
# Runs check_cargo_target.py as a subprocess; only git is used, never cargo.
#
# Owner, 2026-12-15: each linked worktree builds into its own dir,
# <base>/<worktree folder name>, the base named in .claude/worktree-target-dir
# (`~/cargo-target`); never another worktree's dir, the base itself, the old
# shared worktree dir (agentic-worktrees) or the main checkout's dir.
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HOOK = os.path.join(os.path.dirname(os.path.abspath(__file__)), "check_cargo_target.py")
CONFIG = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "worktree-target-dir")
SHARED = "/shared-target/agentic-manager"


def git(*args, cwd):
    subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args], cwd=cwd,
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


class Hook(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        t = os.path.realpath(cls.tmp.name)
        cls.t = t
        cls.main = os.path.join(t, "main")
        cls.wt = os.path.join(t, "wt")
        cls.copy = os.path.join(t, "scratch-copy")
        cls.home = os.path.join(t, "home")
        os.makedirs(cls.main)
        os.makedirs(cls.copy)
        os.makedirs(cls.home)
        git("init", "-q", cwd=cls.main)
        git("commit", "-q", "--allow-empty", "-m", "x", cwd=cls.main)
        git("worktree", "add", "-q", "-b", "b", cls.wt, cwd=cls.main)
        # Worktrees where the manager makes them: inside the main checkout.
        cls.alpha = cls.add_worktree(os.path.join(cls.main, ".claude", "worktrees", "alpha"))
        cls.beta = cls.add_worktree(os.path.join(cls.main, ".claude", "worktrees", "beta"))

    @classmethod
    def add_worktree(cls, path):
        git("worktree", "add", "-q", "-b", "br-" + str(abs(hash(path))), path, cwd=cls.main)
        return path

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def own(self, name):
        return os.path.join(self.home, "cargo-target", name)

    def run_hook(self, command, cwd=None, project=None, target=SHARED, home=None, hook=HOOK):
        env = {k: v for k, v in os.environ.items() if k != "CARGO_TARGET_DIR"}
        env["HOME"] = home or self.home
        if target:
            env["CARGO_TARGET_DIR"] = target
        env["CLAUDE_PROJECT_DIR"] = project or self.main
        p = {"cwd": cwd or self.main, "tool_input": {"command": command}}
        r = subprocess.run([sys.executable, "-I", hook], input=json.dumps(p),
                           env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
        return r.returncode

    def hook_with_config(self, name, config):
        """A copy of the hook whose .claude/worktree-target-dir holds `config`
        (None: no file)."""
        root = os.path.join(self.t, "tree-" + name, ".claude")
        os.makedirs(os.path.join(root, "hooks"), exist_ok=True)
        hook = os.path.join(root, "hooks", "check_cargo_target.py")
        shutil.copy(HOOK, hook)
        conf = os.path.join(root, "worktree-target-dir")
        if os.path.lexists(conf):
            os.remove(conf)
        if config is not None:
            with open(conf, "w") as f:
                f.write(config)
        return hook

    def test_main_checkout_allowed(self):
        self.assertEqual(self.run_hook("cargo test"), 0)
        self.assertEqual(self.run_hook("just check"), 0)

    def test_cd_to_copy_blocked(self):
        self.assertEqual(self.run_hook("cd %s && cargo test" % self.copy), 2)
        self.assertEqual(self.run_hook("cargo nextest run", cwd=self.copy), 2)

    def test_own_target_allowed_in_a_copy(self):
        self.assertEqual(self.run_hook("cd %s && CARGO_TARGET_DIR=%s/target cargo test" % (self.copy, self.copy)), 0)
        self.assertEqual(self.run_hook("cd %s && export CARGO_TARGET_DIR=$PWD/target && cargo test" % self.copy), 0)
        self.assertEqual(self.run_hook("cargo test --target-dir t", cwd=self.copy), 0)

    def test_a_copy_never_uses_a_worktree_dir_the_base_or_the_old_shared_dir(self):
        for target in ("~/cargo-target/wt", "~/cargo-target/alpha", "~/cargo-target", "$HOME/cargo-target/",
                       "~/cargo-target/agentic-worktrees", self.own("beta")):
            cmd = "CARGO_TARGET_DIR=%s cargo test" % target
            self.assertEqual(self.run_hook(cmd, cwd=self.copy), 2, cmd)

    def test_unset_target_counts_as_shared(self):
        self.assertEqual(self.run_hook("cargo test", cwd=self.copy, target=None), 2)
        self.assertEqual(self.run_hook("cargo test", cwd=self.wt, target=None), 2)
        self.assertEqual(self.run_hook("cargo test", cwd=self.alpha, target=None), 2)

    def test_linked_worktree_blocked_without_its_own_dir(self):
        self.assertEqual(self.run_hook("just check", cwd=self.wt), 2)
        # A folder inside the worktree is not its dir: never inside the repo.
        self.assertEqual(self.run_hook("CARGO_TARGET_DIR=%s/target just check" % self.wt, cwd=self.wt), 2)
        self.assertEqual(self.run_hook("cargo test --target-dir t", cwd=self.wt), 2)

    def test_each_worktree_builds_into_its_own_dir(self):
        for wt, name in ((self.wt, "wt"), (self.alpha, "alpha"), (self.beta, "beta")):
            for cmd in ("CARGO_TARGET_DIR=~/cargo-target/%s just check" % name,
                        "CARGO_TARGET_DIR=%s cargo nextest run" % self.own(name),
                        "CARGO_TARGET_DIR=%s/ cargo nextest run" % self.own(name),
                        "export CARGO_TARGET_DIR=$HOME/cargo-target/%s && cargo test" % name,
                        "export CARGO_TARGET_DIR=${HOME}/cargo-target/%s && cargo test" % name,
                        "cargo test --target-dir %s" % self.own(name),
                        "rustc --version"):
                code = self.run_hook(cmd, cwd=wt, target=self.own(name) if cmd.startswith("rustc") else SHARED)
                self.assertEqual(code, 0, "%s in %s" % (cmd, name))

    def test_a_worktree_inside_the_main_checkout_is_judged_as_a_worktree(self):
        # The manager's worktrees sit under <main>/.claude/worktrees/: inside
        # the main checkout's folder, but they still need their own dir.
        self.assertEqual(self.run_hook("cargo test", cwd=self.alpha), 2)
        self.assertEqual(self.run_hook("cd %s && cargo test" % self.alpha), 2)
        self.assertEqual(self.run_hook("cargo test --manifest-path %s/Cargo.toml" % self.alpha), 2)
        self.assertEqual(self.run_hook("just --working-directory %s check" % self.alpha), 2)
        self.assertEqual(self.run_hook("cd %s && CARGO_TARGET_DIR=~/cargo-target/alpha cargo test" % self.alpha), 0)

    def test_another_worktrees_dir_is_blocked(self):
        for wt, other in ((self.alpha, "beta"), (self.beta, "alpha"), (self.wt, "alpha"), (self.alpha, "wt")):
            for cmd in ("CARGO_TARGET_DIR=~/cargo-target/%s cargo test" % other,
                        "cargo test --target-dir %s" % self.own(other)):
                self.assertEqual(self.run_hook(cmd, cwd=wt), 2, "%s in %s" % (cmd, wt))
            self.assertEqual(self.run_hook("cargo test", cwd=wt, target=self.own(other)), 2)

    def test_the_base_dir_is_blocked_in_a_worktree(self):
        for cmd in ("CARGO_TARGET_DIR=~/cargo-target just check",
                    "CARGO_TARGET_DIR=$HOME/cargo-target/ just check",
                    "CARGO_TARGET_DIR=%s cargo test" % os.path.join(self.home, "cargo-target")):
            self.assertEqual(self.run_hook(cmd, cwd=self.wt), 2, cmd)
            self.assertEqual(self.run_hook(cmd, cwd=self.alpha), 2, cmd)

    def test_the_old_shared_worktree_dir_is_blocked_in_a_worktree(self):
        for cmd in ("CARGO_TARGET_DIR=~/cargo-target/agentic-worktrees just check",
                    "export CARGO_TARGET_DIR=$HOME/cargo-target/agentic-worktrees && cargo test",
                    "cargo test --target-dir %s" % self.own("agentic-worktrees")):
            self.assertEqual(self.run_hook(cmd, cwd=self.wt), 2, cmd)
            self.assertEqual(self.run_hook(cmd, cwd=self.alpha), 2, cmd)

    def test_the_main_checkouts_dir_is_blocked_in_a_worktree(self):
        for cmd in ("CARGO_TARGET_DIR=~/cargo-target/agentic-manager just check",
                    "CARGO_TARGET_DIR=$HOME/cargo-target/agentic-manager just check",
                    "export CARGO_TARGET_DIR=${HOME}/cargo-target/agentic-manager && cargo test",
                    "CARGO_TARGET_DIR=~/Library/Caches/agentic-manager/target cargo test",
                    "CARGO_TARGET_DIR=%s cargo test" % SHARED,
                    "cargo test"):
            self.assertEqual(self.run_hook(cmd, cwd=self.wt), 2, cmd)
            self.assertEqual(self.run_hook(cmd, cwd=self.alpha), 2, cmd)

    def test_an_unresolved_folder_never_takes_a_worktree_dir(self):
        for target in ("~/cargo-target/agentic-worktrees", "~/cargo-target", "~/cargo-target/alpha"):
            cmd = "cd $WT && CARGO_TARGET_DIR=%s cargo test" % target
            self.assertEqual(self.run_hook(cmd), 2, cmd)

    def test_unsafe_worktree_names_are_blocked(self):
        # Each name maps to no usable dir, so every build there is blocked,
        # its would-be dir included.
        for name in (".hidden", "agentic-worktrees", "agentic-manager", "a b", "wé", "x;y"):
            wt = self.add_worktree(os.path.join(self.t, "odd", name))
            for target in (os.path.join(self.home, "cargo-target", name), SHARED,
                           os.path.join(self.t, "elsewhere")):
                self.assertEqual(self.run_hook("cargo test", cwd=wt, target=target), 2, "%r %s" % (name, target))

    def test_a_symlinked_worktree_dir_is_blocked(self):
        home = os.path.join(self.t, "home-link")
        os.makedirs(os.path.join(home, "cargo-target", "agentic-manager"), exist_ok=True)
        link = os.path.join(home, "cargo-target", "wt")
        if not os.path.lexists(link):
            os.symlink(os.path.join(home, "cargo-target", "agentic-manager"), link)
        self.assertEqual(self.run_hook("CARGO_TARGET_DIR=~/cargo-target/wt cargo test", cwd=self.wt, home=home), 2)

    def test_a_missing_or_odd_config_blocks_every_worktree_build(self):
        cases = (("missing", None), ("empty", ""), ("blank", "  \n\n"), ("two-lines", "~/a\n~/b\n"),
                 ("relative", "cargo-target"), ("dots", "~/x/../cargo-target"), ("root", "/"),
                 ("shared", "~/cargo-target/agentic-manager"), ("inside-shared", "~/cargo-target/agentic-manager/x"),
                 ("old", "~/cargo-target/agentic-worktrees"), ("in-repo", self.main + "/.build"),
                 ("in-worktree", self.wt + "/.build"))
        for name, config in cases:
            hook = self.hook_with_config(name, config)
            for wt, wname in ((self.wt, "wt"), (self.alpha, "alpha")):
                for target in (self.own(wname), "%s/.build/%s" % (self.main, wname),
                               "%s/.build/%s" % (self.wt, wname)):
                    cmd = "CARGO_TARGET_DIR=%s cargo test" % target
                    self.assertEqual(self.run_hook(cmd, cwd=wt, hook=hook), 2, "%s: %s in %s" % (name, cmd, wname))
            # The main checkout is not judged by the config.
            self.assertEqual(self.run_hook("cargo test", hook=hook), 0, name)

    def test_a_good_config_copy_names_the_base(self):
        base = os.path.join(self.t, "else", "targets")
        hook = self.hook_with_config("good", "  %s/  \n" % base)
        self.assertEqual(self.run_hook("CARGO_TARGET_DIR=%s/wt cargo test" % base, cwd=self.wt, hook=hook), 0)
        self.assertEqual(self.run_hook("CARGO_TARGET_DIR=%s/alpha cargo test" % base, cwd=self.wt, hook=hook), 2)
        self.assertEqual(self.run_hook("CARGO_TARGET_DIR=%s cargo test" % base, cwd=self.wt, hook=hook), 2)
        self.assertEqual(self.run_hook("CARGO_TARGET_DIR=~/cargo-target/wt cargo test", cwd=self.wt, hook=hook), 2)

    def test_the_repo_config_names_the_base(self):
        with open(CONFIG) as f:
            self.assertEqual(f.read().strip(), "~/cargo-target")

    def test_manifest_path_blocked(self):
        self.assertEqual(self.run_hook("cargo test --manifest-path %s/Cargo.toml" % self.copy), 2)
        self.assertEqual(self.run_hook("cargo -C %s test" % self.copy), 2)
        self.assertEqual(self.run_hook("just --working-directory %s check" % self.copy), 2)

    def test_unparseable_text_in_a_worktree_is_blocked(self):
        self.assertEqual(self.run_hook("CARGO_TARGET_DIR=~/cargo-target/alpha cargo test 'x", cwd=self.alpha), 2)

    def test_non_rust_allowed(self):
        self.assertEqual(self.run_hook("git status", cwd=self.copy), 0)
        self.assertEqual(self.run_hook("echo cargo test", cwd=self.copy), 0)
        self.assertEqual(self.run_hook("(cd %s && ls); cargo test" % self.copy), 0)
        self.assertEqual(self.run_hook("git status", cwd=self.alpha), 0)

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
