---
epic: epic-triggers-budgets-safety-floor
date: 2026-12-27
verdict: accepted-with-open-items
criteria: declared
headless: true
---

# Retrospective: epic 4, triggers, inputs, budgets and safety floor (v0.1)

**Verdict since 2026-12-29: accepted with open items** (see Acceptance verdict). The text below is the retrospective as it was written on 2026-12-27.

**Read the verdict with its reason.** The machine verdict is `rejected` because the ticket tree still shows seven tickets as unfinished. All seven are merged on main, so that part is a record-keeping fault. One real gap stands beside it: the nightly fuzz job has never passed (finding F1). The owner tagged v0.1.0 on 2e2d07d, and the owner's decision overrides this verdict.

## Epic summary

Epic 4 has 58 tickets, all merged between 2026-12-04 (#94) and 2026-12-27 (#309). `tickets.py status` lists 60 rows, because two plans show up as extra rows (F2).

- **Done:** 4.30.
- **Still at `built`, not called done:** 50 tickets, all others not named here.
- **Unfinished in the tree, merged on main:** 4.4 (#152, `in-review`), 4.5 (#158, `in-review`), 4.6 (#166, `in-progress`), 4.15 (#159, `in-progress`), 4.16 (#174, `in-progress`), 4.27 (#225, `planned`), 4.43 (#236, `planned`).

`tickets.py status` returned no `pending_tickets` key. The list above applies the skill's own rule: `status` is not `built`, and `state` is not `done` or `dropped`.

### Tickets, pull requests and plan baselines

| Ticket | PR | Baseline | Ticket | PR | Baseline | Ticket | PR | Baseline |
|---|---|---|---|---|---|---|---|---|
| 4.20 | #94 | 3854dc5 | 4.6 | #166 | 2a84ac1 | 4.27 | #225 | 22d257e |
| 4.21 | #103 | 9881abf | 4.16 | #174 | 87fafc1 | 4.41 | #229 | fab4e50 |
| 4.22 | #107 | b8a4e3a | 4.7 | #184 | fa798db | 4.12 | #230 | ba34eab |
| 4.23 | #110 | 46ae15b | 4.32 | #187 | ab119dc | 4.42 | #232 | f6cd4e7 |
| 4.24 | #114 | edefdc5 | 4.8 | #191 | 3c876a1 | 4.43 | #236 | b595659 |
| 4.25 | #118 | 7aa5597 | 4.9 | #193 | ac5d319 | 4.44 | #237 | b595659 |
| 4.26 | #125 | d0305e1 | 4.10 | #194 | 0d09f05 | 4.45 | #238 | b595659 |
| 4.29 | #137 | 8f72f1e | 4.33 | #201 | 041fdde | 4.46 | #242 | e1a147e |
| 4.1 | #138 | 3d8cc53 | 4.34 | #205 | 6098619 | 4.47 | #244 | e3b5735 |
| 4.28 | #139 | 3d8cc53 | 4.17 | #209 | 74ed84a | 4.48 | #253 | 9bb7bb3 |
| 4.2 | #142 | 65b95c2 | 4.35 | #211 | 4010ff6 | 4.49 | #255 | 1e9b788 |
| 4.3 | #145 | e8b3e1e | 4.11 | #212 | 2b0743e | 4.52 | #258 | 87fc0f7 |
| 4.4 | #152 | 236a7d8 | 4.18 | #213 | 2b0743e | 4.50 | #257 | 812c55b |
| 4.30 | #153 | 31b5241 | 4.56 | #217 | 66f7c42 | 4.53 | #261 | cbf4b38 |
| 4.5 | #158 | 83c8d8f | 4.36 | #218 | 114b86f | 4.51 | #264 | ea0638b |
| 4.15 | #159 | 412ae29 | 4.37 | #219 | 21e6ebd | 4.54 | #277 | 501cf88 |
| 4.31 | #161 | 87f435e | 4.38 | #220 | 89d3597 | 4.55 | #278 | c1fb121 |
| | | | 4.19 | #221 | 89d3597 | 4.57 | #290 | e5dce5c |
| | | | 4.39 | #223 | e78e528 | 4.58 | #299 | aa6b8b6 |
| | | | 4.40 | #226 | 22d257e | 4.13 | #309 | 55aa2a7 |
| | | | 4.14 | #224 | 22d257e | | | |

Five plans in the folder have no ticket: DR-345 (two), DR-350/351, DR-372 and the reference-transaction hook.

### Evidence inventory

- **Read:** the epic file (Requirements and `Done when`), the end of the memlog, all plan frontmatter, the register rows cited here, PR descriptions from #94 on, CI run metadata, the owner reports of 2026-12-13 to 2026-12-21, the owner checks, the standing rules and the release note.
- **Read in part:** the plans. The review records were read in full for 4.13, and in part for 4.6, 4.8, 4.17 and 4.32. For the others, only the lines a search returned were read.
- **Diff range:** one range, `3854dc5..2e2d07d`: 220 commits, no merges. Per-plan ranges were not run one by one. The range also holds the end of epic 2 and the start of epic 5, so its totals are not epic 4's alone.
- **Missing:** session logs were not read. No run folders exist in the epic folder. There is no retrospective for epic 3.

## Findings

Each finding names its source and what to do about it.

### Specification against what was built

**F1. The nightly fuzz job has never passed, and nobody recorded it.** *Fix now.* R8 asks for nightly fuzzing of the parsers, and the epic's Notes say a crash becomes a bug ticket. GitHub's run list shows 14 `fuzz-nightly` runs that ended in failure and none that succeeded, since the job arrived with #166 on 2026-12-13. The register, the owner reports and the v0.1.0 release note do not mention it. `just release-check` does not look at it either (no mention of fuzzing in `xtask/src/release_check.rs`). The cause was not read, so it could be the job's setup or a real parser crash or hang: the job fails on either.
Prevention: someone has to own the result of every scheduled job.

**F2. The ticket tree does not show what was merged.** *Fix now (Sofia).* Five plans kept `in-review` or `in-progress` after their merge (4.4, 4.5, 4.6, 4.15, 4.16). 4.27 and 4.43 show as `planned` because their plans say `type: story`. `tickets.py` (line 327) reads any file with a ticket type as a ticket of its own, so it never joins those plans to their entries. The other plans say `feature`, `fix`, `bugfix` or similar, and join.
Prevention: compare the tree with the merged PRs before an epic's gate story.

**F3. The sample's `f2-d1` summary is not based on the table it names.** *Deferred, tracked.* DR-485, with stories 7.2 and 7.3 as its target, and a known limit in `docs/release-notes/v0.1.0.md`. The chain test loads the table through a labelled stand-in, because a Source cannot load a table before epic 12 (4.13 plan, Design Notes).

**F4. On the real model, F1 still needed a person at the review.** *Accept, and watch.* The owner's final golden-local run (qwen3.5:9b) passed, but the report review escalated after three AI returns, past `max_returns` 2, and the owner approved it. That is story 4.26's rule working as designed. It also means that this run did not show the AI review ending without a person. Source: the owner's message of 2026-12-27; open PR #313 records it.

**F5. Interim rules outlived the stories they waited for.** *Deferred, tracked.* The architect's Validate pass of 2026-12-20 found 42 open register rows that named only merged stories (DR-394, closed). It also found text that still says "until story 4.9" (DR-395, still in `crates/am-config/src/step_sources.rs:80`), and two delivery paths for hand-offs (DR-397, `crates/am-app/src/run.rs:1763`). Both open rows go to 5.14.

### Size and structure

**F6. Two files keep growing.** *Defer to 5.14.* `crates/am-store/src/lib.rs` went from 5,914 to 7,836 lines and `crates/am-engine/src/run.rs` from 6,006 to 7,324 (`git show 3854dc5:<file>` against 2e2d07d). `crates/am-config/src/kinds.rs` stands at 4,568. No single story caused it, and no register row names it. Across the range, the crates' `src` gained 67,209 lines and their `tests` 117,012.

**F7. Architecture delta: no finding, on a narrow check.** No `Cargo.toml` of a new crate appears in the range, and `check-deps` runs in every commit gate. The dependency graph was not compared before and after.

### Reviews

**F8. The second review round earned its cost on risky stories.** *Keep.* For 15 epic 4 stories, both rounds left a severity I could read. In 8 of them round 2 still found something medium or higher: 4.2, 4.3, 4.6, 4.8, 4.13, 4.17, 4.21 and 4.34. Two of those were high: a forged human actor could apply a Proposal (4.34, #205), and an unclear review could sit inside a passing golden record (4.13, #309). In the other 7 it found only lows: 4.18, 4.22, 4.23, 4.30, 4.35, 4.36 and 4.38. The plan gate (#188) also had a high in round 2.

| Story | Round 1 | Round 2 |
|---|---|---|
| 4.21 | fixed: 1 high, 3 medium, 2 low | fixed: 2 medium, 3 low |
| 4.2 | fixed: 3 medium, 3 low | fixed: 2 medium, 3 low |
| 4.3 | fixed: 5 medium, 1 low | fixed: 2 medium, 2 low |
| 4.6 | 1 high, 4 medium, 5 low | 5 medium, 5 low |
| 4.18 | 4 medium, 3 low | 6 low |
| 4.13 | 1 high, 4 medium, 6 low | 1 high, 1 medium, 3 low |

### Process: what slowed the epic

**F9. CI on macOS.** *Fix now.* The CI run list from 2026-12-01 to 2026-12-27 covers all epics. By final result it holds 832 `ci` successes, 144 failures and 7 cancellations. 79 workflow runs were started again, for 99 extra attempts. The causes were not sorted run by run. Two are documented: GitHub cancels a macOS job after 15 minutes when no runner takes it (#172, #196 or #198, #221, #272, and #293 twice), and the job itself takes 38 to 45 minutes (DR-476). One attempt was stopped at 45 minutes with every test green. The limit is now 60 minutes (#304). The speed-up, DR-481, has no ticket.

**F10. Two clean-up flakes.** *Fixed; one cause still open.* DR-467 (`ENOTEMPTY` in the browser tests) turned four CI runs red on 2026-12-26 (PRs 298, 300, 301 and 303, two of them documents only) and was fixed the next day (#306). DR-475 (the plan-gate test's own clean-up) was first reported on 2026-12-18 (owner report, D4), but registered only on 2026-12-26, after it failed again in the gates of #293 and #294. #312 adds a retry; the cause is not shown and the row is open.

**F11. The commit gate refused its own green runs.** *Fixed in #312.* DR-441: a gate that finished deleted other gates' start records older than 20 minutes. Commits of #277 and #293 were refused with every check green and had to run the whole gate again. This also shows that those two gates took more than 20 minutes; no gate durations are logged.

**F12. Hook refusals.** *Fix now (owner).* Ten merged PRs since 2026-12-09 quote refusals (27 lines), and five owner reports hold 24 more lines; the two overlap, and most later refusals are only in builder reports. Most of the quoted ones are read-only commands: `sed` ranges, `pgrep` waits, reading `core.hooksPath`, running the built binary. 14 PRs from #261 to #309 were committed without `/verify` because the hook refused its runner. The owner already approved the cure on 2026-12-17: relax items 1 to 5 of the ref-gate plan's list in one PR, after a week live with no false refusal (DR-381, Q6). The ref gate went live with #207 that day. The relaxation has not been made. DR-441 was a false refusal inside that time, so the owner decides whether the condition is met.

**F13. Owner round-trips.** *Accept.* The epic produced eight `owner-questions` files between 2026-12-13 and 2026-12-21, and 82 of the 190 PRs merged from 2026-12-09 have a documents or planning title. The two stories that needed an owner check stayed open longest: #224 and #225, from 2026-12-18 to 2026-12-20. The questions were real ones (money, security, deletion), and batching them overnight worked.

### What worked

- **Tests first held.** Plans carry their red runs, and since #188 the plan gate enforces it. In 4.13, 18 of 19 new gate tests failed before the code existed.
- **The safety suites are real.** 2e2d07d has 182 entries in `crates/am-e2e/tests/trust` and 65 in `tests/engine`, support folders included.
- **Splitting large security stories.** 4.10, 4.11, 4.17 and 4.18 became 11 PRs, each reviewed on its own.
- **Real-model runs found what fakes could not.** golden-local failures led to 4.21 to 4.26, 4.57 and 4.58.
- **Flakes were traced, not only retried.** DR-344, DR-353 and DR-410 each ended with a cause in the register.

## Behavior verification

I exercised nothing: this run was documents only, with no builds. From the owner's message of 2026-12-27, on 2e2d07d: golden-local passed on qwen3.5:9b with the raw stream on, and `just release-check` said the commit may be tagged with all suites green.

`bmad-review` was not run on the epic's diff. The range changes 1,216 files, and each story had its own review. The seams between stories were checked only through the architect's Validate pass (`docs/validate-pass-2026-12-20.md`) and F5. So this is "not checked again", not "checked and clean".

## Previous-retro follow-through

Nothing to follow through on: epic 3's folder has no retrospective file.

## Action items

| # | Action | Owner | Kind |
|---|---|---|---|
| A1 | Read the last `fuzz-nightly` log, register the cause, and fix it. A parser crash or hang is a bug story ahead of 5.30. | Manager, Sofia | remediation |
| A2 | Add the standing rule: the manager reads every scheduled job each morning, and a red one gets a register row that day. The owner check for a tag gains a step that looks at the last fuzz run. | Hitesh | process |
| A3 | Decide whether DR-381's condition is met, then commit the hook relaxation (items 1 to 5) with hooks off. Afterwards a builder proves that `/verify` runs. | Hitesh | process |
| A4 | Give DR-481 a ticket right after 5.33. It measures each step first and drops no test. | Hitesh, Sofia | process |
| A5 | Correct the seven ticket records: finish five plans, and change `type: story` to a plan type such as `feature` in the plans of 4.27 and 4.43. | Sofia | record |
| A6 | Add the split of `am-store/src/lib.rs` and `am-engine/src/run.rs` to 5.14. | Sofia | remediation |
| A7 | Register a flake the first time it is seen (DR-475 waited eight days). | Manager | process |

All are proposals. Nothing was applied.

## Decision records

One proposed, not written, because a headless run only proposes:

- **The ref gate is not a wall against an agent running as the same user; CI and branch protection are.** Plan `story-ref-transaction-hook-plan.md` (owner decision, 2026-12-16), commit 89d3597. Today it lives only in that plan and in DR-383.

The epic's other lasting decisions that I met are already architecture decisions (AD-15, AD-16, AD-42).

## Acceptance verdict

**Accepted with open items** (2026-12-29; the owner's decision, relayed by the manager and written by Sofia).

- **What changed since the first verdict:** A5 is done by story 4.59 (PR 342), and the ticket tree shows no unfinished story. F1 is closed: the nightly fuzzing is green on main, and the parser fault it found is fixed (DR-487, DR-490). The owner check of 4.14 passed (`docs/owner-checks/4-14-login-start.md`).
- **Open items:** F3 (DR-485), F5 (DR-395, DR-397), F6 (DR-510) and F10 (DR-475).
- **Read the five finished plans with care:** `plan_gate.py finish` seals the source of the day it runs, so the seals of 4.4, 4.5, 4.6, 4.15 and 4.16 show the source of 2026-12-29, not what each story merged. The owner approved finishing them.

The first verdict, of 2026-12-27, was:

**Rejected** (machine verdict, declared criteria, no human decision on the epic itself).

- **What forces it:** 4.4, 4.5, 4.6, 4.15, 4.16, 4.27 and 4.43 are unfinished in the tree.
- **What it does not say:** that the work is missing. All seven are merged, and the owner tagged v0.1.0.
- **`Done when`:** the owner's golden run and release-check cover the tag line, the trust suites and the trigger chain (on the fake model only, as the owner confirmed on 2026-12-27). The log-out and log-in line rests on the owner check of story 4.14; I found no written record of its result. Shadow-running starts after the tag.
- **Open against the Requirements:** F1 against R8.

Once A5 is done and F1's cause is known not to be a parser fault, the evidence supports **accepted-with-open-items** (F3, F5, F6 and F10).

## Open questions

1. Why does `fuzz-nightly` fail? A parser crash or hang would affect v0.1.0 as tagged.
2. Did the owner check of 4.14 (log out, log in, signed in) pass, and where is that recorded?
3. Does the owner accept epic 4 now, whatever the ticket records say?

## Assumptions

- "Epic 4" is the folder named in the request.
- The seven unfinished tickets were not confirmed by anyone. They force the rejected verdict.
- The CI counts start at 2026-12-01, because the list was limited to 1,000 runs. A narrower count for 2026-12-09 to 2026-12-27 was refused by a hook and not repeated.
- PR kinds were counted by title.
- The action items and the decision record are proposals made without the user.
