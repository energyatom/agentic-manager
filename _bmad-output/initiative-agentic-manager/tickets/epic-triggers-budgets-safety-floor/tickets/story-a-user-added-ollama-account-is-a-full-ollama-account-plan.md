---
title: 'A user-added Ollama Account is a full Ollama Account'
type: story
ticket: '43'
created: '2026-12-20'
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
  - '{project-root}/docs/register-assignments-2026-12-20.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/tickets/story-ollama-calls-send-num-ctx-through-its-native-api-plan.md'
warnings: []
deferred: []
source_seal: 07b5cdd6387b89a838fe78918a6b681e61d71eabf197adc491bb7332d82b0901
---

# Plan: story 4.43, a user-added Ollama Account (DR-274, entry 43)

Owner, 2026-12-04 (PR 94, plan Q4): "the register item for user-added Ollama Accounts is must-close before v0.1." Proposed as 4.43 in `docs/register-assignments-2026-12-20.md`; built overnight 2026-12-20 under the owner's run rules (questions never stop the run: build the conservative behaviour, put the question in the PR body, leave it unmerged).

## Intent

Today an Account with provider `ollama` cannot be made with `agentic accounts add`, and one written by hand is refused when a run plans it (`endpoint_of` knows no `ollama` provider), so only the reserved `local-ollama` gets the native API, `num_ctx` and the window check (4.20). After this story a user-added Ollama Account at `http://127.0.0.1:<port>` is added, tested and run as `local-ollama` is called, at its own pinned endpoint.

## Design (conservative; every open point is a PR question)

