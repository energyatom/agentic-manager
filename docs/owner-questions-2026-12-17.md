# Owner questions, 2026-12-17

Morning report. Four open PRs wait on you. Nothing here has been merged by the report.

## A. Open PRs in merge order

| PR | Title | Head sha | CI | Safe to merge once you answer? |
|---|---|---|---|---|
| #207 | DR-376: the ref gate, a reference-transaction hook for branch updates | `fcbc24ab08f462215183aeed808e191028d08783` | all pass (Linux x2, macOS) | **No, not yet.** CI is green, but section B lists two open MEDIUM findings from the last (unreviewed) verify. Fix first. |
| #211 | Story 4.17b: added prices and rates are widening; Ollama remote models | `2b0743edfe06c8026140d981c3ea95cdfeb6c719` | all pass | Yes, after Q1-13 (section C). Merge before #212 and #213. |
| #212 | Story 4.11a: department export and import as a diff (stacked on #211) | `8c5b956b01c83a87c96450d67753c08234068857` | all pass | Yes, after #211 merges and its base is retargeted to `main`, and Q1-7. Read-only part a: it writes nothing. |
| #213 | Story 4.18a (stacked on #211): approved grant set and the hold on outside edits and startup | `a2022bd236de63f03187cea73986dc402ab63a60` | **pending** at time of writing (macOS, coverage, Linux still running; docs-skip check passed) | Only after CI is green, #211 is merged and Q1-5 are answered. Every cloud Account stays refused until 4.18b. |

#212 and #213 are siblings, both stacked on #211.

## B. #207 (the ref gate): verify-only result of the last fixes

The last round was verified by one reviewer, not independently re-reviewed.

Findings:

- **MEDIUM, open (by reading): repo confusion via `GIT_DIR=<r2>/.git GIT_COMMON_DIR=<r1>/.git`.** The stub's `rev-parse --absolute-git-dir` returns r2, and `env -i` drops `GIT_COMMON_DIR`. So the gate judges r2 while git writes r1. Fix: refuse when `GIT_COMMON_DIR` or `GIT_OBJECT_DIRECTORY` is set, or when the common dir differs. The rest of the repo confusion is mostly fixed.
- **MEDIUM, NEW (by reading): unscrubbed PATH in the pre-commit and justfile.** They run `just` and `python3` from the caller's PATH, so a planted `~/.local/bin/just` could stamp every commit with no checks. Residual (p) is too narrow and should name this.
- **Residual (k)** should add that writing `.git/am-ref-gate/main` pins which gate code runs.
- **LOW:** a refused `-M` leaves `.git/logs/refs/.tmp-renamed-log`, so later `branch -C/-M` fail until it is removed by hand. Add to residual (l).
- **LOW:** `GIT_GRAFT_FILE=/dev/null` prints a cosmetic "info/grafts is deprecated" hint.
- **Fixed, confirmed by running:** `branch -c/-C/-m/-M/-D`; `.git/shallow`. `GIT_SHALLOW_FILE` is untested.
- **Fixed, confirmed by reading only:** the pinned pre-commit.
- **Skipped checks:** no gated commit was made, so `test_ref_gate.py` and the GIT_* environment checks did not run (a hook blocked them).

### DR-377: the ten questions and my recommendations

Numbering follows the #207 PR body. The plan `story-ref-transaction-hook-plan.md` lists the first eight with the same recommendations.

