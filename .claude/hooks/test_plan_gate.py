# Tests for plan_gate.py (owner, 2026-12-14, DR-360): on a story branch, git's
# pre-commit refuses source changes without real failing-test output under the
# plan's "Red run", and source changes made after the plan was finished unless
# it was reopened. Each test commits through the real pre-commit in a scratch
# linked worktree, with a fake `just`.
# Run: python3 .claude/hooks/test_plan_gate.py
import hashlib
import os
import select
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

HOOKS = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HOOKS))
GATE = ".claude/hooks/plan_gate.py"
COPIED = (".githooks/pre-commit", ".claude/hooks/gate_lock.py", GATE, ".claude/worktree-target-dir")
TICKETS = "_bmad-output/initiative-agentic-manager/tickets"
PLAN = TICKETS + "/epic-four/tickets/story-thing-plan.md"
LIB = "crates/am-x/src/lib.rs"

NEXTEST = "        FAIL [   0.934s] (1/1) am-e2e::rule_x a_test\n     Summary [   0.935s] 1 test run: 0 passed, 1 failed\n"
OUTPUTS = {
    "nextest": NEXTEST,
    "compile": 'error[E0599]: no method named `checked` found\nerror: could not compile `am-x` (test "t") due to 1 error\n',
    "libtest": "test a_test ... FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored\n",
    "vitest": " FAIL  src/thing.test.tsx > shows it\n      Tests  1 failed | 3 passed (4)\n",
    "short": "crates/am-x/tests/t.rs:4:5: error[E0425]: cannot find value `x` in this scope\n",
}


def plan(status="in-progress", red="```\n" + NEXTEST + "```\n", extra=""):
    text = "---\ntitle: 'Thing'\nticket: '32'\nstatus: %s\n---\n\n# Plan\n\n" % status
    if red is not None:
        text += "## Red run\n\n" + red
    return text + extra


