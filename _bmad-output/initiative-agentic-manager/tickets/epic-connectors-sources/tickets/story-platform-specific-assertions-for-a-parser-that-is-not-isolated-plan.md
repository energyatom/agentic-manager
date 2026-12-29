---
title: 'Platform-specific assertions for a parser that is not isolated'
type: chore
ticket: 24
created: '2026-12-30'
status: built
route: full
risk: low
review: quick
warnings: []
deferred: []
source_seal: 8c5bcf54f3e645539515fc3b5c8568d68e2e0b95dac71a3d468e239245f61a90
---

## Intent

Story 12.1 weakened the last step of `a_parser_that_is_not_isolated_means_no_request` (crates/am-e2e/tests/trust/connectors_web_desk.rs) to one common assertion (the error ends with "Nothing was loaded"). Restore what each platform really says when this test's binary has no helper beside it: macOS starts with `am_app::extract::PAUSED` (the sandbox self-test cannot pass); Linux starts with "the text extractor " and contains " is missing; ". Tests only, no shipped code.

## Implementation Notes

### Red run

A tests-only story: the shipped behaviour already says these words, so the new assertion cannot fail against unchanged code. It is green on the first run (macOS, `cargo nextest run -p am-e2e --test connectors_web_desk`: 10 passed). To show the macOS assertion bites, I temporarily swapped it for the Linux wording and ran it; that mutation fails (then reverted):

```text
    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.53s
    thread 'a_parser_that_is_not_isolated_means_no_request' panicked at crates/am-e2e/tests/trust/connectors_web_desk.rs:297:9:
    Text fallback and imports are paused: the parser could not be isolated on this Mac. (the text extractor /Users/hiteshmamgain/cargo-target/s1224/debug/build/am-e2e/f86328d037a3199f/out/agentic-extract is missing; text extraction is off until agentic is reinstalled). Nothing was loaded
     Summary [0.538s] 1 test run: 0 passed, 1 failed, 9 skipped
        FAIL [0.538s] (1/1) am-e2e::connectors_web_desk a_parser_that_is_not_isolated_means_no_request
```

The Linux branch was not run here (no Linux host); CI's Linux job runs it.

## Finishes

- finished 2026-12-29T20:33:07Z, source 8c5bcf54f3e6
