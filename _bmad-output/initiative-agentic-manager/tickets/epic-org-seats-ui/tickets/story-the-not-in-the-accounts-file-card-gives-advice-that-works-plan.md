---
title: "The 'Not in the Accounts file' card gives advice that works"
type: bugfix
ticket: 25
created: '2026-12-25'
status: built
baseline_revision: 'f937aae22a9c0c9e4037b13718c4b12a76580f64'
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
source_seal: cc32e89a128fdf638316a887dd54e0c71e6e5beed4ab177c04762e77b174702e
---

<intent-contract>

## Intent

**Problem:** After a hand edit of `accounts.yaml` that is not taken in, the "Not in the Accounts file" card says to remove the Account, but Remove refuses (DR-435). The refusal speaks of a command to run again and of a Reload that "arrives with the app's UI". A test name is stale. The keyboard test in `web/e2e/accounts.spec.ts` types "yes" before the removal's sentence is there, and the dialog then empties it, on purpose (DR-442).

**Approach:** While the outside change stands, the card says to choose Reload or to put the file back, and not to remove. Once it is taken in, today's words stay. The refusal names Reload in the app. Remove's rules, its refusal and the dialog do not change. The test is renamed with its assertions kept. The keyboard test holds the sentence back and waits for it before it types "yes".

</intent-contract>

## Implementation Notes

Oneshot: about 60 lines of source. Risk low: words and a read; no write path, grant or key use changes.

### Decisions

- **The Reload the card names has to be on the page.** The ticket takes "the page's own Reload" as given, but the banner's read (`GET /api/v1/config/outside`) looked only at the project's files. After an edit of `accounts.yaml` alone, no Reload button showed anywhere, so the new advice would not have worked either. The Reload route already takes the user file in, with its two-step confirmation when it widens (story 4.18b). So the read now names `accounts.yaml` too, and the existing banner shows. This is AD-16 as written ("Only `am-config` reads or writes project files and the user Accounts file … nothing applies until the owner chooses Reload") and EXPERIENCE "Config changed on disk". No new route, button or permission.
- The seat sheet's edit, undo and restore still look at project files only: an edit of `accounts.yaml` does not block them.
- "Show diff" never shows a line of `accounts.yaml` (AD-17: nothing in that file is repeated); it says so and points to the file.
- The open Accounts page reads its cards again after a Reload, and when a file changed outside or was put back, so the card and the banner agree.
- `outside_words` is shared with the command line, so one sentence serves both: "run this command again" becomes "try again" on the card, as before.

### Red run

Before any change under `src/`. `cargo nextest run -p am-app --test accounts_card`:

```
        FAIL [   0.213s] (20/38) am-app::accounts_card an_edit_not_taken_in_yet_says_to_reload_before_anything_else
    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 37 filtered out; finished in 0.20s
    thread 'an_edit_not_taken_in_yet_says_to_reload_before_anything_else' (15449059) panicked at crates/am-app/tests/accounts_card.rs:1460:5:
    It is no longer in accounts.yaml, so nothing can call it. Remove it to end its record; a key it left in this Mac's Keychain goes too, unless you keep it.
     Summary [   2.969s] 33/38 tests run: 32 passed, 1 failed, 0 skipped
error: test run failed
```

The same command, with the banner's test added:

```
error[E0425]: cannot find function `editor_on_this_mac` in module `am_app::config_edit`
    --> crates/am-app/tests/accounts_card.rs:1500:39
error: could not compile `am-app` (test "accounts_card") due to 1 previous error
```

