# Epic 4 retrospective: one page

2026-12-27. All 58 tickets are merged and v0.1.0 is tagged.

**Look at this first:** nightly parser fuzzing has failed on all 14 runs since 13 December, and nobody recorded it. I have not read the cause: it could be the job's setup or a real parser fault.

**Verdict by the skill's rule: rejected**, because seven merged tickets still show as unfinished. With those corrected and no parser fault behind the fuzz failures, it would be accepted with open items. Your decision overrides it.

## What worked

- **Second reviews.** In 8 of the 15 stories where I could compare rounds, round 2 still found a medium or high fault. One would have let a forged human approval through.
- **Real-model runs.** They led to eight stories that tests on a fake model had not.
- **Tests first,** enforced by the plan gate since 14 December.

## What slowed us

- **macOS CI.** The job takes 38 to 45 minutes, and GitHub cancels it after 15 minutes when no runner is free. Since 1 December, 79 runs were started again, for all causes and epics.
- **Flakes.** A browser clean-up fault turned four CI runs red in one day (fixed, #306).
- **Commit gates.** About 20 to 40 minutes each (estimate; not logged). Two green ones were refused by the gate's own clean-up and run again (fixed, #312).
- **Hook refusals.** Mostly read-only commands. 14 pull requests went without `/verify` because the hook refused it.
- **Your time.** Eight question files in nine days.

## Three changes from epic 5 on

1. **Every scheduled job has an owner.** Add to `docs/owner-standing-rules.md`: "The manager reads each scheduled job every morning; a red one gets a register row that day, and no tag is made while the last fuzz run is red." The manager reads the fuzz log now, before 5.30.
2. **Relax the commit hook as you approved on 17 December** (DR-381, Q6: items 1 to 5 of the ref-gate plan). You asked for a week with no false refusal; the gate had two, now fixed. Decide: now, or a week after #312. Then commit it with hooks off. A builder then checks that `/verify` runs.
3. **Schedule the macOS speed-up.** Give DR-481 a ticket right after 5.33: measure each step, fix the largest cost, drop no test. Proposed target: under 30 minutes.

Details and sources: [the full retrospective](../_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/epic-triggers-budgets-safety-floor-retrospective.md).
