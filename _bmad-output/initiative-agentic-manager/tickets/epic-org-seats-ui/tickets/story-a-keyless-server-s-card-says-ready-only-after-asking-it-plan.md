---
title: "A keyless server's card says Ready only after asking it"
type: feature
ticket: 24
created: '2026-12-26'
status: built
baseline_revision: 'b0e822a1892cffc52ef365b31c1048f4c4dbe1c3'
route: full
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick, quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: [oversized]
deferred: []
source_seal: 689abf285f6d5dff2a75a5e882f634a742cfed0bb19a642fdbe020a651eccc6f
---

<intent-contract>

## Intent

**Problem:** The card of a keyless Account the person added (`openai-compatible` or `ollama` on this Mac's loopback address) reads "Ready" as soon as its setup is in order, so a stopped server also reads "Ready" (DR-433).

**Approach:** The page asks each such server for its model list, once, when the page opens, on Check again and after a change on the page. The card says "Ready" only when the server answered with a model; until then it says "Checking…".

## Boundaries & Constraints

**Always:**
- One model-list GET (AD-15 *A keyless add*): no credential, only to the Account's confirmed loopback address, never the app's own port, no redirect to another host followed, an error body never read or shown, nothing recorded.
- No Keychain call of any kind for the check. A keyed, unconfirmed, unfinished or missing Account is not asked.
- A server that never answers delays its own card only, for at most 3 s (discovery's `Limits::per_request`, as `accounts list`).
- Remove is on the card in every state (an unfinished removal keeps Finish removing); Change… stays as it is.
- `/api/v1/accounts/{id}/health` is a new UI-class read: an owner decision, named in the PR body.

**Never:** asking on a timer or in the background; a change to `accounts list`; showing or keeping the server's models (DR-434); an edit of the Change, Confirm or Migrate code; a new dependency; department words in `crates/` or `web/src`; edits of the register, tickets, architecture or UX.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| LIST | a confirmed keyless Account, either provider | its card is `checking`, action Check again; the list sends nothing to it | none |
| READY | health asked, a list with a model | `ready`, no words, exactly one GET, no credential | none |
| STOPPED | connection refused | `not-running`, what to start, Check again; asked again once it runs: `ready` | never `ready` |
| SILENT | no answer, head or body | `not-running` within 3 s; the list and other cards come without waiting | none |
| NO_MODEL | `{"data":[]}`; `{"object":"list","data":null}` | `no-model` with what to do | none |
| STATUS | 500 or 401 whose body echoes a canary | `unknown`, words name the HTTP status; the canary is nowhere | body not read |
| NOT_A_LIST | 200 with HTML, `{}`, `[]`, entries with no id, or over the size cap | `unknown`, in words | none |
| REDIRECT | 307 to another host, port or scheme, a canary in the location | `unknown`, in words; the other host gets nothing; no canary shown | none |
| OWN_PORT | the Account's port is now the app's own | `unknown`, in words; nothing sent | none |
| KEYED | health asked for an Account with a key | refused `account-invalid`; no request, no Keychain call | words |
| NOT_ASKED | unconfirmed, removal unfinished, hand edit waiting | its card as the list gives it; nothing sent | none |
| GONE | an id the file does not hold, a reserved id | 404 `account-not-found`; nothing sent | words |
| GUARD | the CLI token, or no session | refused as every UI-class read; the desk is not reached | none |

</intent-contract>

## Code Map

- `crates/am-app/src/accounts/card.rs` -- `account_card` sets `ready` for `KeyState::None` (the bug); `account_cards` builds each card in a closure; `local_card`; `CHECK_AGAIN`; `Desk`, `no`, `blocking`, `sentence_case`. The key check's client is `desk.check_egress`.
- `crates/am-app/src/accounts/key_check.rs` -- `check` is the one model-list GET (paths, `OneAccount` directory with the app's own ports, `OneKey` store, timeout, body cap). Reuse it: split its request into `ask`, keep the add's outcomes the same.
- `crates/am-app/src/key_use.rs` -- `check` gives `Confirmed { endpoint, key, .. }`. Read only.
- `crates/am-app/src/egress.rs` -- `ProjectDirectory::for_accounts(places).own_ports()`, `own_server_words`. Read only.
- `crates/am-api/src/lib.rs` `AccountCardDto`; `web/src/api/generated/` comes from `cargo xtask gen-types`.
- `crates/am-server/src/accounts.rs` (`AccountsDesk`, `list`), `src/routes.rs` (`shipped`), `tests/route_table.rs`, `tests/accounts_api.rs` (`Fake`).
- `web/src/pages/AccountsPage.tsx`, `web/src/accounts/calls.ts`, `accounts.css`. `card.action === CHECK_AGAIN` now stands for "built-in server"; that must become `card.builtIn`.
- Tests: `crates/am-app/tests/accounts_card.rs` (`env()`, `compatible`, `no_key`, `env.check` is the check's FakeEgress, `env.calls()` the Keychain calls); `crates/am-e2e/tests/trust/rule_12_account_card.rs` over `support/account_card.rs` (real `NetEgress` on a scripted wire: `hops()`, `hold`, `Reply`); `web/src/pages/AccountsPage.test.tsx`; `web/e2e/accounts.spec.ts` with `web/e2e/server.ts` (`answers`, `served.answer`, `served.log`; an address with no answer is a refused connection).

## Tasks & Acceptance

**Execution (tests first, outside `src/`):**
- [x] `crates/am-app/tests/accounts_card.rs` -- every desk row of the matrix for both providers through `desk.card_health(id)`; update the one older assertion that a confirmed keyless card is `ready` from the list (it is `checking`)
- [x] `crates/am-e2e/tests/trust/rule_12_account_card.rs` -- over the real client: READY's one hop with no credential, REDIRECT (nothing to the other host, no lookup), STATUS with a canary, SILENT with paused or bounded time while the list answers; no Keychain call. It belongs to this file: same routes, desk and wire
- [x] `crates/am-server/tests/route_table.rs`, `accounts_api.rs` -- the new route, its class, the desk call it makes, a refusal's status, an Account called `add`
- [x] `web/e2e/accounts.spec.ts` -- opening asks once; stopped, then Check again by keyboard alone picks it up; no model; Remove on a Not running card; a held health answer leaves the other cards shown; axe light and dark on a Not running card
- [x] `web/src/pages/AccountsPage.test.tsx`, `web/src/accounts/dialogs.test.tsx` -- vitest lives under `web/src/`, so these are written after the red run is logged: they are not part of it. Checking until answered; one ask per open; a late answer of an older read is dropped; a second press while asking sends nothing; a failed ask is not Ready

**Execution (source):**
- [x] `crates/am-api/src/lib.rs` -- `AccountCardDto.built_in: bool` (LM Studio's and Ollama's own cards) and the state `checking` in its doc; then `cargo xtask gen-types`
- [x] `crates/am-app/src/accounts/key_check.rs` -- `ask(...)`, with the time limit as an argument, answers `Status(u16)`, `List(body)`, `Moved` (blocked), `Silent` (network error or time out) or `Unusable`; `check` maps it to what it gave before
- [x] `crates/am-app/src/accounts/server_health.rs` (new) -- `card_health(desk, id)`: the refusals, the card as the list gives it, one `ask` when it is `checking`, the state and words
- [x] `crates/am-app/src/accounts/card.rs` -- `checking` with Check again for a confirmed keyless Account; one shared way to build one Account's card; `built_in`
- [x] `crates/am-server/src/accounts.rs`, `routes.rs` -- `AccountsDesk::card_health(&self, id: String) -> BoxFuture<Result<AccountCardDto, AccountRefusal>>`; `GET /api/v1/accounts/{id}/health`, UI class
- [x] `web/src/accounts/calls.ts`, `web/src/pages/AccountsPage.tsx`, `accounts.css` -- `healthPath(id)`; after each read, ask every `checking` card on its own; Check again on such a card asks that server only and the card reads Checking… meanwhile, its button staying in place and focused

**Acceptance Criteria:**
- Given a page with a keyless Account whose server is stopped, when it opens, then the card never reads "Ready" at any moment.
- Given a keyless Account in any state but an unfinished removal, when its card shows, then Remove is on it and works.
- Given the Accounts page left open, when nobody presses anything, then no server is asked again.
- Given `agentic accounts list`, when a keyless Account exists, then its output is what it was.

## Implementation Notes

### Red run

2026-12-26, before any `src/` change. Each Rust command ran in this worktree after `export CARGO_TARGET_DIR=~/cargo-target/s524`. Every block is what the tool printed; a run too long to paste whole is given in separate blocks, and the text between them says what is left out.

`cargo nextest run -p am-app --test accounts_card` (the desk rows; the file does not compile without `card_health` and `built_in`, so none of its tests ran):

```text
error[E0599]: no method named `card_health` found for reference `&Arc<dyn AccountsDesk>` in the current scope
    --> crates/am-app/tests/accounts_card.rs:1885:10
     |
1885 |     desk.card_health(id.into()).await.map_err(told).unwrap()
     |          ^^^^^^^^^^^ method not found in `&Arc<dyn AccountsDesk>`

error[E0609]: no field `built_in` on type `&AccountCardDto`
    --> crates/am-app/tests/accounts_card.rs:1915:20
     |
1915 |         assert!(!c.built_in, "{}", server.id);
     |                    ^^^^^^^^ unknown field
     |
     = note: available fields are: `id`, `provider`, `name`, `on_this_mac`, `host` ... and 8 others

error[E0609]: no field `built_in` on type `&AccountCardDto`
    --> crates/am-app/tests/accounts_card.rs:1917:34
     |
1917 |     assert!(!card(&all, "cloud").built_in);
     |                                  ^^^^^^^^ unknown field
     |
     = note: available fields are: `id`, `provider`, `name`, `on_this_mac`, `host` ... and 8 others

error[E0609]: no field `built_in` on type `&AccountCardDto`
    --> crates/am-app/tests/accounts_card.rs:1919:32
     |
1919 |         assert!(card(&all, id).built_in, "{id}");
     |                                ^^^^^^^^ unknown field
     |
     = note: available fields are: `id`, `provider`, `name`, `on_this_mac`, `host` ... and 8 others

error[E0599]: no method named `card_health` found for struct `Arc<dyn AccountsDesk>` in the current scope
    --> crates/am-app/tests/accounts_card.rs:2193:28
     |
2193 |         let refused = desk.card_health(id.into()).await.expect_err(id);
     |                            ^^^^^^^^^^^ method not found in `Arc<dyn AccountsDesk>`

error[E0599]: no method named `card_health` found for struct `Arc<dyn AccountsDesk>` in the current scope
    --> crates/am-app/tests/accounts_card.rs:2252:28
     |
2252 |         let refused = desk.card_health(id.into()).await.expect_err(id);
     |                            ^^^^^^^^^^^ method not found in `Arc<dyn AccountsDesk>`

Some errors have detailed explanations: E0599, E0609.
For more information about an error, try `rustc --explain E0599`.
error: could not compile `am-app` (test "accounts_card") due to 6 previous errors
```

`cargo nextest run -p am-server --test accounts_api` (does not compile either):

```text
error[E0407]: method `card_health` is not a member of trait `AccountsDesk`
   --> crates/am-server/tests/accounts_api.rs:191:5
    |
191 | /     fn card_health(&self, id: String) -> BoxFuture<Result<AccountCardDto, AccountRefusal>> {
192 | |         self.note(format!("health {id}"));
193 | |         let refuse = *self.refuse_plan.lock().unwrap();
194 | |         Box::pin(async move {
...   |
215 | |         })
216 | |     }
    | |_____^ not a member of trait `AccountsDesk`

error[E0560]: struct `AccountCardDto` has no field named `built_in`
   --> crates/am-server/tests/accounts_api.rs:178:21
    |
178 |                     built_in: false,
    |                     ^^^^^^^^ `AccountCardDto` does not have this field
    |
    = note: all struct fields are already assigned

error[E0560]: struct `AccountCardDto` has no field named `built_in`
   --> crates/am-server/tests/accounts_api.rs:213:17
    |
213 |                 built_in: false,
    |                 ^^^^^^^^ `AccountCardDto` does not have this field
    |
    = note: all struct fields are already assigned

Some errors have detailed explanations: E0407, E0560.
For more information about an error, try `rustc --explain E0407`.
error: could not compile `am-server` (test "accounts_api") due to 3 previous errors
```

`cargo nextest run -p am-server --test route_table`. The two route sets it prints are left out; they differ by `("GET", "/api/v1/accounts/{id}/health")`, which only the expected one holds:

```text
    thread 'the_table_holds_exactly_the_shipped_routes' (27036790) panicked at crates/am-server/tests/route_table.rs:339:5:
    assertion `left == right` failed
```

```text
     Summary [   0.084s] 4 tests run: 3 passed, 1 failed, 0 skipped
        FAIL [   0.010s] (2/4) am-server::route_table the_table_holds_exactly_the_shipped_routes
error: test run failed
```

`cargo nextest run -p am-e2e --test rule_12_account_card --no-fail-fast`. The list still says `ready`; the other five new tests get 404 from the missing route, of which one is shown:

```text
    thread 'a_keyless_server_is_asked_once_with_no_credential' (27037661) panicked at crates/am-e2e/tests/trust/rule_12_account_card.rs:472:5:
    assertion `left == right` failed
      left: String("ready")
     right: "checking"
```

```text
    thread 'a_keyed_accounts_health_sends_nothing' (27037652) panicked at crates/am-e2e/tests/trust/support/server.rs:141:5:
    assertion `left == right` failed: HTTP/1.1 404 Not Found
```

```text
    {"code":"not-found","message":"There is nothing at this address."}
      left: 404
     right: 400
```

```text
     Summary [   2.206s] 12 tests run: 6 passed, 6 failed, 0 skipped
        FAIL [   0.842s] ( 2/12) am-e2e::rule_12_account_card a_keyless_servers_error_body_is_nowhere
        FAIL [   0.842s] ( 3/12) am-e2e::rule_12_account_card a_silent_keyless_server_holds_up_no_other_card
        FAIL [   0.843s] ( 4/12) am-e2e::rule_12_account_card a_keyed_accounts_health_sends_nothing
        FAIL [   0.843s] ( 5/12) am-e2e::rule_12_account_card a_keyless_servers_redirect_is_not_followed_or_repeated
        FAIL [   0.843s] ( 7/12) am-e2e::rule_12_account_card a_keyless_account_on_the_apps_own_port_is_not_asked
        FAIL [   0.885s] ( 8/12) am-e2e::rule_12_account_card a_keyless_server_is_asked_once_with_no_credential
error: test run failed
```

In `web/`, after `npm run build` and `cargo build -p am-e2e --bin agentic-e2e --features e2e-server`, with `AM_E2E_CHANNEL=chrome`: `npx --no-install playwright test accounts.spec` (the name also matches `migrate-accounts.spec.ts`). The first failure, one of the five on the card's text, and the end:

```text
  1) [local-chrome] › e2e/accounts.spec.ts:457:3 › a keyless Account's server › is asked once when the page opens, and never on a timer 

    Error: expect(received).toHaveLength(expected)

    Expected length: 2
    Received length: 1
    Received array:  ["request GET http://127.0.0.1:8080/v1/models"]
```

```text
  6) [local-chrome] › e2e/accounts.spec.ts:559:3 › a keyless Account's server › its Not running card is axe clean in light and dark 

    Error: expect(locator).toContainText(expected) failed

    Locator: getByRole('list', { name: 'Accounts' }).getByRole('listitem').filter({ hasText: 'bench' })
    Expected substring: "Not running"
    Received string:    "benchOn this MacReadyCalls go to 127.0.0.1:8080Change…Remove"
    Timeout: 5000ms
```

```text
  6 failed
    [local-chrome] › e2e/accounts.spec.ts:457:3 › a keyless Account's server › is asked once when the page opens, and never on a timer 
    [local-chrome] › e2e/accounts.spec.ts:473:3 › a keyless Account's server › that is stopped is never Ready, and Check again by keyboard alone picks it up 
    [local-chrome] › e2e/accounts.spec.ts:515:3 › a keyless Account's server › with no model says so, and what to do 
    [local-chrome] › e2e/accounts.spec.ts:526:3 › a keyless Account's server › need not run for its Account to be removed 
    [local-chrome] › e2e/accounts.spec.ts:539:3 › a keyless Account's server › that is slow to answer holds up no other card, and can be removed meanwhile 
    [local-chrome] › e2e/accounts.spec.ts:559:3 › a keyless Account's server › its Not running card is axe clean in light and dark 
  19 passed (1.3m)
```

### Red run of review round 1

2026-12-26, before the source edits of the round. In `web/`, `npx --no-install vitest run src/pages/AccountsPage.test.tsx -t "a keyless Account's server"`. Each failure is given by its message, without the diff and the code frame:

```text
 ❯ src/pages/AccountsPage.test.tsx (60 tests | 6 failed | 50 skipped) 105ms
   ❯ a keyless Account's server (10)
     × is not asked when only the configuration moved, and its question under way still counts 7ms
     × reads Not known after a move of the configuration that left it without an answer of its own 6ms
     × is asked again after a change made here, but not while its question is under way 19ms
     × is asked again after a refused change made here, but not while its question is under way 14ms
     × is still asked when a move of the configuration overtakes the read that owed it 11ms
     × is not asked by Check again on a built-in card, which reads the page again 5ms
```

```text
 FAIL  src/pages/AccountsPage.test.tsx > a keyless Account's server > is not asked when only the configuration moved, and its question under way still counts
AssertionError: nobody pressed anything: expected [ { …(2) }, { …(2) } ] to have a length of 1 but got 2
```

```text
 FAIL  src/pages/AccountsPage.test.tsx > a keyless Account's server > reads Not known after a move of the configuration that left it without an answer of its own
AssertionError: expected [ { …(2) }, { …(2) }, { …(2) }, …(6) ] to have a length of 4 but got 9
```

```text
 FAIL  src/pages/AccountsPage.test.tsx > a keyless Account's server > is asked again after a change made here, but not while its question is under way
 FAIL  src/pages/AccountsPage.test.tsx > a keyless Account's server > is asked again after a refused change made here, but not while its question is under way
AssertionError: expected [ …(4) ] to deeply equal [ …(3) ]

- Expected
+ Received

  [
    "/api/v1/accounts/bench/health",
    "/api/v1/accounts/slow/health",
    "/api/v1/accounts/bench/health",
+   "/api/v1/accounts/slow/health",
  ]
```

```text
 FAIL  src/pages/AccountsPage.test.tsx > a keyless Account's server > is still asked when a move of the configuration overtakes the read that owed it
AssertionError: nothing is owed any more: expected [ { …(2) }, { …(2) }, { …(2) } ] to have a length of 2 but got 3
```

```text
 FAIL  src/pages/AccountsPage.test.tsx > a keyless Account's server > is not asked by Check again on a built-in card, which reads the page again
AssertionError: expected [ { …(2) }, { …(2) } ] to have a length of 1 but got 2
```

```text
 Test Files  1 failed (1)
      Tests  6 failed | 4 passed | 50 skipped (60)
```

Two additions passed at once, because they cover what was there: the new page test of late answers being dropped, and the keyless `ollama` Account in the one-request and redirect tests of `rule_12_account_card` (`cargo nextest run -p am-e2e --test rule_12_account_card`: 12 tests run: 12 passed, 0 skipped).

### Red run of review round 2

Before the source edits, in `web/`: `npx --no-install vitest run src/pages/AccountsPage.test.tsx --reporter=dot` (messages only; code frames left out). In that run the "cannot be read" test failed on its own missing wait; with the wait added it was run alone (`-t "cannot be read"`) and failed as shown here.

```
 FAIL  src/pages/AccountsPage.test.tsx > a keyless Account's server > reads Not known after a move of the configuration that left it without an answer of its own
AssertionError: expected 'movedOn this MacNot knownCalls go to …' to contain 'Whether the server is running is not …'
 FAIL  src/pages/AccountsPage.test.tsx > a keyless Account's server > keeps an answer that came from an address changed elsewhere
AssertionError: expected 'benchOn this MacNot knownCalls go to …' to contain 'Ready'
 FAIL  src/pages/AccountsPage.test.tsx > a keyless Account's server > keeps its answer, and what is owed, while this Mac's Accounts cannot be read
AssertionError: expected 'benchOn this MacNot knownCalls go to …' to contain 'Ready'
```

### Red run of the owner's guard (2026-12-26)

Before the source edit: `cargo nextest run -p am-app --test accounts_card -E "test(unasked)"` (the card's other fields are left out of the message).

```
        FAIL [   0.111s] (2/3) am-app::accounts_card an_account_with_no_key_off_this_mac_is_refused_unasked
    thread 'an_account_with_no_key_off_this_mac_is_refused_unasked' (28047372) panicked at crates/am-app/tests/accounts_card.rs:2245:58:
    off-0: AccountCardDto { id: "off-0", provider: "anthropic", [...] host: "api.anthropic.com", key: None, state: "not-confirmed", [...]
     Summary [   0.208s] 3 tests run: 2 passed, 1 failed, 73 skipped
```

## Plan Change Log

- Reopened 2026-12-26 for the owner's answer on PR 301, relayed by the coordinator: the health route is approved, with one guard. It refuses every Account that is not keyless at a loopback address of this Mac, with a test. Before this, a keyless one elsewhere was never confirmed (`key_use::check`), so it was not asked, but its card came back with a 200. It is now a refusal (`account-invalid`), checked on the file's entry and again on the confirmed address just before the request. This narrows the matrix's NOT_ASKED row to Accounts on this Mac. One row of the test (`openrouter`) went after the red run: it is no provider of the file, so the entry never loads and reads "not found". After the edit `accounts_card` passed 76 of 76 and `rule_12_account_card` 12 of 12.

- `accounts.css` did not change: Checking… and Not running use the neutral dot that was there.
- One red-run browser test gained a wait: the Remove test typed `yes` before the removal sentence had come, and the dialog empties that on purpose. Its assertions are the same.
- After round 1, "after each read, ask every `checking` card" became: only the read of a page open or of a change made on the page asks. A read because the configuration moved, or by Check again on a built-in card, keeps the answers there are.
- CI run 51928538310 failed one test of 408: Firefox crashed (`frame.evaluate: Page crashed`) under axe in this story's new Not running test. The error is DR-432's (Mozilla bug 2090055). `accounts.spec.ts` still called axe directly (DR-438); it now uses `web/e2e/axe.ts`, with every check kept. No source changed.

## Review Triage Log

### 2026-12-26 — Review pass
- verdicts: 5 findings — high 0, medium 2, low 3, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` A re-read caused by the shell's poll for outside edits asks the keyless servers with nobody pressing anything — true: `routes.tsx` puts the polled file list into `revision`. Such a read now asks no keyless server; the plan's own criterion settles the behaviour, so the plan was not amended.
  - `[low]` `[patch]` A read that lands while a server is being asked asks it a second time — true: every landed read started a new `asking` set. The question under way at the same address is kept.
  - `[low]` `[reject]` A service that does not speak HTTP reads "Not running" — true, and never "Ready". am-net gives one `Network` error for both, and `accounts list`, whose way the ticket names, says the same; telling them apart needs a change in am-net.
  - `[low]` `[patch]` Every block reads as a redirect, also one made before anything was sent — true only if the app's own port changes between two reads a moment apart. The comment is corrected; the words stay, as a guard for that moment is not worth its code.
  - `[medium]` `[patch]` No keyless `ollama` Account runs over the real client — true, and the ticket's Verify asks for both. The one-request and redirect tests now cover both.

### 2026-12-26 — Review pass, round 2
- verdicts: 3 findings — high 0, medium 0, low 3, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` A list answer with a `problem` uses up the asking that was owed and drops the kept answers — true: that answer is a 200 with no Account cards. It now leaves both alone.
  - `[low]` `[patch]` An answer from an address changed elsewhere is shown but not kept — true. It is kept under the address it came from.
  - `[low]` `[patch]` "since the configuration changed" is wrong after Check again on a built-in card — true. The words no longer name a cause.
- Round 1's fixes were confirmed. Nothing medium or higher was fixed, so no third round; verify-only followed.

## Auto Run Result

- **Change:** a keyless Account the person added reads Checking… from the list, and Ready only after its own server answered `GET /api/v1/accounts/{id}/health`'s one model-list request.
- **Review:** two rounds, 8 findings: 7 patched (2 medium, 5 low), 1 low rejected (a service that does not speak HTTP reads Not running, as in `accounts list`), none deferred. No further review recommended: round 2 patched only low ones.
- **Verified after the last edit:** vitest 431 passed; typecheck and build clean; Playwright on Chrome for accounts, change-account, migrate-accounts and replace-key 38 passed; `rule_12_account_card` and `widening_account_card` 18 passed. The whole gate runs in the commit.
- **Left as it is:** the first full Playwright run failed once in `replace-key.spec.ts` with `ENOTEMPTY` when `web/e2e/server.ts` deleted its scratch folder; it did not come back, and this story does not touch that file. The list still asks LM Studio and Ollama on every read, as before.

## Design Notes

**Why a route of its own.** "Delays only its own card" cannot hold if one answer carries every card. The list answers at once with `checking` cards, and the page asks for each by itself. `GET …/{id}/health` and not `GET …/{id}`, because `add`, `remove` and `change` are valid Account ids and also fixed paths there. The list never asks these servers, so any other reader of the list (the first-run wizard, PR 294, is one) must ask through the same route before it can call such a card Ready.

**Words** (`<at>` is `127.0.0.1:<port>`; every one ends with "then Check again."):
- not-running: "The server at `<at>` is not answering on this Mac. Start it, then…"; for `ollama`: "Ollama is not answering at `<at>` on this Mac. Start it there, then…"
- no-model: "The server at `<at>` is running, but it lists no model. Load one there, then…"; for `ollama`: "Ollama is running at `<at>`, but no model is pulled. Run OLLAMA_HOST=`<at>` ollama pull <model>, then…" (a plain `ollama pull` reaches port 11434)
- status: "The server at `<at>` answered HTTP 500 instead of its model list. Check it, then…"; 401 and 403 add that it asks for a key and this Account has none
- not a list: "Something answers at `<at>`, but not with a model list. Check what runs there, then…"
- redirect: "The server at `<at>` sent the request on to an address the app does not follow. Check it, then…" The address is the server's text, so it is not repeated
- own port: `own_server_words`, and that nothing was sent

A model is an entry of `data` with an `id` that is a non-empty string. `data: null` beside `object: "list"` is an empty list (Ollama has sent that).

## Verification

**Working rules.** Work only in this worktree, on `story/5-24`. Before every cargo, just or nextest command run `export CARGO_TARGET_DIR=~/cargo-target/s524` in front of it, one plain command at a time: no chains of several cargo commands, no pipes, no output redirects. Never `cargo clean`. Change files only with Edit and Write, plus `cargo fmt` and `cargo xtask gen-types`, each reported. In `web/` packages come only from `npm ci --ignore-scripts` (done); no `package.json` or lock change, no browser install. No real key, Keychain, network or `golden-local`; no commit, push or other agent. If a hook refuses a command, record its exact text and do not look for another way to the same result.

**Commands:**
- `cargo nextest run -p am-app --test accounts_card --test accounts_local --test accounts_keyless` -- expected: pass
- `cargo nextest run -p am-server --test route_table --test accounts_api` -- expected: pass
- `cargo nextest run -p am-e2e --test rule_12_account_card --test widening_account_card` -- expected: pass
- `cargo clippy --all-targets -- -D warnings`, `cargo fmt --all -- --check`, `cargo xtask gen-types --check`, `cargo xtask denylist`, `cargo xtask fixed-hosts` -- expected: clean
- in `web/`: `npm run typecheck`, `npm test`, `npm run build`; then `cargo build -p am-app --bin agentic`, `cargo build -p am-e2e --bin agentic-e2e --features e2e-server`, and with `AM_E2E_CHANNEL=chrome` and the target dir set, `npx --no-install playwright test accounts replace-key migrate-accounts change-account` -- expected: pass

## Finishes

- finished 2026-12-26T09:15:20Z, source d7482ccb7624
- finished 2026-12-26T13:26:31Z, source 689abf285f6d
