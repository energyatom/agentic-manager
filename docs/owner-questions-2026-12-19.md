# Owner questions, overnight run 2026-12-18 to 2026-12-19

Written by the manager session at about 05:15 IST (the run was due to report at 08:30; nothing buildable was left, so it reports early). Short form: each PR body holds its own questions and recommendations.

## A. Merged this run

| PR | What | Head |
| --- | --- | --- |
| #219 | Story 4.18c: journaled destination path, hold notice, typed-id cleanup delete | 281d557 |
| #220 | Q11 story: import apply also pauses outside workflows that reach imported content | c2e5490 |
| #221 | Story 4.19: Company A synthetic drop files for Table T1 | 6317b3f |

All three merged on all-green after your answers (macOS job on #221 was a runner cancellation; one rerun passed). Earlier this run (already reported in docs/owner-questions-2026-12-18.md): #207, #217, #218, #222.

## B. Open PRs, in the order to look at them (none merged; every one has open questions)

1. **#225, story 4.27 (hitl, redaction and network words).** Reviews: round 1 two mediums fixed (PGP block over 16 KiB leaked; check doc `git switch` failed), round 2 one medium fixed (PGP block ended early by a prefixed line), verify-only clean. Left for you: the PGP/PEM question (DR-212: PEM over 16 KiB still streams out after the bound; recommend the same tail in a follow-up), DR-076 (keep), refusal-log limit 10 a minute (keep); two doc-comment/Q1 wording lows (comment on the PR). Your hands-on check: `docs/owner-checks/4-27-redaction-network-words.md`. Unverified: whether the #207 hook lets `git worktree add --detach` run in the main checkout; paste what it prints.
2. **#224, story 4.14 (hitl, server starts at login).** Two review rounds, all mediums fixed (pairing code no longer written to `service.log`; check-doc exports re-set after logout). 13 questions in the PR, builder recommends accepting 1-7, 9-11, a register follow-up for 8 (log not rotated), recording what step 14 shows for 12; 13 is whether the launch code shows in `ps`. Hands-on check: `docs/owner-checks/4-14-login-start.md` (nothing was installed on this Mac). The `serve` pairing-code rule is "no code when stdout is a regular file" (not "stdin not a terminal"): the 3.2/3.19 tests need a code on a pipe.
3. **#223, story 4.18d (probe ledger, last owner, destination record).** Round 1 no medium (six lows fixed), verify-only clean. 8 questions, all "keep" except (b), the per-Source cloud refusal for drop-folder records, which is NOT built (AD-30 / DR-288: recommend moving it to epic 12's folder two-step). Q3 now includes: Stop everything refuses a probe. Q8: no restart sweep for a reserved probe row that a crash left open (counts in full, fail-safe). Three test-gap lows left for you: assert the parsed `excess_micro_usd`; a happy-path cloud probe with a `base_url`; a trailing-slash case in `same_destination`. Migration 0053.
4. **#226, Q11 tracing follow-up (entry 40).** Round 1 no medium. Q1 table readers by team ownership/grant; Q2 only a changed team counts as merged; Q3 Source loads not paused (also: Knowledge and output-table readers of an imported Source are not traced; event-trigger chains of a traced workflow are not followed); Q4 dashboards info only; Q5 still needs the justfile line from #220 Q5. Lows are in a PR comment.

## C. Not committed: #207 follow-up (gate change, yours)

Branch `story/ref-env` (worktree `.claude/worktrees/refenv`, at e78e528, behind main by one commit) holds the staged change that makes every gate git call run without the four extra GIT_* names (stub `env -u`, pre-commit `unset`, a test with canary values, DR-384 updated). The ref gate refused the commit ("a gate change is the owner's"). Commands to commit it with hooks off are in the run's chat report. Question: should the gate also refuse when git sets `GIT_TRACE2_PARENT_SID` for a judged update (builder: yes, untested).

## D. Not built

- **4.12 (refactor sweep):** `after` lists 32 stories, among them 14, 27 and 18-series work that is still unmerged.
- **4.13 (v0.1 gate):** yours, as ordered.
- #220 Q5 (justfile line for `import-outside`): commands were given in chat; not yet confirmed done.

## E. Refusals (exact text, none worked around)

- Edit before the plan was open (4.36 / 4.14 / 4.27 / 4.39 builders, same form): "Blocked: story N has no open plan in tickets/epic-triggers-budgets-safety-floor/tickets; write and approve the plan, then log the red run, before any src/ edit." Fix each time: reopen the plan, log the red run, same edit.
- Ref gate on #207 follow-up: "ref gate: refused refs/heads/story/ref-env -> a03a4c4faced: it changes .githooks/reference-transaction, which runs this gate; a gate change is the owner's. …(DR-383)" then "ref gate: the gate did not accept this update; ref update refused (fail closed, DR-383)."
- "Blocked: the hook cannot tell whether this command makes a git commit: it runs the script /…/p, which the hook cannot find. Run git commit yourself, in plain form and alone, and run a script only when it is the main checkout's committed copy or names no git commit. Command refused." (sed ranges, several builders.)
- "Blocked: the hook cannot tell whether this command makes a git commit: it runs pgrep given words or input that name git and commit. …" (wait loops, four builders.)
- "Blocked: this command sets HOME, GIT_CONFIG_NOSYSTEM, GIT_ASKPASS, which makes git run a program or read other config, so the hook cannot tell whether it commits. Command refused." and "…sets git config core.hooksPath …".
- "Blocked: the hook cannot tell whether this command makes a git commit: it runs python3 $A. …"
- cargo without the worktree's own `CARGO_TARGET_DIR`, and a commit with an env prefix ("Write an agent commit in the plain form …"): builder slips, rerun correctly.
- One gate failure: `xtask::seam_guard` flagged `.admit(` in am-server (reserved for ToolGate); renamed to `take_line`.

## F. How files were changed (manager)

`gh pr merge` (#221), `gh pr comment` (#225, #226), `git fetch`, `git merge --ff-only` and `git worktree add/remove` in the main checkout area, `rm -rf` of `~/cargo-target/s419` and its lock, Write of this file, one plain `git commit --no-verify` of it (docs only). Builders used Edit and Write only; the exceptions they listed are `cargo fmt --all`, `plan_gate.py finish`, `git add`, `git merge --no-commit origin/main` and plain commits.

## G. Disk and anything wrong

331 GiB free. Build folders kept: s414 and s418d, s427, sq11t, refenv (about 28 GB each at most; none over 40 GB; none cleared). Delete them after their PRs merge.

Wrong or flaky: the hook test `test_a_change_after_finish_is_refused_until_reopened` flaked once earlier; the pre-commit's scrubbed PATH needs cargo-nextest in `~/.cargo/bin` (you linked it); 105 `(assumed)` rows in the register block the v0.1 gate.

## H. Your remaining v0.1 gate to-dos

- [ ] Look at #225, #224, #223, #226 and answer their questions (#223 and #226 are not hands-on; #224 and #225 need your check steps on the Mac).
- [ ] Run the 4.14 and 4.27 hands-on checks and tell me what each step printed; then merge or amend.
- [ ] Commit the #207 follow-up with hooks off (commands in chat), merge it, write the pin, pull.
- [ ] Commit the `import-outside` justfile line (#220 Q5).
- [ ] Ask Sofia to amend ticket 19's verify (load half moves to 12.9, xlsx with 12.9, epic 5's apply calls `seed_drop_files`).
- [ ] Decide DR-212 (PEM tail) and the register follow-ups: log rotation (4.14 Q8), real-launchd CI test (4.14 Q9), Source loads under the scheduler (4.40 Q3).
- [ ] Build 4.12 (after the above merge) and 4.13: confirm or change every `(assumed)` register entry (list: `docs/register-assumed-2026-12-14.md`; `cargo xtask` release mode names each), close or de-scope every open must-close entry.
- [ ] Run `just golden-local` on your Mac (checklist: `docs/3.13-golden-local-checklist.md`); the v0.1 tag needs the record on the commit.
- [ ] Tag v0.1 once `just release-check` passes; start shadow-running your departments beside Paperclip.
