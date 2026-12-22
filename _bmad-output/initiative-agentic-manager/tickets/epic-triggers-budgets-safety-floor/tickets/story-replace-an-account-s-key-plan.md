---
title: "Replace an Account's key (`accounts change <id> --new-key`)"
type: feature
ticket: '48'
created: '2026-12-22'
status: built
baseline_revision: '9bb7bb34ba3bf28c62d7c115b37e97076bf85407'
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
source_seal: c54fc141b81df819d9540c6a02b15839860fa9a2bf8152ffab782e7db5f177aa
---

# Plan: story 4.48, replace an Account's key

<intent-contract>

## Intent

**Problem:** no command replaces a stored key: `change` with the same provider keeps it, `remove` is refused while a seat names the Account, `add` refuses an existing id. The owner cannot respond to a wrong, expired or leaked key (DR-422), and any pasted text is stored as a key (DR-420).

**Approach:** `agentic accounts change <id> --new-key` replaces the key of a keyed Account at its unchanged destination, in the provider change's crash-safe order with `reason: key_replaced`; one shared hidden key prompt checks the key's shape for `add`, `change` and `--new-key`.

## Boundaries & Constraints

**Always:** AD-15 *Key replacement*, *Key shape*, *Retirement*; AD-17; AD-25. A real terminal, the sentence, the id, `yes`, then the hidden prompt. One `delete`, then one `set`, no `get` or `exists`. Everything read again under `user.lock`. `Actor::Human`. The key is a `SecretString` handed straight to `am-secrets`. Every refusal before step 1 writes nothing.

**Never:** a new config field or `is_widening` kind; a new dependency or crate; the key, a part, its length or a hash of it in output, records or logs; confirming a destination the file does not hold, or one the live or unfinished record contradicts; a real key or provider call. Out of scope: the UI action (5.21), revoking at the provider.

## I/O & Edge-Case Matrix

| # | Input / State | Expected | Test (`accounts_change.rs` unless named) |
|---|---|---|---|
| 1 | live keyed Account, id and `yes`, new key | delete, set; file and projects byte-identical; one History entry; records `key_replaced`; `test` sends only the new key; the last line says the old one works until revoked | `a_new_key_replaces_only_the_key` |
| 2 | wrong id, not `yes`, time-out, Ctrl-C, empty key, a pipe | refused (130 for Ctrl-C), no Keychain call, nothing written | `a_refused_new_key_makes_no_keychain_call_and_writes_nothing` |
| 3 | crash before and after the delete, after the set, during the last write | no key used; words name `--new-key`, never `--provider` or "was removed"; the same command then succeeds | `a_crash_at_any_step_is_finished_by_the_same_command` |
| 4 | Keychain refuses the delete or the set | as row 3 | `a_keychain_failure_names_new_key_as_the_way_to_finish` |
| 5 | listed unconfirmed by `migrate`; and that run interrupted | the sentence shows the file's destination; completes; interrupted, names `--new-key` | `new_key_completes_a_first_confirmation`, `an_interrupted_first_confirmation_names_new_key` |
| 6 | live record differs from the file in provider, host, port or key state | refused before any prompt, nothing written, names the reason and `change <id>` | `a_moved_destination_is_never_confirmed_by_new_key` |
| 7 | provider change interrupted before or after `account_key_set`, file at the old destination | as row 6; its own flags still named | `new_key_never_finishes_a_provider_change` |
| 8 | reserved, keyless, `ollama`, unknown; beside `--provider`, `--base-url`, `--no-key` | refused in words, nothing written | `new_key_is_refused_where_there_is_no_key_to_replace`, `new_key_takes_no_other_flag` |
| 9 | each new-key prompt: whitespace, control character, quote | refused, nothing stored, no part printed | `a_pasted_command_line_is_refused_at_every_key_prompt` |
| 10 | `anthropic` or `openai` without its prefix | a warning; stored only after `yes` | `an_unknown_prefix_is_stored_only_after_yes` |
| 11 | trailing newline; `openai-compatible` | trimmed; no prefix warning | `a_trailing_newline_is_trimmed_and_a_compatible_key_has_no_prefix_check` |
| 12 | a control character typed at the real terminal | reaches the check and is refused, not dropped | `accounts_tty.rs` |
| 13 | the Account moves while the prompt waits | refused under the lock | `a_move_while_new_key_waits_refuses_it` |
| 14 | Undo of the replacement's History entry | refused, naming `change` | `undo_of_a_key_replacement_is_refused` |
| 15 | leak scan after a rotation, old and new needle | nothing found | `rule_12_leak_scan.rs` |
| 16 | a project names the Account and its destination is recorded | not held | `widening_accounts_change_move.rs` |
| 17 | the store port | delete then set holds the new value, on the fake and the macOS Keychain (test entry) | `rule_12_secret_store.rs` |

