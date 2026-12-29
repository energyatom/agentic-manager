---
title: 'A user-added Ollama Account is a full Ollama Account'
type: feature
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
source_seal: 6113f2a3bebbff08f52618a50477de05f79ce7916db0fd3a499bae199355b19c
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

## Review round 1 (2026-12-21)

Reopened 2026-12-21 (status in-review) for the coordinator's read-only review of PR 236 at bfcf11e: no medium or higher findings, four lows. All four are fixed in one more gate commit.

- L1: the Accounts file loader checked an `ollama` `base_url` with the full compatible rule, so it accepted `https://<host>` and its fix text offered that form. `kinds.rs` now has `ollama_url`: only `http://127.0.0.1:<port>` passes, with no path and not 11434 or 1234. The error and the missing-`base_url` fix give that one form (`OLLAMA_FIX`) and never the https form. New test: `am-config/tests/user_accounts.rs::an_ollama_base_url_takes_only_a_port_on_this_mac_with_no_path`.
- L2: two new tests for a keyed Ollama Account (a hand-added `secret_ref`): `accounts_ollama::test_of_an_ollama_account_with_a_key_is_refused_before_any_read` and `run_ollama_account::a_keyed_ollama_account_is_refused_in_a_run_before_any_read`. Both check the outcome: refused, no Keychain read, nothing sent. The refusal comes first from AD-15's hand-edit confirmation check ("not confirmed" / "cannot be called"). The Ollama-specific "sends no credential" refusal in `accounts.rs` and `providers.rs` stands behind that check. No CLI path confirms a keyed Ollama Account (`add` is always keyless and `change` refuses `ollama`), so no end-to-end test reaches that refusal and its own mutation cannot bite here. It stays as defence in depth.
- L3: comments reworded in `providers.rs` and `ollama_native.rs`: the off-this-Mac report for a listed Account comes from run.rs's `Unchecked` wrapper, not the adapter. The `/api/show` (`ollama_place`) check is not wired for a listed Ollama Account. `Unchecked` already reports every model off this Mac, so the check would add a request and change nothing. It is question 8 in the PR.
- L4: Q5 in the PR body now says that declared `ollama` model windows are shared across every listed Ollama Account.

Red run (the three new tests, before the L1 code change):

```
FAIL am-config::user_accounts an_ollama_base_url_takes_only_a_port_on_this_mac_with_no_path
  no finding accounts.yaml:9: base_url ... (https://ollama.example accepted; the LAN entry's fix was
  "set `base_url:` to https://<host>[/path] (a DNS name, port 443), or http://127.0.0.1:<port>[/path] ...")
FAIL am-app::accounts_ollama test_of_an_ollama_account_with_a_key_is_refused_before_any_read
  (asserted the "sends no credential" words; AD-15 refused first: "the Account 'olla' is not called: it was
  not confirmed by `agentic accounts add` on this Mac, or accounts.yaml changed since ... No key was read or sent.")
FAIL am-app::run_ollama_account a_keyed_ollama_account_is_refused_in_a_run_before_any_read
  (same: "the seat `alpha` runs on the Account `olla`, which cannot be called: it is not confirmed on this Mac")
Summary 3 tests run: 0 passed, 3 failed
```

The two L2 tests were then changed to assert the refusal either way (words, no read, nothing sent), as described above.

Mutation checks (each fix broken on purpose with Edit, the tests run, then the fix restored with Edit; afterwards no mutation is left in `crates/`):

