---
title: "The seat sheet's axe test no longer crashes Firefox"
type: bugfix
ticket: 23
created: '2026-12-25'
status: built
baseline_revision: '501cf8846a36ccb3ae0aa3a72737d138d826768b'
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
  - "Firefox is not installed on the builder's Mac: the crash was not reproduced locally, and the fix is proven only by CI."
  - "The fault inside Firefox is not identified; see Cause."
deferred: []
source_seal: eb044a0eeb68d5a04d51461644459a0f19cda58d6e8b1d381c2bacc82c390320
---

<intent-contract>

## Intent

**Problem:** `web/e2e/seat-sheet.spec.ts:201` ran axe twice on the open seat sheet, closed the sheet, went to History in the same browser page and ran axe there. On some CI runs Playwright's Firefox crashed at that last part (`frame.evaluate: Page crashed`), which turned the web job red (register DR-432).

**Approach:** Split the test as `hold.spec.ts` was split for DR-412: the keyboard path carries no axe call, and the sheet's and History's axe checks each run in a page of their own. Every check stays, on every browser, with the same axe tags and scopes: no retry, skip, `fixme` or dropped rule. Only this spec changes.

</intent-contract>

## Implementation Notes

Oneshot: one spec file, about 100 lines. No file under a `src/` folder changes.

### Red run

**Not observed locally.** Only Chrome is installed on this Mac, and the old test passes there (`AM_E2E_CHANNEL=chrome npx playwright test e2e/seat-sheet.spec.ts -g "axe clean" --repeat-each=5`: 5 passed). As the ticket's `verify` allows, the red run is a CI log that DR-432 lists: run 51640962291 (main, fba9cec, 2026-12-24), command `npx playwright test`:

```
  ✘   92 [firefox] › e2e/seat-sheet.spec.ts:201:1 › the sheet and History are axe clean in light and dark and reachable by keyboard alone (2.8s)

    Error: frame.evaluate: Page crashed

      216 |     await page.emulateMedia({ colorScheme: scheme });
      217 |     // The History page's own region (the shell around it is checked by the other runs).
    > 218 |     const results = await new AxeBuilder({ page })
          |                     ^
        at AxeBuilder.runPartialRecursive (.../web/node_modules/@axe-core/playwright/dist/index.mjs:303:34)
        at AxeBuilder.analyze (.../web/node_modules/@axe-core/playwright/dist/index.mjs:228:28)
        at .../web/e2e/seat-sheet.spec.ts:218:21

  1 failed
  139 passed (4.2m)
```

### Cause: what the logs show

Read: the failing logs of runs 51432647069, 51545690483, 51633784925, 51634252555, 51638297136 and 51640962291, and the logs of passing runs.

- **Where.** All six have the same stack. Line 303 of `@axe-core/playwright` 4.14.1 is `frame.evaluate(axeRunPartial, …)`: Firefox's page dies while axe checks the History page, not while axe is injected, while it reads frame contexts (line 299) or in the blank page where it finishes. It is always the History half, never the two sheet checks before it. The logs do not say whether it was the light or the dark pass, because both share a line.
- **Not a failed check.** No axe violation was reported, and the test did not time out (2.7 to 4.1 s against a 60 s limit).
- **Not every run.** The same test passed on Firefox in other runs, for example 51628976437, 51635819901, 51648580821 and 51590278738.

Ruled out as needed for this crash:

- **The page listeners DR-412 suspected** (`websocket`, `request`, `console`). This test registered none.
- **Repeated axe runs in one page, by themselves.** `org.spec.ts`'s axe test makes four in one page and passed on Firefox in all six failing runs.

Not ruled out: the shell around History. Runs 51432647069 and 51545690483 crashed with axe on the whole page and the other four with `.include(".history-page")`, so a narrower scope did not stop the crash. But axe still builds its tree from the whole document (`axe-core/axe.js`, `getRootNode2`).

**Still not known:** the fault inside Firefox, and what exactly in the page's use after an axe run sets it off. The logs hold no Firefox crash report. The likeliest place is Playwright's Firefox 159.0 (v1572), because a page should not be able to crash the browser and the three other engines pass; that is an inference, not a finding. DR-412 has the same stack but crashed on every run at the page's first axe call, so it may not be the same cause.

**A second test, same crash (added 2026-12-25).** In run 51655481647 (PR 272, story 5.5a) Firefox crashed in this test again, with the same stack, and also in the new `accounts.spec.ts:375`. That one died outside axe: after axe had passed on the page in light and dark, the test opened a dialog and pressed Continue, and `expect(keyField).toBeVisible()` failed with `Page crashed`. So the crash does not need axe to be running, or the History page.

**The pattern:** in both tests axe had already run in the page, and the test then went on using that page (closing the sheet and changing route here, opening a dialog there). It is not certain to crash: `org.spec.ts` toggles teams between axe runs and `hold.spec.ts:253` follows a link after one, and both have passed. DR-412, which crashed at the first axe call, does not fit it.

**The rule taken from it:** a test runs axe once, as its last step, and does nothing more in that page. Each state to check (page, open dialog, scheme) gets its own test.

