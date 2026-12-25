---
title: "The hold page offers Review when only an Account's destination waits"
type: bugfix
ticket: 28
created: '2026-12-25'
status: built
baseline_revision: 'bf2114db0e642cd9dc035560df279dcedab25986'
route: oneshot
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick, quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: []
deferred: []
source_seal: eea2db684442ba33ac7f2a5e574cef3a56dc6a6173a77f67437f4a8cb87818b0
---

<intent-contract>

## Intent

**Problem:** When a project is held only because an Account's destination is not recorded, or moved, `GET /api/v1/config/hold` lists no change, so the hold page shows no Review button. The hold message still names a button in the dialog that Review would open (DR-440). Read from the code; a browser test reproduces it first, and if it does not reproduce the story stops.

**Approach:** The hold lists what the confirmation dialog lists for the same files, so the page shows Review with the dialog's number. A hold that no confirmation can clear (a config error, a waiting migration, an approved record or destination record that cannot be read) lists nothing and shows its words. What is held, what widens, who may confirm, the Reload route and the confirm token do not change.

</intent-contract>

## Implementation Notes

Oneshot: well under 100 lines of source, in `crates/am-app/src/grant_hold.rs` and the page's own words. Risk stays high (the ticket's), because this is the door to a widening confirmation.

### Decisions

- The test project is seeded after `agentic serve` starts and before the page signs in: the Accounts file, and an approved version in the project's store, written with Node's own `node:sqlite`. It is the shape an older app left (no destination record), or a record of another host. No package is added.
- The browser tests use the test server `agentic-e2e` (its Keychain is in memory and its network is a file), so its log shows that the page and the dialog read no key and send nothing.

- With a config error or a waiting migration at sign-in the shell stops at "The teams cannot be shown" and never opens the hold page. That is older behaviour and stays. The hold page meets those two when a file changes while it is open, so the tests do that.
- After the red run the seed of the browser test changed: its workflow runs on a third seat with a model on this Mac. A seat on the waiting Account cannot run in the test, because a seeded Account was never confirmed on this Mac (another rule). The held start is still refused in the hold's own words, and a run starts once the hold clears.
- The other holds' lists now equal the dialog's too (a first load, an outside change of the Accounts file), so the page no longer says "The list changed since this page loaded" when nothing did.
- When the Reload would be refused (a `project_id` changed on disk, a secret-looking value in a changed file) no confirmation clears the hold, whatever holds it: it lists nothing, so no Review, and its words are the refusal's with "Put that right by hand first.". They repeat no sentence of the project's files, which the page shows only in its untrusted list. A widening used to show a Review there that was only ever refused (review rounds 1 and 2). One line of story 4.55's test `a_hold_whose_reload_is_refused_names_no_button` changed for it: the hold's words no longer send the person to the Reload; a refused start's words still do.
- An approved record that cannot be read names no changed file: there is nothing to compare with (it named every file).
- The page's lead line and the banner blamed the project's files ("Its config on disk grants more…", "Its files changed outside the app…"), which is false for an Account that moved. With something to review they now say that what the project may do goes beyond what the person approved; with nothing to review the page says that nothing runs until this is settled. The banner speaks of changed files only when some changed.

### Red run

Before any change under a `src/` folder. The browser test came first and reproduces DR-440. `CARGO_TARGET_DIR=/Users/hiteshmamgain/cargo-target/s528 AM_E2E_CHANNEL=chrome npx --prefix web playwright test -c web/playwright.config.ts hold-destination`, on the installed Chrome:

```
  ✘   1 held only by one destination that is not recorded: Review opens the dialog, Return keeps, the named button records and a run starts (6.2s)
  ✘   2 held only by one destination that moved: Review opens the dialog, … (6.0s)
  ✘   3 held only by two destinations that are not recorded: … (6.0s)
  ✘   4 held only by two destinations that moved: … (6.0s)
  ✘   5 a widening and a destination that waits share one Review and one dialog (6.0s)
  ✘   6 a destination that changes again after the dialog opened is not confirmed by the old answer (6.0s)
  ✘   7 a confirm with the CLI token, or with no token, records nothing (6.0s)
  ✘   8 a config error that comes while the page is open shows its words and no Review (6.0s)
  ✘   9 a waiting migration that comes while the page is open shows its words and no Review (6.0s)
  ✓  10 an approved record that cannot be read shows its words and no Review (914ms)
  ✓  11 a destination record that cannot be read shows its words and no Review (857ms)
  ✓  12 with its destination recorded the project shows no hold page and no banner (928ms)
  ✘  13 axe: the hold page and the dialog are clean in light and dark (5.9s)

  1) held only by one destination that is not recorded
    Error: expect(locator).toHaveCount(expected) failed
    Locator:  getByRole('button', { name: /^Review \d+ changes?…$/ })
    Expected: 1
    Received: 0
    > 279 |     await expect(review(page)).toHaveCount(1);
  10 failed
  3 passed (1.1m)
```

Tests 10 to 12 guard what must not change. An earlier run of the same file failed 13 of 13 for a fault of the test (the Accounts file it wrote was readable by other users). The page's words, the same command with `-g "do not blame"`:

```
  ✘  1 the page and the banner do not blame the project's files for an Account that moved (6.1s)
    Error: expect(locator).toContainText(expected) failed
    - goes beyond what you approved on this Mac
    + This project is heldIts config on disk grants more than you approved on this Mac. Nothing runs on its own or by hand until you review it.this Mac's Accounts changed where this project's calls go:
    + - the Account cloud now sends this project's calls to openai-compatible at https://router.example.net:443/v1, not to openai-compatible at https://old.example.net:443/v1 where a person approved them for this project
    + Review it in the app (Reload) before anything runs: click 'Yes, allow this access'.
```

