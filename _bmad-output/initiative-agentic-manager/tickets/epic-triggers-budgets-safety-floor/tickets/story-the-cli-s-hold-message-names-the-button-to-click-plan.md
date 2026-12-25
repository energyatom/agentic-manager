---
title: "The CLI's hold message names the button to click"
type: feature
ticket: '55'
created: '2026-12-25'
status: built
baseline_revision: 'c1fb121ee3d9177c2da24af248a4d2ed44b2446b'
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
deferred:
  - summary: >-
      A hold caused only by a moved or unrecorded Account destination cannot be reviewed from the app's hold page.
    evidence: |-
      GET /config/hold lists no widenings for such a hold, and the page shows its Review button only when it lists some, so nothing opens the dialog although the words say to review it there. Read from the code, not reproduced in a browser; older than this story.
    location: >-
      web/src hold page (HoldPage.tsx) and Reloader::hold_now in crates/am-app/src/grant_hold.rs
    severity: medium (unverified)
source_seal: 037cebfbebc02ec0dc187d053c52f1387d832f4179955766203ba218ae096178
---

# Plan: story 4.55, the CLI's hold message names the button to click

<intent-contract>

## Intent

**Problem:** a held project's CLI message says "Review it in the app (Reload) before anything runs". In the dialog Return keeps current access, so the owner missed the apply button once (DR-431).

**Approach:** a hold message that lists the changes waiting adds "click 'Yes, apply all N'", with the number the dialog's button shows, or "click 'Yes, allow this access'" for one change. A message with no list, such as a record that cannot be read, keeps today's words. Only the wording changes: what is held, who may confirm it and what Return does stay as they are.

</intent-contract>

## Implementation Notes

Oneshot: about 100 lines of code in one file and its callers, wording only.

- **The number is the dialog's, not the list's.** The dialog shows the Reload preview: the config's widenings, this Mac's Accounts file's own outside change, and each Account destination not recorded as it is now. The CLI's list holds only the first (or only the moved destinations), so counting it would be wrong; the owner's own check showed 7 changes with one a destination. The hold therefore builds the same preview (`look` and `preview`, now free functions both sides call) and counts that.
- No button is named when the preview is refused (config errors, a secret-looking value, another `project_id`): the dialog would not open. An id on disk counts only when this Mac's record of it names this folder.
- `providers.rs`'s refusal of one call to a moved Account is not a hold that lists changes, so its words stay.
- The words are the same on every path: `agentic run`, `gate`, `resume`, the Inbox pin check, the Account probe, and the hold `agentic serve` prints, stores in the Inbox notice and answers on `GET /config/hold`.
- The hold that lists moved destinations is "a hold message that lists the changes waiting", so it names the button too.
- `grant_hold::check` (no places, so no Accounts file to look at) keeps the words without a button; every start goes through `check_all` or `current_snapshot`.
- The labels are the web's `confirmLabel`; `web/e2e/hold.spec.ts` now checks the served hold's words against the button that same dialog shows.
- "Return still keeps current access" is covered, unchanged, by `web/e2e/hold.spec.ts` and `WideningDialog.test.tsx`.

### Red run

`cargo nextest run -p am-app --test run_destinations --test grant_hold_pinned --no-fail-fast`, before any `src/` change:

