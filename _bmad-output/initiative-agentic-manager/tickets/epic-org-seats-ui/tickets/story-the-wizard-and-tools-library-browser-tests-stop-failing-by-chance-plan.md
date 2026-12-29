---
title: "The wizard's and the Tools library's browser tests stop failing by chance"
type: bugfix
ticket: unnumbered
created: '2026-12-30'
status: built
baseline_revision: '7d803f93b99a8cc60614fed8a0aea4ece15459b2'
route: oneshot
risk: low
context:
  - '{project-root}/AGENTS.md'
warnings:
  - "No story number yet: the owner asked for this fix before new stories (2026-12-30); Sofia numbers it."
source_seal: 1f7e1467fcb28d7a36390983ec0b79a556c9f09e6150b1f8f63196aa3978baa7
---

<intent-contract>

## Intent

**Problem:** Two browser tests failed by chance on 2026-12-29: `wizard.spec.ts:344` (Detect again; Firefox, PR 360, run 52616965039) and `seat-access.spec.ts:239` (a tool is dragged; WebKit, main, run 52616292507).

**Approach:** Make each race happen on demand, then have the test wait for the state it needs. Test files under `web/e2e/` only. No retry, longer limit, fixed sleep, skip or dropped check.

</intent-contract>

## Implementation Notes

### What main's red runs were

Of the five red runs named, only 52616292507 failed in a browser test. In 52592126157, 52584901190, 52579531642 and 52569004068 the Web UI job passed (708 of 708); they are red because no macOS runner took the `just check` job ("The job was not acquired by Runner of type hosted even after multiple attempts"). The Web UI job runs on every push to main and is not skipped.

### Causes

1. **Detect again (`wizard.spec.ts:344`): the test. Proven.** The page asks for the models when step 2 opens and every 4 s after. The test had the model loaded as soon as step 2 showed; Continue is also disabled before the first answer, so that check did not wait for it. When the first look read the new answer, the page had a model at once and never drew Detect again, and the click waited out the 60 s. A look between the new answer and the press does the same.
2. **Check again (`wizard.spec.ts:367`): the same second race**, found by reading: the button goes when a look by the page itself finds the model before the press. It has not been seen to fail.
3. **The drag (`seat-access.spec.ts:239`): a race in the test, proven; that it is what WebKit met in CI is likely, not proven.** The Brain section comes with an answer of its own (`GET /api/v1/seats/{id}/models`) and is drawn above Tools & connectors. `openSheet` waited only for the tools. If Brain comes between Playwright's aim at the row and its press, the row moves down and the press lands beside it. Chrome's scroll anchoring keeps the row in place; with that off, the row moves by 160 px. In CI no drag event came at all; in the forced run here another row was dragged. So the test fails for the same reason, but not with the same words. WebKit is not on this Mac. The test now also says where the press landed, so another such failure names its cause.

The app is not at fault in the sense of story 5.29: it already holds what it would add while a button is down (`web/src/sheet/press.ts`). Here the row moves before the press.

### Red run

Before the tests were changed. A temporary spec, `web/e2e/held-back.spec.ts` (deleted before the commit), held a copy of each test's steps with the raced step held back: the first look at the models for 1 s; the press for 6 s; the model list until the pointer is on the row (with `overflow-anchor: none` in the second drag run). `AM_E2E_CHANNEL=chrome npx playwright test held-back --repeat-each=2`:

```
  1) [local-chrome] › e2e/held-back.spec.ts:24:5 › wizard › Detect again: the first look is held back
    Test timeout of 60000ms exceeded.
    Error: locator.click: Test timeout of 60000ms exceeded.
    Call log:
      - waiting for getByRole('button', { name: 'Detect again' })

  2) [local-chrome] › e2e/held-back.spec.ts:24:5 › wizard › Detect again: the press is held back
    Error: locator.click: Test timeout of 60000ms exceeded.
    Call log:
      - waiting for getByRole('button', { name: 'Detect again' })

  6 failed
```

The two wizard errors are CI's own. The drag, `AM_ANCHOR=none ... held-back -g drag --repeat-each=3`:

```
row y 346 -> 506; pointerdown DIV.model-option, dragstart DIV.model-option, ... dragenter HEADER.toolbar, dragover HEADER.toolbar, dragend DIV.model-option
  1) [local-chrome] › e2e/held-back.spec.ts:65:3 › drag › the model list arrives between the aim and the press
    Error: expect(received).toMatch(expected)
    Expected pattern: /^dragstart\b.*\bdragover \S+ taken\b.*\bdrop \S+ taken/

  3 failed
```

### After the fix

- The same spec with the fixed tests' waits: 15 of 15 (each of the three 5 times); the drag with anchoring off, 5 of 5.
- `seat-access.spec.ts` and `wizard.spec.ts` in full on Chrome: 32 of 32.
- The three changed tests repeated on Chrome with `--repeat-each=20`: 60 of 60.
- Firefox, WebKit and Edge run only in CI.

### Decisions

- `pressOnceLoaded` waits until one of the page's own looks is held, and only then has the model loaded. The page's looks follow one another, so none can then be under way. It costs up to 4 s a test and needs no change to the app.
- `openSheet` waits for Brain, for every test of the file, since each presses something below it.

## Verification

**Commands:**
- `npm run typecheck` in `web/` -- expected: passes
- `AM_E2E_CHANNEL=chrome npx playwright test wizard seat-access` -- expected: all pass
- in CI: the Web UI job on all four browsers -- expected: green on the first attempt

## Finishes

- finished 2026-12-29T22:46:43Z, source 1f7e1467fcb2