`cargo nextest run -p am-app --test run_destinations --no-fail-fast`:

```
        FAIL [   2.153s] ( 7/21) am-app::run_destinations a_hold_lists_what_the_dialog_lists
    thread 'a_hold_lists_what_the_dialog_lists' (18325706) panicked at crates/am-app/tests/run_destinations.rs:1266:9:
    assertion `left == right` failed: not-recorded
      left: []
     right: ["Records that this project's calls to the Account anthropic go to anthropic at https://api.anthropic.com:443: runs of this project then call it there, and read its key."]
     Summary [   4.048s] 21 tests run: 20 passed, 1 failed, 0 skipped
```

Tests written for the review's findings, each seen to fail before its fix:

```
round 1
        FAIL an_outside_change_beside_an_unrecorded_destination_lists_it
    assertion `left == right` failed
      left: []
     right: ["Records that this project's calls to the Account anthropic go to anthropic at https://api.anthropic.com:443: …"]
        FAIL a_hold_whose_reload_is_refused_names_no_button (run_destinations.rs:1462: the hold lists "Lets seat beta reach a.example.org.")
round 2
        FAIL a_hold_whose_reload_is_refused_names_no_button (run_destinations.rs:1467: the words send the person to the Reload it refuses)
        FAIL a_hold_whose_record_cannot_be_read_names_no_button (run_destinations.rs:1425: changed_files names nine unchanged files)
  ✘  an approved record that cannot be read shows its words and no Review: Expected substring: not "Files:"
  ✘  a destination record that cannot be read shows its words and no Review: Expected "Nothing runs until this is settled. See why…"
  ✘  a first load whose Reload is refused shows why, and no Review: Expected "Put that right by hand first"
```

## Plan Change Log

## Review Triage Log

### 2026-12-25 — Review pass
- verdicts: 6 findings — high 0, medium 4, low 2, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` The banner's new words break a unit test — `npm test` failed at `App.test.tsx:222`. The banner says "changed outside the app" again when files changed; the test is unchanged and passes.
  - `[medium]` `[patch]` Review still shows for a widening whose Reload is refused — the ticket gives no Review to a hold no confirmation can clear. `a_hold_whose_reload_is_refused_names_no_button` failed first (it listed one widening); the hold now lists nothing and says why the Reload is refused.
  - `[medium]` `[patch]` An outside change that widens nothing lists nothing while an unrecorded destination waits beside it — `an_outside_change_beside_an_unrecorded_destination_lists_it` failed first (`left: []`); the branch now lists what the dialog lists.
  - `[medium]` `[patch]` The new browser test calls axe directly, which can crash Firefox before 163 (DR-432) — it now uses `axeFor`. Not seen locally: only Chrome runs here.
  - `[low]` `[reject]` A config error or a waiting migration at sign-in shows "The teams cannot be shown", not the hold's words — true and older than this story; no Review shows there, and the shell's sign-in order is not this ticket's.
  - `[low]` `[patch]` The new sentence is false for holds that list nothing — it now shows only with something to review.

### 2026-12-25 — Review pass 2 (last)
- verdicts: 5 findings — high 0, medium 3, low 2, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` With a refused Reload the page shows config sentences outside the untrusted list (from round 1's fix) — the hold's words no longer repeat them; the test asserts it.
  - `[medium]` `[patch]` The hold's words send the person to a Reload that is refused, with no way out — they now say why and "Put that right by hand first.".
  - `[medium]` `[patch]` A first load whose Reload is refused still says "until you review what it grants" — the lead now follows what there is to review; new browser test.
  - `[low]` `[patch]` An approved record that cannot be read names every file as changed — older; it now names none.
  - `[low]` `[patch]` The banner says "until it is confirmed" for holds no confirmation clears — it now says "until this is settled" there.

## Verification

**Commands:**
- `cargo nextest run -p am-app --test run_destinations` -- expected: all pass
- `cargo nextest run -p am-e2e -E 'test(hold) or test(widening) or test(reload)'` -- expected: all pass
- `npx playwright test hold` in `web/`, with `AM_E2E_CHANNEL=chrome` -- expected: all pass
- the commit gate (`just check`, in git's pre-commit) -- expected: passes

## Auto Run Result

- Summary: a project held only because an Account's destination is not recorded, or moved, now shows Review on the hold page; the hold lists what the dialog lists. A hold no confirmation can clear lists nothing and says why.
- Files: `crates/am-app/src/grant_hold.rs` (the hold's list and words), `web/src/pages/HoldPage.tsx` and `web/src/app/HoldBanner.tsx` (true sentences for each hold), `crates/am-app/tests/run_destinations.rs`, `web/e2e/hold-destination.spec.ts` (new), `web/e2e/server.ts` (its seed), `docs/deferred-register.md` (DR-440 closed).
- Review: two rounds, 11 findings: 10 patched (7 medium, 3 low), 1 low rejected (sign-in with a config error, older). Nothing deferred. No third round (two at most), so round 2's fixes are checked by their tests only.
- Verification: `am-app` 1099 passed; the hold, widening and reload trust tests 69 passed; every browser test 77 passed on the installed Chrome (Firefox and WebKit run in CI only); web unit tests 266 passed. One `am-app` run before the last had one failure in another area (`sandbox_self_test no_override_can_be_set_in_config`: its child was killed by signal 9); the same command, run once more, passed.
- Residual risk: none known beyond the browsers not run here.

## Finishes

- finished 2026-12-25T16:48:22Z, source eea2db684442
