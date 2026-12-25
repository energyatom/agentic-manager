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
  - "Firefox is not installed on the builder's Mac: the crash and the fix are seen on Firefox only in CI."
deferred: []
source_seal: eb044a0eeb68d5a04d51461644459a0f19cda58d6e8b1d381c2bacc82c390320
---

<intent-contract>

## Intent

**Problem:** `web/e2e/seat-sheet.spec.ts:201` runs axe on the open seat sheet and then on History. On many CI runs Playwright's Firefox crashed there (`frame.evaluate: Page crashed`), which turned the web job red (register DR-432).

**Approach:** Firefox crashes when two script worlds read `ariaLabelledByElements` on one element (Mozilla bug 2090055). A small helper, `web/e2e/axe.ts`, takes that property away from the page's world on Firefox before axe runs, so only Playwright's world reads it, and axe resolves the `aria-labelledby` attribute itself. The test keeps every check, on every browser: no retry, skip, `fixme`, dropped rule or version change.

</intent-contract>

## Implementation Notes

Oneshot: one helper and three changed lines in one spec. No file under a `src/` folder changes.

### Red run

Only CI has Firefox. The red run is the unchanged test on a throwaway debug branch (PR 276, closed, never merged; branch deleted), job 159903436307, repeated 40 times on Firefox: **25 crashed, 15 passed**.

```
  ✘  [firefox] › e2e/seat-sheet.spec.ts:201:1 › the sheet and History are axe clean in light and dark and reachable by keyboard alone
    Error: frame.evaluate: Page crashed

[Parent 5952, IPC I/O Parent] WARNING: process 6086 exited on signal 11: file ipc/chromium/src/chrome/common/process_watcher_posix_sigchld.cc:161
Web Content[6086]: segfault at 0 ip 00007f6783e88f14 sp 00007ffe1d585260 error 6 in libxul.so[4c87f14,7f67825fc000+79ca000]
Program terminated with signal SIGSEGV, Segmentation fault.     (gdb: movb $0x1,(%r15), r15 = 0)
```

A second round (job 159915472724) logged axe's steps. It crashed 21 of 30 times with rules and checks logged, and 25 of 30 with every DOM call logged. The last line before the crash, in 24 of those 25:

```
AXT check aria-allowed-attr <section#.history-page in=true>
AXT Element.getAttribute on <section#.history-page in=true> (role) @ attr < getExplicitRole < resolveRole
AXT Element.hasAttribute on <section#.history-page in=true> (aria-labelledby) @ hasAttr < hasAttributeValue < _hasAriaValue
AXT Element.ariaLabelledByElements on <section#.history-page in=true> () @ getIdrefsValue < _getResolvedRefs < arialabelledbyText
```

### Cause