class PlanGate(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        t = os.path.realpath(self.tmp.name)
        self.main = os.path.join(t, "main")
        self.wt = os.path.join(t, "wt")
        home = os.path.join(t, "home")
        bin_dir = os.path.join(t, "bin")
        for d in (self.main, home, bin_dir):
            os.makedirs(d)
        just = os.path.join(bin_dir, "just")
        with open(just, "w") as f:
            f.write("#!/bin/sh\nexit 0\n")
        os.chmod(just, 0o755)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_") and k != "CARGO_TARGET_DIR"}
        self.env.update(HOME=home, CLAUDECODE="1", PATH=bin_dir + os.pathsep + self.env.get("PATH", "/usr/bin:/bin"),
                        GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t", GIT_COMMITTER_NAME="t",
                        GIT_COMMITTER_EMAIL="t@t")
        self.git("init", "-q", "-b", "main", cwd=self.main)
        for rel in COPIED:
            src = os.path.join(ROOT, rel)
            if os.path.exists(src):
                dst = os.path.join(self.main, rel)
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                shutil.copy(src, dst)
        # A runner with little free disk must not decide these tests.
        lock = os.path.join(self.main, ".claude", "hooks", "gate_lock.py")
        with open(lock) as f:
            helper = f.read()
        marker = 'if __name__ == "__main__":'
        with open(lock, "w") as f:
            f.write(helper.replace(marker, "def free_bytes(path):\n    return 10**15\n\n\n" + marker))
        # The pre-commit runs `just` only from fixed install locations, never
        # from PATH (owner decision 2, 2026-12-17); this copy runs the stub.
        hook = os.path.join(self.main, ".githooks", "pre-commit")
        with open(hook) as f:
            text = f.read()
        fixed = "/opt/homebrew/bin/just /usr/local/bin/just /usr/bin/just"
        self.assertIn(fixed, text)
        with open(hook, "w") as f:
            f.write(text.replace(fixed, '"%s"' % just))
        os.chmod(hook, 0o755)
        self.write(TICKETS + "/tickets.toml", '[[epic]]\nid = 4\nslug = "epic-four"\n', self.main)
        self.write(LIB, "pub fn one() {}\n", self.main)
        self.write("docs/note.md", "note\n", self.main)
        self.git("add", "-A", cwd=self.main)
        self.git("-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "base", cwd=self.main)
        self.git("config", "core.hooksPath", os.path.join(self.main, ".githooks"), cwd=self.main)
        self.git("worktree", "add", "-q", "-b", "story/4-32", self.wt, cwd=self.main)

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *args, cwd):
        subprocess.run(["git", *args], cwd=cwd, env=self.env, check=True,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE)

    def write(self, rel, text, base=None):
        path = os.path.join(base or self.wt, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(text)

    def read(self, rel):
        with open(os.path.join(self.wt, rel)) as f:
            return f.read()

    def set_status(self, status):
        lines = self.read(PLAN).split("\n")
        lines = ["status: " + status if l.startswith("status:") else l for l in lines]
        self.write(PLAN, "\n".join(lines))

    def commit(self, *args, add=True):
        if add:
            self.git("add", "-A", cwd=self.wt)
        return subprocess.run(["git", "commit", "-q", "-m", "m", *args], cwd=self.wt, env=self.env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)

    def finish(self):
        return subprocess.run([sys.executable, "-I", os.path.join(self.wt, GATE), "finish",
                               os.path.join(self.wt, PLAN)], cwd=self.wt, env=self.env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)

    def change_source(self, text="pub fn two() {}\n", rel=LIB):
        self.write(rel, text)

    def assert_ok(self, result):
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def assert_refused(self, result, why):
        self.assertNotEqual(result.returncode, 0, "accepted: " + result.stdout)
        self.assertIn(why, result.stderr)

    # What is judged.
    def test_other_branches_are_not_judged(self):
        self.git("checkout", "-q", "-b", "fix/thing", cwd=self.wt)
        self.change_source()
        self.assert_ok(self.commit())

    def test_no_source_change_is_not_judged(self):
        self.write(PLAN, plan(red=None))
        self.write("docs/note.md", "changed\n")
        self.assert_ok(self.commit())

    def test_source_without_a_plan_is_refused(self):
        self.change_source()
        self.assert_refused(self.commit(), "no plan")

    def test_web_and_xtask_sources_count(self):
        for rel in ("web/src/a.ts", "xtask/src/main.rs", "web/app.js", "web/index.html", "crates/am-x/build.rs",
                    "xtask/build.rs", "crates/am-x/migrations/user/0001.sql", "templates/roles/x/seats/x.md"):
            with self.subTest(rel):
                self.change_source("x\n", rel)
                self.assert_refused(self.commit(), "no plan")
            # Each path is judged alone.
            self.git("reset", "-q", "--hard", cwd=self.wt)
            self.git("clean", "-qfd", cwd=self.wt)

    # The red run.
    def test_a_heading_alone_is_refused(self):
        for red in ("", "(logged below once the tests above are written and run)\n"):
            with self.subTest(red=red):
                self.write(PLAN, plan(red=red))
                self.change_source()
                self.assert_refused(self.commit(), "failing-test output")

    def test_a_prose_summary_is_refused(self):
        self.write(PLAN, plan(red="`cargo nextest run` fails to compile, as expected: error[E0599] on `x`.\n"))
        self.change_source()
        self.assert_refused(self.commit(), "failing-test output")

    def test_real_output_is_accepted(self):
        for n, (name, output) in enumerate(OUTPUTS.items()):
            with self.subTest(name):
                self.write(PLAN, plan(red="```\n" + output + "```\n"))
                self.change_source("pub fn n%d() {}\n" % n)
                self.assert_ok(self.commit())

    def test_output_outside_the_red_run_does_not_count(self):
        self.write(PLAN, plan(red="(later)\n", extra="\n## Verification\n\n```\n" + NEXTEST + "```\n"))
        self.change_source()
        self.assert_refused(self.commit(), "failing-test output")

    # Finishing and reopening.
    def test_finished_by_hand_is_refused(self):
        self.write(PLAN, plan(status="built"))
        self.change_source()
        self.assert_refused(self.commit(), "plan_gate.py finish")

    def test_finished_with_the_command_is_accepted(self):
        self.write(PLAN, plan())
        self.change_source()
        self.assert_ok(self.finish())
        self.assertIn("status: built", self.read(PLAN))
        self.assertIn("source_seal: ", self.read(PLAN))
        self.assert_ok(self.commit())

    def test_a_change_after_finish_is_refused_until_reopened(self):
        self.write(PLAN, plan())
        self.change_source()
        self.assert_ok(self.finish())
        self.change_source("pub fn three() {}\n")
        self.assert_refused(self.commit(), "after the plan was finished")
        self.set_status("in-review")
        self.assert_ok(self.commit())

    def test_a_new_file_after_finish_is_refused(self):
        self.write(PLAN, plan())
        self.change_source()
        self.assert_ok(self.finish())
        self.change_source("pub fn extra() {}\n", "crates/am-x/src/extra.rs")
        self.assert_refused(self.commit(), "after the plan was finished")

    def test_commit_all_takes_in_the_late_change(self):
        self.write(PLAN, plan())
        self.change_source()
        self.assert_ok(self.finish())
        self.git("add", "-A", cwd=self.wt)
        self.change_source("pub fn late() {}\n")
        self.assert_refused(self.commit("-a", add=False), "after the plan was finished")

    def test_finishing_again_needs_a_reopen(self):
        self.write(PLAN, plan())
        self.change_source()
        self.assert_ok(self.finish())
        self.change_source("pub fn three() {}\n")
        self.assert_refused(self.finish(), "reopen")
        self.set_status("in-review")
        self.assert_ok(self.finish())
        self.assertEqual(self.read(PLAN).count("- finished "), 2, self.read(PLAN))
        self.assert_ok(self.commit())

    def test_the_plan_as_committed_must_be_the_plan_on_disk(self):
        self.write(PLAN, plan())
        self.git("add", "-A", cwd=self.wt)
        self.change_source()
        self.assert_ok(self.finish())
        self.git("add", LIB, cwd=self.wt)
        self.assert_refused(self.commit(add=False), "stage the plan")

    def test_finished_by_hand_cannot_be_sealed_without_a_reopen(self):
        self.write(PLAN, plan(status="built"))
        self.change_source()
        self.assert_refused(self.finish(), "reopen")

    def test_a_second_open_plan_does_not_hide_a_finished_one(self):
        self.write(PLAN, plan())
        self.change_source()
        self.assert_ok(self.finish())
        self.write(PLAN.replace("thing", "draft"), plan(status="draft"))
        self.change_source("pub fn three() {}\n")
        self.assert_refused(self.commit(), "after the plan was finished")

    def test_finish_seals_what_is_on_disk(self):
        # A same-size edit in the tick of the last index write ("racy git"):
        # only the index's own time tells git to read the file again.
        self.git("config", "core.trustctime", "false", cwd=self.wt)
        then = time.time_ns() - 100 * 10**9
        lib = os.path.join(self.wt, LIB)
        self.write(PLAN, plan())
        self.change_source("pub fn aaa() {}\n")
        os.utime(lib, ns=(then, then))
        self.git("add", "-A", cwd=self.wt)
        self.change_source("pub fn bbb() {}\n")
        os.utime(lib, ns=(then, then))
        index = subprocess.run(["git", "rev-parse", "--git-path", "index"], cwd=self.wt, env=self.env, check=True,
                               stdout=subprocess.PIPE, universal_newlines=True).stdout.strip()
        os.utime(os.path.join(self.wt, index), ns=(then, then))
        self.assert_ok(self.finish())
        self.assert_ok(self.commit())

    def test_a_sealed_plan_stays_finished_unless_reopened(self):
        self.write(PLAN, plan())
        self.change_source()
        self.assert_ok(self.finish())
        self.change_source("pub fn three() {}\n")
        for status in ("review", "Done", "complete", "ready"):
            with self.subTest(status):
                self.set_status(status)
                self.assert_refused(self.commit(), "after the plan was finished")
        self.set_status("in-progress")
        self.assert_ok(self.commit())

    def test_an_old_finished_plan_says_what_to_do(self):
        self.write(PLAN.replace("thing", "old"), plan(status="done", red=""))
        self.write(PLAN, plan())
        self.change_source()
        self.assert_refused(self.commit(), "mark it dropped")

    # Branch names.
    def test_a_suffixed_story_branch_is_the_storys(self):
        self.git("checkout", "-q", "-b", "story/4-32-fix", cwd=self.wt)
        self.write(PLAN, plan(red=""))
        self.change_source()
        self.assert_refused(self.commit(), "failing-test output")

    def test_an_unreadable_story_branch_name_is_refused(self):
        self.git("checkout", "-q", "-b", "story/next", cwd=self.wt)
        self.change_source()
        self.assert_refused(self.commit(), "story/<epic>-<story>")

    def test_a_tag_of_the_same_name_changes_nothing(self):
        self.git("tag", "story/4-32", cwd=self.wt)
        self.change_source()
        self.assert_refused(self.commit(), "no plan")

    # Merges. The story is finished and committed, then main moves on.
    def merge_setup(self, main_files, story_note=None):
        self.write(PLAN, plan())
        self.change_source()
        self.assert_ok(self.finish())
        self.assert_ok(self.commit())
        for rel, text in main_files.items():
            self.write(rel, text, self.main)
        self.git("add", "-A", cwd=self.main)
        self.git("-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "main moves", cwd=self.main)
        self.git("update-ref", "refs/remotes/origin/main", "main", cwd=self.main)
        if story_note:
            self.write("docs/note.md", story_note)
            self.assert_ok(self.commit())

    def merge(self, *args):
        return subprocess.run(["git", "merge", *args], cwd=self.wt, env=self.env, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, universal_newlines=True)

    def test_a_docs_conflict_with_main_is_not_judged(self):
        self.merge_setup({"docs/note.md": "main\n", "crates/am-x/src/other.rs": "pub fn m() {}\n"}, "story\n")
        self.assertNotEqual(self.merge("origin/main").returncode, 0)
        self.write("docs/note.md", "both\n")
        self.assert_ok(self.commit())

    def test_a_source_conflict_with_main_is_judged(self):
        self.merge_setup({LIB: "pub fn main_side() {}\n"})
        self.assertNotEqual(self.merge("origin/main").returncode, 0)
        self.change_source("pub fn both() {}\n")
        self.assert_refused(self.commit(), "after the plan was finished")

    def test_an_edit_slipped_into_a_merge_is_judged(self):
        self.merge_setup({"crates/am-x/src/other.rs": "pub fn m() {}\n"})
        self.assert_ok(self.merge("--no-commit", "--no-ff", "origin/main"))
        self.change_source("pub fn slipped() {}\n")
        self.assert_refused(self.commit(), "after the plan was finished")

    def test_a_merge_of_another_branch_is_judged(self):
        self.merge_setup({"docs/note.md": "main\n"})
        self.git("checkout", "-q", "-b", "wip", cwd=self.main)
        self.write("crates/am-x/src/wip.rs", "pub fn w() {}\n", self.main)
        self.git("add", "-A", cwd=self.main)
        self.git("-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "wip", cwd=self.main)
        self.assert_ok(self.merge("--no-commit", "--no-ff", "wip"))
        self.assert_refused(self.commit(), "after the plan was finished")

    def test_a_dropped_plan_is_refused(self):
        self.write(PLAN, plan(status="dropped"))
        self.change_source()
        self.assert_refused(self.commit(), "dropped")

    # Story 5.32 (DR-475): `git commit` may start git's automatic maintenance,
    # which goes on in the background, writing under `objects`, after the
    # commit has returned; tearDown then fails with "Directory not empty:
    # 'objects'". Here there is work for it (three loose objects in the folder
    # git samples, with gc.auto at 1) and git's own pre-auto-gc hook holds it
    # open, writing, so any that a commit starts meets tearDown.
    def test_a_commit_leaves_no_background_work_for_teardown_to_meet(self):
        objects = os.path.join(self.main, ".git", "objects")
        writing = os.path.join(self.main, "writing")
        self.write(".githooks/pre-auto-gc", """#!/bin/sh
end=$(($(date +%%s) + 3))
while [ "$(date +%%s)" -lt "$end" ]; do
    : > '%s'
    n=0
    while [ "$n" -lt 100 ]; do
        : > '%s'/held-"$n"
        n=$((n + 1))
    done
done
""" % (writing, objects), self.main)
        os.chmod(os.path.join(self.main, ".githooks", "pre-auto-gc"), 0o755)
        for key, value in (("maintenance.strategy", "none"), ("maintenance.gc.enabled", "true"), ("gc.auto", "1")):
            self.git("config", key, value, cwd=self.main)
        blobs = (b"%d\n" % n for n in range(10**6))
        sampled = (b for b in blobs if hashlib.sha1(b"blob %d\0" % len(b) + b).hexdigest().startswith("17"))
        for _ in range(3):
            subprocess.run(["git", "hash-object", "-w", "--stdin"], cwd=self.main, env=self.env, check=True,
                           input=next(sampled), stdout=subprocess.PIPE)
        self.write("docs/note.md", "changed\n")
        self.git("add", "-A", cwd=self.wt)
        # Everything the commit starts inherits the pipe's write end, so the
        # read end is at its end only once no such process is left.
        left, held = os.pipe()
        self.assert_ok(subprocess.run(["git", "commit", "-q", "-m", "m"], cwd=self.wt, env=self.env, pass_fds=(held,),
                                      stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True))
        os.close(held)
        # git may have run the hook before the commit returned too. If a
        # process is left, let it get as far as writing, then leave the
        # folder to tearDown.
        started = os.path.exists(writing)
        if started:
            os.remove(writing)
        while not os.path.exists(writing) and not select.select([left], [], [], 0.01)[0]:
            pass
        os.close(left)
        self.assertFalse(started or os.path.exists(writing), "the commit started git's automatic maintenance")


if __name__ == "__main__":
    unittest.main()
