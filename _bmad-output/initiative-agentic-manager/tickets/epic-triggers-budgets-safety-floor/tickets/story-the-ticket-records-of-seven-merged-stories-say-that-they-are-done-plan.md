---
title: 'The ticket records of seven merged stories say that they are done'
type: feature
ticket: '59'
created: '2026-12-29'
status: built
baseline_revision: '542d142'
route: full
route_source: auto
risk: low
review: 'none'
review_source: 'pinned'
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: []
deferred: []
source_seal: 407972c4bfef093dbac1298d38101f1889f9e42cf10ebba77f9f3e8cc968203d
---

<intent-contract>

## Intent

**Problem:** Seven merged stories of epic 4 (4.4, 4.5, 4.6, 4.15, 4.16, 4.27, 4.43) have plans whose records do not say so, which alone keeps the epic from being accepted (retrospective action A5).

**Approach:** Documents only. `python3 -I .claude/hooks/plan_gate.py finish <plan>` once for each of the five plans of 4.4, 4.5, 4.6, 4.15 and 4.16; `type: story` becomes `type: feature` in the plans of 4.27 and 4.43 with the Edit tool. Nothing else in those files changes.

## Boundaries & Constraints

**Always:** Only this epic's `tickets/` folder changes. The status is never edited by hand. A plan that is really unfinished is not finished; it is reported.

**Never:** change source, tests, hooks, Cargo files, the register, or any planning spine. Accepting the epic is Sofia's.

</intent-contract>

## Tasks

- T1 Read each of the five plans before finishing: each has a Red run section and a merged PR (4.4 #152, 4.5 #158, 4.6 #166, 4.15 #159, 4.16 #174).
- T2 Run `plan_gate.py finish` on each of the five; all five printed "finished; stage the plan before committing" and none refused.
- T3 Edit the `type:` line of the 4.27 (#225) and 4.43 (#236) plans.
- T4 Finish this plan last.

### Red run

This is a records-only story: there is no source or test to fail first. The failing state is the board itself, read with `python3 -I _bmad/method/scripts/tickets.py --project-root . status _bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor` before the change (baseline 542d142):

```text
4.4  Stop everything holds across restarts            status: in-review   state: review
4.5  Catch-up after sleep                             status: in-review   state: review
4.6  Confined paths and the capped extract child      status: in-progress state: in-progress
4.15 Workflow triggers workflow, with loop protection status: in-progress state: in-progress
4.16 Parser child runs inside the macOS App Sandbox   status: in-progress state: in-progress
4.27 Redaction, network words ... (plan, type: story) planned (entry 27 has no status; its plan is listed apart as id null)
4.43 A user-added Ollama Account ... (plan, type: story) planned (same)
counts: total 61, review 53, in-progress 3, planned 3, done 2
```

## Notes

`finish` writes today's date and the seal of today's source (`source_seal`), not the source each story merged with; the pull request says so.

## Finishes
- finished 2026-12-29T09:34:10Z, source 407972c4bfef
