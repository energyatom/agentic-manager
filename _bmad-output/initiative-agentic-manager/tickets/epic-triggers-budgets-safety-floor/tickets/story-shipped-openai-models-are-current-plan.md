---
title: 'Shipped OpenAI models are current'
type: bugfix
ticket: '50'
created: '2026-12-23'
status: built
baseline_revision: '812c55b9fc274305edd7bb10222107c9ce3d928b'
route: oneshot
route_source: auto
risk: medium
review: 'none'
review_source: 'pinned'
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: []
deferred: []
source_seal: e9fc8666b140a479b7cb2d8bb87d32a2a969addb090fde4ad0e7f3d76f7d6464
---

# Plan: story 4.50, shipped OpenAI models are current

<intent-contract>

## Intent

**Problem:** the shipped files name `gpt-5-mini` and `gpt-5-nano`, which OpenAI shut down on 11 December 2026 (DR-423), so a new project's OpenAI fallback calls a model that no longer exists.

**Approach:** data only. The capabilities file, the two price files, two seats' fallbacks, the golden snapshot and the owner packet name the owner's replacements, `gpt-6.1-terra` and `gpt-6-luna`; every price and fact is read from OpenAI's published pages, and what a page does not say is left out. The four other OpenAI models listed are checked and go if they are shut down.

</intent-contract>

## Implementation Notes

Oneshot: a data swap of under 100 lines in files that share one shape; no code changes.

### Sources (all read 2026-12-23, by web fetch, no key and no API call)

Base: `https://developers.openai.com/api/docs`.

| Fact | Value | Page |
|---|---|---|
| Shut down 2026-12-11 | `gpt-5-mini` (to `gpt-6.1-terra`), `gpt-5-nano` (to `gpt-6-luna`), `gpt-5` and `o3` (to `gpt-6.2-sol`) | `/deprecations` |
| Shut down 2026-10-23 | `o1` (to `gpt-5.6-sol`), `o4-mini` (to `gpt-5.6-terra`) | `/deprecations` |
| Price, `gpt-6.1-terra`, Standard, to 272,000 input tokens | 1.00 input, 5.00 output USD per million | `/pricing`, `/models/gpt-6.1-terra` |
| The same above 272,000, for the whole request | 2.00 input, 7.50 output | same |
| Context window, both models | 1,050,000 (at most 922,000 input, 128,000 output) | `/models/gpt-6.1-terra`, `/models/gpt-6-luna` |
| Tools, structured output, both | supported | same |
| Images in, no audio, both | text and image input; audio not supported | same |
| PDF and office files | the Responses API takes both as `input_file`; PDF parsing needs a model that takes images | `/guides/file-inputs` |
| Size limit | each file under 50 MB, 50 MB for all files of a request | `/guides/file-inputs` |
| Output limit | `max_tokens` is deprecated and some reasoning models reject it; set `max_completion_tokens` | `/api/reference/resources/chat/subresources/completions/methods/create` |
| Text estimate | about 4 characters a token | `help.openai.com/en/articles/4936856` |
| Anthropic prices | unchanged from the file | `platform.claude.com/docs/en/about-claude/pricing` |
| INR rate | 92.742735 at 19:02 UTC on 22 Dec 2026; the owner's 95.0 is still above it and is not changed | `x-rates.com` calculator |

### Decisions

- `o1`, `o3`, `o4-mini` and `gpt-5` are dropped, not replaced: all four are shut down, no shipped seat or price names one, and the owner named replacements for two models only. A model with no entry still works through the adapter's one retry with the other limit field, and reads as text only.
- `pdf_page_tokens` and `image_token_pixels` are left out for both models. OpenAI gives no tokens-per-page figure, and its image page has no sizing for `gpt-6.1-terra` or `gpt-6-luna` (only `gpt-6-astra` of that family). Both fields are optional and nothing shipped reads the estimates yet (epic 12 story 22 will).
- 50 MB stays written as 52,428,800 bytes, story 2.9's reading of the same limit.
- `gpt-6-luna` gets no price: no shipped file priced `gpt-5-nano`, and no seat names it.
- `updated:` moves to 2026-12-23 in both price files, since every price in them was read again that day.
- Tests that use `gpt-5-mini` or `gpt-4o` only as a string keep it (the ticket allows it).

### Found while reading the pages (not fixed here: the ticket allows no code change)

