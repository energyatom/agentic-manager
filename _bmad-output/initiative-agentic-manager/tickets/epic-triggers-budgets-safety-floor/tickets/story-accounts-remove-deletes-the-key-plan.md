---
title: 'accounts remove deletes the key'
type: feature
ticket: '52'
created: '2026-12-23'
status: built
baseline_revision: '87fc0f7ed30ef21a8fadb73d4a9f6218fc843c73'
route: full
route_source: auto
risk: high
review: ''
review_source: ''
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: ['oversized']
deferred: []
source_seal: 4a4379f1eeb001db9ae052374be35fe801567e7861b509bfc7915de7eff9b9ee
---

# Plan: story 4.52, accounts remove deletes the key

<intent-contract>

## Intent

**Problem:** `agentic accounts remove` asks nothing and leaves the Account's key in the Keychain, so a leaked or retired key stays on the Mac (DR-425).

**Approach:** `remove` asks for the id and `yes`, then under `user.lock` ends the confirmation (`remove_started`), deletes the entry of the Account's own id without reading it, and only then removes the Account, with History and the audit saying what became of the key. An interrupted removal leaves the Account unusable and is finished by the same command. `--keep-key` leaves the entry.

## Boundaries & Constraints

**Always:** AD-15 *Remove* and *Record*, AD-17, AD-25. A real terminal; `Actor::Human`; everything read again under the lock; `exists` and `delete` only, for a kebab-case id that is the Account's own. Before the typed id and `yes`: no Keychain call, no record, no write.

**Never:** `get` or `set`; an entry a `secret_ref` or a `backup-key:` id names; a new `is_widening` kind, config field, migration, dependency or crate; "was removed" of an unfinished removal; a key or a part of one in any text. Out of scope: the Account card (5.5), orphaned entries (4.53), revoking at the provider.

## I/O & Edge-Case Matrix

| # | Input / State | Expected | Test (`accounts_remove.rs` unless named) |
|---|---|---|---|
| 1 | keyed Account, id and `yes` | sentence word for word; `exists`, `delete`; started before the delete, file after it; one History entry and `removed`, both saying deleted | `removing_a_keyed_account_deletes_its_key_and_says_so` |
| 2 | wrong id, not `yes`, time-out, Ctrl-C, end of input, a pipe | no Keychain call, nothing written | `without_the_id_and_yes_nothing_happens` |
| 3 | crash after the start, after the delete, before the file write | in the file, no key used or read, words name `remove`; the same command finishes: `deleted`, `gone`, `gone` | `a_crash_before_the_file_write_is_finished_by_the_same_command` |
| 4 | entry deleted by hand after a crash; none at the start; one that appeared since | `gone`; `absent`; `deleted` | `what_a_rerun_finds_decides_what_it_records` |
| 5 | crash after the file write | the same command asks nothing, deletes nothing, leaves no pending write and one `removed`; a third run is unknown | `a_crash_after_the_file_write_is_finished_without_asking` |
| 6 | the Account gone from the file, latest record `remove_started` | asks nothing; `gone` or `kept` by one `exists`, `absent` or `kept` with none; a no-change History entry | `an_unfinished_removal_whose_account_left_the_file_is_recorded` |
| 7 | live record, the Account not in the file | the whole flow; file byte-identical; an unaccepted edit or a lost file refused | `a_live_record_without_its_entry_takes_the_whole_flow` |
| 8 | crash, then `change --new-key`, `--no-key`; an `ollama` Account | confirmed again; only `remove` named | `an_unfinished_removal_can_be_confirmed_again_instead` |
| 9 | `backup-key:<id>`, in the store and in the file | never reaches `delete` | `a_backup_key_is_never_reached` |
| 10 | the Keychain refuses `delete`, or cannot answer `exists` | in the file, entry in place; nothing written, names `--keep-key` | `a_keychain_that_refuses_removes_nothing` |
| 11 | `--keep-key`; after a crash that followed the delete | no call, `kept`; `gone` | `keep_key_leaves_the_entry_and_is_recorded` |
| 12 | no entry | removed, `absent`, says there was no key | `an_entry_deleted_by_hand_is_no_error` |
| 13 | keyless, with and without a leftover entry, with `--keep-key`, added again after a deletion | deleted; `absent`; DR-195's words; not told a key may remain | `a_keyless_removal_deletes_what_an_earlier_setup_left`, `accounts_keyless.rs` |
| 14 | named by a seat, fallback, capability or Source; an unreachable project | refused, no call; `--force` names what it skips | `a_named_account_or_an_unreachable_project_still_refuses` |
| 15 | `secret_ref` names another entry | that entry stays | `an_entry_a_secret_ref_names_is_left_alone` |
| 16 | something changed while a prompt waited | refused under the lock, no call | `a_change_while_the_prompt_waits_refuses` |
| 17 | leak scan after removals | nothing found | `rule_12_leak_scan.rs` |
| 18 | the store port | `exists` then `delete`, entry there and missing, on the fake and the macOS Keychain | `rule_12_secret_store.rs` |

