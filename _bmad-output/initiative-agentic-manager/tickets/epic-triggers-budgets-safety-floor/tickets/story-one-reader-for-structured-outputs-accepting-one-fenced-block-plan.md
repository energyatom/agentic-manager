---
title: 'One reader for structured outputs, accepting one fenced block'
type: feature
ticket: 24
created: '2026-12-08'
status: built
baseline_revision: 'edefdc57c64b8cc5a46f74003cb9aee038d164c8'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick, quick]
review_loop_iteration: 1
followup_review_recommended: false
context:
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
warnings: [oversized]
deferred: []
---

<intent-contract>

## Intent

**Problem:** In golden-local run `01a2515e-426b-71c8-9b99-cea437c02f4e`, Ollama `gemma4:12b` as F1's AI reviewer wrapped every verdict in a Markdown fence (```` ```json ````, the object, ```` ``` ````) and each was recorded `unclear` / `shape`, repairs included, because each JSON-reading path in am-engine accepts only a bare value.

**Approach:** One pure reader, `am_engine::structured::read`, that every schema-validated model output path calls before any parse (AD-36 amended 2026-12-07, AD-42): it accepts the bare value (returned unchanged) or exactly one fenced block (the text between the fence lines, whitespace-trimmed) and refuses everything else, which each caller words exactly as today. A `cargo xtask check-deps` call-site rule keeps every JSON parse in am-engine at a listed site, with reply sites calling the reader.

## Boundaries & Constraints

