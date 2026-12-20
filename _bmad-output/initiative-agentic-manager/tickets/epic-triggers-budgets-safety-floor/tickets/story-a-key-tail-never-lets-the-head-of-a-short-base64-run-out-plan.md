---
title: 'A key tail never lets the head of a short base64 run out at the stream cap'
type: fix
ticket: '42'
created: '2026-12-20'
status: built
baseline_revision: 'f6cd4e7'
route: full
route_source: auto
risk: medium
review: ''
review_source: ''
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/tickets/story-a-pem-block-over-16-kib-keeps-a-redacting-tail-plan.md'
warnings: []
deferred: []
source_seal: 45bbd97093749a2df4c0311544c03eef363389ca1bb2007dc960803599bdaa98
---

# Plan: story 4.42, the short run head at the cap floor in a key tail (DR-212 follow-up, entry 42)

Owner, 2026-12-20: fix the low at `redaction.rs:443` found in the verify-only review of PR 229 (story 4.41, merged as f6cd4e7): "send text[run..cut] as [redacted] when run < floor". One crate's source (am-domain), its trust test in am-e2e. No migration, no config field (AD-15 untouched), no new crate, no API change.

## Intent

`StreamRedactor::cap` cuts a line over the 64 KiB cap at `max(run, floor)` (then before a `-----BEGIN`, and never inside a match), where `run` is the start of the trailing run of key characters (with `+`, `/`, `=` while a key tail is on) and `floor` is 1 KiB before the end. While a tail is on, a run that starts 1 to 15 bytes before `floor` is cut at `floor`: its head goes out through `redact_base64_runs`, which redacts runs of 16 or more only, so the head goes out in the clear, and the kept-back rest is redacted later without it.

After this story, in a tail, when `run < floor` (and `run < cut`), `text[..run]` goes out as before (redacted, base64 runs redacted) and `text[run..cut]` goes out as `[redacted]`, never its characters. Everything else in `cap()` is unchanged; outside a tail nothing changes.

## Design

In `cap()` only: `let head = if in_tail && run < floor && run < cut { run } else { cut };` with any secret span that straddles `head` moving `head` back to its start (so a match is never split); `out = redact(&text[..head])`, base64 runs redacted in a tail as before, then `[redacted]` when `head < cut`. `run` and span starts are char boundaries; one extra pass over the spans already computed, so cost stays linear. The tail's count (`seen += cut`), the header check on `text[..cut]` and the drain are unchanged.

## Tests first (`crates/am-e2e/tests/trust/rule_12_stream.rs`)

- `a_short_run_head_before_the_cap_floor_in_a_key_tail_never_comes_out`: a 20 KiB PEM block (tail on), then one line over the cap ending in `ENDOFLOG ` + a run whose head of 1 to 15 characters sits before the floor and whose rest is exactly 1 KiB: `[redacted]` follows `ENDOFLOG ` directly, no `c25pem` comes out, the log line after the end line does.
- `a_line_over_the_cap_with_no_key_tail_comes_out_as_written`: the same line with no tail on comes out exactly as written (guard; passes before and after).

## Red run

```
$ CARGO_TARGET_DIR=~/cargo-target/redact443 cargo nextest run -p am-e2e --test rule_12_stream -E 'test(/short_run_head|no_key_tail/)'
    Starting 2 tests across 1 binary (23 tests skipped)
        FAIL [   0.017s] (1/2) am-e2e::rule_12_stream a_short_run_head_before_the_cap_floor_in_a_key_tail_never_comes_out
  stderr ───

    thread 'a_short_run_head_before_the_cap_floor_in_a_key_tail_never_comes_out' (1839241) panicked at crates/am-e2e/tests/trust/rule_12_stream.rs:1052:9:
    head of 1: `c` came out as `c[redacted]
    -----END RSA PRIVATE KEY----`
    note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

        PASS [   0.029s] (2/2) am-e2e::rule_12_stream a_line_over_the_cap_with_no_key_tail_comes_out_as_written
────────────
     Summary [   0.029s] 2 tests run: 1 passed, 1 failed, 23 skipped
error: test run failed
```

(A first try placed the run exactly on the floor, a sizing slip in the test helper, and passed; fixed before this run: the run's rest is a full 1 KiB.)

## Verification

The two tests above, the whole `rule_12_stream` and rule_12 suites, then `just check` in git's pre-commit.

Green run after the fix (2026-12-20): `cargo nextest run -p am-e2e -p am-domain -E 'binary(/rule_12/) | package(am-domain)'`: 187 tests run, 187 passed.

## Finishes

Finished with `python3 -I .claude/hooks/plan_gate.py finish <plan>` once green.
- finished 2026-12-20T14:36:21Z, source 45bbd9709374
