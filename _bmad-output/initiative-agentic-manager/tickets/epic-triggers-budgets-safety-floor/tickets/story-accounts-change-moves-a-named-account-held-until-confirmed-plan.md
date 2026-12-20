---
title: '`accounts change` moves an Account a project names, held until a person confirms it there'
type: feature
ticket: '45'
created: '2026-12-21'
status: built
baseline_revision: 'b595659'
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
  - '{project-root}/docs/validate-pass-2026-12-20.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/tickets/story-outside-edits-and-startup-that-widen-wait-for-the-two-step-confirmation-part-b-plan.md'
warnings: []
deferred: []
source_seal: 8bc80eae0ab7cb598a4a37b54c98048a8063dad247473c43d8d020a010f7a0b2
---

# Plan: story 4.45, the DR-396 lift behind 4.18b's hold (entry 45)

Owner, 2026-12-20 overnight order: "DR-396 lift with the 4.18b-hold test". Register DR-396 (architect Validate pass V3) and DR-312. One crate's source (am-app `accounts/change.rs`), a new trust test in am-e2e, two am-app tests that pinned the interim refusal. No migration, no config field (AD-15's classifier untouched), no new crate, no API change, no AD change.

Entry id: 45. Entries 43 and 44 are on the open branches `story/4-43` and `story/4-44`, not on main (b595659); this entry takes 45 (the branch's number) so the ids never collide, and sits after entry 12 (the last built) so its hunk is clear of theirs.

## Intent

`before_story_18` (change.rs, at 743-770 on main) refuses `accounts change` from moving an Account a reachable project names from a loopback to a remote endpoint, or to another host. It waited for "the record of each project's Account destinations", which 4.18b built. Lift it only if the hold protects the move.

## Does the hold protect the move? (checked before any change)

- **Classified.** `am_config::accounts_widening` (am-config `widening.rs`) gives `AccountMoved` for any change of `provider` or `base_url` (the path included). `change` writes through `apply_with_audit_confirmed` with `WideningConsent::typed_account_ids([id])`, after the typed id and `yes`.
- **Every start held.** `grant_hold::check_destinations` (reached by `check_all` from `run.rs` (manual, scheduled, catch-up, queued, triggered starts), `drop_watch.rs`, `accounts/probe.rs`, and `serving.rs` at startup) holds while a used Account's recorded destination differs from this Mac's Accounts file now. The destination is provider, scheme, host, port and path, read from the file, so it does not matter which path wrote the file.
- **No key read.** `PinnedAccounts::keyed` and `providers::callable` (run.rs, providers.rs) let a run read a key only for an Account whose recorded destination is its destination now (4.18b's `run_destinations` tests).
- **Unrecorded.** An Account the record does not hold is not a start hold but a run refuses to call it (`NotCallable::Unrecorded`); a version with no record at all holds every start while the project uses a keyed or remote Account (`destination_hold`, `Ok(None)`).
- **Keyless loopback.** The one Account a run calls with no record; `change` still refuses to make a confirmed keyless Account remote (change.rs, kept), so the lift cannot send one off this Mac.
- **Other paths.** This Mac's Accounts file is written only by the `accounts` commands and by hand; Proposal, import, the UI and the API write project config only. The hand edit holds the same way (4.18b's `widening_reload_destinations`, and this story's third test with a keyed Account moved to a remote host).

So the hold covers the move on every path a project runs from: lift.

## Design

- Remove `before_story_18` and its call; the module doc says what replaced it. Nothing else in `change` moves (the keyless-stays-local rule, `--no-key`, the owner-child refusal, the lock's re-checks, the sentence naming every project the move reaches).
- DR-312: `same_endpoint` also needs the file's `base_url` (what the app last wrote; `stand` refuses an outside change before this) to equal the new written one, so a path-only move reads "new endpoint". The key-state repairs (no flags) still read "same endpoint".
- Kept clear of story 4.43's hunks (its two Ollama refusals near the top of `change`).

## Tests first

`crates/am-e2e/tests/trust/widening_accounts_change_move.rs` (new, registered in am-e2e's Cargo.toml), on the `scheduled` fixture with its seat on a keyed loopback `llama` recorded at `http 127.0.0.1:8080/v1`:

- `accounts_change_moves_a_named_account_to_a_remote_host_and_the_project_holds`: `change llama --base-url https://llm.example.net/v1` goes through naming the project, reads "new endpoint"; the user file's History entry is `AccountMoved`; the hold names `llama`, both destinations and Reload; a manual start (API) and a schedule's fire are refused, zero runs; Reload lists the moved destination and, confirmed, records `https llm.example.net:443/v1`; then nothing is held.
- `a_path_only_move_is_a_new_endpoint_and_the_project_holds`: `/v1` to `/v2`, never "same endpoint"; held and released the same way.
- `the_same_move_by_hand_holds_the_project_the_same_way`: coverage (passes before the lift).

`crates/am-app/tests/accounts_change.rs`: `loopback_to_remote_is_refused_while_a_reachable_project_names_it` and `another_host_is_refused_while_named_but_another_path_is_not` pinned the interim refusal; they become `loopback_to_remote_goes_through_naming_the_reachable_project` and `another_host_or_another_path_goes_through_naming_the_project` (code 0, the sentence names the project).

## Red run

```
$ CARGO_TARGET_DIR=~/cargo-target/s445 cargo nextest run -p am-e2e --test widening_accounts_change_move
    Starting 3 tests across 1 binary
        FAIL [   0.541s] (1/3) am-e2e::widening_accounts_change_move accounts_change_moves_a_named_account_to_a_remote_host_and_the_project_holds
  stderr ───
    thread 'accounts_change_moves_a_named_account_to_a_remote_host_and_the_project_holds' (4649085) panicked at crates/am-e2e/tests/trust/widening_accounts_change_move.rs:230:5:
    assertion `left == right` failed: the move goes through: agentic: the Account 'llama' is named by seats/alpha.md (a seat's model) in /private/var/folders/.../projects/scheduled, so it cannot move from provider openai-compatible at http://127.0.0.1:8080 to provider openai-compatible at https://llm.example.net:443 (https://llm.example.net/v1) yet: a move from this Mac to a remote endpoint, or to another host, waits for the record of each project's Account destinations that a later version adds. The Account was not changed and no key was read or stored; point those projects at another Account first, or keep the host
      left: 1
     right: 0

        FAIL [   0.559s] (2/3) am-e2e::widening_accounts_change_move a_path_only_move_is_a_new_endpoint_and_the_project_holds
  stderr ───
    thread 'a_path_only_move_is_a_new_endpoint_and_the_project_holds' (4649083) panicked at crates/am-e2e/tests/trust/widening_accounts_change_move.rs:261:5:
    a path-only move is not the same endpoint (DR-312): Changing the Account 'llama' on this Mac, for every project.
      from: provider openai-compatible at http://127.0.0.1:8080 (confirmed now)
      to:   provider openai-compatible at http://127.0.0.1:8080 (http://127.0.0.1:8080/v2)
    The provider stays openai-compatible: the key stored under 'llama' in this Mac's Keychain will now be sent to the same endpoint, http://127.0.0.1:8080/v2. ...

        PASS [   0.682s] (3/3) am-e2e::widening_accounts_change_move the_same_move_by_hand_holds_the_project_the_same_way
     Summary [   0.682s] 3 tests run: 1 passed, 2 failed, 0 skipped
error: test run failed
```

(The third test is coverage of 4.18b's hold on the hand-edit path and passes before the lift, as planned.)

## Verification

The new trust test, `accounts_change`, `accounts_keyless` (its "same endpoint" repairs), `widening_reload_destinations`, `run_destinations`, then `just check` in git's pre-commit.

Green run after the lift (2026-12-21): `cargo nextest run -p am-e2e -p am-app -E 'binary(widening_accounts_change_move) | binary(accounts_change) | binary(accounts_keyless) | binary(widening_reload_destinations) | binary(run_destinations) | binary(accounts_cli)'`: 145 tests run, 145 passed; `cargo nextest run -p am-app`: 887 passed, 1 skipped.

`tickets.py find` errors on this tree for an unrelated reason (two plans for ticket 18), so this plan is named by hand to `finish`.

## Finishes

Finished with `python3 -I .claude/hooks/plan_gate.py finish <plan>` once green.
- finished 2026-12-20T19:59:07Z, source 59bd5a5810b5
- reopened 2026-12-21 (status in-review) for review round 1 of PR 238 (three lows), below.

## Review round 1 (PR 238, 2026-12-21; three lows)

1. The sentence names the projects the move reaches but not that each is held: it now adds "Each is held until a person confirms the new destination there (Reload)." when a project names the Account. Pinned in `widening_accounts_change_move` (both `change` tests).
2. `same_endpoint` compared raw `base_url` strings, so a trailing `/` or a host-case change read "new endpoint" while the destination (and so the hold) was equal. It now compares the new endpoint's `path()` with the path of the file's endpoint (`endpoint_of`, the same normalisation `providers::destination_of` uses: lowercased host, default port, trailing `/` trimmed). Test `accounts_change::a_slash_or_case_only_change_is_the_same_endpoint_but_a_path_change_is_not`.
3. "No Keychain `get` after the move and during the refused starts" cannot be asserted with the fake as it is: `FakeSecretStore` records no calls, and the served rig's run driver uses `am_app::cli::fixed(answering())` providers, which never read a keychain, so the assertion would pass whatever the code did. The start refusal (zero runs) is what this test pins; that a run reads no key for a moved Account is pinned by am-app's `run_destinations` (4.18b), and that `change`'s address path makes no Keychain call by `accounts_change` (`kit.calls()` is empty).

### Red run (round 1)

```
$ CARGO_TARGET_DIR=~/cargo-target/s445 cargo nextest run --no-fail-fast -p am-e2e -p am-app -E 'test(/slash_or_case_only|accounts_change_moves_a_named|path_only_move/)'
        FAIL [   0.163s] (1/3) am-app::accounts_change a_slash_or_case_only_change_is_the_same_endpoint_but_a_path_change_is_not
    thread 'a_slash_or_case_only_change_is_the_same_endpoint_but_a_path_change_is_not' (4943302) panicked at crates/am-app/tests/accounts_change.rs:1348:5:
    The provider stays openai-compatible: the key stored under 'router' in this Mac's Keychain will now be sent to the new endpoint, https://OpenRouter.example/api/v1/. ...
        FAIL [   0.519s] (2/3) am-e2e::widening_accounts_change_move accounts_change_moves_a_named_account_to_a_remote_host_and_the_project_holds
    thread '...' panicked at crates/am-e2e/tests/trust/widening_accounts_change_move.rs:241:5:
    ... Named by, and moved by this change: seats/alpha.md (a seat's model) in /private/var/folders/.../projects/scheduled.
        FAIL [   0.521s] (3/3) am-e2e::widening_accounts_change_move a_path_only_move_is_a_new_endpoint_and_the_project_holds
    thread '...' panicked at crates/am-e2e/tests/trust/widening_accounts_change_move.rs:271:5:
    ... Named by, and moved by this change: seats/alpha.md (a seat's model) in /private/var/folders/.../projects/scheduled.
     Summary [   0.522s] 3 tests run: 0 passed, 3 failed, 2324 skipped
error: test run failed
```

Green after the fixes (2026-12-21): the binaries above plus `accounts_local` and `accounts_tty`: 184 tests run, 184 passed.
- finished 2026-12-20T20:16:34Z, source 4daa0417a15b
- reopened 2026-12-21 (status in-review) for the verify-only low on ab26357, below.

## Verify-only low (PR 238, ab26357, 2026-12-21)

The held clause printed whenever a project names the Account, also on a "same endpoint" address change (trailing slash, host case, key-state repair), where the recorded destination is unchanged and nothing is held. It now prints only when `!same_endpoint || !address` (a moved endpoint, or a provider change or first confirmation, whose destination's provider moves). Test `widening_accounts_change_move::a_same_endpoint_change_naming_the_project_holds_nothing_and_says_so`: a trailing-slash change reads "same endpoint", has no held clause, and the project is not held.

### Red run (verify-only low)

```
$ CARGO_TARGET_DIR=~/cargo-target/s445 cargo nextest run --no-fail-fast -p am-e2e --test widening_accounts_change_move
        FAIL [   0.609s] (1/4) am-e2e::widening_accounts_change_move a_same_endpoint_change_naming_the_project_holds_nothing_and_says_so
    thread 'a_same_endpoint_change_naming_the_project_holds_nothing_and_says_so' (5360162) panicked at crates/am-e2e/tests/trust/widening_accounts_change_move.rs:308:5:
    nothing is held, so the sentence never says so: Changing the Account 'llama' on this Mac, for every project.
        PASS [   0.736s] (2/4) am-e2e::widening_accounts_change_move the_same_move_by_hand_holds_the_project_the_same_way
        PASS [   0.748s] (3/4) am-e2e::widening_accounts_change_move a_path_only_move_is_a_new_endpoint_and_the_project_holds
        PASS [   0.748s] (4/4) am-e2e::widening_accounts_change_move accounts_change_moves_a_named_account_to_a_remote_host_and_the_project_holds
     Summary [   0.748s] 4 tests run: 3 passed, 1 failed, 0 skipped
error: test run failed
```

Green after the fix (2026-12-21): the same eight binaries as round 1: 185 tests run, 185 passed.
- finished 2026-12-20T20:42:31Z, source 8bc80eae0ab7
