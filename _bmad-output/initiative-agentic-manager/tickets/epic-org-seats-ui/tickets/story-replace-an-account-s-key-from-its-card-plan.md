---
title: "Replace an Account's key from its card (5.21)"
type: feature
ticket: 21
created: '2026-12-25'
status: built
baseline_revision: 'abb3eb1879e1bcb2a10f27cb67686221ba4ec5f5'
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
  - '{project-root}/crates/am-app/src/accounts/change.rs'
  - '{project-root}/crates/am-app/src/accounts/add.rs'
  - '{project-root}/crates/am-app/src/accounts/key_check.rs'
  - '{project-root}/crates/am-app/src/accounts/card.rs'
  - '{project-root}/crates/am-server/src/accounts.rs'
  - '{project-root}/web/src/accounts/AddDialog.tsx'
  - '{project-root}/web/src/accounts/RemoveDialog.tsx'
warnings:
  - oversized
deferred:
  - summary: >-
      Closing an Account dialog while its token is being renewed can still send the second call, and can drop the token of a dialog opened since.
    evidence: |-
      Found by reading, not tested. `confirm` in calls.ts asks again when the token has under 5 seconds left, and clears the shared TokenWaiter; it does not know that its dialog was closed. Add and Remove (5.5a) use the same function.
    location: >-
      web/src/accounts/calls.ts, confirm
    severity: medium
source_seal: bb3ba4e3e3f478c510a84496254bf87aba5f911c21af3645e41baa461236a228
---

<intent-contract>

## Intent

**Problem:** A stored key can be replaced only in a terminal (`agentic accounts change <id> --new-key`). The Account card's "Replace key…" only tells the person to run that command.

**Approach:** The card's "Replace key…" opens a dialog that replaces the key through the UI class with the two-call confirm token, using the same checks, records and Keychain steps as the CLI command, after 5.5a's new-key check. The CLI command stays, unchecked.

## Boundaries & Constraints

