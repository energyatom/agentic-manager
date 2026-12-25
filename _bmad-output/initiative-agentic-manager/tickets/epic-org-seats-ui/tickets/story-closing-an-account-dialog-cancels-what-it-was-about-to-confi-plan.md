---
title: 'Closing an Account dialog cancels what it was about to confirm'
type: bugfix
ticket: 27
created: '2026-12-26'
status: built
baseline_revision: 'e67f113b82d6705f95a549704f95540390a94f36'
route: oneshot
route_source: auto
risk: high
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
      A late answer in the model picker or the config reload can still clear an Account dialog's confirm token.
    evidence: |-
      `pick` in web/src/sheet/models.ts and `startReview` and `reloadOutside` in web/src/confirm/confirm.ts call
      `waiter.clear()` when their own token did not come within 10 seconds, and `confirmReview` clears after its
      answer. None knows whether its screen is still there. Found by reading, not tested. The Account dialog then
      says its confirmation is no longer held and asks to try again; nothing is sent or written. They are outside
      this ticket, which covers the dialogs that use calls.ts.
    location: >-
      web/src/sheet/models.ts, web/src/confirm/confirm.ts
    severity: low
source_seal: 675a7c790c57bc880070ba0881f9b29ea4d1f89e8154b8d30798e8d486283410
---

<intent-contract>

## Intent

**Problem:** With under 5 seconds left on its confirm token, `confirm` in `web/src/accounts/calls.ts` first asks for a new one. It does not know whether its dialog was closed meanwhile, so it can still send the confirmed call, and its clearing of the shared `TokenWaiter` can drop the token of a dialog opened since (DR-443).

**Approach:** Each Account dialog (Add, Remove, Replace key) tells the two calls when it has closed. A closed dialog's confirmed call that was not sent yet is never sent, and its late answers touch only their own token and show nothing in a newer dialog. A confirmed call already sent behaves as today. The server, the two-minute life, the 5-second limit and the token's place in page memory do not change.

</intent-contract>

## Implementation Notes

Oneshot: about 50 lines of source in `web/src/accounts/`; the tests are larger. Risk high from the ticket: a removal or a key could go out after the person cancelled.

### Decisions

- **How a dialog says it closed:** an `AbortSignal`, a required last argument of `ask` and `confirm`, so a new dialog cannot leave it out. `useClosed` in `AccountDialog.tsx` aborts it when the dialog unmounts. The signal is not given to `fetch`: the server may have issued a token already, and its frame must still be met and forgotten.
- **What a closed dialog's late answer does:** it waits for its own token as before, takes that one out of the waiter and nothing else. One it cannot name (the HTTP answer was lost) or that comes after the 10-second wait stays until the next dialog clears the waiter, as today.
- **What the page says after a close during a renewal:** nothing, as on any close. One case keeps today's words, because an existing test pins them: Replace key's page note when the sentence had changed.
- **The typed key** is read from the field into one object only, `extra`. When the dialog closes during a renewal, `confirm` takes it out of there at once and does not wait for the answer (review round 1).

### Red run, browser (2026-12-26, before any `web/src` change)

After `npm ci --ignore-scripts`, `npm run build` and `cargo build -p am-e2e --bin agentic-e2e --features e2e-server`, on the installed Chrome: `AM_E2E_CHANNEL=chrome npm run e2e -- accounts.spec.ts -g "closing Remove while"`. The confirm token is shortened here.

```
  ✘  1 [local-chrome] › e2e/accounts.spec.ts:295:1 › closing Remove while its confirmation is renewed removes nothing (3.1s)
    Error: expect(received).toHaveLength(expected)
    Expected length: 2
    Received length: 3
    Received array:  ["{\"id\":\"cloud\",\"keepKey\":false}", "{\"id\":\"cloud\",\"keepKey\":false}", "{\"id\":\"cloud\",\"keepKey\":false,\"typedId\":\"cloud\",\"yes\":true,\"confirmToken\":\"ae9d…\"}"]
    > 329 |   expect(sent).toHaveLength(2);
  1 failed
```

The third request is the confirmed removal, sent after Cancel. The test's first form passed on the old code: it held back only the renewal's answer, so the token had come before the close, which cleared it. It now holds the renewal back before the server sees it.

### Red run, vitest (2026-12-26, after the browser's, before any change to the app's code)

`npm test -- src/accounts` in `web/`. Vitest reads its tests from `web/src` only, and the edit hook takes no file there before a red run is logged, so the browser test came first. The first try to write these two files was refused for that (the plan was not there yet).