1. **Tool calls.** OpenAI's page for `gpt-6.1-terra` says "Tool calling requires the Responses API"; for `gpt-6-luna`, Chat Completions takes tools only with `reasoning_effort` `none`. The adapter (`openai_compat.rs`, `uses_responses`) uses the Responses API only when a request carries a non-text file, and never sends `reasoning_effort`. Both shipped seats that fall back to `gpt-6.1-terra` have tools, so by OpenAI's documentation that fallback is refused whenever tools are offered. Not seen live. `tools: true` is kept, since it is the model's published fact. DR-426.
2. **Cache writes.** Prompt caching is on by default, and for GPT-5.6 and later the first request that stores a prefix of 1,024 tokens or more pays 1.25 times the input price for it (`/guides/prompt-caching`; 1.25 USD per million for `gpt-6.1-terra`). The app sends nothing to turn it off, so the published input price of 1.00 can under-state input by up to a quarter. The published price ships; the owner decides. DR-427.
3. **Long prompts** over 272,000 tokens are under-stated, as DR-183 already records for `claude-haiku-5-5`; `gpt-6.1-terra` is added to that row.

### Red run

2026-12-23, before any file under `templates/` changed:

```
$ cargo nextest run --no-fail-fast -p am-config -p am-app -p am-e2e --test shipped_models --test capabilities_chips --test capabilities_file_inputs --test capabilities_output_limit --test accounts_output_limit --test golden_so_far
        FAIL [   0.037s] ( 7/51) am-config::capabilities_chips shipped_capabilities_has_the_listed_facts
        FAIL [   0.041s] ( 9/51) am-app::accounts_output_limit a_project_entry_without_the_field_keeps_the_shipped_one
      left: MaxTokens
     right: MaxCompletionTokens
        FAIL [   0.042s] (10/51) am-app::accounts_output_limit the_policy_follows_the_providers_and_the_shipped_facts
        FAIL [   0.017s] (13/51) am-config::capabilities_file_inputs file_inputs_maps_every_model_of_the_provider
      left: 6
     right: 2
        FAIL [   0.020s] (19/51) am-config::capabilities_file_inputs shipped_capabilities_has_the_file_facts
        FAIL [   0.024s] (23/51) am-config::capabilities_output_limit capabilities_shipped_file_parses_clean_and_keeps_its_output_limit_facts
      left: ["gpt-5", "gpt-5-mini", "gpt-5-nano", "o1", "o3", "o4-mini"]
     right: ["gpt-6-luna", "gpt-6.1-terra"]
        FAIL [   0.015s] (24/51) am-config::shipped_models no_shipped_file_names_a_replaced_model
        FAIL [   0.047s] (25/51) am-config::shipped_models no_shipped_openai_model_is_shut_down
        FAIL [   0.298s] (28/51) am-app::accounts_output_limit test_of_a_marked_model_sends_max_completion_tokens
        FAIL [   1.898s] (38/51) am-e2e::golden_so_far a_planted_script_change_fails_naming_the_step
        FAIL [   1.699s] (39/51) am-e2e::golden_so_far an_empty_hand_on_fails_naming_the_steps_that_receive_it
        FAIL [   1.909s] (40/51) am-e2e::golden_so_far a_planted_change_to_the_first_step_fails_naming_it
        FAIL [   1.869s] (46/51) am-e2e::golden_so_far golden_so_far
     Summary [   3.669s] 51 tests run: 38 passed, 13 failed, 0 skipped
```

`every_openai_model_in_use_has_a_price_and_an_entry` passed in the red run: the old files were consistent with each other. It guards the swap, so no red is claimed for it.

### Golden snapshot, a difference from the ticket's words

The ticket expects the snapshot's diff to be the model name only. It is the model name on two lines and the rate snapshot id on nine: that id is the first 12 characters of the SHA-256 of the sample's `models/prices.yaml` (`1323f85eb009` before, `aafa3a76b6c3` after, both checked with `shasum`), so it moves with any change to that file. No amount, token count, prompt hash or output changed.

### Review

No review lens ran here: the coordinator that dispatched this build runs the review rounds itself.

## Plan Change Log

## Review Triage Log

## Auto Run Result

- **Change:** the shipped capabilities, prices, two seat fallbacks, the golden snapshot and the owner packet name `gpt-6.1-terra` and `gpt-6-luna`; `o1`, `o3`, `o4-mini` and `gpt-5` are gone; a new test, `crates/am-config/tests/shipped_models.rs`, refuses a shut-down name.
- **Tests:** `just golden` 17 of 17; the story's other tests with `prices` 40 of 40.
- **Follow-up review:** not computed here, since no lens ran.
- **Left open:** DR-426 (tool calls need the Responses API), DR-427 (cache writes), DR-183 (long prompts), and the owner's live check, DR-233. DR-423 closes at merge.

## Verification

**Commands:**
- the red run's command -- expected: every test passes
- `just golden` -- expected: passes; the snapshot's diff is the model name and the price file's hash
- `just check` (git's pre-commit) -- expected: green

## Finishes

- finished 2026-12-22T19:09:07Z, source e9fc8666b140