- **Add** (am-app `accounts.rs`): `ollama` joins the model providers `add` takes. `endpoint_of("ollama", base_url)` accepts only `http://127.0.0.1:<port>` (explicit port, an optional trailing `/`, no path, query or user info), read by the same rule as a compatible base URL and then held to loopback with no path; anything else is refused in words before any prompt. An Ollama Account is always keyless: no key prompt, no Keychain call of any kind, no `secret_ref` (as a `--no-key` add; `--no-key` is accepted and changes nothing). The typed-id confirmation, the `account_added` record (`key: none`) and the writer's typed consent are the ones every add uses (AD-15 *Record*; the writer's `accounts_widening` already classes an added Account as widening, so no classifier change). 2.10's port refusals (a reserved local port, the app's own ports) apply.
- **Calls** (am-providers `local.rs`, `ollama_native.rs`): the window read (`context_window_at`) and the load are generalised to an endpoint and a server kind (`context_window_on`), with the reserved Accounts unchanged; `OllamaNativeProvider::listed(egress, id, base)` is the native adapter at a listed Account's base URL. Every request is `Caller::Account { account: <id> }`, so am-net pins it to that Account's endpoint (AD-48).
- **Window** (am-app `providers.rs`): `LocalWindows` also reads the window of each listed Ollama Account of the Accounts file the run pinned, at its own endpoint, with the project's declared `ollama` windows; `local_windows` keeps its one `local-ollama` key (4.20, owner), so a listed Account uses the 32,768 default capped by the model's maximum.
- **Run** (`wired_step`): a listed `ollama` Account gets the native adapter at its endpoint (seat named), wrapped as every listed Account is (`Unchecked`: its models count as off this Mac, 4.17b's rule; drop-folder records never reach it). It keeps 4.18b's destination record: `callable` gives the keyless-loopback exemption to `openai-compatible` only, as before, so a run calls it only while the project's record holds its destination.
- **test**: `accounts test <id> --model <m>` reads the window first (as `test local-ollama` does) and sends nothing without one.
- **Refused in words this story** (each a PR question): a remote or LAN endpoint; `accounts change` into or out of `ollama`; `accounts migrate` of an `ollama` entry; `accounts probe` of a listed Ollama Account.
- **Call limit**: am-config's `local_entry` also takes a keyless `ollama` entry at `http://127.0.0.1:<port>`, so its `call_timeouts` line and the 600 s local call limit apply as they do to a keyless compatible server on this Mac.
- **DR-400** (`widening.rs:303`, the classifier counts a keyless loopback Account as off this Mac) is **not** folded in: narrowing what counts as widening is a permission change the register marks owner-level (recommend 5.5); this story's Accounts stay classed off this Mac (fail-safe).

No new config field, no migration, no new crate, no dependency, no key; nothing becomes required (RULE-20).

## Tests first

- `crates/am-app/tests/accounts_ollama.rs`: keyless add with only the id typed and no Keychain call, `account_added` `key: none`; refusals before any prompt (https, LAN IP, `localhost`, a path, 11434, 1234); `--no-key` changes nothing; `list` row; `test` calls only 127.0.0.1:11500's native `/api/chat` with `num_ctx` 32768 and no credential; no window, nothing sent; `change` into and out of `ollama` refused; `probe` refused.
- `crates/am-app/tests/run_ollama_account.rs`: a recorded Account is called natively at its own endpoint with `num_ctx`, no credential, no Keychain read; an unrecorded one is refused before any request naming Reload.

## Red run

Before any source change (2026-12-20), excerpt of what the run printed (each failure's first lines; every failure is the same refusal of the `ollama` provider):

```
$ CARGO_TARGET_DIR=~/cargo-target/s443 cargo nextest run -p am-app --test accounts_ollama --test run_ollama_account --no-fail-fast
    Starting 10 tests across 2 binaries
        FAIL [   0.018s] ( 1/10) am-app::accounts_ollama test_of_an_ollama_account_calls_its_own_native_api_with_the_checked_window
    thread 'test_of_an_ollama_account_calls_its_own_native_api_with_the_checked_window' (2302829) panicked at crates/am-app/tests/accounts_ollama.rs:221:5:
    assertion `left == right` failed: setup: 
    agentic: an Account can be added from the command line for a model provider only (`--provider anthropic`, `--provider openai` or `--provider openai-compatible`), not 'ollama'. No Account was added and no key was read or stored
        FAIL [   0.019s] ( 2/10) am-app::accounts_ollama list_shows_an_ollama_account_keyless_at_its_port
    thread 'list_shows_an_ollama_account_keyless_at_its_port' (2302824) panicked at crates/am-app/tests/accounts_ollama.rs:203:5:
        FAIL [   0.019s] ( 3/10) am-app::accounts_ollama test_of_an_ollama_account_sends_nothing_without_a_window
    thread 'test_of_an_ollama_account_sends_nothing_without_a_window' (2302825) panicked at crates/am-app/tests/accounts_ollama.rs:258:5:
        FAIL [   0.019s] ( 4/10) am-app::accounts_ollama an_ollama_account_elsewhere_than_a_port_on_this_mac_is_refused_before_any_prompt
    thread 'an_ollama_account_elsewhere_than_a_port_on_this_mac_is_refused_before_any_prompt' (2302827) panicked at crates/am-app/tests/accounts_ollama.rs:172:9:
    https://ollama.example: says on this Mac: 
    agentic: an Account can be added from the command line for a model provider only (`--provider anthropic`, `--provider openai` or `--provider openai-compatible`), not 'ollama'. No Account was added and no key was read or stored
        FAIL [   0.018s] ( 5/10) am-app::run_ollama_account a_recorded_ollama_account_is_called_natively_at_its_own_endpoint_with_num_ctx
    thread 'a_recorded_ollama_account_is_called_natively_at_its_own_endpoint_with_num_ctx' (2302833) panicked at crates/am-app/tests/run_ollama_account.rs:142:9:
    assertion `left == right` failed: setup: agentic: an Account can be added from the command line for a model provider only (`--provider anthropic`, `--provider openai` or `--provider openai-compatible`), not 'ollama'. No Account was added and no key was read or stored
        FAIL [   0.019s] ( 6/10) am-app::accounts_ollama probe_of_a_listed_ollama_account_is_refused
    thread 'probe_of_a_listed_ollama_account_is_refused' (2302832) panicked at crates/am-app/tests/accounts_ollama.rs:325:5:
        FAIL [   0.018s] ( 7/10) am-app::run_ollama_account an_unrecorded_ollama_account_is_refused_before_any_request
    thread 'an_unrecorded_ollama_account_is_refused_before_any_request' (2302830) panicked at crates/am-app/tests/run_ollama_account.rs:142:9:
        FAIL [   0.019s] ( 8/10) am-app::accounts_ollama an_ollama_account_is_added_keyless_on_this_mac_with_only_the_id_typed
    thread 'an_ollama_account_is_added_keyless_on_this_mac_with_only_the_id_typed' (2302831) panicked at crates/am-app/tests/accounts_ollama.rs:110:5:
        FAIL [   0.019s] ( 9/10) am-app::accounts_ollama no_key_is_accepted_and_changes_nothing_for_an_ollama_account
    thread 'no_key_is_accepted_and_changes_nothing_for_an_ollama_account' (2302826) panicked at crates/am-app/tests/accounts_ollama.rs:191:5:
        FAIL [   0.018s] (10/10) am-app::accounts_ollama change_into_or_out_of_ollama_is_refused
    thread 'change_into_or_out_of_ollama_is_refused' (2302828) panicked at crates/am-app/tests/accounts_ollama.rs:283:5:
     Summary [   0.022s] 10 tests run: 0 passed, 10 failed, 0 skipped
error: test run failed
```

## Verification

The two new test files, then `cargo nextest run -p am-app -p am-providers -p am-config`, the rule_09 and widening suites in am-e2e, then `just check` in git's pre-commit.

Green run (2026-12-20, `CARGO_TARGET_DIR=~/cargo-target/s443`):

- `cargo nextest run -p am-app --test accounts_ollama --test run_ollama_account`: 10 tests run, 10 passed.
- `cargo nextest run -p am-app -p am-providers -p am-config -p am-domain`: 1782 run, 1781 passed, 1 failed (`accounts_local list_shows_the_local_accounts_with_no_user_accounts_or_an_unreadable_file`: the empty-list hint had grown `ollama`); fixed by keeping that hint at its three providers (`FIRST_PROVIDERS`), the existing test unchanged; rerun of `accounts_local` with the two new files: 42 run, 42 passed.
- `cargo nextest run -p am-e2e -E 'binary(/^(rule_09|widening|capabilities)/)'`: 148 run, 148 passed.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean; `cargo fmt --all -- --check`: clean.

Build notes: `ollama` joined am-domain's provider table as a Model kind that needs a `base_url` (the Accounts file reader refused it as "not a valid provider" otherwise), and am-config's Accounts reader applies the compatible `base_url` rule to it.

## Finishes

Finished with `python3 -I .claude/hooks/plan_gate.py finish <plan>` once green.
- finished 2026-12-20T17:34:19Z, source 07b5cdd6387b
