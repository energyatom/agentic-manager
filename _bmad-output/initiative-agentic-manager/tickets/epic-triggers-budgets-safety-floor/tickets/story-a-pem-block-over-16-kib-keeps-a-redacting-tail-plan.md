---
title: 'A PEM private-key block over 16 KiB keeps a base64-redacting tail in the stream redactor'
type: fix
ticket: '41'
created: '2026-12-19'
status: built
baseline_revision: 'fab4e50'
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
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-keys-never-leave-the-keychain-plan.md'
warnings: []
deferred: []
source_seal: e39256ee07943d18d029dd5ef0f81730f358425ad1fdc820d63c65e014d04aea
---

# Plan: story 4.41, the PEM stream tail past 16 KiB (DR-212, entry 41)

Owner, 2026-12-19 (answers to PR 225): "DR-212 becomes must-close before v0.1; build the PEM tail fix as a small story next." PR 225's question 4 recommended giving PEM the same overflow tail as its PGP fix. Entry 41 exists so the ticket tool and the plan gate find this plan (branch `story/4-41`; ids up to 40 are taken on main and by the open PRs). One crate's source (am-domain), its trust test in am-e2e. No migration, no config field (AD-15 untouched), no new crate, no API change.

## Intent

`StreamRedactor` (am-domain `redaction.rs`, story 2.5) holds a PEM private-key block line by line up to 16 KiB. Today:

