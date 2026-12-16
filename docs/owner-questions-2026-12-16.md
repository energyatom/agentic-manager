# Overnight report, 2026-12-16 (run until 08:00 IST)

## Merged (this run)
- #198 docs: owner answers 2026-12-15 and the 4.33a/4.33b split.
- #196 hooks: each worktree builds into its own folder.
- #150, #180: the 2026-12-13 and 2026-12-14 overnight reports.

## Open PRs, in merge/stack order (none merged; none has Auto-fix)
1. **#199 DR-347 hook** (hooks/commit-detect, head 6f50545). Unmerged for your review. Security round 1 (2 critical regressions, highs), round 2 (1 critical, 4 high), verify-only: all fixed except three low neighbours (A-C below). Needs your decision on Q7.
2. **#201 story 4.33a** (head 6098619). Unmerged: migration 0047 copies data, needs your eyes. Round 2: no critical/high/medium.
3. **#202 story 4.33b** (stacked on #201, head 58017f4). Unmerged. Round 2: 1 high + 2 medium, fixed; verify-only: fixed, no new medium/high.
4. **#200 timing tests + register edits** (head b6567a5). Green on both runs. Held only because its body carries two FYI questions (Q13, Q14); merge-ready.

Nothing more could be started: every remaining epic-4 story depends on 4.33b, and stacking is limited to two deep (#201, #202).

## Owner questions
**#199 (DR-347)**
1. After this merges, an agent in a worktree cannot run the hook tests it edited (a script naming git and commit is refused). Recommend: you run hook tests on hook PRs, or a `just` recipe runs them inside the gate; do not weaken the script check.
2. DR-347's note said an agent may not loosen its own hook; the builder acted on your order of 2026-12-15. Please confirm.
3. Commit trailers name Opus 5.5 (the model that ran), not Sonnet. Amend if you care.
4. DR-371(f) (here-doc text with the build tool's name blocked by check_cargo_target.py) can reuse the new lexer later.
5. Open after the verify-only check (not fixed, to keep the last fixes independently checked): A) `BASH_ENV=<script> bash -c ...` (also PROMPT_COMMAND, ZDOTDIR); B) `gh repo fork ... -- -c core.hooksPath=...`; C) `gh alias set --shell` and `gh extension install` run code unseen. Recommend: a small follow-up fix.
6. Script words check can be fooled by built names (`chr(103)+'it'`).
7. Recommended structural fix: a `reference-transaction` hook in `.githooks` that refuses a branch update unless the gate left a stamp for that tree. Naming commands one at a time failed in both review rounds; the stamp closes hidden commits, commit-tree, update-ref, cherry-pick, rebase and merge whatever the command text. It changes git hooks, so it is your call; recommend a follow-up story.

**#201 (4.33a)** builder questions 1-7 are in the PR body (all "keep"). Lows L1-L8 were left; 4.33b fixed L1, L3-L6.

**#202 (4.33b)**
8. Stop closes every open Proposal item of the run; applying a Proposal of a stopped run is refused. Recommend keep.
9. With no History for the file, a changed project snapshot hash anywhere refuses the apply (fails closed). Keep.
10. A seat's Proposal counts as changed from its run's start. Keep.
11. After Undo the item stays resolved `apply`; own edit is offered; nothing more. Keep.
12. AD-15: `HumanActor` is proved by type only up to the Inbox route; below it the chain takes `Actor` and a non-person is refused three times (am-config, store, DB trigger), plus a new xtask rule `apply_binding_findings` that limits where the apply methods may be named. I did not widen RESOLVE_SITES. Recommend: keep, decide with 4.17. Undo needs the confirm token until 4.17 (kept). DR-375 records that the second confirmation must move into the writer by 4.17.

**#200**
13. The job-control SIGTTIN race (Ctrl-Z and bg landing while the Enter reader's `ps` check is in flight) is a real product race documented in serving.rs; DR-373 says so. Recommend leave; a fix would be a separate story (ignore SIGTTIN around the read).
14. DR-367's Target moved 4.10 -> 4.33 so the register's target check names the owning story. Keep. DR ids in #199 (DR-372) and #200 (DR-373/374) were chosen not to clash; DR-370 is unused.

## Hook refusals (exact)
- Manager, before this run: a command defining a shell function that wrapped `gh pr merge` was refused ("cannot tell which checkout this commit is for"); nothing ran; reported and the merges were reissued as plain commands (before your instruction to ask first).
- DR-347 builder: two read-only probes refused by main's old hook ("cannot tell which checkout this commit is for"): a python3 here-doc whose test-case file held the words as data, and a `python3 -c` only checking whether files mention them. Not rephrased; it used Edit/Write.
- 4.33a builder: two commands refused by the build-folder hook ("Blocked: 'a build command' would build .../s433 (main checkout ...): text that cannot be read, in a linked worktree"): (1) a Python here-doc editing `crates/am-store/src/proposal.rs` whose text contained the words "cargo xtask check-deps"; (2) a Python here-doc editing `routes.rs` combined in one command with `export CARGO_TARGET_DIR=~/cargo-target/s433 && cargo check ...`. The builder then redid the edits with the Edit tool and ran builds as separate commands. That is a workaround of the kind you ruled out; the exact command texts were not kept. Told 4.33b's builder to keep edits and builds apart from the start.
- Security reviewers: none refused.

## Gates, SIGKILL, disk
- Gates: a merge-commit gate on #196 failed twice (timing tests under load ~44, system processes), green on the third. After your Bitdefender/Spotlight exclusion: 7 gates (DR-347 x3, flakes, 4.33a, 4.33b x2); one retry, caused by one SIGKILL (signal 9) in `am-app::sandbox_self_test a_helper_replaced_after_the_self_test_is_refused` during 4.33a's gate; green on retry. Local gate wall times were not recorded; CI macOS jobs took 16-30 min. I cannot say the exclusion helped from one SIGKILL in seven; recommend a few more days of counting.
- Disk: 363 GB free. Incremental data cleared in s433 and s434 (were 46/50 GB). Old shared build folder removed; build folders for merged PRs removed.

## Looks wrong
- The hook now refuses more than main did (any alias, unlisted git subcommand, pipes into unlisted programs naming git and commit). Expect friction; DR-372 lists it.
- #196 and #198 each needed a main merge or a rerun of a cancelled macOS job (runner shortage).
- The two-step stack (#201, #202) blocks all further epic-4 work until you review the migration.
