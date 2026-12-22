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
source_seal: 2a06e757106e012dbdb007676edb15d3043b546a2fb9b050bcd8e8b5af73f722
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

## Plan Change Log

## Review Triage Log

## Design Notes

- **No credit, published pages read 2026-12-22.** Anthropic: HTTP 402 `billing_error`. OpenAI: 429 with `insufficient_quota`, and now also the code `credit_balance_exhausted`; a spend limit (`*_limit_exceeded`) may carry the same type and is not "no credit", so it prints its own message.
- **The registered half compares at most the first and last four characters.** Once they match, more characters give the same answer, so the layer cannot be asked for a key one character at a time.
- **A probe answered 401, 404 or no credit stores nothing.** Before, a 401 was stored as the model failing its chips, though it says nothing about the model.
- **A message is redacted a second time** once its JSON is read: `\u002a` for `*` would hide a fragment from the first pass.
- **`agentic serve`** ignores an unknown option and prints nothing of it; unchanged.
- **Left as they are:** refusals that name a positional id, workflow or path, and the pair given to `--as`. They are not options; an owner question in the PR.
- **Last four characters alone** (`****abcd`) are not a fragment by the ticket's rule, and AD-17 allows showing them.

## Auto Run Result

Built as planned; no review was run here (the coordinator runs the rounds). Residual risk: the three sentences rest on the providers' published pages, not on a live refusal; the owner's real-key checks after the merge cover that.

## Verification

- `cargo nextest run -p am-domain -p am-providers -p am-testkit -p am-engine -p am-app -p am-config -p am-e2e -p xtask` -- all pass
- `just check` -- in the commit gate

## Finishes

- finished 2026-12-22T09:25:53Z, source 2a06e757106e
