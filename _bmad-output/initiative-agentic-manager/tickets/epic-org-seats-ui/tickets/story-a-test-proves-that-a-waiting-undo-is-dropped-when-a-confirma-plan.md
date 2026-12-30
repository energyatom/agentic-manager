---
title: "A test proves that a waiting undo is dropped when a confirmation opens"
type: chore
ticket: 52
created: '2026-12-31'
status: built
baseline_revision: '21e60aec08df5fc8f6fc8a05fbd5b2f30b78fb36'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
context:
  - '{project-root}/AGENTS.md'
source_seal: 879684d6590b4e26346f87798fb4cd0871d4253d208747ebcd17f0f3c584579b
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** Since story 5.49, ⌘Z and ⇧⌘Z wait behind a ⌥↑ or ⌥↓ that waits for the chart. `EditsStore.run` drops what waits when a confirmation opens, but no test covers an undo that was queued before that (DR-582).

**Approach:** Tests only. With a move key and then ⌘Z (or ⇧⌘Z) waiting, a confirmation opens. Neither is sent, not then and not after yes or no; the app says that the undo was not done; the confirmation asks for the same change as without the queue; a new ⌘Z afterwards works as usual. Each test is shown to fail on a trial change that leaves the queue in place; the trial is not committed. If a test shows that the undo is sent all the same, the story stops and reports. No source file changes, and nothing about what is confirmed, its token or its answers.

</frozen-after-approval>

## Implementation Notes

- Where the tests go: the real server and real keys in `web/e2e/org-edit.spec.ts`; every combination (opened by an undo or by a move, queued ⌘Z or ⇧⌘Z, answered yes or no) in `web/src/app/AppOrgKeys.test.tsx`, through the whole app.
- The words are read while the question is open. How long they stay is DR-581 (3) and is not fixed by a test.

### Red run

The story adds tests to code that is already there, so a pass on the unchanged code is the expected result, not a red run. The red runs are those on the trial change, below.

**On the unchanged code** (2026-12-31, nothing under `web/src` touched). `AM_E2E_CHANNEL=chrome npm run e2e -- org-edit.spec.ts -g "that waits behind"`: the undo is not sent.

```
  ✓  1 › Undo that waits behind ⌥↓ when a confirmation opens is dropped, and stays so after yes (1.7s)
  ✓  2 › Undo that waits behind ⌥↓ when a confirmation opens is dropped, and stays so after no (1.5s)
  ✓  3 › Redo that waits behind ⌥↓ when a confirmation opens is dropped, and stays so after yes (1.6s)
  ✓  4 › Redo that waits behind ⌥↓ when a confirmation opens is dropped, and stays so after no (1.8s)
  4 passed (7.3s)
```

A first run of the same tests failed 4 of 4 by a mistake in the tests, before any key was queued: they looked for the dialog "Review 1 change", and Undo of removing Reader asks "Review 8 changes". It says nothing of the app.

The eight unit tests also passed at once on the unchanged code: `npm test -- src/app/AppOrgKeys.test.tsx src/sheet/edits.test.ts`, 38 of 38.

**On the trial change**, which leaves the queue in place when a confirmation opens: the line `this.#lose();` after `this.#set({ review });` in `EditsStore.run` was taken out by hand, the tests were run, and the line was put back (`git diff` shows no change of `web/src/sheet/edits.ts`). It was made after the entry above. All eight unit tests fail, and story 5.49's test of the same line:

```
 FAIL  src/app/AppOrgKeys.test.tsx > Undo behind a move key, a confirmation opened by an undo, answered yes
AssertionError: the server got: asks: undo, asks: undo, undo, scout under reader, asks: undo: expected <dialog …(4)>…(6)</dialog> to be null
 FAIL  src/app/AppOrgKeys.test.tsx > Redo behind a move key, a confirmation opened by an undo, answered yes
AssertionError: the server got: asks: undo, asks: undo, undo, scout under reader, redo: expected 'Reader, Analyst, example-local on loc…' to match /^Lead,/
 FAIL  src/app/AppOrgKeys.test.tsx > Undo behind a move key, a confirmation opened by a move, answered yes
 FAIL  src/app/AppOrgKeys.test.tsx > Redo behind a move key, a confirmation opened by a move, answered yes
AssertionError: the server got: asks: scout under reader, asks: scout under reader, scout under reader, asks: scout under lead: expected <dialog …(4)>…(6)</dialog> to be null
 FAIL  src/app/AppOrgKeys.test.tsx > Undo behind a move key, a confirmation opened by an undo, answered no
 FAIL  src/app/AppOrgKeys.test.tsx > Undo behind a move key, a confirmation opened by a move, answered no
AssertionError: expected ' Space expands the selected team · ⇧⌘…' to contain 'Undo was not done'
 FAIL  src/app/AppOrgKeys.test.tsx > Redo behind a move key, a confirmation opened by an undo, answered no
 FAIL  src/app/AppOrgKeys.test.tsx > Redo behind a move key, a confirmation opened by a move, answered no
AssertionError: expected ' Space expands the selected team · ⇧⌘…' to contain 'Redo was not done'
 FAIL  src/sheet/edits.test.ts > 5.49: a key that waits for the chart is lost, and told so, as soon as a confirmation is asked
      Tests  9 failed | 29 passed (38)
```

The four browser tests fail too, on an app built with the trial:

