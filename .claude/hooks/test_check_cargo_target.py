# Run with: python3 -I .claude/hooks/test_check_cargo_target.py
# Runs check_cargo_target.py as a subprocess; only git is used, never cargo.
#
# Owner, 2026-12-15: each linked worktree builds into its own dir,
# <base>/<worktree folder name>, the base named in .claude/worktree-target-dir
# (`~/cargo-target`); never another worktree's dir, the base itself, the old
# shared worktree dir (agentic-worktrees) or the main checkout's dir.
import json
import shlex
import os
import shutil
import subprocess
import sys
import tempfile
import time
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

    def own(self, name):
        return os.path.join(self.home, "cargo-target", name)

    def run_hook(self, command, cwd=None, project=None, target=SHARED, home=None, hook=HOOK, full=False,
                 path=None, extra=None):
        env = {k: v for k, v in os.environ.items() if k not in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR")}
        env.update(extra or {})
        env["HOME"] = home or self.home
        if path:
            env["PATH"] = path
        if target:
            env["CARGO_TARGET_DIR"] = target
        env["CLAUDE_PROJECT_DIR"] = project or self.main
        p = {"cwd": cwd or self.main, "tool_input": {"command": command}}
        r = subprocess.run([sys.executable, "-I", hook], input=json.dumps(p),
                           env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
        return (r.returncode, r.stderr) if full else r.returncode

    def blocked_for(self, why, command, **kw):
        rc, err = self.run_hook(command, full=True, **kw)
        self.assertEqual(rc, 2, "%s: %s" % (command, err))
        self.assertIn(why, err, command)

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
                        "CARGO_TARGET_DIR=%s rustc --version" % self.own(name)):
                code = self.run_hook(cmd, cwd=wt)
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
        # Each name maps to no usable dir, so a build there is blocked even
        # with its would-be dir, for the name's own reason.
        for name, why in ((".hidden", "unsafe"), ("a b", "unsafe"), ("w\u00e9", "unsafe"), ("x;y", "unsafe"),
                          ("agentic-worktrees", "ignoring case"), ("agentic-manager", "ignoring case"),
                          ("Agentic-Manager", "ignoring case"), ("AGENTIC-WORKTREES", "ignoring case"),
                          ("x.lock", ".lock"), ("Y.LOCK", ".lock")):
            # Its own parent: APFS would take Agentic-Manager for agentic-manager.
            wt = self.add_worktree(os.path.join(self.t, "odd", str(abs(hash(name))), name))
            self.blocked_for(why, "CARGO_TARGET_DIR=%s cargo test" % shlex.quote(self.own(name)), cwd=wt)

    def test_a_symlinked_worktree_dir_is_blocked(self):
        # The link points at an ordinary folder: only the link check blocks it.
        home = os.path.join(self.t, "home-link")
        os.makedirs(os.path.join(self.t, "plain-target"), exist_ok=True)
        os.makedirs(os.path.join(home, "cargo-target"), exist_ok=True)
        link = os.path.join(home, "cargo-target", "wt")
        if not os.path.lexists(link):
            os.symlink(os.path.join(self.t, "plain-target"), link)
        self.blocked_for("symbolic link", "CARGO_TARGET_DIR=~/cargo-target/wt cargo test", cwd=self.wt, home=home)

    def test_a_symlink_at_the_top_of_the_worktree_dir_is_blocked(self):
        home = os.path.join(self.t, "home-inner-link")
        own = os.path.join(home, "cargo-target", "wt")
        os.makedirs(own, exist_ok=True)
        os.makedirs(os.path.join(self.t, "plain-target-2"), exist_ok=True)
        if not os.path.lexists(os.path.join(own, "debug")):
            os.symlink(os.path.join(self.t, "plain-target-2"), os.path.join(own, "debug"))
        self.blocked_for("symbolic link", "CARGO_TARGET_DIR=~/cargo-target/wt cargo test", cwd=self.wt, home=home)

    def test_a_worktree_dir_that_is_a_file_is_blocked(self):
        home = os.path.join(self.t, "home-file")
        os.makedirs(os.path.join(home, "cargo-target"), exist_ok=True)
        with open(os.path.join(home, "cargo-target", "wt"), "w") as f:
            f.write("x")
        self.blocked_for("not a folder", "CARGO_TARGET_DIR=~/cargo-target/wt cargo test", cwd=self.wt, home=home)

    def test_two_worktrees_with_one_folder_name_are_blocked(self):
        # APFS ignores case, so Bar and bar are one folder name too.
        for a, b in (("wts/foo", "other/foo"), ("x/Bar", "y/bar")):
            first = self.add_worktree(os.path.join(self.t, "same", a))
            second = self.add_worktree(os.path.join(self.t, "same", b))
            for wt in (first, second):
                own = self.own(os.path.basename(wt))
                self.blocked_for("another worktree", "CARGO_TARGET_DIR=%s cargo test" % own, cwd=wt)

    def test_case_spellings_of_a_shared_or_worktree_dir_are_blocked_in_a_copy(self):
        # APFS: ~/CARGO-TARGET/AGENTIC-MANAGER is the main checkout's dir.
        for target in ("~/CARGO-TARGET/AGENTIC-MANAGER", "~/Cargo-Target/Agentic-Worktrees", "~/CARGO-TARGET/wt",
                       "~/Cargo-Target", "~/library/caches/agentic-manager/TARGET"):
            cmd = "CARGO_TARGET_DIR=%s cargo test" % target
            self.assertEqual(self.run_hook(cmd, cwd=self.copy), 2, cmd)

    def test_case_spellings_of_shared_dirs_are_blocked_in_a_worktree(self):
        for target in ("~/CARGO-TARGET/AGENTIC-MANAGER", "~/cargo-target/Agentic-Worktrees", "~/CARGO-TARGET",
                       "~/cargo-target/ALPHA"):
            cmd = "CARGO_TARGET_DIR=%s cargo test" % target
            self.assertEqual(self.run_hook(cmd, cwd=self.wt), 2, cmd)
        # APFS: another spelling of the worktree's own dir is that dir.
        for target in ("~/CARGO-TARGET/wt", "~/Cargo-Target/WT"):
            cmd = "CARGO_TARGET_DIR=%s cargo test" % target
            self.assertEqual(self.run_hook(cmd, cwd=self.wt), 0, cmd)

    # Round 2 (5): a session that exports the worktree's own dir, as
    # AGENTS.md says, builds there; it is shared only for others.
    def test_an_inherited_own_dir_is_allowed(self):
        own = self.own("wt")
        self.assertEqual(self.run_hook("CARGO_TARGET_DIR=%s cargo build" % own, cwd=self.wt, target=own), 0)
        self.assertEqual(self.run_hook("cargo build", cwd=self.wt, target=own), 0)
        self.assertEqual(self.run_hook("cargo build", cwd=self.alpha, target=own), 2)
        self.assertEqual(self.run_hook("cargo build", cwd=self.copy, target=own), 2)
        self.assertEqual(self.run_hook("cargo build", target=own), 0)

    # Round 2 (4): a folder that does not exist yet is not judged by its parent.
    def test_a_worktree_made_in_the_same_command_needs_its_own_dir(self):
        new = os.path.join(self.main, ".claude", "worktrees", "newone")
        made = "git worktree add %s && cd %s && " % (new, new)
        self.assertEqual(self.run_hook(made + "cargo build"), 2)
        self.assertEqual(self.run_hook(made + "CARGO_TARGET_DIR=~/cargo-target/agentic-worktrees cargo build"), 2)
        self.assertEqual(self.run_hook(made + "cargo build --manifest-path %s/Cargo.toml" % new), 2)
        self.assertEqual(self.run_hook(made + "CARGO_TARGET_DIR=~/cargo-target/newone cargo build"), 0)
        bad = os.path.join(self.main, ".claude", "worktrees", "x.lock")
        self.assertEqual(self.run_hook("cd %s && CARGO_TARGET_DIR=~/cargo-target/x.lock cargo build" % bad), 2)
        twin = os.path.join(self.main, "elsewhere", "alpha")
        self.assertEqual(self.run_hook("cd %s && CARGO_TARGET_DIR=~/cargo-target/alpha cargo build" % twin), 2)

    # Verify check (4a): a folder already inside main's .claude/worktrees that
    # git does not list as a worktree is not the main checkout.
    def test_an_unlisted_folder_in_the_worktrees_folder_is_not_main(self):
        q = os.path.join(self.main, ".claude", "worktrees", "q")
        os.makedirs(os.path.join(q, "sub"), exist_ok=True)
        made = "git worktree add %s && cd %s && " % (q, q)
        self.assertEqual(self.run_hook(made + "cargo build"), 2)
        self.assertEqual(self.run_hook("cd %s/sub && cargo build" % q), 2)
        self.assertEqual(self.run_hook("cargo build --manifest-path %s/Cargo.toml" % q), 2)
        self.assertEqual(self.run_hook("just -d %s check" % q), 2)
        self.assertEqual(self.run_hook(made + "CARGO_TARGET_DIR=~/cargo-target/q cargo build"), 0)
        self.assertEqual(self.run_hook("cd %s/sub && CARGO_TARGET_DIR=~/cargo-target/q cargo build" % q), 0)
        self.assertEqual(self.run_hook("cd %s/sub && CARGO_TARGET_DIR=~/cargo-target/sub cargo build" % q), 2)
        # The rest of the main checkout is still the main checkout.
        self.assertEqual(self.run_hook("cd %s/.claude && cargo build" % self.main), 0)

    # Verify check (4b): a subfolder of a new worktree takes the worktree's name.
    def test_a_subfolder_of_a_new_worktree_takes_the_worktrees_name(self):
        new = os.path.join(self.main, ".claude", "worktrees", "fresh")
        self.assertEqual(self.run_hook("cd %s/crates/x && CARGO_TARGET_DIR=~/cargo-target/fresh cargo build" % new), 0)
        self.assertEqual(self.run_hook("cd %s/crates/x && CARGO_TARGET_DIR=~/cargo-target/x cargo build" % new), 2)
        outside = os.path.join(self.t, "made-later", "deep")
        self.assertEqual(self.run_hook("cd %s/a/b && CARGO_TARGET_DIR=~/cargo-target/made-later cargo build"
                                       % os.path.dirname(outside)), 0)
        self.assertEqual(self.run_hook("cd %s/a/b && CARGO_TARGET_DIR=~/cargo-target/b cargo build"
                                       % os.path.dirname(outside)), 2)

    # Verify check (2): macOS arch's `-arch NAME` and `-arm64`.
    def test_arch_forms_are_read(self):
        for cmd in ("arch -arch arm64 cargo build", "arch -arm64 cargo build", "arch -x86_64 -e A=b cargo build",
                    "arch -arch x86_64 -arch arm64 just check"):
            self.assertEqual(self.run_hook(cmd, cwd=self.wt), 2, cmd)
        own = self.own("wt")
        self.assertEqual(self.run_hook("arch -arch arm64 cargo build --target-dir %s" % own, cwd=self.wt), 0)

    # Verify check 2: cargo's other ways to name the build dir are not read,
    # only blocked (cargo puts the CARGO_TARGET_DIR env var before
    # build.target-dir, and the justfile exports CARGO_TARGET_DIR).
    def test_config_target_dir_and_build_target_dir_block(self):
        own = self.own("wt")
        export = "export CARGO_TARGET_DIR=%s && " % own
        for cmd in ("cargo build --config 'build.target-dir=\"%s\"'" % own,
                    "cargo build --config build.target-dir=%s" % own,
                    "cargo --config=build.target-dir=%s build" % own,
                    "cargo build --config 'build.target-dir=\"/a\\u0062\"'",
                    export + "cargo build --config 'build.target-dir=\"%s\"'" % own,
                    export + "cargo build --config other.toml",
                    export + "cargo test --config other.toml",
                    "CARGO_BUILD_TARGET_DIR=%s just check" % own,
                    "CARGO_BUILD_TARGET_DIR=%s cargo build" % own,
                    export + "CARGO_BUILD_TARGET_DIR=%s cargo build" % own,
                    export + "export CARGO_BUILD_TARGET_DIR=%s; cargo build" % own,
                    export + "CARGO_BUILD_TARGET_DIR+=/x cargo build",
                    export + "declare -x CARGO_BUILD_TARGET_DIR=/x; cargo build",
                    export + "typeset -x CARGO_BUILD_TARGET_DIR=/x; cargo build",
                    export + "printf -v CARGO_BUILD_TARGET_DIR %s /x; cargo build",
                    export + "read CARGO_BUILD_TARGET_DIR < f; cargo build",
                    export + "env CARGO_BUILD_TARGET_DIR=/x cargo build",
                    export + "arch -e CARGO_BUILD_TARGET_DIR=/x cargo build"):
            for cwd in (self.wt, self.copy):
                self.assertEqual(self.run_hook(cmd, cwd=cwd), 2, "%s in %s" % (cmd, cwd))
        # Inherited from the session.
        rc = self.run_hook(export + "cargo build", cwd=self.wt, extra={"CARGO_BUILD_TARGET_DIR": own})
        self.assertEqual(rc, 2)
        # What stays allowed.
        for cmd in (export + "cargo build --config build.jobs=4",
                    export + "cargo deny --config deny.toml check",
                    export + "unset CARGO_BUILD_TARGET_DIR; cargo build"):
            self.assertEqual(self.run_hook(cmd, cwd=self.wt), 0, cmd)
        self.assertEqual(self.run_hook("cargo build --config build.target-dir=/x"), 0)
        self.assertEqual(self.run_hook("CARGO_BUILD_TARGET_DIR=/x cargo build"), 0)

    # Verify check 2: arch and sudo change the environment too.
    def test_arch_and_sudo_environment_forms(self):
        export = "export CARGO_TARGET_DIR=%s && " % self.own("wt")
        for cmd in ("arch -e CARGO_TARGET_DIR=/x cargo build",
                    "arch -d CARGO_TARGET_DIR cargo build",
                    "arch -c cargo build",
                    "arch -c -arm64 cargo build",
                    "sudo CARGO_TARGET_DIR=/x cargo build",
                    "sudo cargo build"):
            self.assertEqual(self.run_hook(export + cmd, cwd=self.wt), 2, cmd)
        own = self.own("wt")
        for cmd in ("arch -e CARGO_TARGET_DIR=%s cargo build" % own,
                    "sudo CARGO_TARGET_DIR=%s cargo build" % own,
                    "arch -arm64 cargo build"):
            self.assertEqual(self.run_hook(export + cmd, cwd=self.wt), 0, cmd)

    # Round 2 (2): the wrappers the commit hook knows, and a few more.
    def test_more_wrappers_are_read(self):
        for cmd in ("timeout 60 cargo build", "timeout -s KILL 60 cargo build", "caffeinate -i cargo build",
                    "caffeinate -t 5 cargo build", "arch -arm64 cargo build", "rustup run stable cargo build",
                    "find . -maxdepth 0 -exec cargo build \\;", "env -S 'cargo build'",
                    "bash -o pipefail -c 'cargo build'", "sh +o errexit -c 'cargo build'"):
            self.assertEqual(self.run_hook(cmd, cwd=self.wt), 2, cmd)
        own = self.own("wt")
        for cmd in ("timeout 60 cargo build --target-dir %s" % own, "caffeinate -i cargo build --target-dir %s" % own,
                    "rustup run stable cargo build --target-dir %s" % own):
            self.assertEqual(self.run_hook(cmd, cwd=self.wt), 0, cmd)

    # Round 2 (9): without git, a worktree cannot be told apart: blocked.
    def test_no_git_blocks(self):
        empty = os.path.join(self.t, "no-git-bin")
        os.makedirs(empty, exist_ok=True)
        for wt, name in ((self.alpha, "alpha"), (self.wt, "wt")):
            rc, err = self.run_hook("CARGO_TARGET_DIR=~/cargo-target/%s cargo build" % name, cwd=wt, full=True,
                                    path=empty)
            self.assertEqual(rc, 2, err)
            self.assertIn("git", err)

    # Round 2 (3): assignment forms the hook cannot follow block the build.
    def test_unreadable_assignments_block(self):
        own = "export CARGO_TARGET_DIR=~/cargo-target/wt; "
        for cmd in ("CARGO_TARGET_DIR+=/x; cargo build",
                    "CARGO_TARGET_DIR+=/x cargo build",
                    "export CARGO_TARGET_DIR+=/x && cargo build",
                    "declare -x CARGO_TARGET_DIR=/elsewhere; cargo build",
                    "typeset -x CARGO_TARGET_DIR=/elsewhere; cargo build",
                    "local CARGO_TARGET_DIR=/elsewhere; cargo build",
                    "readonly CARGO_TARGET_DIR=/elsewhere; cargo build",
                    "printf -v CARGO_TARGET_DIR %s /elsewhere; cargo build",
                    "read CARGO_TARGET_DIR < f; cargo build"):
            self.assertEqual(self.run_hook(own + cmd, cwd=self.wt), 2, cmd)
            self.assertEqual(self.run_hook(own + cmd, cwd=self.copy), 2, cmd)

    # Round 2 (1): just's path forms run another folder's justfile.
    def test_just_path_forms_are_judged_where_they_build(self):
        rel = os.path.relpath(self.alpha, self.main)
        for cmd in ("just %s/check" % rel, "just %s/" % rel, "just -f%s/justfile check" % self.alpha,
                    "just -d%s check" % self.alpha, "just --justfile=%s/justfile check" % self.alpha,
                    "just --working-directory=%s check" % self.alpha):
            self.assertEqual(self.run_hook(cmd), 2, cmd)
            self.assertEqual(self.run_hook("CARGO_TARGET_DIR=~/cargo-target/alpha " + cmd), 0, cmd)

    # M3: shell forms the parser now reads.
    def test_compound_and_wrapper_forms_are_judged(self):
        own = "CARGO_TARGET_DIR=~/cargo-target/wt"
        for cmd in ("if true; then cargo test; fi",
                    "for x in 1; do cargo test; done",
                    "while false; do :; done; until true; do cargo test; done",
                    "if false; then :; else cargo test; fi",
                    "if false; then :; elif true; then just check; fi",
                    "nice -n 5 cargo test",
                    "export %s && env -u CARGO_TARGET_DIR just check" % own,
                    "export %s && env -i PATH=/usr/bin just check" % own,
                    "env -i PATH=/usr/bin just check",
                    "bash -lc 'cargo test'",
                    "sh -ec 'cargo test'"):
            self.assertEqual(self.run_hook(cmd, cwd=self.wt), 2, cmd)
        for cmd in ("if true; then %s cargo test; fi" % own,
                    "for x in 1; do %s cargo test; done" % own,
                    "nice -n 5 cargo test --target-dir %s" % self.own("wt"),
                    "env -i PATH=/usr/bin %s just check" % own,
                    "bash -lc '%s cargo test'" % own):
            self.assertEqual(self.run_hook(cmd, cwd=self.wt), 0, cmd)

    # M2: the hook has its own deadline, after which it blocks, and reads git
    # once per folder, not once per command.
    def fake_git(self, name, body):
        folder = os.path.join(self.t, "fake-git-" + name)
        os.makedirs(folder, exist_ok=True)
        path = os.path.join(folder, "git")
        with open(path, "w") as f:
            f.write("#!/bin/sh\n" + body)
        os.chmod(path, 0o755)
        return folder + os.pathsep + os.environ.get("PATH", "/usr/bin:/bin")

    def test_the_hook_blocks_past_its_own_deadline(self):
        with open(HOOK) as f:
            text = f.read()
        self.assertIn("signal.alarm(DEADLINE)", text)
        deadline = [line for line in text.splitlines() if line.startswith("DEADLINE = ")]
        self.assertEqual(len(deadline), 1)
        self.assertLessEqual(int(deadline[0].split("=")[1]), 20, "well under the 30 s hook timeout")
        root = os.path.join(self.t, "tree-deadline", ".claude", "hooks")
        os.makedirs(root, exist_ok=True)
        hook = os.path.join(root, "check_cargo_target.py")
        with open(hook, "w") as f:
            f.write(text.replace(deadline[0], "DEADLINE = 1"))
        with open(os.path.join(os.path.dirname(root), "worktree-target-dir"), "w") as f:
            f.write("~/cargo-target\n")
        path = self.fake_git("slow", 'sleep 5\nexec "%s" "$@"\n' % shutil.which("git"))
        start = time.monotonic()
        rc, err = self.run_hook("CARGO_TARGET_DIR=~/cargo-target/wt cargo test", cwd=self.wt, hook=hook, full=True,
                                path=path)
        self.assertEqual(rc, 2, err)
        self.assertIn("time", err)
        self.assertLess(time.monotonic() - start, 5)

    def test_git_is_read_once_per_folder(self):
        log = os.path.join(self.t, "git-calls.log")
        path = self.fake_git("count", 'echo x >> "%s"\nexec "%s" "$@"\n' % (log, shutil.which("git")))
        one = "cd %s && CARGO_TARGET_DIR=~/cargo-target/alpha cargo test" % self.alpha
        rc, err = self.run_hook("; ".join([one] * 300), full=True, path=path)
        self.assertEqual(rc, 0, err)
        with open(log) as f:
            self.assertLessEqual(len(f.read().splitlines()), 10)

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