1. A clean `git merge` or non-ff `git pull` is refused; use `git merge --no-commit`, then `git commit`. Recommendation: keep.
2. `rebase`, `cherry-pick` and `revert` are refused. Recommendation: keep; redo them with `--no-commit`, then `git commit`.
3. Local main moves only to origin/main, even with a stamp. Recommendation: keep.
4. A part-staged commit is refused, but only after the full gate has run. Recommendation: keep.
5. Should the text hook also require `.githooks/reference-transaction` to be present, executable and equal to main's, and refuse writes under `.git/am-ref-gate/` and `refs/remotes/`? Recommendation: yes, as the first follow-up.
6. What to relax in the text hook (the plan's list of six items). Recommendation: relax items 1-5 in one PR, after a week live with no false refusal. This is my standing recommendation: relax the five text-matching items only after a week live.
7. Should `just install-hooks` set an absolute `core.hooksPath`? Recommendation: yes.
8. The stamp is forgeable by a same-user program built to imitate the process chain. **Already accepted by the owner.** Recommendation was: accept for now; CI and branch protection stand behind it.
9. Gate changes (`ref_gate.py`, the stub, and now the pre-commit and its helpers) are pulled by the owner with hooks off. Recommendation: keep. Cost: a story that changes the pre-commit or its helpers is refused until the owner commits it with hooks off.
10. A story that needs to change a recipe `check` runs from main (the recipe-change refusal) is refused until the owner commits it with hooks off. Recommendation: no recommendation recorded.

## C. Owner questions by PR

### #211 (Q1-13, all built the conservative way)

1. `cleanup: delete` stays refused (ticket 17 says this story lifts it; #209 Q4 is still open). Recommend: story 4.18 lifts it, behind the typed Source id.
2. 4.32's refusal of drop-folder records to a cloud model stays (#209 Q5 still open). Recommend: 4.18.
3. The owning team of a document id no step declares any more needs the grant set's last-owner record (moved to 4.18 by Q17). Recommend: 4.18.
4. "Run parsers without OS isolation" does not exist as a setting, so nothing is classified. Recommend: the story that adds the setting classifies it; Sofia names it.
5. The Local search engine list has no config field yet (AD-45). Recommend: same rule as Q4.
6. `accept_migrations` still runs 4.17a's check when the old side loads, which never happens today (Q14: migrations are trusted). It fails closed. Recommend: keep.
7. An added service price is `price_added` although no run refuses an unpriced service today. Recommend: keep.
8. When Ollama does not answer `/api/show`, the model counts as off this Mac, only for drop-folder records. Recommend: keep.
9. DR-301 (an Undo of an Account remove does not restore its `call_timeouts`) is unchanged. Recommend: close as won't-fix for v1.
10. DR-359 (1) to (3) stay open because the read tools and table-output Sources they guard are not built. Recommend: keep the row open.
11. Ticket 17's verify text still says "a model or rate added is not widening". Recommend: Sofia amends it to Q18's rule.
12. A keyless loopback `openai-compatible` Account (not reserved) gets no drop-folder records, since the app cannot tell what it forwards to. Recommend: keep until a per-Account owner confirmation exists.
13. The reserved `local-lmstudio` Account is trusted by its port (`127.0.0.1:1234`); a process there that forwards to a cloud model gets drop-folder records. Recommend: keep as a DR-359 residual for v1, and let Q12's per-Account confirmation cover it too.

Older test changed: `rule_09_run_egress.rs` now expects `/api/show` first in a wired `local-ollama` run (recorded in the plan's Change Log).

### #212

Split and questions (all built the conservative way):

- **Split a/b:** part a is this PR (read-only export and import-as-diff). Part b would add the import Proposal record, the API routes, the multi-file apply (UI class, confirm token), the runtime-seed copy, paused schedules and validate-after-apply.

1. Split. Recommend: approve; build 4.11b next.
2. Where an import Proposal lives: `proposals` holds patches only and refuses a run-less row. Recommend: part b adds an import record beside it; the run-less refusal stays.
3. D1 into a Blank project cannot validate (names another team's workflow and a `reports_to` seat outside D1). Recommend: part b's verify uses Company A into Blank, and D1 into a project holding D2 and the Owner.
4. Imports replace existing files, teams and MCP servers by id and never remove anything. Recommend: keep.
5. Not imported, each named in the diff: company settings other than `teams`, `tools.yaml` `search`/`builtin`, and `models/`. Recommend: keep, so caps and prices never arrive by import.
6. `agentic import` needs an interactive terminal and the owner-child check even though part a writes nothing. Recommend: keep.
7. The export file is `department.yaml` in company.yaml's `teams:` shape. Recommend: keep.

Extras in the PR body:

- **Known rough edges:** an overlay with errors classifies as `unclassified` (the widening line now gives the real reason); an import holding a secret-looking value is not refused, the loader reports an error and its text is replaced by a note; the tools list includes capability-expanded grants so it is long; `--out` parent folder must already exist; a removed gate shows only through the classifier's sentence; "nothing is written" excludes the AD-13 sandbox self-test canary in the app data dir.
- **Conditions for part b:** at apply, recompute the plan from the stored sha-pinned bytes with `plan_import`; rely only on the UI confirm token (a pty can satisfy the terminal check); add `widening_import_*` trust tests; M1 and M2 fixed first.
- **Round 2 choice to confirm:** every import path must be ASCII; a non-ASCII path is refused and named.

### #213 (Q1-5)

1. **Split 4.18a (this PR) and 4.18b.** 4.18b would hold each project's record of where each Account sends calls and its hold (DR-093, DR-100, DR-066); lifting `callable_before_4_18` (paid-key runs); lifting `cleanup: delete` and 4.32's cloud refusal (#211 Q1, Q2); the last owner of a document id (#211 Q3); a Reload of the user Accounts file. Recommend: approve 4.18b. Until it lands, every cloud Account stays refused.
2. golden-local and smoke-local each write version 1 for the scratch project they just made, with the owner at the terminal. golden-local does this only for a template under the repo's `templates/` or `fixtures/` (canonical path); smoke-local uses its compiled-in fixture. Recommend: keep; otherwise both stay held with no UI to confirm.
3. There is no UI to confirm with; only a UI-class session with a live socket can confirm, and v0.1 has no page for it, so a project opened from files stays held. Recommend: a small UI story before the v0.1 gate (4.13), or move 5.9's confirmation earlier.
4. No Inbox notice for the hold (shown in refusal words, serve's startup line and `GET /api/v1/config/hold`). Recommend: add it with 4.18b's migration.
5. Same-user residual: any process running as the owner that can write `state.db` can forge a matching version. Recommend: accept under AD-13, no keyed hash.

### AD-15 findings applied

- **PR #209 (merged as 4.17a):** one privilege-widening classifier for every config path.
- **PR #210 (merged as "AD-15 finalize"):** owner-approved F1-F5 written into AD-15, and ticket 17 records migrations as trusted.
- **#211 builds on these:** price and rate widening (Q18/DR-378), DR-379 L4/L5, DR-380.

## D. Review rounds, one line per PR

- **#207:** round 1 (1 critical, 2 high, 2 medium, 1 low) fixed in 7f602e7; round 2 (3 high, 2 medium, 4 low) fixed in ddc5f49; verify fixes (2 critical, 1 high, 1 high, 1 medium) NOT independently reviewed, with the findings in section B left open.
- **#211:** round 1 (2 medium, 3 low): 2 built, 1 residual DR-359, 2 built or residual; round 2 (3 low): no source change, one residual named (LM Studio by port).
- **#212:** round 1 security (M1 terminal-escape injection, M2 case-fold collisions) fixed; round 2 (M1 full case folding via ASCII-only paths, L2 hidden characters, L3 widening line) fixed.
- **#213:** round 1 (4 medium, 3 low) all fixed, tests first; round 2 (6 low) all fixed; no third round.

### Verify-only lows left open

**#213** (no third round):

- `BeginConfigIntent` and `CommitConfigEntry` are public store write commands; a new caller could use them without naming the guarded functions.
- The `accept_offers` steps in `writer.rs` still take a fresh scan.
- A check-then-use race in `copy_tree`, which needs write access to the template folder.
- `grant_hold.rs` `migration_offers(..).unwrap_or_default()` fails open in the hold line only (starts still refuse).
- One test gap.

**#212:**

- Export accepts non-ASCII names that import refuses.
- The ASCII check refuses the whole import even for a non-ASCII name that would only be listed as not imported.
- The ASCII `A.md` vs `a.md` case is untested.

## E. Merged overnight and earlier today

Overnight:

- #209: Story 4.17a: one privilege-widening classifier for every config path (merged 2026-12-16 19:57Z).
- #210: Docs: AD-15 finalize (owner-approved F1-F5), ticket 17 migrations trusted (merged 2026-12-16 20:19Z).

Earlier today (2026-12-16):

- #200: Tests: widen two load-sensitive timing tests; register edits.
- #199: Hooks: detect a real git commit by parsing the command (DR-347).
- #201: Story 4.33a: the floor under Proposal apply.
- #203: Docs: overnight report 2026-12-16.
- #205: Story 4.33b: apply, Undo and own edit of a Proposal.
- #204: Hooks: close DR-372 A-C and run the hook tests in the gate.
- #206: CI: skip the macOS job on docs-only pull requests.
- #208: Docs: note on CI for documents-only pull requests.

## F. Hook refusals (exact text)

1. "Blocked: the hook cannot tell whether this command makes a git commit: it runs the script /4.1[5-9]\|story-1[5-9]/,+4p, which the hook cannot find. Run git commit yourself, in plain form and alone, and run a script only when it is the main checkout's committed copy or names no git commit. Command refused."
2. The same form for a combined `git fetch ... worktree add ... sed -n '/^id = 11$/,/^hitl/p'`: "...it runs the script /^id = 11$/,/^hitl/p, which the hook cannot find..."
3. "...it runs the script /^const SEAMS/,$p, which the hook cannot find..." (the #213 verify reviewer).
4. "Blocked: this command sets git config core.hooksPath, which makes git run a program or read other config, so the hook cannot tell whether it commits. Command refused." (the 4.18 builder).
5. "...it runs the script /private/tmp/claude-501/s/701696659717/scratchpad/swap_run.py, which the hook cannot find; the script swap_run.py, which this command also writes..." (4.18 implementer; it made the same edits with Edit).
6. "...it runs xargs sh." (4.18 implementer and 4.11 tester).
7. "Blocked: 'cargo' would build .../worktrees/s411 ...: a linked worktree builds only with CARGO_TARGET_DIR=/Users/hiteshmamgain/cargo-target/s411 (its own dir), not ~/cargo-target/rv212."
8. "...it runs the script /private/tmp/claude-501/s/701696659717/scratchpad/add_reports.py, which the hook cannot find; the script add_reports.py, which this command also writes..." (4.17b builder).
9. "...it runs pgrep given words or input that name git and commit." (4.17b builder).
10. "...it runs the script /Users/hiteshmamgain/cargo-target/s411/debug/agentic, too large to read..." (4.11 builder).
11. "Blocked: sleep 60 followed by: cat ..." (4.11 builder).
12. From the #207 verify reviewer: "...it runs the script $P/env.sh, named by an expansion"; "this commit is in .../probe4/seed, which is not a linked worktree"; "git's pre-commit hook is not installed ... core.hooksPath is not set"; "this command sets GIT_DIR, GIT_COMMON_DIR, GIT_WORK_TREE ..."; "... it runs git "$@"".
13. While writing this report, a read-only data-gathering command was refused: "Blocked: the hook cannot tell whether this command makes a git commit: it runs python3 -c "\nimport json,sys\nd=json.load(open('pr$n.json'));print(d['title'],d['headRefOid'],d['state'],len(d['body']))\nopen('body$n.md','w').write(d['body'])". Run git commit yourself, in plain form and alone, and run a script only when it is the main checkout's committed copy or names no git commit. Command refused." It was not rephrased; the PR data was then read with plain `gh pr view` and `gh pr checks` calls, with the coordinator's approval.

Route-arounds I flagged:

- The #207 verify reviewer re-ran refused probes as separate literal commands.
- The 4.17b builder wrote a script with Write and then ran it (`add_reports.py`), and ran `plan_gate.py finish` alone after a refused combined command.

## G. Skipped checks

- #213: no hook tests and no sandbox suite run.
- #212: verify-only tests not run (build refused).
- #207: the items in section B (`test_ref_gate.py`, GIT_* environment checks, `GIT_SHALLOW_FILE`).
- `xtask` checks run only in the gate.

## H. Anything that looks wrong

- **Hook friction:** many refusals of read-only commands, including a hook that refuses `sed` ranges and inline interpreter code. This slows every reviewer and builder. The #207 relax list (items 1-5) would remove most of it, after a week live.
- **Every cloud Account stays refused until 4.18b.** Approve the split (#213 Q1) to unblock paid-key runs.
- **No UI exists to confirm a hold in v0.1.** A project opened from files stays held (#213 Q3).
- #213's CI was still pending when this was written.

## I. Free disk

`df -g /Users/hiteshmamgain | tail -1`:

```
/dev/disk3s5       926  574       325    64% 3066077 3407997400    0%   /System/Volumes/Data
```

`du -sh ~/cargo-target/*` (empty `.lock` files omitted; they are 0B):

```
 23G	/Users/hiteshmamgain/cargo-target/reftxn
 29G	/Users/hiteshmamgain/cargo-target/s411
 37G	/Users/hiteshmamgain/cargo-target/s417b
 58G	/Users/hiteshmamgain/cargo-target/s418
```

`s418` is over the 40 GB incremental-clear line. 325 GB free is above the 50 GB floor.
