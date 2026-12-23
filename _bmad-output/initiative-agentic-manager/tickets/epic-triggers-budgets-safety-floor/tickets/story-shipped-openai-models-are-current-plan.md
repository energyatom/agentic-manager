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
source_seal: 3c3754cef6faa376f79ad812bc0f0a525f85e4d6a74dffc11776c619c1cff9ae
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

### Red run 2, the owner's answers

2026-12-23, with only the tests of the owner's answers written (`crates/am-engine/tests/price_tier.rs` and two tests in `shipped_models.rs`), before any file under `crates/*/src` or `templates/` changed for them:

```
$ cargo nextest run --no-fail-fast -p am-engine -p am-config --test price_tier --test shipped_models
        FAIL [   0.014s] (1/8) am-config::shipped_models the_shipped_prices_are_the_owners_values
    assertion `left == right` failed: prices.yaml: gpt-6.1-terra
      left: [(1000000, 5000000)]
     right: [(1250000, 5000000)]
        FAIL [   0.044s] (3/8) am-config::shipped_models no_shipped_seat_with_tools_names_an_openai_model
        FAIL [   0.309s] (6/8) am-engine::price_tier a_fallback_past_its_limit_is_refused_too
      left: "succeeded"
     right: "failed"
        FAIL [   5.535s] (8/8) am-engine::price_tier a_prompt_past_the_limit_is_refused_before_it_is_reserved_or_sent
    assertion `left == right` failed: claude-haiku-5-5 past its limit
      left: "succeeded"
     right: "failed"
     Summary [   5.536s] 8 tests run: 4 passed, 4 failed, 0 skipped
```

`another_model_or_a_free_one_has_no_limit` passed in the red run, as nothing had a limit; it guards against refusing too much, so no red is claimed for it.

### Red run 3, review round 1

2026-12-23, with only the three new tests of `price_tier.rs` written, before `crates/am-engine/src/price_tier.rs` changed for them:

```
$ cargo nextest run --no-fail-fast -p am-engine --test price_tier
        FAIL [   0.316s] (1/6) am-engine::price_tier a_pdf_or_image_the_engine_cannot_count_is_refused
    assertion `left == right` failed: claude-haiku-5-5 forty-pages.pdf: RunOutcome { .., status: "succeeded", reason: None, item: None }
      left: "succeeded"
     right: "failed"
     Summary [   3.315s] 6 tests run: 5 passed, 1 failed, 0 skipped
```

The other two new tests passed: they state the plain-text threshold and guard against refusing too much, so no red is claimed for them.

### Golden snapshot, a difference from the ticket's words

The ticket expects the snapshot's diff to be the model name only. It is the model name on two lines and the rate snapshot id on nine: that id is the first 12 characters of the SHA-256 of the sample's `models/prices.yaml` (`1323f85eb009` before, `aafa3a76b6c3` after, both checked with `shasum`), so it moves with any change to that file. No amount, token count, prompt hash or output changed.

### Review

No review lens ran here: the coordinator that dispatched this build runs the review rounds itself.

## Plan Change Log

2026-12-23, the owner's answers to PR 257's questions, built on this branch as one more commit. They replace the intent's "data only" and the "not fixed here" list above:

- **DR-427:** `gpt-6.1-terra`'s input price ships at 1.25, OpenAI's cache-write price, in both price files, with the reason in `templates/prices.yaml` (the sample's file can hold no comment). A test pins the values.
- **DR-183:** base prices stay, and a call past the length they hold for is refused before it is sent. The guard is in 4.50, not a story of its own: it is one small check beside the engine's file check, and shipping the price without it would leave the under-statement open. It sits in `am-engine` (`price_tier.rs`, called from `try_chain`) because that is the one path of every call a run makes (turns, repairs, reviews, fallbacks, resumes), and it is before the reservation, so nothing is reserved. An adapter would refuse only after the reservation and the sent mark.
  - It counts with the window check's count (25% margin), so an uncertain count refuses. A file part counts by its bytes, as its reservation does, so a file over about 240 KB is refused on `claude-haiku-5-5` whatever its real tokens (DR-180, DR-428).
  - No fallback is tried after a refusal, as with a file the model cannot read: a long prompt does not move to a dearer model unasked.
  - A call priced at 0 on this Mac is not limited. `accounts test`, the probe and the spike send short fixed prompts and are not guarded.
- **DR-426:** the two sample seats with tools fall back to `claude-haiku-5-5`; the Responses API story comes after v0.1.
- **Window wording:** 1,050,000 stays the context window, since the field means prompt and answer together and OpenAI publishes that figure; at most 922,000 of it is prompt. `templates/capabilities.yaml` may hold no comment, so the split is written in the test that pins the value.
- `gpt-6-luna` still has no price, on purpose (Decisions, above).
- **Tests changed with the sample:** `am-app`'s `routing_sample` checked the "Account is not on this Mac" words on the seats whose fallback named openai; none does now, so it checks the same words on those naming anthropic, with only OpenAI on this Mac. The golden snapshot is re-pinned again: the two fallback lines name `anthropic › claude-haiku-5-5`, and the rate snapshot id is `f552381f9eed` (the sample price file's `shasum`) on nine lines; nothing else in it changed.
- **2026-12-23, plan reopened for review round 1 of `06517ca`** (this replaces "A file part counts by its bytes" above). The review found that a 40-page PDF of 200 KB, about 120,000 tokens, counted as about 83,000 and was sent, and that a one-page PDF of many bytes was refused for its size. A call to either model that holds a PDF, image or other non-text file is now refused with a sentence of its own, whatever the file's size.
  - Why not count pages and pixels: the engine has neither figure. Only the sandboxed `agentic-extract` child may open a hostile file (AD-13, AD-30), nothing hands its page count to a call, and scanning raw bytes for pages would guess low on a compressed PDF. The review's rule for a count that cannot be read is to refuse. So its case "a one-page PDF under the limit is not refused" is **not** met; it needs the per-type estimate of story 12.22 (DR-180) or the tiers of DR-428.
  - What this costs today: nothing. In this version no run sends a file to a cloud model (`source_inputs` refuses a dropped file there until story 4.17), so the refusal cannot be reached from the app yet; the tests reach it with a plan built by hand.
  - Text, and a text file, still counts by its bytes with the 25% margin: about 240,000 bytes for 100,000 tokens and 652,800 for 272,000. That is an estimate: text denser than 2.4 bytes a token could still pass a little over the limit. The module's comment now says so.
- **Hook refusals, not worked around:** the commit hook refused a `git merge-tree` check against `origin/main` and the gstack `verify` script; neither was run another way.

## Review Triage Log

Round 1 of `06517ca` (2026-12-23, run by the coordinator):

| Finding | Severity | Outcome |
|---|---|---|
| A PDF of many pages and few bytes is under-counted and sent | medium-high | fixed: refused, as its tokens cannot be counted |
| A one-page PDF or an image of many bytes is refused for its size | medium | not fixed as asked: refused for a true reason, until its pages or pixels can be read (12.22, DR-428) |
| The comment says an uncertain count refuses, which was false | with the first | fixed |

## Auto Run Result

- **Change:** the shipped capabilities, prices, two seat fallbacks, the golden snapshot and the owner packet name `gpt-6.1-terra` and `gpt-6-luna`; `o1`, `o3`, `o4-mini` and `gpt-5` are gone; a new test, `crates/am-config/tests/shipped_models.rs`, refuses a shut-down name.
- **Tests:** `just golden` 17 of 17; the story's other tests with `prices` 40 of 40.
- **Follow-up review:** not computed here, since no lens ran.
- **After the owner's answers (2026-12-23):** `gpt-6.1-terra`'s input price is 1.25; a call past the length its price holds for is refused before it is sent; the two sample seats fall back to `claude-haiku-5-5`. Closed: DR-427, DR-183.
- **Left open:** DR-426 (tool calls through the Responses API) and DR-428 (tiered prices), both after v0.1, and the owner's live check, DR-233. DR-423 closes at merge.

## Verification

**Commands:**
- the red run's command -- expected: every test passes
- `just golden` -- expected: passes; the snapshot's diff is the model name and the price file's hash
- `just check` (git's pre-commit) -- expected: green

## Finishes

- finished 2026-12-22T19:09:07Z, source e9fc8666b140
- finished 2026-12-23T02:53:35Z, source a1cd3b33f8db
- finished 2026-12-23T03:10:46Z, source 3c3754cef6fa