- **Seen in the logs:** a write to address 0 inside Firefox, always at the same instruction (`libxul.so` offset 4c87f14), while axe reads `ariaLabelledByElements` on History's `<section aria-labelledby="settings-title">`.
- **Known Firefox bug:** [Mozilla bug 2090055](https://bugzilla.mozilla.org/show_bug.cgi?id=2090055) describes the same write. Firefox keeps the property's last answer per element, not per script world. When a second world reads it and the answer is unchanged, Firefox writes through a null pointer. The bug names Playwright's Firefox 159, the version pinned here, and is fixed in Firefox 163.
- **The two worlds here:** Playwright reads the property in its own world (`getAriaLabelledByElements` in `playwright-core`), and axe reads it in the page's (`getIdrefsValue` in `axe-core`). The app reads it nowhere.
- **Inferred, why only some runs crash:** this test's locators never ask for the History section's own label. But an `expect` that has to wait takes a snapshot of the whole page (`_ariaSnapshotForExpect`), which reads it. So the crash needs `toBeVisible` to look once before History has loaded. Playwright's side was not traced.
- **Inferred, not traced:** `accounts.spec.ts:375` (run 51655481647) crashed the other way round, with axe first and a Playwright locator second. DR-412's test crashed in the page's first axe call. Both fit this bug; neither was traced.

The app is not at fault: `aria-labelledby` with an id is ordinary markup.

**Disproven:** this plan first blamed going on with a page after an axe run, and gave the rule "axe once, as the last step". Run 51664646543 crashed in a page's first and only axe call. That rule does not prevent the crash, and nothing should rely on it.

### What changed

- `web/e2e/axe.ts` (new): `axeFor(page)` returns an axe builder. On Firefox only, it first deletes `ariaLabelledByElements` from `Element.prototype` in the page's world. Playwright's world keeps its own copy.
- `web/e2e/seat-sheet.spec.ts`: the test uses `axeFor(page)`. The five-way split from this branch's first commit is undone, so the test that crashed is the test that CI now runs.

**Is anything lost?** Without the property, axe reads the attribute and looks its ids up, which gives the same elements for ids separated by single spaces in the page's main frame. That is all the app uses. Two cases differ: a label set by script through the property (it leaves `aria-labelledby=""`), and ids separated by anything else, such as a non-breaking space, which axe splits and the browser does not. The helper fails the test if it finds either. It does not look inside frames or shadow roots; the app has neither.

### Checks on Chrome

With the helper's Firefox branch forced on for Chrome (temporary edits to the helper and the spec, taken out again):

- axe's full results, all rules, are identical with and without the property, on the sheet and on History.
- A button whose `aria-labelledby` names no element, added to each page, fails the test on both (the sheet's `expect` was made soft for this run, so the test went on to History, where it stopped at light):

```
Error: sheet light     +   "button-name: button[aria-labelledby=\"nowhere\"]",
Error: sheet dark      +   "button-name: button[aria-labelledby=\"nowhere\"]:nth-child(3) | …",
Error: history light   +   "button-name: button[aria-labelledby=\"nowhere\"]",
1 failed
```

- **Can the helper hide a real label violation?** A temporary page held 66 elements with an `aria-labelledby` (6 kinds, each with a good id, a missing one, some or all missing, empty, blank, an empty, hidden or duplicate target, a target in a shadow root, and itself), two buttons inside a shadow root, and one button labelled by script and then given an attribute. axe's findings were the same with and without the property: 37 violations, 27 incomplete, 383 passes, none lost and none gained.
- The guard rejects `""`, a blank value, and ids split by one or two non-breaking spaces, a tab or a newline (six planted, six rejected), and accepts `a` and `a b`.

### Owed after this story

- `org.spec.ts`, `hold.spec.ts`, `shell.spec.ts` and 5.5a's `accounts.spec.ts` call axe directly and can meet the same bug. A follow-up can move them to `axeFor`; this story may touch only the seat sheet's spec and its helpers.
- Remove the helper's Firefox branch once Playwright ships Firefox 163 or later.
- Five first-attempt green CI runs in a row: the manager confirms them after merge.
- DR-432 and DR-412 in the register are Sofia's to edit.

## Plan Change Log

- 2026-12-25: reopened. The first approach (one axe call for each test) was disproven by CI run 51664646543. By the owner's decision, two debug rounds on a throwaway branch found the cause. Intent, cause and change rewritten; the split undone.

## Review Triage Log

Passes 1 and 2 (quick, 2026-12-25) reviewed the split, which is now undone: 2 medium and 6 low patched, 2 rejected. Their detail is in commit cec31a0.

Pass 3 (quick, 2026-12-25), on the new fix: medium 1, low 4, all patched.

| # | Finding | Verdict | Action |
|---|---------|---------|--------|
| 1 | The deliberate violation was recorded for History only; the ticket asks for each page | medium | Run on the sheet too, and recorded above. |
| 2 | This test's locators do not read the section's label; a waiting `expect` does | low | Cause and the helper's comment corrected. |
| 3 | A failed delete would go unnoticed | low | The helper now asserts it. |
| 4 | The helper covers the main frame only | low | Said in its comment; the app has no other frame. |
| 5 | The bug has six more properties | low | Said in its comment; Playwright 1.65 reads none of them. |

Pass 4 (quick, 2026-12-25): the five patches confirmed, no temporary edit left; low 1, patched (why the pasted output shows three errors).

Then one question to the reviewer: can the helper hide a real `aria-labelledby` violation on Firefox? Answer: not for this app; in theory yes, for ids split by a non-breaking space. Patched: the guard now accepts only ids separated by single spaces. The guard's change came after the reviewer's last read; it was tested as shown above.

## Auto Run Result

- **Change:** axe no longer reads the property that crashes Firefox.
- **Files:** `web/e2e/axe.ts`, `web/e2e/seat-sheet.spec.ts` and this plan.
- **Verified:** the spec passes 8 of 8 on Chrome, and `tsc --noEmit` is clean. Firefox runs only in CI.
- **Residual risk:** the fix itself has not run on Firefox before this PR's CI. The test crashed in well over half of the debug runs, so one green run is weak evidence and five in a row are strong.

## Verification

**Commands:**
- `cd web && AM_E2E_CHANNEL=chrome npx playwright test e2e/seat-sheet.spec.ts` -- expected: 8 passed
- `cd web && npx tsc --noEmit` -- expected: no output

**Manual checks:**
- CI's web job on the PR: every test passes on all four browsers on its first attempt.

## Finishes

- finished 2026-12-24T19:58:31Z, source eb044a0eeb68
- finished 2026-12-25T05:27:05Z, source eb044a0eeb68