- past that bound (held lines, or one held line still being written) the held part goes out as `[redacted]` and the rest of the block streams out as written (story 2.5's S3, pinned by `rule_12_stream::a_pem_block_past_the_16_kib_bound_ends`);
- a block ended early by a line that cannot be PEM body (a lone header, or a body behind a `cat -n`, `grep` file-name, diff `-` or `> ` prefix) gets a tail of 16 KiB in which base64 runs of 16+ characters are `[redacted]`; past 16 KiB the rest streams out.

After this story both paths enter the same tail, until the block's end line or 1 MiB (as story 4.27 gives a PGP armored key, PR 225): each line goes out with every run of 16 or more base64 characters `[redacted]`; a line over the 64 KiB cap inside the tail is redacted the same way; a new private-key header in the tail is still held as its own block (U1); past 1 MiB the stream goes on as written (bounded, as before).

## Design

All in `crates/am-domain/src/redaction.rs`, kept as small as possible because PR 225 edits the same lines:

1. `OVERFLOW_TAIL_BOUND = 1 MiB` (PR 225's name and value, so its merge resolves to one constant).
2. `block_lines`: an early end sets the tail as before; the tail ends at the end line or `OVERFLOW_TAIL_BOUND` (was `BLOCK_BOUND`).
3. `block_lines` past `BLOCK_BOUND` and `clear()` (a held line past the bound): set the tail (was: stream on).
4. `cap()`: inside a tail, the text sent out at the 64 KiB cap also goes through `redact_base64_runs`.
5. Doc comments on `StreamRedactor` and its `tail` field say so.

The tail stays `Option<usize>` on main; when PR 225 merges first, this story's rebase keeps PR 225's `(seen, bound)` tail and sets `OVERFLOW_TAIL_BOUND` for PEM as well, so every tail has the 1 MiB bound and `is_pgp_block` has no caller left (removed in the rebase).

Consequence (a question for the owner, in the PR body): a lone PEM header line (a `grep` printing only the header, say) now over-redacts base64 runs of 16+ characters (long hex hashes, base64 image lines, paths, words of 16+ letters) for 1 MiB after it, not 16 KiB, until an end line. It fails closed and is bounded; output with no header is unchanged. PR 225 already does the same for a lone PGP header.

## Tests first (`crates/am-e2e/tests/trust/rule_12_stream.rs`)

- Changed (owner's decision, not a weakening): `a_pem_block_past_the_16_kib_bound_ends` expected "the stream resumes after the bound" (200 base64 lines coming out as written); it now expects those lines as `[redacted]` (201 markers: the held block and each line) and the log line after them as written. Story 2.5's plan gets a dated note beside its S3 red-run line.
- New: `a_pem_body_over_16_kib_never_comes_out` (20, 40, 200 KiB, whole and 7-byte pieces); `a_prefixed_pem_body_over_16_kib_never_comes_out` (`cat -n`, `grep` file name, diff `-`, `> `, 40 KiB, 7-byte pieces); `two_pem_blocks_over_16_kib_back_to_back_never_come_out` (plain and `cat -n`, whole and pieces); `a_pem_block_over_16_kib_next_to_a_pgp_block_never_comes_out` (either order; asserts the PEM body only: the PGP body is DR-208's, PR 225); `the_end_line_inside_the_tail_ends_it` (plain and `cat -n`; 50 base64 lines after the end line come out as written); `a_pem_block_with_no_end_within_1_mib_is_bounded` (no body line within 16 KiB + 1 MiB; lines 4 KiB past that come out as written).

## Red run

2026-12-19, worktree `pemtail`, `CARGO_TARGET_DIR=~/cargo-target/pemtail`, before any source change: `cargo nextest run -p am-e2e --test rule_12_stream --no-fail-fast`. Each new or changed test fails on its own assertion (the file compiles); the 14 others pass.

```
FAIL am-e2e::rule_12_stream a_pem_block_past_the_16_kib_bound_ends
  panicked at crates/am-e2e/tests/trust/rule_12_stream.rs:371:5:
  past the bound, base64 runs stay redacted (story 4.41)
FAIL am-e2e::rule_12_stream a_pem_body_over_16_kib_never_comes_out
  panicked at crates/am-e2e/tests/trust/rule_12_stream.rs:752:13:
  20 KiB in pieces of 7: a piece of the body came out
FAIL am-e2e::rule_12_stream a_prefixed_pem_body_over_16_kib_never_comes_out
  panicked at crates/am-e2e/tests/trust/rule_12_stream.rs:781:9:
  cat -n: a piece of the body came out
FAIL am-e2e::rule_12_stream two_pem_blocks_over_16_kib_back_to_back_never_come_out
  panicked at crates/am-e2e/tests/trust/rule_12_stream.rs:803:13:
  plain, pieces of 7: a body came out
FAIL am-e2e::rule_12_stream a_pem_block_over_16_kib_next_to_a_pgp_block_never_comes_out
  panicked at crates/am-e2e/tests/trust/rule_12_stream.rs:829:9:
  PEM then PGP: a piece of the PEM body came out
FAIL am-e2e::rule_12_stream the_end_line_inside_the_tail_ends_it
  panicked at crates/am-e2e/tests/trust/rule_12_stream.rs:848:9:
  plain: a piece of the body came out
FAIL am-e2e::rule_12_stream a_pem_block_with_no_end_within_1_mib_is_bounded
  panicked at crates/am-e2e/tests/trust/rule_12_stream.rs:893:5:
  a body line within 16 KiB + 1 MiB came out
Summary [0.828s] 21 tests run: 14 passed, 7 failed, 0 skipped
```

The line numbers above are from the red run; `cargo fmt` reflow and later edits moved the assertions in the committed file (review round 1, L4).

## Review round 1 (Opus, read-only, head 04fbaeb): lows only

- L1 (also on main): `cap()` sends out a one-line key (escaped JSON) longer than 64 KiB redacted only up to the cut and never sets the tail, so the rest leaks. Fix: when what the cap sends out holds a private-key header with no end line, start the tail. Test first.
- L2: tail text sent out through `cap()` did not count towards `seen`, so one very long line kept the tail past 1 MiB (fails closed). Fix: add `cut` to `seen` and end the tail past 1 MiB.
- L3: stale comment in `a_held_unfinished_pem_block_past_the_cap_goes_out_redacted`, reworded to the 1 MiB tail.
- L4: the red-run line numbers above moved (note added).
- L5: PR 228 still open, so the DR-212 row is unchanged beyond its Target.
- Merged origin/main (e1744cd, #223) with `git merge --no-commit` first: no conflicts; tickets.toml took entry 39 beside 41; no migration on this branch.

### Red run of review round 1

2026-12-19, after the merge of origin/main, before any source change: `cargo nextest run -p am-e2e --test rule_12_stream --no-fail-fast`.

```
FAIL am-e2e::rule_12_stream a_one_line_escaped_key_over_the_64_kib_cap_never_comes_out
  panicked at crates/am-e2e/tests/trust/rule_12_stream.rs:951:5:
  a piece of the key came out
Summary [0.882s] 22 tests run: 21 passed, 1 failed, 0 skipped
```

## Owner answers on PR 229 (2026-12-19)

1. Fix the `+`/`/`/`=` cut: while the tail is on, `cap()`'s kept-back trailing run also takes `+`, `/` and `=`, so the cut never falls just after one of them with a short piece of a body line before it sent out in the clear. Test first.
2. The over-redaction when an END line falls inside a cap: accepted, no change.
3. Question 3 (past 16 KiB + 1 MiB the stream goes on as written): accepted as built.
- Merged origin/main (bd23b4b, PR 228) with `git merge --no-commit` first. The DR-212 register row conflicted. It was resolved by hand with Edit: PR 228's note is kept, with "built as story 4.41", Target 4.41 and Must close yes.

### Red run of the owner's answer 1

2026-12-19, after the merge, before any source change: `cargo nextest run -p am-e2e --test rule_12_stream --no-fail-fast`.

```
FAIL am-e2e::rule_12_stream a_one_line_key_cut_after_a_plus_or_slash_at_the_cap_never_comes_out
  panicked at crates/am-e2e/tests/trust/rule_12_stream.rs:994:9:
  c25pem+/: a piece of the key came out
Summary [0.889s] 23 tests run: 22 passed, 1 failed, 0 skipped
```

## Verification

- `cargo nextest run -p am-e2e --test rule_12_stream` green; the other rule_12 tests and am-domain, am-app (its logging sink uses the stream) green.
- `just check` runs in git's pre-commit.

## Merge order and overlaps

- PR 225 (story 4.27) edits the same lines of `redaction.rs`. Recommended: merge PR 225 first, then rebase this branch (keep PR 225's `(seen, bound)` tail, give every tail `OVERFLOW_TAIL_BOUND`, drop `is_pgp_block`, and add the PGP-body assertion to the PEM-next-to-PGP test).
- PR 228 (docs/register-2026-12-19) edits DR-212's register row (note and Target `unassigned`); this story sets the Target to 4.41. Recommended: merge PR 228 first; this branch then takes its note and keeps Target 4.41.

## Implementation notes

- Built as designed (items 1 to 5); `redaction.rs` +34/-9 lines, comments included.
- Test fix after the red run: the changed 2.5 test first counted 201 markers in the whole output; the body lines pushed after the 16 KiB bound are tail lines too (217 in all). It now checks the text after the 200 lines were pushed: exactly 200 `[redacted]` lines, then the log line as written. Same intent, exact.
- Green: `cargo nextest run -p am-domain -p am-app -p am-e2e -E 'package(am-domain) | package(am-app) | binary(/^rule_12/)'`: 1034 passed, 1 skipped.
- Not run here: the full workspace `just check` runs in git's pre-commit; CI runs both jobs on the PR.
- Review round 1 fixes (L1, L2 in `cap()`; doc comment on `StreamRedactor`): green on the same filter, 1045 passed, 1 skipped; fmt and clippy `-D warnings` clean on am-domain and am-e2e.
- Owner answer 1 (`cap()` keeps `+`, `/`, `=` in the trailing run while the tail is on): green on the same filter, 1046 passed, 1 skipped; fmt and clippy clean.
- 2026-12-20, merge with PR 225 (story 4.27, main ba34eab), as planned under "Merge order and overlaps". This commit is that merge (`git merge --no-commit origin/main`), with conflicts in `redaction.rs` and the DR-212 register row resolved by hand with Edit. It keeps PR 225's `(seen, bound)` tail, and every tail (PEM or PGP, early end or past the bound) gets `OVERFLOW_TAIL_BOUND`. `is_pgp_block` had no caller left and was removed. PR 225's `cap()` check `bound == OVERFLOW_TAIL_BOUND` was always true, so it became `tail.is_some()`. PR 225's struct and field docs now describe the one 1 MiB tail. This story's L1, L2 and `+`/`/`/`=` changes to `cap()` were re-applied on top. The PEM-beside-PGP test now also checks the PGP body (a key shape on main since PR 225). The red run is unchanged: no new test beyond that added check.

## Finishes

- finished 2026-12-19T04:39:23Z, source 9ab6fdb795e2
- finished 2026-12-19T04:59:43Z, source c683556cf039
- finished 2026-12-19T05:27:14Z, source 6062e35a0a60
- finished 2026-12-20T13:37:41Z, source e39256ee0794
