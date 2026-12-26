---
title: 'Test clean-up waits for what it started before it deletes the folder'
type: bugfix
ticket: 32
created: '2026-12-26'
status: built
baseline_revision: 'e9573cca6c34278ff2cdc4397b94a6c00c1e7e6a'
route: oneshot
route_source: auto
risk: low
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings:
  - "multiple-goals: two registered faults (DR-467, DR-475) of the same kind, in one ticket by the owner's decision."
  - "WebKit, Firefox and Edge are not installed on the builder's Mac, so those browsers run only in CI."
deferred: []
source_seal: 232bdf2a619948d469a41db43ed0750df1511ef797879b6c874558b62e195a45
---

<intent-contract>

## Intent

**Problem:** Two test helpers delete a scratch folder while a process they started may still be writing in it. `stop()` in `web/e2e/server.ts` turns browser tests whose checks all passed red with `ENOTEMPTY` (DR-467). `tearDown` in `.claude/hooks/test_plan_gate.py` fails now and then with "Directory not empty: 'objects'" (DR-475).

**Approach:** Test code only. `stop()` becomes asynchronous and is awaited: SIGTERM, wait for the exit, then delete. At a limit the server is killed by its process id, and the test fails saying the server did not stop. For the hook test, show the cause first; if it is git's automatic background maintenance, the test's own repo turns that off. No retry, sleep, longer test limit, skip, ignored delete error or folder left behind. If item 2's cause cannot be shown, item 1 ships and DR-475 stays open.

</intent-contract>

## Implementation Notes

Oneshot: about 25 changed lines in one helper; the rest is one new spec. No file under a `src/` folder and no file of the commit gate changes.

### Red run

**Item 1.** New spec `web/e2e/server-stop.spec.ts`, with stand-in servers. The only change to `server.ts` before this run was the word `export` on `start`, so the spec can call it. `cd web && npx playwright test e2e/server-stop.spec.ts --project=chromium`, three times, the same result each time:

```
  ✘  1 [chromium] › e2e/server-stop.spec.ts:87:1 › a server that writes while it stops is waited for before its folder is deleted (428ms)
  ✘  2 [chromium] › e2e/server-stop.spec.ts:96:1 › a server that does not stop is killed at the limit, and the test fails saying so (341ms)
  ✓  3 [chromium] › e2e/server-stop.spec.ts:104:1 › a server that has already exited is not waited for (521ms)
  ✘  4 [chromium] › e2e/server-stop.spec.ts:115:1 › a program that is not the test server is stopped and its folder deleted (37ms)
  ✘  5 [chromium] › e2e/server-stop.spec.ts:124:3 › the served fixture › hands a test its server (326ms)

  1) Error: ENOTEMPTY, Directory not empty: '/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/am-e2e-nL0J7l'
       at server.ts:290
    > 290 |     rmSync(scratch, { recursive: true, force: true });
  2) Error: expect(received).rejects.toThrow()
    Received promise resolved instead of rejected
  3) Expected pattern: /is not the test server agentic-e2e: it did not print its marker line/
    Received message: "ENOTEMPTY, Directory not empty: '/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/am-e2e-Duhhbe'"
  4) Error: ENOTEMPTY, Directory not empty: '/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/am-e2e-JRy0uG'
       at server.ts:290
    Error: the server still runs
```

Test 3 (already exited) passes before the fix too: it guards against a wait that is not needed.

**Item 2.** An agent cannot run an edited hook test (DR-372), so each try is a commit attempt with the new test and no fix.

- Try 1, 2026-12-26: **not red**. The gate passed (5078 of 5078, `test_plan_gate.py` 29 of 29) and the commit landed (ddb5998). The test waited only while git's `maintenance.lock` was there, so a pass does not say whether the commit started background work.
- Try 2, 2026-12-27: **not red**. The same test, waiting on a pipe whose end-of-file means no process that inherited it is left. The gate passed again (5078 of 5078, 29 of 29; commit 0e7651b).

So item 2 has no red run, and its test is taken out (a test that never failed proves nothing). `test_plan_gate.py` is unchanged from main.

### Item 1, after the fix

- `server-stop.spec.ts`: 25 of 25 (5 repeats of 5 tests).
- The four tests that failed in CI, 20 repeats each, on the installed Chrome (`AM_E2E_CHANNEL=chrome`): 80 of 80. The whole suite on Chrome: 107 of 107.
- Playwright's own Chromium, WebKit, Firefox and Edge are not installed at the pinned version and may not be downloaded, so the 20 repeats on four browsers were not run. CI runs each test once on each.
- The limit is 10 s, inside Playwright's 60 s test limit.

### Item 2: cause not shown, DR-475 stays open

