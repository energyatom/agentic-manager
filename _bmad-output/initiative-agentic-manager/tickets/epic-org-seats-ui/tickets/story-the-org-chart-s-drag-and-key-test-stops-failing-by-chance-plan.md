---
title: "The org chart's drag and ⌥↓ test stops failing by chance"
type: bugfix
ticket: 49
created: '2026-12-30'
status: built
baseline_revision: '90d8cf6f005674fba4b9164dc77c5c71154be291'
route: oneshot
risk: medium
context:
  - '{project-root}/AGENTS.md'
source_seal: a9dafd171d8fc4b65d2c20910c1ae786a74d59e737cc7696e5f0ba27e3d0178d
---

## Intent

**Problem:** `web/e2e/org-edit.spec.ts` ("a drag and ⌥↓ write the same change, and ⌘Z undoes each") fails by chance on WebKit, Edge and Chromium at the ⌥↓ after ⌘Z, or at the ⌥↑ after it (DR-571).

**Approach:** Hold the chart's next read back so the race happens each time, then fix it where it is. No quarantine, skip, retry, longer limit or fixed wait. The confirmation of a move is not touched.

## Cause to prove

1. `EditsStore.undo` sets the notice "Undid …" and the new `revision` in one step; `App` asks for the org only after that. Until the answer is drawn, the chart is the old one. `onKey` in `useOrgEditor` judges ⌥↓ by the chart as drawn: Scout still stands alone under Reader, `moveDown` finds no seat beside it, and nothing is sent.
2. The same for ⌥↑ right after ⌥↓: the seat file is written before the page has its answer. By the old chart Scout is still under Lead, which has nobody above it, so `moveUp` finds nothing and nothing is sent.

If so the fault is in the app: a person who presses quickly loses the key too.

## Design

- `EditsStore` knows whether the chart shows the last change: how many commands (undo, redo, a change of the chart) are out, and which state of the config the drawn chart was asked for in. `App` tells it once an answer is drawn, or that the last read failed.
- ⌥↑ and ⌥↓ go through `whenChartIsCurrent`: at once when the chart is current, else in order once it is. They are then judged by the new chart.
- A key that waited is dropped, and the line under the chart says so, when what it waited for was refused or not confirmed, when a confirmation is asked, when the chart could not be read again, or when the page was left. After a failed read the next key asks for the chart again.

### Red run

2026-12-30, before any change under `web/src`. The new browser test holds `GET /api/v1/org` back until the key was pressed. `AM_E2E_CHANNEL=chrome npm run e2e -- org-edit.spec.ts -g "⌥↓" --repeat-each=5`: the forced test failed 5 of 5 with the failure of the CI runs (the seat file does not change within 5 s of ⌥↓); the unchanged test passed 5 of 5 here.

```
  ✓   1 [local-chrome] › e2e/org-edit.spec.ts:122:1 › a drag and ⌥↓ write the same change, and ⌘Z undoes each (3.2s)
  ✘   2 [local-chrome] › e2e/org-edit.spec.ts:144:1 › ⌥↓ and ⌥↑ pressed before the chart shows the last change act on the chart that shows it (6.2s)
    Error: expect(received).toBe(expected) // Object.is equality
    - reports_to: reader
    + reports_to: lead
    - Timeout 5000ms exceeded while waiting on the predicate
      164 |   await page.keyboard.press("Alt+ArrowDown");
      165 |   letGo();
    > 166 |   await expect.poll(() => text(served, "seats/scout.md")).toBe(dragged);
  5 failed
  5 passed (43.4s)
```

Then the unit tests (`web/src/app/AppOrgKeys.test.tsx`), still before any change of the code. `npm test -- src/app/AppOrgKeys.test.tsx`:

