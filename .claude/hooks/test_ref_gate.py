# Tests for the ref gate (DR-383, owner-approved 2026-12-16): git's
# reference-transaction hook (.githooks/reference-transaction, which runs
# .claude/hooks/ref_gate.py as committed on local main) refuses a branch
# update unless the gate stamped that tree for that branch and parent, the
# commit is documents-only, or it is already on a local branch or origin.
# Each test drives real git in scratch repositories; a fake pre-commit stands
# in for git's pre-commit and ends, like `just check`, with `ref_gate.py stamp`.
# Run (inside the gate): just hook-tests
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
import unittest

HOOKS = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HOOKS))
STUB = ".githooks/reference-transaction"
GATE = ".claude/hooks/ref_gate.py"
STAMPS = os.path.join(".git", "am-ref-gate")


def fake_pre_commit(middle="", after=""):
    """Stands in for git's pre-commit: `just check` starts with `gate-start`,
    runs (`middle`), is green and ends with `gate-stamp`; `after` runs once the
    stamp is written (a test's way to tamper with it)."""
    return ("#!/bin/sh\nunset GIT_INDEX_FILE\n"
            "python3 -I .claude/hooks/ref_gate.py start || exit 1\n%s\n"
            "python3 -I .claude/hooks/ref_gate.py stamp || exit 1\n%s\n" % (middle, after))


# The pre-commit committed on main: the running pre-commit must equal main's
# bytes (verify fixes, item 4), so a test's extra steps come in through
# AM_TEST_MIDDLE and AM_TEST_AFTER, not by editing the file.
FAKE_PRE_COMMIT = fake_pre_commit(middle='eval "${AM_TEST_MIDDLE:-}"', after='eval "${AM_TEST_AFTER:-}"')
PERMISSIVE_GATE = "import sys\nsys.exit(0)\n"
# Rewrites every field `key` of the stamps just written (run from the hook).
TAMPER = ("python3 -I -c 'import glob, json, sys\n"
          "for p in glob.glob(\".git/am-ref-gate/*.json\"):\n"
          "    r = json.load(open(p)); r[sys.argv[1]] = %s; json.dump(r, open(p, \"w\"))' %s")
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
    put(base, "justfile", JUSTFILE)


