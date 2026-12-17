---
title: 'DR-383: the ref gate, a git reference-transaction hook that refuses an ungated branch update'
status: in-progress
---

# DR-383: the ref gate (plan)

Branch `story/ref-txn` off `origin/main` (0742ba4), worktree
`.claude/worktrees/reftxn`. Owner-approved 2026-12-16, relayed by the
manager; follows DR-372 (its review round 2 recommendation). One story, no new
crate, no new dependency. Nothing in `.claude/hooks/check_before_commit.py`
is relaxed here.

**Owner decision (2026-12-16):** the ref gate is not a wall against an agent
running as the same user (it can write ref files, the stamp folder or git's
config directly). CI on every PR plus main's branch protection is the real
wall; the ref gate keeps ungated commits off branches by every git route.

## Why

`check_before_commit.py` recognises a commit from the Bash command's text.
DR-372 lists the routes that text cannot see (built names, scripts it cannot
read, config already on disk, start-up files, `commit-tree`, `cherry-pick`,
`rebase`, `merge`, ...). Every one of them ends the same way: a branch ref is
moved to a commit the gate never tested. git's `reference-transaction` hook
runs for every ref update, whatever command or program asked for it, in the
states `preparing`, `prepared`, `committed` and `aborted`, reading
`<old> <new> <ref>` lines; a non-zero exit in `prepared` aborts the update.
So the check moves from "what does the command say" to "what does the branch
get".

## Design

### Pieces