What the fix rests on is therefore a pattern, not a known cause. The split axe tests in `hold.spec.ts`, which run axe in light and then dark as their last step, have passed on Firefox in every log read here. History was never checked by axe as a page's first axe run on Firefox before this story, so CI on this PR is the first evidence. If a new History test crashes, the suspects are History's own content and the test's one `waitForResponse`, and the story goes back to the owner.

### What changed

- `the sheet and History are reachable by keyboard alone`: no axe call. The old test used the mouse to open the team, to leave the field and to open Settings; this one uses keys only, from the pairing code to the History list.
- `axe: the open sheet, with its Undo toast, is clean in light` and `… in dark`, `axe: History is clean in light` and `… in dark`: one axe call for each browser page, so no earlier axe run exists in any of them, and a failure now names its scheme.
- The History tests sign in and open History. The edit that History lists is made over the API in the page's own session, so no sheet or toast comes first. The CSRF value is read from the sign-in's answer with one `waitForResponse`, finished before axe runs.

### Checks that the tests can fail

For a moment, `axeClean` in the spec itself appended a nameless `<button>` to the sheet or to `.history-page` before running axe (an Edit, then the reverse Edit; no app file was touched). `AM_E2E_CHANNEL=chrome npx playwright test e2e/seat-sheet.spec.ts -g "axe:"` then gave 3 failed of 3, before the sheet test was split by scheme:

```
  1) axe: the open sheet, with its Undo toast, is clean in light and dark
    +   "button-name: .seat-sheet > button",
  2) axe: History is clean in light
    +   "button-name: section > button",
  3) axe: History is clean in dark
    +   "button-name: section > button",
  3 failed
```

### Owed after this story

- `accounts.spec.ts:375` (story 5.5a, not on main yet) runs axe six times in one test, on three states with dialogs opened and closed between them; 5.5a applies the rule above to it.
- Five first-attempt green CI runs in a row: the manager confirms them after merge (the ticket's bar; the dispatch puts it after merge).
- DR-432 and DR-412 in the register are Sofia's to edit. DR-432 cannot say the cause was found: it is still unknown, with the list above of what was ruled out. DR-412's guess about page listeners does not explain this crash.

## Plan Change Log

## Review Triage Log

Pass 1 (quick, 2026-12-25): medium 2, low 5, false 1.

| # | Finding | Verdict | Route | Evidence and action |
|---|---------|---------|-------|---------------------|
| 1 | The plan called this crash the shape of DR-412; DR-412 crashed at the first axe call | medium | patch | Register row 435 says so. Cause rewritten. |
| 2 | "The shell is ruled out" is not supported: `.include()` does not stop axe reading the whole document | medium | patch | Confirmed in `axe-core/axe.js`. Moved to not ruled out. |
| 3 | The register update is owed and not named | low | patch | Added to Owed after this story. |
| 4 | Five green runs are not met and are put after merge | low | patch | The manager's dispatch says so; stated here and in the PR body. |
| 5 | The sheet's axe test still made two axe calls in one page | low | patch | Split by scheme. |
| 6 | The History tests' `waitForResponse` was not mentioned | low | patch | Named in the spec's comment and here. Kept: the page holds the CSRF value in memory only. |
| 7 | The sheet is not modal | low | patch | `SeatSheet.tsx` sets `aria-modal="false"`. Word removed. |
| 8 | The deliberate violation needed edits under `web/src/` | false | reject | It was an edit to the spec. The command and output are now shown. |

Pass 2 (quick, 2026-12-25): the seven patches confirmed; low 2.

| # | Finding | Verdict | Route | Evidence and action |
|---|---------|---------|-------|---------------------|
| 9 | After Escape, reaching Settings by Tab needs focus to wrap past the end of the page, unproven on Firefox and WebKit | low | patch | The sidebar comes before the seat card. The step now goes back with Shift+Tab, which needs no wrap. |
| 10 | The sheet's dark axe test was not itself seen red | low | reject | True, and stated above. It uses the same `axeClean` helper that failed for History in dark. |

## Auto Run Result

- **Change:** the old test is now five: one keyboard path with no axe call, and four axe tests (sheet and History, light and dark) with one axe call each.
- **Files:** `web/e2e/seat-sheet.spec.ts` (the split) and this plan.
- **Review:** two rounds. Patched: 2 medium (both wrong claims in this plan) and 6 low. Rejected: 2, with reasons above. Deferred: none.
- **Follow-up review:** not recommended; the second round found nothing above low.
- **Verified:** the spec passes 12 of 12 on Chrome, and `tsc --noEmit` is clean. Firefox, WebKit and Edge run only in CI.
- **Residual risk:** the cause inside Firefox is unknown, so only CI can show that the crash is gone.

## Verification

**Commands:**
- `cd web && AM_E2E_CHANNEL=chrome npx playwright test e2e/seat-sheet.spec.ts` -- expected: 12 passed
- `cd web && npx tsc --noEmit` -- expected: no output

**Manual checks:**
- CI's web job on the PR: every test passes on all four browsers on its first attempt.

## Finishes

- finished 2026-12-24T19:58:31Z, source eb044a0eeb68