</intent-contract>

## Code Map

- `crates/am-app/src/accounts/change.rs` -- `change()`: the checks, sentence, lock re-reads and three steps; `--new-key` is one more path through it.
- `crates/am-app/src/accounts.rs` -- `parse`, `USAGE`, `add`'s key prompt, `refused_words`, `list` (uses `change_command`).
- `crates/am-app/src/key_use.rs` -- `pending_change`, `change_command` and `once` know only `provider_change`.
- `crates/am-app/src/terminal.rs` -- `hidden_line` silently drops control characters, so the shape check would never see one.
- `crates/am-config/src/writer.rs` -- `undo_with`: an entry that changed no byte.
- `crates/am-store` -- unchanged; `record_config_notes` already takes both kinds, and settling an intent commits its notes.

## Tasks & Acceptance

- [x] Tests of the matrix, failing first.
- [x] `accounts/change.rs` `read_new_key` -- the one hidden prompt with the shape check; `add` and `change` use it.
- [x] `key_use.rs` -- one reading of an unfinished replacement, both reasons.
- [x] `accounts.rs`, `change.rs` -- the flag and its path.
- [x] `terminal.rs`, `writer.rs` -- rows 12 and 14.

## Implementation Notes

- The workflow's two implementing subagents were not used: here a subagent can only run detached, which the workflow forbids. The phases were kept in order in one session (tests, red run logged, then source).
- `tickets.py find` cannot resolve this epic ("both plans for ticket 18"), so the entry was read from `tickets.toml` directly.

### Red run

2026-12-22, before any file under a `src/` folder changed (base 9bb7bb3). Cut to the failing tests and the first lines of the distinct failures; the other 14 fail as the first one shown, on the unknown flag.

