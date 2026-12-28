---
title: 'Open decisions: Open here anyway, Confirm move, Treat as new project, Keep this project''s state'
type: feature
ticket: '19'
created: '2026-12-28'
status: built
baseline_revision: 'ac80770'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: ['quick']
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/crates/am-app/src/runtime.rs'
  - '{project-root}/crates/am-app/src/runtime/pre_open.rs'
  - '{project-root}/crates/am-app/src/opener.rs'
  - '{project-root}/crates/am-app/src/serve.rs'
  - '{project-root}/crates/am-config/src/writer.rs'
  - '{project-root}/crates/am-store/src/config_history.rs'
  - '{project-root}/crates/am-server/src/wizard.rs'
  - '{project-root}/crates/am-server/src/config_update.rs'
  - '{project-root}/web/src/app/App.tsx'
  - '{project-root}/web/src/update/UpdateDialog.tsx'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/mockups/key-states-keyboard.html'
warnings:
  - oversized
deferred: []
source_seal: 813a03ee3ffcad27fbf5be0e5522b7bb3591ba6526b83a39a45c98d73036208c
---

<intent-contract>

## Intent

**Problem:** When an open is refused for a reason the owner can settle (another Mac's marker, a disk that is away, a changed project id, a copied folder), `agentic serve` prints words and exits. The person must edit YAML or use terminal flags.

**Approach:** `serve` stays up in story 16's pre-open state and the page shows one decision page naming the reason, with its actions. Each action is confirmed (Keep closed is the default) and is a Human, UI-class call through `ProjectOpener`. The ticket (epic 5, id 19), AD-32, AD-15, AD-16, EXPERIENCE.md State Patterns and key-states-keyboard.html §5 are the spec.

## Boundaries & Constraints

**Always:**
- Under the runtime base's lock the opener reads the reason and `company.yaml`'s sha256 again and refuses when either changed since the page showed them.
- Order: open and migrate the store; commit the audit entry (reason, and the other Mac, old root or old id); only then the root record, the index, `company.yaml` and the marker. A failure before the audit commits leaves marker, index and project files as they were.
- Keep this project's state and Treat as new project replace (or insert) only the `project_id` line; every other byte stays. They are History and audit only: no approved grant set is written, so a new project's first load is held (AD-16).
- Only `Actor::Human`, over UI-class routes with a single-use confirm token; the CLI token is refused.
- Pre-open while a decision waits: no run, schedule, Source load, MCP server or child.
- The CLI's flags and words stay as built (story 1.13).
- `.gitignore`: one line appended through am-config on a person's click, audited; never on the app's own.

**Never:**
- No architecture, UX, ticket or register edit. No new dependency.
- Nothing is deleted from a project or its runtime folder: Treat as new project leaves the old state where it is.
- No text on these pages containing `terminal`, `command` or `agentic `.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| OTHER_MAC | Marker with another Mac's id | Page names that Mac and when; Check again, Open here anyway | An unreadable marker is an unknown Mac |
| OPEN_HERE | Confirmed | Opens; this Mac's marker; one owner `project.taken_over` entry naming the other Mac | — |
| DISK_AWAY | Recorded root on an unmounted volume | Names both folders; Check again, Treat as new project, Confirm move | — |
| CONFIRM_MOVE | Confirmed | Same id opens; record and index name this folder; owner `project.moved` | — |
| ID_CHANGED | Root indexed, `project_id` edited, malformed or removed | Shows both ids ("none" when missing); Treat as new project, Keep this project's state | — |
| KEEP | Confirmed | The indexed id is back as one line, comments kept; old state opens | — |
| COPY | Copy beside its original | Names both; Treat as new project | — |
| TREAT | Confirmed | New UUIDv7 in this file only; new runtime folder with one owner History entry, no approved set; the original's files byte-identical; first load held | — |
| CHANGED | `company.yaml` or the reason changed after the page read it | Nothing written | 409 `decision-changed`; the page shows the reason as it is |
| FAULT | Failure before the audit commits | Marker, index, `company.yaml` unchanged; a runtime folder made by this try is gone | 500 with words; a retry works |
| CRASH | Stopped after the audit and before `company.yaml` | The next open shows ID_CHANGED and Keep finishes it | — |
| BOTH | A move, copy or id decision, and another Mac's marker | The first decision is held in memory, the another-Mac page follows, both are applied together | Nothing written until both are decided |
| CANNOT | Identity tool fails, `company.yaml` unreadable or newer, legacy folder beside state, newer database | "This project cannot be opened." and its words, no button | — |
| STILL_EXITS | Open already on this Mac, no such folder, loose permissions, a declined or refused flag | Exits as before | — |
| CHECK_AGAIN | Same reason / nothing in the way | "Checked just now. Nothing has changed." / the project opens | Writes nothing itself |
| CLI_TOKEN | Any of these calls with the CLI token | 403 `ui-class-only` | — |
| GIT | Work tree whose root `.gitignore` lacks the marker | The Org page offers Add to .gitignore; a click appends one line and one audit entry | A link or unreadable file is refused in words |
| GIT_NO | Not now, no work tree, or already listed | Nothing written, nothing shown | — |

</intent-contract>

## Code Map

- `crates/am-app/src/runtime.rs` -- `open_project`'s ordered checks; the reasons and the effect order live here.
- `crates/am-app/src/runtime/decide.rs` (new) -- the reasons, the actions and the held folder.
- `crates/am-app/src/runtime/pre_open.rs` -- the pre-open lock, shared by both held states.
- `crates/am-app/src/opener.rs`, `serve.rs` -- the served folder's third state; hand-over.
- `crates/am-config/src/writer.rs`, `ignore.rs` (new) -- the one-line id decision; the `.gitignore` line.
- `crates/am-domain/src/config_history.rs`, `crates/am-store/src/{config_history,lib}.rs`, `crates/am-testkit/src/lib.rs` -- an intent whose audit entry commits with it.
- `crates/am-api/src/lib.rs`, `crates/am-server/src/{wizard,decision,routes}.rs` -- the status's `decision`, the four routes.
- `web/src/decision/*` (new), `web/src/app/App.tsx`, `web/src/pages/OrgRoute.tsx`.

## Tasks & Acceptance

**Execution:**
- [x] am-domain, am-store, am-testkit: `begin_decided_intent(by, intent, decided)`, person only, the notes in the intent row's transaction.
- [x] am-config: `ConfigWriter::decide_identity`; `ignore_line`; `with_recent_roots` (DR-058).
- [x] am-app runtime: typed reasons, approved decisions, effects after the audit, clean-up on failure.
- [x] am-app opener and serve: the held decision, check again, decide, git offer.
- [x] am-api, am-server: DTOs, routes, two-call token, pre-open table.
- [x] web: decision page, confirmation, out-of-date words, git offer.
- [x] tests at each level, Playwright over the real server.

**Acceptance Criteria:** the ticket's Verify paragraph, one test per matrix row.

## Implementation Notes

### Red run

2026-12-28, before any source edit. `cargo build --keep-going --message-format short -p am-config -p am-store -p am-app -p am-server --test …` (tests of an API that does not exist):

```text
crates/am-app/tests/open_decisions.rs:28:5: error[E0432]: unresolved imports `am_app::runtime::Action`, `am_app::runtime::DecideRefusal`, `am_app::runtime::DecideRefusalKind`, `am_app::runtime::Held`, `am_app::runtime::Look`, `am_app::runtime::Reason`, `am_app::runtime::open_or_hold`
crates/am-app/tests/open_decisions.rs:572:33: error[E0599]: no variant, associated function, or constant named `BeforeDecisionAudit` found for enum `am_app::runtime::testing::FailPoint` in the current scope
crates/am-config/tests/identity_decide.rs:15:5: error[E0432]: unresolved import `am_config::ConfigIdentityDecision`: no `ConfigIdentityDecision` in the root
crates/am-config/tests/ignore_line.rs:11:17: error[E0432]: unresolved imports `am_config::add_ignore_line`, `am_config::lacks_ignore_line`
crates/am-config/tests/writer_recent_roots.rs:44:10: error[E0599]: no method named `with_recent_roots` found for struct `ConfigWriter` in the current scope: method not found in `ConfigWriter`
crates/am-server/tests/pre_open.rs:48:32: error[E0432]: unresolved imports `am_api::ProjectActionDto`, `am_api::ProjectIgnoreDto`
crates/am-server/tests/pre_open.rs:731:64: error[E0599]: no variant, associated function, or constant named `DecisionChanged` found for enum `CreateRefusalKind` in the current scope
crates/am-store/tests/config_history_decided.rs:107:14: error[E0599]: no method named `begin_decided_intent` found for struct `StoreConfigHistory` in the current scope
error: could not compile `am-app` (test "open_decisions") due to 2 previous errors
error: could not compile `am-config` (test "identity_decide") due to 8 previous errors
error: could not compile `am-config` (test "ignore_line") due to 1 previous error
error: could not compile `am-config` (test "writer_recent_roots") due to 1 previous error
error: could not compile `am-server` (test "pre_open") due to 6 previous errors
error: could not compile `am-store` (test "config_history_decided") due to 3 previous errors
```

`cargo nextest run --no-fail-fast -p am-server -p am-app --test route_table --test serve_project`:

```text
        FAIL [   0.014s] ( 9/22) am-server::route_table the_table_holds_exactly_the_shipped_routes
        FAIL [   4.602s] (13/22) am-app::serve_project a_copy_stays_closed_naming_both_folders_and_a_move_opens
        FAIL [   4.955s] (17/22) am-app::serve_project another_macs_marker_opens_only_after_take_over_on_a_terminal
        FAIL [   4.996s] (20/22) am-app::serve_project serve_keeps_a_project_with_a_newer_database_closed_and_says_why
     Summary [   5.139s] 22 tests run: 18 passed, 4 failed, 0 skipped
```

`AM_E2E_CHANNEL=chrome npx playwright test decisions`: all 12 fail. The nine whose project is held: `agentic serve exited (1)`. The other three, on a built UI:

```text
  ✘  1 [local-chrome] › e2e/decisions.spec.ts:327:3 › what cannot be settled here › shows its words and no button (7.6s)
  ✘  2 [local-chrome] › e2e/decisions.spec.ts:343:3 › a project in git › Add to .gitignore appends the one line (21.3s)
  ✘  3 [local-chrome] › e2e/decisions.spec.ts:353:3 › a project in git › Not now writes nothing (21.3s)
    Error: expect(locator).toBeVisible() failed
  3 failed
```

Two more, each written and run before the code it tests. `cargo nextest run -p am-app --test served_recent_roots` (DR-058, before the open project's loads and writers were told the other roots):

```text
        FAIL [   0.892s] (1/1) am-app::served_recent_roots a_reload_that_links_another_opened_projects_folder_is_refused
    the Reload would take the folder in
```

`npx vitest run src/decision` (before `web/src/decision/*.tsx`): 17 of 18 fail; the one that passes asserts that nothing is offered.

```text
     × another Mac: names it and offers its actions 18ms
     × keeps the project closed on Return and Escape, and asks the server nothing 2ms
     × sends what was shown twice, the second time with the token, and opens the project 2ms
     × says when what was shown changed, and shows the reason as it is now 1ms
     × says when nothing changed, and opens the project once nothing holds it 1ms
     × is added with one click 6ms
```

Red run for review round 1's findings, before their fixes (`cargo nextest run -p am-app --test open_decisions --test runtime_open`, `npx vitest run src/decision`):

```text
FAIL am-app::open_decisions a_flag_on_the_command_line_leaves_the_page_the_first_reason
FAIL am-app::open_decisions a_marker_that_is_a_link_is_replaced_and_its_target_kept
FAIL am-app::open_decisions a_waiting_decision_is_never_applied_by_a_look_or_a_refusal
FAIL am-app::open_decisions keep_takes_no_other_hand_edit_in
FAIL am-app::runtime_open a_decision_with_a_legacy_folder_is_audited_before_company_yaml
FAIL am-app::runtime_open an_unverified_legacy_copy_is_refused_and_the_old_folder_is_untouched
Summary 54 tests run: 48 passed, 6 failed
× sends what the confirmation was opened on, when the page moved on behind it
Tests 1 failed | 18 passed (19)
```

Red run for review round 2's findings, before their fixes (the fail point was added first, as the test's hook):

```text
FAIL am-app::open_decisions a_folder_in_the_markers_place_is_held_with_words
FAIL am-app::open_decisions a_second_try_at_a_new_project_leaves_one_record_of_the_folder
Summary 23 tests run: 21 passed, 2 failed
× says on the page and in the confirmation that an earlier decision waits
Tests 1 failed | 19 passed (20)
```

### Test changes after the red run

- `config_history_decided.rs`: its helper leaves out the store's own `store.migrated` entry; it had counted it.
- `ignore_line.rs`: the line under test is `.open-marker`, because `xtask runtime-paths` refuses the real name outside am-domain; the function takes any line.
- `App.test.tsx` expects the Org page's new read of `/api/v1/project/ignore`; `wizard.test.tsx`'s status gains `decision: null`.
- `open_decisions.rs`: Keep with a comment added by hand beside the id expects one History entry, not two (review round 1).
- `route_table.rs`: `/api/v1/project/ignore` joins the paths that a read and a change share.
- Three am-e2e trust test helpers pass `Vec::new()` for the appliers' new `recent_roots`.

## Plan Change Log

- DR-058: `updater` and `import_apply::applier` take the other projects' roots; the Reload check and the first load read them from this Mac's records at each look (`snapshot_of_files_beside`). The seat sheet's editor, the Proposal and import appliers and the config updater write with them. The run path passed them already (`cli::project_load_options`). The Accounts migrate's writer is left as it was: it changes no folder link.
- 5.16's page for a folder that holds no company and a held project's words share the one title EXPERIENCE gives, "This project cannot be opened."

- KEEP (round 1): when `company.yaml` holds other hand edits beside the id, the id is written and audited with no History entry, so those edits wait for a Reload.
- CANNOT (round 1): also an old runtime folder whose copy could not be verified. The try itself writes the root record and the move's journal first (AD-32's order); nothing of the old folder is touched, and the next start tries again. Round 2 adds a folder in the open marker's place.
- BOTH (round 1): Check again and a refused decision never apply a decision that waits; when what it waited for is gone it is dropped and its reason is asked again.
- Legacy folder and another Mac's marker (round 1): the store that takes the audit entry is itself in the old folder, so the move out, which any start does, comes before the entry; the marker, which the decision changes, after it.

