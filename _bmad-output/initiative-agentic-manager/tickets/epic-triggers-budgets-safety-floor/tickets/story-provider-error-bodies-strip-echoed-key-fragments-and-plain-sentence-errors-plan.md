---
title: 'Provider error bodies: strip echoed key fragments and plain-sentence errors'
type: feature
ticket: '49'
created: '2026-12-22'
status: built
baseline_revision: '1e9b788625b652fc24e78e630efc66a76461c6b5'
route: full
route_source: auto
risk: high
review: 'none'
review_source: 'pinned'
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: ['multiple-goals', 'oversized']
deferred: []
source_seal: 4d2ec89e4c25d37b040ada044c3cc927f051a1048ca08899a161f46adffac5d4
---

# Plan: story 4.49, provider error bodies

<intent-contract>

## Intent

**Problem:** a provider that refuses a key echoes its start and end with a mask between; the redaction layer and the leak scan both miss that fragment (DR-421), and errors are printed as raw JSON (DR-424). A mistyped option such as `--newkey=<key>` is repeated in the refusal (owner, 2026-12-22).

**Approach:** one masked-fragment rule in `am_domain::redaction`, used by `redact`, the config secret check and the leak scan; three plain sentences for `anthropic` and `openai`, and a readable message for every other error; no usage error repeats a word it does not know.

## Boundaries & Constraints

**Always:** AD-17; AD-25. Canary keys only. The rule tells nothing of a registered value beyond a match of its first and last characters. The config check stays shape-only (no piece oracle). Retry and fallback classes and the output-limit retry's read of a 400 are unchanged.

**Never:** a real key or provider call; a new dependency or crate; a change to the ticket or the architecture; the scan printing any text it found.

## I/O & Edge-Case Matrix

| # | Input / State | Expected | Test |
|---|---|---|---|
| 1 | a key-shaped start, a mask (`*`, `.`, `…`, `•`, `#`, JSON-escaped), an end | one marker | `rule_12_masked_fragments` |
| 2 | the same of a registered key with no known shape | one marker | same |
| 3 | a Markdown rule, an ellipsis, a bare prefix | unchanged | same |
| 4 | the same fragment streamed in pieces; in a config file | one marker; an error naming no value | same |
| 5 | 401, 400, 5xx and stream error, for each of the four adapters | the body kept holds no start and no end | `masked_key_errors` |
| 6 | 401, 404 `model_not_found`, no credit, for each provider, by `accounts test` | the exact sentence, no brace, no `\u{000A}` | `accounts_errors` |
| 7 | the same by `accounts probe` | the sentence, nothing stored | `probe_cloud` |
| 8 | an ordinary 429; a spend limit; an unmapped error; HTML; cut JSON | never "no credit"; status and a readable message | `accounts_errors` |
| 9 | a masked fragment reaching the older executor | stored redacted | am-engine `journal` |
| 10 | a planted fragment, `*` and `.`, over a chunk boundary, with a needle and by shape only | found by count and place, no text printed; a clean file passes | am-testkit `leak_scan` |
| 11 | an unknown option, `--known=value` or an unknown word, on every command | exit 2, the value never repeated | `usage_never_echoes` |
| 12 | the whole flow, the canary's start and end as separate needles | nothing in output or files | `rule_12_masked_fragments` |

</intent-contract>

## Code Map

- `crates/am-domain/src/redaction.rs` -- `shape_spans`, `registered_spans`, `secret_spans`, `holds_secret_whole`, `StreamRedactor::cap`.
- `crates/am-providers/src/common.rs` -- `send_cancellable` already redacts, so a rule in `redact` covers every adapter and stream error; the known and readable words go beside it.
- `crates/am-app/src/accounts.rs` (`test`, `test_local`, `parse`), `accounts/probe.rs` (`not_judged`, `Ledgered`), `accounts/migrate.rs`, `run.rs::parse`, `cli.rs`, `department.rs`, `open_cli.rs` -- what is printed.
- `crates/am-engine/src/journal.rs` -- `drive_run`'s failed step.
- `crates/am-testkit/src/leak_scan.rs`, `src/bin/leak_scan.rs` -- the scan. It reads bytes outside ASCII as spaces, so `…` needs care.
- `xtask/src/deps.rs` -- the guard on the redaction helpers' names.

## Tasks & Acceptance