- **Read in git's documentation:** `maintenance.auto` (default true) makes some commands start `git maintenance run --auto` after their work, and `maintenance.autoDetach` (default true) lets it go on in the background. That could explain the fault; it is not shown to.
- **Tried:** the test set `maintenance.strategy none`, `maintenance.gc.enabled true` and `gc.auto 1` in its repo, put three loose objects in `objects/17`, and installed a `pre-auto-gc` hook that writes in `objects` for 3 s. Then it committed. The hook touches a marker file, and the test failed if the marker was there when the commit returned or appeared during the wait after it.
- **What each green run rules out:** both, the hook running during the commit. Try 2 alone, the hook running afterwards in any process that still held the pipe; try 1's wait ended with git's lock, so it could have missed that.
- **What that does and does not say:** in try 2 this setup held no background `gc` open. Why is not known: the commit may have started no maintenance, or maintenance may have found no `gc` work. Git's default `geometric` strategy, which the runs that failed used, was not tried, so the suspected cause is neither shown nor ruled out.
- **Next step for whoever takes DR-475:** trace one commit in a scratch repo with `GIT_TRACE2`. The commit hook refuses that to an agent, so it is the owner's to run.
- `maintenance.auto false` was not added: without a cause it would be a guess.

The other hook tests that make a repo the same way (`test_check_before_commit.py`, `test_check_cargo_target.py`, `test_ref_gate.py`) were read, and commit with the same defaults. They are left for the owner (manager, 2026-12-26).

### Merge of main (2026-12-27, after PR #294)

One file conflicted, `web/e2e/server.ts`, at the signature of `start(...)`. Both sides are kept: #294's `mac` parameter and this story's `stop(limitMs)`. `mac` got a default (both settings unsaid), so `server-stop.spec.ts` calls `start` as before. The `served` fixture merged by itself: it passes `mac` and awaits `stop()`.

## Plan Change Log

## Review Triage Log

### 2026-12-26 — Review pass 1 (quick; before item 2's red run and fix)
- verdicts: 9 findings — high 0, medium 4, low 4, false 1, maybe-false 0
- findings:
  - `[medium]` `[open]` 20 repeats on four browsers not done — true: three engines are not installed here and may not be downloaded. Reported to the owner.
  - `[medium]` `[open]` The three sibling hook tests are not fixed — true: the ticket asks for it, the builder's brief keeps those files for the owner. Reported as an owner decision.
  - `[medium]` `[open]` The hook test shows a possible cause, not that it was DR-475's — true: it turns on git's `gc` task by config, and the runs that flaked used git's defaults. Even after a red run, that link stays inferred.
  - `[medium]` `[patch]` The red result relied on `maintenance.lock` outliving git's detach — the wait now also starts when the hook had already run before the commit returned.
  - `[low]` `[patch]` The test dropped its evidence that maintenance ran — kept in `started`.
  - `[low]` `[patch]` The wait loop had no limit — it fails after 10 s.
  - `[low]` `[open]` The fix must go right after `git init`, before the base commit — to follow when the fix is written.
  - `[low]` `[reject]` A wrong program that also ignores SIGTERM gives only the did-not-stop error — true, but that error names the program and its output; needs two faults at once and more code to join the messages.
  - `[false]` `[reject]` The register is not updated — the builder may not edit it; the manager and Sofia do.

Settled since (manager, 2026-12-26): CI is the proof for the four browsers, and the sibling hook tests are the owner's. The findings about item 2's test fell away with the test.

### 2026-12-27 — Review pass 2 (quick, the last)
- verdicts: 2 findings — high 0, medium 0, low 2, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` A comment in `server-stop.spec.ts` gave the wrong reason the already-exited test would fail — corrected.
  - `[low]` `[patch]` The plan claimed more for item 2's first try than it showed — now says what each try rules out.

## Auto Run Result

- **Change:** `stop()` waits for the server to exit before it deletes the scratch folder, kills it at 10 s, and then fails the test saying it did not stop (DR-467). DR-475 stays open: its cause was not shown.
- **Files:** `web/e2e/server.ts`, `web/e2e/server-stop.spec.ts` (new) and this plan.
- **Review:** 11 findings in two passes. In the code that ships, 1 low was patched; 1 low and 1 false were rejected (reasons above). The rest concerned item 2's test, now removed, this plan, or points settled by the manager. No follow-up review recommended.
- **Verified:** see "Item 1, after the fix"; the commit gate runs `just check`.
- **Residual risk:** the fix has not run on WebKit, Firefox or Edge before this PR's CI.

## Verification

**Commands:**
- `cd web && npx playwright test e2e/server-stop.spec.ts` -- expected: 5 passed on each browser
- `cd web && npx playwright test --repeat-each=20 e2e/migrate-accounts.spec.ts:134 e2e/model-picker.spec.ts:209 e2e/accounts.spec.ts:221 e2e/replace-key.spec.ts:199` -- expected: all pass
- `cd web && npm run typecheck` -- expected: no output
- `just check`, in the commit -- expected: green, `hook-tests` included

## Finishes

- finished 2026-12-26T18:40:07Z, source 232bdf2a6199
