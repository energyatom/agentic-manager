---
title: "The seat sheet's browser tests stop failing by chance"
type: bugfix
ticket: 29
created: '2026-12-26'
status: built
baseline_revision: 'aa6b8b67cfcc50497b281e535ae0a360bc717691'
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
warnings: []
deferred:
  - summary: >-
      "Use the file's text" pressed while a save of that field is in flight leaves the sheet showing the file's old text as saved, while the file holds the typed text.
    evidence: |-
      `useFileText` sets `saved` and the draft without looking at `pending`. Found by reading (5.29 review pass 2), not tested. It dates from story 5.3; 5.29 widens the window by the length of the press.
    location: >-
      web/src/sheet/SeatSheet.tsx, useFileText
    severity: low
source_seal: ed4df886ba97c130f760e983cd0d536c62153388833799115a3ee9645fbf1669
---

<intent-contract>

## Intent

**Problem:** Two tests in `web/e2e/seat-sheet.spec.ts` each failed once in CI and passed on a rerun (DR-470): `:53` read History without the undo (Edge), and `:92` never saw the Goal field after a click on More (Firefox).

**Approach:** Make each fail on demand by holding back the step it races with, then fix the cause where it is. The undo test waits for the app's own "Undid Instructions." before it reads History. A click on More that is lost because the sheet grows under the pointer is an app fault, so the sheet holds what it would add until the button is released. No retry, longer limit, fixed sleep, skip or dropped check.

</intent-contract>

## Implementation Notes

Oneshot: under 60 lines of source. Risk low: when a read is drawn; no write path, grant or key use changes.

### Causes

1. **Undo and redo (`:53`): the test.** The config writer records an intent, replaces the file, and then commits the History entry (`write_step_bound`, `crates/am-config/src/writer.rs`). That order is by design: an interrupted write is settled from its intent. The test polled the file and read History at once, so it could read between the last two steps. The undo's answer, and so the words "Undid Instructions.", come only after the commit.
2. **A goal in More (`:92`): the app.** The Brain section (story 5.4) draws nothing until `GET /api/v1/seats/{id}/models` answers, and then appears above More. When that happens between press and release, More moves down, the release lands on something else, and the browser makes no click. The press is lost without a word, for a person too. In CI only the unlucky timing was needed. The CI run left no trace that shows the moment itself; what is proven is that this race gives the same error, every time.
3. **The same fault, found beside it: the app.** Pressing any button below "Also receives" while a goal or backstory is being edited saves it on blur, and the answer adds "Also receives" above the button. The press is lost the same way.
4. **The History page test (`:168`): the test**, with cause 1's pattern. It polled the file after the second edit and opened Settings › History, which reads its list once. Esc closes the sheet only after its saves are answered, so the test now waits for the sheet to go.

The other tests of the file read only the file after a poll, or wait for the toast first.

### Red run

Before any change under `src/`. A temporary spec, `web/e2e/held-back.spec.ts` (deleted before the commit), held a copy of each failing test's steps with the raced step held back:

- the History commit: a trigger on `config_history` in the test's own scratch database that counts to eight million before the insert, so the file is written about a second before the entry;
- the model list: its request waits until More is pressed, and More is released half a second later.

The two "one press of More" tests are new in `seat-sheet.spec.ts` and stay. `AM_E2E_CHANNEL=chrome npx playwright test held-back seat-sheet -g "held back|model list arrives|one press" --repeat-each=5`, on the installed Chrome (Edge and Firefox are not on this Mac): 25 of 25 failed, the first two with CI's own errors.

```
  1) [local-chrome] › e2e/held-back.spec.ts:51:3 › undo: the History entry is held back after the file write (waits for the notice: false)
    Error: expect(received).toEqual(expected) // deep equality
    - Expected  - 1
    + Received  + 0
      Array [
    -   "undo",
        "edit",
      ]
    > 61 |     expect((await history(request, served.origin, served.cliToken())).map((e) => e.kind)).toEqual(["undo", "edit"]);

  3) [local-chrome] › e2e/held-back.spec.ts:83:1 › More: the model list arrives while More is pressed
    Test timeout of 60000ms exceeded.
    Error: locator.fill: Test timeout of 60000ms exceeded.
    Call log:
      - waiting for getByRole('dialog', { name: 'Scout seat sheet' }).getByRole('textbox', { name: 'Goal' })

  2) [local-chrome] › e2e/held-back.spec.ts:65:1 › History page: the second edit's entry is held back after its file write
    Error: expect(locator).toHaveCount(expected) failed
    Expected: 2
    Received: 1

  ✘   4 [local-chrome] › e2e/seat-sheet.spec.ts:117:1 › one press of More opens it though the seat's models arrive while it is pressed (6.2s)
  ✘   5 [local-chrome] › e2e/seat-sheet.spec.ts:141:1 › one press of More closes it though it saves a goal that adds Also receives (6.2s)

  25 failed
```

### Decisions