```
 FAIL  src/app/AppOrgKeys.test.tsx > ⌥↓ after 'Undid …' waits for the chart, then moves the seat by it
AssertionError: expected [] to deeply equal [ 'scout under reader' ]
 FAIL  src/app/AppOrgKeys.test.tsx > ⌥↑ while ⌥↓ is on its way moves the seat back once the chart shows the first move
AssertionError: expected [ 'scout under reader' ] to deeply equal [ 'scout under reader', …(1) ]
 FAIL  src/app/AppOrgKeys.test.tsx > a chart asked for before the undo ended does not count as the new one
AssertionError: expected 'Scout has no seat beside it to move u…' not to contain 'no seat beside it'
      Tests  8 failed | 1 passed (9)
```

The one that passed guards what must stay: a key on a chart that shows everything acts at once.

The test in `web/src/sheet/edits.test.ts` ("a key that waits for the chart is lost, and told so, as soon as a confirmation is asked") was written together with the code, so it has no red run (review, L5).

### Red run 2, the focus

A second, much shorter gap, looked for after the first fix and before this one. A moved card is drawn anew under its new manager, so the focused element goes; `OrgPage` gave the focus back in a passive effect, a moment later. A key in between reaches no card and is lost without a word. A browser test notes the focus right after React changes the page (at first a temporary `web/e2e/focus-probe.spec.ts`, now in `org-edit.spec.ts`):

```
  ✘  1 [local-chrome] › e2e/focus-probe.spec.ts:7:1 › the focus is never on nothing while the moved card is drawn again (2.8s)
    Error: expect(received).not.toContain(expected) // indexOf
    Expected value: not "nothing"
    Received array:     ["nothing"]
  1 failed
```

Whether a CI run ever met this gap is not known; the four that were read fit the first cause.

### Red run 3, the review of PR 373

Before any change of the code for the review. `npm test -- src/app/AppOrgKeys.test.tsx`; the first is L1, the others M1 (⌘Z or ⇧⌘Z overtakes a key that waits):

```
 FAIL  src/app/AppOrgKeys.test.tsx > after a chart that could not be read while a refused undo was out, the next key asks for the chart
AssertionError: expected [] to deeply equal [ 'scout under reader' ]
 FAIL  src/app/AppOrgKeys.test.tsx > ⌘Z, ⌥↓, ⌘Z: the second undo takes back that move, not an older edit
AssertionError: expected [ 'undo', 'undo' ] to deeply equal [ 'undo' ]
 FAIL  src/app/AppOrgKeys.test.tsx > ⌥↓, ⌥↑, ⌘Z: the undo takes back ⌥↑
AssertionError: expected [ 'scout under reader', 'undo' ] to deeply equal [ 'scout under reader' ]
 FAIL  src/app/AppOrgKeys.test.tsx > ⌥↓, ⌥↑, ⌘Z, ⌥↑: a key after the undo stays after it
AssertionError: expected [ 'scout under reader', 'undo' ] to deeply equal [ 'scout under reader', …(3) ]
 FAIL  src/app/AppOrgKeys.test.tsx > ⇧⌘Z waits its turn too
AssertionError: expected [ 'undo', 'redo' ] to deeply equal [ 'undo' ]
 FAIL  src/app/AppOrgKeys.test.tsx > when the first move is refused, the undo that waited is not sent, and says so
AssertionError: expected '' to contain 'Undo was not done'
 FAIL  src/app/AppOrgKeys.test.tsx > when the chart is left, neither the key that waits nor the undo after it is done, and both are said
AssertionError: expected 'no such route Scout was not moved by …' to contain 'Undo was not done'
      Tests  7 failed | 9 passed (16)
```

L4, a race in the forced browser test itself: its second hold could catch the read of the undo before it. Forced by holding just before that undo, it failed:

```
  ✘  1 [local-chrome] › e2e/org-edit.spec.ts:144:1 › ⌥↓ and ⌥↑ pressed before the chart shows the last change act on the chart that shows it (6.6s)
    - Timeout 5000ms exceeded while waiting on the predicate
    > 175 |   await expect.poll(() => text(served, "seats/scout.md")).toBe(dragged);
  1 failed
```

## Fixes of the review