**Always:**
- AD-15 *Key replacement*, *Key shape*, *New-key check*; AD-12, AD-13, AD-17. The id, provider, endpoint, `secret_ref` and every reference stay; the Accounts file is byte-identical.
- Call 1 writes nothing, makes no Keychain call, sends nothing. The token is bound to the request, the sentence, what was read, and whether the key is checked. Call 2 needs the token, the id typed exactly AND an explicit yes (coordinator, 2026-12-25: the binding AD wins over the ticket's shorter list); records `confirmation: typed_id_yes_new_key`.
- Order in call 2: token, typed id and yes, same plan and binding, key shape, the check (no lock held), `user.lock`, fresh re-read, then the three steps: `account_removed` (`reason: key_replaced`, `key_for_…`), delete then set (never get), `account_key_set`, then the History entry with `account_added`. The CLI and the card run the same code for the checks of the target, the re-read under the lock and the three steps.
- The check: one model-list request to the Account's confirmed endpoint, the key in memory only, no redirect to another host, scheme or port, the error body never shown; `key_check` in the card's `account_added` holds the status, `no_answer` or `skipped`. 401/403: nothing written, no Keychain call. Anything else saves and says "couldn't check this key". Skipping is chosen before the check and is not possible after a refusal in this launch, as for add.
- The button is on the card of every keyed Account in the file whose provider is anthropic, openai or openai-compatible, a keyed server at `http://127.0.0.1:<port>` included (coordinator, 2026-12-25), whatever its state, also after a replacement that was cut short. Not on LM Studio's, Ollama's, a keyless Account's, an unfinished removal's or a not-in-file card.
- A replacement cut short after its first step is finished from the same button; its words also name `agentic accounts change <id> --new-key`.
- The key is in no answer, log, journal, History, audit, URL or browser storage; the field is uncontrolled, emptied on send and on close.

**Never:**
- No change to what the CLI's `change` says, checks, records or sends; its existing tests stay as they are. No provider or address change and no confirmation of a moved destination on the card (5.5b), and no first confirmation of an Account by a new key there (owner, 2026-12-25; story 5.22).
- No edit of the PRD, architecture, UX or ticket files, no new crate or package, no new axe use but `axeFor` from `web/e2e/axe.ts`. Leave the seat sheet's files alone (story 5.4 is being built now).
- No real key, Keychain or provider: FakeSecretStore, `agentic-e2e`, canary values. No download or browser install, no `cargo clean`, no golden-local.
- Working rules: build only with `export CARGO_TARGET_DIR=~/cargo-target/s521` first in the command. Change files only with Edit/Write (the one exception: `cargo xtask gen-types` writes `web/src/api/generated/`). If a hook refuses a command, stop, report its exact text and do not get the same result another way. Do not commit.
- Until the coordinator relays the owner's answer to a hook question, do not read, search or edit these four files, nor get their contents another way: `crates/am-app/tests/accounts_card.rs`, `crates/am-server/tests/accounts_api.rs`, `web/src/pages/AccountsPage.test.tsx`, `crates/am-api/src/lib.rs`.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| REPLACE | `cloud` keyed; new canary; 200 | One GET, then one delete and one set, no get; file unchanged; records as the CLI's plus `key_check: 200`; `accounts test` sends only the new key; card shows its last four; words say to revoke the old one | none |
| ASK | call 1 | 202: sentence with id, provider, host, who names it, that the stored key is deleted and works until revoked; no Keychain call, request or write | 409 without a socket |
| NOT_CONFIRMED | no, used, expired, other session's or mismatched token; check flipped; wrong id; no yes | nothing written, no Keychain call, no request | 403, or 400 for id and yes |
| CLI_TOKEN | the CLI token on the route | nothing done | 403 `ui-class-only` |
| REFUSED | 401 and 403, body echoing the key | nothing written, no Keychain call, old key still sent by `accounts test`; the plain sentence | 422 `key-refused`; a following skip is refused too |
| UNPROVEN | no answer, 429, 500, a redirect elsewhere | saved; "couldn't check this key"; no other host asked | none |
| SKIPPED | `checkKey: false` from call 1 | no request; saved; `key_check: skipped` | none |
| SHAPE | spaces, a quote, empty; no usual prefix | refused without repeating it, no request | 422 `key-not-usable` / `key-looks-wrong`, the latter taken with `keyLooksWrongOk` |
| CHANGED | file or record changed between the calls | nothing written, no Keychain call | 403 or 409 |
| CUT_SHORT | Keychain refuses the delete or the set | no key used; words name the card and the CLI command; the card keeps the button; a second try finishes | 500 `account-failed` |
| MOVED | the record names another destination than the file | refused in call 1 | 400 |
| BEGUN_IN_TERMINAL (owner, 2026-12-26) | CUT_SHORT, of an Account with no live confirmation before it: only `change <id> --new-key` in a terminal begins one | the card's words and the dialog's sentence start with "Finish the confirmation you started in the terminal for <Account> → <destination>."; finished only by Replace key with the id and yes | as CUT_SHORT |
| UNCONFIRMED (owner, 2026-12-25) | in the file, keyed, no confirmation on this Mac, no key replacement cut short | refused in call 1, no token, no request, no Keychain call; words name `agentic accounts change <id>` | 400 |
| INTERRUPTED | a write of the Accounts file was cut short and is not settled, other than this Account's own replacement in its last step (that is CUT_SHORT) | refused in call 1, no token, no request; words say what settles it | 400 |
| UNCONFIRMED_LATE | the confirmation is lost after the token, or while the provider is asked | nothing written of this replacement, no Keychain call | 403 or 409 |
| NO_KEY | reserved, keyless, Ollama, unknown id | refused in call 1; no button | 400 / 404 |
| LOOPBACK_KEYED | keyed `http://127.0.0.1:8080/v1` | button; checked at that address; replaced | none |
| REVOKED | last journaled call 401 | card says refused; replacing it makes the card Ready | none |
| CLI_UNCHECKED | `change <id> --new-key` | no request | as today |

</intent-contract>

## Code Map

- `crates/am-app/src/accounts/change.rs` -- `change(.., replace_key, ..)`: target checks (272-386, order pinned by tests), `moved_words`, re-read under the lock (565-615), the three steps (761-892). Split out, with no change of words: the replacement's target checks, its re-read, and the three steps (used by a provider change too). It is a listed `expose_secret` and `looks_like_a_secret` site (`xtask/src/deps.rs`), so key text and those checks stay here or in `accounts.rs`.
- `crates/am-app/src/accounts/add.rs` -- `typed_key`'s shape part, `again`, and the check with its outcome in `add` (the `refused()` set per endpoint): share them with the replacement, do not copy.
- `crates/am-app/src/accounts/key_check.rs` -- `check`; the right home for the shared "check and what it says".
- `crates/am-app/src/accounts/card.rs` -- `Desk`, `CardDesk` (the trait's implementation), `no`, `blocking`, `digest`, `lock`, `settled`, `person_only`; `account_card` gives `action`, today only when the key is missing or refused, and returns early for a refused `key_use::check`.
- `crates/am-app/src/key_use.rs` -- `record_state`, `notes_after`, `unfinished`, `confirmed_at`: reuse, no change expected.
- `crates/am-server/src/accounts.rs`, `routes.rs`, `lib.rs` -- the `AccountsDesk` trait, `add` and `remove` handlers to follow, the route table, re-exports.
- `crates/am-server/tests/route_table.rs:163` -- the pinned table.
- `crates/am-e2e/tests/trust/support/account_card.rs`, `support/rule_12.rs`, `rule_12_account_card.rs`, `widening_account_card.rs` -- the rig and the pattern; tests are registered in `crates/am-e2e/Cargo.toml:518`.
- `web/src/accounts/*`, `web/src/pages/AccountsPage.tsx` (`act` shows the CLI note today), `web/e2e/server.ts`, `web/e2e/accounts.spec.ts` (helpers to follow).

## Tasks & Acceptance

**Execution (tests first, all outside `src/`):**
- [x] `crates/am-e2e/tests/trust/rule_12_account_key_replace.rs` (and its `[[test]]`) -- through the real routes and desk: REPLACE with the leak scan, REFUSED, UNPROVEN, SKIPPED, SHAPE, LOOPBACK_KEYED, REVOKED (a journaled 401), CLI_UNCHECKED.
- [x] `crates/am-e2e/tests/trust/widening_account_key_replace.rs` (and its `[[test]]`) -- ASK, NOT_CONFIRMED, CLI_TOKEN, CHANGED, CUT_SHORT, MOVED, NO_KEY, and which cards carry the button.
- [x] `crates/am-server/tests/route_table.rs` -- `POST /api/v1/accounts/replace-key`, UI class, changes state.
- [x] `web/e2e/replace-key.spec.ts` -- on `agentic-e2e`: from a Ready card, and from the revoked state (the list answer rewritten to `key-refused`; the real state is REVOKED above); old and new canary in no answer, storage, file or log; refused, unproven and skipped; no button on a keyless Account's and a local server's card; keyboard only with focus back on the button; `axeFor` in light and dark.

**Execution (code), stage A: needs none of the four frozen files. Do only this stage while the freeze stands, then stop and report.**
- [x] `crates/am-app/src/accounts/{change,add,key_check}.rs` -- the shared cores split out, no word or order changed; `accounts_change` and the older card trust tests stay green.
- [x] `crates/am-server/src/accounts.rs`, `lib.rs` -- `ReplaceAsk` {`id`}, `ReplacePlanned` {`sentence`, `host_words`, `binding`}, `plan_replace` and `replace_key(by, ask, binding, NewKey)` on `AccountsDesk`, required methods with no default. The fake desk in `accounts_api.rs` will not compile until stage B; that is expected.
- [x] `crates/am-app/src/accounts/replace_key.rs` (new), `card.rs` -- the desk's plan and commit, `action` on every keyed card.
- Check with `cargo clippy -p am-app -p am-server --lib --bins -- -D warnings`, `cargo nextest run -p am-app --test accounts_change --test accounts_remove --test accounts_keyless --test accounts_migrate --test accounts_tty` and `cargo nextest run -p am-e2e --test rule_12_account_key_replace --test widening_account_key_replace --test rule_12_account_card --test widening_account_card` (route tests stay red at 404; the button test passes or stops at a later line).

**Execution (code), stage B: only when Implementation Notes say the freeze is lifted.**
- [x] `crates/am-api/src/lib.rs` -- `ReplaceKeyBody` {`id`, `checkKey?`, `confirmToken?`, `typedId?`, `yes?`, `key?`, `keyLooksWrongOk?`} beside the add's body; then `cargo xtask gen-types`.
- [x] `crates/am-server/src/accounts.rs`, `routes.rs` -- the handler and its route.
- [x] `web/src/accounts/ReplaceDialog.tsx`, `calls.ts`, `web/src/pages/AccountsPage.tsx` -- one dialog: host, sentence, key field, "Check the key with the provider" (on), id, yes, "Replace key"; the CLI note goes.
- [x] `crates/am-server/tests/accounts_api.rs`, `web/src/pages/AccountsPage.test.tsx`, `crates/am-app/tests/accounts_card.rs` -- only once allowed: the fake desk's new methods, and any assertion of the old note or of no action on a Ready card.

**Acceptance Criteria:**
- Given a keyed Account, when its key is replaced on the card, then the store holds only the new key, the next test call sends it, and neither canary is in anything a client was sent or any file.
- Given any refusal before the three steps, when it is shown, then the stored key, its record and the file are as they were and the old key still works.
- Given the CLI's tests of `change`, when they run, then all pass unedited.

## Implementation Notes

- 2026-12-25, readings confirmed by the coordinator, to be named in the PR for the owner: (1) a keyed loopback OpenAI-compatible Account keeps the button; (2) id, yes and token; (3) an unfinished replacement is finished from the same button.
- 2026-12-25, **the freeze is lifted** (the owner's answers, relayed by the coordinator): the four files may be read and edited. In the three older test files, adding tests is fine; every changed or removed existing assertion is listed below under "Changed older assertions" with its reason, and goes in the PR body. `npm ci` in `web/` is allowed; no `npm install`, and no change to `package.json` or the lock file. After a hook misreads a read-only command, the same read may be repeated with the Read tool or as plain separate read-only commands, noted in the report. Set no `PATH` in a command.
- 2026-12-25, hook refusal while planning (nothing changed; the owner is being asked before those files are read): "PreToolUse:Bash hook error: [command hook 1]: Blocked: the hook cannot tell whether this command makes a git commit: it runs the script /struct AccountCardDto/,$p, which the hook cannot find. Run git commit yourself, in plain form and alone, and run a script only when it is the main checkout's committed copy or names no git commit. Command refused."

- 2026-12-25, stage A done, stopped for the freeze. The five `am-app` suites: 151 passed. The whole of `am-e2e`: 1474 passed, 16 failed, all 16 in the two new files at the missing route (404); the button test now passes. The desk's `plan_replace` and `replace_key` compile but no test has run them yet: that starts with stage B's route.
- 2026-12-25, slip in stage A: one `grep -rn "AccountsDesk" crates -l` searched the frozen Rust files too. It printed file names only (`crates/am-app/tests/accounts_card.rs` among them), no contents; later searches named their directories.

- 2026-12-25, stage B built. One older browser test is still red: `accounts.spec.ts:333` "adding and removing need no mouse…", failed in both full runs (22 of 23 pass). It types the yes in the Remove dialog without waiting for the first answer, and `RemoveDialog` clears a yes typed before that answer (5.5a's rule, not changed here). A temporary probe spec, since deleted, showed it: with the answer held back 800 ms the yes is empty and Remove stays disabled; after waiting for the sentence it is enabled. `accounts.spec.ts` is not edited: this is the known race DR-442, fixed in story 5.25 (coordinator). `replace-key.spec.ts:283` had the same gap; it now waits for the host line before typing.
- 2026-12-25, after stage B: closing the Replace dialog reads the cards again, since a replacement cut short has changed the card. Its page test "shows the card as it is now when a replacement cut short is closed" was seen red first (1 failed, 33 passed: the card still said "Ready" with the old key's last four).
- 2026-12-25, after review: the note above no longer holds. A refused second call now reads the cards again, whether or not the dialog is still open, and the page says why when it was closed; closing reads nothing. Red run before the fix, `npm test -- src/pages/AccountsPage.test.tsx`:

```
      Tests  2 failed | 34 passed (36)
     × says on the page why it was refused after the dialog was closed, and leaves another dialog alone
     × reads nothing again when it is cancelled with nothing sent
AssertionError: expected '' to contain 'The old key was deleted'
AssertionError: expected 2 to be 1 // Object.is equality
```

  After it: 36 passed. "shows the card as it is now when a replacement cut short is closed" sets its new cards inside `confirmed` now, asserts what it did, and also that the page's note stays empty while the dialog is open.
- 2026-12-25, after review: `an_account_never_confirmed_here_is_confirmed_by_its_new_key` added to `widening_account_key_replace.rs`. It was green at once, with no `src/` change for it (10 of 10 in the file pass), so there is no red run. The MOVED test's writing of the file moved into a helper both use; its assertions are the same.
- 2026-12-25, second review round, red runs before the fixes. `npm test -- src/pages/AccountsPage.test.tsx`:

```
      Tests  3 failed | 36 passed (39)
     × says also why it cannot be tried again, when the next first call is refused
     × says on the page that something changed, only when the dialog was closed meanwhile
     × says the key may be replaced all the same when the connection is lost, in the dialog and on the page
AssertionError: expected 'This Mac\'s Accounts changed.' to be 'This Mac\'s Accounts changed. The key…'
AssertionError: expected '' to contain 'Something changed since this was show…'
AssertionError: expected 'Could not reach the local server. Che…' to contain 'may already have been replaced'
```

  `cargo nextest run --no-fail-fast -p am-e2e --test widening_account_key_replace`: 9 passed, 1 failed, `an_account_never_confirmed_here_is_confirmed_by_its_new_key`, at the new pin of "Any key stored under 'anthropic-canary' is deleted from this Mac's Keychain" (it stopped there, so the pin of the success words was not seen red by itself). After the fixes: 39 page tests, 19 in the two trust files and 38 in `accounts_card` pass. The new replacement in `card.rs`'s `sentence_case` has no test of its own.
- 2026-12-25: the first `npm ci` here ran without `--ignore-scripts`, which the gate's recipe has; any later one uses it.

- 2026-12-25, **the owner's two answers on PR #282** (relayed by the coordinator): (4) Replace key… on projects with an enabled stdio or loopback MCP server or a `render: true` Source: yes, as built. (5) An Account never confirmed on this Mac: the card refuses the replacement, in words, with no request and no token; first confirmation stays in the change flow of story 5.22. The plan was reopened for (5); the matrix has a new row, UNCONFIRMED. "Never confirmed" is taken as "no live confirmation record": listed unconfirmed by `accounts migrate`, or a provider change cut short, are refused too. A key replacement cut short is still finished from the button (reading 3). The card keeps its button (every keyed Account), and its own words already say to confirm in a terminal.

### Red run, the refusal of an Account with no confirmation (2026-12-25, before the `src/` change)

`cargo nextest run --no-fail-fast -p am-e2e --test widening_account_key_replace`

```
     Summary [   1.455s] 10 tests run: 9 passed, 1 failed, 0 skipped
        FAIL am-e2e::widening_account_key_replace an_account_never_confirmed_here_is_not_confirmed_by_a_new_key
thread 'an_account_never_confirmed_here_is_not_confirmed_by_a_new_key' panicked at crates/am-e2e/tests/trust/widening_account_key_replace.rs:442:9:
assertion `left == right` failed: {"expiresAt":...,"hostWords":"Calls will go to api.anthropic.com",...,"sentence":"Replacing the key of the Account 'anthropic-canary' (provider anthropic) on this Mac, ...
  left: 202
 right: 400
```

A second new test, for a provider change cut short, failed only on its wording: that case was already refused as a moved destination. It was dropped.

### Red run, the security review's F1 and F3 (2026-12-25, before the `src/` change)

`cargo nextest run --no-fail-fast -p am-e2e --test widening_account_key_replace`

```
     Summary [   2.442s] 13 tests run: 10 passed, 3 failed, 0 skipped
        FAIL am-e2e::widening_account_key_replace a_confirmation_lost_while_the_key_is_checked_stops_the_replacement
        FAIL am-e2e::widening_account_key_replace a_confirmation_lost_after_the_token_stops_the_replacement
        FAIL am-e2e::widening_account_key_replace no_account_without_a_live_confirmation_gets_a_new_key
thread 'a_confirmation_lost_while_the_key_is_checked_stops_the_replacement' panicked at crates/am-e2e/tests/trust/widening_account_key_replace.rs:607:9:
assertion `left == right` failed: true: {"entryId":...,"keyCheck":"200","models":[],"words":"Replaced the key of the Account 'anthropic-canary' ...
  left: 200
 right: 409
thread 'a_confirmation_lost_after_the_token_stops_the_replacement' panicked at crates/am-e2e/tests/trust/widening_account_key_replace.rs:556:9:
a write cut short: {"entryId":...,"keyCheck":"200",...,"words":"Replaced the key of the Account 'anthropic-canary' ...
thread 'no_account_without_a_live_confirmation_gets_a_new_key' panicked at crates/am-e2e/tests/trust/widening_account_key_replace.rs:513:9:
assertion `left == right` failed: a write cut short: {...,"hostWords":"Calls will go to api.anthropic.com",...
  left: 202
 right: 400
```

A run just before it, with the first test's loop the other way round, failed the same way for its other case (`false: ... left: 200, right: 409`). The cases "listed unconfirmed" and "a change cut short" were already refused: they close the test gap F3 and were never red.

### Red run, a replacement cut short in its last step (2026-12-25, second security review, before the `src/` change)

`cargo nextest run --no-fail-fast -p am-e2e --test widening_account_key_replace`

```
     Summary [   3.001s] 14 tests run: 13 passed, 1 failed, 0 skipped
        FAIL am-e2e::widening_account_key_replace a_replacement_cut_short_in_its_last_step_is_finished_from_its_button
thread 'a_replacement_cut_short_in_its_last_step_is_finished_from_its_button' panicked at crates/am-e2e/tests/trust/support/account_card.rs:218:9:
assertion `left == right` failed: HTTP/1.1 400 Bad Request
```

The failing call is the first call of the second try, which must give a token (202).

### Red run, a confirmation begun in the terminal (2026-12-26, the owner's condition on F2, before the `src/` change)

`cargo nextest run --no-fail-fast -p am-e2e --test widening_account_key_replace`

```
     Summary [   3.483s] 15 tests run: 14 passed, 1 failed, 0 skipped
        FAIL am-e2e::widening_account_key_replace a_confirmation_begun_in_the_terminal_is_finished_only_in_plain_words
thread 'a_confirmation_begun_in_the_terminal_is_finished_only_in_plain_words' panicked at crates/am-e2e/tests/trust/widening_account_key_replace.rs:566:9:
never confirmed: {"action":"Replace key…",...,"state":"unknown","usedBy":[],"words":"A replacement of its key did not finish, so no key is used for this Account until you finish it: Replace key…, or `agentic accounts change anthropic-canary --new-key` in a terminal, typing the new key again."}
```

It stopped at the card's words, so the sentence's were not seen red by themselves. The page test (`AccountsPage.test.tsx`, "says plainly that a confirmation begun in the terminal is finished here, and only Replace key finishes it") passed at once, 40 of 40: the click was already needed, and the page shows the server's words. It pins both.

### Red run, browser spec (2026-12-25, after stage A, before any `web/src` change)

Before it: `npm ci`, `npm run build` in `web/` and `cargo build -p am-e2e --bin agentic-e2e --features e2e-server`. A first run, without `npm run build`, failed 9 of 9 at the pairing field, because no UI was embedded; it proves nothing and is not this red run.

`AM_E2E_CHANNEL=chrome npm run e2e -- replace-key.spec.ts --timeout 15000`

```
  ✘  1 replace-key.spec.ts:106:1 › a Ready card's key is replaced, and neither key is anywhere but the Keychain
  ✘  2 replace-key.spec.ts:170:1 › a card whose key the provider refused is Ready once it is replaced
  ✘  3 replace-key.spec.ts:199:3 › a refused new key › says so, keeps the old key and empties the field; the check cannot be skipped now
  ✘  4 replace-key.spec.ts:220:3 › a refused new key › is never asked about when the check was skipped before it ran
  ✘  5 replace-key.spec.ts:231:3 › a refused new key › a key typed and not sent is gone when the dialog is closed
  ✘  6 replace-key.spec.ts:248:3 › a check that proves nothing › saves the key and says it couldn't check it, by the status alone
  ✓  7 replace-key.spec.ts:261:1 › a keyless Account and a local server have no Replace key button
  ✘  8 replace-key.spec.ts:283:1 › replacing needs no mouse, and focus returns to the button
  ✘  9 replace-key.spec.ts:319:1 › the Replace key dialog is axe clean in light and dark
    Locator: getByRole('dialog', { name: 'Replace the key of cloud' })
    Error: element(s) not found
  8 failed
  1 passed (1.4m)
```

All eight stop at the missing dialog. The seventh passes since stage A put the button on keyed cards.

### Changed older assertions

One, in `web/src/pages/AccountsPage.test.tsx`, "the Account cards":

- Test: "say how a refused key is replaced", now "open the dialog that replaces a refused key, and name no command".
- Old: `expect((await screen.findByRole("status")).textContent).toContain("agentic accounts change cloud --new-key")` after pressing "Replace key…".
- New: the dialog "Replace the key of cloud" opens, and the page's text does not contain "agentic accounts change".
- Reason: the plan replaces the note that names the command with the dialog.

In `crates/am-server/tests/accounts_api.rs` the fake desk got the two new trait methods and its `commits()` helper also lists `replace …` lines; no existing assertion changed. In `crates/am-app/tests/accounts_card.rs` one test was added and none changed. No existing assertion pinned the two reworded sentences ("only a person changes this Mac's Accounts…", "…is stored only once it is checked").

After the owner's answer (5), in this story's own `widening_account_key_replace.rs`: `an_account_never_confirmed_here_is_confirmed_by_its_new_key` (202, a sentence saying it also confirms, then 200) is replaced by `an_account_never_confirmed_here_is_not_confirmed_by_a_new_key` (400, no token). Its two pins of wording, "Any key stored under…" and "no older one is left there", moved to the ASK and NOT_CONFIRMED tests.

### Red run, stage B tests (2026-12-25, before the route, the API type and any `web/src` change but the test file)

`cargo nextest run --no-fail-fast -p am-server --test accounts_api --test route_table`

```
     Summary [   0.338s] 30 tests run: 22 passed, 8 failed, 0 skipped
        FAIL am-server::route_table the_table_holds_exactly_the_shipped_routes
        FAIL am-server::accounts_api a_replacement_is_refused_to_the_cli_without_a_socket_and_without_a_desk
        FAIL am-server::accounts_api a_replacement_needs_the_id_typed_exactly_and_a_yes
        FAIL am-server::accounts_api a_replacements_token_is_bound_to_the_choice_about_the_check
        FAIL am-server::accounts_api a_replacement_takes_only_its_own_token
        FAIL am-server::accounts_api a_replacement_that_cannot_be_read_is_refused_and_not_repeated
        FAIL am-server::accounts_api a_replacement_is_two_calls_and_the_key_comes_only_with_the_token
        FAIL am-server::accounts_api a_refused_replacement_keeps_the_desks_words
    assertion `left == right` failed: {"code":"not-found","message":"There is nothing at this address."}
```

`npm test -- src/pages/AccountsPage.test.tsx`

```
      Tests  8 failed | 25 passed (33)
     × open the dialog that replaces a refused key, and name no command
     × says what is done, needs the id and a yes, and gives the focus back to the card's button
     × empties the field on a refused key, asks for a new yes, and the check cannot be turned off
     × asks again when the check is turned off, and keeps what was typed
     × takes an unusual-looking key only after a yes to it, and asks about the next one again
     × forgets a key that was typed and not sent when it is closed
     × shows a changed sentence instead of confirming it, and asks for the id and the yes again
     × says why a key cannot be replaced here, and replaces nothing
TestingLibraryElementError: Unable to find role="dialog" and name "Replace the key of cloud"
```

`only_a_person_replaces_a_key` in `accounts_card.rs` was never red: the desk it calls was built in stage A.

### Red run (2026-12-25, tests only, no `src/` file touched)

Command 1:

```
export CARGO_TARGET_DIR=~/cargo-target/s521
cargo nextest run --no-fail-fast -p am-e2e --test rule_12_account_key_replace --test widening_account_key_replace --test rule_12_account_card --test widening_account_card
```

```
     Summary [   3.160s] 28 tests run: 11 passed, 17 failed, 0 skipped
        FAIL am-e2e::rule_12_account_key_replace a_refused_key_changes_nothing_and_the_old_one_still_works
        FAIL am-e2e::rule_12_account_key_replace a_skipped_check_asks_nobody_and_is_recorded
        FAIL am-e2e::rule_12_account_key_replace a_check_that_proves_nothing_saves_the_key_and_says_so
        FAIL am-e2e::rule_12_account_key_replace a_key_of_the_wrong_shape_is_refused_and_not_repeated
        FAIL am-e2e::rule_12_account_key_replace a_replacement_checks_deletes_sets_and_records_and_reads_nothing
        FAIL am-e2e::rule_12_account_key_replace neither_key_is_in_anything_but_the_keychain
        FAIL am-e2e::rule_12_account_key_replace a_keyed_server_on_this_mac_is_checked_at_its_own_address
        FAIL am-e2e::rule_12_account_key_replace replacing_a_revoked_key_makes_the_card_ready
        FAIL am-e2e::widening_account_key_replace a_replacement_cut_short_is_finished_from_the_same_button
        FAIL am-e2e::widening_account_key_replace a_change_while_the_key_is_checked_stops_it
        FAIL am-e2e::widening_account_key_replace a_change_between_the_calls_stops_it
        FAIL am-e2e::widening_account_key_replace a_moved_destination_is_never_confirmed_by_a_new_key
        FAIL am-e2e::widening_account_key_replace no_replacement_without_its_token_the_id_and_the_yes
        FAIL am-e2e::widening_account_key_replace an_account_with_no_key_has_none_to_replace
        FAIL am-e2e::widening_account_key_replace every_keyed_account_in_the_file_has_the_button_and_no_other_card
        FAIL am-e2e::widening_account_key_replace the_cli_token_never_replaces_a_key
        FAIL am-e2e::widening_account_key_replace the_first_call_says_everything_and_does_nothing
error: test run failed
```

First failure lines (the first call of every replacement, at `support/account_card.rs:218`, is the first of these for 11 of the 17):

```
thread 'a_refused_key_changes_nothing_and_the_old_one_still_works' panicked at crates/am-e2e/tests/trust/support/account_card.rs:218:9:
assertion `left == right` failed: HTTP/1.1 404 Not Found
thread 'a_keyed_server_on_this_mac_is_checked_at_its_own_address' panicked at crates/am-e2e/tests/trust/rule_12_account_key_replace.rs:544:5:
assertion `left == right` failed: {"action":null,"host":"127.0.0.1:8080","id":"llama",...,"state":"ready","usedBy":[],"words":null}
  left: Null
 right: "Replace key…"
thread 'a_moved_destination_is_never_confirmed_by_a_new_key' panicked at crates/am-e2e/tests/trust/widening_account_key_replace.rs:429:5:
assertion `left == right` failed: {"code":"not-found","message":"There is nothing at this address."}
  left: 404
 right: 400
thread 'no_replacement_without_its_token_the_id_and_the_yes' panicked at crates/am-e2e/tests/trust/widening_account_key_replace.rs:174:5:
no token: {"code":"not-found","message":"There is nothing at this address."}
thread 'the_cli_token_never_replaces_a_key' panicked at crates/am-e2e/tests/trust/widening_account_key_replace.rs:249:9:
assertion `left == right` failed: {"code":"not-found","message":"There is nothing at this address."}
  left: 404
 right: 403
```

The 11 that pass: the 10 older card tests, and `the_command_still_asks_nobody_about_the_key` (CLI_UNCHECKED: the command's behaviour does not change).

Command 2: `cargo nextest run --no-fail-fast -p am-server --test route_table`

```
     Summary [   0.092s] 4 tests run: 3 passed, 1 failed, 0 skipped
        FAIL am-server::route_table the_table_holds_exactly_the_shipped_routes
thread 'the_table_holds_exactly_the_shipped_routes' panicked at crates/am-server/tests/route_table.rs:300:5:
assertion `left == right` failed
```

(At that time; both paragraphs below were settled later the same day, see the notes and red runs above.) Not run red: `web/e2e/replace-key.spec.ts` is written but was never run, type-checked or linted (`web/node_modules` is not installed in this worktree, and a hook refused the look at `web/` that came first). Refusal, in full: "PreToolUse:Bash hook error: [command hook 1]: Blocked: this command sets PATH, which makes git run a program or read other config, so the hook cannot tell whether it commits. Command refused." Nothing was tried another way.

Not written: the rewrites of `crates/am-app/tests/accounts_card.rs`, `crates/am-server/tests/accounts_api.rs` and `web/src/pages/AccountsPage.test.tsx`, which wait for the owner's answer above (the last is also under `src/`).

## Plan Change Log

## Review Triage Log

### 2026-12-25 — Review pass
- verdicts: 3 findings — high 0, medium 2, low 1, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` A replacement refused or cut short after the dialog was closed is never reported, and the card can stay "Ready" — real: `send` returns silently once `latest` moved, and the page re-read at closing, before the commit ended. Fixed: the dialog tells the page of every refused second call; the page reads the cards again and shows the words when the dialog is closed.
  - `[medium]` `[patch]` Replacing the key of a never-confirmed Account also confirms it, with no test and no word in the PR — the behaviour is AD-15's for `change --new-key`, which the ticket asks for; the missing test is added, and the PR names it as a fourth reading beside 5.5b. The card's older words for that state (confirm it in a terminal) stay true and belong to 5.5b.
  - `[low]` `[patch]` Cancelling an untouched dialog asks the local servers again — real, from `closeReplace`; removed with the first fix.
- owner's check of the older test files: every changed or removed existing assertion is listed above, and the reasons hold.

### 2026-12-25 — Review pass, round 2
- verdicts: 7 findings — high 0, medium 2, low 5, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` A refused re-ask after a refused second call is silent and leaves a disabled button — real: `describe(…, keepError)` dropped its words. Fixed: they are shown after the first error.
  - `[low]` `[patch]` A `changed` outcome after the dialog was closed is not reported — real, nothing is replaced then. Fixed through the same callback.
  - `[medium]` `[patch]` A connection lost during the second call does not say that the key may have been replaced or deleted — real: the server finishes in its own task. Fixed: a sentence for that code.
  - `[low]` `[patch]` The card's words state a deletion that may not have happened (key-missing, never confirmed) — real; the Keychain is never read, so the words are now true either way. The CLI's are unchanged.
  - `[low]` `[patch]` "after this command last checked it" reaches a card — real, from `write_words`. Fixed in `sentence_case`.
  - `[low]` `[patch]` Stale module doc in accounts.rs — fixed.
  - `[low]` `[reject]` The three History stops of `replace_entry` have no test through the card — true, but the matrix names the two Keychain stops, both tested; the others share their `ended` and `replaced` words, and reaching them needs a new failing store in the rig.
- noted by the reviewer, no finding: the card does not carry the CLI's refusal for projects with an owner-run child; AD-15 says so for the card's add and remove, with a reason that holds here too. Named in the PR for the owner.
- owner's check of the older test files: every changed or removed existing assertion is listed above, and the reasons hold.

### 2026-12-25 — Security review of the refusal and the merges (separate reviewer, relayed by the coordinator)
- verdicts: 3 findings, all low; the merges 9ff37bb and 85fa324 are clean
- findings:
  - `[low]` `[patch]` F1: the refusal was checked only before the token and the key check; a write settled under the lock (`accounts migrate` cut short) could end the confirmation and the replacement then gave a new one. Real, seen red. Fixed: under the lock the live record, or the key replacement cut short that this one finishes, is asked for again; and the first call refuses while a write of the file is not settled, so no key is sent either. The review proposed carrying `finishes` from the plan; it is read again instead, since the settled write can end that too (the test's second case).
  - `[low]` `[patch]` F3: no card test for an Account listed unconfirmed, a change cut short at the same destination, or a confirmation lost after the token. Added.
  - `[low]` `[owner]` F2: a first confirmation begun in a terminal with `--new-key` and cut short can be finished on the card. Asked in the PR. Owner, 2026-12-26: accepted as built, on condition that the card says plainly "Finish the confirmation you started in the terminal for <Account> → <destination>" and needs a click. The click was already needed; the words are new (matrix BEGUN_IN_TERMINAL).

### 2026-12-25 — Security review of the fix (84d1cb4)
- verdicts: 1 finding, low; no security defect
- findings:
  - `[low]` `[patch]` A replacement cut short in its last step leaves its own write unsettled, so the first call refused it, though the card says to finish it there. Real, seen red. Fixed: the first call goes on when every unsettled write only records the new key of this same Account (the pending write carries that record), and the second call's lock settles it, as before F1's fix. Not settled in the first call, which writes nothing (AD-15, the matrix's ASK).

## Auto Run Result

- **Summary:** every keyed Account's card has "Replace key…": one dialog, the new key checked first, then the command line's own three steps, now shared.
- **Files:** `am-api` (`ReplaceKeyBody`), `am-server` (route, handler, desk trait), `am-app` (`accounts/{change,add,key_check,card,replace_key}.rs`), `web/src/accounts/{ReplaceDialog,KeyFields,AddDialog,RemoveDialog}.tsx`, `calls.ts`, `AccountsPage.tsx`, generated types, tests.
- **Review:** two rounds, 10 findings: 9 patched (medium 4, low 5), 1 low rejected (reason in the log). One older gap deferred (frontmatter). No follow-up review recommended: no patched finding was high.
- **Verification (last run, after the round 2 patches):** `am-api`, `am-app`, `am-server`, `am-e2e`: 2646 of 2647 passed, 6 skipped. The failure was our own `a_change_while_the_key_is_checked_stops_it`, which relied on a 4 s reply delay on a loaded machine; the reply is now held until the change is done, and the two new trust files pass (19). Clippy, fmt, check-deps and `gen-types --check` clean. Web: 262 unit tests, 23 of 23 browser tests in Chrome (DR-442's test failed in the three valid runs before that one). Not run in WebKit, Firefox or Edge: CI does.
- **After the owner's answers (2026-12-25):** the card refuses an Account with no confirmation (`accounts/replace_key.rs`, one comment and a visibility in `change.rs`, the module doc in `accounts.rs`, one trust test replaced). A security review followed; its F1 and F3 are fixed (log above).
- **After the owner's condition on F2 (2026-12-26):** words only, on the card and in the dialog's sentence (`key_use.rs`, `accounts/{replace_key,card}.rs`), one trust test and one page test added, one assertion added to an existing trust test. No route, API type, permission or command-line change. The four card trust files pass (34 tests) and the page's 40. The first gate failed on check-deps (4 tests): `replace_key.rs` named a redaction check itself; it now uses `change::holds_a_key`, and the check's file list is unchanged. No separate review of it yet.
- **Merge of `origin/main` (0a15e42; stories 5.4 and 5.25):** conflicts only in `am-server/src/routes.rs` and `am-server/tests/route_table.rs`, where both sides added routes at the same place; both kept. On the merged tree: clippy, fmt, check-deps and `gen-types --check` clean, 279 web unit tests, 36 of 36 browser tests in Chrome (`accounts`, `replace-key`, `model-picker`), DR-442's test included; the commit gate runs every Rust test.
- **Residual risks:** A connection lost while an expiring token is renewed also says that the key may have been replaced, though it was not sent.

## Design Notes

- The revoked state in the browser test is a rewritten list answer: a real one needs a run on a cloud Account in a project that has recorded its destination, which `agentic-e2e` cannot set up without the hold flow. The Rust test covers the real journal.
- The replacement's failure words after step 1 say where to finish; the CLI passes its own command, the card passes both.

## Verification

**Commands** (each after `export CARGO_TARGET_DIR=~/cargo-target/s521`):
- `cargo nextest run -p am-e2e --test rule_12_account_key_replace --test widening_account_key_replace --test rule_12_account_card --test widening_account_card` -- expected: all pass
- `cargo nextest run -p am-app -p am-server` -- expected: all pass
- `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`, `cargo xtask check-deps`, `cargo xtask gen-types --check` -- expected: clean
- `cargo build -p am-e2e --bin agentic-e2e --features e2e-server`, then in `web/`: `npm run typecheck`, `npm test`, `AM_E2E_CHANNEL=chrome npm run e2e -- accounts.spec.ts replace-key.spec.ts` -- expected: all pass

## Finishes

- finished 2026-12-25T11:03:52Z, source 7dd005d72df7
- finished 2026-12-25T14:41:39Z, source f68cef4b5de2
- finished 2026-12-25T15:33:54Z, source 9fd5b1fd9514
- finished 2026-12-25T15:45:44Z, source 9fd5b1fd9514
- finished 2026-12-25T15:46:14Z, source bbe1867f872a
- finished 2026-12-25T16:08:08Z, source d5ec5580cb3d
- finished 2026-12-25T19:46:29Z, source d77589387cee
- finished 2026-12-25T20:02:38Z, source bb3ba4e3e3f4