- num_ctx in `test`: sending the request without the checked window fails `test_of_..._calls_its_own_native_api_with_the_checked_window` ("... is not checked here, so nothing was sent", code 1).
- num_ctx in runs: turning off the listed branch of `LocalWindows::window` fails `a_recorded_ollama_account_is_called_natively_..._with_num_ctx` (the stream reported an error; the run failed).
- change out of `ollama`: turning off the refusal fails `change_into_or_out_of_ollama_is_refused` (the change went through).
- change into `ollama` (a separate round): turning off the refusal fails the same test at the no-prompt assertion.
- probe: turning off the refusal fails `probe_of_a_listed_ollama_account_is_refused`.
- window-less `test` (a separate round): going on with an unchecked request fails `test_of_an_ollama_account_sends_nothing_without_a_window` at the "was not sent" assertion. The adapter's own num_ctx guard still sent nothing, so that guard is a second layer.
- loader (L1): turning off `ollama_url` fails `an_ollama_base_url_takes_only_a_port_on_this_mac_with_no_path`.

Green run after the restores: `cargo nextest run -p am-config -p am-app -p am-providers`: 1669 run, 1669 passed. Workspace clippy with `-D warnings` and `cargo fmt --check` are both clean. `cargo fmt --all` reformatted the new code once.

## Verify round (2026-12-21)

Reopened on 2026-12-21 (status in-review) after the coordinator's verify-only check of c4a4f64, which found one low issue. `accounts add ... --base-url http://127.0.0.1:11501//` passed `endpoint_of`, because it trims every trailing `/`, but the loader refused it ("it has a path"). The fix uses one rule on both sides: nothing or a single `/` after the port is accepted, and `//` or `///` is refused. The rule is `am_config::ollama_base_url_is_root`, which `endpoint_of`'s ollama branch and `kinds.rs::ollama_url` both call.

Tests were written first. One new test, `accounts_ollama::add_and_the_loader_agree_on_trailing_slashes`, covers the empty, `/`, `//` and `///` cases on both sides. The loader test also gained the `//` and `///` cases.

Red run (before the code change):

```
FAIL am-app::accounts_ollama add_and_the_loader_agree_on_trailing_slashes
  http://127.0.0.1:11500//: no prompt:
  agentic: the Account 'olla' was not added: refused: the change would leave the project invalid:
  accounts.yaml:3: 'base_url' of an ollama account is not accepted: it has a path; Ollama's API is at the server's root
  ... To confirm, type the Account's id (olla) within 2 minutes:
Summary 2 tests run: 1 passed, 1 failed
```

Green run: `cargo nextest run -p am-config -p am-app -p am-providers` ran 1670 tests and all passed; clippy with `-D warnings` and fmt are clean. The first green attempt failed because of the new test itself: it wrote its loader-check file inside the home tree, which the test compares before and after. Moving that file to its own tempdir fixed it.

## Merge of origin/main (2026-12-21)

On 2026-12-21 the plan was reopened (status in-review) for one conflict-resolution commit: `git merge --no-commit origin/main` at 423c298, after PR 238 (story 4.45) merged. This commit changes no behaviour except what main brought.

- `tickets.toml`: the only conflict. I resolved it by hand to keep both entries, 43 and then 45, with no renumbering.
- `crates/am-app/src/accounts/change.rs`: git merged it cleanly. It keeps main's `use crate::user::shown;` (`Scan` is gone), main's removal of `before_story_18`, `Old::loopback` and the new wording. It also keeps this story's `CHANGE_PROVIDERS` and both ollama change refusals, which hold with the guard gone.
- `docs/deferred-register.md`: git merged it cleanly. DR-274 keeps this story's note; DR-312 and DR-396 stay closed by 4.45.

Checks: `cargo xtask register` passed (402 entries checked against 221 stories). clippy with `-D warnings` and `cargo fmt --check` are clean. `cargo nextest run -p am-app -p am-config` on accounts_ollama, run_ollama_account, user_accounts and every change test ran 134 tests and all passed, including `change_into_or_out_of_ollama_is_refused`.

## Finishes

Finished with `python3 -I .claude/hooks/plan_gate.py finish <plan>` once green.
- finished 2026-12-20T17:34:19Z, source 07b5cdd6387b
- finished 2026-12-20T18:35:19Z, source 4651b0d86635
- finished 2026-12-20T19:23:12Z, source 9518e90c35a9
- finished 2026-12-20T21:37:35Z, source 6113f2a3bebb