- `.githooks/reference-transaction` (sh, executable): the stub git runs.
  `preparing`, `committed`, `aborted`: exit 0 at once (only `prepared`
  decides; refs are locked and symbolic refs resolved there). It reads the
  lines; when none names a `refs/heads/` ref it exits 0 (fetch, tags, stash,
  HEAD moves cost no python). Otherwise it loads the gate's code **from the
  local `main` branch's committed blob** (`git cat-file blob
  refs/heads/main:.claude/hooks/ref_gate.py`) and runs it with `python3 -I -c`.
  So an edited worktree copy of the gate changes nothing until it is reviewed,
  merged and pulled. Bootstrap: while local `main` exists but does not hold
  the file yet (until this PR is merged and pulled), the worktree's own copy
  runs. No local `main`, no python3, an unreadable blob, any error: refused
  (fail closed), with a message that starts `ref gate:`.
- `.claude/hooks/ref_gate.py`: two modes.
  - `stamp` (the gate's last step): computes the tree of the working tree
    exactly as `git add -A` would stage it (a temporary index seeded from
    HEAD; `.claude/worktrees/` left out), and writes a stamp
    `{v, branch, head, tree, time}` to
    `<git common dir>/am-ref-gate/<sha256(branch, head, tree)>.json`
    (atomic rename). `branch` is HEAD's symbolic ref (`HEAD` when detached,
    which never matches a branch). Stamps older than 20 minutes are pruned.
  - `txn <state>`: the judge (below). Stamps used by an accepted transaction
    are deleted (single use) only when every line of it is accepted.
- `justfile`: a `gate-stamp` recipe (`python3 -I .claude/hooks/ref_gate.py
  stamp`) and `check` ends with it, so the stamp is written only after every
  other check is green. `.githooks/pre-commit` is **not** changed (the Claude
  commit hook refuses an agent commit whose pre-commit differs from main's);
  it already runs `just check`, which now ends with the stamp.

### The judge, per line, in `prepared`

1. A ref outside `refs/heads/` (remote-tracking refs from fetch and push,
   tags, `refs/stash`, `HEAD`, notes, bisect, rewritten): allowed.
2. A branch made a symbolic ref (`ref:` value): refused.
3. A branch deleted: allowed, except local `main`.
4. The value does not change: allowed.
5. Not a commit (a tree, blob or tag object): refused.
6. Local `main`: only to a commit that is an ancestor of
   `refs/remotes/origin/main` (`git pull --ff-only`, `git merge --ff-only
   origin/main`); nothing else, stamp or not.
7. A commit already reachable from a local branch or from
   `refs/remotes/origin/*`: allowed (branch creation from origin/main,
   `worktree add -b`, rename, reset back, fast-forward to another branch).
   Correction (review round 1): this is not true on day one. Every branch
   that exists when the hook goes live (old `worktree-agent-*` branches
   among them) is trusted as it stands; only later moves went through this
   hook (residual (g)).
8. Documents-only: the branch exists, the new commit's parents are the
   current tip (a commit) or the tip's parents (an amend), and every path that
   differs from the tip is under `docs/` or `_bmad-output/` (AGENTS.md: such
   commits use `--no-verify`).
9. A stamp: the key (branch, current tip, the commit's tree) has a stamp, at
   most 10 minutes old (and not from the future), whose fields match, and the
   commit's first parent is the current tip (a commit or a merge) or its
   parents are the tip's parents (an amend); a new branch's commit must be a
   root commit.
10. Anything else: refused, with what is allowed and how to redo it.

### Decided cases

| Route | Result | Why |
|---|---|---|
| `git commit` (pre-commit green) | allowed | the stamp |
| `git commit --no-verify` / `-n` of code | refused | pre-commit did not run, no stamp |
| `--no-verify` documents-only | allowed | rule 8, the owner's documents-only rule |
| part-staged commit (index differs from the working tree the gate tested) | refused | another tree; stage everything |
| `git commit --amend` through the gate | allowed | amend parents |
| `git merge` (clean, no conflicts) | refused | git runs no pre-commit for it; use `git merge --no-commit <x>` then `git commit` |
| `git merge --ff-only`, ff pull | allowed | rule 7 |
| `cherry-pick`, `revert`, `rebase` with new commits, `am`, `commit-tree` + `update-ref`, `reset --hard <ungated>`, `push . X:refs/heads/y` | refused | no stamp |
| `git fetch`, `git push` (remote-tracking refs) | allowed | rule 1 |
| local `main` fast-forward to origin/main | allowed | rule 6 |
| local `main` to anything else, or deleted | refused | rule 6, 3 |
| branch create at a known commit, rename, delete, reset to a known commit | allowed | rules 3, 7 |
| tags (light or annotated), stash | allowed | rule 1; a branch made from an ungated tag is refused |
| `git worktree add -b x <path> origin/main`, of an existing branch | allowed | rule 7 |
| `git fetch origin main:main` | may be refused | the remote-tracking ref is not committed yet in the same transaction; use `git pull --ff-only` |

A clean `git merge` is refused rather than gated by a new `pre-merge-commit`
hook: during `pre-merge-commit` git has not written `MERGE_HEAD` yet, and the
plan gate needs it to judge a merge of origin/main, so running pre-commit
there would wrongly judge main's changes as the story's.

### Install and the owner

- Nothing new to install: `core.hooksPath` already names `.githooks` (here the
  main checkout's, absolute), so the hook is live in every worktree as soon as
  the main checkout holds the stub, i.e. after this PR merges and the manager
  pulls main (`git pull --ff-only`, which rule 6 allows).
- Branches cut before this merges have no `gate-stamp` in their justfile, so
  once the hook is live their next code commit is refused. Take main in with
  `git merge --no-commit origin/main` then `git commit`: that commit's gate
  runs the merged justfile, which stamps.
- The gate writes stamps under the git common dir (`.git/am-ref-gate/`).
- The first gated commit after a pull pays nothing extra: the stamp is one
  `git add -A` into a temporary index.
- Recovery if the gate on main is ever broken: every branch update is refused
  (fail closed); the owner runs, in a terminal, `git -c core.hooksPath=/dev/null
  pull --ff-only` in the main checkout to take the fix, then writes main's
  new id into the pin: `git rev-parse refs/heads/main > "$(git rev-parse
  --git-common-dir)/am-ref-gate/main"` (owner order after ddd59e6; never
  removes it, since with no pin a forged origin/main chooses the gate).
  The same applies when main was moved around the hook: put it back with
  `git -c core.hooksPath=/dev/null update-ref refs/heads/main <pinned commit>`.

### What it does not stop (residuals, DR-383)

Same user, same files: nothing here is unforgeable by a program that sets
out to forge it.

- (a) A remote-tracking ref written by `update-ref refs/remotes/origin/...`
  or by a fetch from a local path into `refs/remotes/origin/*` (rule 7 trusts
  them for any branch but main). Since review round 1 a stamp must name the
  live `git commit` process making the update, so a file written by hand
  needs that process's id and start time, and a process that fakes the
  `git commit` and `pre-commit` words of its ancestors (`exec -a`) can still
  make one (residual (h)).
- (b) Turning the hook off: `-c core.hooksPath=...`, `GIT_CONFIG_*`,
  `git config core.hooksPath`, editing or removing the main checkout's
  `.githooks/reference-transaction`, or its executable bit (git then skips
  it silently). The text hook already refuses the first three for agents; the
  stub file and its mode are not checked by anything yet.
- (c) A push that never moves a local branch: `git push origin <sha>:refs/heads/x`
  and `gh api` (a commit made on GitHub) put ungated commits on the server; CI
  still runs on every PR, and main is protected.
- (d) Closed in review round 1: a `just check` (or `gate-stamp`) run outside
  git commit's pre-commit writes no stamp, so the plan gate is not skipped
  that way.
- (e) git older than 2.28 has no reference-transaction hook.
- (f) With a relative `core.hooksPath` (`just install-hooks` sets
  `.githooks`), `git push . X:refs/heads/y` slips past: receive-pack runs
  hooks from the git dir, where `.githooks` is not found. This main checkout
  uses the absolute path, which catches it (the tests use it too). Changing
  `install-hooks` to an absolute path is an owner question (DR-384).
- (g) Day one: every branch that exists when the hook goes live is trusted
  by rule 7 as it stands (old `worktree-agent-*` branches among them).
  Recommendation: the manager deletes stale local branches before pulling
  this in.
- (h) The stamp's binding to a real gate run rests on process facts the same
  user can fake (argument words, `exec -a`); it stops `ref_gate.py stamp` or
  `just gate-stamp` run by hand, and a stamp file written by hand, not a
  program built to imitate the chain. Not closable without a privilege
  boundary (another user, a keychain item behind a prompt, or the server);
  owner question in DR-384.
- (i) A gitignored file added with `git add -f` is left out of the stamped
  tree (it is built from `git add -A`), so such a commit is refused (a false
  refusal, fail closed).
- (j) A documents-only commit may edit a plan's status or "Red run" without
  `plan_gate.py finish`; the plan gate judges only source changes.

## Green run notes

First gate run with the implementation: 21 of 24 passed. Fixed: (1) a gate
that crashes printed only a Python traceback; the stub now adds a `ref gate:`
line on any non-zero exit. (2) The cherry-pick test picked onto the same
base, so git made side's own commit byte for byte, already on a branch, and
the gate rightly allowed it; the test now diverges first. (3) `push .` found
no hook under a relative `core.hooksPath` (residual (f)); the tests now use
the absolute path, as the main checkout does.

## What the text-matching hook can relax once this lands

Recommendation only; **nothing is relaxed in this story**. Once the ref gate
is merged and live in the main checkout, the job of
`check_before_commit.py` shrinks from "see every commit" to "keep the ref gate
and pre-commit switched on, and keep commits in the shape the gate needs".

Can be relaxed (the ref gate refuses the outcome whatever the text says):

1. Script reading for the words git and commit (DR-372 (a), finding 10): an
   untracked or edited script, inline interpreter code, files named on an
   unparsable line. Relaxing it also lets an agent run edited hook tests
   directly (today only the gate can).
2. Refusals of text the hook cannot parse (`case`, `select`, `for ((...))`,
   nesting, backticks, `$`/glob words) when the reason is only "it might hide
   a commit".
3. Launcher walking for commit detection (`caffeinate`, `stdbuf`, `nohup`,
   `script`, `osascript`, `open -a Terminal`, unknown programs given
   `commit`), and the short list of programs allowed to see "git" and
   "commit" (the false positives such as `git log | sed 's/commit/x/'`).
4. Start-up variables (DR-372 A: `BASH_ENV`, `ENV`, `ZDOTDIR`, `PS4`,
   `PYTHONSTARTUP`, `NODE_OPTIONS`, ...) and gh aliases, extensions,
   `gh repo clone|fork|create -- <args>` checks (B, C): they mattered only as
   ways to run a hidden commit.
5. Git subcommands outside the hook's list (an alias such as `git st`):
   refusing them for commit detection becomes unnecessary.
6. `--no-verify` documents-only reading: the ref gate decides it from the
   commit itself (rule 8), which is exact; the text check can stay as an
   early message or go.

Must stay (the ref gate depends on them, or they guard something else):

- `core.hooksPath` resolving to the repository's `.githooks` and the
  pre-commit being present, executable and equal to main's (extend it to
  `.githooks/reference-transaction`: present, executable, equal to main's).
- Refusing `-c`/`--config-env`/`GIT_CONFIG_*`/`git config` writes that touch
  `core.hooksPath` or other keys that run programs, `GIT_DIR`-style variables,
  and `PATH` changes that would swap git or python3.
- The gate's own rules: a commit runs alone, in plain form, in a linked
  worktree, with its own build dir, the lock and the disk floor (those are
  about the build cache, not about seeing commits).
- `gh api` and `git push <sha>:refs/heads/x` (residual (c)): neither hook sees
  them today; keep whatever the text hook does there.
- Writes into `.git/am-ref-gate/` and `refs/remotes/` (residual (a)): add,
  not relax: refuse Edit/Write under `**/.git/**` in Claude Code's permission
  rules and refuse Bash text that names `am-ref-gate` or writes
  `refs/remotes/`.

Recommendation: after one week of the ref gate live without a false refusal,
relax items 1 to 5 in one owner-approved PR (it shrinks the hook by roughly
half and removes most false positives), keep the "must stay" list, and add the
two tightenings above in the same PR.

## Owner questions (conservative default built)

1. Clean `git merge` and `git pull` (non-ff) are refused; the way is
   `git merge --no-commit` then `git commit`. Alternative: a
   `pre-merge-commit` hook plus a plan-gate change to read the merge heads
   from the hook's own state. Recommendation: keep the refusal.
2. `rebase`, `cherry-pick` and `revert` are refused (their commits never ran
   the gate). Recommendation: keep; redo as `--no-commit` plus `git commit`.
3. Local `main` moves only to origin/main and is never deleted, even with a
   stamp (the owner commits to main only through PRs). Recommendation: keep.
4. A part-staged commit is refused after the full gate ran (the gate tests the
   working tree). Recommendation: keep; an early refusal in pre-commit would
   be an owner edit of `.githooks/pre-commit`.
5. Should `check_before_commit.py` also require
   `.githooks/reference-transaction` to be present, executable and equal to
   main's? Recommendation: yes, as the first follow-up (an owner-approved hook
   change).
6. Should `just install-hooks` set an absolute `core.hooksPath` (residual
   (f))? Recommendation: yes, together with question 5 (the text hook's
   allowed set must accept it).
7. (Review round 1) The stamp cannot be made unforgeable against a program
   running as the same user (residual (h)). Accept, or move the proof behind
   a privilege boundary (a second macOS user owning the stamp folder, a
   keychain item behind a prompt, a server-side check)? Recommendation:
   accept for now; CI re-runs the gate on every PR and main is protected.
8. (Review round 1) A gate change (`ref_gate.py` or the stub) reaches local
   main only when the owner pulls with hooks off
   (`git -c core.hooksPath=/dev/null pull --ff-only`). Recommendation: keep.

## Tests first

`.claude/hooks/test_ref_gate.py` (run by `just hook-tests` inside the gate;
real scratch repositories, the stub and gate copied in, a fake pre-commit that
ends with `ref_gate.py stamp` like `just check`): update without a stamp
refused (`update-ref`, `branch`, `reset --hard`, `push .`); a stamp accepted
once and a replay refused; a stamp for another tree, branch or parent
refused; an expired or unreadable stamp refused; `commit --no-verify` refused;
documents-only `--no-verify` accepted and mixed refused; part-staged
refused; amend through the gate accepted, `--amend --no-verify` refused;
cherry-pick, revert and rebase refused; clean merge refused, `--no-commit`
then commit accepted; fetch, `merge --ff-only`, `pull --ff-only` of main and
push accepted; main to anything else or deleted refused; branch create,
rename, delete and resets to known commits accepted; tags and stash accepted,
a branch from an ungated tag refused; `worktree add` accepted from origin and
refused from an ungated commit, a linked worktree's commit gated the same way;
the copy on main runs, not an edited worktree copy; the worktree copy runs
while main lacks the gate; fail closed with no local main, a broken gate on
main, no python3, unreadable input and an unknown state; the justfile's
`check` ends with `gate-stamp` and the stub is executable.

## Red run

The sanctioned red run (owner, 2026-12-16): a commit attempt with only the
tests and this plan staged (`git -C <worktree> commit -F <file>`); git's
pre-commit ran `just check`, everything before `hook-tests` was green, and the
new test file failed (24 of 24, the hook and gate do not exist yet). The other
three hook test files: 124, 41 and 28 tests OK.

```
hook-tests: .claude/hooks/test_ref_gate.py
EEEEEEEEEEEEEEEEEEEEEEEE
======================================================================
ERROR: test_a_broken_gate_on_main_fails_closed (__main__.RefGate.test_a_broken_gate_on_main_fails_closed)
----------------------------------------------------------------------
Traceback (most recent call last):
  File ".../reftxn/.claude/hooks/test_ref_gate.py", line 60, in setUp
    install(self.seed)
  File ".../reftxn/.claude/hooks/test_ref_gate.py", line 40, in install
    shutil.copy(os.path.join(ROOT, rel), dst)
FileNotFoundError: [Errno 2] No such file or directory: '.../reftxn/.githooks/reference-transaction'
(the same for the other 23 tests)
----------------------------------------------------------------------
Ran 24 tests in 0.388s

FAILED (errors=24)
error: recipe `hook-tests` failed with exit code 1
pre-commit: 'just check' is red; commit refused. Fix it and commit again.
```

## Review round 1 (2026-12-16, security review of PR 207)

Fixed:

1. (critical) Case-variant ref names: on APFS `refs/Heads/main`,
   `refs/HEADS/x` and `refs/heads/MAIN` name the same files as the real
   branches. The stub now passes to the gate every update that is not
   plainly a tag, remote-tracking ref, note, bisect, rewritten, worktree or
   prefetch ref, `refs/stash` or an all-capitals ref such as `HEAD`, spelled
   exactly (`LC_ALL=C`). The gate refuses any ref outside those namespaces
   and `refs/heads/` (`refs/Heads/`, `refs/foo/`, `worktrees/<id>/refs/...`),
   any branch that equals local main or another branch ignoring case, and
   `refs/replace/` (`git replace` would swap the objects the gate reads); the
   stub and gate run git with `GIT_NO_REPLACE_OBJECTS=1`.
2. (high) Laundering through extra parents: documents-only now needs the
   parents to be exactly the tip (or the tip's own, an amend); a stamped
   commit's parents after the first must already be on a branch or origin.
3. (high) A stamp with no gate: `start` and `stamp` write only inside git
   commit's pre-commit, found by walking the process's ancestors: a process
   whose words name a `pre-commit` hook, then the nearest `git` process,
   which must be a `git commit` whose working folder is this worktree's top.
   Anywhere else (a run by hand, `just gate-stamp`, CI) they print that
   nothing is stamped and exit 0. The stamp records that git process's id
   and start time, and the ref gate accepts it only from that same process
   (the stub passes its parent's id). So a stamp is good only for the commit
   whose pre-commit wrote it. Strongest shown, not unforgeable: residual (h),
   owner question DR-384 (8).
4. (medium) The tree tested: `just check` now starts with `gate-start`,
   which records the working tree's tree; `gate-stamp` stamps only if it is
   unchanged at the end, else the gate is red.
5. (medium) Local main: a move must also keep main's `ref_gate.py` and stub
   byte for byte (they run the gate), so neither a forged `origin/main` nor a
   real fetch of a gate change switches it off. A gate change reaches local
   main only when the owner pulls with hooks off
   (`git -c core.hooksPath=/dev/null pull --ff-only`). When old main has no
   gate yet (installing this PR), the move is allowed.
6. (low) Recorded: residuals (g), (i), (j); the rule 7 correction.

Tests added (`test_r1_*` and two reworked): case variants and unknown refs
(`refs/HEADS/evil`, `refs/Heads/main`, `refs/heads/MAIN`, `refs/heads/Story/x`,
`refs/foo/bar`, `refs/Tags/t`, `git replace`); a stash commit with three
parents and docs-only first-parent diff, and its third parent as a branch;
a merge whose second parent is ungated; start and stamp by hand (also under
`sh -c`) write nothing, then `stash create` + `update-ref` and
`--no-verify` refused; a hand-written stamp refused; a stamp edited after the
gate (time, branch, head, tree, git process, start time, version, not JSON)
refused; a tree changed while the gate runs refused; main refusing a real
fetch that changes the gate and a forged origin/main that changes the stub;
a replayed commit refused; `check` starts with `gate-start`.

### Red run (review round 1)

The sanctioned red run: a commit attempt with only the tests staged, the old
gate in the working tree. Everything before `hook-tests` was green; the other
hook test files 124, 41 and 28 OK.

```
hook-tests: .claude/hooks/test_ref_gate.py
.F.FFFF..FFF..F.FF...FFF..FF..F
FAIL: test_r1_2_documents_only_needs_exactly_the_tip_as_parent (__main__.RefGate.test_r1_2_documents_only_needs_exactly_the_tip_as_parent)
AssertionError: 0 == 0 : git update-ref refs/heads/story/x 11013de4075420bfaee69a6bdd6efd1582e1367b was accepted:
FAIL: test_r1_5_local_main_keeps_its_gate_on_a_real_fetch (__main__.RefGate.test_r1_5_local_main_keeps_its_gate_on_a_real_fetch)
AssertionError: 0 == 0 : git merge -q --ff-only origin/main was accepted:
FAIL: test_r1_3_a_gate_step_outside_a_commit_stamps_nothing (__main__.RefGate.test_r1_3_a_gate_step_outside_a_commit_stamps_nothing)
AssertionError: 1 != 0 : ref gate: RuntimeError: usage: ref_gate.py txn <state> | stamp; refused (fail closed, DR-383).
FAIL: test_the_gate_ends_with_the_stamp_and_the_hook_is_executable (__main__.RefGate.test_the_gate_ends_with_the_stamp_and_the_hook_is_executable)
AssertionError: 'fmt-check' != 'gate-start'
FAIL: test_a_commit_through_the_gate_is_accepted (__main__.RefGate.test_a_commit_through_the_gate_is_accepted)
AssertionError: 1 != 0 : git commit -q -m two failed:
ref gate: RuntimeError: usage: ref_gate.py txn <state> | stamp; refused (fail closed, DR-383).
(13 more fail the same way: the fake pre-commit's new `start` step does not exist yet)
Ran 31 tests in 17.027s
FAILED (failures=17)
error: recipe `hook-tests` failed with exit code 1
pre-commit: 'just check' is red; commit refused. Fix it and commit again.
```

## Review round 2 (2026-12-16, independent review of 7f602e7)

Owner decision relayed with it: the stamp cannot be unforgeable by a
same-user agent; CI plus main's protection is the wall (now at the top of this
plan and of DR-383).

Fixed:

1. (high) Direct ref writes: a ref file written by hand (or packed-refs, or a
   branch made with hooks off) can no longer launder a commit through rule 7.
   Rule 7 now trusts only commits on `refs/remotes/origin/*` or below a tip
   this hook let onto a branch, kept in its ledger
   (`.git/am-ref-gate/ledger`, the last 3000 tips, each checked to be a
   commit). Writing the ref itself, or the ledger, is accepted residual (k).
   Normal flows keep working: branches made from origin, from a gated tip,
   renames of hook-made branches, resets to known commits. This also narrows
   residual (g): branches that predate the hook are trusted only for what is
   on origin.
2. (high) Grafts, replacements and commit-graph: every git call of the gate
   and stub runs with a scrubbed environment (no inherited `GIT_*`, fixed
   PATH), `GIT_GRAFT_FILE=/dev/null`, `GIT_NO_REPLACE_OBJECTS=1`,
   `GIT_CONFIG_NOSYSTEM=1` and `-c core.commitGraph=false`.
3. (high) `--no-verify` stamping: the stamping chain must contain the hooks
   folder's own `pre-commit` (`core.hooksPath`, or git's hooks path), run
   with no arguments (alone or after `sh`/`bash`), whose parent is the
   nearest git, which must be `git ... commit` (first non-option word),
   without `--no-verify` (or any abbreviation `--no-v...`) or a short flag
   group holding `n`, working in this worktree. An editor named pre-commit,
   or the hook file run as an editor (it gets an argument), writes nothing.
4. (medium) What the stamp proves: once main holds the gate, a stamped commit
   must keep main's `ref_gate.py` and stub byte for byte, its justfile's
   settings and variables, `check`'s first and last steps and main's steps in
   main's order (new steps may be added), and every recipe `check` runs from
   main, with its attributes and dependencies, byte for byte. The
   `gate-start` and `gate-stamp` recipes run main's committed gate (the
   worktree's copy only while main has none). Owner question (10): stories
   that need to change such a recipe are refused until the owner commits
   with hooks off.
5. (medium) The stub re-runs itself first: `exec /usr/bin/env -i PATH=...
   /bin/sh "$0" --clean ...` (only `case` and `exec` before it), then uses
   `/usr/bin/git`, `/usr/bin/python3`, `/bin/cat`; the gate uses `/bin/ps -ww`
   and `/usr/sbin/lsof` (Linux: `/proc`).
6. (low) Recorded (l): a refused rename has already deleted the old name.
7. (low) Local main may be made from origin/main when it is missing: with no
   local main, the stub loads origin/main's gate, and the gate allows main at
   an ancestor of origin/main (there is no old gate to keep).
8. (low) Recorded (m): the tree is compared only at the gate's start and end.
9. (low) Recorded (n): a stamp is used up at `prepared`.
10. (low) Symlinks (`120000`) and gitlinks (`160000`) are never documents.

Tests added: `test_r2_1` (a hand-written ref file and a branch made with
hooks off launder nothing; hook-made tips still count), `test_r2_2` (a graft
file in the repository and `GIT_GRAFT_FILE`), `test_r2_3` (an editor named
pre-commit under `--no-verify` and `-n`; the hook file as editor),
`test_r2_4` (eight justfile, gate and stub changes refused; a new step and new
recipes allowed), `test_r2_5` (fake `python3`, `cat`, `ps`, `lsof` on PATH and
exported shell functions), `test_r2_7` (make main from origin/main),
`test_r2_10` (a symlink and a gitlink under docs/); reworked: no local main
nor origin/main fails closed; the forged-origin test commits its stub change
with hooks off; the justfile test checks that the steps load main's gate.

Green run note: the first gate run with the fix failed one test,
`test_a_replayed_commit_is_refused`. With the ledger, putting a branch back
on a commit the gate already let through is allowed (that tree was gated);
the test now replays the used stamp the way it matters, a new commit of the
same tree and parent, which is refused, and checks that returning to the
gated commit is allowed.

### Red run (review round 2)

The sanctioned red run: a commit attempt with only the tests staged, the
round-1 gate in the working tree; the other hook test files 124, 41 and 28
OK.

```
hook-tests: .claude/hooks/test_ref_gate.py
......................FFFFFFF...F....
FAIL: test_r2_10_symlinks_and_gitlinks_are_not_documents (__main__.RefGate.test_r2_10_symlinks_and_gitlinks_are_not_documents)
AssertionError: 0 == 0 : git commit -q --no-verify -m link was accepted:
FAIL: test_r2_1_a_branch_written_around_the_hook_launders_nothing (__main__.RefGate.test_r2_1_a_branch_written_around_the_hook_launders_nothing)
AssertionError: 0 == 0 : git branch copy handmade was accepted:
FAIL: test_r2_2_grafts_and_replacements_launder_nothing (__main__.RefGate.test_r2_2_grafts_and_replacements_launder_nothing)
AssertionError: 0 == 0 : git update-ref refs/heads/g1 62fd8ba6622712184f8953b650da7009546b30f5 was accepted:
FAIL: test_r2_3_a_no_verify_commit_never_stamps (__main__.RefGate.test_r2_3_a_no_verify_commit_never_stamps)
AssertionError: 0 == 0 : git commit -q --no-verify was accepted:
ref gate: stamped tree 41006713ca2c for refs/heads/story/x at 2f10747d454b
FAIL: test_r2_4_a_stamped_commit_keeps_mains_gate_and_its_justfile_recipes (__main__.RefGate.test_r2_4_a_stamped_commit_keeps_mains_gate_and_its_justfile_recipes)
AssertionError: 0 == 0 : git commit -q -m try 0 was accepted:
FAIL: test_r2_5_programs_and_functions_on_path_are_not_used (__main__.RefGate.test_r2_5_programs_and_functions_on_path_are_not_used)
AssertionError: 0 == 0 : git update-ref refs/heads/story/x 6f08bbc18b8cb9bbfe19d0c67471111b1e800d16 was accepted:
FAIL: test_r2_7_local_main_can_be_made_from_origin_main (__main__.RefGate.test_r2_7_local_main_can_be_made_from_origin_main)
AssertionError: 128 != 0 : git branch main origin/main failed:
ref gate: this repository has no local main branch, so the gate cannot be loaded; ref update refused (fail closed, DR-383).
FAIL: test_the_gate_ends_with_the_stamp_and_the_hook_is_executable (__main__.RefGate.test_the_gate_ends_with_the_stamp_and_the_hook_is_executable)
AssertionError: 'refs/heads/main:.claude/hooks/ref_gate.py' not found in '    python3 -I .claude/hooks/ref_gate.py start'
Ran 37 tests in 32.004s
FAILED (failures=8)
error: recipe `hook-tests` failed with exit code 1
pre-commit: 'just check' is red; commit refused. Fix it and commit again.
```

## Verify fixes (2026-12-16, verify-only check of ddc5f49; last round, not independently reviewed)

1. CRITICAL, the gate judged the wrong repository: the stub's `env -i` dropped
   `GIT_DIR`, so `git --git-dir=<repo>/.git update-ref ...` run from another
   clone was judged against that clone. Fixed: before the scrub the stub asks
   `/usr/bin/git rev-parse --absolute-git-dir` (git's own `GIT_DIR`), passes
   it through the re-run, and every git call in the stub and in `ref_gate.py`
   (`txn`) names it with `--git-dir`.
2. CRITICAL, `git branch -c/-C/-m/-M`: git 2.54's files backend writes the
   copied or renamed name around the hook (the hook sees only the old name's
   delete, a `0 0` delete of an existing target, or nothing), so its new value
   cannot be read at `prepared`. Fixed instead by pinning local main: the hook
   records where it let main be (`.git/am-ref-gate/main`); the stub loads the
   gate from the pinned commit (with no pin: local main's copy while main is on
   origin/main, else origin/main's), never from a worktree; while main is
   not at the pin (or further along origin/main keeping the pin's gate files)
   every branch update is refused with the owner's way back. `-M x main` and
   `-D main` are refused (main's delete). A copy or rename of any other branch
   carries a value already on a branch, so it lets nothing new on (DR-383 (o)).
3. HIGH, shallow: any update in `prepared` is refused while the common git
   folder has `shallow` or `rev-parse --is-shallow-repository` says true. git
   2.54 has no public way to ignore the shallow file for one call
   (`--shallow-file` is not an option; a probe setting `GIT_SHALLOW_FILE` was
   refused by the commit hook and not run), so internal calls do not ignore
   it; the refusal comes first.
4. HIGH, the running pre-commit: `KEPT_ON_MAIN` now also holds
   `.githooks/pre-commit`, `.claude/hooks/gate_lock.py`,
   `.claude/hooks/plan_gate.py` and `.claude/worktree-target-dir` (what the
   pre-commit runs or reads), both for stamped commits and for local main; and
   `gate-start`/`gate-stamp` refuse unless the pre-commit file that runs equals
   the pinned main's committed bytes (once main holds the gate).
5. MEDIUM, a recipe between `gate-start` and `gate-stamp` can neuter later
   checks through state outside the repository (`~/.cargo/config.toml`
   `runner = "true"`): recorded as DR-383 (p), CI is the wall; not fixed.

Tests (first, below): `test_v1_the_gate_judges_the_repository_whose_hook_fired`,
`test_v2_branch_copy_and_rename` (`-c`, `-C`, `-m`, `-M`, `-D`, `-M c3 main`,
`-D main`, `-C cg main` with a gate that lets everything through),
`test_v2_while_main_lacks_the_gate_origin_mains_copy_runs_never_a_worktree_copy`
(replaces the worktree-copy test), `test_v3_a_shallow_repository_updates_nothing`,
`test_v4_the_running_pre_commit_must_be_mains`; the broken-gate test now
removes the pin and moves main and origin/main with hooks off. The fake
pre-commit is committed on main and takes a test's extra steps from
`AM_TEST_MIDDLE`/`AM_TEST_AFTER`, since an edited pre-commit no longer stamps.
After the red run, `test_v2_branch_copy_and_rename` was loosened on one point:
on the old gate `git branch -C cg main` did not move main, so the test accepts
either a refusal naming the ref gate or the move, and then makes the same
write with hooks off before checking that every branch update is refused.

### Red run (verify fixes)

The sanctioned red run: a commit attempt with only the tests staged, the
round-2 gate in the working tree; the other hook test files 124, 41 and 28 OK.

```
hook-tests: .claude/hooks/test_ref_gate.py
E..................................FFFFF.
ERROR: test_a_broken_gate_on_main_fails_closed (__main__.RefGate.test_a_broken_gate_on_main_fails_closed)
FileNotFoundError: [Errno 2] No such file or directory: '/private/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/tmppnd4eyff/repo/.git/am-ref-gate/main'
FAIL: test_v1_the_gate_judges_the_repository_whose_hook_fired (__main__.RefGate.test_v1_the_gate_judges_the_repository_whose_hook_fired)
AssertionError: 0 == 0 : 
FAIL: test_v2_branch_copy_and_rename (__main__.RefGate.test_v2_branch_copy_and_rename)
AssertionError: '15d209cc2508b7fe830b9d68c33f931a3efeac9b' != 'f85f2b36b14b2919a7416dcf0032599aa3fdb1d5'
FAIL: test_v2_while_main_lacks_the_gate_origin_mains_copy_runs_never_a_worktree_copy (__main__.RefGate.test_v2_while_main_lacks_the_gate_origin_mains_copy_runs_never_a_worktree_copy)
AssertionError: 0 == 0 : git commit -q -m two was accepted:
ref gate: stamped tree d89f1a03d663 for refs/heads/story/y at e9b0549e2136
FAIL: test_v3_a_shallow_repository_updates_nothing (__main__.RefGate.test_v3_a_shallow_repository_updates_nothing)
AssertionError: 'shallow' not found in "ref gate: refused refs/heads/zz -> 5aead6a9de40: the gate has not stamped this tree for this branch and tip. ..."
FAIL: test_v4_the_running_pre_commit_must_be_mains (__main__.RefGate.test_v4_the_running_pre_commit_must_be_mains)
AssertionError: 0 == 0 : git commit -q -m two was accepted:
ref gate: stamped tree 21dc8a95046a for refs/heads/story/x at 998715c40f35
Ran 41 tests in 69.405s
FAILED (failures=5, errors=1)
error: recipe `hook-tests` failed with exit code 1
pre-commit: 'just check' is red; commit refused. Fix it and commit again.
```

Green run note: the first gate run with the fixes passed 40 of 41. In
`test_v2_branch_copy_and_rename`, `git branch -C cg main` failed for git's
own reason ("unable to copy logfile ... .tmp-renamed-log: File exists"): the
refused `branch -M c3 main` just before it had left git's temporary log
behind (the same files-backend order as DR-383 (l)). The refused rename and
delete of main now run last in that test. The second run (40 of 41) showed
`git reset -q` refused while main was off its pin: git rewrites the branch at
its own value. A write that leaves a branch where it is moves nothing, so the
gate now allows it even then; deletes and moves stay refused.

Hook refusals met in this round (kept, item stopped, Read/Write used
instead): a scratch probe that ran `git commit` in a scratch repo; a probe
setting `core.hooksPath` by `git config` in a scratch clone (the logging hook
was written with Write into the clone's `.git/hooks` instead); the
`GIT_SHALLOW_FILE` probe; running `test_ref_gate.py` directly; a `cp` joined
with `py_compile` and `sh -n` of the copied files (re-run as `cp`/`chmod`
alone).

## Owner decisions (2026-12-17)

1. MEDIUM, repository confusion. `GIT_DIR=<r2>/.git GIT_COMMON_DIR=<r1>/.git`
   makes git write r1's branches while the stub's `rev-parse
   --absolute-git-dir` names r2, and `env -i` drops `GIT_COMMON_DIR`, so the
   gate judged r2. Fix: before its scrub the stub notes (by parameter
   expansion only, no command) whether `GIT_COMMON_DIR` or
   `GIT_OBJECT_DIRECTORY` is set, and asks git (`/usr/bin/git rev-parse
   --git-common-dir`, in git's own environment) for the common dir it writes;
   after the scrub it refuses when either variable was set (even empty, even
   to the repository's own folders) or when that common dir, resolved, is not
   the common dir of the git dir the gate judges.
2. MEDIUM, PATH. `.githooks/pre-commit` and the justfile ran `just` and
   `python3` from the inherited PATH, so a planted `~/.local/bin/just` could
   stamp every commit with no checks. Fix: the pre-commit's first line sets
   `PATH=/usr/bin:/bin:/usr/sbin:/sbin` (then, once HOME is known, appends
   the cargo bin dir, `${CARGO_HOME:-$HOME/.cargo}/bin`, last, for `cargo`),
   and runs `/usr/bin/python3` and `just` by absolute path; the justfile's
   recipes call `/usr/bin/python3`, and `hook-tests` runs with
   `PATH=/usr/bin:/bin:/usr/sbin:/sbin`. How the paths were chosen: never from
   PATH, `command -v` or `which`. `python3` is `/usr/bin/python3`, the
   SIP-protected system path on macOS and the distribution's on Linux
   (Python 3.9 on macOS; the hook code runs on it), and the stub already uses
   it. `just` is the first executable of a fixed list: `/opt/homebrew/bin/just`
   (Homebrew on Apple Silicon, the v1 target, AD-47), `/usr/local/bin/just`
   (Homebrew on Intel, a manual install), `/usr/bin/just` (a Linux package);
   none of them is a PATH entry or a per-user folder. Either missing refuses
   the commit. The system dirs come before the cargo bin dir, so a `git`,
   `sh` or `python3` planted there is never found first.
3. LOW, the rename's temporary log. git 2.54's files backend moves the old
   name's reflog to `logs/refs/.tmp-renamed-log` before the rename's
   transactions and, when this hook refuses one, dies without moving it back,
   so every later `branch -c/-C/-m/-M` failed ("File exists") until it was
   removed by hand. Fix, in the gate, only when it refuses a transaction that
   deletes a branch (every rename's transactions do) and the temporary log
   exists: when a branch the transaction deletes still exists with no reflog
   (its own delete was refused), the log is put back there, as git's own
   rollback would; otherwise (the old name is already gone, as in
   `branch -M x main`) it is moved to `am-ref-gate/renamed-logs/` in the
   common git dir, kept for recovery, and the refusal says where. Nothing it
   decides changes: it moves a reflog, which the gate never trusts.
   Residual (l) notes the remaining race.
4. Residuals: (k) now names the pin; (p) names the PATH planting, what is
   closed and what is not; (l) notes what decision 3 leaves.

Residuals as updated (DR-383):

- (k) adds: writing `.git/am-ref-gate/main` (the pin) chooses which gate code
  runs: the stub loads `ref_gate.py` from whatever commit the pin names, so
  a same-user write of the pin to a commit holding a gate that lets
  everything through (made with hooks off) switches the gate off. Accepted
  under the owner decision, like the ledger and the ref files.
- (l) as updated: a refused rename may already have deleted the old name
  (`branch -M x main` deletes x before main's delete is refused). Since
  decision 3 git's temporary log no longer blocks later renames: it is put
  back, or kept under `am-ref-gate/renamed-logs/`. Left: if another worktree
  is renaming a branch at the very moment this hook refuses a branch delete,
  that rename's temporary log may be moved (its reflog is kept there, the
  rename then fails or loses its reflog); and a rename refused by something
  other than this hook is git's own business, as before.
- (p) as updated: before decision 2 the pre-commit and the justfile ran
  `just` and `python3` from the inherited PATH, so a planted
  `~/.local/bin/just` (or `python3`) ahead on PATH could stamp every commit
  with no checks. Closed: the pre-commit sets PATH to the system dirs (cargo's
  bin dir last), runs `/usr/bin/python3` and `just` from a fixed list
  (`/opt/homebrew/bin`, `/usr/local/bin`, `/usr/bin`), refusing when missing;
  the justfile's recipes call `/usr/bin/python3`, and `hook-tests`,
  `gate-start` and `gate-stamp` run with the system dirs as PATH. Not closed:
  (1) the pre-commit that runs is the main checkout's, so this takes effect
  only once it is on main and pulled; (2) a same-user write to the fixed
  locations (`/opt/homebrew/bin` and `/usr/local/bin` are user-writable on a
  Homebrew Mac) or to the cargo bin dir and the rustup toolchain; (3) the
  inherited `CARGO_HOME` still names the cargo bin dir, and `RUSTUP_*`
  (`RUSTUP_TOOLCHAIN`, `RUSTUP_HOME`) and `~/.cargo/config.toml` (`runner`)
  still choose what cargo runs; (4) exported shell functions are not
  scrubbed in the pre-commit itself (only names with a `/` are safe from
  them); (5) a `just check` run outside a commit (CI, by hand) uses whatever
  `just` and PATH it was given (it stamps nothing; CI is the wall); (6) a
  recipe between `gate-start` and `gate-stamp` neutering later checks through
  state outside the repository, as before.

Green run note: the first gate run with the fix failed six
`xtask/tests/build_hook.rs` tests (five pre-commit cases and the one that runs
`test_plan_gate.py`): they played `just check` with a stub `just` first on
PATH, which is the very planting decision 2 closes. As with the free-disk
stub these tests already put into their copy of `gate_lock.py`, their copy of
the pre-commit now names the stub in place of the fixed list (`build_hook.rs`
through `AM_TEST_JUST`, set only for that copy; `test_plan_gate.py` and
`test_check_before_commit.py` by the stub's literal path), and each asserts
the fixed list is there first. The real pre-commit has no such seam.
`test_pre_commit_refuses_without_python3` now runs a copy whose `py=` names a
missing file, since a python3 left off PATH no longer matters.

Owner question (DR-384 (11), conservative default built): the cargo bin dir
follows the inherited `CARGO_HOME` (else `~/.cargo/bin`); pinning it to
`~/.cargo/bin` would break a custom `CARGO_HOME`. Recommendation: keep, and
scrub `RUSTUP_*` in a later owner-approved pre-commit change.

Finding, not fixed (outside the four decisions): `step()` prunes every file
in `am-ref-gate/` older than 20 minutes except the ledger, the pin `main`
included, so the pin usually lasts only until the next stamp after 20 quiet
minutes; the next update pins main again. With no pin, main moved around the
hook is still refused unless it is an ancestor of origin/main, where an older
main's gate would run. Owner question DR-384 (12): exclude the pin from
pruning (recommendation: yes, one line).

Tests (first): `test_o1_a_common_or_object_dir_named_apart_from_the_git_dir_is_refused`
(the r1/r2 split with a permissive gate on r2's main; each variable set to the
repository's own folder), `test_o2_the_pre_commit_never_runs_just_or_python3_from_path`
(the repository's real pre-commit in a scratch repo with a `just` and a
`python3` planted first on PATH that leave a marker; the real `just` must run
when it is at a fixed location), `test_o2_the_pre_commit_and_justfile_name_just_and_python3_by_absolute_path`,
`test_o3_a_refused_rename_leaves_no_temporary_log_behind` (`-M c3 main`, then
`-C` and `-M` work; with main off its pin, a refused `-M` puts the old name's
reflog back).

### Red run (owner decisions)

The sanctioned red run: a commit attempt with only the tests and this plan
staged, the verify-fix hooks (fcbc24a) in the working tree; everything
before `hook-tests` green.

```
hook-tests: .claude/hooks/test_ref_gate.py
.............FFFF............................
FAIL: test_o1_a_common_or_object_dir_named_apart_from_the_git_dir_is_refused (__main__.RefGate.test_o1_a_common_or_object_dir_named_apart_from_the_git_dir_is_refused)
AssertionError: 0 == 0 : hint: Support for <GIT_DIR>/info/grafts is deprecated
FAIL: test_o2_the_pre_commit_and_justfile_name_just_and_python3_by_absolute_path (__main__.RefGate.test_o2_the_pre_commit_and_justfile_name_just_and_python3_by_absolute_path)
AssertionError: Lists differ: ['if ! command -v python3 >/dev/null 2>&1 [326 chars]=$?'] != []
First extra element 0:
'if ! command -v python3 >/dev/null 2>&1 || [ ! -f "$plan_gate" ]; then'
-  'python3 -I "$helper" "$lock_dir" just check || rc=$?'] : a bare just or python3 in the pre-commit
FAIL: test_o2_the_pre_commit_never_runs_just_or_python3_from_path (__main__.RefGate.test_o2_the_pre_commit_never_runs_just_or_python3_from_path)
AssertionError: True is not false : the pre-commit ran a planted program:
FAIL: test_o3_a_refused_rename_leaves_no_temporary_log_behind (__main__.RefGate.test_o3_a_refused_rename_leaves_no_temporary_log_behind)
AssertionError: True is not false : git's temporary log was left behind
Ran 45 tests in 125.322s
FAILED (failures=4)
error: recipe `hook-tests` failed with exit code 1
pre-commit: 'just check' is red; commit refused. Fix it and commit again.
```

## Review of 2834cc9 (independent, 2026-12-17; every finding owner-approved)

Before this round origin/main was merged in (d033eff): main now holds
DR-376 to DR-382, so this story's rows are DR-383 (residuals) and DR-384
(owner questions), as DR-381 on main asks; every reference in this plan, the
hooks, their tests and the justfile was renumbered.

1. MEDIUM, the pin was pruned. `step()` now skips both `ledger` and `main`
   (and the `renamed-logs` folder, as before).
2. `gate-start` and `gate-stamp` load the step code from the pin. With no pin
   (or a pin without the gate): local main's copy while local main is on
   origin/main, else origin/main's, else (bootstrap, CI with no local main)
   the worktree's; with no pin and local main off origin/main, they refuse.
3. The pre-commit runs `just` as `/usr/bin/env -i HOME=... PATH=...
   CARGO_TARGET_DIR=... CARGO_HOME=... TERM=... LANG=... <just> check`, so
   exported functions (`BASH_FUNC_*`), `BASH_ENV` and every other variable
   stay out of the recipes. It is the only `just` call in the hooks.
4. `DEVELOPER_DIR`, `SDKROOT` and `TOOLCHAINS` (which steer the xcode-select
   shims `/usr/bin/git` and `/usr/bin/python3`) are dropped before any shim
   call: the stub's first git calls run under `/usr/bin/env -u ...`, the
   pre-commit unsets them on its second line, and `gate-start`/`gate-stamp`
   unset them.
5. `.cargo/config.toml` and `rust-toolchain.toml` join `KEPT_ON_MAIN` (a
   stamped commit keeps main's, and main moves only keeping them; so a
   toolchain or cargo config change is the owner's, pulled with hooks off).
6. The stub refuses every `GIT_*` variable outside an allow-list. The list:
   what git 2.54 sets itself for this hook, probed in a scratch clone over
   `branch`, `branch -m`, `update-ref`, `push .`, `fetch`, `reset`, `tag`,
   `merge --ff-only`, `worktree add` and commands in a linked worktree:
   `GIT_DIR`, `GIT_WORK_TREE`, `GIT_EXEC_PATH`, `GIT_PREFIX`,
   `GIT_REFLOG_ACTION`; `GIT_INDEX_FILE` (git commit's index); and what
   the tests and the commit hook's plain commit form set, which name no
   repository, object or config: `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`,
   `GIT_AUTHOR_DATE`, `GIT_COMMITTER_NAME`, `GIT_COMMITTER_EMAIL`,
   `GIT_COMMITTER_DATE`, `GIT_EDITOR`, `GIT_SEQUENCE_EDITOR` and
   `GIT_CONFIG_NOSYSTEM` (it only drops config). Everything else, the
   object, config (`GIT_CONFIG_PARAMETERS`, so `git -c ...` updating a
   branch), trace and transport variables among them, refuses.
7. (Q11) The pre-commit pins `CARGO_HOME` to `$HOME/.cargo` (its bin dir last
   on PATH) and drops `RUSTUP_*`.
8. Test added: the pre-commit refuses when `just` is in none of the fixed
   locations (it already did; the test passes on the old code too).
9. DR rows renumbered (above); the DR-384 row carries the owner's answers
   (DR-381's answers to (1)-(10), and (11), (12) as built here). The owner
   question (11) and the finding (12) of the round before are answered.

Residuals as updated by this round (DR-383):

- (k) unchanged: writing the pin, the ledger, ref files or config.
- (l) unchanged.
- (p) closed once on main: PATH planting of `just` and `python3`; an
  inherited `CARGO_HOME` or `RUSTUP_*`; exported functions and `BASH_ENV`
  reaching a recipe; `DEVELOPER_DIR` (and `SDKROOT`, `TOOLCHAINS`) steering
  the xcode-select shims `/usr/bin/git` and `/usr/bin/python3` in the stub,
  the pre-commit and the gate steps. Not closed: same-user writes to the
  fixed locations, `~/.cargo/bin`, the rustup toolchain under `~/.rustup` and
  `~/.cargo/config.toml` (outside the repository; the repository's own
  `.cargo/config.toml` and `rust-toolchain.toml` are now kept from main);
  xcode-select's own setting (`xcode-select -s`, an admin action); exported
  functions in the pre-commit's own shell before it scrubs (it names its
  programs by absolute path or uses builtins); a `just check` run outside a
  commit (CI is the wall).

New costs, for the owner: a `git -c ...` command or a `GIT_*` variable
outside the allow-list (`GIT_PAGER`, `GIT_TRACE`, `GIT_SSH_COMMAND`, ...) in
the environment refuses every branch update it makes; a story that changes
`.cargo/config.toml` or `rust-toolchain.toml` is refused until the owner
commits it with hooks off (as DR-384 (10)), and local main moves past such a
change only when the owner pulls with hooks off. Not verified here: the full
`just check` under the new pre-commit's `env -i` (the gate that runs for this
commit is the main checkout's; see the green run note).

Green run note (this round): the first gate run passed 49 of 51. In
`test_p2` the pin was removed before `side_commit`, whose `reset --hard`
goes through the hook, which pins main again when there is no pin; the pin is
now removed last. `test_p4`'s behaviour half was skipped on this Mac: the
xcode-select shim did not run the fake developer dir's git (its own probe
says so), so only its text checks (the three variables dropped in the stub,
the pre-commit and the justfile) ran here.

Tests (first): `test_o2_the_pre_commit_never_runs_just_or_python3_from_path`
(now also an exported `touch` function, a `BASH_ENV` file, `CARGO_HOME`,
`RUSTUP_TOOLCHAIN`, `SDKROOT` and an unknown variable, against a bash recipe
that records its environment), `test_p1_the_pin_is_never_pruned_and_a_downgraded_main_is_judged_from_it`,
`test_p2_the_gate_steps_load_from_the_pin` (runs the justfile's recipe
bodies), `test_p4_developer_dir_cannot_steer_the_stubs_git` (macOS: a fake
developer dir whose git names a permissive repository),
`test_p5_a_stamped_commit_keeps_mains_cargo_config_and_toolchain`,
`test_p6_git_variables_outside_the_allow_list_refuse`,
`test_p8_the_pre_commit_refuses_when_just_is_at_no_fixed_location`.

### Red run (review of 2834cc9)

The sanctioned red run: a commit attempt with only the tests and this plan
staged, the 2834cc9 hooks (merged with main, d033eff) in the working tree;
everything before `hook-tests` green. `test_p8` passes on the old code (it
already refused). The `test_p4` failure is its text check (the long file
text it printed is cut here); its behaviour half did not run.

```
hook-tests: .claude/hooks/test_ref_gate.py
...............F.FFFFF.............................
FAIL: test_o2_the_pre_commit_never_runs_just_or_python3_from_path (__main__.RefGate)
AssertionError: False is not true : python3: error: Failed to open property list '/nonexistent/SDKSettings.plist'
FAIL: test_p1_the_pin_is_never_pruned_and_a_downgraded_main_is_judged_from_it (__main__.RefGate)
AssertionError: False is not true : the stamp step pruned the pin
FAIL: test_p2_the_gate_steps_load_from_the_pin (__main__.RefGate)
AssertionError: False is not true : gate-start did not run the pinned gate
FAIL: test_p4_developer_dir_cannot_steer_the_stubs_git (__main__.RefGate)
AssertionError: 'DEVELOPER_DIR SDKROOT TOOLCHAINS' not found in '#!/bin/sh\n# Refuses a commit while `just check` is red [...] : .githooks/pre-commit
FAIL: test_p5_a_stamped_commit_keeps_mains_cargo_config_and_toolchain (__main__.RefGate)
AssertionError: 0 == 0 : git commit -q -m try was accepted:
FAIL: test_p6_git_variables_outside_the_allow_list_refuse (__main__.RefGate)
AssertionError: 0 == 0 : git branch viaGIT_TERMINAL_PROMPT origin/main was accepted:
Ran 51 tests in 704.600s
FAILED (failures=6)
error: recipe `hook-tests` failed with exit code 1
```

## Owner order after ddd59e6 (2026-12-17)

No further review; the manager merges on all-green.

1. `KEPT_ON_MAIN` adds `.config/nextest.toml`, the legacy `.cargo/config`,
   the legacy `rust-toolchain`, `clippy.toml`, `.clippy.toml`, `rustfmt.toml`
   and `.rustfmt.toml` (each chooses what `just check` runs or passes; the
   gate compares file by file, so the dotted rustfmt name is kept the same way).
2. (low) The documented recovery writes the pin instead of removing it:
   after the owner's `git -c core.hooksPath=/dev/null pull --ff-only`, run
   `git rev-parse refs/heads/main > "$(git rev-parse --git-common-dir)/am-ref-gate/main"`.
   With no pin, a forged `origin/main` plus a main written around the hook
   (`branch -C`) chooses the gate that loads; with the pin written, that main
   is off the pin with other gate files, so every branch update is refused.
   The gate's refusal names this command.
3. (low) The pin never moves down: the gate writes it only when there is
   none or the new main is a descendant of it (`merge-base --is-ancestor pin
   new`), whether main moved through the hook or around it. A main moved back
   to an older commit with the same gate files but an older justfile is still
   judged against the pinned main's justfile. A main moved sideways (origin
   rewritten) is not pinned either; it is then off the pin and the owner
   writes the pin as in item 2.
4. (low) The stub checks the `GIT_*` allow-list only after the filter that
   ends updates of tags, remote-tracking refs, notes, stash and git's own
   refs, so `git fetch` passes whatever is set. For `git pull --ff-only`,
   whose second half moves a branch, the transport and pager variables
   `GIT_ASKPASS`, `GIT_SSH_COMMAND`, `GIT_TERMINAL_PROMPT` and `GIT_PAGER`
   join the allow-list: they run before the hook or show output and name no
   ref, object or config the gate judges (the gate's own git calls run
   without them).

Tests (first): `test_q1_a_stamped_commit_keeps_mains_other_build_config`,
`test_q2_the_documented_recovery_writes_the_pin_so_a_forged_origin_loads_nothing`
(its behaviour half passes on the old code too once the pin is written; the
red is the message), `test_q3_the_pin_never_moves_down`,
`test_q4_transport_variables_do_not_refuse_fetch_or_pull`;
`test_p6` no longer lists `GIT_TERMINAL_PROMPT` among the refused.

### Red run (owner order after ddd59e6)

A commit attempt with only `test_ref_gate.py` staged and the ddd59e6 hooks
in the working tree; the other hook tests were green (124, 41, 28 OK). The
long messages are cut here.

```
hook-tests: .claude/hooks/test_ref_gate.py
...................s...FFFF............................
FAIL: test_q1_a_stamped_commit_keeps_mains_other_build_config (__main__.RefGate)
AssertionError: 0 == 0 : git commit -q -m try was accepted:
FAIL: test_q2_the_documented_recovery_writes_the_pin_so_a_forged_origin_loads_nothing (__main__.RefGate)
AssertionError: 'rev-parse refs/heads/main >' not found in "ref gate: refused refs/heads/main -> 1c533f88501b: this would change one of main's gate files [...]
FAIL: test_q3_the_pin_never_moves_down (__main__.RefGate)
AssertionError: 'fcbc106fd1895c486f589e744fe93d401b762391' != '886c04b7e4b8b7321f92247561f37470dc521880'
FAIL: test_q4_transport_variables_do_not_refuse_fetch_or_pull (__main__.RefGate)
AssertionError: 128 != 0 : ref gate: GIT_TERMINAL_PROMPT GIT_SSH_COMMAND GIT_TRACE GIT_ASKPASS GIT_PAGER is set (only git's own variables and identity ones may be), so git may write or read other refs, objects or config than the gate judges; ref update refused (fail closed, DR-383).
Ran 55 tests in 343.742s
FAILED (failures=4, skipped=1)
error: recipe `hook-tests` failed with exit code 1
```

