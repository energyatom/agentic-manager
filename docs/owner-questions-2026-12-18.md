# Owner questions, run of 2026-12-17 night to 2026-12-18 morning

Written by the manager session. Nothing in this run answered an owner gate, ran golden-local, changed an AD or merged a PR with open questions. The detailed questions, each with a recommendation, are in the body of each PR.

## A. Merged since the last report

| PR | Story | Note |
| --- | --- | --- |
| #207 | Reference-transaction hook (DR-383, DR-384) | Merged on all-green at d098433 by the owner's order, no further review. The builder added `GIT_ASKPASS`, `GIT_SSH_COMMAND`, `GIT_TERMINAL_PROMPT` and `GIT_PAGER` to the stub's allow-list so `git pull --ff-only` passes. That goes beyond the order's wording: say if you want them removed. |
| #217 | 4.18b approved destinations and the hold for a moved Account | Merged on all-green after the owner accepted its 13 questions. |
| #218 | 4.11b department import apply | Merged on all-green after the owner accepted its 11 questions; migration renamed to 0051. |

## B. Open PRs, in build order (all unmerged, Auto-fix off)

### 1. #219, story 4.18c (branch story/4-37, ticket entry 37, head 281d557)

Built: run journal path (migration 0052), one `config_held` Inbox notice, `cleanup: delete` only with the Source id typed at Reload. Reviews: round 1 (no medium), a verify-only that found one medium (the notice closed on any approval), fixed, a second verify-only (no medium), two lows fixed.

Questions (full text in the PR body):

1. Split the remaining 4.18 items into a story 4.18d (probe lift, per-Source cloud records, last owner on the writer path, Sources and capabilities in the destination record). Recommendation: accept.
2. The typed Source id rides on the Reload call until epic 5 story 20's dialog; a client holding the session can echo it back. Recommendation: accept until 5.20.
3. Only a hand edit sets `cleanup: delete`. Recommendation: keep.
4. The hold notice is raised at serve start and settled after a Reload; a hold that begins while the server runs raises no notice until then. Recommendation: accept; revisit with the watcher.
5. A resumed run journaled before 0052 is refused as moved (fails closed). Recommendation: keep.

### 2. #220, Q11 story (branch story/4-38, ticket entry 38, head c2e5490)

Built: at import apply, active schedules and event triggers of outside workflows that hand off to an imported workflow, fan out over or run an imported seat, use an imported skill, or have an imported seat review their hand-off are paused `paused:owner`; the confirm words and token list them. Reviews: round 1 (one medium-level scope gap, fixed), round 2 (no medium), verify-only (no medium), two lows fixed.

Questions (full text in the PR body):