**Always:** Whitespace is only SP, HT, LF, CR on every reader path (`schema::check` and the loop-back reader stop trimming other Unicode spaces). Each fence line may end with one CR. The reader runs after the existing size, stop and tool-call checks. A stored or passed-on schema-checked output (step journal output, review step output, hand-off, loop-back, next step's input) is the reader's returned text; bare JSON is stored exactly as written, whitespace included (as today). Taint and type unchanged. Repair unchanged: one repair; an AI verdict still unclear after it counts as a return against `max_returns`, never an approve. Tests first, red run logged before any `src/` edit.

**Never:** Extract JSON from prose, search for a brace, edit, repair or re-serialise JSON; accept `JSON`, `yaml` or any other tag; route tool-call arguments through the reader (they stay strict); add department nouns in crates/; change a step with no output schema (its final message is kept as it is); new dependencies.

## I/O & Edge-Case Matrix

| Scenario | Input | Reader result | Caller words when refused |
|---|---|---|---|
| Bare | `  {"a":1}\n` | `Ok` the text unchanged | parse decides as today |
| Fenced | ```` ```json\n{..}\n``` ```` (gemma's reply) | `Ok` `{..}` | — |
| Untagged / CRLF | ```` ```\n{..}\n``` ````, each fence line ending `\r\n` | `Ok` `{..}` | — |
| Backticks in a string | fenced `{"n":"a ```x``` b"}` | `Ok`, kept as content | — |
| Text before / after | `Sure:\n```json…` / `…```\nThanks` | bare path, parse fails / closing line not exact | verdict `shape`; schema "its final message is not JSON"; loop-back "…its final message is not JSON" |
| Two blocks | two fenced blocks | refused (fence inside) | as above |
| Tag `yaml`, `JSON`, `json `, ```` ``` json ```` | | refused | as above |
| Unclosed, empty, fence line inside, leading BOM, prose with an object | | refused | as above |

</intent-contract>

## Code Map

- `crates/am-engine/src/structured.rs` (new) -- `pub fn read(text: &str) -> Result<String, Refused>`; pure, no serde. Trim the four whitespace chars; if the trimmed text does not start with ```` ``` ```` return `Ok(text.to_string())` (bare, unchanged); else split on `\n`: first line (one trailing `\r` stripped) exactly ```` ``` ```` or ```` ```json ````; last line (one `\r` stripped) exactly ```` ``` ````; at least one line between; no middle line that, after leading SP/HT, starts with ```` ``` ````; content = bytes between the opening line's LF and the closing line's start, trimmed of the four chars, non-empty. `Refused` is an enum of reasons (opening, closing, inside, empty); callers ignore it.
- `crates/am-engine/src/lib.rs` -- `pub mod structured;`.
- `crates/am-engine/src/schema.rs` -- `check(compiled, message) -> Result<String, Vec<Finding>>`: reader first (refusal = "its final message is not JSON"), then parse after trimming the four chars; returns the reader's text. New `check_arguments(compiled, args) -> Result<(), Vec<Finding>>` for tool-call arguments (strict, today's behaviour). Update the module doc ("Nothing is repaired here").
- `crates/am-engine/src/verdict.rs` `read_clear` -- after the size check: `structured::read` (refused → `Unclear::Shape`), then today's checks on the returned text trimmed of the four chars. Module doc rule 2 updated.
- `crates/am-engine/src/run.rs` -- the final-message check (~line 3105): on `Ok(json)` set `out.text = json` before `end_turn`; keep the original reply in the repair parts on `Err`. `reasons_in` (~1768) reads through `structured::read`, trims the four chars, and returns the reasons (round-2 review: it no longer returns the read text, which no caller used); `end_turn` (~4365) takes the reasons from `reasons_in` and stores the attempt's final message as it stands (the reader's text only when the schema check already set it; review fix 2026-12-08). `schema_findings` (~3308) uses `check(..).err()`.
- `crates/am-engine/src/review.rs` (~722) -- on `Reading::Clear`, commit the reader's text (`structured::read(&out.text)`) as the review output; unclear replies keep the raw text.
- `crates/am-engine/src/probe.rs` -- `judge_schema_output` uses `schema::check`; `judge_tool_call` uses `schema::check_arguments`; `checked` split so the probe's own schema constant parse stands in a named fn.
- `xtask/src/deps.rs` -- new `structured_findings(name, code, tests)` in `call_site_findings`: in `crates/am-engine/src/` shipped code, every `from_str` / `from_slice` / `from_reader` token, and `parse::<…>` whose type names `Value`, stands inside a listed `(file, fn)` site; reply sites (`schema.rs check`, `verdict.rs read_clear`, `run.rs reasons_in`) must name `structured::read(` in their body; other sites (`schema.rs check_arguments`, `probe.rs judge_tool_call` and the probe-schema fn, `resume.rs calls_in`, `toolgate.rs binding` and `document_binding`, `scheduler.rs next_after`) are not reply text. `use serde_json as …` and a `serde_json::*` glob in am-engine fail too. Reuse `token_offsets`, `fn_body`, `line_at`, `test_ranges`, `in_ranges`.
- Existing tests whose expectation this story reverses (owner decision): `crates/am-engine/tests/verdict_grammar.rs` G5 (fenced approve listed as unclear; `` ```json {APPROVE}``` `` stays unclear) and the G12 corpus entry; `crates/am-engine/tests/schema_check.rs` `not_json_is_worded` fenced row. Change them to the new rule in the red phase.

## Tasks & Acceptance

**Execution:**
- [x] `fixtures/structured-output/gemma_fenced_verdict.txt` -- done: reply of call `01a25168-e726-71a4-a72f-373a3ab877d4` (report.review attempt 2), bytes verbatim, no trailing newline.
- [x] `crates/am-engine/tests/structured_reader.rs` (new, register nothing: am-engine tests are auto) -- the matrix above on `structured::read`: accepted forms, each refusal, returned text exact, bare unchanged.
- [x] `crates/am-engine/tests/verdict_grammar.rs`, `schema_check.rs`, `probe.rs` -- fixture reads as a clear return with its note (and untagged form); fenced passes `check`; refusals keep today's codes/words; fenced probe schema part passes; tool arguments in a fence still fail.
- [x] `crates/am-e2e/tests/engine/structured_output.rs` (new, `[[test]]` in am-e2e Cargo.toml) -- on FakeLlm: fenced final message passes its schema and the journal output, the hand-off/next step's input hold the JSON without fence; fenced loop-back reasons loop back; fenced verdict (the fixture) is a return with its note; each refusal gets exactly one repair and stays refused; an unclear verdict after repair counts as a return against `max_returns`, never approve; bare unchanged.
- [x] `crates/am-e2e/tests/trust/taint_structured_output.rs` (new, registered) -- a fenced reply from a tainted step yields output still tainted (journal taint, `UntrustedData` fence for its reader, reader step tainted).
- [x] `xtask/tests/check_deps_structured.rs` (new) -- base tree passes; a planted second parse site in `review.rs` / `run.rs`, a reply site without `structured::read`, a `parse::<serde_json::Value>` and a `serde_json` alias each fail naming file:line.
- [x] `src` changes per the Code Map, only after the red run is logged.