```
  ✘  1 › Undo that waits behind ⌥↓ when a confirmation opens is dropped, and stays so after yes (14.0s)
    > 311 |       await expect.soft(page.getByText(`${queued} was not done`)).toBeVisible();
    Error: expect(received).toEqual(expected) // deep equality
    +   "org/change",
    > 325 |       expect(sent).toEqual(first);
  ✘  2 › Undo that waits behind ⌥↓ when a confirmation opens is dropped, and stays so after no (14.9s)
    > 311 |       await expect.soft(page.getByText(`${queued} was not done`)).toBeVisible();
  ✘  3 › Redo that waits behind ⌥↓ when a confirmation opens is dropped, and stays so after yes (12.4s)
    > 311 |       await expect.soft(page.getByText(`${queued} was not done`)).toBeVisible();
    +   "org/change",
    > 325 |       expect(sent).toEqual(first);
  ✘  4 › Redo that waits behind ⌥↓ when a confirmation opens is dropped, and stays so after no (13.4s)
    > 311 |       await expect.soft(page.getByText(`${queued} was not done`)).toBeVisible();
  4 failed
```

(The name of the `describe` block is cut from the unit lines, and each browser test also misses "Scout was not moved by that key".) After the review changed the tests, the same trial was made again: the same eight unit tests and four browser tests fail, for the same reasons.

After a "no" this trial sends nothing, because a command that made no change drops the queue when it ends (`if (!made) this.#lose();` in `command`). Only the missing words tell it from the real code.

**On a second trial change**, asked for by the review: that line of `command` was taken out as well, and both were put back. Now what waits is sent after a "no" too, and the unit tests see it:

```
 FAIL  src/app/AppOrgKeys.test.tsx > Undo behind a move key, a confirmation opened by an undo, answered no
AssertionError: the server got: asks: undo, asks: undo, asks: undo: expected <dialog …(4)>…(6)</dialog> to be null
 FAIL  src/app/AppOrgKeys.test.tsx > Redo behind a move key, a confirmation opened by an undo, answered no
AssertionError: expected [ 'asks: undo', 'asks: undo', 'redo' ] to deeply equal [ 'asks: undo', 'asks: undo' ]
 FAIL  src/app/AppOrgKeys.test.tsx > Undo behind a move key, a confirmation opened by a move, answered no
AssertionError: the server got: asks: scout under reader, asks: scout under reader, undo: expected 'Reader, Analyst, example-local on loc…' to match /^Lead,/
 FAIL  src/app/AppOrgKeys.test.tsx > Redo behind a move key, a confirmation opened by a move, answered no
AssertionError: expected [ 'asks: scout under reader', …(2) ] to deeply equal [ 'asks: scout under reader', …(1) ]
      Tests  8 failed | 16 skipped (24)
```

The browser tests were not run on the second trial: it does not type-check (`made` is unused), so no app was built with it.

### Result

- With the line back: `npm test` 723 of 723, `npm run typecheck` clean. On the installed Chrome `org-edit.spec.ts` 13 of 13. WebKit, Firefox and Edge are left to CI.
- The four new tests 30 times each on Chrome: 120 of 120 before the review's fixes; in their final form **119 of 120**, then 120 of 120 again. The one failure (Redo, answered no) came after everything this story checks had passed: the new ⌘Z was confirmed with "Undo it", and that call was still on its way after 5 s, with the seat file already written. Nothing that waited was sent. Likely cause, not proven: a slow disk, since builds of other stories ran beside it (load 27 to 57) and in the next run the same tests took from 2 to 9.6 s. No limit was made longer; the older test of the confirmed undo waits the same way.
- The app does what DR-582 says it should. No source file changed; DR-582 can close. The row is left to Sofia.
- Not covered, and as before this story: the confirmations that do not go through `EditsStore` (the banner's Reload, Stop everything) do not drop what waits for the chart. What waits is no answer to them, and an undo that widens still asks its own confirmation.

### How files were changed

Edit and Write only, but for: `npm ci --ignore-scripts` (`node_modules`), `npm run build` (`web/dist`) and `cargo build` (this worktree's build dir), none of them tracked, and `plan_gate.py finish` on this plan. `web/src/sheet/edits.ts` was changed for the trials and put back, all with Edit.

## Review Triage Log

One quick review, by inspection: no high, 3 medium, 3 low; none false.

- **medium, fixed.** Unit, "opened by an undo, answered yes": the last ⌘Z was proven sent but not done, because the older "Undid Scout" was still shown. Each case now takes Scout to the other manager with it.
- **medium, fixed.** Browser: the first `sent` check could run before the request event came. It now polls.
- **medium, fixed.** The "not sent after no" checks were never seen to fail. See the second trial.
- **low, fixed.** Browser: a late request after the answer could be missed. The test now waits for one more read of the chart first, and that no question is open.
- **low, fixed.** The trial's output gave the reason for one browser test only.
- **low, no change.** The plan named `finish` before it was run; it is run last.

## Verification

**Commands** (in `web/`):
- `npm test -- src/app/AppOrgKeys.test.tsx src/sheet/edits.test.ts` -- expected: all pass
- `npm run typecheck` -- expected: clean
- `npm run e2e -- org-edit.spec.ts` with `AM_E2E_CHANNEL=chrome` -- expected: all pass; the new tests 30 times each

## Finishes

- finished 2026-12-30T20:08:28Z, source 879684d6590b
- finished 2026-12-30T20:16:36Z, source 879684d6590b
