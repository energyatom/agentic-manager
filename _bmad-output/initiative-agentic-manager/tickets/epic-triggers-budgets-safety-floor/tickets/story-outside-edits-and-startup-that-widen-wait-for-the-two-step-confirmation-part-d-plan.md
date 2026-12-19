---
title: 'Outside edits and startup that widen wait for the two-step confirmation (part d: the probe on a recorded cloud Account through its own ledger, the last owner on the writer path, Sources and capabilities in the destination record)'
type: feature
ticket: '39'
created: '2026-12-19'
status: built
baseline_revision: 'e78e5287'
route: full
route_source: auto
risk: high
review: ''
review_source: ''
lenses_ran: []
review_loop_iteration: 0
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/tickets/story-outside-edits-and-startup-that-widen-wait-for-the-two-step-confirmation-part-c-plan.md'
source_seal: 280013717e6a637665eb13fb25dea89c05885c117e094ba1dfb6a832e4d1318a
---

# Plan: story 4.18d

Part d of ticket 18 (owner, 2026-12-18: PR 219 question 1 accepted, the 4.18d split approved). Ticket entry 39 holds this plan (the plan gate joins a branch to one entry; parts a, b and c are finished); the branch is `story/4-39`.

PR 219 proposed four items: (a) lifting the probe's cloud refusal with its own ledger command; (b) lifting 4.32's cloud refusal of drop-folder records per Source; (c) the last owner on the writer path; (d) Sources' and capabilities' Accounts in the destination record. This part builds (a), (c) and (d), each in its most conservative form, and does not build (b) (owner question 1 below): AD-30 binds a dropped file reaching a cloud model to "the same two-step confirmation as a linked folder", which is epic 12's folder two-step (DR-288), so a per-Source record of this story's own would be a second confirmation path the AD does not have.

<intent-contract>

## Intent

**Problem:** (a) `agentic accounts probe` refuses every keyed or cloud Account ("waits for epic 4 story 18"), so a cloud model's chips can never be tested; a probe on a paid key reserves nothing in the ledger, and the only non-run reservation (`ReserveAssistantCall`) is the Assistant's. (c) A write the app makes (Proposal, import, Assistant, API) that declares a document id no step declares any more is classified without the id's last owner, so its widening words never say that another team takes over the id's kept versions (4.18b judged it on the hold path only, PR 217 Q7). (d) The destination record holds only the Accounts of seats' models and the company default; an Account a Source names (`account:`), a seat capability's Account provider or `tools.yaml`'s `search_provider` can move without a hold.

**Approach:** (a) Migration 0053 adds `probe_spend` (append-only, settles once, beside `assistant_spend`), counted in the company week. `WriteCommand::ReserveProbeCall` (a person only: the probe is the owner's command) checks the company week cap and records the reservation; `SettleProbeCall` settles it once from usage, or at the reservation when there is none. The probe of a listed Account that is not a keyless loopback one passes Key use, opens the project, is refused while the project is held, is refused unless the project's record holds the Account's destination as it is now (`providers::callable`), needs a price for (provider, model) and the company currency's rate, and then calls through a ledger wrapper that reserves each call before it is sent and settles it after. The probe sends no file fixture to a model off this Mac (DR-288): each claimed file chip is said as not probed. (c) `ConfigHistory` gains two reads with fail-closed defaults (`document_version_count`, `approved_file_sets`); the writer's `classify_files` (every app write's classification, and every classification shown before a confirmation) passes each newly declared id's last owner into `Patch::with_last_owners`, so the takeover is listed as 4.18b's hold path lists it; when the History cannot answer, the write is refused with nothing written. (d) `grant_hold::used_now` also takes each Source's `account`, each seat capability's provider that is not the built-in one, and `tools.yaml`'s `search_provider`, where this Mac's Accounts file places them.

## Boundaries & Constraints

