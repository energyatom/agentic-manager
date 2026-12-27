---
title: 'A project with older config files is updated from the app'
type: feature
ticket: 33
created: '2026-12-28'
status: built
baseline_revision: 'da8c3a232e562f1e97bf763f4efb687106b7e9ac'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/mockups/key-config-update.html'
warnings: [oversized]
deferred: []
source_seal: fbf5ae2f9fba4ed429abb7764db364d7dc11d1cc162837fe5c5e97f44347aa18
---

<intent-contract>

## Intent

**Problem:** A project whose config files have an older `schema_version` opens held, waits for a config migration, and can never leave that state, because no screen or route shows an offer or takes the yes (DR-052). An accept that fails part-way also leaves the project half on the new version.

**Approach:** The held-project page of such a project becomes the Config update page of `key-config-update.html`: every waiting file with both versions, its diff and notes, and one action. The accept is a UI-class command with the confirm token, tied to exactly the files shown. In am-config, a failed accept puts the written files back, last one first.

## Boundaries & Constraints

**Always:**
- Only `am-config` writes. The accept is `accept_migrations` by `Actor::Human`; each file gets one `migration` entry, and each file put back gets one further entry (`undo`, naming the migration entry it returns).
- Every seat is written before `tools.yaml`. Putting back goes strictly backwards, includes a file whose write failed after its rename, and stops at the first file that cannot be put back. It never overwrites a file somebody saved meanwhile. No caller can reach it.
- A killed app is not rolled back: the next open is held and offers the files that are left.
- Accepting approves nothing: an accept that gives the project any access it did not have never moves the approved grant set, so the two-step confirmation still waits.
- Typed state crosses the API; the page chooses its own words. They contain none of `terminal`, `command`, `agentic ` and never say to ask for the offers again. File text (diff, quoted values) is untrusted and drawn as text.
- A secret-looking value reaches no response, page or log.

**Never:** a CLI form; a change of `apply_migration`'s "a re-run completes it" rule; a public rollback entry; a new token, colour or dependency; an edit of the ticket, the register, the architecture or the UX documents.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Ready | v1 files, nothing blocked | Page lists each file, 1 to 2, diff, notes; one Update button | None |
| Keep | Return or Esc in the dialog | Every file byte-identical, project held | None |
| Accept, nothing new granted | Update pressed | All files at v2, one `migration` entry each, not held, a run starts | None |
| Accept, a seat gains a host | Update pressed | All files at v2, still held for the two-step confirmation | None |
| Changed since shown | A file (listed or read by the update) saved after load | Nothing written | 409 naming the file; the page shows the files as they are now |
| Write fails | Fault at file k, before or after its rename | Every file byte-identical; entries of the writes and of their return | Page: every file is as it was, and which file failed and why |
| Not all put back | A written file saved meanwhile, or the disk refuses it | That file and the ones written before it stay as they are | Page names each and why; never "every file is as it was" |
| Killed after file k | Process ends | Held, zero runs; accepting the rest gives the bytes of an uncut accept | None |
| No token, CLI token, Assistant | Accept attempted | Nothing written | 202 with no write, 403, refused |
| Blocked file | Secret value, link, step refusal | File named with its fix, others wait; Check again, no Update | None |
| No step path | v0 file | Named; stays an error after the accept; then Check again only | None |
| Check again | Pressed | Reads only; says so when nothing changed | None |

</intent-contract>

## Code Map