</intent-contract>

## Code Map

- `crates/am-app/src/accounts.rs` -- `parse`, `USAGE`, today's `remove` and `removed_key_words`, `list` (calls `get` for each keyed Account), `refused_words`.
- `crates/am-app/src/accounts/change.rs` -- reuse `note`, `read_answer`, `shown_whole`, `not_shown_whole` and the order of its three steps.
- `crates/am-app/src/key_use.rs` -- `once`, `unfinished`, `change_command`, `last_confirmed` know only the two replacements.
- `crates/am-config/src/writer.rs` -- `apply_with_audit`, `apply_unchanged_with_audit`: the History entry has no words of its own; its `diff` text is the only place for them. `is_widening` is not touched.
- `crates/am-store` -- unchanged: `record_config_notes` takes `account_removed`; `config_history::complete` commits an intent's notes also when it settles one.

## Tasks & Acceptance

- [x] Tests of the matrix, failing first; the older tests that pin a kept key or a remove without prompts changed on purpose.
- [x] `writer.rs` -- words at the head of a History entry's diff.
- [x] `key_use.rs` -- one reading of an unfinished removal.
- [x] `accounts/remove.rs`, `accounts.rs` -- the command, the flag, `list`, the words and docs.

## Implementation Notes

- The workflow's two implementing subagents were not used: here a subagent can only run detached, which the workflow forbids. The phases are kept in order in one session (tests, red run logged, then source).
- `tickets.py find` cannot resolve this epic ("both plans for ticket 18"), so the entry was read from `tickets.toml` directly.

### Red run

2026-12-23, before any file under a `src/` folder changed (base 87fc0f7). Cut to the failing tests, the summary and the first lines of some failures.

