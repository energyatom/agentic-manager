---
title: 'accounts list flags orphaned Keychain entries'
type: feature
ticket: '53'
created: '2026-12-24'
status: built
baseline_revision: 'cbf4b38ff736cfa88ff13b54981b31894154560c'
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
warnings: ['oversized']
deferred: []
source_seal: ca48ad60aa730a20c76ee9c070d47e509aa580550455349205df9a13f6d6fbf4
---

# Plan: story 4.53, accounts list flags orphaned Keychain entries

<intent-contract>

## Intent

**Problem:** a key can stay in the Keychain with no Account (removed before story 4.52, or kept with `--keep-key`), and nothing in the app says so (DR-425).

**Approach:** `agentic accounts list` ends with the entries of service `agentic-manager` that no Account matches, by name only, through a new `SecretStore::list_names` that loads attributes only.

## Boundaries & Constraints

**Always:** AD-15 *Orphaned entries*, AD-17. An entry matches when the user Accounts file, a live confirmation record, or the old `models/accounts.yaml` of a known project holds its name as an Account id. The app's own entries come from one list in `am-domain`. Names pass the redaction layer, control characters escaped. The words are pinned, name no `accounts` command and never advise deleting outright. Anything that cannot be read means nothing is flagged and one line says the check was not made; the exit code never changes.

**Never:** `get`, `set`, `delete` or `exists` for the check; a value shown or masked; `list_names` called from anywhere but `accounts list`; a lock taken, a question asked, anything deleted; a new dependency, config field or migration.

## I/O & Edge-Case Matrix

| # | Input / State | Expected | Test (`accounts_orphans.rs` unless named) |
|---|---|---|---|
| 1 | two keyed Accounts; a kept key, a stray entry, a `backup-key:` entry | exactly the first two named, the whole text word for word; one `list_names`, a `get` only for the two Accounts | `list_names_exactly_the_entries_no_account_matches` |
| 2 | no orphan, also with an unreachable project | no line of the check | `with_no_orphan_nothing_is_said` |
| 3 | no Account at all, one stray entry | today's hint, then the entry | `with_no_account_a_stray_entry_is_still_named` |
| 4 | a known project's old file names the entry | not flagged; after `migrate` still not, and the key works | `accounts_migrate.rs`: `a_key_an_old_project_names_is_not_flagged_and_works_after_migrate` |
| 5 | that project unreachable, its record unreadable, its old file unreadable, not YAML, or with an entry without an id | flagged beside the project, named as not checked; an id that could be read still matches | `a_project_that_cannot_be_checked_is_named_beside_the_entry` |
| 6 | removal cut before the file write; after it with `--keep-key`; accepted hand edit after a cut before the delete | not flagged; flagged; flagged, before and after the removal is finished | `an_unfinished_removal_is_flagged_once_its_account_left_the_file` |
| 7 | the Accounts file gone, live records there | no Account's entry flagged | `a_lost_accounts_file_flags_no_confirmed_account` |
| 8 | file not YAML or with an entry without an id; user store unreadable; the Keychain answers an error | the Accounts that can be shown, one line that the check was not made, the exit code as before | `what_cannot_be_read_flags_nothing_and_says_so` |
| 9 | an entry name with an escape sequence, a line break, a bidi override, a key shape | escaped, redacted, one line each | `a_name_is_escaped_and_redacted` |
| 10 | a keyless Account over a leftover entry | not flagged | `a_keyless_accounts_leftover_entry_is_not_flagged` |
| 11 | an `add` or a removal running beside `list` | its entry is not flagged; a lock held to the end of the wait: check not made | `an_account_changing_meanwhile_is_not_flagged`, `a_lock_that_stays_held_means_no_check` |
| 12 | leak scan after a kept key and a key-shaped name are listed | nothing found | `rule_12_leak_scan.rs`: `a_removed_accounts_key_is_nowhere_after_the_removal` |
| 13 | the port: names only, of its own service | fake and macOS Keychain (test service); not supported elsewhere | `rule_12_secret_store.rs` |
| 14 | the app's own entries | the `backup-key:` prefix, nothing looser | `am-domain/tests/app_entries.rs` |
| 15 | the old file's ids | read alone, whole or not | `am-config/tests/accounts_migration.rs`: `the_old_files_ids_are_read_alone` |
| 16 | a caller of `list_names` elsewhere, or a run's store | `check-deps` fails naming it; the run's store refuses | `xtask/tests/check_deps.rs`, `run_destinations.rs` |