```
$ CARGO_TARGET_DIR=~/cargo-target/s448 cargo nextest run --no-fail-fast -p am-app -p am-e2e --test accounts_change --test accounts_tty --test rule_12_leak_scan --test rule_12_secret_store --test widening_accounts_change_move
        FAIL [   0.153s] ( 1/69) am-app::accounts_change a_crash_at_any_step_is_finished_by_the_same_command
        FAIL [   0.156s] ( 2/69) am-app::accounts_change a_move_while_new_key_waits_refuses_it
        FAIL [   0.153s] ( 3/69) am-app::accounts_change a_keychain_failure_names_new_key_as_the_way_to_finish
        FAIL [   0.154s] ( 4/69) am-app::accounts_change a_new_key_of_a_compatible_account_keeps_its_address
        FAIL [   0.229s] ( 5/69) am-app::accounts_change a_moved_destination_is_never_confirmed_by_new_key
        FAIL [   0.153s] (10/69) am-app::accounts_change a_refused_new_key_makes_no_keychain_call_and_writes_nothing
        FAIL [   0.393s] (17/69) am-app::accounts_change a_pasted_command_line_is_refused_at_every_key_prompt
        FAIL [   0.108s] (21/69) am-app::accounts_change an_interrupted_first_confirmation_names_new_key
        FAIL [   0.238s] (22/69) am-app::accounts_change a_trailing_newline_is_trimmed_and_a_compatible_key_has_no_prefix_check
        FAIL [   0.171s] (29/69) am-app::accounts_change an_unsettled_address_change_is_never_confirmed_by_new_key
        FAIL [   0.347s] (32/69) am-app::accounts_change an_unknown_prefix_is_stored_only_after_yes
        FAIL [   0.130s] (33/69) am-app::accounts_change new_key_completes_a_first_confirmation
        FAIL [   0.150s] (35/69) am-app::accounts_change new_key_never_finishes_a_provider_change
        FAIL [   0.198s] (36/69) am-app::accounts_change new_key_is_refused_where_there_is_no_key_to_replace
        FAIL [   0.085s] (38/69) am-app::accounts_change undo_of_a_key_replacement_is_refused
        FAIL [   1.688s] (46/69) am-app::accounts_change a_new_key_replaces_only_the_key
        FAIL [   0.689s] (53/69) am-e2e::rule_12_leak_scan a_replaced_key_and_its_replacement_are_nowhere_after_the_rotation
        FAIL [   0.606s] (59/69) am-e2e::widening_accounts_change_move replacing_a_key_holds_no_project
        FAIL [   2.746s] (69/69) am-app::accounts_tty pty::a_control_character_at_the_key_prompt_is_refused_and_stores_nothing
     Summary [   3.822s] 69 tests run: 50 passed, 19 failed, 0 skipped

    thread 'a_new_key_replaces_only_the_key' (14421566) panicked at crates/am-app/tests/accounts_change.rs:2334:5:
    assertion `left == right` failed: 
    usage: agentic accounts add <id> --provider anthropic|openai|openai-compatible|ollama [--base-url <url>] [--name <text>] [--no-key]
           agentic accounts change <id> [--provider anthropic|openai|openai-compatible] [--base-url <url>] [--no-key]
    thread 'a_pasted_command_line_is_refused_at_every_key_prompt' (14421606) panicked at crates/am-app/tests/accounts_change.rs:2946:13:
    assertion `left == right` failed: ["add", "fresh", "--provider", "anthropic"]: refused
      left: 0
     right: 1
    thread 'an_unknown_prefix_is_stored_only_after_yes' (14421671) panicked at crates/am-app/tests/accounts_change.rs:2999:13:
    assertion `left == right` failed: ["add", "fresh", "--provider", "anthropic"] "no": 
      left: 0
     right: 1
    thread 'a_replaced_key_and_its_replacement_are_nowhere_after_the_rotation' (14421920) panicked at crates/am-e2e/tests/trust/rule_12_leak_scan.rs:315:5:
    assertion `left == right` failed: refused for its shape
      left: 2
     right: 1
    thread 'pty::a_control_character_at_the_key_prompt_is_refused_and_stores_nothing' (14421739) panicked at crates/am-app/tests/accounts_tty.rs:459:13:
```

Passed before the source changed, so coverage and not a red test: the two `..._replaces_a_key_by_delete_then_set` contract tests (the port already behaves so) and `new_key_takes_no_other_flag` (an unknown flag is refused with the same exit code).

### Red run, review round 1

2026-12-22, on 734f41d plus the new tests only, before any further source change.