## Review Triage Log

### 2026-12-28 — Review pass (round 1)
- verdicts: 11 findings — high 0, medium 5, low 6, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` Keep this project's state took other hand edits in as if reloaded — no History entry is written then, and the intent goes before the file changes, so no crash completes it. New test, seen failing.
  - `[medium]` `[patch]` Check again, or a refused decision, carried out a decision that waited — a look only reads whether it is still asked. New test, seen failing.
  - `[medium]` `[patch]` an unverified copy of an old runtime folder ended the app — it is held with its words. Test extended, seen failing.
  - `[medium]` `[patch]` with an old runtime folder the decision's entry came last — it is now the first write once the store is open. The root record and the move still precede it (see the Change Log). New test, seen failing.
  - `[medium]` `[patch]` the marker was written through a link — what stands there is replaced by a new file. New test, seen failing.
  - `[low]` `[patch]` Add to .gitignore answered success when the file had become a link, and a second click could fail — one lock, the error in words, already listed is fine. New Playwright test.
  - `[low]` `[patch]` the `.gitignore` entry said "added" before the write — it says "add", what was decided.
  - `[low]` `[patch]` an open confirmation applied to a reason that changed behind it — it sends the reason it was opened on, which the server refuses. New vitest test, seen failing.
  - `[low]` `[patch]` `--confirm-move` with another Mac's marker showed the wrong first reason — the page starts from the first reason. New test, seen failing.
  - `[low]` `[reject]` import, Proposal and update writers read the other projects' roots once, at open — a project first opened on this Mac meanwhile is caught by the Reload check and at run start, which read them each time.
  - `[low]` `[patch]` two tests claimed more than they proved — the pre-open test also checks that the runtime folder stays byte-identical and that the server has no child process; the copy's History read must answer 200.

### 2026-12-28 — Review pass (round 2)
- verdicts: 3 findings — high 0, medium 1, low 2, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` a Treat as new project that stopped between the new root record and the old one's removal, tried again, left a second record of the folder; the next start asked about it, and Keep would have opened an empty project — every other record of the folder goes. New fail point and test, seen failing.
  - `[low]` `[patch]` with an earlier decision waiting, the confirmation said nothing else changes — `waiting` in the status; the page and the confirmation name it. New vitest test, seen failing.
  - `[low]` `[patch]` a folder in the open marker's place failed only after the audit entry — it is held with words before any write. New test, seen failing.