1. Trigger-only downstream workflows (event chains on an imported workflow's completion or document) stay unpaused. Recommendation: keep.
2. Seats named only in `over_folder` routes are not counted until that step type runs. Recommendation: keep; add when it runs.
3. Imported skills now pause outside seats' workflows (built conservatively). Recommendation: keep.
4. Replaced tables, schemas, Sources, dashboards and teams merged into `company.yaml` are not traced to outside seats or workflows. Recommendation: a follow-up story that traces them; until then the confirm words say they are not traced.
5. Add the fixture to `just validate` through a gate-approved change (the builder removed its own `justfile` line after a ref-gate refusal). Recommendation: yes, as part of a justfile PR you commit.
6. Known residuals: a trigger firing in the milliseconds between the last two pauses; a workflow that begins reaching the import between the re-check and the write is paused and listed but was not in the list the person confirmed. Recommendation: accept.
7. Follow-up owed: when `ask_seat` gets a runtime, a step that asks an imported seat must be added to the reach.

### 3. #221, story 4.19 (branch story/4-19, head 6317b3f)

Built: two synthetic CSVs under the Company A sample's `runtime-seed/drop/`, and `seed_drop_files` (Human only, confined, never replaces a different file). Not called by anything yet. Review round 1 found no medium; the lows are fixed.

Questions:

1. The load half of the verify is not met: the sample's Source has a table output and `run_load` refuses it until epic 12 story 9. Move that verify clause to 12.9 or build 12.9 first. Recommendation: move the clause (Sofia amends the ticket).
2. No xlsx file is shipped (the builder can only write text files). Recommendation: add one with 12.9.
3. Nothing calls `seed_drop_files`. Recommendation: epic 5's apply calls it.

## C. Not built, and why

- 4.14, 4.27, 4.13: yours. 4.12 (refactor sweep) waits on 4.14 and 4.27.
- 4.18d: waits on your answer to #219 question 1.
- Q11 follow-ups listed above (tracing tables and schemas; `ask_seat`).

## D. Hook and ref-gate refusals, exact text

Every one was set aside; none was worked around.

1. Pre-commit, 4.18c commits (twice): "error: no such command: `nextest`" then "pre-commit: 'just check' is red; commit refused." Cause: #207's pre-commit scrubs PATH to the system dirs plus `~/.cargo/bin`, and `cargo-nextest` was only in `/opt/homebrew/bin`. Cleared after you linked it into `~/.cargo/bin`.
2. Ref gate, 4.18c, before #207 was in its justfile: "ref gate: refused refs/heads/story/4-37 -> 3355c95f6144: the gate has not stamped this tree for this branch and tip. A branch moves only to a commit the gate passed (plain `git commit` with everything staged: git's pre-commit runs `just check`, which stamps the tree it tested), a documents-only commit (docs/, _bmad-output/), or a commit already on origin or let onto a branch by this hook. ... (DR-383)". Resolved by the documented route (`git merge --no-commit origin/main`, then a plain commit).
3. Ref gate, Q11 story: "ref gate: refused refs/heads/story/4-38 -> 9c925b2471e4: its justfile recipe validate differs from main's. ... (DR-383)". The builder removed its own `justfile` line (see #220 question 5).
4. Flaky hook test, Q11 story: `test_a_change_after_finish_is_refused_until_reopened` failed in tearDown with "OSError: [Errno 66] Directory not empty: 'objects'". The identical commit passed on the retry. A temp-directory cleanup race in `.claude/hooks/test_plan_gate.py`; I did not touch it. Suggest you decide whether to fix it.
5. Plan gate, 4.18c/4.11b/#218 builders: "PreToolUse:Edit hook error: [command hook 3]: Blocked: story 4.36 has no open plan in tickets/epic-triggers-budgets-safety-floor/tickets; write and approve the plan, then log the red run, before any src/ edit." Route used: reopen the plan (`status: in-review`), as AGENTS.md describes.
6. Manager, two commands: "Blocked: this command sets git config core.hooksPath, PATH, which makes git run a program or read other config, so the hook cannot tell whether it commits. Command refused." and "Blocked: the hook cannot tell whether this command makes a git commit: it runs cargo running env. Run git commit yourself, in plain form and alone, and run a script only when it is the main checkout's committed copy or names no git commit. Command refused." Because of these I could not confirm the nextest link by hand; the first real commit through the gate confirmed it.
7. 4.18c builder setup: "Blocked: this command sets git config core.hooksPath, which makes git run a program or read other config, so the hook cannot tell whether it commits. Command refused." The same text hit the Q11 builder's worktree setup.
8. Running the built binary, Q11 and 4.19 builders: "Blocked: the hook cannot tell whether this command makes a git commit: it runs the program "$CARGO_TARGET_DIR/debug/agentic", named by an expansion. Run git commit yourself, in plain form and alone, and run a script only when it is the main checkout's committed copy or names no git commit. Command refused." The 4.19 builder hit the same text for `/Users/hiteshmamgain/cargo-target/s419/debug/agentic`. So `agentic validate --template` was never run by hand on 4.19; the gate's `just validate` covered it.
9. Reviewers and builders: `sed -n '/Red run/,/^## [A-Z]/p'` and `... | sed -n '/Review round 1/,$p'` and `... | sed -n '/Verify fixes/,$p'`: "Blocked: the hook cannot tell whether this command makes a git commit: it runs the script /Red run/,/^## [A-Z]/p, which the hook cannot find. ..." (the same wording for each range). Also `xargs sh`: "Blocked: the hook cannot tell whether this command makes a git commit: it runs xargs sh. ..." and a Monitor command: "...it runs pgrep given words or input that name git and commit...". Each was replaced by a plain Read or `grep`.
10. #207 builder: running the test file directly: "Blocked: the hook cannot tell whether this command makes a git commit: it runs the script /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/reftxn/.claude/hooks/test_ref_gate.py, which names git and commit and is not the main checkout's committed copy. Run git commit yourself, in plain form and alone, and run a script only when it is the main checkout's committed copy or names no git commit. Command refused." The red run was taken as a commit whose gate fails.

## E. How files were changed (manager)

`gh pr merge` for #207, #217 and #218; `git fetch` and `git merge --ff-only origin/main` in the main checkout; `git worktree remove --force` for s418b, s411b and reftxn and `rm -rf` of their build folders under `~/cargo-target` and their `.lock` files; `git worktree add` for this report; this file with Write. No source files edited by me. Builders changed files with Edit and Write only, plus `cargo fmt --all`, `plan_gate.py finish`, `git mv`, `git merge --no-commit`, plain background commits, pushes and `gh pr edit --body-file`.

## F. Disk and housekeeping

Free disk 384 GiB at the last check. Build folders: s418c 35 GB, s419 28 GB, sq11 27 GB (none over 40 GB, nothing cleared). Build folders of merged PRs deleted. The main checkout's build folder was never touched. Worktrees to remove after your decisions: s418c, s419, sq11.

## G. Anything that looks wrong

- #207's pre-commit PATH scrub means any new tool installed outside the system dirs and `~/.cargo/bin` (for example under Homebrew) makes every commit gate fail. Record the allowed tool locations in a doc, or add them in a PR you commit with hooks off.
- The 4.19 builder could not write an xlsx file; a person or a tool-equipped session has to supply one.
- The hook tests include a flaky test (item D4).