**Acceptance Criteria:**
- Given gemma's recorded reply as an AI review reply, when the review runs, then the verdict is a clear return with the reply's note, where at baseline it is `unclear`/`shape`.
- Given a planted JSON parse of reply text in am-engine outside the reader, when `cargo xtask check-deps` runs, then it fails naming the file and line.
- Given the whole change, when `just check` and `just golden` run, then both pass with the golden snapshot unchanged.

## Implementation Notes

### Red run (tester, 2026-12-08; baseline `edefdc5`, no `src/` file touched)

(The test files were run through `rustfmt` after these runs, so the line numbers below may have moved by a few lines.)

Tests written: `crates/am-engine/tests/structured_reader.rs` (new), `crates/am-engine/tests/{verdict_grammar,schema_check,probe}.rs` (G5 rewritten plus `one_fenced_block_reads_as_its_verdict`, `gemmas_fenced_verdict_reads_as_a_return_with_its_note`, `refused_fenced_forms_keep_todays_codes`; G12 corpus entry now `` ```json {"verdict":"approve"}``` ``; schema `not_json_is_worded` fenced row replaced by the refused forms, `worded` matches `Ok(_)`, five new tests; probe three new tests), `crates/am-e2e/tests/engine/structured_output.rs` and `crates/am-e2e/tests/trust/taint_structured_output.rs` (new, both `[[test]]` in am-e2e Cargo.toml), `xtask/tests/check_deps_structured.rs` (new). Also rewritten: `crates/am-e2e/tests/engine/review_gate.rs` `unclear_cases` "fenced approve" now `` ```JSON `` (the old LF-fenced approve becomes a clear approve under this story; still `shape` at baseline and after).

1. `cargo nextest run -p am-engine --test structured_reader --test verdict_grammar --test schema_check --test probe` -- does not compile:
   ```
   error[E0432]: unresolved import `am_engine::structured`
     --> crates/am-engine/tests/structured_reader.rs:23:16
   error[E0432]: unresolved import `am_engine::schema::check_arguments`
     --> crates/am-engine/tests/schema_check.rs:34:32
   error[E0308]: mismatched types --> crates/am-engine/tests/schema_check.rs:400:13
       expected `Result<(), Vec<Finding>>`, found `Result<String, _>`   (check returns the reader's text)
   ```
2. `cargo nextest run -p am-engine --test verdict_grammar --test probe --no-fail-fast` -- 39 run, 35 passed, 4 failed:
   `verdict_grammar gemmas_fenced_verdict_reads_as_a_return_with_its_note` (verdict_grammar.rs:473, left `None` / right `Some((<fixture note>, None))`), `verdict_grammar one_fenced_block_reads_as_its_verdict` (:432), `verdict_grammar refused_fenced_forms_keep_todays_codes` (:86, fenced non-JSON reads `shape`, want `json`), `probe a_fenced_schema_reply_passes` (probe.rs:241).
3. `cargo nextest run -p xtask --test check_deps_structured --no-fail-fast` -- 7 run, 1 passed (`the_listed_parse_sites_pass`), 6 failed: `a_reply_site_without_the_reader_fails`, `a_parse_in_the_review_driver_fails`, `a_serde_json_alias_or_glob_fails`, `a_second_parse_site_in_run_rs_fails`, `a_parse_turbofish_of_value_fails` (each at check_deps_structured.rs:126, "must fail": check-deps passes the planted tree), `the_shipped_tree_passes_and_its_reply_sites_call_the_reader` (:157, `crates/am-engine/src/structured.rs` missing).
4. `cargo nextest run -p am-e2e --test structured_output --test taint_structured_output --test review_gate --test schema_repair --test handoff_loop_back --no-fail-fast` -- 54 run, 44 passed, 10 failed:
   - `structured_output a_fenced_final_message_passes_and_is_stored_and_handed_on_without_the_fence` (:133) `status: "failed", reason: "step `write` failed: its final message does not match the output schema `line`, and the one repair did not fix it: its final message is not JSON"`
   - `structured_output fenced_loop_back_reasons_loop_back` (:215) `reason: "step `check` failed: it declares `loop_back`, …; its final message is not JSON"`
   - `structured_output a_fenced_reasons_object_with_a_schema_loops_back` (:255), `a_fenced_repair_reply_reads_clear` (:482, `unclear` vs `return`), `an_untagged_or_crlf_fenced_verdict_reads_the_same` (:403), `each_refused_form_gets_one_repair_and_stays_refused` (:338, refused then fenced repair: `failed` vs `succeeded`)
   - `structured_output gemmas_fenced_verdict_is_a_return_with_its_note` (:366) `status: "failed", reason: "step `draft` failed: The review of step draft returned it too often"` (each fenced verdict unclear/shape, as in golden-local run `01a2515e-…`)
   - `taint_structured_output a_fenced_reply_from_a_tainted_step_stays_tainted` (:49), `a_fenced_reply_from_a_clean_step_stays_clean` (:88), `fenced_reasons_from_a_tainted_step_reach_the_target_fenced` (:115)
   - Pass at baseline by design (today's behaviour kept): `a_bare_message_is_unchanged`, `a_step_with_no_schema_keeps_its_message_as_it_is`, `a_refused_loop_back_reply_fails_in_todays_words`, `a_refused_fenced_verdict_is_repaired_once_then_counts_as_a_return`, and all of `review_gate`, `schema_repair`, `handoff_loop_back`.

### Green run (coder, 2026-12-08)

`src` changed per the Code Map (`structured.rs` new; `lib.rs`, `schema.rs`, `verdict.rs`, `run.rs`, `review.rs`, `probe.rs` (probe-schema fn named `probe_schema`), `xtask/src/deps.rs` `structured_findings`). No test weakened; two mechanical test edits: one clippy `useless_format` fix in `verdict_grammar.rs` (same string), and the fixture rename below. All five Verification commands pass: am-engine 70/70, am-e2e 54/54, xtask 13/13, `just golden` 17/17 with the snapshot unchanged, `just check` green (3301 tests).

## Plan Change Log

- 2026-12-08 (coder): the fixture is `fixtures/structured-output/gemma_fenced_verdict.txt`, not `gemma-fenced-verdict.txt`. `cargo xtask denylist` derives a department term from every kebab-case file stem under `fixtures/` (AD-23), so the hyphenated name failed `just check` wherever a test under `crates/` named its path. Underscore stems are the fixtures' existing convention for non-id files; bytes unchanged.
- 2026-12-08 (coder, review fix): a loop-back step with no output schema keeps its final message as written (AD-36's no-schema sentence, the Never list); `end_turn` no longer stores the reader's text, so `structured_output.rs` `fenced_loop_back_reasons_loop_back` and `taint_structured_output.rs` `fenced_reasons_from_a_tainted_step_reach_the_target_fenced` now expect the fenced original as stored output (every reasons, taint and fence assertion kept). Also: the reader's fence-inside check trims all four whitespace characters (a middle line `\r```` ` is refused, new `structured_reader.rs` test); check-deps also flags `Deserializer`, `StreamDeserializer`, `from_string`, `deserialize` and `serde_json::{self as …}` (two new planted cases).

- 2026-12-08 (manager, round-2 fix): `reasons_in` returns `Vec<String>` again; the read text it also returned was unused by both callers after the round-1 fix. `xtask/src/deps.rs` `STRUCTURED_SITES` doc now says a listed non-reply fn must never take reply text.

## Review Triage Log

### 2026-12-08 — Review pass (round 1, Opus, quick lens with a security focus)
- verdicts: 7 findings — high 0, medium 2, low 3, false 0, maybe-false 0 (2 rejected)
- findings:
  - `[medium]` `[patch]` run.rs end_turn stores the reader's text for a loop-back step with no output schema, against AD-36's no-schema sentence and the plan's Never list — sent to the implementer: drop the assignment, keep the fenced original for no-schema steps, fix the two pinned tests and the Design Note (fix in progress at hand-back).
  - `[low]` `[patch]` structured.rs fence-inside check trims only SP/HT, so a middle line "\r```" passes the reader (parse still fails, no approve; reason code differs) — sent: trim WHITESPACE, add a reader test (in progress).
  - `[medium]` `[patch]` check-deps misses RawValue::from_string, Deserializer, StreamDeserializer, deserialize, and `serde_json::{self as ..}` — sent: add the tokens and the rename form, one planted test each (in progress).
  - `[low]` `[reject]` `.parse()` without a turbofish into Value is not seen — the type is inferred and no syntactic rule can tell it; flagging every `.parse` would list seven timestamp sites; the AD asks for the rule "in the form the story finds checkable".
  - `[low]` `[reject]` an alias of Value (`use serde_json::Value as J`) defeats the turbofish match — deliberate evasion, unlikely in everyday code; fix adds alias tracking.
  - `[low]` `[reject]` reply-site check sees only the text `structured::read(`, not that its result is used or which module it names — deliberate evasion; unit and e2e tests prove each site's behaviour.
  - `[low]` `[reject]` indented opening fence and trailing SP/HT after the closing fence are accepted while an indented closing line is refused — AD-36 allows whitespace before the opening line and after the closing one; content must still parse, so nothing unsafe is accepted.

### 2026-12-08 — Review pass (round 2, Opus, security lens; last round)
- verdicts: 3 findings — high 0, medium 0, low 3. Checked: no refused or fenced reply becomes an approve it should not (size check first, every refusal `Shape`, unclear after the one repair commits `Unclear` and counts against `max_returns`); every reply-text parse in am-engine (final message incl. the timed-out and repair paths, loop-back reasons, verdict, probe output) goes through `structured::read`, tool arguments stay strict; no taint laundering (`out.text` swap keeps `carry`/`row.taint`, loop-back input keeps `producer.taint`); reader has no panic or slice-boundary path.
- findings:
  - `[low]` `[patch]` run.rs `reasons_in` returned a `(String, Vec)` whose text both callers dropped — fixed: returns `Vec<String>`.
  - `[low]` `[patch]` deps.rs non-reply sites are trusted by name — fixed with a doc line on `STRUCTURED_SITES`; same class as round 1's rejected evasion cases, left as is otherwise.
  - `[low]` `[defer-none]` schema.rs `check_arguments` keeps Unicode `.trim()` — by design (tool arguments strict, today's behaviour, per the Code Map); no change.

## Design Notes

- Bare form returns the text unchanged, not trimmed: `schema_repair.rs` row 16 pins that a matching bare message is stored "as written (its whitespace too)", and the ticket says bare JSON is unchanged on every path. Downstream parsers trim the four chars as before.
- Reader refusal maps to today's words: verdict `Shape` (every refused form was `shape` at baseline), schema "its final message is not JSON", loop-back "…; its final message is not JSON". A fenced block whose content is not JSON reaches the parser and gets the parser's words (`json`, "not JSON"), as a bare one does.
- A loop-back step with no output schema keeps its final message as written; its reasons are read through the reader. With a schema, the stored output is the reader's text (the schema check sets it). Reason: AD-36's sentence "A step with no output schema keeps its final message as it is" and this plan's Never list (review fix, 2026-12-08).
- A line inside the block starting with ```` ``` ```` can never be valid JSON (a JSON string holds no raw LF), so refusing it costs no valid reply; backticks inside a one-line string are content.
- The reader is called twice on a passing review (inside `verdict::read`, then in `review.rs` for the stored text); it is pure, so both see the same result. Changing `Reading` would churn every grammar test.

## Verification

**Commands:**
- `cargo nextest run -p am-engine --test structured_reader --test verdict_grammar --test schema_check --test probe` -- pass
- `cargo nextest run -p am-e2e --test structured_output --test taint_structured_output --test schema_repair --test review_gate --test handoff_loop_back` -- pass
- `cargo nextest run -p xtask --test check_deps_structured --test check_deps_review` -- pass
- `just golden` -- pass, snapshot unchanged
- `just check` -- green