- `crates/am-config/src/migrate.rs` -- `derive` is the one derivation: add the typed listing (offers, blocked, no path, input hashes), typed notes beside the worded ones, a typed reason for the `allowed_hosts` refusal, the write order, and `at_current_version` (older files read at this app's version, for comparing grants only).
- `crates/am-config/src/writer.rs` -- `migrate` (loop near 1528), `write_step`, `settle_as`; new error `MigrationPutBack`. Leave `apply_migration` and `MigrationStopped` alone.
- `crates/am-config/src/widening.rs` -- `held_widenings_with` compares against the approved files through `at_current_version`.
- `crates/am-store/src/grant_set.rs` -- `follow`: read only. It advances the approved set when an intent's tracked hash equals it; this is why a widening accept carries no hash.
- `crates/am-app/src/grant_hold.rs` -- `settle_hold_notice`, `last_owners`; `org.rs` `project_org` must answer for a project that waits.
- `crates/am-server/src/reload.rs` -- the pattern for the route (guard, burn, bound decision, `redacted`); `routes.rs`, `state.rs`, `tests/route_table.rs`.
- `web/src/app/App.tsx`, `routes.tsx`, `HoldBanner.tsx`, `ConfigBanner.tsx`; `web/src/confirm/confirm.ts` (`TokenWaiter`), `WideningDialog.tsx` (dialog pattern).

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-config/tests/migrate_put_back.rs`, `migrate_listing.rs` -- failing tests of the matrix's am-config rows; then `migrate.rs`, `writer.rs`, `widening.rs`. Built and tested first.
- [x] `crates/am-e2e/tests/trust/widening_config_update.rs` -- the route and hold rows on a real store; `crates/am-server/tests/route_table.rs` -- the two routes.
- [x] `crates/am-api/src/lib.rs`, `crates/am-server/src/config_update.rs`, `crates/am-app/src/config_update.rs` -- `GET /api/v1/config/updates` and `POST /api/v1/config/update`; generated types from `xtask gen-types`.
- [x] `web/e2e/config-update.spec.ts`, `web/src/update/ConfigUpdatePage.test.tsx` -- the page's rows, keyboard only, axe in light and dark; then the page, its dialog, the banner and the shell.

**Acceptance Criteria:**
- Given a project approved on this Mac at the old version, when an accept gives a seat a host, then the hold lists that host and nothing runs until it is confirmed.
- Given any state of the page, when its own words are read, then none of the forbidden words appears.

## Implementation Notes

Estimate: about 2,300 lines of code and 1,900 of tests. The work stops at about 4,000 lines of code.

### Red run

2026-12-28, before any change under `src/`.

`cargo test --no-fail-fast -p am-config --test migrate_put_back --test migrate_listing`

```text
error[E0432]: unresolved imports `am_config::BlockedWhy`, `am_config::MigrationNote`, `am_config::migration_listing`
error[E0432]: unresolved imports `am_config::NotPutBack`, `am_config::NotPutBackWhy`
error[E0599]: no variant named `MigrationPutBack` found for enum `WriteError`
error: could not compile `am-config` (test "migrate_listing") due to 1 previous error
error: could not compile `am-config` (test "migrate_put_back") due to 3 previous errors
```

`cargo test -p am-e2e --test widening_config_update`

```text
error[E0432]: unresolved imports `am_api::ConfigUpdateBlockedWhyDto`, `am_api::ConfigUpdateCauseDto`, `am_api::ConfigUpdateDto`, `am_api::ConfigUpdateUnfinishedDto`, `am_api::ConfigUpdatedDto`
error: could not compile `am-e2e` (test "widening_config_update") due to 3 previous errors
```

`cargo nextest run -p am-server --test route_table`

```text
        FAIL [   0.010s] (1/4) am-server::route_table the_table_holds_exactly_the_shipped_routes
test the_table_holds_exactly_the_shipped_routes ... FAILED
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s
     Summary [   0.091s] 4 tests run: 3 passed, 1 failed, 0 skipped
```

`npx playwright test config-update` (installed Chrome): the page cannot be reached.

```text
  ✘  1 lists every file, keeps them on Return and Escape, updates them together, and a run starts (7.2s)
  ✘  2 the banner on another page leads back to the update (5.9s)
  ✘  3 notes say so, and after the update the two-step confirmation still waits (5.9s)
  ✘  4 a file saved after the page showed it is refused by name and shown as it is now (5.9s)
  ✘  5 a write that fails puts every file back and says why (5.9s)
  ✘  6 blocked files are named with their fix; Check again only reads (5.9s)
  ✘  7 a file too old for any update is named, left alone, and stays after the others (5.9s)
    Error: expect(page).toHaveURL(expected) failed
    Expected: "http://127.0.0.1:53530/hold"
    Received: "http://127.0.0.1:53530/"
```

### Red run, late review (2026-12-28)

`npx vitest run src/update src/app/AppUpdate.test.tsx`, before the source change:

```
 FAIL  src/app/AppUpdate.test.tsx > a held project's files at sign-in > still says which files were not put back when the person leaves and comes back
TestingLibraryElementError: Unable to find role="alert"
 FAIL  src/app/AppUpdate.test.tsx > a held project's files at sign-in > warns, and does not report a success, when an update's end is unknown and no file waits
AssertionError: expected 'status' to be 'alert' // Object.is equality
 FAIL  src/update/ConfigUpdatePage.test.tsx > the config update page > hands the shell what Check again read, also when no file changed
AssertionError: expected [] to have a length of 1 but got +0
      Tests  3 failed | 20 passed (23)
```

### Decisions while building

- The read has its own path, `/api/v1/config/updates`: `route_table` lets only the run start share a path with a GET, and that check stays as it is.
- The page, its dialog, words and styles are in `web/src/update/`, apart from the other pages, because the banner and the shell read the same words.
- The e2e projects switch `folder_access` off on both seats: a project new to this Mac is held for what it grants, so "nothing new granted" needs seats that grant nothing.

## Plan Change Log

## Review Triage Log

### 2026-12-28 — Review pass (round 1)
- verdicts: 11 findings — high 1, medium 7, low 3, false 0, maybe-false 0
- findings:
  - `[high]` `[patch]` A file renamed, then failed, then changed by somebody was dropped from the return, so seats went back while `tools.yaml` stayed new — reproduced by a new am-config test at every file, saved and removed; the return now starts at that file and stops there. Its migration intent is dropped, as AD-16's startup rule does for a file changed since.
  - `[medium]` `[patch]` am-config's words could reach the page (`update-failed`, a step's reason, any other code) — the page words every code itself; `BadEdit` and `BadPath` become `update-not-ready`.
  - `[medium]` `[patch]` Check again said "Nothing has changed" when the read failed — it now says that nothing was checked.
  - `[medium]` `[patch]` A failed read at sign-in showed the hold's words, which name a CLI command — the held page has its own words and Check again.
  - `[medium]` `[patch]` `tools.yaml` advised adding a host by hand to a seat that holds it, or that waits for a fix — the note now names only hosts the seat lacks and no update can give it.
  - `[low]` `[patch]` "Nothing has been changed" after a cut update whose last file is blocked — `partial` now counts blocked files.
  - `[medium]` `[patch]` The chart stayed empty after the last file was put right by hand — the org is read again whenever no file waits any more.
  - `[medium]` `[patch]` A file removed during the update was called a disk refusal with every file as it was — it is a change, and the page says that the app put back what it had written.
  - `[low]` `[patch]` The mapping of files not put back had no test — a unit test in am-app pins every kind and the order.
  - `[low]` `[patch]` Only a listed file was tested as changed since shown — the route test now edits, adds and removes a Source that the update only reads.
  - `[medium]` `[patch]` No test tried the Assistant — an am-config test does; nothing is written.

### 2026-12-28 — Review pass (round 2)
- verdicts: 12 findings — high 1, medium 8, low 3, false 0, maybe-false 0
- the new tests of the first four and of the page were seen failing before their fix; the History, session and used-up tests were written with it.
- findings:
  - `[medium]` `[patch]` A file the app never wrote could stop the whole return, because a pending intent was read as a rename — the write itself now says whether its bytes may have reached the file.
  - `[medium]` `[patch]` "Every file is as it was" when somebody saved a file after its refused write — that file's cause is now a change.
  - `[medium]` `[patch]` The store refuses an undo that names no entry, so a file History failed on was not put back — the return finds the migration entry first; the test History refuses as the store does.
  - `[high]` `[patch]` History offered Undo on a returned `tools.yaml`: with a general confirmation it would update that file alone and lose the hosts — am-config refuses an undo or restore that raises a file's version, and History no longer offers it.
  - `[medium]` `[patch]` After an update, old files stood as current when they could not be read again — the page then lists none and offers only Check again.
  - `[medium]` `[patch]` The same after a refusal, with "still held" said of a hold nobody had read — as above.
  - `[medium]` `[patch]` The host parser's own words reached a note — the page words it.
  - `[medium]` `[patch]` The outside-change banner kept old words once no file waited, or when that was unknown — cleared, and hidden while unknown.
  - `[low]` `[patch]` Check again on the held page said nothing when it failed again — it does.
  - `[medium]` `[patch]` A file somebody had already restored was called saved since, and stopped the return — it counts as put back.
  - `[low]` `[patch]` The used-up test could not fail — it now restores the old files and expects `confirm-token-invalid`.
  - `[low]` `[patch]` No test for another session's token, a read that records nothing, or History failing — added. Files not put back are tested in am-config, the am-app mapping and the page, not over the real route, where the failure cannot be timed.

### 2026-12-28 — Verify-only pass on the round 2 fixes
- by reading, no tests run: 8 of 12 hold (every am-config and am-app one); 4 did not hold fully, all in the page and the shell. Patched, each with a test seen failing first; these last patches had no further review.
  - `[medium]` What an update came to was lost, and the old files stood as current again, when the person left the page and came back — the shell keeps it.
  - `[low]` "Still held" and "files below" were said when neither had been read — said only when they were.
  - `[medium]` One failed read of the hold hid the outside-change banner in any project (caused by round 2's fix) — it is hidden only while a held project's files wait or cannot be read.
  - `[medium]` Check again could answer "Nothing is held" when the hold itself could not be read — the page says that it could not tell, with Check again.
  - `[low]` Old banner words for up to four seconds after Check again on the held page — cleared at once.

### 2026-12-28 — Late review of the patches after the verify-only pass
- a fresh read-only reviewer: 3 low, no high or medium; AD-15 and AD-16 confirmed. All patched, each test seen failing first ("Red run, late review").
  - `[low]` Check again with no change did not tell the shell what it had read — it always does.
  - `[low]` Why an update did not go through, and which files were not put back, was lost on leaving the page — the shell keeps it.
  - `[low]` An update that failed was reported on Org like a success — it is a warning.

## Design Notes

- **The approved set.** Today an accept carries the hash of the tracked files, so an approved set at version 1 follows it file by file, and hosts a seat gains would be approved with nobody asked. The accept now compares the project before (each older file read at this app's version, less the key the step retires) with the project after, through the one classifier. When anything widens, or it cannot be told, no step carries the hash.
- **The first call.** It sends the hash of every file the page's listing was derived from. A difference is refused with the names; the token's decision holds the same hashes and the offered bytes, so the second call is refused too when anything moved.
- **Outcomes.** 200 when every file is updated. An unfinished update answers 409 `update-not-finished` with typed details: the file, why, and each file not put back with why.

## Verification

**Commands:**
- `CARGO_TARGET_DIR=~/cargo-target/s533 cargo nextest run -p am-config -p am-server -p am-app` -- expected: all pass
- `CARGO_TARGET_DIR=~/cargo-target/s533 cargo nextest run -p am-e2e` -- expected: all pass
- `npm --prefix web test`, `npm --prefix web run typecheck` -- expected: all pass
- `CARGO_TARGET_DIR=~/cargo-target/s533 AM_E2E_CHANNEL=chrome npx --prefix web playwright test -c web/playwright.config.ts` -- expected: all pass
- `just check` in the commit gate -- expected: green

## Auto Run Result

**Summary.** A project whose config files are from an earlier version opens on a page that lists every waiting file, and one confirmed action updates them all. An accept that fails part-way puts the written files back, last one first, and never writes over a file somebody saved meanwhile. Accepting approves nothing new: what the updated files newly allow still waits for the two-step confirmation.

**Files changed.**
- `crates/am-config/src/{migrate,writer,widening,checks,lib}.rs`, `writer/guard.rs` -- the listing with its notes, the put back, the approved set that no longer follows an accept that grants something, no undo or restore that raises one file's version.
- `crates/am-api/src/lib.rs`, `crates/am-server/src/{config_update,routes,state,lib}.rs`, `crates/am-app/src/{config_update,config_edit,grant_hold,org,serve,lib}.rs` -- the read, the two-call accept and History's buttons.
- `web/src/update/`, `web/src/app/{App,HoldBanner,Shell,routes}.tsx`, `web/src/pages/HoldPage.tsx`, `web/src/sheet/edits.ts`, 13 generated types -- the page, its dialog, the shell and the held page.
- Tests: `crates/am-config/tests/migrate*.rs`, `crates/am-app/tests/config_edit.rs`, `crates/am-server/tests/route_table.rs`, `crates/am-e2e/tests/trust/widening_config_update.rs`, `web/e2e/{config-update,hold-destination}.spec.ts`, `web/e2e/server.ts`, two web unit test files.

**Review.** Round 1: 11 findings, round 2: 12, all patched; none deferred or rejected. The verify-only pass found 5 more (medium 3, low 2), all patched. Round 2 by verdict: high 1, medium 8, low 3.

**Follow-up review: done.** It was recommended because round 2 patched a high and nobody had read the last patch of the shell. A fresh reviewer read it and found 3 lows, all patched; those three small fixes were only self-checked.

**Verification performed.** clippy with `-D warnings` clean; nextest of am-config, am-server, am-app, am-api and am-e2e 3,525 passed, 6 skipped; web typecheck clean, 509 unit tests passed; Playwright 140 passed before the late review's fixes, and the update, hold and shell specs again after them; CI's first run failed on one browser test, which used a version that only a test build has a step from, and that test was corrected; denylist, gen-types, check-deps, seam-guard, runtime-paths and fixed-hosts clean.

**Residual risks.**
- Files not put back are not tested over the real route: the failure cannot be timed there.
- A step refused for a reason other than those the page names cannot be reached today, so its words are tested only as text.

## Finishes

- finished 2026-12-27T19:57:28Z, source 3b9629287d0f
- finished 2026-12-27T21:06:34Z, source fbf5ae2f9fba