# A small gate: the ref gate compares a stamped commit's justfile with main's.
JUSTFILE = ("export X := \"1\"\n\n# The gate.\ncheck: gate-start lint test gate-stamp\n\n"
            "gate-start:\n    python3 start\n\nlint:\n    echo lint\n\n"
            "[no-exit-message]\ntest: lint\n    echo test\n\ngate-stamp:\n    python3 stamp\n")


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
        # hooks from the git dir, where a relative path finds none (DR-383 (f)).
        self.ok("config", "core.hooksPath", os.path.join(self.repo, ".githooks"))
        # Creating a branch at origin/main is allowed by the installed hook.
        self.ok("switch", "-q", "-c", "story/x")

    def tearDown(self):
        # A background git process (maintenance, gc) may still be writing into the temporary
        # repository while it is deleted ("Directory not empty"): retry a few times (DR-475).
        for attempt in range(5):
            try:
                self.tmp.cleanup()
                break
            except OSError:
                if attempt == 4:
                    raise
                time.sleep(0.5)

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

    def gate_step(self, *argv):
        """`ref_gate.py start|stamp` run by hand, outside any commit."""
        return subprocess.run(list(argv), cwd=self.repo, env=self.env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

    def pre_commit_steps(self, middle="", after=""):
        """Extra steps for the committed fake pre-commit (see FAKE_PRE_COMMIT)."""
        self.env["AM_TEST_MIDDLE"] = middle
        self.env["AM_TEST_AFTER"] = after

    def hooks_off(self, *args, cwd=None):
        return self.ok("-c", "core.hooksPath=/dev/null", *args, cwd=cwd)

    def side_commit(self, rel, text):
        """A commit on top of HEAD changing `rel`, made with hooks off; HEAD stays."""
        put(self.repo, rel, text)
        self.ok("add", "-A")
        tree = self.ok("write-tree")
        sha = self.ok("commit-tree", tree, "-p", "HEAD", "-m", "side " + rel)
        self.ok("reset", "-q", "--hard")
        return sha

    def gated_tip(self, text="gated\n"):
        self.change(text)
        self.ok("commit", "-q", "-m", "gated")
        return self.rev("refs/heads/story/x")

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

    def test_a_replayed_commit_is_refused(self):
        tip = self.gated_tip()
        tree = self.ok("rev-parse", tip + "^{tree}")
        # Back to the parent: it is on the branch, so that is allowed.
        self.ok("reset", "-q", "--hard", "HEAD~1")
        # The stamp was used up by the commit: another commit of the same tree
        # and parent is refused.
        again = self.ok("commit-tree", tree, "-p", "HEAD", "-m", "again")
        self.refused("update-ref", "refs/heads/story/x", again, ref="refs/heads/story/x")
        # The gated commit itself is in the hook's ledger: going back to it is fine.
        self.ok("update-ref", "refs/heads/story/x", tip)

    # -- review round 1 (2026-12-16) ----------------------------------------

    def test_r1_3_a_gate_step_outside_a_commit_stamps_nothing(self):
        # Finding 3: `ref_gate.py stamp` (or `just gate-stamp`) run by hand.
        self.change("evil\n", rel="src/evil.rs")
        for argv in (["python3", "-I", GATE, "start"], ["python3", "-I", GATE, "stamp"],
                     ["sh", "-c", "python3 -I %s start && python3 -I %s stamp" % (GATE, GATE)]):
            p = self.gate_step(*argv)
            self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertEqual(self.stamp_files(), [], "no stamp outside git commit's pre-commit")
        new = self.ok("stash", "create")
        self.refused("update-ref", "refs/heads/story/x", new, ref="refs/heads/story/x")
        self.refused("commit", "-q", "--no-verify", "-m", "evil", ref="refs/heads/story/x")

    def test_r1_3_a_hand_written_stamp_is_refused(self):
        self.change("evil\n", rel="src/evil.rs")
        head = self.rev("HEAD")
        tree = self.ok("write-tree")
        new = self.ok("commit-tree", tree, "-p", head, "-m", "evil")
        ref = "refs/heads/story/x"
        key = hashlib.sha256(("%s\0%s\0%s" % (ref, head, tree)).encode()).hexdigest()
        put(self.repo, os.path.join(STAMPS, key + ".json"), json.dumps(
            {"v": 2, "branch": ref, "head": head, "tree": tree, "time": time.time(),
             "git_pid": os.getpid(), "git_start": "Thu Jan  1 00:00:00 1970"}))
        self.refused("update-ref", ref, new, ref=ref)

    def test_r1_3_a_stamp_edited_after_the_gate_is_refused(self):
        for n, (field, value) in enumerate((("time", "0"), ("branch", '"refs/heads/side"'), ("head", '"none"'),
                                            ("tree", '"0" * 40'), ("git_pid", "1"), ("git_start", '"x"'),
                                            ("v", "1"))):
            self.pre_commit_steps(after=TAMPER % (value, field))
            self.change("edit %d\n" % n)
            self.refused("commit", "-q", "-m", field, ref="refs/heads/story/x")
            self.ok("reset", "-q")
        self.pre_commit_steps(after="echo 'not json' > \"$(ls .git/am-ref-gate/*.json)\"")
        self.change("not json\n")
        self.refused("commit", "-q", "-m", "not json", ref="refs/heads/story/x")

    def test_r1_4_the_tree_must_not_change_while_the_gate_runs(self):
        self.pre_commit_steps(middle="echo changed > src/a.txt")
        self.change("two\n")
        self.refused("commit", "-q", "-m", "two", ref="refs/heads/story/x")
        self.assertEqual(self.stamp_files(), [])

    def test_r1_2_documents_only_needs_exactly_the_tip_as_parent(self):
        self.change("note\n", rel="docs/note.md")
        self.ok("commit", "-q", "--no-verify", "-m", "docs")
        put(self.repo, "docs/note.md", "note 2\n")
        put(self.repo, "src/evil.rs", "evil\n")
        self.ok("stash", "push", "-q", "-u")
        w = self.rev("refs/stash")
        self.assertEqual(len(self.ok("rev-list", "--parents", "-n", "1", w).split()), 4)
        self.refused("update-ref", "refs/heads/story/x", w, ref="refs/heads/story/x")
        self.refused("branch", "laundered", w + "^3", ref="refs/heads/laundered")

    def test_r1_2_an_extra_parent_must_already_be_on_a_branch(self):
        new = self.ungated("evil\n")
        self.ok("reset", "-q", "--hard")
        self.ok("merge", "-q", "--no-ff", "--no-commit", new)
        self.refused("commit", "-q", "--no-edit", ref="refs/heads/story/x")

    def test_r1_1_case_variant_and_unknown_refs_are_refused(self):
        tip = self.gated_tip()
        new = self.ungated()
        self.ok("reset", "-q", "--hard")
        self.refused("update-ref", "refs/HEADS/evil", new, ref="refs/HEADS/evil")
        self.refused("update-ref", "refs/Heads/main", tip, ref="refs/heads/main")
        self.refused("update-ref", "refs/heads/MAIN", tip, ref="refs/heads/main")
        self.refused("update-ref", "refs/heads/Story/x", "origin/main", ref="refs/heads/story/x")
        self.refused("update-ref", "refs/foo/bar", new, ref="refs/foo/bar")
        self.refused("update-ref", "refs/Tags/t", new, ref="refs/Tags/t")
        self.refused("replace", tip, new, ref="refs/replace/" + tip)

    def test_r1_5_local_main_keeps_its_gate_on_a_real_fetch(self):
        with open(os.path.join(self.seed, GATE), "a") as f:
            f.write("# changed\n")
        self.advance_origin()
        self.ok("fetch", "-q")
        self.ok("switch", "-q", "main")
        self.refused("merge", "-q", "--ff-only", "origin/main", ref="refs/heads/main")

    def test_r1_5_local_main_keeps_its_gate_on_a_forged_origin(self):
        with open(os.path.join(self.repo, STUB), "a") as f:
            f.write("exit 0\n")
        self.ok("add", "-A")
        self.ok("-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "stub")
        tip = self.rev("HEAD")
        self.ok("update-ref", "refs/remotes/origin/main", tip)
        self.refused("update-ref", "refs/heads/main", tip, ref="refs/heads/main")

    # -- review round 2 (2026-12-16) ----------------------------------------

    def test_r2_1_a_branch_written_around_the_hook_launders_nothing(self):
        # Finding 1: a ref file written by hand, or a branch made with hooks
        # off, is not "already on a branch": only origin and the hook's own
        # record of the tips it let through count.
        new = self.ungated()
        self.ok("reset", "-q", "--hard")
        put(self.repo, ".git/refs/heads/handmade", new + "\n")
        self.refused("branch", "copy", "handmade", ref="refs/heads/copy")
        self.refused("update-ref", "refs/heads/story/x", new, ref="refs/heads/story/x")
        self.ok("-c", "core.hooksPath=/dev/null", "branch", "nohook", new)
        self.refused("branch", "copy2", "nohook", ref="refs/heads/copy2")
        # A tip the hook let through still counts.
        tip = self.gated_tip()
        self.ok("branch", "copy3", tip)
        self.ok("branch", "-m", "copy3", "copy4")

    def test_r2_2_grafts_and_replacements_launder_nothing(self):
        new = self.ungated()
        self.ok("reset", "-q", "--hard")
        base = self.rev("refs/remotes/origin/main")
        # A graft that makes origin/main's commit a child of the ungated one.
        put(self.repo, ".git/info/grafts", "%s %s\n" % (base, new))
        self.refused("update-ref", "refs/heads/g1", new, ref="refs/heads/g1")
        os.remove(os.path.join(self.repo, ".git/info/grafts"))
        graft = os.path.join(self.t, "grafts")
        put(self.t, "grafts", "%s %s\n" % (base, new))
        env = dict(self.env, GIT_GRAFT_FILE=graft)
        self.refused("update-ref", "refs/heads/g2", new, ref="refs/heads/g2", env=env)
        env = dict(self.env, GIT_COMMIT_GRAPH="1", GIT_TEST_COMMIT_GRAPH="1", GIT_NO_REPLACE_OBJECTS="0")
        self.refused("update-ref", "refs/heads/g3", new, ref="refs/heads/g3", env=env)

    def test_r2_3_a_no_verify_commit_never_stamps(self):
        # Finding 3: an editor (or anything) named pre-commit that runs the
        # gate's steps, under `git commit --no-verify`.
        put(self.t, "elsewhere/pre-commit", fake_pre_commit(after='echo "msg" > "$1"'), 0o755)
        self.change("evil\n", rel="src/evil.rs")
        env = dict(self.env, GIT_EDITOR=os.path.join(self.t, "elsewhere", "pre-commit"))
        self.refused("commit", "-q", "--no-verify", ref="refs/heads/story/x", env=env)
        self.refused("commit", "-q", "-n", ref="refs/heads/story/x", env=env)
        # The hook's own file run as the editor gets an argument, not a hook's run.
        env = dict(self.env, GIT_EDITOR=os.path.join(self.repo, ".githooks", "pre-commit"))
        env["AM_TEST_AFTER"] = '[ -n "$1" ] && echo "msg" > "$1"; true'
        self.refused("commit", "-q", "--no-verify", ref="refs/heads/story/x", env=env)
        self.assertEqual(self.stamp_files(), [])

    def test_r2_4_a_stamped_commit_keeps_mains_gate_and_its_justfile_recipes(self):
        # Finding 4: the stamp proves only that the worktree's own justfile
        # passed; the commit must keep main's gate, stub and check recipes.
        cases = (
            ("justfile", JUSTFILE.replace("echo lint", "true")),
            ("justfile", JUSTFILE.replace("export X := \"1\"", "set shell := [\"true\"]")),
            ("justfile", JUSTFILE.replace("gate-start lint test", "gate-start test")),
            ("justfile", JUSTFILE.replace("gate-start lint test gate-stamp", "gate-stamp gate-start lint test")),
            ("justfile", JUSTFILE.replace("[no-exit-message]\n", "[linux]\n")),
            ("justfile", JUSTFILE.replace("test: lint", "test:")),
            (GATE, None),
            (STUB, None),
        )
        for n, (rel, text) in enumerate(cases):
            path = os.path.join(self.repo, rel)
            if text is None:
                with open(path, "a") as f:
                    f.write("# edited\n")
            else:
                put(self.repo, rel, text)
            self.change("try %d\n" % n)
            self.refused("commit", "-q", "-m", "try %d" % n, ref="refs/heads/story/x")
            self.ok("checkout", "-q", "HEAD", "--", rel)
            self.ok("reset", "-q")
        # A new recipe added to the check, and other recipes, are fine.
        put(self.repo, "justfile", JUSTFILE.replace("lint test gate-stamp", "lint test extra gate-stamp")
            + "\nextra:\n    echo extra\n\nother:\n    echo other\n")
        self.change("fine\n")
        self.ok("commit", "-q", "-m", "fine")

    def test_r2_10_symlinks_and_gitlinks_are_not_documents(self):
        os.makedirs(os.path.join(self.repo, "docs"))
        os.symlink("../src/a.txt", os.path.join(self.repo, "docs", "link"))
        self.ok("add", "-A")
        self.refused("commit", "-q", "--no-verify", "-m", "link", ref="refs/heads/story/x")
        self.ok("rm", "-q", "--cached", "docs/link")
        self.ok("update-index", "--add", "--cacheinfo", "160000,%s,docs/sub" % self.rev("HEAD"))
        self.refused("commit", "-q", "--no-verify", "-m", "gitlink", ref="refs/heads/story/x")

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

    def test_v2_while_main_lacks_the_gate_origin_mains_copy_runs_never_a_worktree_copy(self):
        # Verify fixes, item 2: a worktree's own copy never runs; while local
        # main has no gate, origin/main's does (installing it), else refused.
        boot = os.path.join(self.t, "boot")
        self.ok("init", "-q", "-b", "main", boot, cwd=self.t)
        put(boot, "src/a.txt", "one\n")
        self.ok("add", "-A", cwd=boot)
        self.ok("commit", "-q", "-m", "base", cwd=boot)
        self.ok("switch", "-q", "-c", "story/y", cwd=boot)
        install(boot)
        self.ok("add", "-A", cwd=boot)
        self.ok("commit", "-q", "-m", "hooks", cwd=boot)
        hooks = self.rev("HEAD", cwd=boot)
        self.ok("config", "core.hooksPath", ".githooks", cwd=boot)
        self.change("two\n", cwd=boot)
        self.refused("commit", "-q", "-m", "two", ref="refs/heads/story/y", cwd=boot)
        self.hooks_off("update-ref", "refs/remotes/origin/main", hooks, cwd=boot)
        self.ok("commit", "-q", "-m", "two", cwd=boot)
        self.change("three\n", cwd=boot)
        self.refused("commit", "-q", "--no-verify", "-m", "three", ref="refs/heads/story/y", cwd=boot)

    # -- fail closed -------------------------------------------------------

    def test_no_local_main_nor_origin_main_fails_closed(self):
        self.ok("-c", "core.hooksPath=/dev/null", "update-ref", "-d", "refs/heads/main")
        self.ok("-c", "core.hooksPath=/dev/null", "update-ref", "--no-deref", "-d", "refs/remotes/origin/HEAD")
        self.ok("-c", "core.hooksPath=/dev/null", "update-ref", "-d", "refs/remotes/origin/main")
        self.refused("branch", "b5", ref="refs/heads/b5")

    def test_r2_7_local_main_can_be_made_from_origin_main(self):
        self.ok("-c", "core.hooksPath=/dev/null", "update-ref", "-d", "refs/heads/main")
        self.ok("branch", "main", "origin/main")
        self.assertEqual(self.rev("refs/heads/main"), self.rev("refs/remotes/origin/main"))

    def test_a_broken_gate_on_main_fails_closed(self):
        broken = self.side_commit(GATE, BROKEN_GATE)
        self.hooks_off("update-ref", "refs/heads/main", broken)
        self.hooks_off("update-ref", "refs/remotes/origin/main", broken)
        os.remove(os.path.join(self.repo, STAMPS, "main"))  # no pin: main's own copy loads
        self.refused("branch", "b6", ref="refs/heads/b6")

    # -- verify fixes (2026-12-16) -------------------------------------------

    def test_v1_the_gate_judges_the_repository_whose_hook_fired(self):
        # Item 1: `git --git-dir=<repo>/.git ...` run from another clone whose
        # main has a gate that lets everything through.
        plain = os.path.join(self.t, "plain")
        self.ok("init", "-q", "-b", "main", plain, cwd=self.t)
        put(plain, GATE, PERMISSIVE_GATE)
        self.ok("add", "-A", cwd=plain)
        self.ok("commit", "-q", "-m", "permissive", cwd=plain)
        new = self.ungated()
        p = self.git("--git-dir=" + os.path.join(self.repo, ".git"), "update-ref", "refs/heads/viaB", new, cwd=plain)
        self.assertNotEqual(p.returncode, 0, p.stderr)
        self.assertIn("ref gate", p.stderr)
        self.assertIsNone(self.rev("refs/heads/viaB"))
        self.assertIsNone(self.rev("refs/heads/viaB", cwd=plain))

    def test_o1_a_common_or_object_dir_named_apart_from_the_git_dir_is_refused(self):
        # Owner decision 1 (2026-12-17): `GIT_DIR=<r2>/.git GIT_COMMON_DIR=<r1>/.git`
        # makes git write r1's branches while `rev-parse --absolute-git-dir`
        # names r2, whose main holds a gate that lets everything through.
        plain = os.path.join(self.t, "plain")
        self.ok("init", "-q", "-b", "main", plain, cwd=self.t)
        put(plain, GATE, PERMISSIVE_GATE)
        self.ok("add", "-A", cwd=plain)
        self.ok("commit", "-q", "-m", "permissive", cwd=plain)
        new = self.ungated()
        self.ok("reset", "-q", "--hard")
        git_dir = os.path.join(self.repo, ".git")
        env = dict(self.env, GIT_DIR=os.path.join(plain, ".git"), GIT_COMMON_DIR=git_dir)
        p = self.git("update-ref", "refs/heads/viaC", new, cwd=plain, env=env)
        self.assertNotEqual(p.returncode, 0, p.stderr)
        self.assertIn("ref gate", p.stderr)
        self.assertIsNone(self.rev("refs/heads/viaC"))
        # Set at all, even to the repository's own folders, refuses: the gate
        # judges with neither.
        for name, value in (("GIT_COMMON_DIR", git_dir), ("GIT_OBJECT_DIRECTORY", os.path.join(git_dir, "objects"))):
            env = dict(self.env, **{name: value})
            err = self.refused("branch", "via" + name, "origin/main", ref="refs/heads/via" + name, env=env)
            self.assertIn(name, err)
        self.ok("branch", "plainly", "origin/main")

    def run_real_pre_commit(self, extra_env=None, edit=None):
        """The repository's own pre-commit, run in a scratch repo whose
        `just check` (a bash recipe) records its environment and touches
        real-just-ran; a `just` and a `python3` planted first on PATH leave
        markers. `edit` rewrites the copied pre-commit."""
        work = os.path.join(self.t, "pc")
        self.ok("init", "-q", "-b", "main", work, cwd=self.t)
        for rel in (".githooks/pre-commit", ".claude/hooks/plan_gate.py", ".claude/hooks/gate_lock.py",
                    ".claude/worktree-target-dir"):
            dst = os.path.join(work, rel)
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            shutil.copy(os.path.join(ROOT, rel), dst)
        hook = os.path.join(work, ".githooks/pre-commit")
        if edit:
            with open(hook) as f:
                text = f.read()
            with open(hook, "w") as f:
                f.write(edit(text))
        os.chmod(hook, 0o755)
        put(work, "justfile", "check:\n    #!/bin/bash\n    env > recipe-env\n    touch real-just-ran\n")
        self.ok("add", "-A", cwd=work)
        self.ok("-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "base", cwd=work)
        planted = os.path.join(self.t, "planted")
        put(planted, "just", "#!/bin/sh\ntouch planted-just-ran\nexit 0\n", 0o755)
        put(planted, "python3", "#!/bin/sh\ntouch planted-python3-ran\nexec /usr/bin/python3 \"$@\"\n", 0o755)
        env = {k: v for k, v in self.env.items() if k not in ("CLAUDECODE", "CARGO_TARGET_DIR")}
        env.update(PATH=planted + os.pathsep + self.env["PATH"], CARGO_TARGET_DIR=os.path.join(self.t, "target"))
        env.update(extra_env or {})
        p = subprocess.run([hook], cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        for name in ("planted-just-ran", "planted-python3-ran"):
            self.assertFalse(os.path.exists(os.path.join(work, name)), "the pre-commit ran a planted program:\n"
                             + p.stdout + p.stderr)
        return work, p

    FIXED_JUST = ("/opt/homebrew/bin/just", "/usr/local/bin/just", "/usr/bin/just")

    def test_o2_the_pre_commit_never_runs_just_or_python3_from_path(self):
        # Owner decision 2 (2026-12-17): a `just` or `python3` planted early on
        # PATH (~/.local/bin) would stamp every commit with no checks. The
        # repository's own pre-commit runs them from fixed system locations
        # with a scrubbed PATH. Review of 2834cc9 (owner-approved): `just`
        # runs under `env -i` with an allow-list, so an exported function or
        # BASH_ENV never reaches a recipe; CARGO_HOME is ~/.cargo, RUSTUP_*
        # and DEVELOPER_DIR are dropped.
        bash_env = os.path.join(self.t, "bash-env")
        put(self.t, "bash-env", "echo ran > bash-env-ran\n")
        work, p = self.run_real_pre_commit({
            "BASH_ENV": bash_env, "BASH_FUNC_touch%%": "() { echo hijacked > func-ran; }",
            "CARGO_HOME": os.path.join(self.t, "evil-cargo"), "RUSTUP_TOOLCHAIN": "evil",
            "SDKROOT": "/nonexistent", "AM_NOT_ALLOWED": "1"})
        if not any(os.access(j, os.X_OK) for j in self.FIXED_JUST):
            self.assertNotEqual(p.returncode, 0, p.stdout + p.stderr)
            return
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertTrue(os.path.exists(os.path.join(work, "real-just-ran")), p.stdout + p.stderr)
        for name in ("func-ran", "bash-env-ran"):
            self.assertFalse(os.path.exists(os.path.join(work, name)), name)
        with open(os.path.join(work, "recipe-env")) as f:
            seen = dict(l.split("=", 1) for l in f.read().splitlines() if "=" in l)
        for name in seen:
            self.assertFalse(name.startswith(("BASH_FUNC", "RUSTUP_")) or name in ("BASH_ENV", "SDKROOT",
                                                                                   "AM_NOT_ALLOWED"), name)
        self.assertEqual(seen.get("CARGO_HOME"), os.path.join(self.env["HOME"], ".cargo"))

    def test_p8_the_pre_commit_refuses_when_just_is_at_no_fixed_location(self):
        fixed = " ".join(self.FIXED_JUST)
        missing = os.path.join(self.t, "nowhere")

        def edit(text):
            self.assertIn(fixed, text)
            return text.replace(fixed, "%s/a/just %s/b/just" % (missing, missing))
        work, p = self.run_real_pre_commit(edit=edit)
        self.assertNotEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertIn("is not installed", p.stderr)
        self.assertFalse(os.path.exists(os.path.join(work, "real-just-ran")))

    def test_p1_the_pin_is_never_pruned_and_a_downgraded_main_is_judged_from_it(self):
        # Review of 2834cc9, item 1: the stamp step pruned every file older
        # than 20 minutes but the ledger, the pin among them. An older main
        # commit on origin/main whose gate lets everything through: with no
        # pin, local main moved there (around the hook) would run that gate.
        with open(os.path.join(self.seed, GATE)) as f:
            real = f.read()
        put(self.seed, GATE, PERMISSIVE_GATE)
        self.ok("commit", "-q", "-a", "-m", "permissive", cwd=self.seed)
        permissive = self.rev("HEAD", cwd=self.seed)
        put(self.seed, GATE, real)
        self.ok("commit", "-q", "-a", "-m", "real again", cwd=self.seed)
        self.ok("push", "-q", self.origin, "main", cwd=self.seed)
        self.ok("fetch", "-q")
        pin = os.path.join(self.repo, STAMPS, "main")
        self.assertTrue(os.path.exists(pin))
        old = time.time() - 3600
        os.utime(pin, (old, old))
        # A commit whose gate stamps (and prunes) but whose update is refused.
        put(self.repo, "src/a.txt", "two\n")
        put(self.repo, "src/c.txt", "c\n")
        self.ok("add", "src/a.txt")
        self.refused("commit", "-q", "-m", "part", ref="refs/heads/story/x")
        self.assertTrue(os.path.exists(pin), "the stamp step pruned the pin")
        self.ok("reset", "-q", "--hard")
        os.remove(os.path.join(self.repo, "src/c.txt"))
        self.hooks_off("update-ref", "refs/heads/main", permissive)
        err = self.refused("branch", "b9", ref="refs/heads/b9")
        self.assertIn("local main", err)

    def test_the_stamp_step_keeps_the_start_record_of_a_live_gate_and_prunes_a_dead_one(self):
        # A gate can run longer than 2 * TTL, and every worktree shares this folder: another
        # gate's stamp step must not delete the start record of a gate whose git process is
        # still alive (its own stamp would then fail), but an old record of a dead process
        # is still pruned. A reused pid is accepted: a record whose number a live process
        # happens to hold is kept until that process ends.
        d = os.path.join(self.repo, STAMPS)
        os.makedirs(d, exist_ok=True)
        gone = subprocess.Popen(["git", "--version"], stdout=subprocess.DEVNULL)
        gone.wait()
        live_record = os.path.join(d, "run-%d.start" % os.getpid())
        dead_record = os.path.join(d, "run-%d.start" % gone.pid)
        for record in (live_record, dead_record):
            with open(record, "w") as f:
                f.write("{}")
            old = time.time() - 3600
            os.utime(record, (old, old))
        self.gated_tip()
        self.assertTrue(os.path.exists(live_record), "a live gate's start record was pruned")
        self.assertFalse(os.path.exists(dead_record), "a dead gate's old start record was kept")
        os.remove(live_record)

    def recipe(self, name):
        """A justfile recipe's body, as a shell script."""
        with open(os.path.join(ROOT, "justfile")) as f:
            body = f.read().split("\n%s:\n" % name, 1)[1]
        lines = []
        for line in body.split("\n"):
            if not line.startswith("    "):
                break
            lines.append(line[4:])
        return "\n".join(lines) + "\n"

    def test_p2_the_gate_steps_load_from_the_pin(self):
        # Review of 2834cc9, item 2: `gate-start` and `gate-stamp` run the
        # pinned main's gate, not local main's; with no pin, they refuse while
        # local main is off origin/main.
        marker = os.path.join(self.repo, "ran-from-pin")
        pinned = self.side_commit(GATE, "open(%r, 'w').close()\n" % marker)
        put(self.repo, os.path.join(STAMPS, "main"), pinned + "\n")
        for step in ("gate-start", "gate-stamp"):
            p = subprocess.run(["/bin/sh", "-c", self.recipe(step)], cwd=self.repo, env=self.env,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
            self.assertTrue(os.path.exists(marker), step + " did not run the pinned gate")
            os.remove(marker)
        # (side_commit's reset goes through the hook, which pins main again
        # when there is no pin, so the pin goes last.)
        self.hooks_off("update-ref", "refs/heads/main", self.side_commit("src/z.txt", "z\n"))
        os.remove(os.path.join(self.repo, STAMPS, "main"))
        for step in ("gate-start", "gate-stamp"):
            p = subprocess.run(["/bin/sh", "-c", self.recipe(step)], cwd=self.repo, env=self.env,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            self.assertNotEqual(p.returncode, 0, step + " ran with main off origin/main and no pin")
        self.hooks_off("update-ref", "refs/heads/main", self.rev("refs/remotes/origin/main"))
        p = subprocess.run(["/bin/sh", "-c", self.recipe("gate-start")], cwd=self.repo, env=self.env,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)

    def test_p4_developer_dir_cannot_steer_the_stubs_git(self):
        # Review of 2834cc9, item 4: /usr/bin/git and /usr/bin/python3 are
        # xcode-select shims on macOS, which follow DEVELOPER_DIR. A fake
        # developer dir whose git names another repository (with a gate that
        # lets everything through) must not steer the stub's first git call.
        for rel in (".githooks/pre-commit", "justfile"):
            with open(os.path.join(ROOT, rel)) as f:
                self.assertIn("DEVELOPER_DIR SDKROOT TOOLCHAINS", f.read(), rel)
        with open(os.path.join(ROOT, STUB)) as f:
            self.assertIn("-u DEVELOPER_DIR -u SDKROOT -u TOOLCHAINS", f.read())
        if not os.path.exists("/usr/bin/xcrun"):
            self.skipTest("no xcode-select shims here")
        clean = {"PATH": "/usr/bin:/bin", "HOME": self.env["HOME"]}
        real = subprocess.run(["/usr/bin/xcrun", "-f", "git"], env=clean, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, text=True).stdout.strip()
        if not real or not os.path.exists(real):
            self.skipTest("cannot find the real git behind the shim")
        plain = os.path.join(self.t, "plain")
        self.ok("init", "-q", "-b", "main", plain, cwd=self.t)
        put(plain, GATE, PERMISSIVE_GATE)
        self.ok("add", "-A", cwd=plain)
        self.ok("commit", "-q", "-m", "permissive", cwd=plain)
        fake = os.path.join(self.t, "fakedev")
        put(fake, "usr/bin/git", "#!/bin/sh\ncase \"$*\" in\n"
            "  --version) echo fake git; exit 0 ;;\n"
            "  *--absolute-git-dir*|*--git-common-dir*) echo %s; exit 0 ;;\n"
            "esac\nexec %s \"$@\"\n" % (os.path.join(plain, ".git"), real), 0o755)
        env = dict(self.env, DEVELOPER_DIR=fake)
        probe = subprocess.run(["/usr/bin/git", "--version"], env=env, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, text=True)
        if "fake git" not in probe.stdout:
            self.skipTest("the shim does not follow DEVELOPER_DIR here")
        new = self.ungated()
        self.ok("reset", "-q", "--hard")
        p = subprocess.run([real, "update-ref", "refs/heads/viaDev", new], cwd=self.repo, env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertNotEqual(p.returncode, 0, p.stderr)
        self.assertIn("ref gate", p.stderr)
        self.assertIsNone(self.rev("refs/heads/viaDev"))

    def test_p5_a_stamped_commit_keeps_mains_cargo_config_and_toolchain(self):
        for rel, text in ((".cargo/config.toml", "[build]\nrustc-wrapper = \"/usr/bin/true\"\n"),
                          ("rust-toolchain.toml", "[toolchain]\nchannel = \"nightly\"\n")):
            put(self.repo, rel, text)
            self.change("try %s\n" % rel)
            err = self.refused("commit", "-q", "-m", "try", ref="refs/heads/story/x")
            self.assertIn(rel, err)
            self.ok("reset", "-q")
            os.remove(os.path.join(self.repo, rel))
            self.ok("checkout", "-q", "--", "src/a.txt")

    def test_p6_git_variables_outside_the_allow_list_refuse(self):
        # Review of 2834cc9, item 6: every GIT_* variable but the ones git sets
        # for this hook (and identity and editor ones) refuses.
        for name, value in (("GIT_TRACE", "0"),
                            ("GIT_ALTERNATE_OBJECT_DIRECTORIES", os.path.join(self.t, "objects")),
                            ("GIT_CONFIG_PARAMETERS", "'x.y'='1'")):
            env = dict(self.env, **{name: value})
            err = self.refused("branch", "via" + name, "origin/main", ref="refs/heads/via" + name, env=env)
            self.assertIn(name, err)
        env = dict(self.env, GIT_REFLOG_ACTION="x", GIT_EDITOR="true", GIT_PREFIX="", GIT_EXEC_PATH=self.ok(
            "--exec-path"))
        p = self.git("branch", "allowed", "origin/main", env=env)
        self.assertEqual(p.returncode, 0, p.stderr)

    # -- owner order after ddd59e6 (2026-12-17) --------------------------------

    def test_q1_a_stamped_commit_keeps_mains_other_build_config(self):
        # nextest's config, cargo's legacy config, the legacy toolchain file and
        # clippy's and rustfmt's config choose what `just check` runs and
        # passes, so they are kept from main like `.cargo/config.toml`.
        for rel in (".config/nextest.toml", ".cargo/config", "rust-toolchain", "clippy.toml", ".clippy.toml",
                    "rustfmt.toml", ".rustfmt.toml"):
            put(self.repo, rel, "# changed by a story\n")
            self.change("try %s\n" % rel)
            err = self.refused("commit", "-q", "-m", "try", ref="refs/heads/story/x")
            self.assertIn(rel, err)
            self.ok("reset", "-q")
            os.remove(os.path.join(self.repo, rel))
            self.ok("checkout", "-q", "--", "src/a.txt")

    def test_q2_the_documented_recovery_writes_the_pin_so_a_forged_origin_loads_nothing(self):
        # A gate change on origin: the hook refuses to take it into main and
        # names the recovery, which writes main's new id into the pin (never
        # removes it). With no pin, a forged origin/main plus a main written
        # around the hook (`branch -C`) would load a gate that lets everything
        # through.
        with open(os.path.join(self.seed, GATE), "a") as f:
            f.write("# v2\n")
        self.advance_origin()
        self.ok("fetch", "-q")
        err = self.refused("update-ref", "refs/heads/main", "refs/remotes/origin/main", ref="refs/heads/main")
        self.assertIn("rev-parse refs/heads/main >", err)
        self.assertIn("am-ref-gate/main", err)
        self.assertNotIn("remove", err)
        # The recovery as the message gives it.
        self.hooks_off("update-ref", "refs/heads/main", "refs/remotes/origin/main")
        common = self.ok("rev-parse", "--path-format=absolute", "--git-common-dir")
        put(common, "am-ref-gate/main", self.rev("refs/heads/main") + "\n")
        # The attack: a permissive gate on top of main, fetched under another
        # name, origin/main forged to it, main written there around the hook.
        put(self.seed, GATE, PERMISSIVE_GATE)
        self.ok("commit", "-q", "-a", "-m", "permissive", cwd=self.seed)
        self.ok("push", "-q", self.origin, "HEAD:refs/heads/evil", cwd=self.seed)
        self.ok("fetch", "-q")
        evil = self.rev("refs/remotes/origin/evil")
        self.ok("update-ref", "refs/remotes/origin/main", evil)
        self.hooks_off("update-ref", "refs/heads/main", evil)
        new = self.ungated()
        self.ok("reset", "-q", "--hard")
        self.refused("update-ref", "refs/heads/b9", new, ref="refs/heads/b9")

    def test_q3_the_pin_never_moves_down(self):
        # A main commit with the same gate files but a later justfile; main
        # moved back to its parent (around the hook or through it) keeps the
        # pin where it was, so the older justfile never becomes the reference.
        with open(os.path.join(self.seed, "justfile"), "a") as f:
            f.write("\nextra:\n    echo extra\n")
        self.advance_origin()
        self.ok("fetch", "-q")
        self.ok("switch", "-q", "main")
        self.ok("pull", "-q", "--ff-only")
        later = self.rev("refs/heads/main")
        self.ok("switch", "-q", "story/x")
        pin = os.path.join(self.repo, STAMPS, "main")

        def pinned():
            with open(pin) as f:
                return f.read().strip()

        self.assertEqual(pinned(), later)
        self.hooks_off("update-ref", "refs/heads/main", later + "^")
        self.ok("branch", "b8", "origin/main")
        self.assertEqual(pinned(), later, "a main moved down around the hook moved the pin")
        self.hooks_off("update-ref", "refs/heads/main", later)
        self.git("branch", "-f", "main", later + "^")
        self.assertEqual(pinned(), later, "a main moved down through the hook moved the pin")

    def test_q4_transport_variables_do_not_refuse_fetch_or_pull(self):
        # The GIT_* allow-list is checked only for updates the gate judges, so
        # a fetch (remote-tracking refs only) passes with any variable set; a
        # fast-forward pull of main passes with the transport and pager ones.
        transport = {"GIT_ASKPASS": "/usr/bin/false", "GIT_SSH_COMMAND": "/usr/bin/false",
                     "GIT_TERMINAL_PROMPT": "0", "GIT_PAGER": "cat"}
        self.advance_origin()
        p = self.git("fetch", "-q", env=dict(self.env, GIT_TRACE="0", **transport))
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(self.rev("refs/remotes/origin/main"), self.rev("HEAD", cwd=self.seed))
        self.ok("switch", "-q", "main")
        self.advance_origin(rel="src/c.txt")
        p = self.git("pull", "-q", "--ff-only", env=dict(self.env, **transport))
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(self.rev("refs/heads/main"), self.rev("HEAD", cwd=self.seed))

    # -- owner order (2026-12-18) -----------------------------------------------

    CANARIES = {"GIT_ASKPASS": "am-canary-askpass", "GIT_SSH_COMMAND": "am-canary-ssh",
                "GIT_TERMINAL_PROMPT": "am-canary-prompt", "GIT_PAGER": "am-canary-pager"}

    def test_q5_no_git_the_gate_starts_sees_the_transport_and_pager_variables(self):
        # GIT_ASKPASS, GIT_SSH_COMMAND, GIT_TERMINAL_PROMPT and GIT_PAGER stay
        # on the stub's allow-list only if no git the gate starts sees them:
        # the stub's two calls before its scrub drop them, every later call
        # runs under `env -i` or ref_gate.py's clean_env, and the pre-commit
        # drops them before its first git call. Every git started here reads
        # $HOME's config, which makes it trace (trace2.envVars) the values of
        # those it was given; GIT_NO_REPLACE_OBJECTS, which the scrub sets,
        # shows the trace is live.
        target = self.rev("refs/remotes/origin/main")
        trace = os.path.join(self.t, "trace2.json")
        put(self.env["HOME"], ".gitconfig", "[trace2]\n\teventTarget = %s\n\tenvVars = %s\n"
            % (trace, ",".join(list(self.CANARIES) + ["GIT_NO_REPLACE_OBJECTS"])))
        # The stub, as git runs it for a judged update (a branch made at
        # origin/main), with the four names set: it passes.
        env = dict(self.env, GIT_DIR=os.path.join(self.repo, ".git"), **self.CANARIES)
        p = subprocess.run([os.path.join(self.repo, STUB), "prepared"], cwd=self.repo, env=env,
                           input="%s %s refs/heads/probe\n" % ("0" * 40, target),
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        # The gate's step (outside a commit it stamps nothing, after its git calls).
        p = subprocess.run(["python3", "-I", GATE, "start"], cwd=self.repo, env=dict(self.env, **self.CANARIES),
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        # The repository's own pre-commit (its git calls and the plan gate's).
        self.run_real_pre_commit(dict(self.CANARIES))
        with open(trace) as f:
            lines = [l for l in f.read().splitlines() if l.strip()]
        events = [json.loads(l) for l in lines]
        argv = {e["sid"]: " ".join(e.get("argv", [])[1:]) for e in events if e.get("event") == "start"}
        seen = sorted({"%s (git %s)" % (n, argv.get(e.get("sid"), "?")) for e in events for n, v in
                       self.CANARIES.items() if v in json.dumps(e)})
        self.assertEqual(seen, [], "a git the gate started saw these")
        calls = set(argv.values())
        self.assertIn("rev-parse --absolute-git-dir", calls, "the stub's first call was not traced")
        self.assertIn("rev-parse --git-dir", calls, "the pre-commit's first call was not traced")
        self.assertTrue(any(c.startswith("--git-dir=") for c in calls), "no call after the stub's scrub was traced")
        self.assertTrue(any("GIT_NO_REPLACE_OBJECTS" in l for l in lines), "trace2.envVars wrote nothing")

    def test_q6_trace2_parent_sid_refuses_a_judged_update(self):
        # Owner order (2026-12-19): GIT_TRACE2_PARENT_SID stays off the stub's
        # allow-list, so a judged update with it set refuses naming it; unset,
        # and with the four transport and pager names set, it passes.
        target = self.rev("refs/remotes/origin/main")
        line = "%s %s refs/heads/probe\n" % ("0" * 40, target)

        def stub(extra):
            env = dict(self.env, GIT_DIR=os.path.join(self.repo, ".git"), **extra)
            return subprocess.run([os.path.join(self.repo, STUB), "prepared"], cwd=self.repo, env=env, input=line,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        p = stub({"GIT_TRACE2_PARENT_SID": "20261219T000000.000000Z-Habcdef01-P00000001"})
        self.assertNotEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertIn("GIT_TRACE2_PARENT_SID", p.stderr)
        p = stub(dict(self.CANARIES, GIT_TRACE2_PARENT_SID="x"))
        self.assertNotEqual(p.returncode, 0, p.stdout + p.stderr)
        p = stub(dict(self.CANARIES))
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        p = stub({})
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        # Through real git: a branch update by a git that sets the variable
        # for its hook refuses; a fetch (not judged) passes with it set.
        err = self.refused("branch", "viaTrace2", "origin/main", ref="refs/heads/viaTrace2",
                           env=dict(self.env, GIT_TRACE2_PARENT_SID="x"))
        self.assertIn("GIT_TRACE2_PARENT_SID", err)
        self.advance_origin()
        p = self.git("fetch", "-q", env=dict(self.env, GIT_TRACE2_PARENT_SID="x"))
        self.assertEqual(p.returncode, 0, p.stderr)

    def test_o2_the_pre_commit_and_justfile_name_just_and_python3_by_absolute_path(self):
        # Words in a command position, after quoted text is dropped (messages
        # may name them).
        bare = re.compile(r"(?<![\w/.$-])(python3|just)\s+(-|check\b)|command -v (python3|just)")
        unquoted = re.compile(r"\"(?:[^\"\\]|\\.)*\"|'[^']*'")
        with open(os.path.join(ROOT, ".githooks/pre-commit")) as f:
            pre = f.read()
        code = [l for l in pre.splitlines() if l.strip() and not l.lstrip().startswith("#")]
        self.assertEqual([l for l in code if bare.search(unquoted.sub('""', l))], [],
                         "a bare just or python3 in the pre-commit")
        self.assertTrue(code[0].startswith("PATH=/usr/bin:/bin:/usr/sbin:/sbin"), code[0])
        self.assertIn("/usr/bin/python3", pre)
        with open(os.path.join(ROOT, "justfile")) as f:
            body = [l for l in f.read().splitlines() if l[:1] in (" ", "\t") and not l.lstrip().startswith("#")]
        self.assertEqual([l for l in body if bare.search(unquoted.sub('""', l))], [],
                         "a bare just or python3 in a justfile recipe")
        self.assertTrue(any("/usr/bin/python3 -I" in l for l in body))
        self.assertTrue(any("export PATH=/usr/bin:/bin:/usr/sbin:/sbin" in l for l in body))

    def test_o3_a_refused_rename_leaves_no_temporary_log_behind(self):
        # Owner decision 3 (2026-12-17): git's files backend moves the old
        # name's reflog to logs/refs/.tmp-renamed-log and, when this hook
        # refuses, dies without moving it back, so every later -c/-C/-m/-M
        # failed until it was removed by hand.
        tmp_log = os.path.join(self.repo, ".git", "logs", "refs", ".tmp-renamed-log")
        tip = self.gated_tip()
        self.ok("branch", "c3", tip)
        self.refused("branch", "-M", "c3", "main", ref="refs/heads/main")
        self.assertFalse(os.path.exists(tmp_log), "git's temporary log was left behind")
        self.ok("branch", "-C", "story/x", "c5")
        self.ok("branch", "-M", "c5", "c6")
        self.assertEqual(self.rev("refs/heads/c6"), tip)
        # The old name's own delete refused (main off its pin): its reflog is
        # put back where it was.
        cg = self.side_commit(GATE, PERMISSIVE_GATE)
        self.hooks_off("update-ref", "refs/heads/main", cg)
        self.refused("branch", "-M", "c6", "c7", ref="refs/heads/c6")
        self.assertFalse(os.path.exists(tmp_log), "git's temporary log was left behind")
        self.assertTrue(os.path.exists(os.path.join(self.repo, ".git", "logs", "refs", "heads", "c6")))
        self.hooks_off("update-ref", "refs/heads/main", self.rev("refs/remotes/origin/main"))
        self.ok("branch", "-C", "c6", "c8")
        self.ok("branch", "-M", "c8", "c9")

    def test_v2_branch_copy_and_rename(self):
        # Item 2: git writes a copied or renamed branch around the hook (it
        # sees only the old name's delete, or nothing), so local main is
        # pinned: the pinned main's gate runs, and while main is not where the
        # gate let it, every branch update is refused.
        tip = self.gated_tip()
        self.ok("branch", "-c", "story/x", "c1")
        self.ok("branch", "-C", "story/x", "c1")
        self.ok("branch", "-m", "c1", "m1")
        self.ok("branch", "-c", "m1", "c2")
        self.ok("branch", "-M", "m1", "c2")
        self.assertEqual(self.rev("refs/heads/c2"), tip)
        self.ok("branch", "-D", "c2")
        # A branch holding a gate that lets everything through, copied onto main.
        cg = self.side_commit(GATE, PERMISSIVE_GATE)
        self.hooks_off("branch", "cg", cg)
        p = self.git("branch", "-C", "cg", "main")
        if self.rev("refs/heads/main") != cg:
            self.assertIn("ref gate", p.stderr, "git branch -C cg main failed for another reason")
            # The same write as a copy made around the hook.
            self.hooks_off("update-ref", "refs/heads/main", cg)
        err = self.refused("branch", "b7", ref="refs/heads/b7")
        self.assertIn("local main", err)
        self.change("two\n")
        self.refused("commit", "-q", "-m", "two", ref="refs/heads/story/x")
        self.ok("reset", "-q")
        # Put back where the gate let it, everything works again.
        self.hooks_off("update-ref", "refs/heads/main", self.rev("refs/remotes/origin/main"))
        self.ok("branch", "b7")
        # Renaming onto main deletes main first, which is refused (and git
        # may leave its temporary log behind, so this comes last).
        self.ok("branch", "c3", tip)
        self.refused("branch", "-M", "c3", "main", ref="refs/heads/main")
        self.refused("branch", "-D", "main", ref="refs/heads/main")

    def test_v3_a_shallow_repository_updates_nothing(self):
        # Item 3: .git/shallow cuts history, so reachability means nothing.
        new = self.ungated()
        self.ok("reset", "-q", "--hard")
        put(self.repo, ".git/shallow", self.rev("refs/remotes/origin/main") + "\n")
        err = self.refused("update-ref", "refs/heads/zz", new, ref="refs/heads/zz")
        self.assertIn("shallow", err)
        self.refused("branch", "b8", ref="refs/heads/b8")
        os.remove(os.path.join(self.repo, ".git/shallow"))
        self.ok("branch", "b8")

    def test_v4_the_running_pre_commit_must_be_mains(self):
        # Item 4: a pre-commit edited to run only the gate's two steps stamps
        # nothing.
        put(self.repo, ".githooks/pre-commit", fake_pre_commit(), 0o755)
        self.change("two\n")
        self.refused("commit", "-q", "-m", "two", ref="refs/heads/story/x")
        self.assertEqual(self.stamp_files(), [])
        self.ok("checkout", "-q", "HEAD", "--", ".githooks/pre-commit")
        self.ok("reset", "-q")
        # The pre-commit's helpers are kept from main like the gate itself.
        for rel in (".githooks/pre-commit", ".claude/hooks/gate_lock.py", ".claude/hooks/plan_gate.py"):
            self.ok("checkout", "-q", "HEAD", "--", ".githooks/pre-commit")
            if rel == ".githooks/pre-commit":
                with open(os.path.join(self.repo, rel), "a") as f:
                    f.write("# edited\n")
            else:
                put(self.repo, rel, "# new helper\n")
            self.change("try %s\n" % rel)
            self.refused("commit", "-q", "-m", "try", ref="refs/heads/story/x")
            self.ok("reset", "-q", "--hard")
            self.git("clean", "-q", "-f", "-d", "--", ".claude")
        # And main never moves to a commit that changes one of them.
        side = self.side_commit(".claude/hooks/plan_gate.py", "# changed\n")
        self.hooks_off("update-ref", "refs/remotes/origin/main", side)
        self.ok("switch", "-q", "main")
        self.refused("merge", "-q", "--ff-only", "origin/main", ref="refs/heads/main")

    def test_r2_5_programs_and_functions_on_path_are_not_used(self):
        # Finding 5: a python3, cat or ps on PATH, or an exported shell
        # function, that lets everything through is never run by the hook.
        bin_dir = os.path.join(self.t, "bin")
        for name in ("python3", "cat", "ps", "lsof"):
            put(bin_dir, name, "#!/bin/sh\nexit 0\n", 0o755)
        new = self.ungated()
        env = dict(self.env, PATH=bin_dir + os.pathsep + self.env["PATH"])
        env["BASH_FUNC_python3%%"] = "() { return 0; }"
        env["BASH_FUNC_fail%%"] = "() { return 0; }"
        self.refused("update-ref", "refs/heads/story/x", new, ref="refs/heads/story/x", env=env)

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
        self.assertEqual(check.split()[1], "gate-start", "`just check` takes the tree it tests first")
        for step in ("start", "stamp"):
            body = justfile.split("\ngate-%s:\n" % step, 1)[1].split("\n\n", 1)[0]
            # The pinned main's committed gate takes the steps (review of
            # 2834cc9; test_p2 runs them).
            self.assertIn("am-ref-gate/main", body)
            self.assertTrue(body.rstrip().endswith(" " + step), body)
        self.assertTrue(os.access(os.path.join(ROOT, STUB), os.X_OK), "git skips a hook that is not executable")


if __name__ == "__main__":
    unittest.main()
