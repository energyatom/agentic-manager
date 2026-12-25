---
title: 'Accounts in Models & Costs: the page, add and remove (5.5a)'
type: feature
ticket: 5
created: '2026-12-24'
status: built
baseline_revision: 'fba9cec76f9276064a6643fae5f56db7faae11d1'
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
  - '{project-root}/crates/am-app/src/accounts.rs'
  - '{project-root}/crates/am-app/src/accounts/remove.rs'
  - '{project-root}/crates/am-server/src/reload.rs'
  - '{project-root}/web/src/confirm/confirm.ts'
  - '{project-root}/web/src/confirm/WideningDialog.tsx'
  - '{project-root}/web/e2e/server.ts'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/DESIGN.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/mockups/key-models-doctor-history.html'
warnings:
  - oversized
  - 'Planned from the launch brief while tickets.py find 5.5 failed and PRs 268 and 269 were open; both are merged and the code was read against them on 2026-12-25.'
deferred: []
source_seal: 1199336d3ccaca08c2972dd83db208677875f601b4e104ad2e564ab867db0b4e
---

<intent-contract>

## Intent

**Problem:** Accounts can be added and removed only with `agentic accounts add|remove` in a terminal, an interim path. The app's Models & Costs page does not exist.

**Approach:** Build Models & Costs › Accounts (cards with their states, add with an optional new-key check, the OpenAI-compatible URL, remove) over UI-class routes with the two-call confirm token. The routes run the same add and remove as the CLI did, taken off the terminal into cores in am-app. Retire the CLI's `add` and `remove`, and name the card in every message that named them.

## Boundaries & Constraints

