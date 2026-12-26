---
title: 'Change, confirm and migrate Accounts on the card (5.5b)'
type: feature
ticket: 22
created: '2026-12-26'
status: built
baseline_revision: '65be8dd'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick, quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: [oversized]
deferred:
  - summary: >-
      Migrate does not advance the approved set when the old Accounts file was
      edited by hand, or held a secret-looking value, at or after the last
      approval, so the project may be held once more for something already
      confirmed.
    evidence: |-
      Read, not reproduced: `follow` writes a new version only when the
      intent's `tracked_before_sha256` equals the approved hash, which covers
      the old file's bytes; the hold and `no_outside_change` ignore that file.
      It fails safe: a Reload settles it.
    location: >-
      crates/am-store/src/grant_set.rs `follow`
    severity: low
source_seal: df3c561011bbe08ec52825611b133d03647edcd0fb784d83137bfaaf64ef630b
---

<intent-contract>

## Intent

**Problem:** Changing an Account's provider or address, confirming one for the first time and moving a project's old `models/accounts.yaml` to this Mac still need the terminal, and `migrate` cannot run while `agentic serve` holds the project. A keyless loopback Account is classed as off this Mac (DR-400).

**Approach:** The Account card gains Change…, Confirm… and Migrate, by the CLI's own rules and code, behind the UI class, the typed id, an explicit yes and a confirm token bound to what was shown. The CLI loses `migrate` and every `change` form but `--new-key`. The widening classifier is given the confirmed keyless loopback Accounts.

## Boundaries & Constraints

**Always:**
- AD-15 *Change*, *New-key check*, *Migrate*, *Migrate while the project is open*, *Retirement*; AD-16's rule for a project that still holds the old file. Every write is by `Actor::Human`, through the existing writers, with the records the CLI wrote.
- The first call writes nothing, makes no Keychain call and sends nothing. The second repeats the request with the token, the typed id(s), `yes` and the key; anything that differs refuses.
- No path of an address change, a keyless confirmation, a migrate or a rollback touches the Keychain; no path reads an old key. The migrate code is given no `SecretStore`.
- `user.lock` is held only for the fresh re-read and the user-store writes, never while a person is asked, during the key check, or while waiting for the project's writer.
- Migrate acts on the open project only, through serve's own store; a body field that names a project is refused.
- `agentic validate`, a run, the pin check and every other loader still refuse a project with the old file. Only the hold, Reload and the org read that draws the shell look past it, and it holds the project.
- Settlement of an interrupted write stays exactly as it is (DR-460); it is pinned by a test and goes to the owner. (Answered 2026-12-26: it still settles as it did, and now says so; see the Plan Change Log.)

**Never:** a new crate or dependency; a second store or lock on the open project; an edit of the register, tickets, architecture or UX; a real key, the Keychain or `golden-local`; department words in `crates/` or `web/src`; a widening kind that is not written already.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Address change | same provider, new address, live record | old and new side by side, the uses and the projects not checked; key state kept; `account_changed`, `typed_id_yes`; no Keychain call, no request | an unreachable project never refuses |
| Provider change | another provider, new key | key checked at the new host, then `account_removed` (`provider_change`), delete, set (never get), `account_key_set`, file + `account_added` with `key_check` | 401/403: nothing written, old key and record stay |
| First confirmation | no live record | card state `not-confirmed`, Confirm…; sends nothing until confirmed with a new key | Replace key refuses, naming Confirm… |
| Keyless loopback confirmation | `noKey`, loopback `openai-compatible` | no key asked, no Keychain call | refused for a remote endpoint |
| Other check failure | 500, unreachable | saved, "couldn't check this key" | skipping is offered only before the check and sends nothing |
| Interrupted change | cut after the old record ended | card says unfinished; doing it again finishes it at the same destination | no key used meanwhile |
| Migrate, project open | old file, no clash | entries moved, backup + manifest written, file removed, project stays open, snapshot adopted, hold checked again; no Keychain call | a second run finishes a crash |
| Id clash | this Mac holds the id elsewhere | nothing written; both destinations given, a new id asked for | a bad, reserved or used new id refuses |
| Migrate with another widening | old file + widening | after the migrate the widening still holds | Reload confirms it |
| Rollback | file absent, backup fits | file re-created byte for byte after `rollback` and yes | changed or missing backup refuses |
| Changed since shown | file, record, uses, renamed file or backup differ | nothing written | "start again" |
| Bad confirm | wrong id, no yes, no token, CLI token, Assistant patch | nothing written, no Keychain call | 4xx in words |
| Old file present | open, Reload | held in words that name Migrate; Reload not refused for the file, never takes it in | no confirmation lifts it |
| DR-400 | keyless loopback, confirmed / not | classed on this Mac / off this Mac | anything unreadable: off |

</intent-contract>

## Code Map

