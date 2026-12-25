---
title: 'The missing-prices refusal names the file and where to copy it from'
type: feature
ticket: '54'
created: '2026-12-25'
status: built
baseline_revision: '501cf8846a36ccb3ae0aa3a72737d138d826768b'
route: oneshot
route_source: auto
risk: low
review: 'quick'
review_source: 'pinned'
lenses_ran: ['quick']
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: []
deferred: []
source_seal: 49650dbe23baa018e253292fe0cd2b50aa2142d55d661c43bc26ee7e774b60b8
---

# Plan: story 4.54, the missing-prices refusal names the file and where to copy it from

<intent-contract>

## Intent

**Problem:** a project written by hand with no `models/prices.yaml` has its first cloud run refused for no price, and the refusal does not say that the file is missing (DR-430).

**Approach:** when the project's snapshot was read with no `models/prices.yaml`, the run start and the Account probe say the file is missing and suggest copying `templates/prices.yaml` to it. With the file there and only the model unpriced, today's words stay, to the letter. What is refused does not change: no price is guessed, no file is written, nothing is sent. `docs/config-schema.md` says a project written by hand needs the file to use a cloud model.

</intent-contract>

## Implementation Notes

Oneshot: well under 100 lines of code, two refusal sentences in one crate.

- Whether the file is there is `Prices::sha256`: the loader sets it whenever it reads the file and leaves it `None` without one (a file that cannot be read is an error, so there is no snapshot).
- The state and the fix are one helper in `prices.rs`, used by the run start and the probe, so the two cannot drift.
- The missing-file fix still names the entry the model needs: the shipped file may not price it.
- A fallback model left out for its price uses the same `price_at`, so its warning gets the same words.
- A project with only local models running without the file is covered by the existing `a_project_without_prices_runs_local_seats`.

### Red run

`cargo nextest run -p am-app --test status_spend --test probe_cloud --no-fail-fast`, before any `src/` change (paths shortened):

```
        FAIL [   1.893s] ( 3/23) am-app::status_spend a_missing_price_file_is_named_with_where_to_copy_it_from
    test a_missing_price_file_is_named_with_where_to_copy_it_from ... FAILED
    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 11 filtered out; finished in 1.65s
    thread 'a_missing_price_file_is_named_with_where_to_copy_it_from' (11806765) panicked at crates/am-app/tests/status_spend.rs:728:9:
    no file: agentic: project .../projects/costs: database at version 53
    agentic: the seat `writer` runs the model `claude-haiku-5-5` on the cloud Account `cloud` (provider `anthropic`), and models/prices.yaml has no price for it, so its calls cannot be reserved (AD-9); add it to models/prices.yaml (`provider: anthropic`, `model: claude-haiku-5-5`, `input_usd_per_mtok` and `output_usd_per_mtok`, from the provider's price page). No run was started
        FAIL [   1.904s] ( 4/23) am-app::probe_cloud an_unpriced_cloud_model_is_not_probed
    test an_unpriced_cloud_model_is_not_probed ... FAILED
    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 10 filtered out; finished in 1.70s
    thread 'an_unpriced_cloud_model_is_not_probed' (11806751) panicked at crates/am-app/tests/probe_cloud.rs:472:9:
    no-file:
    agentic: the probe of the model `claude-haiku-5-5` on the cloud Account 'anthropic' (provider `anthropic`) cannot be reserved (AD-9): models/prices.yaml has no price for it; add it to models/prices.yaml (`provider: anthropic`, `model: claude-haiku-5-5`, `input_usd_per_mtok` and `output_usd_per_mtok`, from the provider's price page). No key was read, nothing was sent and nothing was stored
     Summary [  29.579s] 23 tests run: 21 passed, 2 failed, 0 skipped
```

`the_shipped_price_file_copied_in_prices_the_probe` passes from the start: it pins what must not change.

## Plan Change Log

## Review Triage Log

### 2026-12-25 — Review pass
- verdicts: 2 findings — high 0, medium 0, low 2, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` The copy step alone is not enough for a company whose currency is not USD: the shipped file has no `rates` — true; the next refusal (`run_money`, the probe's own) already names the fix, so the refusal keeps the owner's words and `docs/config-schema.md` now says to add a `rates` entry.
  - `[low]` `[patch]` On a project already confirmed on this Mac, the copied file is an outside change that waits for a Reload, and neither the doc nor a test says so — true and correct behaviour (AD-15); the doc now says it. No new test: the hold on an outside price change is covered by the widening tests, and the ticket asks only that the price no longer refuses.

## Auto Run Result

- Summary: with no `models/prices.yaml`, the run start and the Account probe say the file is missing and suggest copying `templates/prices.yaml` to it; with the file there, the words are unchanged.
- Files: `crates/am-app/src/prices.rs` (the shared `no_price` words), `crates/am-app/src/accounts/probe.rs` (uses them), `crates/am-app/tests/status_spend.rs` and `crates/am-app/tests/probe_cloud.rs` (tests), `docs/config-schema.md` (a hand-written project needs the file).
- Review: 2 low findings patched, both in the doc; none deferred or rejected. Follow-up review: false.
- Verification: `cargo nextest run -p am-app --test status_spend --test probe_cloud` 23 of 23 passed; `cargo fmt --all --check` clean; `just check` runs in the commit.
- Residual risks: none known. Register row DR-430 is left for Sofia to close.

## Verification

**Commands:**
- `cargo nextest run -p am-app --test status_spend --test probe_cloud` -- expected: all pass
- `just check`, run by the commit -- expected: green

## Finishes

- finished 2026-12-25T04:15:38Z, source 49650dbe23ba
