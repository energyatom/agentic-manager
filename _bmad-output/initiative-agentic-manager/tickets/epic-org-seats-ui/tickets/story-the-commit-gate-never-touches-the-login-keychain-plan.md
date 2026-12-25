---
title: 'The commit gate never touches the login Keychain'
type: chore
ticket: '26'
created: '2026-12-25'
status: built
baseline_revision: 'd23851a73a99e7ba812bb5972448f0ffd3b033cc'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred: []
source_seal: 8abea0fa275341461b6dabce5e0b0e0faf189e013149ec37da9ec0b81443d705
---

# Plan: story 5.26, the commit gate never touches the login Keychain

<intent-contract>

## Intent

**Problem:** `just check` runs on every commit on the owner's Mac, and six tests write entries to the login Keychain: three in `rule_12_secret_store.rs` (service `agentic-manager-test`) and three in `c7_keychain.rs` (the app's own service, `agentic-manager`) (DR-450).

**Approach:** Every test on the real Keychain runs only with `CI=true`, on a fresh service `agentic-manager-test-<uuid>` that a guard empties, even on a panic. Without it the test prints why it was skipped and returns before a store is built. A source scan keeps it so. `am_secrets::self_test` takes its service from the caller; `agentic spike c7` passes the app's service and behaves as today.

</intent-contract>

## Implementation Notes

Route: oneshot. About 10 lines of code change in `src/`; the rest is tests.

- The guard is one shared test module, `tests/trust/support/real_keychain.rs`, used by both test targets. `throwaway()` gives no store without `CI=true`, so a test cannot get one by leaving out a check. `runs(Option<&str>)` is the skip decision, tested on its own.
- The guard empties its service by `list_names`, so it also covers what `self_test` makes under a name the test never sees.
- `spike/live.rs` is the scan's one exception (`AM_LIVE=1`), as the ticket says.
- `crates/am-app/tests/accounts_tty.rs`, confirmed by reading: every `security` call and every `agentic` child gets `HOME` set to a temporary folder. The tests that reach the key prompt first create that home's own `test.keychain-db`, make it the default and unlock it. Its other tests end before the Keychain, or refuse on a non-terminal. No call runs with the owner's `HOME`, so it does not reach the login Keychain. This is from the source; nothing was run against the Keychain to check it.
- The other tests that start the `agentic` binary with the owner's `HOME` (`extract_cli.rs`, `exec_clean_cli.rs`, `department_cli.rs`) run only its helper commands, which build no store.

### Red run

Observed 2026-12-25, before any `src/` change, with `CI` unset. None of these runs touched the Keychain: the scan reads source, and the other two stopped at the compiler. The six tests themselves were not run on the old code, because on this Mac they would have written to the login Keychain.

1. The scan on the unchanged tests: `cargo nextest run -p am-e2e --test rule_12_real_keychain --no-fail-fast`

```text
        PASS [   0.017s] (1/3) am-e2e::rule_12_real_keychain the_live_runs_are_the_one_exception
        PASS [   0.018s] (2/3) am-e2e::rule_12_real_keychain the_scan_finds_each_way_to_reach_the_login_keychain
        FAIL [   1.502s] (3/3) am-e2e::rule_12_real_keychain every_real_keychain_test_is_ci_only_on_a_throwaway_service
    thread 'every_real_keychain_test_is_ci_only_on_a_throwaway_service' (16799628) panicked at crates/am-e2e/tests/trust/rule_12_real_keychain.rs:375:5:
    these tests would use the login Keychain in the commit gate; start each with `let Some(real) = real_keychain::throwaway() else { return };`:
    crates/am-e2e/tests/spike/c7_keychain.rs:23: keychain_store_read_delete_with_canary: no CI=true guard before the real store, a fixed service
    crates/am-e2e/tests/spike/c7_keychain.rs:48: a_second_set_is_refused_and_the_value_kept: no CI=true guard before the real store, a fixed service
    crates/am-e2e/tests/spike/c7_keychain.rs:80: the_self_test_round_trips_a_fresh_canary: no CI=true guard before the real store, a fixed service
    crates/am-e2e/tests/trust/rule_12_secret_store.rs:159: the_keychain_store_keeps_the_port_contract: no CI=true guard before the real store, a fixed service
    crates/am-e2e/tests/trust/rule_12_secret_store.rs:192: the_keychain_store_replaces_a_key_by_delete_then_set: no CI=true guard before the real store, a fixed service
    crates/am-e2e/tests/trust/rule_12_secret_store.rs:230: the_keychain_store_removes_a_key_by_exists_then_delete: no CI=true guard before the real store, a fixed service
     Summary [   1.503s] 3 tests run: 2 passed, 1 failed, 0 skipped
```

This is the scan's second run. The first named the same six, and also three harmless `am_app` imports; the scan was corrected.

2. The skip decision's test and the guarded tests, before the guard module existed: `cargo check -p am-e2e --test rule_12_secret_store --test spike --keep-going`

