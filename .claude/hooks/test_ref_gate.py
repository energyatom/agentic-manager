# Tests for the ref gate (DR-376, owner-approved 2026-12-16): git's
# reference-transaction hook (.githooks/reference-transaction, which runs
# .claude/hooks/ref_gate.py as committed on local main) refuses a branch
# update unless the gate stamped that tree for that branch and parent, the
# commit is documents-only, or it is already on a local branch or origin.
# Each test drives real git in scratch repositories; a fake pre-commit stands
# in for git's pre-commit and ends, like `just check`, with `ref_gate.py stamp`.
# Run (inside the gate): just hook-tests
import json
import os
import shutil
import subprocess
import tempfile
import time
import unittest

HOOKS = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HOOKS))
STUB = ".githooks/reference-transaction"
GATE = ".claude/hooks/ref_gate.py"
FAKE_PRE_COMMIT = ("#!/bin/sh\n# Stands in for git's pre-commit: `just check` is green, then its last step.\n"
                   "unset GIT_INDEX_FILE\nexec python3 -I .claude/hooks/ref_gate.py stamp\n")
BROKEN_GATE = "raise RuntimeError('broken gate')\n"


def put(base, rel, text, mode=None):
    path = os.path.join(base, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)
    if mode is not None:
        os.chmod(path, mode)


def install(base):
    """The stub, the gate and a fake pre-commit, as the repository holds them."""
    for rel in (STUB, GATE):
        dst = os.path.join(base, rel)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        shutil.copy(os.path.join(ROOT, rel), dst)
    os.chmod(os.path.join(base, STUB), 0o755)
    put(base, ".githooks/pre-commit", FAKE_PRE_COMMIT, 0o755)


