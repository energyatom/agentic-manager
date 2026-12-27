---
title: 'The Add Account dialog names no terminal command when the app stops answering'
type: bugfix
ticket: 30
created: '2026-12-27'
status: built
baseline_revision: '2e2d07dbfe7a674eb124910a4e47010bf07497f6'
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
deferred: []
source_seal: f3e7894783fa3939434e962766418787462fbdf9b8fd63e0e4ccc29c004a048f
---

<intent-contract>

## Intent

**Problem:** When the server stops while the Add Account dialog is open, the dialog shows the shared `UNREACHABLE` text, which says to check that `agentic serve` is still running. A person in the first-run wizard may never have used a terminal (DR-468).

**Approach:** The Account dialogs say, for the error code `unreachable`, that the app is not answering and to open the app again, then reload this page, naming no command. The words are the dialogs' own: the shared `UNREACHABLE` stays as it is, because the sign-in page shows it too and there the code really is in the terminal. The error's code does not change, since `ReplaceDialog.tsx` reads it.

</intent-contract>

## Implementation Notes

Oneshot: about 20 lines of source (`dialogWords` in `web/src/accounts/calls.ts`, five import swaps), about 190 lines of tests. Risk low: words only; no route, grant, key or write path changes.

### Decisions

- **Own words, not a change to the shared text.** `UNREACHABLE` is returned by `createApi` for every page and by the sign-in exchange (`session.ts`). The ticket keeps the sign-in page's words, and `exchange()` uses the same constant, so changing it would change them. The words live in a new `dialogWords` (`accounts/calls.ts`) that the five Account dialogs (Add, Replace key, Change, Migrate, Remove) use in place of `errorWords`; for any code but `unreachable` it is `errorWords`. So Add (from the wizard and from the Accounts page) and its siblings say the same plain thing; Replace, Change and Migrate still append their "may already have been done" sentence for a lost answer, by reading the unchanged code.
- `errorWords` itself is not changed: the Accounts page's cards and page error, the wizard's `wizardWords` and the seat sheet use it or their own, and the ticket does not ask for them.
- The new words contain no 'agentic ', 'terminal' or 'command' (the dialog says "the app", as the wizard's own `wizardWords` does).
- Not added: a Playwright test. The dialog's error is the same `role="alert"` paragraph as before and no style changes, so announcing and axe are as they were; running e2e needs the built binary.

### Red run

Before any change under `src/`. `cd web && npx vitest run src/accounts/unreachable.test.tsx src/wizard/wizard.test.tsx`:

```
 FAIL  src/accounts/unreachable.test.tsx > the Add Account dialog when the app stops answering > says it plainly at its first call, and keeps what was typed
AssertionError: expected 'Could not reach the local server. Che…' to match /not answering/i
 FAIL  src/accounts/unreachable.test.tsx > the Add Account dialog when the app stops answering > says it plainly at the new-key check
AssertionError: expected 'Could not reach the local server. Che…' to match /not answering/i
 FAIL  src/accounts/unreachable.test.tsx > the Add Account dialog when the app stops answering > says it plainly at the confirmed call, and loses only the key
AssertionError: expected 'Could not reach the local server. Che…' to match /not answering/i
 FAIL  src/accounts/unreachable.test.tsx > Replace key when the app stops answering > still tells a lost answer from a refusal, in the same plain words
AssertionError: expected 'Could not reach the local server. Che…' to match /not answering/i
 FAIL  src/wizard/wizard.test.tsx > step 2 > shows the Add Account dialog's lost connection in plain words, with no terminal or command
AssertionError: expected 'Could not reach the local server. Che…' to match /not answering.*open the app again.*r…/i
 Test Files  2 failed (2)
      Tests  5 failed | 32 passed (37)
```

## Verification

**Commands:**
- `cd web && npx vitest run` -- expected: all pass
- `cd web && npx tsc --noEmit && npx biome check src` (or the repo's lint script) -- expected: clean

## Review Triage Log

Round 1 (one read-only reviewer): high 0, medium 2, low 5, info 1. No round 2: nothing medium was changed in code.

- MEDIUM axe not run on the dialog: not fixed. The error is the same `role="alert"` paragraph with no style change, and there is no axe helper outside Playwright (needs the built binary). Left for CI's e2e; stated in the PR.
- MEDIUM the wizard test covers the first call only: accepted; the dialog is one component and `unreachable.test.tsx` covers all three calls.
- LOW sign-in words only checked by constants: accepted (session.test.ts and App.test.tsx already assert them unchanged).
- LOW the other four dialogs switched too: deliberate, recorded in Decisions.
- LOW hard-coded code string in `calls.ts`: fixed, it reads `UNREACHABLE.code`.
- LOW provider variety / no step-2 typed-fields check: accepted.

## Finishes

- finished 2026-12-27T12:41:01Z, source f3e7894783fa
- finished 2026-12-27T12:41:17Z, source f3e7894783fa