```
 ❯ src/accounts/calls.test.ts (7 tests | 5 failed) 22ms
     × sends nothing when it was closed before the answer 8ms
     × sends nothing when it was closed between the answer and the token 9ms
     × has nothing to say when its token never comes, or the connection was lost 1ms
     × leaves a newer dialog's token in place, for the newer dialog to use 2ms
     × forgets its own late token and no other 1ms
 ❯ src/accounts/dialogs.test.tsx (30 tests | 24 failed) 1850ms
 FAIL  src/accounts/calls.test.ts > a confirmation whose dialog was closed during the renewal > sends nothing when it was closed before the answer
AssertionError: expected [ …(2) ] to deeply equal [ { id: 'cloud', checkKey: true } ]
+     "key": "sk-ant-canary-calls-5a27-QRST",
 FAIL  src/accounts/dialogs.test.tsx > Remove, closed while its token is renewed > sends nothing when only the token comes after it closed
AssertionError: no confirmed call: expected [ { …(3) }, { …(3) }, { …(3) } ] to have a length of 2 but got 3
 FAIL  src/accounts/dialogs.test.tsx > Add after Remove was closed > keeps its token through the first one's late renewal
AssertionError: the closed one sends nothing: expected [ { …(3) }, { …(3) }, { …(3) }, …(1) ] to have a length of 3 but got 4
 FAIL  src/accounts/dialogs.test.tsx > Add after Remove was closed > keeps its token through the first one's late first call
AssertionError: the newer one's token alone: expected 2 to be 1 // Object.is equality
 Test Files  2 failed (2)
      Tests  29 failed | 8 passed (37)
```

In `dialogs.test.tsx` every "closed" and "after … was closed" test failed (6 and 18), for all three dialogs. The 8 that passed guard today's behaviour: a dialog left open renews and confirms once, a changed sentence is not confirmed, and closing after the confirmed call was sent sends nothing more. For a first call the fault was smaller than for a renewal: the closed dialog's token stayed behind beside the newer one's, which was not lost.

### Red run, review round 1 (2026-12-26, before its fix)

`npm test -- src/accounts`:

```
     × lets go of the typed key at once, however long the answer takes 5ms
 FAIL  src/accounts/calls.test.ts > a confirmation whose dialog was closed during the renewal > lets go of the typed key at once, however long the answer takes
AssertionError: expected '{"typedId":"cloud","yes":true,"key":"…' not to contain 'sk-ant-canary-calls-5a27-QRST'
      Tests  1 failed | 55 passed (56)
```

The 18 dialog tests added with it (a late renewal whose sentence changed, and a confirmed call refused late, each with a newer dialog open) passed at once: they guard what the first change already did.

### Red run, review round 2 (2026-12-26, before its fix)

`npm test -- src/accounts`:

```
     × keeps no hold on the typed key after the renewal, through the dialog's signal 3ms
 FAIL  src/accounts/calls.test.ts > a confirmation whose dialog stays open > keeps no hold on the typed key after the renewal, through the dialog's signal
AssertionError: expected { typedId: 'cloud', yes: true } to deeply equal { typedId: 'cloud', yes: true, …(1) }
      Tests  1 failed | 56 passed (57)
```

## Plan Change Log

## Review Triage Log

### 2026-12-26 — Review pass 1
- verdicts: 4 findings — high 0, medium 1, low 3, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` After a close, the typed key stays in the waiting call's memory until the renewal is answered, which has no time limit — true, and the ticket says it is forgotten as on any close. The key now has one holder, emptied when the dialog closes; the test failed first.
  - `[low]` `[reject]` A closed dialog's token can stay in the waiter when its HTTP answer was lost or it comes after 10 seconds; four such at once could push out a newer one — true, as before this story. Without the answer the page does not know which token it is. The worst case is refused safely ("Try again") and nothing is sent. The plan's claim that none stays was corrected.
  - `[low]` `[patch]` No test closed Add or Remove after the confirmed call was sent and then had it refused, where a new first call would clear a newer dialog's token — added for each pair of dialogs.
  - `[low]` `[patch]` No test had a closed dialog's changed sentence arrive while a newer dialog was open — added for each pair.

### 2026-12-26 — Review pass 2
- verdicts: 1 finding — high 0, medium 1, low 0, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` Round 1's listener stayed on the dialog's signal after the renewal, so a dialog left open after a refusal or a changed sentence kept the typed key in memory until it closed — true. The listener is now removed as soon as the renewal ends, however it ends; the test failed first.

## Auto Run Result

- `ask` and `confirm` take the dialog's `closed` signal. A closed dialog's confirmed call is not sent, its key is let go at once, and its late answers touch only their own token.
- Files: `calls.ts` (the rule), `AccountDialog.tsx` (`useClosed`), `AddDialog.tsx`, `RemoveDialog.tsx` and `ReplaceDialog.tsx` (they pass it on); tests in `calls.test.ts`, `dialogs.test.tsx` and `web/e2e/accounts.spec.ts`. No existing assertion changed.
- Review: two rounds, the limit; 4 patched (2 medium, 2 low), 1 low rejected, 1 low deferred. Round 2's fix is four lines and has had no review of its own.
- Verified: 337 web unit tests and the typecheck pass; on the installed Chrome, `accounts.spec.ts` and `replace-key.spec.ts` pass (25 tests) on the final code.
- Left: WebKit, Firefox and Edge run only in CI.

## Verification

**Commands:**
- `npm test` and `npm run typecheck` in `web/` -- expected: all pass
- `AM_E2E_CHANNEL=chrome npm run e2e -- accounts.spec.ts replace-key.spec.ts` in `web/`, after `npm run build` and a build of `agentic-e2e` -- expected: all pass
- `just check`, run by the commit -- expected: all pass; CI runs the browser tests on all four browsers

## Finishes

- finished 2026-12-25T22:04:18Z, source 675a7c790c57