**Always:**
- A key is text only inside the one am-server add handler, which makes it a `SecretString` at once. It is never returned, logged, audited, put in a URL, kept in browser storage or shown unmasked. Every Accounts response has `Cache-Control: no-store`. The web key field is a password input, emptied on send, on close and on an error.
- Add and remove are UI class, two calls, with the single-use confirm token sent on the session's socket and bound to the exact request, the sentence shown and what was read (a hash). The `config.widened` / `config.narrowed` notes, History entries, `user.lock`, the checks again under the lock, create-only key storage and the key undo stay as they are, `confirmation: typed_id` included. The id is typed for both, and a yes for a removal; the server checks them.
- The new-key check: after the token is taken and before the key is stored, one GET of the endpoint's model list, only to the confirmed endpoint, through `am-net`'s client with an in-memory one-key store and a directory that answers that one Account and endpoint (plus the app's own ports). No redirect to another host is followed. Only the status is recorded (`key_check` in the audit note: the HTTP status, `no_answer` or `skipped`). An error body reaches the person only through `accounts/error_words.rs`. The person can skip it; then no request is sent.
- Remove: the typed id, an explicit yes and the token are all valid before any Keychain call. It never reads the key. "Keep the key" is off by default and is recorded in History. It refuses while a reference names the Account, or while any known project could not be checked.
- Discovery of local servers runs only when the page is opened and on Check again.
- The CLI token is refused on every Accounts write; no engine, Assistant, Proposal or import path reaches the port.
- UI: DESIGN.md tokens only, keyboard-only paths, reduced motion, axe clean in light and dark. No department vocabulary.

**Never:** a `--force` equivalent; change, first confirmation or migrate on the card (5.5b); changes to CLI `change`, `migrate`, `list` or `test` behaviour beyond the renamed words; DR-430 or DR-431 wording; a new dependency; a test double in a release binary; edits to architecture, UX, tickets or the deferred register; a real network, Keychain or key in a test.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| ADD_KEY | Anthropic, key, typed id, token | 202 with sentence and host; then stored, in the file, one `account_added` (`typed_id`, `key_check: 200`); card masked | id missing or wrong: 400, token used up |
| KEY_REFUSED | list answers 401 or 403 | "That key was refused by Anthropic. Check it and try again." | nothing stored or written; the body's echo of the key never shown |
| CHECK_UNPROVEN | 404, 429, 5xx, no answer, redirect to another host | Added; the words hold "couldn't check this key" and why (status only) | the other host receives nothing |
| CHECK_SKIPPED | `checkKey: false` on both calls | Added, no request at all, `key_check: skipped` | the calls differ: 403, token used up |
| KEY_SHAPE | space, quote, control character, empty; wrong prefix | Refused, not repeated; a wrong prefix needs `keyLooksWrongOk: true` | nothing stored |
| STORED_KEY | Keychain already holds the id, not confirmed for this destination | The sentence says so; the typed key must equal the entry; never overwritten; no request, `key_check: skipped` | unequal: refused, entry unchanged |
| COMPATIBLE_URL | https host, or `http://127.0.0.1:<port>` with no key | "Calls will go to openrouter.ai" / "On this Mac · 127.0.0.1:8080" before Add; after Add, the models it reports | LAN address or the app's own port: "Agentic Manager only calls servers on this Mac or on the internet, not on your local network." (own port also says why) |
| REMOVE_KEYED | id typed, yes, token | "The key will be deleted from this Mac's Keychain"; entry deleted, no `get`; History says so | wrong id, no yes, no token: nothing removed, no Keychain call |
| REMOVE_KEEP | switch on | entry stays; History says kept | n/a |
| REMOVE_KEYLESS | keyless, an entry from an earlier setup | the sentence says so; deleted; History says so | no entry: "There was no key in this Mac's Keychain to delete." |
| REMOVE_BLOCKED | two seats name it | both listed, each with "Change <seat>'s model, then remove"; never "fall back" | no Keychain call, no token issued |
| REMOVE_UNREACHABLE | a known project not reachable, its folder gone | refused, each such project listed, `agentic projects forget` named | no Keychain call, no way to force |
| REMOVE_UNMOUNTED | a known project on a disk that is not connected | refused; "connect the disk that holds <project>"; for that project forget is not suggested | no Keychain call, no way to force |
| REMOVE_UNFINISHED | cut after the key delete, or after the file write, by the card or by the retired CLI | card "Removal unfinished", action Finish removing; one `reason: removed`; out of the file: the token alone, on a button | live record without a started removal: a card "Not in the Accounts file", and Remove's whole flow |
| STALE | file, references, unreachable projects or key entry changed between the calls | 403 or 409, nothing written | token used up |
| CLI_TOKEN | CLI token on add or remove | 403 `ui-class-only` | nothing written |
| LOCAL_NO_MODEL | LM Studio or Ollama up, no model | amber dot and the exact EXPERIENCE sentence; Check again picks up a model | never an error |
| KEY_REVOKED | the latest call of the Account in the open project's journal answered 401, after its last confirmation | red: "Anthropic refused this key. Seats using it are on their fallback. Replace key…" | no network call made for it |
| CLI_RETIRED | `agentic accounts add …` / `remove …` | exit 2, names the Account card in Models & Costs; words given are not repeated | nothing read |

</intent-contract>

## Code Map

- `crates/am-app/src/accounts.rs` -- `parse`, `add`, `account_rows`, `local_rows`, `endpoint_of`, `not_a_taken_port`, `masked`
- `crates/am-app/src/accounts/remove.rs` -- `Known`, `remove`, `finish_left`
- `crates/am-app/src/accounts/change.rs` -- key shape checks (`has_key_characters`, `missing_prefix`), `shown_whole`
- `crates/am-app/src/key_use.rs`, `user.rs`, `prices.rs`, `main.rs`; `crates/am-config/src/{writer,checks,refs}.rs`; `crates/am-domain/src/routing.rs` -- shipped words naming `accounts add` / `accounts remove`
- `crates/am-server/src/{reload,confirm,routes,state,envelope,redacted}.rs` -- the two-call pattern, the table, the ports
- `crates/am-api/src/lib.rs` -- DTOs (ts-rs); `ApiError.details`
- `xtask/src/deps.rs` -- `EXPOSE_SITES`, `CONSENT_SITES`; `xtask/tests/release_deps.rs` -- release guard
- `web/src/app/routes.tsx`, `web/src/confirm/`, `web/src/pages/HistoryPage.tsx`, `web/e2e/seat-sheet.spec.ts` -- patterns
- `.github/workflows/ci.yml` -- the `web` job

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-api/src/lib.rs` -- the DTOs of Design Notes; `cargo xtask gen-types`
- [x] `crates/am-server/src/accounts.rs`, `state.rs`, `routes.rs`, `lib.rs` -- port `AccountsDesk`, three routes, Page route `/models`; the port is released with the writer
- [x] `crates/am-app/src/accounts.rs`, `accounts/remove.rs`, new `accounts/{card,add,key_check}.rs` -- terminal-free prepare and commit cores, the structured rows shared with `list`, the check, the desk; CLI verbs retired
- [x] `crates/am-store/src/` -- a read of an Account's latest settled call and its refusal status, if no reader gives it
- [x] `crates/am-app/src/main.rs` -- wire the desk in `serve`, with and without a project
- [x] every site naming the retired verbs -- name "the Account card in Models & Costs"
- [x] `crates/am-e2e/Cargo.toml`, new `crates/am-e2e/src/bin/agentic-e2e.rs`; `serve` moved from am-app's `main.rs` into its library -- the test server (Design Notes)
- [x] `xtask/tests/release_deps.rs` -- refuses even an optional am-testkit or am-e2e link from `agentic`
- [x] `xtask/src/deps.rs` -- no addition was needed: the allow-list covers `crates/am-app/src/accounts/`
- [x] `web/src/pages/AccountsPage.tsx`, `web/src/accounts/*` , `routes.tsx` -- the page, Add dialog, Remove dialog
- [x] `web/e2e/server.ts`, `web/e2e/accounts.spec.ts`, `.github/workflows/ci.yml` -- the test server and spec
- [x] tests -- see Design Notes, *Tests*

**Acceptance Criteria:**
- Given a canary key added through the routes, when every response body, log line, journal, user store, History and browser storage is scanned, then the canary is in none of them.
- Given any text the CLI or the API can print, when it is scanned, then it holds neither `accounts add` nor `accounts remove`.
- Given a build of `agentic`, when its bytes are scanned, then the test server's marker is absent, and the same scan finds it in `agentic-e2e`; given any manifest in which `agentic` could link am-testkit or am-e2e, an optional dependency or a feature included, then the release guard fails; and `agentic-e2e` refuses to compile without debug assertions.
- Given a keyboard only, when an Account is added and removed, then every step is reachable and focus returns to where it was opened from.

## Implementation Notes

### Red run

Tester, 2026-12-24, before any change under a `src/` folder; amended the same day for the owner decisions in the Plan Change Log, and run again. All with `export CARGO_TARGET_DIR=~/cargo-target/s55`, in the worktree.

**1. Tests that need the new API do not compile (36 test targets).**

`cargo check --keep-going --tests -p am-app -p am-server -p am-e2e -p am-config -p am-domain` (exit 101). Every error is one of these missing names; there is no other kind of error:

```text
error[E0432]: unresolved import `am_app::accounts::card`
  --> crates/am-app/tests/support/account_desk.rs:28:23
error[E0432]: unresolved imports `am_api::AccountCardDto`, `am_api::AccountDoneDto`, `am_api::AccountUseDto`, `am_api::AccountsDto`
  --> crates/am-server/tests/accounts_api.rs:13:14
error[E0432]: unresolved imports `am_server::AccountRefusal`, `am_server::AccountRefusalKind`, `am_server::AccountsDesk`, `am_server::AddAsk`, `am_server::AddPlanned`, `am_server::KeyStep`, `am_server::NewKey`, `am_server::RemoveAsk`, `am_server::RemovePlanned`
  --> crates/am-server/tests/accounts_api.rs:16:5
error[E0425]: cannot find type `AccountDoneDto` in crate `am_api`
error: could not compile `am-server` (test "accounts_api") due to 2 previous errors
error: could not compile `am-app` (test "accounts_card") due to 6 previous errors
error: could not compile `am-e2e` (test "rule_12_account_card") due to 5 previous errors
error: could not compile `am-e2e` (test "widening_account_card") due to 4 previous errors
```

The other targets that stop there, through `support/account_desk.rs`: am-app `accounts_change`, `accounts_cli`, `accounts_errors`, `accounts_gone_projects`, `accounts_keyless`, `accounts_local`, `accounts_migrate`, `accounts_ollama`, `accounts_orphans`, `accounts_output_limit`, `accounts_probe`, `accounts_probe_files`, `accounts_remove`, `probe_cloud`, `projects_forget`, `resume_cli`, `run_destinations`, `run_ollama_account`, `run_providers`, `smoke_local`, `user_accounts`; am-e2e `rule_09_key_use_off_worker`, `rule_09_local_discovery`, `rule_09_run_egress`, `rule_12_cli`, `rule_12_leak_scan`, `rule_12_masked_fragments`, `rule_12_redaction`, `rule_12_redaction_forms`, `widening_accounts_change_move`, `widening_reload_destinations`, `widening_reload_source_accounts`. An unresolved import stops the compiler before it checks types, so type errors inside these files may still show once the API exists.

**2. Tests that compile today fail when run.**

`cargo nextest run --no-fail-fast -p am-e2e --test no_test_server --test trust_targets`: 10 run, 6 passed (all of `trust_targets`), 4 failed.

```text
FAIL am-e2e::no_test_server the_test_server_is_built_only_with_its_feature
    assertion `left == right` failed: one crate builds `agentic-e2e` (left: 0, right: 1)
FAIL am-e2e::no_test_server a_build_without_debug_assertions_refuses_it
    assertion `left == right` failed: one crate builds `agentic-e2e` (left: 0, right: 1)
FAIL am-e2e::no_test_server the_feature_is_never_default_and_no_crate_enables_it
    assertion `left == right` failed: one crate declares `e2e-server` (left: [], right: ["am-e2e"])
FAIL am-e2e::no_test_server ci_scans_the_test_server_too
    a step of ci.yml runs `cargo nextest run -p am-e2e --features e2e-server --test no_test_server`
```

`cargo nextest run --no-fail-fast -p am-app --test no_test_server --test retired_account_words --test usage_never_echoes --test routing_sample`: 10 run, 4 passed, 6 failed.

```text
FAIL am-app::retired_account_words no_shipped_text_sends_a_person_to_a_retired_verb
    shipped text names a retired verb: am-app/src/accounts.rs (about line 52) ...
FAIL am-app::retired_account_words no_usage_text_offers_the_retired_verbs
    ["accounts"] names `accounts add`: usage: agentic accounts add <id> --provider ...
FAIL am-app::retired_account_words the_retired_verbs_name_the_card_and_repeat_nothing
FAIL am-app::retired_account_words the_retired_verbs_read_nothing
FAIL am-app::usage_never_echoes an_unknown_option_is_never_repeated_by_any_command
FAIL am-app::routing_sample each_company_a_seat_resolves_with_its_warnings
```

`cargo nextest run --no-fail-fast -p am-config --test user_accounts --test validate -p am-domain --test routing`: 68 run, 61 passed, 7 failed.

```text
FAIL am-config::user_accounts an_id_missing_on_this_mac_is_a_warning_at_each_line_naming_it
    fix: "add that Account on this Mac: `agentic accounts add anthropic`"
FAIL am-config::user_accounts a_source_and_a_capability_naming_a_missing_id_are_warned
FAIL am-config::user_accounts the_secret_value_fix_names_this_macs_accounts_not_the_old_project_file
FAIL am-config::user_accounts undo_or_restore_that_adds_or_drops_an_account_is_refused
FAIL am-config::validate company_default_model_is_read_and_warns_when_not_on_this_mac
FAIL am-config::validate references_are_checked_across_files
FAIL am-domain::routing warnings_name_the_gap_and_never_refuse
```

`cargo nextest run --no-fail-fast -p am-server --test route_table`: 4 run, 1 failed.

```text
FAIL am-server::route_table the_table_holds_exactly_the_shipped_routes
    assertion `left == right` failed (the right side holds ("GET", "/api/v1/accounts"), which the table lacks)
```

`cargo nextest run --no-fail-fast -p am-app --test accounts_tty -E 'not test(pty)'`: 2 run, 1 failed, 4 skipped (the `pty` tests make a Keychain file in a temporary HOME; not run here).

```text
FAIL am-app::accounts_tty add_and_remove_exit_two_naming_the_card
    left: Some(1): `agentic accounts add` runs only in an interactive terminal ...
```

**3. Guards that already pass, because they cover today's case.**

- `cargo nextest run --no-fail-fast -p xtask --test release_deps`: 7 run, 7 passed. `an_optional_link_to_a_test_crate_is_refused` is new; the guard's own code is in this test file, so naming am-e2e there and testing it on made-up metadata needs no source change. The guard already counted an optional am-testkit link; am-e2e is new to it. The live check passes because no such link exists.
- am-app `no_test_server`: `the_built_agentic_holds_no_test_server` passes because there is no test server yet; `the_scan_finds_a_planted_marker` passes on made-up bytes.
- `the_same_scan_finds_the_marker_in_the_test_server` (am-e2e `no_test_server`) is compiled only with `e2e-server`, so it has not run. Until am-e2e declares the feature, the compiler warns `unexpected cfg condition value: e2e-server` twice in that file.

**4. Web.** `just web-check` (exit 0) passes with the new `web/e2e` files: typecheck, 223 vitest tests, licences. It does not run Playwright.

**5. Not run.** `web/e2e/accounts.spec.ts` in a browser: `agentic-e2e` does not exist yet, so its failure has not been seen. The four `pty` tests of `accounts_tty`. `web/src/pages/AccountsPage.test.tsx` is not written: it lies under `web/src/`, which the tester may not change. A search for leftover retired phrases was refused by a hook and stays set aside.

**6. Second round, after the first code (2026-12-25), before the code of each.** Found while the diff was read against the split ticket and AD-15 *Test server* (PR 269): the default model and the price file's date, a broken Accounts file hiding the local cards, and the test server's home folder and terminal.

`cargo nextest run -p am-e2e --features e2e-server --test no_test_server --no-fail-fast`: 7 run, 4 passed, 3 failed (the CI step still among them).

```text
FAIL am-e2e::no_test_server it_has_no_fake_terminal
    assertion failed: !source.contains("FakeTerminal")
FAIL am-e2e::no_test_server it_refuses_a_home_that_is_not_a_tests_own
    usage: agentic serve [--project <path> ...   (it started, where it must refuse the home folder)
```

`cargo nextest run -p am-app --test accounts_card` (exit 101) and `just web-check` (exit 1):

```text
error[E0609]: no field `problem` on type `AccountsDto`
error: could not compile `am-app` (test "accounts_card") due to 2 previous errors
src/pages/AccountsPage.test.tsx(59,96): error TS2353: ... 'problem' does not exist in type 'AccountsDto'.
```

`AccountsPage.test.tsx` as first written has no red run: a hook refused the implementer's two commands for it, and it was first run after the page existed.

**7. Review round 1 fixes (2026-12-25), before their code.** `cargo nextest run -p am-app -p am-server --test accounts_card --test accounts_api --no-fail-fast` and `just web-check`:

```text
FAIL am-app::accounts_card a_refusal_names_no_command_line_option
    `--no-key` is accepted only for an openai-compatible Account at http://127.0.0.1:<port> on this Mac: ...
FAIL am-app::accounts_card a_confirmed_key_is_reused_after_another_key_was_refused_there
    "That key was refused by Anthropic. Check it and try again. After a refusal a key for it is added only once it is checked.  "
FAIL am-server::accounts_api the_cards_are_read_and_the_cli_never_gets_the_masked_key
    all else is redacted: {"cards":[{"id":"cloud","provider":"anthropic","name":"Cloud <the canary>", ...
FAIL am-app::accounts_card every_unreachable_project_is_listed
    ... 5 projects; first: ...
FAIL src/pages/AccountsPage.test.tsx > removing an Account > offers to keep a key also on a keyless Account, which an earlier setup may have left one
FAIL src/pages/AccountsPage.test.tsx > removing an Account > stays open when an add that was cancelled ends meanwhile
```

`a_hand_written_address_and_name_show_nothing_they_should_not` was written with its fix and has no red run.

**8. Review round 2 fixes (2026-12-25), before their code.** The account test files with nextest: 73 run, 69 passed, 4 failed. `just web-check`: 243 run, 5 failed.

```text
FAIL am-app::accounts_card a_refusal_cannot_be_skipped_afterwards
    That key was refused by Anthropic. Check it and try again. After a refusal a key for it is added only once it is checked.
FAIL am-app::accounts_card an_account_in_use_lists_every_seat_and_its_fix
    assertion `left == right` failed: []   left: 0   right: 1
FAIL am-app::accounts_card the_default_model_and_the_prices_day_show_for_the_open_project
    left: ["example-large"]   right: ["example-default", "example-large"]
FAIL am-e2e::rule_12_account_card a_redirect_takes_the_key_to_no_other_host
    ... couldn't check this key: Anthropic did not answer.
FAIL AccountsPage.test.tsx > puts the focus back on Add when an add with no key to type is refused
FAIL AccountsPage.test.tsx > asks about each unusual-looking key again
    expected [ undefined, true, true ] to deeply equal [ undefined, true, undefined ]
FAIL AccountsPage.test.tsx > leaves the check a choice again when the first step comes back
FAIL AccountsPage.test.tsx > needs a new yes when what is confirmed changes
FAIL AccountsPage.test.tsx > needs a new yes when the sentence changed on the way
```

**9. Five departures from AD-15 found by the check of PR 272 (2026-12-25), before their code.** `cargo nextest run -p am-app -p am-server -p am-e2e` over the eight test files that changed: 210 run, 179 passed, 31 failed. One failure for each point, then the rest by cause:

```text
FAIL am-app::accounts_card an_account_that_only_left_the_file_is_shown_and_removed_by_the_whole_flow
    accounts_card.rs:370: no card for cloud
FAIL am-server::accounts_api an_add_needs_the_id_typed_exactly
    accounts_api.rs:584: null: {"code":"bad-request","message":"The body must be JSON {\"id\", \"provider\", \"noKey\"} ...
FAIL am-server::accounts_api a_confirmed_removal_is_finished_with_the_token_alone
    accounts_api.rs:836: assertion `left == right` failed: {"entryId":"e1","id":"cloud", ... "words":"The Account 'cloud' was removed."}
FAIL am-app::accounts_card a_removal_cut_after_the_file_is_finished_by_one_call
    accounts_card.rs:1256: not what was confirmed: AccountDoneDto { id: "cloud", words: "The removal of the Account 'cloud' is finished ...
FAIL am-server::accounts_api a_token_for_a_checked_key_does_not_skip_the_check
    accounts_api.rs:560: assertion `left == right` failed: {}: {"code":"bad-request", ...
FAIL am-app::accounts_card a_key_the_keychain_already_holds_must_be_typed_the_same
    accounts_card.rs:695: no client is built
FAIL am-app::accounts_card removing_a_keyed_account_deletes_its_entry_unread
    accounts_card.rs:900: {"action":"config.narrowed", ... "confirmation":"confirm_token", ... "reason":"remove_started"
FAIL (8: accounts_card, accounts_cli x4, accounts_keyless, accounts_migrate, accounts_ollama) "confirmation":"confirm_token" where "typed_id" is expected
FAIL (the other 16: accounts_api, rule_12_account_card, widening_account_card) an add that sends "typedId" is a bad request
     Summary [  24.977s] 210 tests run: 179 passed, 31 failed, 0 skipped
```

`just web-check`, before any `web/src` change: 249 run, 234 passed, 15 failed, all in `AccountsPage.test.tsx`:

```text
FAIL finish an interrupted removal only when it is pressed in the dialog, with nothing to type
    Found multiple elements with the role "textbox"
FAIL offer Remove, in words, on an Account that only left the file
    expected 'cloudnot-in-fileCalls go to api.anthr…' to contain 'Not in the Accounts file'
FAIL chooses no provider for the person, and sends no key with the first call
    expected { id: 'cloud', …(2) } to deeply equal { id: 'cloud', …(3) }
FAIL needs the id typed exactly
    expected false to be true
FAIL offers no check of a key the Keychain already holds
    expected <input type="checkbox" checked></input> to be null
FAIL asks for a checked key after a skipped one is refused because another was
    expected [ { …(2) } ] to have a length of 2 but got 1
FAIL (the other 9) no textbox named /^Type .* to confirm$/ in the Add dialog, or no checkKey in call 1
      Tests  15 failed | 234 passed (249)
```

"ask for the id and a yes when the file still holds the Account whose removal is finished" passed at once: it guards what was already right. The three axe tests in `accounts.spec.ts` are the old one split; they check no new behaviour.

The commit gate then refused the new card's own list of loopback hosts, and the plan was reopened for it (the coordinator's yes). The card now goes by the record's scheme, which is `http` only on this Mac:

```text
FAIL xtask::fixed_hosts the_repository_names_only_listed_hosts
    crates/am-app/src/accounts/card.rs:496: the fixed host ::1 is not on the list of hosts the app may name (AD-12: no telemetry)
     Summary [ 720.040s] 4879 tests run: 4878 passed (5 slow), 1 failed, 8 skipped
```

`a_server_on_this_mac_that_left_the_file_keeps_its_address` was added before that fix. It passes with the old list too: it guards the change.

### Contracts the tests pin where the plan was silent

The test files are the reference; the main ones: `AccountRefusalKind` and its status and code (accounts_api.rs), the DTO fields and card states (accounts_card.rs, accounts_api.rs), the retired words "the Account card in Models & Costs", the test server's marker (am-app `tests/support/test_server_marker.rs`), answers file and log, the CI step that scans `agentic-e2e` (am-e2e `no_test_server.rs`), "connect the disk that holds <the project's folder path>", and the page's accessible names (accounts.spec.ts).

## Plan Change Log

- 2026-12-24, before any source change: owner decisions relayed by the manager. The test server is its own am-e2e binary (it was a feature of am-app); a project on a disconnected disk says to connect the disk, not to forget; an unfinished CLI removal shows as "Removal unfinished"; an unproven check says "couldn't check this key". Confirmed as planned: 401 and 403 are not saved, skipping is chosen before the check runs, the check is a step inside the confirmed add call, and the card carries no MCP or rendering refusal. The matrix was changed on that instruction. PR 269 merges before this story's PR.
- 2026-12-25: PRs 268 and 269 are merged and the branch is on them. Added from their text: the page shows the company default model and the price file's date; the test server runs only on a home folder in the temporary folder and has no fake terminal (it takes the real one, which `serve` never asks anything). A user Accounts file that cannot be read is said beside the local servers' cards instead of in their place (RULE-20).
- 2026-12-25, owner answers relayed by the manager: finish at about 3,620 net code lines; `ci.yml` may change in the `web` job only, with no new action, secret or permission; the first version of `AccountsPage.test.tsx` without a red run is accepted; story 5.21's key replacement on the card will run the new-key check too, while the CLI's `--new-key` stays unchecked.
- 2026-12-25, after the check of PR 272 against AD-15 as merged (PRs 269 and 271): the plan had departed from it in five places, and the code follows AD-15 now. The records keep `confirmation: typed_id` for an add and none for `remove_started` (the plan said `confirm_token`); add asks for the typed id; finishing a removal whose Account left the file takes a token (the plan said one call); the token is bound to `checkKey`; a retyped stored key is not sent. An Account with a live record that left the file gets a card. A keyless add still asks its server for the model list with no credential, as the ticket says; Winston corrects AD-15 for that.

## Review Triage Log

### 2026-12-25 — Verify-only pass on PR 272
- verdicts: 5 findings — high 0, medium 3, low 2, all patched, tests first (Red run 9)
  - `[medium]` `[patch]` an Account with a live record that left the file is never shown — state `not-in-file`, with Remove.
  - `[medium]` `[patch]` add does not ask for the typed id — asked in the dialog, checked by the server.
  - `[medium]` `[patch]` opening "Finish removing" commits it — call 1 issues a token, and a button sends it.
  - `[low]` `[patch]` the token is not bound to a skipped check — `checkKey` is part of the decision; turning the check on or off asks again.
  - `[low]` `[patch]` a retyped stored key is sent to the provider — no request; the dialog offers no check for it.
- also: the axe test that crashed Firefox in CI is three tests, each on its own page; the dialogs' passes read the dialog only.

### 2026-12-25 — Review pass (round 2, the last)
- verdicts: 14 findings — high 0, medium 3, low 11, false 0, maybe-false 0
- The two owner checks: `ci.yml` yes (the `web` job alone; no action, secret or permission). `AccountsPage.test.tsx` yes, with five weak assertions, now stronger except the timer one (the browser test covers it).
- findings:
  - `[medium]` `[patch]` The typed yes outlives the sentence it answered in the Remove dialog — real; every new sentence empties it.
  - `[medium]` `[patch]` The yes to an unusual-looking key goes with the next key too — real; it is for one send.
  - `[medium]` `[patch]` The LM Studio and Ollama cards never say who uses them — real, against the ticket.
  - `[low]` `[patch]` The company default model is missing from its Account's models — real.
  - `[low]` `[patch]` An unfollowed redirect is worded "did not answer" — real; now "no answer from … could be used". The audit keeps `no_answer`.
  - `[low]` `[patch]` An unchecked key after a refusal is called refused — real; the words now say it was not sent.
  - `[low]` `[patch]` The check stays locked on for another provider — real.
  - `[low]` `[patch]` The focus is lost after a refused add with no key field — real.
  - `[low]` `[patch]` No test that the removal goes through once each seat points elsewhere, for the Assistant, for a rendering Source, or for the page's unreachable project — added.
  - `[low]` `[defer]` "Ready" on a keyless server on this Mac that is not asked — real: the card says its setup is in order, not that the server runs. For the owner, in the PR.
  - `[low]` `[defer]` A compatible server's models show in the note after the add, not on the card — real; the ticket's "then lists the models" is met once. For the owner, in the PR.
  - `[low]` `[defer]` Four cases are tested on the desk and the page, not in a browser — named in the PR.
  - `[low]` `[defer]` `docs/owner-packet-2026-12-20.md` still says `accounts add` — not this story's document; named in the PR.
  - `[low]` `[reject]` The plan's `xtask/src/deps.rs` task was never needed — ticked with that note.

### 2026-12-25 — Verify-only pass on round 2's fixes
- Every fix holds. One leftover fixed, its test seen red first (`needs a new yes when what is confirmed changes`: "expected false to be true"): a yes typed while the next sentence is on its way no longer counts. One assertion in `accounts_gone_projects.rs` made exact again.
- Left as they are: no focus is set when a refused add falls back to the first step, or after a refused removal. In the PR.

### 2026-12-25 — Review pass (round 1)
- verdicts: 8 findings — high 1, medium 5, low 2, false 0, maybe-false 0
- The patches were applied by the coordinating builder, not by the step-03 implementer: the code was already read for the verdicts.
- findings:
  - `[high]` `[patch]` The CI work is missing: `accounts.spec.ts` and `ci_scans_the_test_server_too` fail in CI — known, it waited for the owner's yes to touch `ci.yml`. Patched in the `web` job alone: two steps (build `agentic-e2e`; `cargo test` of the marker test with the feature) and `AGENTIC_E2E_BIN`. `cargo test` stands in for nextest so that no action is added to the job.
  - `[medium]` `[patch]` Adding an Account whose stored key is reused is refused as "refused by the provider" after another key was — real, in one state: the Account left the file by an accepted hand edit and its confirmation is live. (After Remove with the key kept, the key is typed again and checked, so the reviewer's own example does not reach it.) A reused key is left out of that branch.
  - `[medium]` `[patch]` Not every unreachable project is listed — real above two; AD-15 *Remove* now asks for all. The refusal names each.
  - `[medium]` `[patch]` `GET /accounts` goes round the redaction layer for all of its text — real. Only the masked key does now; the host loses a user name or password, and the name its hidden characters.
  - `[low]` `[patch]` The dialog's refusals name `--no-key` and `--provider` — real; worded for the dialog.
  - `[medium]` `[patch]` "Keep the key" is hidden for a keyless Account — real, against the ticket; the switch always shows.
  - `[medium]` `[patch]` A cancelled add that ends later closes whichever dialog is open — real, up to 15 s later; it now closes only its own.
  - `[low]` `[patch]` `docs/config-schema.md` names the retired command — real; two rows reworded, and seven source comments.

## Design Notes

**Port** (am-server `accounts.rs`; am-app implements it as `am_app::accounts::card::desk(CardParts) -> Arc<dyn AccountsDesk>`, `CardParts { places, identity, secrets, egress: EgressFactory, check_egress: KeyedEgressFactory, project: Option<ProjectReads> }`, `KeyedEgressFactory = Arc<dyn Fn(Arc<dyn EgressDirectory>, Arc<dyn SecretStore>, Arc<dyn AuditSink>) -> Arc<dyn EgressClient> + Send + Sync>`):
```rust
pub trait AccountsDesk: Send + Sync {
    fn cards(&self) -> BoxFuture<Result<AccountsDto, AccountRefusal>>;
    fn plan_add(&self, ask: AddAsk) -> Result<AddPlanned, AccountRefusal>;
    fn add(&self, by: Actor, ask: AddAsk, binding: String, key: NewKey) -> BoxFuture<Result<AccountDoneDto, AccountRefusal>>;
    fn plan_remove(&self, ask: RemoveAsk) -> Result<RemovePlanned, AccountRefusal>;
    fn remove(&self, by: Actor, ask: RemoveAsk, binding: String) -> Result<AccountDoneDto, AccountRefusal>;
}
```
`AddAsk { id, provider, name, base_url, no_key }`. `AddPlanned { sentence, host_words, key: KeyStep, binding }`, `KeyStep::{New, SameAsStored, Reused, None}`. `NewKey { key: Option<SecretString>, check: bool, looks_wrong_ok: bool }` (no Debug). `RemoveAsk { id, keep_key }`. `RemovePlanned::{Confirm { sentence, binding }, Finish { sentence, binding }}`: `Finish` is an Account already out of the file whose removal was confirmed; the token alone ends it, nothing is typed and nothing deleted. `AccountRefusal { kind, words, fix, details }`. `binding` is a SHA-256 over the request, the sentence and the state read; the commit computes it again before and under `user.lock`.

**Routes:** `GET /api/v1/accounts`; `POST /api/v1/accounts/add` `{id, provider, name?, baseUrl?, noKey, checkKey?, confirmToken?, typedId?, key?, keyLooksWrongOk?}` (`checkKey` the same on both calls); `POST /api/v1/accounts/remove` `{id, keepKey, confirmToken?, typedId?, yes?}`. A key sent on call 1 is refused and dropped. The read is UI class if the table allows a UI-class read, else CLI class with the masked key left out for the CLI token. The handler checks `typedId` and `yes` after taking the token and before the desk.

**Decisions:**
- The refusal over a child that runs as the owner stays CLI-only: AD-15 gives it for the CLI class ("a program that runs as you could type here"), and the UI class has the session, CSRF and socket token.
- Only 401 and 403 mean "refused". Any other outcome proves nothing about the key, so the Account is added and the words say it was not checked. The key would otherwise have to be typed again.
- Skipping is chosen before the check runs, never after a refusal (owner). The dialog locks the switch on after a refusal, and the desk remembers, in memory for this launch, each endpoint that refused a key: it adds no unchecked key there until a check there is not refused.
- The check runs before `user.lock`, so no network call holds the lock.
- Revoked is 401 only, read from the journal. "Replace key…" explains `agentic accounts change <id> --new-key` until story 21.
- A cloud card's models are those the open project's config names on it; nothing is asked of a cloud provider when the page opens.

**Test server** (owner, 2026-12-24): its own binary `agentic-e2e` in am-e2e, `required-features = ["e2e-server"]`, a feature of am-e2e that is never default and that no crate enables, with `compile_error!` when `debug_assertions` is off. am-app has no such feature. The body of `serve` moves, unchanged, from `main.rs` into am-app's library (`am_app::serve::serve(args, ServeParts)`), where `ServeParts` carries what the binary chooses: the owner's side, the secret store, the egress and check-egress factories and the run providers. `agentic` passes the Keychain and `am-net`; `agentic-e2e` passes am-testkit's `FakeSecretStore` behind a call log and an `EgressClient` that answers from the JSON file `AGENTIC_E2E_ANSWERS` names. `agentic-e2e` prints the marker line, writes each request's method and URL and each Keychain call's kind and id to the log, never a value, and listens and guards exactly as `serve` does. In am-app the real terminal is still built only in `main.rs` (the release guard counts it). Build it with `cargo build -p am-e2e --bin agentic-e2e --features e2e-server`. `AGENTIC_E2E_BIN` names it for Playwright (default: beside `agentic` in the build dir); only `accounts.spec.ts` uses it.

**Tests:** new `crates/am-app/tests/accounts_card.rs` (desk), `crates/am-server/tests/accounts_api.rs` (routes on a fake desk), `crates/am-e2e/tests/trust/rule_12_account_card.rs` (canary scan, one request, other host receives nothing, on the real `NetEgress` seam `rule_09_redirects.rs` uses), `widening_account_card.rs`, `crates/am-app/tests/retired_account_words.rs`, `crates/am-app/tests/no_test_server.rs`, `web/src/pages/AccountsPage.test.tsx`, `web/e2e/accounts.spec.ts`. About 28 test files set up Accounts with the CLI's `add` / `remove`: give them one shared test-side helper (`crates/am-app/tests/support/account_desk.rs`, `#[path]`-included, also by am-e2e) that takes the same words, drives the public desk, reads the id, key and yes from the test's fake terminal between plan and commit, and hands every other verb to `accounts`. Assertions on retired terminal prompts move to the desk or go; no behaviour assertion (records, History, Keychain calls, crash points) is dropped.

**Working rules for whoever builds this (binding):**
- Work only in the worktree this plan is in, with absolute paths. Every cargo or just command has `export CARGO_TARGET_DIR=~/cargo-target/s55` in the same shell call. Never `cargo clean`, never another build dir or worktree; a stale cache means stop and report.
- Change files only with the Edit and Write tools: no heredoc, sed, perl, inline Python or redirect into a file. `cargo fmt` and `cargo xtask gen-types` are the exceptions; list them in the report.
- After any hook refusal: record its exact text, do not run another command to get the same result (not even a read), set that item aside and report it.
- Never touch the real Keychain, a real key, a real provider or `golden-local`; never download or install anything (web packages come from `just web-check`'s locked install only). Do not commit, push or open a PR. Do not start subagents.
- Never edit architecture, UX, tickets, `docs/deferred-register.md` or `_archive/`.
- Scratch files go to `/private/tmp/claude-501/s/701696659717/scratchpad`.
- About 2,700 lines of code (tests apart) are expected; stop and report near 3,500.

## Verification

**Commands** (all with `export CARGO_TARGET_DIR=~/cargo-target/s55`):
- `cargo nextest run -p am-app -p am-server -p am-api -p am-e2e -p xtask` -- all pass
- `cargo xtask check-deps`, `denylist`, `fixed-hosts`, `seam-guard`, `runtime-paths`, `gen-types --check` -- clean
- `cargo clippy --all-targets -- -D warnings` and `cargo fmt --all -- --check` -- clean
- `just web-check` -- typecheck, vitest and licences pass
- Playwright `accounts.spec.ts` on an installed browser (`AM_E2E_CHANNEL=chrome`); no browser is downloaded

## Auto Run Result

**Summary:** Models & Costs › Accounts shows each Account's and local model server's card, adds an Account (with the OpenAI-compatible URL, the host confirmed first and one optional key check) and removes one with its key. The CLI's `accounts add` and `accounts remove` are retired; `list`, `change` and `migrate` are as before.

**Files:** `crates/am-app/src/accounts/{card,add,key_check,remove}.rs` (the desk), `crates/am-app/src/serve.rs` (serve's body, moved out of `main.rs`), `crates/am-server/src/accounts.rs` (three routes and the port), `crates/am-api/src/lib.rs` (DTOs), `crates/am-store/src/{tries,user}.rs` (two reads), `crates/am-e2e/src/bin/agentic-e2e.rs` (the browser tests' server), `web/src/pages/AccountsPage.tsx` and `web/src/accounts/*` (page and dialogs), `.github/workflows/ci.yml` (`web` job).

**Review:** round 1: 8 findings, all patched. Round 2: 14 findings, 9 patched (3 medium), 4 left for the PR, 1 rejected (a plan task that was never needed). No further round is recommended: the owner's limit is two, and round 2 patched no high.

**Verification (2026-12-25):** the wide nextest set (eight crates, without the `pty` tests): 4,292 run, 4,290 passed; the 2 failures were tests that still held the old words and pass now. After round 2's fixes: the 503 account, widening and trust tests, clippy with `-D warnings`, the 7 marker tests with the feature on, `just web-check` (243 tests), `gen-types --check`, and Playwright on Chrome (47 of 47); web-check and Playwright again after the last fix. The commit's own `just check` runs the whole suite. After the AD-15 fixes: am-api, am-server, am-app and am-e2e with nextest, `just web-check` (249 tests), clippy, the scans, the marker tests and Playwright on Chrome again.

**Residual risks:** WebKit, Firefox and Edge run only in CI. No real provider and no real Keychain were used. A keyless server's card says "Ready" without asking the server.

## Finishes

- finished 2026-12-24T19:29:37Z, source 447e17b99629
- finished 2026-12-24T20:20:55Z, source dd5f0fb781bf
- finished 2026-12-24T20:37:41Z, source 1199336d3cca