```text
error: couldn't find file `crates/am-e2e/tests/trust/support/real_keychain.rs`
  --> crates/am-e2e/tests/trust/rule_12_secret_store.rs:39:1
error: could not compile `am-e2e` (test "rule_12_secret_store") due to 1 previous error
```

3. The same command with the guard module in place, before `am_secrets::self_test` took a service:

```text
error[E0061]: this function takes 0 arguments but 1 argument was supplied
   --> crates/am-e2e/tests/spike/c7_keychain.rs:100:16
100 |     assert_eq!(am_secrets::self_test(real.service()), Ok(()));
error: could not compile `am-e2e` (test "spike") due to 1 previous error
```

## Plan Change Log

## Review Triage Log

### 2026-12-25 — Review pass

- verdicts: 9 findings — high 0, medium 4, low 5, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` The scan passes a fixed service held in a lower-case variable — the service must now be the guard's own `service()`, or a name bound to a new `agentic-manager-test-<uuid>`.
  - `[medium]` `[patch]` Uses from inside am-app and am-secrets go by bare names the scan did not match — it now matches `keychain(` and `self_test` in those crates' test items.
  - `[medium]` `[patch]` `cfg(all(target_os = "macos", test))`, `cfg(any(test, …))` and a `tests.rs` file were not read — they are now. None holds a use today.
  - `[medium]` `[patch]` A store built without `KeychainStore::` (`Default`, a type alias) or through `am_app::{self as app}` was missed — any mention of `KeychainStore` outside an import is now a use, and `self as` is an import finding.
  - `[low]` `[reject]` An inline `format!(…uuid…)` argument is refused as a fixed service — it fails a test that should use the shared guard, and lets nothing through; accepting it needs more parsing.
  - `[low]` `[reject]` A non-macOS `cfg` on a module or a file is not seen, only on the function — the same: it fails safe, no such test exists, and the fix adds parsing.
  - `[low]` `[patch]` `use am_secrets::{…, SecretStore as _}` was refused — only renaming the store or the crate is.
  - `[low]` `[patch]` A guard's text inside a string counted as a guard, and the test's comment claimed that case — the guard must now stand in code, and the case is in the test.
  - `[low]` `[patch]` The `with_service` comment said the tests never touch the login Keychain — it now says the store is in the login Keychain and that the commit gate never uses it.

### 2026-12-25 — Review pass (round 2, because round 1 fixed mediums)

- verdicts: 3 findings — high 0, medium 1, low 2, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` A helper in `src/` under `feature = "test-support"` was not read, and that is a common pattern here — those items are now read as test code; none uses the store.
  - `[low]` `[patch]` An out-of-line `cfg(test)` module was read only from `tests.rs` — any file ending in `tests.rs` is now read, and the header names the limit that stays (another file name; there is none).
  - `[low]` `[patch]` `use am_app::runtime::{self as rt}` was refused — only `self as` in the crate's own braces is.

## Verification

**Commands:**
- `cargo nextest run -p am-e2e --test rule_12_real_keychain --test rule_12_secret_store --test spike` without `CI` -- expected: all pass; the seven Keychain tests print the skip reason
- `cargo xtask register` -- expected: DR-450 closed, no finding
- the commit gate (`just check` in git's pre-commit) -- expected: passes

**Manual checks:**
- The macOS CI job is the only proof on the real Keychain (`CI=true` is never set on the owner's Mac).

## Auto Run Result

**Summary:** the six tests of DR-450 and story 4.53's get the real Keychain only through one guard, which gives no store without `CI=true` and otherwise a throwaway service that it empties. A source scan fails on a test that goes another way.

**Files changed:**
- `crates/am-secrets/src/lib.rs` -- `self_test` takes its service; the `with_service` comment says the new rule
- `crates/am-app/src/main.rs` -- `agentic spike c7` passes `SERVICE`
- `crates/am-e2e/tests/trust/support/real_keychain.rs` -- new: the guard and the skip decision
- `crates/am-e2e/tests/trust/rule_12_real_keychain.rs` -- new: the scan and its own tests
- `crates/am-e2e/tests/trust/rule_12_secret_store.rs`, `crates/am-e2e/tests/spike/c7_keychain.rs` -- the seven tests use the guard; tests of the skip decision
- `crates/am-e2e/Cargo.toml` -- the scan's test target
- `docs/deferred-register.md` -- DR-450 closed

**Review:** two rounds, 12 findings. Patched: 5 medium, 5 low. Rejected: 2 low (reasons in the log). Deferred: none. No follow-up review recommended: round 2 patched no high.

**Verification:** without `CI`, the story's 24 selected tests pass and the seven Keychain tests print the skip reason; clippy on am-secrets, am-app and am-e2e and `cargo xtask register` pass. The commit gate runs with the commit.

**Residual risks:** the real-Keychain half has not run on this change; only the macOS CI job proves it. The scan reads text, and its header lists what it does not see.

## Finishes

- finished 2026-12-25T14:54:42Z, source 8abea0fa2753