**Always:**
- `probe_spend(id, account_id, model, state, currency, reserved_micro_usd, reserved_micro_company, rate_snapshot, input_micro_usd_per_mtok, output_micro_usd_per_mtok, company_micro_per_usd, prices_updated, counted_input_tokens, max_output_tokens, week, month, created_at, settled_*, input_tokens, output_tokens, settled_at)`; no delete; inserted `reserved`; settles once. The company week sum adds it as it adds `assistant_spend`.
- `ReserveProbeCall` and `SettleProbeCall`: `Actor::Human` only, anything else refused with nothing written; a breach is `StoreError::OverCap` with nothing written and no Inbox item. Audited `probe_call.reserved` / `probe_call.settled`.
- The probe on a non-reserved Account that is not a keyless loopback one: refused, with no Keychain read and nothing sent, when Key use refuses, when the project is held (`grant_hold::check_all`), when the record does not hold its destination now, when (provider, model) has no price, when the company currency has no rate, or when a reservation is over the company week (the probe then stores nothing). No file fixture goes to it. The tokens a call reserves are its request's counted prompt tokens and its reply budget.
- `ConfigHistory::{document_version_count, approved_file_sets}` default to an error; `StoreConfigHistory` answers them from the store. The writer asks only when the write declares an id the files before it do not; an error refuses the write with nothing written.
- `used_now`: an Account `locality` cannot place is left out (as today); the built-in provider is not an Account.

**Never:** lifting 4.32's drop-folder refusal (question 1); a file fixture to a model off this Mac; a probe that reads a key or sends before the ledger reservation; an AI or app actor reserving a probe; a new crate or dependency; department nouns in `crates/` or `web/src`; edits to the AD, PRD or UX spines.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Probe, recorded cloud Account | record holds anthropic at :443, model priced | 2 calls, 2 `probe_spend` rows settled, a probe row stored, file chips "not probed" | — |
| Probe, unrecorded | record empty | refused, no Keychain read, nothing sent or stored | words name destination and Reload |
| Probe, held project | approved files edited by hand to widen | refused, nothing sent | hold words |
| Probe, no price | model not in prices.yaml | refused, nothing sent | words name prices.yaml |
| Probe, over company week | company `budget.per_week` 0 | refused at the reservation, nothing sent, nothing stored | OverCap words |
| Probe reservation by app | `Actor::System` | refused, nothing written | — |
| App write declares an undeclared id held by another team | 1 version of `note-a`, last owner `makers`, write from `checkers` | listed widening names the takeover; a consent without it is refused | — |
| History cannot answer | a History without the reads | refused, nothing written | — |
| Source's Account moved | Source `account:` on a recorded listed Account, moved | held | — |

</intent-contract>

## Code Map

- `crates/am-store/migrations/0053_probe_spend.sql`, `src/{lib,budget,migrations,config_history}.rs`.
- `crates/am-domain/src/config_history.rs` (two reads).
- `crates/am-config/src/writer/guard.rs` (last owners on the writer path).
- `crates/am-app/src/accounts/probe.rs` (cloud probe, ledger wrapper), `src/grant_hold.rs` (`used_now`).

## Tasks & Acceptance

**Execution:**
- [ ] Tests first (red run below).
- [ ] Store: migration 0053, the two commands, the company week sum.
- [ ] Domain and config: the History reads, the writer's last owners.
- [ ] App: the cloud probe through the ledger; `used_now`.

**Acceptance Criteria:**
- Given a recorded, priced cloud Account, when the owner probes it, then each call is reserved before it is sent and settled after, and no file fixture is sent.
- Given an app write that declares an id another team last owned, when it is classified, then the takeover is listed, and a consent without it writes nothing.

## Verification

**Commands:**
- `cargo nextest run -p am-store -p am-domain -p am-config -p am-app -p am-e2e -p xtask` -- all pass.
- `cargo clippy --workspace --all-targets -- -D warnings`; `cargo fmt --check`.
- The commit gate (`just check`).

## Implementation Notes