- **M1.** While something waits, an undo or redo joins the same queue, so everything is sent in the order it was pressed. With nothing waiting it goes at once, as before. When what came before it is refused, not confirmed or dropped, it is dropped too and says so: it would otherwise take back an older edit.
- **L1.** A failed read of the chart is remembered also while a command is out, so the next key asks for the chart again.
- **L4.** The test holds the chart only once the undo's own read is answered and drawn.
- **L5.** See the note under the first red run.
- **Not fixed, for Sofia to register. L2:** a late move can disturb what the person opened meanwhile. When the move finishes, `close()` (`useOrgEditor.tsx`) shuts any open popover, such as a half-typed Add seat, and the focus goes to the card (`OrgPage.tsx`), even from an open seat sheet. A move in flight did this before; the wait makes the window longer.
- **L3:** when the team is collapsed while a key waits, the line says "has no seat beside it", which are the wrong words. Nothing is moved wrongly.
- Known: when a confirmation opens and an undo that waited is dropped, "Undo was not done" is replaced by the notice of what was confirmed.

After these fixes: `npm test` 715 of 715; the three key tests 30 times each on Chrome, 90 of 90; the six related specs 61 of 61.

## Result

Cause 1 is proven by the forced test, with CI's own failure at ⌥↓. Cause 2 (⌥↑ while ⌥↓ is on its way) is proven by the unit test and fits run 52727210592. The fault was in the app; the older test is unchanged.

- `npm test`: 708 of 708. `npm run typecheck`: clean.
- On the installed Chrome: the older test, the forced one and the focus one, 30 times each: 90 of 90. `org-edit`, `org`, `seat-sheet`, `agent-card`, `human-seats` and `seat-access` in full: 61 of 61.
- A first run of those six specs failed wherever plain `agentic` is used, because only the test server had been built; it says nothing of the change.
- WebKit, Firefox and Edge are not run here. CI's runs stand for them; 30 in a row on each is not shown.

### Decisions

- The key waits; the notice "Undid …" is not held back until the chart is read. Holding it back would not help ⌥↑ after ⌥↓, nor a person who does not wait for the notice.
- Keys that wait are done in turn, each by the chart that shows the one before it.
- A key pressed before a confirmation was seen is dropped when the question opens, so that no second question follows the first. `EditsStore.run` gained that one line; what is asked, its token and its answers are as before.
- Drags, N and the menus are not changed: they name the card they act on, and the server judges them.

### Register

DR-571 can close with this cause; the row is left to Sofia, whose round is open. DR-542 and DR-552 stay open: they are about a tool dragged in the seat sheet, where no key and no chart takes part, so the cause is not the same.

### How files were changed

Edit and Write only, but for: `npm ci --ignore-scripts` (`node_modules`, git-ignored), `npm run build` (`web/dist`, git-ignored), `rm web/e2e/focus-probe.spec.ts` (this story's own temporary test, never committed), and `plan_gate.py finish` on this plan.

## Hook refusals

- Write of `web/src/app/AppOrgKeys.test.tsx`, before this plan existed: `PreToolUse:Write hook error: [command hook 3]: Blocked: story 5.49 has no open plan in tickets/epic-org-seats-ui/tickets; write and approve the plan, then log the red run, before any src/ edit.` Not worked around: this plan was written, and the browser test (outside `src/`) gave the first failing output.
- A read of git's hooks path, put beside a `git add`: `PreToolUse:Bash hook error: [command hook 1]: Blocked: this command sets git config core.hooksPath, which makes git run a program or read other config, so the hook cannot tell whether it commits. Command refused.` The read was dropped, not done another way; the `git add` was then run without it.

- The first seven edits of `web/src/app/AppOrgKeys.test.tsx` for the review's fixes, made while this plan was still finished: `PreToolUse:Edit hook error: [command hook 3]: Blocked: story 5.49 has no open plan in tickets/epic-org-seats-ui/tickets; write and approve the plan, then log the red run, before any src/ edit.` (each time). The plan was then reopened (`status: in-progress`), as AGENTS.md says, and the edits made again.

## Finishes

- finished 2026-12-30T14:34:59Z, source eb53299caa8e
- finished 2026-12-30T15:03:16Z, source a9dafd171d8f
