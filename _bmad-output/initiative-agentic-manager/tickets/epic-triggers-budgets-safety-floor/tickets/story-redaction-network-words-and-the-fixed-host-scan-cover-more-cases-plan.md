---
title: 'Redaction, network words and the fixed-host scan cover more cases'
type: feature
ticket: '27'
created: '2026-12-19'
status: built
baseline_revision: '22d257e'
route: oneshot
route_source: auto
risk: medium
review: quick
context: []
warnings:
  - DR-212 and DR-076 are owner decisions not answered yet; this build keeps both as they are (the conservative choice) and asks them in the PR. No test about either changes.
source_seal: 6a396552f52fe0792d8aa2cb112633cb80c06ce5b01e7ad8e48ff1b6487fc7ed
---

<intent-contract>

## Intent

Story 4.27 (hitl, unattended overnight run, 2026-12-19). Settles DR-208, DR-211, DR-311 and DR-329; asks DR-212 and DR-076.

- **DR-208:** the redaction layer (AD-17) knows a PGP private-key block (`-----BEGIN PGP PRIVATE KEY BLOCK-----` … `-----END PGP PRIVATE KEY BLOCK-----`), redacted whole in one text and in the `StreamRedactor`, by the same rules as a PEM private-key block (armor headers such as `Version:` are `Name: value` body lines; the `=XXXX` checksum is base64).
- **DR-211:** registered-value matching also matches any ASCII case variant (the text and the forms are compared case-folded), the value percent-encoded (every byte outside RFC 3986's unreserved set as `%XX`, hex in either case by the folding, and the same with a space as `+`), and the value JSON-escaped twice (with and without `\/`).
- **DR-311:** the words of a failure from the resolver or the transport (a DNS or TLS failure, or any network failure) never name the configured host: the egress client replaces the host, in any case, by "the host" in those words; am-net's own resolver words no longer put the host in.
- **DR-329:** the log line for a request refused on its Host or Origin (`record_refusal`, am-server `guard.rs`) is rate-limited: at most 10 lines a minute on the server's clock; the first line of a later minute says how many refused requests were not logged. Every request is still refused; nothing else changes (still no audit entry for these two codes).
- **DR-212 (owner question, not built):** the `StreamRedactor`'s fail-closed 16 KiB tail after a lone private-key header stays as it is. Recommendation: accept the risk as it is (fail-closed and bounded).
- **DR-076 (owner question, not built):** the `cargo xtask fixed-hosts` scan stays as it is (a host inside a sentence is no destination; a literal like `Agentic.app` counts as a host, which only fails closed). Recommendation: keep the sentence rule; leave `Agentic.app` counted (a false positive that fails the scan, never a miss).

Out of scope: any other refusal's audit; the blocked-address refusal's words ("<host> resolves to the blocked address", a refusal the owner reads, not a TLS or DNS failure).

## I/O & Edge-Case Matrix

| Case | Expected |
|------|----------|
| PGP private-key block in one text | one `[redacted]`, words around kept; `key_spans` one span |
| PGP block streamed in 7-byte pieces | one `[redacted]`, nothing of it out before its end line |
| registered value upper, lower, swapped case, upper 16-piece | `[redacted]` |
| registered value percent-encoded (upper hex, lower hex, space as `+`) | `[redacted]` |
| registered value JSON-escaped twice (with and without `\/`) | no 16-character piece of that form left |
| DNS failure against a configured host | words say "could not resolve" and why, no host in any case |
| TLS failure (certificate not valid for name "<host>") | words keep the failure, no host in any case |
| 100 refused Host/Origin requests in one minute | each refused 403; at most 10 lines |
| next minute, one refused request | a line counting the 90 not logged, and its own line; the minute bounded again |

## Implementation Notes

- am-domain `redaction.rs`: `PEM_PRIVATE` becomes `PRIVATE KEY`; a header/end match runs past an optional ` BLOCK` and the closing `-----` (`label_end`). Slightly wider (a `-----BEGIN … PRIVATE KEY` line without its dashes also starts a block): fail closed. `forms_of` adds the percent forms and the double-escaped JSON forms; the registry stores forms ASCII-lowercased and `registered_spans` / `holds_secret_whole` compare on the ASCII-lowercased text (same byte length, so spans map 1:1).
- am-net `lib.rs`: `Inner::send` maps a resolver or transport `EgressError::Network(words)` through `without_host(words, host)`; `SystemResolver` and `network_words` (now given the host) do too, for the body-stream error path.
- am-server: a `RefusalLog` (window start, lines in window, not logged) in the shared state, read under one lock with the injected clock.
- No new crate, no migration, no config field (AD-15 untouched), no department words.

## Red run

2026-12-19, tests first, no src change: `CARGO_TARGET_DIR=~/cargo-target/s427 cargo nextest run -p am-e2e --test rule_12_redaction_forms --test rule_15_refusal_log --test rule_09_failure_words --no-fail-fast`. All 8 fail on their own assertions (excerpt):

```
        FAIL [   0.009s] (1/8) am-e2e::rule_12_redaction_forms a_case_variant_of_a_registered_value_is_redacted
    assertion `left == right` failed: upper: left C25CASECANARY-MIXEDVALUE-0A1B2C3D right
        FAIL [   0.009s] (2/8) am-e2e::rule_12_redaction_forms a_pgp_private_key_block_is_redacted_whole_in_one_text
    the block is a secret shape
        FAIL [   0.009s] (3/8) am-e2e::rule_12_redaction_forms a_double_escaped_json_registered_value_is_redacted
    double-escaped: {"body":"{\"k\":\"c25\\\"d\\\\b\\\"l/e\\\\s\\\"c4\\\\p\\\"q\\\\r\"}"}
        FAIL [   0.009s] (4/8) am-e2e::rule_12_redaction_forms a_percent_encoded_registered_value_is_redacted
    assertion `left == right` failed: upper hex: q=c25%2Fpc%20t%2Bof%3Da%26b%3Fc%23d%2Fe%20f&next=1
        FAIL [   0.009s] (5/8) am-e2e::rule_12_redaction_forms a_pgp_private_key_block_is_redacted_whole_when_streamed
    assertion `left == right` failed: before
    -----BEGIN PGP PRIVATE KEY BLOCK-----
        FAIL [   0.010s] (6/8) am-e2e::rule_09_failure_words a_dns_failure_names_the_failure_and_not_the_host
    a DNS failure: the host is named: could not resolve c25-words.example.test: failed to lookup address information: nodename nor servname provided, or not known (C25-WORDS.EXAMPLE.TEST)
        FAIL [   0.010s] (7/8) am-e2e::rule_09_failure_words a_tls_failure_names_the_failure_and_not_the_host
    a TLS failure: the host is named: error sending request: client error (Connect): invalid peer certificate: certificate not valid for name "c25-words.example.test"; certificate is only valid for DnsName("other.example.test") or DnsName("*.C25-WORDS.EXAMPLE.TEST")
        FAIL [   0.033s] (8/8) am-e2e::rule_15_refusal_log many_refused_requests_write_a_bounded_number_of_log_lines
    at most 10 lines a minute, got 100
     Summary [   0.033s] 8 tests run: 0 passed, 8 failed, 0 skipped
```

### Red run, review round 1 fixes (M1, L5, L8)

2026-12-19, tests first, before the src fix: `cargo nextest run -p am-e2e --test rule_12_redaction_forms --test rule_15_refusal_log --no-fail-fast`. The three new or widened redaction tests fail on their own assertions; the tightened refusal-log bound (L8, `== 10` in each minute) passes already (the built behaviour was exact; the old assertion was loose):

```
        FAIL [   0.011s] (5/8) am-e2e::rule_12_redaction_forms a_pgp_block_with_a_long_line_pushed_in_pieces_leaks_nothing
    a body line of the big block came out
        FAIL [   0.011s] (6/8) am-e2e::rule_12_redaction_forms a_percent_encoded_registered_value_is_redacted
    assertion `left == right` failed: slash kept: q=c25/[redacted]/e%20f&next=1
        FAIL [   0.013s] (7/8) am-e2e::rule_12_redaction_forms a_pgp_block_over_16_kib_streamed_by_line_leaks_nothing
    the last body line came out
        PASS [   0.042s] (8/8) am-e2e::rule_15_refusal_log many_refused_requests_write_a_bounded_number_of_log_lines
     Summary [   0.042s] 8 tests run: 5 passed, 3 failed, 0 skipped
```

### Red run, review round 2 fix (M)

2026-12-19, test first, before the src fix: `cargo nextest run -p am-e2e --test rule_12_redaction_forms --no-fail-fast`:

```
        FAIL [   0.014s] (7/8) am-e2e::rule_12_redaction_forms a_prefixed_pgp_block_over_16_kib_streamed_leaks_nothing
    thread 'a_prefixed_pgp_block_over_16_kib_streamed_leaks_nothing' (3088766) panicked at crates/am-e2e/tests/trust/rule_12_redaction_forms.rs:176:5:
    the last body line came out
     Summary [   0.019s] 8 tests run: 7 passed, 1 failed, 0 skipped
```

## Plan Change Log

- 2026-12-19: the DR-311 tests went to `crates/am-e2e/tests/trust/rule_09_failure_words.rs` through am-net's seams (the edit hook refuses a src change before the red run, so no unit test in am-net's own module); the host is taken out at the egress client (resolver and transport errors), and in `SystemResolver` and the reqwest body-stream error path too. An address literal (`127.0.0.1`) is left, so loopback words are as before.
- 2026-12-19: the first commit's gate failed `xtask::seam_guard the_repository_builds_gates_only_in_the_engines_driver` ("crates/am-server/src/guard.rs: admit": `.admit(` is reserved for ToolGate); the budget's method is renamed `take_line`.