### Red run

Run on 2026-12-19 in the worktree (`CARGO_TARGET_DIR=~/cargo-target/s418d`) on the unchanged source of e78e528; only tests, `crates/am-e2e/Cargo.toml`, `tickets.toml` and this plan were edited (and the new migration file, not yet listed in `migrations.rs`, so not built).

```text
=== e2e
error[E0599]: no variant named `ReserveProbeCall` found for enum `WriteCommand`
error[E0599]: no variant named `SettleProbeCall` found for enum `WriteCommand`
error: could not compile `am-e2e` (test "rule_11_budget_probe") due to 3 previous errors
        FAIL [   0.011s] (1/8) am-e2e::rule_11_no_engine_raise_or_resume every_writer_command_is_classified
        FAIL [   0.413s] (7/8) am-e2e::widening_writer_last_owner a_history_that_cannot_say_who_owned_an_id_refuses_the_write
    assertion failed: w.classify_edit(&declare_from_checkers()).is_err()
        FAIL [   0.413s] (8/8) am-e2e::widening_writer_last_owner an_app_write_that_takes_over_kept_versions_lists_the_takeover
    assertion `left == right` failed: [
      left: 0
     right: 1
        FAIL [   0.414s] (1/1) am-e2e::widening_reload_source_accounts a_sources_account_that_moved_holds_the_project
    the Source's Account moved: ConfigHoldDto { held: false, first_load: false, widenings: [], changed_files: [], words: "Nothing is held: the config on disk grants nothing beyond what a person approved on this Mac." }
=== app
        FAIL [   0.749s] ( 1/26) am-app::accounts_probe a_cloud_account_is_refused_before_any_keychain_read
        FAIL [   0.216s] ( 9/26) am-app::accounts_probe refusals_leave_no_runtime_folder
        FAIL [   0.205s] (19/26) am-app::probe_cloud a_held_project_is_not_probed_on_a_cloud_account
        FAIL [   0.654s] (23/26) am-app::probe_cloud a_recorded_priced_cloud_account_is_probed_through_the_ledger
    assertion `left == right` failed:
      left: []
     right: ["https://api.anthropic.com/v1/messages", "https://api.anthropic.com/v1/messages"]
        FAIL [   0.697s] (24/26) am-app::probe_cloud a_probe_over_the_company_week_sends_nothing
        FAIL [   0.627s] (25/26) am-app::probe_cloud an_unrecorded_cloud_account_is_not_probed
        FAIL [   0.628s] (26/26) am-app::probe_cloud an_unpriced_cloud_model_is_not_probed
     Summary [   2.119s] 26 tests run: 19 passed, 7 failed, 0 skipped
```

The refused-probe tests fail on the old words ("epic 4 story 18") and the test's own guard against them; they pin the new reasons. `declaring_it_again_from_its_last_owner_lists_no_takeover` passes before the change: it guards that the last owner itself takes nothing over.

### Build notes

- Store: migration 0053 (`probe_spend`, as `assistant_spend` plus `account_id` and `model`; no delete, inserted reserved, settles once); `WriteCommand::{ReserveProbeCall, SettleProbeCall}` (`budget::{reserve_probe, settle_probe}`, Human only; audited `probe_call.reserved` / `probe_call.settled`); the company week sums add `probe_spend` as they add `assistant_spend`. The 80% alert a probe's reservation can raise is the app's notice (AD-28), so it is written as `System(ledger)`, not as the person. `StoreConfigHistory` answers the two new History reads. 27 schema-version pins in 19 am-store test files moved from 52 to 53 (Edit, one `replace_all` per pin form per file).
- Domain: `ConfigHistory::{document_version_count, approved_file_sets}`, each defaulting to an error.
- Config: `ConfigWriter::classify_files` (project mode) runs `with_last_owners` first: for each document id the write newly declares, the History's version count and, when non-zero, the team in the latest approved version that declared it; an error refuses the write (`BadEdit`, naming the id, "nothing was written").
- App: `accounts probe` on a listed Account that is not a keyless loopback one: Key use; the app's own ports; a project with no runtime folder on this Mac has no record, so it is refused before anything is opened (review C7 kept); then `cloud_ledger` (hold, `callable`, price, rate, the key's presence) and the adapter by provider wrapped in `Ledgered` (reserve, call, settle; reports off this Mac); claimed file chips are said as not probed (DR-288). `grant_hold::used_now` adds Sources' `account`, seat capability providers and `tools.search_provider` (never `builtin`).