```
$ CARGO_TARGET_DIR=~/cargo-target/s452 cargo nextest run --no-fail-fast -p am-app -p am-e2e --test accounts_remove --test accounts_change --test accounts_keyless --test accounts_cli --test user_accounts --test accounts_migrate --test rule_12_leak_scan --test rule_12_secret_store
        FAIL [   0.173s] (  1/263) am-app::accounts_change a_failed_delete_leaves_the_held_key_named_for_its_old_destination
        FAIL [   1.353s] ( 37/263) am-app::accounts_change an_account_whose_record_a_remove_ended_is_confirmed_by_change
        FAIL [   0.787s] ( 87/263) am-app::accounts_cli remove_of_an_unreferenced_account_has_history_and_undo
        FAIL [   0.099s] (115/263) am-app::accounts_keyless add_never_names_a_keyless_record_as_where_a_held_key_was_last_confirmed
        FAIL [   0.197s] (125/263) am-app::accounts_keyless remove_after_a_keyless_provider_change_says_the_old_key_may_remain
        FAIL [   0.339s] (130/263) am-app::accounts_keyless removing_a_keyless_account_deletes_a_leftover_key_and_says_so
        FAIL [   0.414s] (132/263) am-app::accounts_keyless remove_describes_an_entry_by_its_records_key_state
        FAIL [   0.262s] (175/263) am-app::accounts_remove a_backup_key_is_never_reached
        FAIL [   0.137s] (177/263) am-app::accounts_remove a_crash_after_the_file_write_is_finished_without_asking
        FAIL [   0.123s] (179/263) am-app::accounts_remove a_crash_before_the_file_write_is_finished_by_the_same_command
        FAIL [   0.074s] (181/263) am-app::accounts_remove a_keychain_that_refuses_removes_nothing
        FAIL [   0.143s] (182/263) am-app::accounts_remove a_keyless_removal_deletes_what_an_earlier_setup_left
        FAIL [   0.159s] (183/263) am-app::accounts_remove a_live_record_without_its_entry_takes_the_whole_flow
        FAIL [   0.052s] (184/263) am-app::accounts_remove an_entry_a_secret_ref_names_is_left_alone
        FAIL [   0.073s] (185/263) am-app::accounts_remove an_entry_deleted_by_hand_is_no_error
        FAIL [   0.070s] (186/263) am-app::accounts_remove an_unfinished_removal_can_be_confirmed_again_instead
        FAIL [   0.128s] (187/263) am-app::accounts_remove keep_key_leaves_the_entry_and_is_recorded
        FAIL [   0.277s] (188/263) am-app::accounts_remove an_unfinished_removal_whose_account_left_the_file_is_recorded
        FAIL [   0.197s] (189/263) am-app::accounts_remove removing_a_keyed_account_deletes_its_key_and_says_so
        FAIL [   0.190s] (191/263) am-app::accounts_remove what_a_rerun_finds_decides_what_it_records
        FAIL [   0.290s] (193/263) am-app::accounts_remove without_the_id_and_yes_nothing_happens
        FAIL [   1.209s] (195/263) am-app::accounts_remove a_change_while_the_prompt_waits_refuses
        FAIL [   1.320s] (204/263) am-app::accounts_remove a_named_account_or_an_unreachable_project_still_refuses
        FAIL [   0.058s] (210/263) am-app::user_accounts add_names_where_a_reused_key_was_last_confirmed_even_after_a_removal
        FAIL [   0.929s] (222/263) am-app::user_accounts a_removed_account_is_recorded_and_then_refused
        FAIL [   1.070s] (238/263) am-app::user_accounts an_unreachable_project_is_named_and_only_force_lifts_its_refusal
        FAIL [   0.819s] (258/263) am-e2e::rule_12_leak_scan a_canary_account_leaves_no_key_in_logs_journal_audit_or_config
     Summary [  28.365s] 263 tests run: 236 passed, 27 failed, 1 skipped

    thread 'removing_a_keyless_account_deletes_a_leftover_key_and_says_so' (411417) panicked at crates/am-app/tests/accounts_keyless.rs:1686:5:
      left: []
     right: ["exists:llama", "delete:llama"]
    thread 'a_backup_key_is_never_reached' (411837) panicked at crates/am-app/tests/accounts_remove.rs:956:13:
    assertion `left == right` failed: true: agentic: removed the Account 'backup-key:0190a1b2-0000-7000-8000-000000000001' from this Mac's Accounts.
    thread 'a_crash_after_the_file_write_is_finished_without_asking' (411848) panicked at crates/am-app/tests/accounts_remove.rs:758:17:
    agentic: there is no Account with the id given (`agentic accounts list` shows the Accounts on this Mac; `agentic accounts add` adds one).
    thread 'without_the_id_and_yes_nothing_happens' (411926) panicked at crates/am-app/tests/accounts_remove.rs:636:17:
    assertion `left == right` failed: a wrong id: agentic: removed the Account 'cloud' from this Mac's Accounts.
```

Each test stops at its first failure, so its later cases were not seen red one by one. Never seen red, because they pass on the old code too: row 18 (the port already keeps that contract, both stores), row 14's refusals without `--keep-key`, row 7's refusals of an unaccepted edit and a lost file, row 9 while the id is not in the file, and the edited setups of `accounts_migrate.rs`, `a_remove_that_fails_after_the_file_was_written_says_it_was_removed` and `add_and_remove_run_while_a_project_store_is_held`.

Row 7's test failed above for a fault of its own set-up (it left the file readable by others, which every command refuses), found on the first run with the source changed and corrected then. So row 7 was never seen red for its own reason. Neither were the tests written after the source: `a_removed_accounts_key_is_nowhere_after_the_removal` (row 17) and the two unit tests in `accounts/remove.rs`.

#### Review round 1

2026-12-23, the tests of the review's lows 1, 3 and 4 on commit 010c9a1's source:

```
$ CARGO_TARGET_DIR=~/cargo-target/s452 cargo nextest run --no-fail-fast -p am-app --test accounts_remove
        FAIL [   0.058s] ( 4/18) am-app::accounts_remove the_usage_lines_are_aligned
        FAIL [   0.492s] ( 7/18) am-app::accounts_remove an_unfinished_keyless_removal_never_claims_a_key
        FAIL [   1.165s] (11/18) am-app::accounts_remove an_unfinished_removal_whose_account_left_the_file_is_recorded
     Summary [   3.035s] 18 tests run: 15 passed, 3 failed, 0 skipped
    false: Finished the removal of the Account 'cloud', which was no longer in accounts.yaml. Its key was kept in this Mac's Keychain (--keep-key).
    assertion `left == right` failed: true false true ["remove", "cloud"]: Finished the removal of the Account 'cloud', which was no longer in accounts.yaml. Its key was kept in this Mac's Keychain.
```