### 2026-12-29 — Review pass (verify-only on round 2's fixes)
- verdicts: 2 findings — high 0, medium 1, low 1, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` `shown` left out the waiting decision, so a yes given on "Treat as new project is carried out too" was still accepted after that decision was dropped — `shown` covers it. New test `what_was_shown_changes_when_the_waiting_decision_goes`, seen failing (24 run, 1 failed).
  - `[low]` `[reject]` after a stop inside Treat as new project, the page asks about the older record because ids sort by time; an old id minted on a Mac whose clock ran ahead would sort last — needs a crash in a window of a few file writes and a skewed clock on another Mac; nothing is deleted then either.

## Auto Run Result

- **Change:** `agentic serve` stays up when a project cannot open and shows one page per reason with its decisions; after an open it offers Add to .gitignore. DR-036 and DR-058 are done in code.
- **Files:** `am-app` (`runtime.rs`, `runtime/decide.rs`, `runtime/pre_open.rs`, `opener.rs`, `serve.rs`, the writers' `recent_roots`) the held state and the decisions; `am-config` (`writer/identity.rs`, `ignore.rs`) the two file writes; `am-domain`, `am-store` `begin_decided_intent`; `am-server` (`decide.rs`, `routes.rs`, `wizard.rs`) and `am-api` the routes and DTOs; `web/src/decision` the pages.
- **Review:** round 1 patched 10 (5 medium, 5 low) and rejected 1 low; round 2 patched 3 (1 medium, 2 low); verify-only patched 1 medium and rejected 1 low.
- **Follow-up review:** `false`: round 2 was the follow-up pass, and it patched no high.
- **Checked:** the PR names the runs.
- **Residual risk:** the verify-only fix (one line, with its test) was not reviewed again; with an old in-project runtime folder, its move out precedes the decision's audit entry.

## Design Notes

- **Intent with its audit entry.** AD-32 wants a new project's audit "in the transaction holding the edit's intent row". Today a write's notes are written only at commit, after the file. `begin_decided_intent` writes them with the intent row and never again, so the entry stands before any effect on disk. The default refuses, as the port's other late methods do.
- **Root record between audit and file.** `decide_identity` takes a callback run after the intent commits and before `company.yaml` is written; am-app records the root there. A crash after it leaves the root indexed under the new id with the old id in the file: the id-changed page, where Keep finishes it.
- **Two decisions.** A folder may be a copy and carry another Mac's marker. The first approval stays in the opener's memory with its reason and sha256; the open applies every approval at once.
- **The old record.** After Treat as new project on an id-changed folder the old runtime folder keeps everything but its claim on this root (its root record), or the next open would find two.
- **Legacy folder.** Treat as new project is refused in words while the folder holds an old in-project runtime folder: its state would otherwise move into the "new" project.
- **Changed, and nothing in the way.** The decision is refused; the page then shows what a fresh look finds, which can be the open project (what a restart would do).
- **History of `.gitignore`.** Audit only: it is not a config file, so an entry in Settings › History would offer an Undo the writer refuses.

## Verification

**Commands:**
- `cargo nextest run -p am-config -p am-store -p am-server -p am-app` -- expected: green
- `npx vitest run`, `npx tsc --noEmit`, `npx playwright test decisions.spec.ts wizard.spec.ts` in `web/` -- expected: green
- `just check` (git's pre-commit) -- expected: green

## Finishes

- finished 2026-12-28T18:48:54Z, source 813a03ee3ffc