### Verification run

- `cargo nextest run -p am-store -p am-domain -p am-config -p am-app -p am-e2e -p am-server -p xtask`: 3912 run, 3908 passed, 4 failed (am-config tests on `InMemoryConfigHistory`, which lacked the two new reads); after the fix, `-p am-config -p am-testkit -p am-e2e`: 1998 passed; `-p am-app --test probe_cloud`: 5 passed.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean after two test fixes (a type alias in `probe_cloud.rs`, an unused import in `widening_reload_source_accounts.rs`).
- `cargo xtask` check-deps, check-forbid, denylist, runtime-paths, fixed-hosts, seam-guard, register: ok. `cargo fmt --all` run.

## Plan Change Log

- 2026-12-19: `am-testkit`'s `InMemoryConfigHistory` answers the two new History reads (no versions, no approved sets), as a History that keeps no documents.

- 2026-12-19: `accounts_probe`'s two cloud refusal tests pinned the words "epic 4 story 18"; they now pin "has not approved" (the refusal stays, for its new reason: no record of the destination).
- 2026-12-19: `widening_reload_source_accounts`' Source first wrote `knowledge: alpha`; the loader takes `seat` or `team`, so it writes `knowledge: seat` (the test's setup was wrong). Its `ConfigReloader` import is am-server's.

## Review Triage Log

Round 1 (Opus, read-only, head 5401804): no medium or higher; six lows, all fixed in one commit (plan reopened `in-review`; `origin/main` 22d257e merged first, no migration collision):

1. A crash between reserve and settle, or a settle write error after the call returned, leaves the row `reserved`. No restart sweep: an open reservation already counts in full toward the company week (fail safe, an over-count), and a sweep at open could settle a live probe's row from another process. A settle error no longer drops the call's outcome: the probe prints the settle error (the call counts at its full reservation) and keeps the result. Owner question 8.
2. `settle_probe` clamps the settled amount to the reservation and audits `excess_micro_usd` / `excess_micro_company`.
3. While Stop everything holds, `ReserveProbeCall` is refused by the writer (so no call is sent), and the probe refuses before any Keychain read. Added to question 3.
4. `with_last_owners`: when the files as they are do not load, every id the result declares counts as new.
5. The adapter is built only when its endpoint equals the one the record check passed (`same_destination`); otherwise refused.
6. The accounts USAGE line no longer says a cloud Account waits for epic 4 story 18; tests for capability providers and `tools.search_provider` in the destination record, and for a failed cloud call settling at its full reservation.

### Red run (round 1)

`cargo nextest run -p am-e2e --test rule_11_budget_probe --test widening_writer_last_owner -p am-app --test probe_cloud --no-fail-fast` (merged with origin/main, before the src change):

```
        FAIL [   0.015s] ( 1/19) am-app::probe_cloud the_usage_no_longer_says_a_cloud_account_waits
        FAIL [   0.747s] ( 3/19) am-e2e::rule_11_budget_probe a_probe_settles_at_most_at_its_reservation_and_audits_the_excess
    assertion `left == right` failed: clamped to the reservation
      left: 200000
        FAIL [   0.766s] ( 5/19) am-e2e::rule_11_budget_probe a_probe_is_not_reserved_while_stop_everything_holds
    refused while stopped: "01a28af5-fb08-75e0-9f89-68653dca39da"
        FAIL [   0.959s] (15/19) am-app::probe_cloud a_cloud_probe_is_refused_while_stop_everything_holds
    nothing sent: Tool call failed: the model answered in prose.
        FAIL [   0.463s] (17/19) am-e2e::widening_writer_last_owner a_write_over_files_that_do_not_load_still_names_the_takeover
    takes over: refused: this change widens what the project may do, and needs your confirmation of exactly that; nothing was written:
    - Lets team checkers accept hand-offs from makers/note.
     Summary [   1.241s] 19 tests run: 14 passed, 5 failed, 0 skipped
```