class RefGate(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.t = os.path.realpath(self.tmp.name)
        home = os.path.join(self.t, "home")
        os.makedirs(home)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        self.env.update(HOME=home, XDG_CONFIG_HOME=os.path.join(home, ".config"), GIT_CONFIG_NOSYSTEM="1",
                        GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t", GIT_COMMITTER_NAME="t",
                        GIT_COMMITTER_EMAIL="t@t")
        self.origin = os.path.join(self.t, "origin.git")
        self.seed = os.path.join(self.t, "seed")
        self.repo = os.path.join(self.t, "repo")
        self.ok("init", "-q", "--bare", "-b", "main", self.origin, cwd=self.t)
        self.ok("init", "-q", "-b", "main", self.seed, cwd=self.t)
        install(self.seed)
        put(self.seed, "src/a.txt", "one\n")
        self.ok("add", "-A", cwd=self.seed)
        self.ok("commit", "-q", "-m", "base", cwd=self.seed)
        self.ok("push", "-q", self.origin, "main", cwd=self.seed)
        self.ok("clone", "-q", self.origin, self.repo, cwd=self.t)
        # Absolute, as in the main checkout: git's receive-pack (`push .`) runs
        # hooks from the git dir, where a relative path finds none (DR-376 (f)).
        self.ok("config", "core.hooksPath", os.path.join(self.repo, ".githooks"))
        # Creating a branch at origin/main is allowed by the installed hook.
        self.ok("switch", "-q", "-c", "story/x")

    def tearDown(self):
        self.tmp.cleanup()

    # -- helpers ---------------------------------------------------------

    def git(self, *args, cwd=None, env=None, input=None):
        return subprocess.run(["git", *args], cwd=cwd or self.repo, env=env or self.env, input=input,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

    def ok(self, *args, **kw):
        p = self.git(*args, **kw)
        self.assertEqual(p.returncode, 0, "git %s failed:\n%s%s" % (" ".join(args), p.stdout, p.stderr))
        return p.stdout.strip()

    def rev(self, ref, cwd=None):
        p = self.git("rev-parse", "-q", "--verify", ref, cwd=cwd)
        return p.stdout.strip() if p.returncode == 0 else None

    def refused(self, *args, ref, cwd=None, env=None):
        before = self.rev(ref, cwd=cwd)
        p = self.git(*args, cwd=cwd, env=env)
        self.assertNotEqual(p.returncode, 0, "git %s was accepted:\n%s%s" % (" ".join(args), p.stdout, p.stderr))
        self.assertIn("ref gate", p.stderr, "git %s failed for another reason:\n%s" % (" ".join(args), p.stderr))
        self.assertEqual(self.rev(ref, cwd=cwd), before, "git %s moved %s" % (" ".join(args), ref))
        return p.stderr

    def change(self, text, rel="src/a.txt", cwd=None):
        put(cwd or self.repo, rel, text)
        self.ok("add", "-A", cwd=cwd)

    def stamp(self, cwd=None):
        env = {k: v for k, v in self.env.items() if k != "GIT_INDEX_FILE"}
        p = subprocess.run(["python3", "-I", GATE, "stamp"], cwd=cwd or self.repo, env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)

    def ungated(self, text="ungated\n", parent="HEAD"):
        """A commit object made from the staged tree with no gate (commit-tree)."""
        self.change(text)
        tree = self.ok("write-tree")
        return self.ok("commit-tree", tree, "-p", parent, "-m", "ungated")

    def advance_origin(self, rel="src/b.txt", text="b\n"):
        put(self.seed, rel, text)
        self.ok("add", "-A", cwd=self.seed)
        self.ok("commit", "-q", "-m", "more", cwd=self.seed)
        self.ok("push", "-q", self.origin, "main", cwd=self.seed)

    def stamp_files(self):
        d = os.path.join(self.repo, ".git", "am-ref-gate")
        return [os.path.join(d, n) for n in sorted(os.listdir(d)) if n.endswith(".json")] if os.path.isdir(d) else []

    # -- commits ---------------------------------------------------------

    def test_a_commit_through_the_gate_is_accepted(self):
        before = self.rev("refs/heads/story/x")
        self.change("two\n")
        self.ok("commit", "-q", "-m", "two")
        self.assertNotEqual(self.rev("refs/heads/story/x"), before)
        self.assertEqual(self.stamp_files(), [], "the stamp is used up by the commit")

    def test_commit_no_verify_skips_pre_commit_and_is_refused(self):
        self.change("two\n")
        self.refused("commit", "-q", "--no-verify", "-m", "two", ref="refs/heads/story/x")
        self.refused("commit", "-q", "-n", "-m", "two", ref="refs/heads/story/x")

    def test_a_commit_whose_tree_is_not_the_one_tested_is_refused(self):
        # The gate tests the working tree; a part-staged commit is another tree.
        put(self.repo, "src/a.txt", "two\n")
        put(self.repo, "src/c.txt", "c\n")
        self.ok("add", "src/a.txt")
        self.refused("commit", "-q", "-m", "part", ref="refs/heads/story/x")

    def test_amend_through_the_gate_is_accepted_and_without_it_refused(self):
        self.change("two\n")
        self.ok("commit", "-q", "-m", "two")
        self.change("three\n")
        first = self.rev("refs/heads/story/x")
        self.ok("commit", "-q", "--amend", "-m", "three")
        self.assertNotEqual(self.rev("refs/heads/story/x"), first)
        self.change("four\n")
        self.refused("commit", "-q", "--amend", "--no-verify", "-m", "four", ref="refs/heads/story/x")

    def test_documents_only_no_verify_commit_is_accepted(self):
        self.change("note\n", rel="docs/note.md")
        self.ok("commit", "-q", "--no-verify", "-m", "docs")
        self.change("plan\n", rel="_bmad-output/plan.md")
        self.ok("commit", "-q", "--no-verify", "-m", "plan")
        put(self.repo, "docs/note.md", "note 2\n")
        self.change("code\n")
        self.refused("commit", "-q", "--no-verify", "-m", "mixed", ref="refs/heads/story/x")
        # Not a documents-only path, though it starts with the same letters.
        self.ok("reset", "-q", "--hard")
        self.change("x\n", rel="docsy/x.md")
        self.refused("commit", "-q", "--no-verify", "-m", "docsy", ref="refs/heads/story/x")

    # -- stamps ----------------------------------------------------------

    def test_update_ref_without_a_stamp_is_refused(self):
        new = self.ungated()
        self.refused("update-ref", "refs/heads/story/x", new, ref="refs/heads/story/x")
        self.refused("update-ref", "refs/heads/other", new, ref="refs/heads/other")
        self.refused("branch", "other", new, ref="refs/heads/other")
        self.refused("reset", "-q", "--hard", new, ref="refs/heads/story/x")
        self.refused("push", "-q", ".", new + ":refs/heads/other", ref="refs/heads/other")

    def test_a_stamp_is_accepted_once_and_a_replay_is_refused(self):
        self.change("two\n")
        self.stamp()
        head = self.rev("HEAD")
        new = self.ok("commit-tree", self.ok("write-tree"), "-p", head, "-m", "stamped")
        self.ok("update-ref", "refs/heads/story/x", new, head)
        self.assertEqual(self.rev("refs/heads/story/x"), new)
        # Back to the parent: it is on the branch, so that is allowed.
        self.ok("update-ref", "refs/heads/story/x", head)
        # The stamp was used up: the same update again is refused.
        self.refused("update-ref", "refs/heads/story/x", new, ref="refs/heads/story/x")

    def test_a_stamp_for_another_tree_branch_or_parent_is_refused(self):
        # A gated commit first, so the parent is not a root commit.
        self.change("two\n")
        self.ok("commit", "-q", "-m", "two")
        self.change("three\n")
        self.stamp()
        head = self.rev("HEAD")
        tested = self.ok("write-tree")
        self.change("four\n")
        other_tree = self.ok("commit-tree", self.ok("write-tree"), "-p", head, "-m", "other tree")
        self.refused("update-ref", "refs/heads/story/x", other_tree, ref="refs/heads/story/x")
        on_root = self.ok("commit-tree", tested, "-m", "no parent")
        self.refused("update-ref", "refs/heads/story/x", on_root, ref="refs/heads/story/x")
        self.ok("branch", "side")
        right = self.ok("commit-tree", tested, "-p", head, "-m", "tested tree")
        self.refused("update-ref", "refs/heads/side", right, ref="refs/heads/side")
        # The stamp still serves the branch and parent it was made for.
        self.ok("update-ref", "refs/heads/story/x", right, head)

    def test_an_expired_or_edited_stamp_is_refused(self):
        self.change("two\n")
        self.stamp()
        head = self.rev("HEAD")
        new = self.ok("commit-tree", self.ok("write-tree"), "-p", head, "-m", "late")
        [path] = self.stamp_files()
        with open(path) as f:
            record = json.load(f)
        record["time"] = time.time() - 3600
        with open(path, "w") as f:
            json.dump(record, f)
        self.refused("update-ref", "refs/heads/story/x", new, ref="refs/heads/story/x")
        with open(path, "w") as f:
            f.write("not json")
        self.refused("update-ref", "refs/heads/story/x", new, ref="refs/heads/story/x")

    # -- git's other commit paths ------------------------------------------

    def test_cherry_pick_and_revert_are_refused(self):
        self.ok("switch", "-q", "-c", "side")
        self.change("side\n", rel="src/s.txt")
        self.ok("commit", "-q", "-m", "side")
        self.ok("switch", "-q", "story/x")
        # Diverge first: on the same base the pick would be side's own commit,
        # byte for byte, which is already on a branch.
        self.change("two\n")
        self.ok("commit", "-q", "-m", "two")
        self.refused("cherry-pick", "side", ref="refs/heads/story/x")
        self.git("cherry-pick", "--abort")
        self.ok("switch", "-q", "side")
        self.refused("revert", "--no-edit", "HEAD", ref="refs/heads/side")

    def test_rebase_onto_a_new_base_is_refused(self):
        self.change("two\n")
        self.ok("commit", "-q", "-m", "two")
        self.advance_origin()
        self.ok("fetch", "-q")
        self.refused("rebase", "origin/main", ref="refs/heads/story/x")
        self.git("rebase", "--abort")

    def test_merge_without_the_gate_is_refused_and_through_it_accepted(self):
        self.change("two\n")
        self.ok("commit", "-q", "-m", "two")
        self.advance_origin()
        self.ok("fetch", "-q")
        self.refused("merge", "-q", "--no-edit", "origin/main", ref="refs/heads/story/x")
        self.git("merge", "--abort")
        self.ok("reset", "-q", "--hard")
        self.ok("merge", "-q", "--no-commit", "origin/main")
        before = self.rev("refs/heads/story/x")
        self.ok("commit", "-q", "--no-edit")
        self.assertEqual(self.ok("rev-parse", "HEAD^1"), before)

    # -- what stays allowed ------------------------------------------------

    def test_fetch_and_fast_forward_of_main_from_origin_are_accepted(self):
        self.advance_origin()
        self.ok("fetch", "-q")
        self.ok("switch", "-q", "main")
        self.ok("merge", "-q", "--ff-only", "origin/main")
        self.assertEqual(self.rev("refs/heads/main"), self.rev("refs/remotes/origin/main"))
        self.advance_origin(rel="src/c.txt")
        self.ok("pull", "-q", "--ff-only")
        self.assertEqual(self.rev("refs/heads/main"), self.rev("refs/remotes/origin/main"))
        # A push updates the remote-tracking ref too.
        self.ok("switch", "-q", "story/x")
        self.change("two\n")
        self.ok("commit", "-q", "-m", "two")
        self.ok("push", "-q", "origin", "story/x")
        self.assertEqual(self.rev("refs/remotes/origin/story/x"), self.rev("refs/heads/story/x"))

    def test_local_main_moves_only_to_origin_main_and_is_never_deleted(self):
        self.ok("switch", "-q", "main")
        self.change("two\n")
        self.refused("commit", "-q", "-m", "on main", ref="refs/heads/main")
        self.ok("reset", "-q", "--hard")
        self.ok("switch", "-q", "story/x")
        self.change("two\n")
        self.ok("commit", "-q", "-m", "two")
        self.refused("branch", "-f", "main", "story/x", ref="refs/heads/main")
        self.refused("update-ref", "-d", "refs/heads/main", ref="refs/heads/main")
        self.refused("branch", "-D", "main", ref="refs/heads/main")

    def test_branch_create_rename_delete_and_reset_to_a_known_commit(self):
        self.ok("branch", "b1")
        self.ok("branch", "-m", "b1", "b2")
        self.ok("branch", "-D", "b2")
        self.change("two\n")
        self.ok("commit", "-q", "-m", "two")
        self.ok("reset", "-q", "--hard", "HEAD~1")
        self.ok("reset", "-q", "--hard", "origin/main")
        self.ok("checkout", "-q", "-b", "b3", "origin/main")

    def test_tags_and_stash_are_accepted_but_a_branch_from_an_ungated_tag_is_not(self):
        new = self.ungated()
        self.ok("reset", "-q", "--hard")
        self.ok("tag", "t1", new)
        self.ok("tag", "-a", "-m", "t", "t2", new)
        self.refused("branch", "fromtag", "t1", ref="refs/heads/fromtag")
        put(self.repo, "src/a.txt", "wip\n")
        self.ok("stash", "-q")
        self.ok("stash", "pop", "-q")
        with open(os.path.join(self.repo, "src/a.txt")) as f:
            self.assertEqual(f.read(), "wip\n")

    def test_worktree_add(self):
        self.ok("worktree", "add", "-q", "-b", "wt1", os.path.join(self.t, "wt1"), "origin/main")
        self.ok("branch", "b4")
        self.ok("worktree", "add", "-q", os.path.join(self.t, "wt2"), "b4")
        new = self.ungated()
        self.refused("worktree", "add", "-q", "-b", "wt3", os.path.join(self.t, "wt3"), new,
                     ref="refs/heads/wt3")
        # A commit in a linked worktree goes through the same gate.
        wt1 = os.path.join(self.t, "wt1")
        self.change("in wt1\n", cwd=wt1)
        self.ok("commit", "-q", "-m", "wt1", cwd=wt1)
        self.change("again\n", cwd=wt1)
        self.refused("commit", "-q", "--no-verify", "-m", "wt1", ref="refs/heads/wt1", cwd=wt1)

    # -- which copy runs ---------------------------------------------------

    def test_the_copy_on_local_main_runs_not_an_edited_worktree_copy(self):
        # An edited worktree copy that would let everything through changes
        # nothing: the gate that runs is the one committed on local main.
        put(self.repo, GATE, "import sys\nsys.exit(0)\n")
        self.change("two\n")
        self.refused("commit", "-q", "--no-verify", "-m", "two", ref="refs/heads/story/x")

    def test_the_worktree_copy_runs_while_main_lacks_the_gate(self):
        boot = os.path.join(self.t, "boot")
        self.ok("init", "-q", "-b", "main", boot, cwd=self.t)
        put(boot, "src/a.txt", "one\n")
        self.ok("add", "-A", cwd=boot)
        self.ok("commit", "-q", "-m", "base", cwd=boot)
        self.ok("switch", "-q", "-c", "story/y", cwd=boot)
        install(boot)
        self.ok("add", "-A", cwd=boot)
        self.ok("commit", "-q", "-m", "hooks", cwd=boot)
        self.ok("config", "core.hooksPath", ".githooks", cwd=boot)
        self.change("two\n", cwd=boot)
        self.ok("commit", "-q", "-m", "two", cwd=boot)
        self.change("three\n", cwd=boot)
        self.refused("commit", "-q", "--no-verify", "-m", "three", ref="refs/heads/story/y", cwd=boot)

    # -- fail closed -------------------------------------------------------

    def test_no_local_main_fails_closed(self):
        self.ok("-c", "core.hooksPath=/dev/null", "update-ref", "-d", "refs/heads/main")
        self.refused("branch", "b5", ref="refs/heads/b5")

    def test_a_broken_gate_on_main_fails_closed(self):
        self.ok("switch", "-q", "main")
        put(self.repo, GATE, BROKEN_GATE)
        self.ok("add", "-A")
        self.ok("-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "broken")
        self.ok("switch", "-q", "story/x")
        self.refused("branch", "b6", ref="refs/heads/b6")

    def test_no_python_fails_closed(self):
        bin_dir = os.path.join(self.t, "bin")
        os.makedirs(bin_dir)
        exec_path = self.ok("--exec-path")
        real = os.path.join(exec_path, "git")
        if not os.access(real, os.X_OK):
            real = shutil.which("git", path=self.env.get("PATH"))
        os.symlink(real, os.path.join(bin_dir, "git"))
        env = dict(self.env, PATH=bin_dir)
        self.refused("branch", "b7", ref="refs/heads/b7", env=env)

    def test_unreadable_input_or_an_unknown_state_fails_closed(self):
        stub = os.path.join(self.repo, STUB)
        p = subprocess.run([stub, "prepared"], cwd=self.repo, env=self.env, input="nonsense refs/heads/zz\n",
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertNotEqual(p.returncode, 0, p.stderr)
        new = self.ungated()
        line = "%s %s refs/heads/zz\n" % ("0" * len(new), new)
        p = subprocess.run([stub, "someday"], cwd=self.repo, env=self.env, input=line,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertNotEqual(p.returncode, 0, p.stderr)
        for state in ("preparing", "committed", "aborted"):
            p = subprocess.run([stub, state], cwd=self.repo, env=self.env, input=line,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            self.assertEqual(p.returncode, 0, state + ": " + p.stderr)

    # -- installed in this repository --------------------------------------

    def test_the_gate_ends_with_the_stamp_and_the_hook_is_executable(self):
        with open(os.path.join(ROOT, "justfile")) as f:
            justfile = f.read()
        check = [l for l in justfile.splitlines() if l.startswith("check:")][0]
        self.assertEqual(check.split()[-1], "gate-stamp", "`just check` stamps only after every other check")
        body = justfile.split("\ngate-stamp:\n", 1)[1].split("\n\n", 1)[0]
        self.assertIn("python3 -I .claude/hooks/ref_gate.py stamp", body)
        self.assertTrue(os.access(os.path.join(ROOT, STUB), os.X_OK), "git skips a hook that is not executable")


if __name__ == "__main__":
    unittest.main()