- [x] Tests of the matrix, failing first.
- [x] `redaction/masked.rs` -- `masked_spans`, shared.
- [x] `leak_scan.rs`, its command and the guard.
- [x] am-providers known and readable errors (`error_words.rs`); `accounts test` and `probe`; `journal.rs`.
- [x] The usage errors (`run.rs::unknown_option`).

## Implementation Notes

- Done in one session, tests before source: here a subagent can only run detached, which the workflow forbids. `tickets.py find` has no active initiative in a worktree, so the entry was read from `tickets.toml`. Reviews are run by the coordinator.

### Red run

2026-12-22, on 1e9b788 plus the new tests only, before any source change. Canary fragments, no real key.

```
$ CARGO_TARGET_DIR=~/cargo-target/s449 cargo nextest run --no-fail-fast -p am-e2e -p am-providers -p am-app -p am-engine -p am-testkit -p xtask -E '<the new and changed test binaries>'
        FAIL [   0.418s] ( 1/43) am-app::accounts_errors any_other_error_is_its_status_and_a_readable_message
        FAIL [   0.418s] ( 2/43) am-app::accounts_errors an_ordinary_429_does_not_say_no_credit
        FAIL [   0.435s] ( 3/43) am-app::accounts_errors a_body_cut_inside_its_json_still_gives_a_message
        FAIL [   0.435s] ( 4/43) am-app::accounts_errors a_model_that_does_not_exist_has_one_plain_sentence
        FAIL [   0.439s] ( 5/43) am-app::accounts_errors a_wrong_key_has_one_plain_sentence
        FAIL [   0.440s] ( 6/43) am-app::accounts_errors an_account_with_no_credit_has_one_plain_sentence
        FAIL [   0.011s] ( 9/43) am-e2e::rule_12_masked_fragments a_masked_fragment_is_redacted_when_streamed
        FAIL [   0.009s] (10/43) am-e2e::rule_12_masked_fragments a_masked_fragment_of_a_registered_key_becomes_one_marker
        FAIL [   0.008s] (11/43) am-e2e::rule_12_masked_fragments a_masked_key_fragment_becomes_one_marker
        FAIL [   0.010s] (12/43) am-e2e::rule_12_masked_fragments longer_guesses_learn_nothing_about_a_registered_key
        FAIL [   0.011s] (14/43) am-e2e::rule_12_masked_fragments the_config_check_finds_the_shape_and_is_no_oracle
        FAIL [   1.125s] (15/43) am-app::accounts_cli add_refuses_a_provider_that_is_not_a_model_provider
        FAIL [   1.277s] (16/43) am-app::probe_cloud a_refused_cloud_probe_says_why_in_one_sentence_and_stores_nothing
        FAIL [   0.681s] (18/43) am-engine::journal a_provider_error_is_journaled_redacted
        FAIL [   0.013s] (21/43) am-providers::masked_key_errors a_400_or_a_5xx_echoing_a_masked_key_holds_neither
        FAIL [   0.013s] (26/43) am-providers::masked_key_errors a_401_echoing_a_masked_key_holds_neither_its_start_nor_its_end
        FAIL [   0.017s] (27/43) am-providers::masked_key_errors a_stream_error_echoing_a_masked_key_holds_neither
        FAIL [   0.328s] (29/43) am-testkit::leak_scan an_unknown_option_is_never_repeated
        FAIL [   0.343s] (31/43) am-testkit::leak_scan a_masked_key_fragment_is_found_and_never_printed
        FAIL [   1.362s] (38/43) am-app::usage_never_echoes a_known_option_written_with_an_equals_sign_is_named_without_its_value
        FAIL [   1.352s] (39/43) am-app::usage_never_echoes an_unknown_option_is_never_repeated_by_any_command
        FAIL [   1.356s] (40/43) am-app::usage_never_echoes an_unknown_subcommand_or_a_stray_word_is_never_repeated
        FAIL [   1.334s] (41/43) am-e2e::rule_12_masked_fragments a_flow_with_echoed_fragments_leaves_neither_start_nor_end
        FAIL [   0.679s] (42/43) am-testkit::leak_scan a_masked_fragment_across_a_chunk_boundary_is_found_once
        FAIL [   0.366s] (43/43) xtask::check_deps the_redaction_helpers_are_named_only_in_am_domain
     Summary [   2.077s] 43 tests run: 18 passed, 25 failed, 3139 skipped

    thread 'a_401_echoing_a_masked_key_holds_neither_its_start_nor_its_end' (15475889) panicked at crates/am-providers/tests/masked_key_errors.rs:82:9:
    anthropic 401 *****************: the start: the provider answered HTTP 401: {"type":"error","error":{"type":"authentication_error","message":"Incorrect API key provided: sk-ant-Q7z*****************w9Kx."}}
    thread 'a_refused_cloud_probe_says_why_in_one_sentence_and_stores_nothing' (15475774) panicked at crates/am-app/tests/probe_cloud.rs:579:9:
    401: Tool call failed: the server refused the tool call (HTTP 401).
    thread 'a_provider_error_is_journaled_redacted' (15475827) panicked at crates/am-engine/tests/journal.rs:107:9:
    model call failed: the provider answered HTTP 401: Incorrect API key provided: sk-proj-Q7z****w9Kx
    thread 'a_masked_fragment_across_a_chunk_boundary_is_found_once' (15475903) panicked at crates/am-testkit/tests/leak_scan.rs:481:13:
    assertion `left == right` failed
      left: []
     right: [(8388596, "masked fragment")]
    thread 'the_redaction_helpers_are_named_only_in_am_domain' (15475929) panicked at xtask/tests/check_deps.rs:3493:9:
    masked_spans in the engine: must fail:
```