- `crates/am-app/src/accounts/change.rs` -- the CLI change; `target`, `read_again`, `replace_entry` are shared already
- `crates/am-app/src/accounts/replace_key.rs` -- the pattern for a card change (plan, binding, check, commit)
- `crates/am-app/src/accounts/migrate.rs` -- the CLI migrate over `OpenedUnchanged`
- `crates/am-app/src/accounts/card.rs`, `accounts.rs`, `key_use.rs` -- desk and cards; CLI words; refusals that name commands
- `crates/am-app/src/grant_hold.rs` -- `View::look`, `hold_now`, `preview`, both `held_widenings_with` calls, `last_owners`
- `crates/am-config/src/widening.rs` -- `Patch`, `local`, `off_mac`; `writer.rs` / `writer/guard.rs` -- `apply_migration`, `restore_legacy_accounts`, `Patch::plain()`
- `crates/am-app/src/serve.rs`, `config_edit.rs` -- desk wiring; how to build a writer over serve's store
- `crates/am-server/src/{accounts,routes,lib}.rs`, `crates/am-api/src` -- confirm-token flow, routes, DTOs
- `web/src/accounts/*`, `web/src/pages/AccountsPage.tsx`, `web/e2e/{server.ts,replace-key.spec.ts}` -- dialogs, page, e2e rig
- `crates/am-app/tests/support/account_desk.rs` -- drives the desk for the old CLI words

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-app/tests/support/account_desk.rs` -- drive the desk for `change` (all forms but `--new-key`) and `migrate`, so the old suites keep testing the same rules -- the rules did not change, their door did
- [x] `crates/am-app/tests/{accounts_card,accounts_change,accounts_migrate,accounts_keyless,retired_account_words}.rs` -- the matrix rows; adapt only assertions about the terminal, usage, `--dry-run` or MCP-children refusals, and list each one under Implementation Notes
- [x] `crates/am-server/tests/{accounts_api,route_table}.rs` -- both routes, the refused confirms, `deny_unknown_fields`
- [x] `crates/am-config/tests/widening_accounts.rs`, `crates/am-app/tests/held_widenings*.rs` -- DR-400 both ways, and a loopback Account that moves off this Mac
- [x] `crates/am-e2e/tests/trust/{widening_hold_legacy_accounts,rule_12_account_card}.rs` -- AD-16's hold; no canary leaks from the new routes
- [x] `web/e2e/{change-account,migrate-accounts}.spec.ts`, `web/src/pages/AccountsPage.test.tsx` -- the ticket's Playwright rows, keyboard only, axe in light and dark
- [x] `crates/am-config/src` -- classifier input (Design Notes 3); reword retired commands
- [x] `crates/am-api/src`, `crates/am-server/src` -- bodies, DTOs, desk methods, two routes; `cargo xtask gen-types`
- [x] `crates/am-app/src/accounts/{change_card,migrate}.rs` + `change.rs`, `card.rs`, `accounts.rs`, `replace_key.rs`, `key_use.rs` -- the flows, card states, CLI retirement, words
- [x] `crates/am-app/src/{grant_hold,serve,config_edit,proposal_apply}.rs` -- old-file hold, classifier input, wiring
- [x] `web/src/accounts`, `web/src/pages/AccountsPage.tsx`, `web/e2e/server.ts` -- dialogs and seeds; only additions in `calls.ts` (story 5.27 edits it too)

**Acceptance Criteria:**
- Given the shipped CLI, when `accounts migrate` or any `accounts change` form but `--new-key` is given, then it exits as `accounts add` does, names the card and repeats nothing typed; `--new-key`, `list`, `test`, `probe` and `chips` work.
- Given every string the CLI and API can print, when scanned, then no retired Account command is named.
- Given an enabled MCP server or rendering Source, when any of these actions is made on the card, then it is not refused for that.

## Implementation Notes

### Deviation (tester, 2026-12-26)

An early draft of one test ran `accounts list` once through the real binary with a temporary HOME. That verb asks the Keychain for entry names (no value is read). The draft was removed; no committed test does it.

### Red run (tester, 2026-12-26)

All from the worktree root, with `CARGO_TARGET_DIR=~/cargo-target/s522`, no file under a `src/` folder changed.

1. `cargo check --tests --keep-going -p am-app -p am-server -p am-config -p am-e2e` → exit 101. Every error names an API this story adds; the first ones:

```
error[E0432]: unresolved imports `am_server::ChangeAsk`, `am_server::ChangeKey`, `am_server::MigrateAsk`
error[E0432]: unresolved imports `am_api::MigrateEntryDto`, `am_api::MigrateOfferDto`
error[E0407]: method `plan_change` is not a member of trait `AccountsDesk`
error[E0407]: method `change` is not a member of trait `AccountsDesk`
error[E0407]: method `plan_migrate` is not a member of trait `AccountsDesk`
error[E0407]: method `migrate` is not a member of trait `AccountsDesk`
error[E0560]: struct `ProjectReads` has no field named `project_id`
error[E0560]: struct `ProjectReads` has no field named `store`
error[E0560]: struct `ProjectReads` has no field named `after_migrate`
error[E0609]: no field `migrate` on type `AccountsDto`
error[E0609]: no field `can_change` on type `&AccountCardDto`
error[E0609]: no field `base_url` on type `&AccountCardDto`
error[E0599]: no variant, associated function, or constant named `Clash` found for enum `AccountRefusalKind` in the current scope
error[E0599]: no method named `with_local_accounts` found for struct `Patch` in the current scope
error[E0425]: cannot find function `local_accounts` in module `am_app::key_use`
error: could not compile `am-app` (test "accounts_card") due to 66 previous errors
error: could not compile `am-server` (test "accounts_api") due to 11 previous errors
error: could not compile `am-config` (test "widening_accounts") due to 1 previous error
error: could not compile `am-e2e` (test "widening_hold_legacy_accounts") due to 12 previous errors
error: could not compile `am-e2e` (test "rule_12_account_card") due to 12 previous errors
```

The other test binaries that use `support/account_desk.rs` or `support/account_card.rs` fail to compile for the same names. None of these has run yet: borrow-check and assertion mistakes in them can only show once the API exists.

2. `cargo nextest run -p am-app --test retired_account_words --test usage_never_echoes --no-fail-fast` → 9 run, 4 passed, 5 failed:

```
FAIL am-app::retired_account_words no_shipped_text_sends_a_person_to_a_retired_verb
  shipped text names a retired verb:
  am-store/src/user.rs (about line 410): accounts migrate
