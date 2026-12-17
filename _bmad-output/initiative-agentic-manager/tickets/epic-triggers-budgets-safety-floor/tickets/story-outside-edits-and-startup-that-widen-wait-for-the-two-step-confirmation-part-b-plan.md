---
title: 'Outside edits and startup that widen wait for the two-step confirmation (part b: Account destinations, cloud runs behind them, the last document owner, the user Accounts Reload)'
type: feature
ticket: '18'
created: '2026-12-17'
status: built
baseline_revision: '66f7c42847190746954fcc3c6fffe780da300201'
route: full
route_source: auto
risk: high
review: ''
review_source: ''
lenses_ran: []
review_loop_iteration: 0
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/tickets/story-outside-edits-and-startup-that-widen-wait-for-the-two-step-confirmation-plan.md'
source_seal: b8ba66f4faf992dfecf00f6ed8fe83c3e5306c03f372b46901beddea534be803
---

# Plan: story 4.18b

Part b of ticket 18 (owner, 2026-12-17: the split of PR 213, question 1; the restated ticket on `docs/owner-decisions-2026-12-17`). 4.18a built the approved grant set and the hold; every cloud Account is still refused by `callable_before_4_18`. This part records, per project, where each Account it uses sends its calls, holds the project when that changes, and lets a run call a listed Account only when that record (written only by a person's confirmation) holds its current destination. Over the ~3,500-line limit, so the rest of part b is proposed as 4.18c (see Owner questions 1).

<intent-contract>

## Intent

**Problem:** A project keeps no record of where the Accounts it uses send calls (DR-093, DR-100, DR-066), so a change of an Account in this Mac's Accounts file (a new host, port or scheme) reaches every project silently, and paid-key runs stay refused for good (`callable_before_4_18`). An undeclared document id loses its last owner, so declaring it again from another team takes over its versions unflagged (PR 211 Q3). An outside change of the user Accounts file has no Reload. PR 213 left two verify-only lows (the History intent commands are public `WriteCommand`s; the hold line treats a migration listing error as "none waits") and three review lows.

**Approach:** Each approved grant set version carries the destinations (Account id, provider, scheme, host, port) of the listed Accounts the project uses, hashed and append-only (migration 0050), written only with a person's approval (first load, Reload; the create baseline records none and an app write carries the previous ones forward). Every start holds while a recorded destination differs from the Accounts file now; a run calls a listed Account only when it is a keyless loopback one (as before) or the record holds its current destination, reading the Keychain only for those. Reload lists destination changes and the user Accounts file's outside change as widenings, and on confirmation writes both.

## Boundaries & Constraints

**Always:**
- Record: `approved_grant_sets.destinations_sha256` (NULL for a version from before 0050 and no rows) and `approved_destinations(version, account_id, provider, scheme, host, port)`, append-only; hash = sha256 over the rows sorted by id, each `id NUL provider NUL scheme NUL host NUL port\n`. The reader refuses a version whose rows do not match (held). `Writer::approve_grant_set` carries the latest version's destinations forward; `Writer::approve_grant_set_with_destinations(by, approval, destinations)` (only `Actor::Human`, same transaction) replaces them; `follow` (an app write) carries them forward; the `create` baseline has none.
- Destinations the project uses: every Account id the project's files name (`am_config::accounts_used`: seats' models and fallbacks, the company default, capability providers, Sources), listed in this Mac's Accounts file (not reserved), with `accounts::endpoint_of`. An id whose recorded destination differs from now: held (words name the Account, the recorded and the new destination, and `HOLD_FIX`). An id with no record is not a hold; it is a Reload item.
- Callable (replaces `callable_before_4_18`): a reserved Account; a keyless `openai-compatible` loopback Account (unchanged); a listed Account whose record holds exactly its current destination. Anything else is refused before any price, provider, Keychain read or request, in words naming the destination and Reload.
- Keys: the binary's factory hands each run's egress client a store that reads the Keychain only for the Accounts the run may call through the record; every other read is refused, nothing read.
- Off this Mac: a request carrying a file part to a listed Account that is not on this Mac is refused before anything is sent (DR-288: until 12.22's folder two-step); a local primary never falls back to a model off this Mac (DR-236, left out with a note); drop-folder records keep 4.32/4.17b's refusal to any listed Account (`Unchecked`), unchanged.
- Last owner (hold path): for a document id the current files declare, the approved set does not, and the store holds versions of, the team of the latest approved version that declared it is its last owner; a declaration from another team is the `owning_team` widening naming both teams and the version count (`Patch::with_last_owners`, `held_widenings_with`).
- Reload (the same UI-class route and token): pending also when a used Account's destination is unrecorded or changed, or the user Accounts file has an outside change; those are listed as widenings (`account_moved`, `account_added`, and `accounts_widening` of the user file); confirming writes the destinations and the user file's `outside_edit` History entry (user store, through am-config's user-mode writer).
- Owner additions: `BeginConfigIntent` and `CommitConfigEntry` leave `WriteCommand` for a crate-private `Command::ConfigIntent` (seam-guard entries unchanged and passing); `hold()` says held, naming the error, when the migration listing fails.
- PR 213 lows: `migrate` (accept offers) hashes one scan, advanced per step, never a rescan; `copy_tree` refuses a root that is a link and opens each file checked against the inode it walked (a link swapped in after the check is refused, nothing left); a test pins the migration-hold words.

**Never:** a per-Account owner confirmation for drop-folder records (none exists; every listed Account stays `Unchecked`); a terminal confirmation; lifting `cleanup: delete`, 4.32's cloud refusal of records, the probe's cloud refusal, or a new notice kind (4.18c); a new crate or dependency; department nouns in `crates/` or `web/src`; edits to the AD, PRD, tickets or the docs branch.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Unrecorded cloud Account | seat on a keyed Account, no record | run refused, 0 requests, no Keychain read | words name destination, Reload |
| Recorded | owner approved with that destination | run calls it, key read once for that id | — |
| Destination moved | Accounts file: port/host/scheme changed | every start held; hold says why; Reload lists the move | 0 runs |
| Keyless loopback | unrecorded | callable as before; recorded then moved: held | — |
| File part off this Mac | recorded cloud seat, a linked-folder file part | refused, 0 bytes | — |
| Cloud fallback, local primary | recorded cloud fallback | left out with a note | — |
| Keychain refuses | recorded, store refuses | run reason names the Keychain, nothing sent | DR-205 |
| Last owner | id declared by A, undeclared, versions exist, hand edit declares from B | held, words name both teams and count | — |
| User file outside change | accounts.yaml edited by hand | Reload pending, its widenings listed; confirm writes `outside_edit` | token bound to files |
| Tampered destinations | a row changed | held (record cannot be trusted) | — |
| Migration listing fails | project folder gone | `hold()` held, naming the error | — |

</intent-contract>

## Code Map

- `crates/am-store/migrations/0050_approved_destinations.sql`, `src/grant_set.rs`, `src/lib.rs`, `src/migrations.rs`, `src/config_history.rs`, `src/user.rs` -- the record; crate-private intent commands.
- `crates/am-config/src/{widening,account_edit,writer,migrate,lib}.rs` -- `accounts_used`, `document_owners`, `LastOwner`, `Patch::with_last_owners`, `held_widenings_with`; accept-offers hash; `copy_tree`; `take_in_outside_edit`.
- `crates/am-app/src/{grant_hold,run,providers,serving,drop_watch,main,user}.rs` -- destination hold, callable, keyed factory, off-Mac guard, Reload items.
- `xtask/src/seam_guard.rs` -- unchanged entries keep passing.

## Tasks & Acceptance

**Execution:**
- [ ] Tests first (red run below).
- [ ] Store record and crate-private intent commands.
- [ ] am-config helpers and lows.
- [ ] am-app hold, callable, keys, Reload; older tests' expected refusal words.

**Acceptance Criteria:**
- Given no person approved an Account's destination, when a run plans a step on it, then nothing is read or sent.
- Given a recorded destination that changed, when anything starts, then nothing starts until a Reload confirms it.

## Verification

**Commands:**
- `cargo nextest run -p am-store -p am-config -p am-app -p am-e2e -p xtask` -- all pass.
- `cargo clippy --workspace --all-targets -- -D warnings`; `cargo fmt --check`.
- The commit gate (`just check`).

## Implementation Notes

### Red run

Run on 2026-12-17 in the worktree (`CARGO_TARGET_DIR=~/cargo-target/s418b`) on the unchanged source. The first attempt was stopped part-way because a source edit had started meanwhile: its am-store and am-config parts had already built and failed on the unchanged source and are kept; its later parts were thrown away. The source edits were set aside (`git stash push --include-untracked -- crates/am-store/src crates/am-store/migrations`) and the rest was run again. The am-app test was run a third time after fixing its own mistakes (trait method names, `expose_secret`).

am-store and am-config, compile failures (first attempt):

```text
error[E0432]: unresolved import `am_store::ApprovedDestination`
error[E0599]: no method named `approved_destinations` found for struct `Reader` in the current scope
error[E0599]: no method named `approve_grant_set_with_destinations` found for struct `Writer` in the current scope
error[E0599]: no method named `approved_grant_set_at` found for struct `Reader` in the current scope
error: could not compile `am-store` (test "grant_destinations") due to 12 previous errors
error[E0432]: unresolved imports `am_config::LastOwner`, `am_config::document_owners`, `am_config::held_widenings_with`
error[E0425]: cannot find function `create_project_from_template_with` in crate `am_config`
error: could not compile `am-config` (test "create_from_template_swapped") due to 2 previous errors
error[E0599]: no method named `with_last_owners` found for struct `Patch` in the current scope
error: could not compile `am-config` (test "held_widenings_last_owner") due to 4 previous errors
```

Runtime failures (second attempt):

```text
        FAIL [   0.016s] (1/1) am-store::config_intent_private the_intent_steps_are_not_public_write_commands
    thread 'the_intent_steps_are_not_public_write_commands' panicked at crates/am-store/tests/config_intent_private.rs:34:9:
    BeginConfigIntent is still a public WriteCommand
        FAIL [   0.218s] (1/1) am-config::accept_tracked_hash each_accept_step_carries_the_hash_of_the_one_scan_advanced_by_the_steps_before_it
    thread 'each_accept_step_carries_the_hash_of_the_one_scan_advanced_by_the_steps_before_it' panicked at crates/am-config/tests/accept_tracked_hash.rs:117:5:
    assertion `left == right` failed: the second step: that scan with the first step applied, not a rescan holding the outside save
      left: Some("73b63b0216cd85745245c1dae4b6d097357bdcbc42f2e63059e39ab66f41c0a6")
     right: Some("e34d36b77de420b60e2bce43e997e6db362d1a8c8b64fed225ea8073dd3415a7")
        FAIL [   0.045s] (1/6) am-e2e::rule_11_no_engine_raise_or_resume every_writer_command_is_classified
    unclassified commands ["BeginConfigIntent", "CommitConfigEntry"]; expected but missing []
        FAIL [   1.010s] (3/6) am-e2e::widening_hold_line a_migration_listing_that_fails_holds_and_names_the_error
    the listing's error is named: The project's config has errors, so nothing runs until they are fixed:
    no project folder at /private/var/folders/.../projects/scheduled
        PASS [   1.051s] (4/6) am-e2e::widening_hold_line the_migration_hold_says_which_file_waits_and_its_versions
     Summary [   1.132s] 6 tests run: 4 passed, 2 failed, 0 skipped
error[E0432]: unresolved import `am_store::ApprovedDestination`
  --> crates/am-e2e/tests/trust/widening_reload_destinations.rs:42:16
error[E0599]: no method named `approved_destinations` found for struct `Reader` in the current scope
error[E0599]: no method named `approve_grant_set_with_destinations` found for struct `Writer` in the current scope
error: could not compile `am-e2e` (test "widening_reload_destinations") due to 3 previous errors
```

am-app (third attempt):

```text
error[E0432]: unresolved import `am_store::ApprovedDestination`
error[E0425]: cannot find function `wired_providers_with_keys` in module `am_app::cli`
error[E0425]: cannot find function `off_this_mac` in module `am_app::providers`
error[E0599]: no method named `approve_grant_set_with_destinations` found for struct `Writer` in the current scope
error: could not compile `am-app` (test "run_destinations") due to 4 previous errors
```

`the_migration_hold_says_which_file_waits_and_its_versions` passes before the change: it pins words PR 213's round 2 added without a test (owner, 2026-12-17), so it guards them rather than failing first.

### Build notes

- Store: migration 0050; `ApprovedDestination`, `hash_destinations`, `Writer::approve_grant_set_with_destinations`, `Reader::{approved_destinations, approved_grant_set_at}`; `approve_grant_set` and `follow` carry the latest destinations forward (only when their rows match the hash); `config.grants_approved` gains a `destinations` count. `BeginConfigIntent`/`CommitConfigEntry` moved to the crate-private `ConfigIntent` (`Command::ConfigIntent`, `execute_config_intent`), sent only by `StoreConfigHistory` and `UserStore`.
- am-config: `LastOwner`, `Patch::with_last_owners`, `held_widenings_with`, `document_owners` made public; the `owning_team` widening for an undeclared id declared from another team than its last owner (or with no approved owner); the accept-offers hash from one scan; `copy_tree`'s root and per-file inode checks; `create_project_from_template_with` (test-support); `ConfigWriter::take_in_outside_edit` (user mode, a person only).
- am-app: `grant_hold::{check_destinations, check_all, destinations_now}` and the last owners in `check`; the reloader lists destination items and the user file's widenings and records both; `hold()` fails closed on a migration listing error; `providers::{callable, not_callable_words, wired_providers_with_keys, ApprovedKeys, off_this_mac}`; the adapter by provider for a listed Account (Anthropic, or OpenAI-compatible with Bearer when keyed); `LocalWords` only on this Mac; `PinnedAccounts.approved`, `RunWiring.keyed`; DR-236 in `fallback_link`; `main.rs` uses the keyed factory for run, resume, gate and serve (smoke-local and golden-local keep `NoKeyInRuns`).
- xtask: two seam entries (`approve_grant_set_with_destinations`, `take_in_outside_edit`).

## Plan Change Log

- 2026-12-17: `widening_reload_last_owner`'s second test expected a re-declaration by the last owner not to be held; 4.18a's classifier already holds any new document declaration as a write grant ("Lets <step> write the document"), so the test now expects it held with no takeover named. The test's expectation was wrong, not the code.
- 2026-12-17: the am-app test's `c1_count_stream.sse` reply never ends its turn; it uses `c4_notes_txt.sse` (end_turn).
- 2026-12-17: `grant_set.rs`'s 4.18a test pinned the audit entry's keys; `destinations` was added to its list.
- 2026-12-17: the older tests that pinned the 4.18 words now pin the new ones: `am-app/tests/{gate_tty,run_cli,run_providers}.rs` (row 19's refusal; the cloud fallback note now gives DR-236's reason) and `am-e2e/tests/trust/rule_09_run_egress.rs`. The schema-version pins in 19 am-store tests moved from 49 to 50 (by `sed`).
- 2026-12-17: clippy (`large_enum_variant`, `result_large_err`): `ConfigIntent::Begin` boxes its intent; `NotCallable` boxes its destinations.

### Verification run

- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- `cargo nextest run --workspace`: 4,380 tests, 4,375 passed and the 5 older word pins above failed; after updating them, `cargo nextest run -p am-store -p am-app -p am-e2e -p xtask`: 3,127 passed. am-config with `test-support`: 560 passed.
- `cargo xtask check-deps check-forbid denylist runtime-paths fixed-hosts seam-guard`: each passes.

## Review Triage Log

## Owner questions

1. Split: the rest of part b is proposed as 4.18c: `cleanup: delete` behind the typed Source id; 4.32's cloud refusal of drop-folder records lifted per Source; an Inbox notice for the hold (a new notice kind needs the notices table rebuilt); the probe's cloud refusal (DR-276, DR-285); the last owner on the writer path (an app write); capability providers and Sources in the destination record. Recommend: accept.
2. A keyless `openai-compatible` Account at `http://127.0.0.1:<port>` stays callable with no record (as before 4.18), and is held once recorded and moved. Recommend: keep.
3. The destination record is written only by a Reload confirmation (and a first-load one); there is no UI confirmation page yet (epic 5). Recommend: keep.
4. The probe stays refused for cloud Accounts. Recommend: lift in 4.18c with its own tests.
5. DR-224: the Anthropic adapter never asks for thinking; nothing changes. Recommend: keep.
6. DR-236 as built: a seat whose own model is on this Mac never falls back to one off it, recorded or not. Recommend: keep.
7. The last owner is judged on the hold path only, not when the app itself writes a declaration. Recommend: 4.18c.
8. `NoKeyInRuns` and its words are kept for `wired_providers` (tests, smoke-local, golden-local). Recommend: keep.
9. The user Accounts file's Reload is folded into the project's Reload (one confirmation lists both). Recommend: keep.
10. Residual: a process running as the owner can still write the store's tables (the hash catches a changed row, not a re-hashed one). Recommend: accept for v1, as 4.18a did.

## Finishes

- finished 2026-12-17T07:00:54Z, source b8ba66f4faf9