The second case of `an_unfinished_keyless_removal_never_claims_a_key` (a key stored before the Account became keyless) was not seen red: the first case stops the test, and its set-up was corrected after the source changed.

Low 5: with a script of its own per case, `without_the_id_and_yes_nothing_happens` passes on the source as it was, so there was nothing to fix. To see it fail, the check of the typed id and the refusal of an unanswered prompt were switched off for `--keep-key` for one run and put back:

```
        FAIL [   1.741s] (16/18) am-app::accounts_remove without_the_id_and_yes_nothing_happens
    not refused: [
        "a wrong id [\"remove\", \"cloud\", \"--keep-key\"]: exit 0",
        "end of input at the id [\"remove\", \"cloud\", \"--keep-key\"]: exit 0",
        "end of input at yes [\"remove\", \"cloud\", \"--keep-key\"]: exit 0",
        "Ctrl-C at the id [\"remove\", \"cloud\", \"--keep-key\"]: exit 0",
        "Ctrl-C at yes [\"remove\", \"cloud\", \"--keep-key\"]: exit 0",
        "time-out at the id [\"remove\", \"cloud\", \"--keep-key\"]: exit 0",
        "time-out at yes [\"remove\", \"cloud\", \"--keep-key\"]: exit 0",
    ]
     Summary [   3.229s] 18 tests run: 17 passed, 1 failed, 0 skipped
```

Not seen red with `--keep-key`: `y`, `YES`, an empty answer, Ctrl-C after `yes`, and a pipe. The permission check of the session refused the edits that would have switched those three checks off, and they were not made another way.

## Plan Change Log

- 2026-12-23: reopened for review round 1 (four lows): the recovery's words for a keyless Account and for a deletion that did not happen, a lost space in the usage text, and `--keep-key` tested on a terminal script of its own.

- 2026-12-23: `accounts.rs`'s unit test `removes_words_never_say_no_key_when_the_record_cannot_be_read` went with the function it tested. A record that cannot be read now refuses the removal before any prompt; what is left of the case is `a_kept_key_is_never_told_as_none_when_one_may_remain` in `accounts/remove.rs`.
- 2026-12-23: the words travel as the note's `said` argument (`am_config::SAID`), so the audit holds them too, and the writer puts them at the head of the diff.

## Review Triage Log

## Design Notes

- **What the ticket assumes of a crash after the file write is not what the store does.** Ticket and AD-15 say settling the pending write commits its History entry but not its `account_removed`. `am-store`'s `config_history::complete` commits an intent's audit notes with it, also when it settles one (story 2.14 relies on that). So the lock taken by the next command commits `removed` itself, with the outcome the run that made it recorded (`deleted`), beside its History entry. The run after it asks nothing, makes no Keychain call and writes no second entry; the ticket's `gone`, its one `exists` and its extra no-change entry do not happen on that path. When another command settled it first, the removal is complete and `remove` refuses the id as unknown. Changing the settle to drop the note would break the "one transaction" rule, so it stays and is an owner question in the PR. The recovery the ticket describes is built all the same and reached when the Account left the file another way after `remove_started`.
- **A second `remove_started`** is written only when none in the unfinished run of them records what `exists` says now: so an entry that appeared after a start that found none is recorded before it is deleted, and a crash after that delete is told as `gone`, not `absent`.
- **History's words** are the first line of the entry's diff, before `---`: no migration, and the audit holds the value.
- **Outcome with `--keep-key` over a start that found no entry** is `absent`, with no call: `kept` would be of an entry that was not there.

## Verification

- `cargo nextest run -p am-app -p am-e2e -p am-config` -- 3,006 of 3,007 passed; the one failure was row 7's set-up (Red run), which passes since. All 18 matrix rows have a test that ran and passed.
- `just check` -- in the commit gate

## Finishes

- finished 2026-12-22T20:12:58Z, source 23b5a13178f7
- finished 2026-12-23T02:11:56Z, source 4a4379f1eeb0