- **The sheet waits for the release; the button does not act on the press.** Acting on `mousedown` would open More at once, but a press could no longer be cancelled by moving away (WCAG 2.5.2). Waiting for the model list before the sheet shows would let a slow local model server hold up every sheet.
- `web/src/sheet/press.ts` knows whether a pointer is down in the page. The sheet's own API (`heldApi`) gives no answer while one is: the answers come in the order they arrived, one a task, starting one task after the release, so after the click. That covers every line an answer adds or removes in the sheet (review round 1; the first version held only the two sections of causes 2 and 3), and the Brain section holds its two results that do not come straight from that API, a pick and Review (round 2). A save already queued behind a held answer waits with it; no other request does. A menu, a drag, a key or leaving the window ends a press too, so nothing waits for ever.

### Red run of review round 1

`npx vitest run src/sheet/press.test.tsx`, two tests added against the first version of the fix:

```
   × the notice that the file differs stays until the release of the press that saves over it 10ms
AssertionError: expected null to be truthy
   × a goal undone while a button is pressed is not listed after the release 11ms
AssertionError: expected <ul class="sheet-received" …(1)>…(1)</ul> to be null
      Tests  2 failed | 5 passed (7)
```

### After the fix

On Chrome, with the first version of the fix: the red run's command with `AM_FIXED=1`, 25 of 25 passed. The temporary spec was then deleted, so its copies did not run again on the final version; the two "one press of More" tests, which hold back the same steps, did. With round 1's version: the two flaky and the two new tests with `--repeat-each=40`, 160 of 160. With the final version: every browser spec, 89 of 89. Unit tests, 346 of 346 (`web/src/sheet/press.test.tsx` is new).

In CI, on the final version (PR 300, run 51917175995, web job 160515687818): the two flaky and the two new tests 40 times on each of Chromium, WebKit, Firefox and Edge, 640 of 640; then every browser spec, 356 of 356. The temporary CI step that repeated them is removed in the next commit.

## Plan Change Log

## Review Triage Log

### 2026-12-26 — Review pass 1 (quick)
- verdicts: 4 findings — high 0, medium 1, low 3, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` Other answers still move the sheet's buttons under a press (the differs notice, a seat read again, a model test's lines, a refused pick) — real, shown by a failing unit test for the notice; the sheet's API now holds every answer, and the two single holds are gone.
  - `[low]` `[patch]` A held "Also receives" update can bring back a goal undone meanwhile — real, shown by a failing unit test; the held answers are now taken in one by one in the order they came.
  - `[low]` `[patch]` The closed DR-470 row names no PR — the PR's number is added once it exists.
  - `[low]` `[patch]` `settle()` in the unit test waited 5 ms — it now only lets due tasks run.

### 2026-12-26 — Review pass 2 (verify-only)
- verdicts: 6 findings — high 0, medium 0, low 6, false 0, maybe-false 0 (the reviewer's second finding had two parts, one row each)
- findings:
  - `[low]` `[patch]` Review's refusal and a pick whose token never comes still draw a line mid-press — both now wait for the release.
  - `[low]` `[defer]` "Use the file's text" pressed while a save of that field is in flight leaves the sheet showing the file's old text as saved — it could happen before, with a click made before the answer; holding the answer widens the window by the length of the press.
  - `[low]` `[reject]` A pick clicked while a seat's re-read is held may be refused as changed on disk — nothing is written over, the words say so, and choosing again works.
  - `[low]` `[patch]` An answer that cannot be read was not held — it is now, with a unit test that failed first.
  - `[low]` `[patch]` The plan said requests are never held — reworded: a queued save waits.
  - `[low]` `[patch]` A native select's list may keep the release — not seen, and not testable here; a key now ends a press, with a unit test that failed first.

## Auto Run Result

- **Change:** the undo test waits for "Undid Instructions." and the History page test for the sheet to close; the seat sheet takes in no answer while a button is pressed.
- **Files:** `web/e2e/seat-sheet.spec.ts` (two waits, two new tests), `web/src/sheet/press.ts` and `press.test.tsx` (new), `SeatSheet.tsx`, `ModelSection.tsx`, `docs/deferred-register.md` (DR-470 closed).
- **Review:** two passes, 10 findings, 8 patched (medium 1, low 7), 1 deferred, 1 rejected; reasons above. No follow-up pass: round 2's patches are small and tested, and two rounds are the limit.
- **Residual risk:** Firefox, Edge and WebKit run only in CI. The CI run that failed on Firefox holds no trace of the lost click itself.

## Verification

**Commands:**
- `npm run typecheck`, `npm test` in `web/` -- expected: all pass
- the red run's command with `AM_FIXED=1` (the copies then wait as the fixed tests do) -- expected: all pass
- `AM_E2E_CHANNEL=chrome npx playwright test seat-sheet.spec.ts model-picker.spec.ts` -- expected: all pass; the two flaky tests also with `--repeat-each=40`
- in CI, a temporary step on this branch: the two flaky tests with `--repeat-each=40` on all four browsers -- expected: 320 pass; the step is removed before merge

## Finishes

- finished 2026-12-26T07:25:57Z, source ed4df886ba97