```
$ CARGO_TARGET_DIR=~/cargo-target/s448 cargo nextest run --no-fail-fast -p am-app --test accounts_change
        FAIL [   0.162s] ( 1/51) am-app::accounts_change a_key_typed_on_the_command_line_beside_new_key_is_never_repeated
        FAIL [   0.358s] (13/51) am-app::accounts_change a_pasted_command_line_is_refused_at_every_key_prompt
        FAIL [   0.317s] (29/51) am-app::accounts_change an_invisible_character_is_refused_at_every_key_prompt
        FAIL [   0.566s] (34/51) am-app::accounts_change an_unknown_prefix_is_stored_only_after_yes
     Summary [   3.650s] 51 tests run: 47 passed, 4 failed, 0 skipped

    thread 'a_key_typed_on_the_command_line_beside_new_key_is_never_repeated' (15006241) panicked at crates/am-app/tests/accounts_change.rs:2868:13:
    ["change", "--new-key", "c4p8zz-typed-by-mistake-w7q1xx"]: agentic: there is no Account 'c4p8zz-typed-by-mistake-w7q1xx' on this Mac (`agentic accounts list` shows the Accounts; add one with `agentic accounts add`). The Account was not changed and no key was read or stored
    thread 'a_pasted_command_line_is_refused_at_every_key_prompt' (15006277) panicked at crates/am-app/tests/accounts_change.rs:2882:5:
    redaction would hide an echo of "sk-ant-c4p8zz run \"w7q1xx\" now", so this test could not see one
    thread 'an_invisible_character_is_refused_at_every_key_prompt' (15006341) panicked at crates/am-app/tests/accounts_change.rs:3051:17:
    assertion `left == right` failed: ["add", "fresh", "--provider", "anthropic"] U+200B: refused
      left: 0
     right: 1
    thread 'an_unknown_prefix_is_stored_only_after_yes' (15006346) panicked at crates/am-app/tests/accounts_change.rs:2882:5:
    redaction would hide an echo of "c4p8zz-canary-no-prefix-w7q1xx", so this test could not see one
```

## Plan Change Log

- 2026-12-22, reopened for review round 1 (three lows): (1) beside `--new-key`, no message repeats a word of the command line except an existing Account's id; (2) the shape check also refuses invisible characters, by `am_domain::text::is_hidden`, whose set holds all of `user::shown`'s and more (the soft hyphen, the variation selectors, the tag block); (3) rows 9 and 10 type values that redaction would not hide, and prove it, so an echo fails them.

- 2026-12-22, reopened: the first commit's gate was red (4 `xtask` `check_deps` tests). The shared prompt sat in a new file, `accounts/key_prompt.rs`, and AD-17's guard lets shipped code open a `SecretString` only in listed files. The prompt moved into `accounts/change.rs`, which is on the list; the list is unchanged and the new file is gone.

## Review Triage Log

- Round 1 (coordinator, 2026-12-22, on 734f41d): no high or medium; three lows, all fixed as logged above. Tests: `a_key_typed_on_the_command_line_beside_new_key_is_never_repeated`, `an_invisible_character_is_refused_at_every_key_prompt`, and the guard `assert_redaction_hides_nothing_of` in rows 9 and 10.

## Design Notes

- **Flag combinations** are a usage error (exit 2) at parsing, before anything is read. `--new-key=<anything>` is refused without repeating it: the owner may have put the key there.
- **The base URL's path.** Where an unfinished provider change recorded the `base_url` its key was typed for, a differing path also counts as another destination (DR-312). Refusing is the safe side; its own flags still finish it.
- **A crash during the last write** leaves a pending intent on an unchanged file. The next Accounts lock commits it with its confirmation, as it does for every Account write; until then no key is used and the words name `--new-key`.
- **Existing tests** that typed an `anthropic` key without its prefix met the new warning in their setup (21 tests, four files edited). In `accounts_change.rs` they now type one with the prefix; elsewhere the canaries have no key shape, so that redaction cannot hide a leak, and are kept, with `yes` typed at the warning. No assertion changed, except that three in `accounts_change.rs` name the new canary.
- **An interrupted key replacement** has its own refusal (`Refused::KeyNotReplaced`), so no caller adds the words for a provider change (`--provider`) to it.
- **Undo** of any user-file entry that changed no byte is refused, so also of an Account confirmed again without an edit: such an undo would add an entry and change nothing.

## Verification

- `cargo nextest run -p am-app -p am-e2e -p am-config -p am-secrets` -- all pass
- `just check` -- in the commit gate

## Finishes

- finished 2026-12-22T06:35:58Z, source 6fe2b9d72f86
- finished 2026-12-22T06:44:30Z, source aaef4358865d
- finished 2026-12-22T07:06:24Z, source c54fc141b81d