Of the new tests, `ordinary_text_with_a_run_of_asterisks_or_dots_stays` passed before the source changed: it is coverage that the rule does not go too far. The other 17 that passed are existing tests.

Not seen red: the Ollama arm of `masked_key_errors`. Each of its tests stopped at its first adapter in the red run, and the Ollama request lacked the checked window its adapter requires; the test was corrected after the source changed. Ollama's errors go through the same `redact`.

### After the change

The full suite, `cargo nextest run --workspace --exclude am-desktop`, ran once: 4675 of 4679 passed. The four that failed were tests and are corrected: the three of `masked_key_errors` (above), and `rule_12_cli a_forced_error_from_accounts_test_shows_no_key`, which expected `[redacted]` in a 401's words; a 401 is now a sentence with nothing of the body, so it asserts that, and the `[redacted]` markers on a 400. `accounts_cli add_refuses_a_provider_that_is_not_a_model_provider` changed in the red run: the value given is no longer repeated.

### Red run, review round 1

2026-12-22, on 10b42ab plus the round's new and changed tests, before any source change.

```
$ CARGO_TARGET_DIR=~/cargo-target/s449 cargo nextest run --no-fail-fast -p am-e2e -p am-providers -p am-app -p am-testkit -E '<the new and changed tests>'
     Summary [   4.466s] 30 tests run: 15 passed, 15 failed, 52 skipped
        FAIL [   0.016s] ( 1/30) am-e2e::rule_12_masked_fragments a_key_after_an_escape_that_ends_in_a_letter_is_found
        FAIL [   0.015s] ( 2/30) am-e2e::rule_12_masked_fragments a_masked_fragment_is_redacted_when_streamed
        FAIL [   0.015s] ( 3/30) am-e2e::rule_12_masked_fragments a_fragment_masked_with_a_key_character_becomes_one_marker
        FAIL [   0.011s] ( 5/30) am-e2e::rule_12_masked_fragments a_registered_key_masked_with_a_key_character_becomes_one_marker
        FAIL [   0.011s] ( 7/30) am-e2e::rule_12_masked_fragments longer_guesses_learn_nothing_about_a_registered_key
        FAIL [   0.012s] (10/30) am-providers::masked_key_errors a_401_echoing_a_masked_key_holds_neither_its_start_nor_its_end
        FAIL [   0.012s] (11/30) am-providers::masked_key_errors a_stream_error_echoing_a_masked_key_holds_neither
        FAIL [   0.012s] (12/30) am-providers::masked_key_errors a_400_or_a_5xx_echoing_a_masked_key_holds_neither
        FAIL [   0.190s] (13/30) am-app::accounts_errors a_key_in_the_place_of_an_id_a_model_or_a_url_is_never_repeated
        FAIL [   0.240s] (14/30) am-app::accounts_errors any_other_error_is_its_status_and_a_readable_message
        FAIL [   0.240s] (15/30) am-app::accounts_errors a_model_that_does_not_exist_has_one_plain_sentence
        FAIL [   0.376s] (17/30) am-testkit::leak_scan a_folder_that_does_not_exist_is_never_repeated
        FAIL [   0.376s] (19/30) am-testkit::leak_scan a_fragment_masked_with_a_key_character_or_after_an_escape_is_found
        FAIL [   1.879s] (27/30) am-app::accounts_migrate as_is_refused_outside_its_rule
        FAIL [   1.922s] (28/30) am-app::probe_cloud a_refused_cloud_probe_says_why_in_one_sentence_and_stores_nothing

    thread 'a_registered_key_masked_with_a_key_character_becomes_one_marker' (15917012) panicked at crates/am-e2e/tests/trust/rule_12_masked_fragments.rs:157:13:
    assertion `left == right` failed: key=c25pxxxxxxxxd6e7 refused
      left: "key=c25pxxxxxxxxd6e7 refused"
     right: "key=[redacted] refused"
    thread 'a_401_echoing_a_masked_key_holds_neither_its_start_nor_its_end' (15917022) panicked at crates/am-providers/tests/masked_key_errors.rs:94:9:
    openai-compatible 401 xxxxxxxx: the start: the provider answered HTTP 401: {"error":{"message":"Incorrect API key provided: sk-Q7zxxxxxxxxw9Kx.","type":"invalid_request_error","param":null,"code":"invalid_api_key"}}
    thread 'a_key_in_the_place_of_an_id_a_model_or_a_url_is_never_repeated' (15916994) panicked at crates/am-app/tests/accounts_errors.rs:419:13:
    ["add", "Q7zplain_Canary_w9Kx", "--provider", "openai"]: agentic: 'Q7zplain_Canary_w9Kx' is not an Account id: use lowercase letters, digits and single hyphens (kebab-case), for example `cloud-main`. No Account was added and no key was read or stored
    thread 'as_is_refused_outside_its_rule' (15916995) panicked at crates/am-app/tests/accounts_migrate.rs:1464:9:
    agentic: `--as q7zplain-canary=fresh-id` is refused: 'q7zplain-canary' is not an entry of this project's models/accounts.yaml; --as renames only an entry that clashes with this Mac's Accounts. No Account was moved and nothing was written
```