`AM_E2E_CHANNEL=chrome npx playwright test accounts.spec.ts -g "need no mouse|hand edit took out" --repeat-each 3`, on the installed Chrome (Playwright's own browsers of this version are not on this Mac). The keyboard test, with the sentence held back one second and no wait yet, failed 3 of 3, as CI run 51747374876 did:

```
  2) [local-chrome] › e2e/accounts.spec.ts:366:1 › adding and removing need no mouse, and focus returns to where each was opened from
    Error: expect(locator).toBeFocused() failed
    Locator:  getByRole('dialog', { name: 'Remove cloud' }).getByRole('button', { name: 'Remove', exact: true })
    Expected: focused
    Received: inactive
        14 × locator resolved to <button disabled type="submit" class="account-danger">Remove</button>
           - unexpected value "inactive"
        at /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/s525/web/e2e/accounts.spec.ts:420:3
```

The new browser test failed in that run for a fault of its own (`page.reload()` signs the page out). It now leaves the page and comes back. Run again alone:

```
  1) [local-chrome] › e2e/accounts.spec.ts:293:1 › an Account a hand edit took out says to Reload first; after the banner's Reload it can be removed
    Error: expect(locator).toContainText(expected) failed
    Expected substring: "choose Reload"
    Received string:    "cloudNot in the Accounts fileCalls go to api.anthropic.comIt is no longer in accounts.yaml, so nothing can call it. Remove it to end its record; a key it left in this Mac's Keychain goes too, unless you keep it.Remove"
  1 failed
```

## Plan Change Log

## Review Triage Log

### 2026-12-25 — Review pass 1
- verdicts: 5 findings — high 0, medium 2, low 3, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` The banner's diff could show a key of no known shape typed into `accounts.yaml` — `looks_like_a_secret` knows key shapes only. No line of that file is shown now; the test first failed on a canary of no known shape.
  - `[medium]` `[patch]` The open page's card stayed stale after the file was edited or put back — nothing but a Reload moved it. It now follows the banner's read; the browser test covers the edit, the put-back and the Reload, and failed first.
  - `[low]` `[reject]` With a project file that does not load as well, the banner has no Reload while the card names it — two faults at once; the banner names the file to fix, Reload appears once it loads, and putting the file back works throughout. A fix adds another set of words.
  - `[low]` `[patch]` An app write that finishes during the read could show the banner for one poll — the read must now say so twice.
  - `[low]` `[patch]` "Show diff" could leave `accounts.yaml` out without saying so — it now always has its own line.

### 2026-12-25 — Review pass 2
- verdicts: 1 finding — high 0, medium 0, low 1, false 0, maybe-false 0
- findings:
  - `[low]` `[reject]` A second hand edit, saved while the first is still waiting, does not make the open page read its cards again, because the banner's file list is the same — true. Opening the page again or a Reload shows it, and Remove still refuses safely. The fix needs a new field in the API's answer and its generated types, which this small story does not take on; named in the PR.

## Auto Run Result

- The card, the refusal, the banner's read of `accounts.yaml`, the page's re-read, the renamed test and the keyboard test, as in Decisions.
- Files: `accounts/card.rs` (the card's words), `user.rs` (the refusal's words), `config_edit.rs` and `serve.rs` (the banner's read), `AccountsPage.tsx`, `routes.tsx` and `App.tsx` (the re-read); tests in `accounts_card.rs` and `accounts.spec.ts`.
- Review: two rounds; 4 patched (2 medium, 2 low), 2 low rejected. No further round: two is the limit.
- Verified: the four Rust test files (135 tests) and the web unit tests (249) pass. On the installed Chrome, `accounts.spec.ts` and `seat-sheet.spec.ts` pass (23 tests). The keyboard test with the sentence held back passed 25 of 25 after its fix, 0 of 3 before. The new browser test passed 25 of 25 in its first form; after round 1 it was made longer, and that form passed 10 of 10.
- Left: WebKit, Firefox and Edge run only in CI.

## Verification

**Commands:**
- `cargo nextest run -p am-app --test accounts_card --test config_edit --test accounts_cli --test accounts_remove` -- expected: all pass
- `AM_E2E_CHANNEL=chrome npx playwright test accounts.spec.ts` in `web/` -- expected: all pass; the keyboard test also with `--repeat-each`
- `just check`, run by the commit -- expected: all pass; CI runs the browser tests on all four browsers

## Finishes

- finished 2026-12-25T11:37:16Z, source cc32e89a128f