FAIL am-app::retired_account_words no_usage_text_offers_the_retired_verbs
  ["accounts"] names `accounts migrate`: usage: agentic accounts change <id> [--provider ...
FAIL am-app::retired_account_words the_retired_verbs_name_the_card_and_repeat_nothing
FAIL am-app::retired_account_words the_retired_verbs_read_nothing
  left: Some(1)  right: Some(2)
FAIL am-app::retired_account_words the_verbs_that_are_left_still_answer
```

3. `cargo nextest run -p am-e2e --test cli_validate --no-fail-fast` → 17 run, 1 failed: `the_legacy_accounts_fixture_fails_with_the_migrate_fix` (the fix still says `agentic accounts migrate --project ...`).
4. `cargo nextest run -p am-server --test route_table --no-fail-fast` → 4 run, 1 failed: `the_table_holds_exactly_the_shipped_routes` (`left == right` failed: no change or migrate route).
5. `cargo nextest run -p am-config --test user_accounts --test writer --test accounts_migration --no-fail-fast` → 76 run, 5 failed: `an_old_project_accounts_file_is_an_error_with_the_migrate_fix`, `the_secret_ref_fix_never_tells_a_keyed_account_to_drop_the_line`, `undo_or_restore_that_moves_an_account_is_refused_naming_change`, `an_undo_or_restore_that_adds_or_removes_a_secret_ref_is_refused`, `undo_and_restore_of_a_removal_are_refused_naming_rollback` (each still names the retired command).
6. In `web/`: `AM_E2E_CHANNEL=chrome npx --no-install playwright test change-account migrate-accounts` (UI and `agentic-e2e` built from the unchanged source) → 7 failed:

```
change-account.spec.ts (4 tests)
  waiting for getByRole('list', { name: 'Accounts' })...getByRole('button', { name: 'Change…' })
  Error: element(s) not found
migrate-accounts.spec.ts (3 tests)
  waiting for locator('[data-slot=\'company-name\']')
  Error: element(s) not found
  page: alert "The teams cannot be shown": the project's config cannot be read run `agentic validate` ...
```

**Found by 6:** while the project holds the old file, the whole shell is replaced by that alert, so Models & Costs, and with it Migrate…, cannot be reached. The org read must stand the old file, as the hold does.

Not run: `accounts_tty` (it uses a real, temporary keychain file; three calls changed to `--new-key`; it compiles) and `web/src/pages/AccountsPage.test.tsx`.

### Red run after story 5.27 merged (2026-12-26)

The branch started at e67f113 and was fast-forwarded to 65be8dd (stories 5.27 and docs #291) before any commit. `calls.ts` was the one file both changed: it was restored with `git restore`, and this story's hunks were made again with Edit. Story 5.27's rule (a dialog closed while its token is renewed sends nothing) also binds the two new dialogs, so Change and Migrate were added to the matrix of `web/src/accounts/dialogs.test.tsx` before the dialogs were changed. `npx --no-install vitest run src/accounts/dialogs.test.tsx`:

```
TypeError: Cannot read properties of undefined (reading 'aborted')
 ❯ ask src/accounts/calls.ts:59:14
 ❯ src/accounts/MigrateDialog.tsx:68:22
 Test Files  1 failed (1)
      Tests  72 failed | 48 passed (120)
```

With `useClosed` in both dialogs, all 418 web unit tests pass.

### Red run of review round 2 (2026-12-26, tests first, before the src edits)

`cargo nextest run --no-fail-fast -p am-e2e --test widening_reload_source_accounts` → 5 run, 4 passed, 1 failed; `npx --no-install vitest run src/pages/AccountsPage.test.tsx` → 49 passed, 1 failed:

```
FAIL a_folder_seat_that_left_a_local_account_still_in_use_is_said_to_leave_this_mac
  widening_reload_source_accounts.rs:200: ["Lets seat alpha call the Account cloud.", "Adds the Account cloud (anthropic) to this Mac: calls can go to it.", "Records that this project's calls to the Account cloud go to anthropic ..."]
FAIL goes on without a new id once the server says there is no clash any more
  AssertionError: expected { …(2) } to deeply equal { renames: [], rollback: false }
```

### Red run of the owner's answer to DR-460 (2026-12-26, tests first, before the src edits)

The owner: the next Account command finishes a terminal confirmation cut in its last write, not silently: it prints "Finished the key replacement for <Account> that you confirmed in the terminal at <time>" and records a History entry. The test that pinned the silence is replaced. `cargo nextest run -p am-app --test accounts_change -E 'test(cut) | test(forget)'` → 3 run, 1 passed (a write cut on the card is not said to be the terminal's), 2 failed:

```
FAIL a_confirmation_cut_in_its_last_write_is_finished_and_said_by_the_next_lock
  accounts_change.rs:2744: another Account's command: Finished the key replacement for spare that you confirmed in the terminal at 10:56 on 26 Dec 2026: agentic: completed the interrupted write of accounts.yaml (History entry 01a2b0d0-...)  left: 0 right: 1
FAIL projects_forget_says_that_it_finished_a_cut_confirmation
  accounts_change.rs:2789: Finished the key replacement for spare ...: agentic: completed the interrupted write of accounts.yaml (History entry 01a2b0d0-...)  left: 0 right: 1
```

### Left for the builder

- `web/src/pages/AccountsPage.test.tsx` is under `web/src/`, which the tester may not touch: its rows are not written. Its `card()` fixture will need `baseUrl` and `canChange`, its page fixture `migrate`.
- DR-400 at the hold is tested in `crates/am-config/tests/widening_accounts.rs` through `held_widenings_with`; `held_widenings.rs` is unchanged.

### Contract the tests pin beyond the plan

- `MigrateEntryDto`: `new_id: Option<String>` (null when not renamed), `outcome: String`. `AccountsDto.migrate: Option<am_api::MigrateOfferDto { words: String, rollback: bool }>`.
- The desk honours the test hooks `fail_writer_at` and `before_backup_check` for the open project's root.
- An unfinished change is `not-confirmed` with `Confirm…`; a not confirmed card has `canChange: false`. `Confirm…` stands where refusals named `agentic accounts change <id>`.
- am-config's words name the Account card in Models & Costs; undo or restore of the old file's removal names "Put the old file back…". A clash refusal says "new id" and never `--as`. A refused `--no-key` confirmation says "no key".
- Shipped text may write `accounts change` only as `accounts change <id> --new-key`; "accounts change takes one Account id beside --new-key" and "`agentic accounts change` runs only in ..." need new words.
- Web: dialog "Change <id>"; Provider and Server URL, then Continue; fields "New key", "Type <id> to confirm", "Type yes to change it"; buttons Change, Confirm, Migrate, "Put it back"; a clash asks "New id for <id>", then Continue; focus returns to the button that opened the dialog. Confirm… opens at the sentence.

### Older assertions adapted

- `am-app/tests/support/account_desk.rs`: `change` and `migrate` words go through the desk; `--dry-run` is the first call alone.
- `accounts_migrate.rs`: `dry_run_lists_every_outcome…` → `the_first_call_lists_every_outcome_and_writes_nothing`; `dry_run_takes_no_lock` → `the_first_call_takes_no_user_lock`; `migrate_usage_errors_exit_two` → `the_migrate_command_is_gone_in_every_form`; `piped_stdin…` → `the_binary_moves_no_old_file`; `a_held_or_risky_project…` → `an_enabled_mcp_server_does_not_refuse_the_migrate` and `an_outside_change_is_refused_naming_the_file`; `a_loopback_http_mcp_server_refuses_migrate` → `an_enabled_http_mcp_server_does_not_refuse_the_migrate`; `migrate_and_rollback_need_a_terminal` removed; words of `an_unconfirmed_account_is_listed…`, `as_renames…`, `a_clash_refuses…`; exit code dropped from `a_second_run_finds_nothing_to_move`; `--as` passed in `no_key_is_read_stored_or_shown_by_migrate`; `a_dry_run_never_prints_a_key_looking…` no longer needs the other entries listed.
- `accounts_change.rs`: refusals name `Confirm…` or the card; `change_is_in_the_usage_and_takes_no_force` → `only_new_key_is_in_the_usage_and_takes_no_force`; the MCP refusals and the pipe test are on `--new-key`, and the card's change is allowed with an MCP server; `every_form_of_a_loopback_http_mcp_server_refuses_change` → `…_refuses_new_key`.
- `accounts_keyless.rs`: words; `a_keyless_change_runs_only_on_a_terminal…` → `a_keyless_change_needs_the_typed_name_and_a_yes` (pipe part and `Kit::piped` removed).
- `accounts_remove.rs`, `accounts_errors.rs`, `accounts_cli.rs` (`usage_names_the_three_providers…` → `usage_names_no_retired_verb_or_flag`), `user_accounts.rs`, `usage_never_echoes.rs` (three known-option rows removed), `accounts_tty.rs` (`--provider openai` → `--new-key`), `retired_account_words.rs`: retired words, usage and flags.
- `am-config/tests/writer.rs`, `user_accounts.rs`, `accounts_migration.rs`; `am-e2e/tests/cli_validate.rs`, `trust/widening_account_key_replace.rs`: words only. `trust/rule_12_account_card.rs`, `trust/rule_12_account_key_replace.rs` and `accounts_card.rs`: `ProjectReads` built by a helper.

### Builder notes (2026-12-26)

**Test bodies corrected** (each could not build under `-D warnings`, or contradicted the matrix or the app's sign-in):

1. `am-app/tests/support/account_desk.rs`, `am-e2e/tests/trust/support/account_card.rs`: `project_id.clone()` of a `Copy` type (clippy).
2. `accounts_card.rs`, the provider change: a lock guard is no longer held across an await (clippy); same assertion.
3. `accounts_card.rs`, `a_migrate_planned_on_an_older_state_is_refused`: the "renamed file" row makes a clash first, as the Plan Change Log says.
4. `accounts_remove.rs`, `the_usage_lines_are_aligned`: 7 → 5 usage lines, two forms being gone.
5. `accounts_migrate.rs`, `a_key_looking_value_in_the_old_file_is_never_echoed`: the first call refuses such a file, so its code is not 0; that the entry is named and the value never shown stands.
6. `widening_account_key_replace.rs`, `no_account_without_a_live_confirmation_gets_a_new_key`: the card is read after "no Keychain call" is asserted, because the page reads the masked key of the other, confirmed Account.
7. `migrate-accounts.spec.ts`, "a page loaded again…": the page is left and opened again instead of `page.reload()`. A tab reload signs out (story 3.2) and the rig has one single-use pairing code, so the test could never reach the page.

**Choices the plan does not spell out**

- A provider change also records `key_for_base_url` on its `account_removed` note (additive), so one cut before the key was set can say where it was going.
- The hold's and pin check's classifier input never waits for `user.lock`: a write in flight counts as off this Mac. Waiting blocked the async runtime (`rule_09_key_use_off_worker` caught it).
- An Account whose live record stands while the Accounts file has an outside edit keeps its earlier card (Replace key…, state "Not known"), and its words now name Reload; Confirm… is for an Account with no live record or another destination.
- An unfinished removal of a keyless Account on this Mac offers Confirm… beside Finish removing.
- Confirm… has a "This server needs no key" box for an OpenAI-compatible server on this Mac, off at first.
- After Migrate, Put it back and Confirm the button that opened the dialog is gone, so focus goes to Add Account.

**Review round 1, after the patches**

- Older assertion changed after the src edit: in `widening_account_key_replace.rs`, `no_account_without_a_live_confirmation_gets_a_new_key`, row "a write cut short", the card keeps its earlier state (its record is live) instead of Confirm…; that Confirm… answers "already confirmed" there is asserted too. The refusal to replace the key is asserted as before.
- The banner test's set-up writes the seat with the app first, because Migrate waits only for files with a History entry.
- During a cut write, Replace key… still answers "was interrupted" (story 5.21, unchanged); Change… on another Account settles it, as tested for a keyed and a keyless one.
- `after_migrate` also runs after a refusal that wrote nothing; it only checks the hold again.

**Hook refusal.** A read-only outline of `accounts_card.rs` (a pipe with a `sed` line range) was refused: "PreToolUse:Bash hook error: [command hook 1]: Blocked: the hook cannot tell whether this command makes a git commit: it runs the script /change/,$p, which the hook cannot find. Run git commit yourself, in plain form and alone, and run a script only when it is the main checkout's committed copy or names no git commit. Command refused." The step was dropped.

### Red run of review round 1

2026-12-26, tests written first, no `src/` change. All compiled: the shared writer is made inside the two test helpers, so its test fails by itself and not on a new field. `CARGO_TARGET_DIR=~/cargo-target/s522 cargo nextest run --no-fail-fast -p am-app -p am-e2e -E 'test(a_cut_write_of_another) | test(the_banner_) | test(leave_a_save_under_way) | test(fails_after_its_write) | test(planned_on_another_manifest) | test(a_folder_seat_that_left) | test(account_that_moved_holds)'`: 10 run, 3 passed (the older moved-Account tests), 7 failed.

```
the_banner_offers_reload_beside_the_old_file: accounts_card.rs:2710
  assertion `left == right` failed: models/accounts.yaml does not load. Nothing was changed in the app.
    left: "invalid"   right: "clean"
the_banner_names_this_macs_accounts_file_beside_the_old_file: accounts_card.rs:2761
  assertion `left == right` failed: models/accounts.yaml does not load. Nothing was changed in the app.
    left: "invalid"   right: "changed"
a_cut_write_of_another_account_leaves_a_confirmed_one_its_change: accounts_card.rs:2329
  assertion `left == right` failed: cloud
    left: ("not-confirmed", false)   right: ("unknown", true)
a_migrate_and_a_rollback_leave_a_save_under_way_alone: accounts_card.rs:2777
  after the migrate
a_folder_seat_that_left_a_removed_local_account_is_said_to_leave_this_mac: widening_reload_source_accounts.rs:173
  ["Lets seat alpha call the Account cloud.", "Adds the Account cloud (anthropic) to this Mac: calls can go to it.", "Records that this project's calls to the Account cloud go to anthropic at https://api.anthropic.com:443: runs of this project then call it there, and read its key."]
a_migrate_that_fails_after_its_write_still_has_the_hold_checked: accounts_card.rs:2804
  assertion `left == right` failed: there before: true
    left: 0   right: 1
a_rollback_planned_on_another_manifest_is_refused: accounts_card.rs:2829
  the manifest changed: AccountDoneDto { …, words: "Put models/accounts.yaml back in …" }
```

The words on `noKey` (the API and server docs) change no behaviour and have no test.

Two test corrections after the `src/` change:

- `the_banner_offers_reload_beside_the_old_file`: Migrate waits for a Reload only of a file with a History entry, so the test now has the app write the seat first, before the old file is there. Its assertions stay.
- `no_account_without_a_live_confirmation_gets_a_new_key` (its card assertion is this story's own), row "a write cut short": the cut write is of that same Account, whose record is still live until the write is settled. Confirm… answers "already confirmed" there too, which the test now shows, so by the review's rule its card is the earlier one (state "unknown", Replace key…, Change…). The refusal of the key replacement is asserted as before.

Replace key… on a confirmed Account still refuses while another write is cut (story 5.21, unchanged); what settles the write is Change….

### Probes before planning (2026-12-26, no `src/` change)

`CARGO_TARGET_DIR=~/cargo-target/s522 cargo nextest run -p am-app -p am-e2e --no-fail-fast -E 'test(a_confirmation_cut_in_its_last_write) or binary(widening_hold_legacy_accounts)'`: 4 run, 2 passed, 2 failed.

- DR-460: `a_confirmation_cut_in_its_last_write_is_settled_by_the_next_lock` passes on today's code: another Account's command settles the cut confirmation, says nothing of it, and the Account is then callable.
- AD-16's old-file rule does not hold today. Opening is held, but as "The project's config has errors, so nothing runs until they are fixed: models/accounts.yaml:1 …", naming the retired command; Reload answers 422 `config-invalid`, "Refused: the config on disk has errors, so nothing was taken in". `another_widening_holds_once_the_file_is_gone` passes already.

## Plan Change Log

### 2026-12-26, before any `src/` change (planner)

- **Finding (red run, item 6):** with the old file present `GET /api/v1/org` fails, and the shell shows only an alert, so Migrate… cannot be reached. AD-16 says such a project opens held "so that the UI can migrate it". **Amended:** the contract's list of readers that look past the file now names the org read (`crates/am-app/src/org.rs`). It only displays; every start, the pin check, the seat editor and `validate` still refuse. Any other error in the config still fails the org read.
- **Tests to correct once they compile:** in `a_migrate_planned_on_an_older_state_is_refused` the "renamed file" row plans `--as` with no clash, which 2.13's rule refuses. It must first put `cloud` on this Mac at another destination. A test body may be corrected where it contradicts this plan's matrix or cannot compile, never to fit the code; list each correction under Implementation Notes.
- **Test process:** no test may run a verb that asks the real Keychain through the real binary (story 5.26).

### 2026-12-26, the owner's answers on PR #293 (plan reopened)

- DR-460: accepted, but not silent. Whatever takes this Mac's Accounts lock next and finishes a confirmation cut in its last write says "Finished the key replacement for <Account> that you confirmed in the terminal at <time> (History entry <id>)", for its own Account or another's, also when it is then refused. The time is when that last write began, on this Mac's clock. No key is named. The cut write is one History entry, by the person who confirmed it: AD-16's settlement already made it, so there is no second entry and no migration.
- How it is told apart: the terminal's `--new-key` record is an `account_added` of a stored key with no `key_check`; the card always records one. A write cut on the card keeps the older words and is never said to be the terminal's.
- `Locked.finished` (`user.rs`) holds the sentences. The command and `projects forget` print them. On the card, `card::telling` adds them to any refusal after the lock and `card::settled` to a success. A Reload that is refused while taking in this Mac's Accounts file adds them too (not tested: the lock finishes nothing there except in a race).
- `a_confirmation_cut_in_its_last_write_is_settled_by_the_next_lock`, which pinned the silence, is replaced by three tests. My first draft expected the Account's own card to be refused; it goes through and says the sentence, so the refused cases cut the settling command's own write instead. These refused cases were added after the red run below.
- Migrate stays as strict as built; the two new routes are approved as built.

## Review Triage Log

### 2026-12-26 — Review pass
- verdicts: 7 findings — high 0, medium 5, low 2, false 0, maybe-false 0
- `[medium]` `[patch]` With the old file there, the outside-change banner reads "invalid", so the Reload that Migrate asks for is not on screen — `Editor::outside` calls `am_config::load`; `ConfigBanner` draws Reload only for "changed".
- `[medium]` `[patch]` After an interrupted write every healthy Account reads "Not confirmed", with a Confirm… that always refuses — `key_use::once` finds `Interrupted` from the whole file; `change_card::plan` refuses what is confirmed already.
- `[medium]` `[patch]` A move opens a second config writer in mid-serve, whose opening deletes other writers' temp files — `ConfigWriter::open`; AD-15 *Migrate while the project is open* names the writer the process holds.
- `[medium]` `[patch]` The hold does not report files leaving this Mac when the approved loopback Account is no longer used — `with_accounts_here` takes only Accounts still in `now`.
- `[medium]` `[patch]` A rollback's token is not bound to the backup's manifest — `plan_rollback`'s digest; AD-15 names both.
- `[low]` `[patch]` `after_migrate` does not run when a move stops part-way, so the hold's Inbox notice may be stale — `migrate` returns early.
- `[low]` `[patch]` Confirm… with "needs no key" confirms the file's own entry, not an unfinished change's destination, and the API's words do not say so — the CLI's rule, kept; the words are corrected.

### 2026-12-26 — Review pass 2
- verdicts: 5 findings — high 0, medium 1, low 3, false 1, maybe-false 0
- `[medium]` `[patch]` While the Accounts file has a waiting edit or a write under way, a folder seat that left an approved local Account is not reported to leave this Mac — reproduced by `a_folder_seat_that_left_a_local_account_still_in_use_is_said_to_leave_this_mac`; a second look in `held_widenings_here` reports it, with no false line for a seat that stayed.
- `[low]` `[defer]` When the old file was edited by hand (or had a secret-looking value) after the last approval, Migrate does not advance the approved set — read from `grant_set.rs` `follow`, not reproduced. It fails safe: the project may be held once more, for a rename or a widening already confirmed, and Review settles it. A fix changes how AD-16 records an approval, so it is named in the PR body.
- `[low]` `[patch]` A clash that goes away leaves the Migrate dialog stuck — renames of known clashes were always sent; an empty one is no longer sent.
- `[false]` `[reject]` A confirmed keyless Account cannot be changed to a remote provider — the rule of stories 2.10 and 2.14 ("a confirmed keyless Account never becomes remote"), which the Intent keeps; the refusal says what is needed.
- `[low]` `[patch]` Two phrases about "an Account command" reach the card — reworded in `replace_entry`.

## Design Notes

**1. API.** Both routes are UI class and state changing; the ticket and AD-15 call for them, and the PR lists them. They follow `POST /api/v1/accounts/replace-key` exactly (202 with the token only over the WebSocket; a failed typed check burns it).
- `POST /api/v1/accounts/change` `{id, provider?, baseUrl?, noKey, checkKey?, confirmToken?, typedId?, yes?, key?, keyLooksWrongOk?}`. With neither provider nor address it confirms the Account at the unfinished change's destination, else the file's. The 202 adds `from`, `to` and whether the key is `new`, `kept` or `none`.
- `POST /api/v1/accounts/migrate` `{renames: [{old, new}], rollback, confirmToken?, typedIds?, yes?}`. The 202 adds one row per entry (id, new id, destination, outcome, words). A clash without a rename answers 409 with each clash's id and both destinations. `typedIds` is every id the plan adds or renames to, in order (`["rollback"]` for a rollback). AD-15 lets the token stand in for the typed ids; the ticket asks for them for each action, so the stricter reading is built.

**2. The old file.** `View::look` drops `models/accounts.yaml` from the files it loads and compares (approved side and `last_owners` too) and remembers that it is there; `hold_now` then holds with words naming the file and Migrate on the Account card in Models & Costs, listing any widening as today. Reload records no History entry for it. `no_outside_change` ignores it. The approved set keeps being keyed to the bytes on disk, so the migration's own writes still advance it. Migrate takes (root, project id, layout, a `ConfigWriter` over `store.handle()`) instead of `OpenedUnchanged`.

**3. DR-400.** `Patch` gains the Accounts on this Mac, before and after, both empty by default (as today). After: listed Accounts with a confirmed record (`key_use::check`), no key and a loopback endpoint; any error gives none. Before, for the hold: those, and any Account whose approved destination was loopback and whose destination now is another one, or that the project no longer uses, so that a linked folder's files starting to leave this Mac is still reported when the Account moves. `:cloud` and `-cloud` models stay off this Mac. The app's editing and Proposal writers get the "after" set on both sides; the import plan stays with the stricter reading.

**4. DR-460, traced.** `replace_entry`'s last write is an intent that already carries its `account_added` note. When it is cut after the intent, `user::Locked::take` reconciles pending intents before anything else (`am-config` `settle_as` to `reconcile_intent`), and for `--new-key` the before and after bytes are equal, so the intent always counts as written and its record commits. Takers of `user.lock`: the CLI's `change`, each card change, `projects forget`, and a Reload that takes in an outside change of the user file. So another Account's command confirms this one with no click on its card. Pinned by `a_confirmation_cut_in_its_last_write_is_settled_by_the_next_lock`. A fix would change AD-16's settlement, so it is an owner decision in the PR body. (Answered 2026-12-26: accepted, but said and never silent; see the Plan Change Log. That test is replaced.)

**5. Contracts** (tests are written against these names before the code exists).

`am_server` (beside `ReplaceAsk`, re-exported from the crate root like it):

```rust
pub struct ChangeAsk { pub id: String, pub provider: Option<String>, pub base_url: Option<String>, pub no_key: bool }
pub enum ChangeKey { New, Kept, None }                     // "new" | "kept" | "none"
pub struct ChangePlanned { pub sentence: String, pub host_words: String, pub from: String, pub to: String, pub key: ChangeKey, pub binding: String }
pub struct MigrateAsk { pub renames: Vec<(String, String)>, pub rollback: bool }
pub struct MigratePlanned { pub sentence: String, pub entries: Vec<MigrateEntryDto>, pub typed: Vec<String>, pub binding: String }
// AccountsDesk
fn plan_change(&self, ask: ChangeAsk) -> Result<ChangePlanned, AccountRefusal>;
fn change(&self, by: Actor, ask: ChangeAsk, binding: String, key: NewKey) -> BoxFuture<Result<AccountDoneDto, AccountRefusal>>;
fn plan_migrate(&self, ask: MigrateAsk) -> Result<MigratePlanned, AccountRefusal>;
fn migrate(&self, by: Actor, ask: MigrateAsk, binding: String) -> Result<AccountDoneDto, AccountRefusal>;
// AccountRefusalKind::Clash -> 409 "account-clash", details {"clashes": [{"id", "ours", "theirs"}]}
```

`am_api`: `ChangeAccountBody`, `MigrateAccountsBody`, `RenameAccountBody {old, new}`, `MigrateEntryDto {id, newId, destination, outcome: "present"|"carried-over"|"unconfirmed", words}`; `AccountIssuedDto` gains optional `from`, `to`, `entries`, `typed`; `AccountCardDto` gains `baseUrl: string | null` and `canChange: boolean`, the state `not-confirmed` and the action `Confirm…`; `AccountsDto` gains `migrate: { words, rollback: boolean } | null`: the open project's old file, or (`rollback: true`) a backup that can be put back.

`am_app::accounts::card::ProjectReads` gains `project_id: ProjectId`, `store: am_store::Store` (serve's own, through `handle()`) and `after_migrate: Arc<dyn Fn() + Send + Sync>`, which adopts the snapshot and checks the hold again. `am_config::Patch::with_local_accounts(before: BTreeSet<String>, after: BTreeSet<String>)`. `am_app::key_use::local_accounts(places) -> BTreeSet<String>`.

Page words: buttons **Change…**, **Confirm…**, **Migrate…**, **Put the old file back…**; `not-confirmed` reads "Not confirmed".

**6. Working rules for whoever builds this.** Work only in this worktree, on branch `story/5-22`. Prefix every cargo command with `CARGO_TARGET_DIR=~/cargo-target/s522`; never `cargo clean`. Change files only with Edit and Write (plus `cargo fmt` and `cargo xtask gen-types`, each reported). Never use a real key, the Keychain, `golden-local` or a download; tests use the fakes and canaries. No new dependency; in `web/`, only `npm ci --ignore-scripts`, never a browser install. Do not commit, push, start other agents, or touch other worktrees, `docs/deferred-register.md`, tickets, architecture or UX files. If a hook refuses a command, record its exact text and stop that step; do not look for another way to the same result. Stop and report if a route, permission or widening rule this plan does not name turns out to be needed, or near 4,000 lines of production code.

## Auto Run Result

- The Account card changes an Account's provider or address, confirms one for the first time, and moves the open project's old Accounts file to this Mac or back. The CLI keeps only `change <id> --new-key`. A confirmed keyless loopback Account no longer counts as off this Mac.
- Files: am-app `accounts/change_card.rs` (new: Change… and Confirm…), `accounts/migrate.rs` (the two-step move inside serve), `accounts/card.rs`, `change.rs`, `grant_hold.rs` (the old file and the Accounts on this Mac in the hold), `key_use.rs`; am-config `widening.rs`, `writer.rs`; am-api and am-server (two routes); web `ChangeDialog.tsx`, `MigrateDialog.tsx`, `calls.ts`, `AccountsPage.tsx`.
- Review: two rounds, the limit. Round 1: 7 patched (5 medium, 2 low). Round 2: 3 patched (1 medium, 2 low), 1 low deferred, 1 rejected (a confirmed keyless Account never becomes remote: the rule of 2.10 and 2.14). Round 2's patches are tested and have had no review of their own. Follow-up review: false (no high patched).
- Verified on the final code: `cargo nextest run` 5,052 passed, 8 skipped; web unit tests 419 passed; clippy, fmt, the xtask gates, `just validate` and the UI build clean. Playwright on the installed Chrome: 93 passed, 1 failed in the rig's own clean-up (`ENOTEMPTY`: `stop()` in `web/e2e/server.ts` deletes the folder without waiting for the server to exit; older code, not changed here) after its checks had passed; that spec was rerun once and passed.
- Left: WebKit, Firefox and Edge run only in CI; a real tab reload right after Migrate is untested.
- After the owner's answers (2026-12-26): DR-460's sentence is added. The commit's gate runs the whole suite again; no file under `web/` changed, so Playwright was not rerun locally.

## Verification

**Commands** (each with `CARGO_TARGET_DIR=~/cargo-target/s522`):
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo xtask check-deps`, `cargo xtask gen-types --check` -- expected: clean
- `cargo nextest run` -- expected: all pass
- in `web/`: `npm run build`, `npm test`, `AM_E2E_CHANNEL=chrome npm run e2e` -- expected: all pass

## Finishes

- finished 2026-12-26T00:03:12Z, source e2279c36d687
- finished 2026-12-26T05:40:17Z, source df3c561011bb