After the fixes: the 47 tests of those files plus `accounts_probe`, `widening_reload_source_accounts` and `rule_11_no_engine_raise_or_resume` pass, as does the unit test; `cargo nextest run -p am-store -p am-domain -p am-config -p am-testkit -p am-app -p am-e2e -p am-server`: 3705 passed; clippy `-D warnings` clean; the seven xtask guards ok; `cargo fmt --all` run.

`a_failed_cloud_call_settles_at_its_full_reservation` passes before the change (it guards the existing settle at reservation). The unit test `accounts::probe::tests::an_adapter_endpoint_other_than_the_checked_one_is_refused` does not compile before the change (`same_destination` does not exist yet).

Verify-only check: three test gaps, closed in one test-only commit (owner accepted questions 1-8, 2026-12-19; origin/main 3132560 merged first, docs only): the settle audit's parsed `args.excess_micro_usd` equals the excess; a keyed `openai-compatible` Account with a typed `base_url` is probed through the ledger (`same_destination` passes); a trailing slash and another letter case are refused by `same_destination`. Each passes against the round-1 code, so there is no red run; no src code changed (only the `same_destination` unit test).

## Owner questions

1. (b) not built: AD-30 says a dropped file reaches a cloud model "only after the same two-step confirmation as a linked folder", which is epic 12's folder two-step (DR-288); a per-Source record and confirmation of this story's own would be a second path the AD does not have. Drop-folder records stay refused to every model off this Mac. Recommend: move (b) to the epic 12 story that builds the folder two-step.
2. The probe reserves against the company week only: a probe has no seat, workflow or run, and the config has no per-probe cap; each call's reservation is its counted prompt tokens plus its reply budget (2,048 tokens, as a local probe), and a call that fails settles at the full reservation. Recommend: keep.
3. Only a person reserves or settles a probe's spend (the probe is the owner's terminal command); the 80% alert it may raise is written as the app's notice. While Stop everything holds, a probe of a cloud Account is refused (the writer refuses its reservation), although a person's manual run may still start then. Recommend: keep.
4. A cloud probe sends no file fixture, so a cloud model's file chips stay known, never tested, until the folder two-step. Recommend: keep (the fixtures are the app's own, but DR-288's guard is per Account, not per file).
5. A cloud probe on a project never opened on this Mac is refused before anything is opened (no record can exist yet). Recommend: keep.
6. (d) records only Accounts this Mac's Accounts file can place (model providers); a search or crawl Account (`brave`, `firecrawl`, …) named by a Source, a capability or `search_provider` has no destination `endpoint_of` gives, so it stays out of the record until the story that first calls it. Recommend: keep.
7. On the writer path, a History that cannot say a newly declared id's version count or last owner refuses the write (fail closed); the store's History always answers. Recommend: keep.
8. A probe interrupted between its reservation and its settlement (a crash, or a settle that fails) leaves the row `reserved`; it counts in full toward the company week for good (an over-count, never an under-count), and no sweep settles it, because a sweep at open could settle a live probe's row. Recommend: keep; a later story may settle open probe rows older than a probe can run.

## Finishes

- finished 2026-12-18T20:11:26Z, source 5c609c8ce8c5
- finished 2026-12-18T21:11:33Z, source 32d713e7d8f7
- finished 2026-12-19T03:56:06Z, source 280013717e6a