- 2026-12-19, review round 1 (Opus, PR 225 head 5c9f713), one fix commit: M1 a PGP block past the 16 KiB bound (held lines, or a held line still being written) now enters a base64-redacting tail until its end line or 1 MiB (also a line over the 64 KiB cap in that tail); a PEM block past the bound is unchanged because `rule_12_stream::a_pem_block_past_the_16_kib_bound_ends` (story 2.5, S3) pins it and DR-212 is the owner's question. M2 and L3 owner check: own detached worktree, `git worktree remove` in undo, exact count of 10 by difference. L5 percent forms with `/` kept and encoded twice. L8 exact bounds in the refusal-log test. L7 (no shutdown flush: the router does not hand the state back after serving, not a small change), L4, L6, L9 go to the PR as known limits and questions.

- 2026-12-19, review round 2 (Opus, head 911d365), one fix commit: M the early-ended block path (a body behind a per-line prefix) now gives a PGP block the 1 MiB tail too (PEM unchanged, DR-212); test with a `cat -n` prefix. Lows: question numbering matches the PR, the owner check says exactly 10, names the detached worktree and the eight questions, unsets in both tabs, and notes the unverified worktree command.

- 2026-12-20: merge of origin/main a09b44e (story 4.14, #224). This commit is a conflict resolution with no behaviour change: `crates/am-server/src/state.rs` keeps both sides (this story's `refusal_log` field and init, and 4.14's `browser_launcher` and `last_open`). The red run is unchanged.

## Review Triage Log

- Builder self-review (unattended run): no finding above low. Low, kept: `PRIVATE KEY` without its closing dashes now also starts a block (fails closed); the head-timeout words still name `host:port` (a timeout, not a TLS or DNS failure; out of the ticket's scope). The manager's review rounds are owed before merge.

## Verification

- New tests: `rule_12_redaction_forms` (5), `rule_09_failure_words` (2), `rule_15_refusal_log` (1): 8 passed.
- `cargo nextest run -p am-domain -p am-net -p am-server -p am-config -p am-testkit -p am-providers`: 920 passed.
- `cargo nextest run -p am-e2e -E 'binary(/rule_12/) | binary(/rule_09/) | binary(/rule_15/) | binary(/connectors/)'`: 280 passed (the rule_12 suite stays green).
- `cargo fmt --all -- --check` clean; `cargo clippy -p am-domain -p am-net -p am-server -p am-e2e --all-targets -- -D warnings` clean.
- `just check` runs in git's pre-commit.
- Owner's hands-on check: `docs/owner-checks/4-27-redaction-network-words.md`.

## Owner questions (in the PR)

1. DR-212: keep the `StreamRedactor`'s fail-closed 16 KiB tail after a lone private-key header as it is? Recommendation: yes, accept the risk (bounded, fails closed, output with no header unchanged). Since rounds 1 and 2, a lone PGP header line (`grep` printing only the header, say) over-redacts base64 runs of 16 or more characters for 1 MiB, not 16 KiB; it fails closed.

Owner answers (2026-12-19, via the coordinator): DR-212 becomes must-close before v0.1; the PEM tail fix is a separate small story, not this PR. DR-076: keep. The 10-a-minute refusal log: keep. The two wording lows fixed in a docs/comment-only commit.
2. DR-076: keep the fixed-hosts scan's sentence rule (a host inside a sentence is no destination) and leave `Agentic.app` counted as a host? Recommendation: yes to both (the miss is by design and tested; the false positive only fails closed).
3. The refusal log's bound: 10 lines a minute, the summary line included. Recommendation: accept.
4. DR-212 with the PEM size case: a PEM block over 16 KiB still streams its rest out unredacted past the bound, also when a prefix ends it early (a PGP block no longer does, rounds 1 and 2). Recommendation: give PEM the same overflow tail as PGP in a follow-up, after this answer.
5. L7: refusals not logged in the last minute before a shutdown are never counted (the summary comes only with a later refusal). Recommendation: accept as a known limit.
6. L4: `holds_secret` fires on any text with `-----BEGIN` and `PRIVATE KEY` anywhere (a certificate plus a comment), so such a config write is refused. Recommendation: keep (fails closed).
7. L6: case folding is ASCII only (a non-ASCII value's other-case form is not matched). Recommendation: accept; keys are ASCII.
8. L9: `without_host` matches the host as written; an IDN (punycode vs Unicode) or trailing-dot form in a cause's words is not verified. Recommendation: accept as a known limit.

Not verified: whether the reference-transaction hook (PR 207) lets the owner run `git worktree add --detach` in the main checkout; the owner check says to stop and paste what it prints if refused.

</intent-contract>

## Finishes

- finished 2026-12-18T22:00:10Z, source e65d1a8873e2
- finished 2026-12-18T22:06:31Z, source d45c9d3e0cd6
- finished 2026-12-18T22:29:13Z, source 268d91b6cc47
- finished 2026-12-18T23:12:05Z, source 15e4fd4de0cf
- finished 2026-12-19T04:10:23Z, source 2495689c112e
- finished 2026-12-20T12:42:04Z, source 6a396552f52f