Each test stops at its first failing row, so later rows (for example the no-shape compatible key in `masked_key_errors`) were not seen red one by one. One planted line of the new leak-scan test (`hf_Q7z____w9Kx`) was already long enough to be a key shape; it became `sk-Q7z____w9Kx` before the source changed.

### After the change, review round 1

The full suite ran once: 4676 of 4685 passed. The nine that failed asserted the words this round removes (an unknown id or a typed model repeated; `[redacted]` in `add`'s refusal of a pasted key): three in `accounts_cli`, two each in `accounts_local` and `accounts_probe`, one each in `user_accounts` and `rule_12_cli`. They now assert the new words, and the affected suites pass (1154 tests).

### Red run, the typed model

2026-12-22, on 72262e3 plus the changed tests, before any source change.

```
$ CARGO_TARGET_DIR=~/cargo-target/s449 cargo nextest run --no-fail-fast -p am-app -E '<the changed tests>'
        FAIL [   0.022s] ( 1/11) am-app::accounts_local test_cut_while_thinking_says_so
        FAIL [   0.022s] ( 2/11) am-app::accounts_local test_of_a_think_tag_with_nothing_after_it_fails_in_words
        FAIL [   0.136s] ( 3/11) am-app::accounts_errors any_other_error_is_its_status_and_a_readable_message
        FAIL [   0.136s] ( 4/11) am-app::accounts_errors a_typed_model_is_shown_unless_it_is_shaped_as_a_key
        FAIL [   0.136s] ( 6/11) am-app::accounts_errors a_model_that_does_not_exist_has_one_plain_sentence
        FAIL [   0.976s] (11/11) am-app::probe_cloud a_refused_cloud_probe_says_why_in_one_sentence_and_stores_nothing
     Summary [   0.977s] 11 tests run: 5 passed, 6 failed, 39 skipped

    thread 'a_typed_model_is_shown_unless_it_is_shaped_as_a_key' (16346525) panicked at crates/am-app/tests/accounts_errors.rs:481:13:
    gpt-6-luna: agentic: the test call of the Account 'co' (model <model>) failed: the provider answered HTTP 404: no such model: <model>, sorry
```

The key-shaped rows of the new test were hidden before this change too (by length), so they are coverage, not seen red.

## Plan Change Log

- 2026-12-22: reopened for the owner's change before the merge: a typed model is shown in a refusal unless it is shaped as a key.

- 2026-12-22: reopened for review round 1 of PR 255: masks of a repeated `x`, `X`, `-` or `_`; a key after an escape; leak-scan's missing folder; ids, `--as`, `--model` and `--base-url` in `accounts`.

## Review Triage Log

Round 1 (coordinator, Opus, on 10b42ab): no high, 2 medium, 5 low.

- medium 1, masks of repeated `x`/`X`/`-`/`_` missed: fixed in `masked.rs`.
- medium 2, `leak-scan` repeats a folder that does not exist: fixed, a fixed sentence.
- low 3, a fragment glued to an escape: fixed for `\n`, `\r`, `\t`, `\uXXXX`, `\xXX` and `%XX`, for whole key shapes too.
- low 4, 5, 6: notes in the PR body.
- owner question 1 (the coordinator's answer; the owner may overrule): `accounts` repeats an id only when it is an existing Account's; `--as` is not repeated. The owner accepted this on 2026-12-22, with one change: a typed model is shown unless it is shaped as a key.
- owner question 2: `****abcd` stays (AD-17).

## Design Notes

- **No credit, published pages read 2026-12-22.** Anthropic: HTTP 402 `billing_error`. OpenAI: 429 with `insufficient_quota`, and now also the code `credit_balance_exhausted`; a spend limit (`*_limit_exceeded`) may carry the same type and is not "no credit", so it prints its own message.
- **The registered half compares at most the first and last four characters.** Once they match, more characters give the same answer, so the layer cannot be asked for a key one character at a time.
- **A probe answered 401, 404 or no credit stores nothing.** Before, a 401 was stored as the model failing its chips, though it says nothing about the model.
- **A message is redacted a second time** once its JSON is read: `\u002a` for `*` would hide a fragment from the first pass.
- **`agentic serve`** ignores an unknown option and prints nothing of it; unchanged.
- **Positionals in `accounts`** (review round 1): an id is repeated only when it is an existing Account's (or a reserved one, or an entry of the project's file). A typed model is shown in a refusal of `test` and `probe`, the provider's own words included (owner, 2026-12-22), unless `redaction::key_shaped_name` says it is shaped as a key; then it is `<model>`. That is the redaction layer's own rules: a known prefix, a key shape whole or masked, or its run of 16 or more base64 characters, looked at in each part between `/` so that `mistralai/Mistral-7B` is shown. A key with no known prefix that is broken up by `-`, `_` or `.` into shorter runs is shown. A `--base-url` that is no URL is not repeated. `add` still shows a well-formed new id in the sentence the person confirms by typing it (AD-15). A workflow or path elsewhere is still named.
- **What "masked fragments: 0 findings" does not cover.** The rule needs a start, a mask and an end. Not found, and not redacted: the last four characters alone (`****abcd`, which AD-17 allows showing), a mask of two characters, a mask with spaces or brackets in it, and a fragment glued to an escape other than `\n`, `\r`, `\t`, `\uXXXX`, `\xXX` and `%XX`. The owner packet says so.
- **A run of three or more of one `x`, `X`, `-` or `_`** is a mask only between a known prefix, or a registered value's first characters, and an end. A placeholder such as `sk-xxxx-xxxx` is therefore redacted, and refused by the config check, as `sk-***REDACTED***` is.

## Auto Run Result

Built as planned; review round 1 (run by the coordinator) is fixed. Residual risk: the three sentences rest on the providers' published pages, not on a live refusal; the owner's real-key checks after the merge cover that.

## Verification

- `cargo nextest run -p am-domain -p am-providers -p am-testkit -p am-engine -p am-app -p am-config -p am-e2e -p xtask` -- all pass
- `just check` -- in the commit gate

## Finishes

- finished 2026-12-22T09:25:53Z, source 2a06e757106e
- finished 2026-12-22T09:59:01Z, source 62e6994e784d
- finished 2026-12-22T11:20:55Z, source 4d2ec89e4c25