```
        FAIL [   2.436s] ( 3/20) am-app::run_destinations a_first_load_names_the_dialogs_button
    test a_first_load_names_the_dialogs_button ... FAILED
    thread 'a_first_load_names_the_dialogs_button' (12956637) panicked at crates/am-app/tests/run_destinations.rs:1235:5:
    Review it in the app (Reload) before anything runs
        FAIL [   2.691s] ( 7/20) am-app::run_destinations a_hold_that_lists_its_changes_names_the_dialogs_button
    test a_hold_that_lists_its_changes_names_the_dialogs_button ... FAILED
    thread 'a_hold_that_lists_its_changes_names_the_dialogs_button' (12956645) panicked at crates/am-app/tests/run_destinations.rs:1197:9:
    Review it in the app (Reload) before anything runs. No run was started
        FAIL [   2.733s] ( 9/20) am-app::run_destinations a_moved_recorded_destination_holds_the_run
    test a_moved_recorded_destination_holds_the_run ... FAILED
    thread 'a_moved_recorded_destination_holds_the_run' (12956652) panicked at crates/am-app/tests/run_destinations.rs:457:5:
    Review it in the app (Reload) before anything runs. No run was started
        FAIL [   2.766s] (11/20) am-app::grant_hold_pinned agentic_gate_approve_is_held_and_writes_nothing
    test agentic_gate_approve_is_held_and_writes_nothing ... FAILED
    Review it in the app (Reload) before anything runs. Nothing was written, and the item stays open
        FAIL [   2.819s] (13/20) am-app::grant_hold_pinned agentic_resume_is_held_by_a_widening_the_latest_approval_took_away
    test agentic_resume_is_held_by_a_widening_the_latest_approval_took_away ... FAILED
    Review it in the app (Reload) before anything runs. Nothing was written, and the run stays interrupted
        FAIL [   2.833s] (14/20) am-app::grant_hold_pinned the_servers_pin_check_is_held
    test the_servers_pin_check_is_held ... FAILED
    Review it in the app (Reload) before anything runs. Nothing was written, and the item stays open
     Summary [   3.609s] 20 tests run: 13 passed, 7 failed, 0 skipped
```

The seventh failure of that run was `a_hold_whose_record_cannot_be_read_names_no_button`, in its own setup (the test's bad row broke a CHECK on the hash's length). With the setup fixed, still before any `src/` change, it passes: it pins words that must not change.

## Plan Change Log

## Review Triage Log

### 2026-12-25 — Review pass
- verdicts: 2 findings — high 0, medium 0, low 2, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` with `project_id` changed on disk the Inbox's pin check named a button although the Reload is refused — real: the id was compared with the file it came from. Fixed: `dialog_button` names none unless this Mac's record of that id names this folder. Seen failing first: `a_hold_whose_reload_is_refused_names_no_button` ("…before anything runs: click 'Yes, allow this access'. Nothing was written, and the item stays open").
  - `[low]` `[patch]` no test for a refused preview, an Accounts-file change or a missing destination record — real. Added the test above, `the_button_counts_the_accounts_files_outside_change`, and an assertion in `a_version_with_no_destination_record_holds_a_start_on_a_cloud_account`.

## Auto Run Result

- **Change:** a hold that lists its changes ends "Review it in the app (Reload) before anything runs: click 'Yes, apply all N'" (or 'Yes, allow this access'), counted on the preview the dialog lists. Other holds keep their words.
- **Files:** `crates/am-app/src/grant_hold.rs` (the label, and the look and preview shared through `View`), `crates/am-app/src/serving.rs` (passes the button), tests in `crates/am-app/tests/run_destinations.rs`, `crates/am-app/tests/grant_hold_pinned.rs` and `web/e2e/hold.spec.ts`.
- **Review:** quick, 2 low findings, both patched; none rejected. One older gap deferred (frontmatter). Follow-up review: not recommended (patched: 2 low).
- **Verification:** `cargo clippy -p am-app --all-targets -- -D warnings` clean; `cargo nextest run -p am-app` 1017 passed, 1 skipped; the am-e2e hold, reload and widening tests 120 passed. `web/e2e/hold.spec.ts` was not run here; CI runs it.
- **Residual risk:** the label is written twice (Rust and `confirmLabel`); `hold.spec.ts` ties them for three changes, not for one.

## Verification

**Commands:**
- `cargo nextest run -p am-app --test run_destinations --test grant_hold_pinned` -- expected: all pass
- `cargo nextest run -p am-e2e -E 'test(/hold|reload|widening/)'` -- expected: all pass
- `just check`, run by the commit -- expected: green

## Finishes

- finished 2026-12-25T05:14:28Z, source 037cebfbebc0