</intent-contract>

## Code Map

- `crates/am-app/src/accounts.rs` -- `list` (its early return with no Accounts, its two refusals); its `out` is already `Redacting`, so a printed name passes the redaction layer.
- `crates/am-app/src/key_use.rs` -- reuse `live_record`, `wait_for_lock`.
- `crates/am-app/src/user.rs` -- reuse `Standing::read`, `shown`, `reachable`. `runtime::records` skips a record it cannot read, so it cannot be used to say what was not checked.
- `crates/am-config/src/account_migration.rs` -- `legacy_accounts` reads the whole old file; the check needs its ids alone and whether all were read.
- `crates/am-domain/src/secrets.rs`, `crates/am-secrets/src/lib.rs`, `crates/am-testkit/src/lib.rs`, `crates/am-app/src/providers.rs` (a run's two stores) and the test doubles implement the port.
- `xtask/src/deps.rs` -- `expose_findings` is the model for a caller rule.

## Tasks & Acceptance

- [x] Tests of the matrix, failing first (row 13's macOS half was added after the build and was not seen red, see Implementation Notes).
- [x] `am-domain`, `am-secrets`, `am-testkit`, `providers.rs` -- `list_names`, the app's own entries.
- [x] `am-config` -- the old file's ids.
- [x] `accounts/orphans.rs`, `accounts.rs` -- the check and its words.
- [x] `xtask/src/deps.rs` -- only `accounts list` calls it.

## Implementation Notes

- The workflow's two implementing subagents are not used: here a subagent can only run detached, which the workflow forbids (as in story 4.52). The phases are kept in order in one session (tests, red run logged, then source).
- `tickets.py find` cannot resolve the ticket (no active initiative is set in this worktree), so the entry was read from `tickets.toml` directly.

- **The macOS Keychain's own `list_names`** (row 13). In the first build the session's permission check (auto mode) refused the edit that added its contract test, because the test writes entries to the real Keychain; it was not made another way and became an owner question in the PR.
- 2026-12-24, reopened: the owner approved that test, CI-only. `the_keychain_store_lists_its_names_in_ci` (`rule_12_secret_store.rs`, beside the port's other Keychain tests) runs only on macOS with `CI=true` and returns before it builds a store otherwise. It uses a fresh service `agentic-manager-test-<uuid>`, never `agentic-manager`, and canary values; it asserts exactly the names it made and no value, and a guard deletes its entries even on a panic. The fake store now runs the same shared case. No file under a `src/` folder changed.
- **No red run for that test.** `list_names` already existed when it was written, and it must not run on this Mac, so it was never seen failing. Seen here without `CI`: it compiles, clippy is clean, and it prints `skipped: the Keychain's list_names is tested only with CI=true`. Its first real run is the PR's macOS job.

### Red run

2026-12-24, before any file under a `src/` folder changed (base cbf4b38). `CARGO_TARGET_DIR=~/cargo-target/s453`. First with the recording Keychain of `accounts_orphans.rs` still without `list_names`, so every test compiles and fails for its own reason:

```
$ cargo nextest run --no-fail-fast -p am-app --test accounts_orphans
     Summary [   0.484s] 11 tests run: 0 passed, 11 failed, 0 skipped
        FAIL [   0.021s] ( 1/11) am-app::accounts_orphans with_no_account_a_stray_entry_is_still_named
        FAIL [   0.022s] ( 2/11) am-app::accounts_orphans a_name_is_escaped_and_redacted
        FAIL [   0.141s] ( 3/11) am-app::accounts_orphans what_cannot_be_read_flags_nothing_and_says_so
        FAIL [   0.142s] ( 4/11) am-app::accounts_orphans a_lost_accounts_file_flags_no_confirmed_account
        FAIL [   0.143s] ( 5/11) am-app::accounts_orphans an_account_changing_meanwhile_is_not_flagged
        FAIL [   0.144s] ( 6/11) am-app::accounts_orphans a_keyless_accounts_leftover_entry_is_not_flagged
        FAIL [   0.144s] ( 7/11) am-app::accounts_orphans a_lock_that_stays_held_means_no_check
        FAIL [   0.222s] ( 8/11) am-app::accounts_orphans list_names_exactly_the_entries_no_account_matches
        FAIL [   0.253s] ( 9/11) am-app::accounts_orphans an_unfinished_removal_is_flagged_once_its_account_left_the_file
        FAIL [   0.483s] (10/11) am-app::accounts_orphans a_project_that_cannot_be_checked_is_named_beside_the_entry
        FAIL [   0.484s] (11/11) am-app::accounts_orphans with_no_orphan_nothing_is_said

    thread 'an_unfinished_removal_is_flagged_once_its_account_left_the_file' (2012922) panicked at crates/am-app/tests/accounts_orphans.rs:542:9:
      left: []
     right: ["cloud"]
    thread 'a_keyless_accounts_leftover_entry_is_not_flagged' (2012919) panicked at crates/am-app/tests/accounts_orphans.rs:660:5:
    assertion `left == right` failed: no key is read
      left: []
     right: ["list_names"]
```

Then the other tests, and the recording Keychain with its `list_names`:

```
$ cargo nextest run --no-fail-fast -p am-app --test accounts_migrate a_key_an_old_project_names
        FAIL [   0.428s] (1/1) am-app::accounts_migrate a_key_an_old_project_names_is_not_flagged_and_works_after_migrate
$ cargo nextest run --no-fail-fast -p am-e2e --test rule_12_leak_scan a_removed_accounts_key
        FAIL [   0.457s] (1/1) am-e2e::rule_12_leak_scan a_removed_accounts_key_is_nowhere_after_the_removal
    assertion failed: ran.out.contains(&format!("  '{ACCOUNT_A}'\n"))
$ cargo nextest run --no-fail-fast -p xtask --test check_deps list_names
        FAIL [   0.376s] (1/1) xtask::check_deps list_names_outside_accounts_list_fails_check_deps
    crates/am-app/src/accounts.rs: must fail
$ cargo nextest run --no-fail-fast -p am-domain --test app_entries
error[E0432]: unresolved import `am_domain::secrets::is_app_entry`
$ cargo nextest run --no-fail-fast -p am-config --test accounts_migration
error[E0425]: cannot find function `legacy_account_ids` in crate `am_config`
$ cargo nextest run --no-fail-fast -p am-app --test accounts_orphans
error[E0407]: method `list_names` is not a member of trait `SecretStore`
$ cargo nextest run --no-fail-fast -p am-app --test run_destinations
error[E0599]: no method named `list_names` found for reference `&Arc<dyn SecretStore>` in the current scope
$ cargo nextest run --no-fail-fast -p am-e2e --test rule_12_secret_store
error[E0599]: no method named `list_names` found for struct `Arc<FakeSecretStore>` in the current scope
```

Each test stops at its first failure, so its later cases were not seen red one by one. Rows whose expected result is "not flagged" (6 before the file write, 7, 10) fail here only because no name is listed at all.

## Plan Change Log

## Review Triage Log

### 2026-12-24 — Review pass
- verdicts: 3 findings — high 0, medium 1, low 2, false 0, maybe-false 0
- findings:
  - `[low]` `[reject]` the macOS Keychain's own `list_names` has no test — true, and an unmet part of the ticket's verify line; not fixable here, because the session's permission check refused the edit. Open owner question in the PR. The reviewer read the pinned store crate and found the search loads attributes only.
  - `[low]` `[reject]` a `spike-canary-…` entry of `agentic spike c7` can be flagged — real only while that developer command runs or after it was killed before its own delete; the ticket fixes the list to the `backup-key:` prefix for this story, and a leftover canary is of no use to anyone, so naming it does no harm. Named in the PR.
  - `[medium]` `[patch]` a project whose `models` folder is a link to a missing folder counted as checked, so its key was flagged without the project — confirmed; the case "a broken link to its folder" was added and seen red (`accounts_orphans.rs:486`, 10 passed, 1 failed), then `legacy_account_ids` answers "not whole" for it.

### 2026-12-24 — Review pass (round 2, because round 1 fixed a medium)
- verdicts: 2 findings — high 0, medium 2, low 0, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` another project at a known project's recorded folder counted as that project, checked — confirmed (`reachable` looks only for a `company.yaml`); the case "another project there" was added and seen red (`accounts_orphans.rs:503`), then the check compares `company.yaml`'s project id with the record's and names the moved project by its id. A company file that cannot be read makes its project not checked too (case "company unreadable"); its old ids still count.
  - `[medium]` `[patch]` `user::shown` let some invisible characters through (Hangul filler, tag characters, Arabic letter mark), so a stray entry could look like an Account in use — confirmed; three names were added to `a_name_is_escaped_and_redacted` and seen red (`accounts_orphans.rs:673`), then `shown` uses the repository's one table, `am_domain::text::is_hidden`, which holds every character it escaped before. The other callers of `shown` escape more now, too.

## Design Notes

- **`list_names` has no default in the trait**, so a store that forgets it does not compile. A run's stores refuse it.
- **Order of the reads.** The Accounts file is read before the names and again after them, and a held `user.lock` is waited for (bounded, not taken) in between: `add` stores a key before it writes the file and a removal deletes one before it writes the file, both under that lock, so one of the two reads holds the Account. The wait happens only when an entry looks orphaned.
- **An entry whose id cannot be read** (in the user file) could be the Account of any name listed, so the check is not made; in an old project file the project is named as not checked.
- **A project whose root record cannot be read** is named by its id, because its folder is unknown.

## Verification

- `cargo nextest run -p am-app -p am-domain -p am-config -p am-net -p am-testkit -p am-e2e -p xtask` -- all pass
- `just check` -- in the commit gate

## Auto Run Result

- **Summary:** `agentic accounts list` ends with the Keychain entries of its service that no Account matches, by name only. No value is read, nothing is deleted or asked, and the exit code never changes.
- **Files:** `accounts/orphans.rs` (new, the check and its words); `accounts.rs` (`list` calls it; usage and module docs); `key_use.rs` (the lock wait says whether the lock is free); `user.rs` (`shown` uses the repository's table of hidden characters); `providers.rs` (a run's stores refuse `list_names`); `am-domain/secrets.rs` (the port, the app's own entries); `am-secrets`, `am-testkit` (the stores); `am-config/account_migration.rs` (`legacy_account_ids`); `xtask/deps.rs` (the caller rule); tests as in the matrix.
- **Review:** two rounds, 5 findings: 3 medium patched (each first seen red), 2 low rejected with their reasons in the triage log, none deferred.
- **Follow-up review recommended:** false (no high; the owner's rule is at most two rounds, then checks only).
- **Verification on the final source:** the command above without the tests that use the real Keychain: 3413 passed, 6 skipped; `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` and `cargo xtask check-deps` clean. The commit gate runs everything.
- **Residual risk:** `KeychainStore::list_names` is tested only on the macOS CI runner (Implementation Notes); a project this Mac never opened cannot be named as not checked, which is why the words always say an older project may need the key.

## Finishes

- finished 2026-12-23T19:30:49Z, source ca48ad60aa73
- finished 2026-12-24T07:32:08Z, source ca48ad60aa73
