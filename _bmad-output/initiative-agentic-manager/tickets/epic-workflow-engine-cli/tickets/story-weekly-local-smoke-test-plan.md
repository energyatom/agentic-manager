---
title: 'Weekly local smoke test'
type: feature
ticket: '3.26'
created: '2026-12-01'
status: built
baseline_revision: 'cab52b0a2ab6eba32e9bd91018b91aebb16ec883'
route: full
route_source: auto
risk: medium
review: quick
review_source: ''
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
warnings: []
deferred: []
---

<intent-contract>

## Intent

**Problem:** Tests never touch a real model, so nothing shows that the shipped binary still works against a real local server. DR-234 (a thinking model repeats its answer, 2 of 40 on `qwen3.5:4b`) cannot be settled because the raw stream is never kept.

**Approach:** `just smoke-local` runs the built `agentic` binary's new `smoke-local` subcommand: it makes (first run) or reuses one smoke project outside the repository, checks that Ollama or LM Studio answers on loopback, runs a fixture workflow (one step, one gate, one `table_write`) in a real terminal, prints the owner's checklist and the Keychain entry to delete. A developer-only environment variable, read only by that subcommand, saves the raw stream of an odd local reply.

## Boundaries & Constraints

**Always:**
- The subcommand drives the existing `run` and `gate` entry points in-process with the same checks (terminal gate, Places, wired providers). It adds no provider path, host or egress route; calls go through `am-net` to the reserved local Accounts only (`local-ollama`, `local-lmstudio`; AD-12).
- Smoke project: fixed `project_id` (a constant UUIDv7 text, `SMOKE_PROJECT_ID`), made by copying `fixtures/projects/smoke-local/` to `<app support>/agentic-manager-smoke/project/` and writing that id into the copy's `company.yaml` (the fixture itself carries none; `validate --template` refuses one). Reused when present; never overwritten or deleted by the command.
- Needs no key and stores none: the command never opens `am-secrets`. Once 9.10 lands the first writer open creates `backup-key:<smoke id>` (service `agentic-manager`, label per 9.10); the checklist names it and how to delete it, and says the next run then makes a new one.
- Raw stream: off unless `AGENTIC_SMOKE_RAW_STREAM=1`; honoured only inside `smoke-local` (the variable is read in `smoke.rs` alone and passed down as a typed `RawStreamSink`; `agentic run` and `serve` never read it); only for the reserved local Accounts; only when the project id is `SMOKE_PROJECT_ID`.
- The raw file holds response bytes only (never request headers, bodies or any secret), is `UntrustedData` (marked at rest: first line a JSON header with `"untrusted": true`, and the `.untrusted` file suffix), is created 0600 in a 0700 folder, is never read back by any code, and is not exported or synced.

**Never:**
- No CI workflow calls `smoke-local` or sets the variable; no UI, no API route, no config field, no hidden flag on `run`.
- No fix to thinking-tag handling in `openai_compat.rs` (DR-234: fix only after the file confirms a leak).
- No keychain read or write, no new dependency, no new host, no change to any AD.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| First run | Ollama up with a tool-capable model, no smoke project | Project made from the fixture with the fixed id; run starts; gate asked on the terminal; checklist printed | none |
| Second run | Smoke project exists | Same id and runtime folder reused; a second start while one is active queues (3.8) | none |
| No server | Neither port answers | Exit 1, words naming what to start (Ollama or LM Studio with a tool-capable model); nothing sent beyond 127.0.0.1; project not made | exit 1 |
| No tool-capable model | Server up, no model with tools | Refuses naming the models seen and what to load | exit 1 |
| Not a terminal | stdin or stdout piped | Refused by the existing owner gate before anything is made | exit 2 |
| `CI` set | env `CI` non-empty | Refuses: "never run in CI" | exit 2 |
| Raw option off | odd reply | Nothing saved | none |
| Raw option on, odd local reply | stray `<think>`/`</think>` in content, repeated answer, or empty answer | one `0600` file under the run's runtime folder (`RuntimeLayout::raw_streams()`), path printed | write failure is a warning; the run is unaffected |
| Raw option on, odd reply, keyed Account | non-reserved Account | nothing saved | none |
| Raw option on, other project | project id differs | nothing saved | none |

</intent-contract>

## Code Map

- `crates/am-app/src/smoke.rs` (new) -- `pub async fn smoke_local(ctx: SmokeContext, out, err) -> i32`; `SMOKE_PROJECT_ID`; `prepare_project`; `preflight` (local discovery through `am_providers::local::discover` on an injected `EgressClient`); calls `run::run` then `gate::gate`; prints checklist.
- `crates/am-app/src/cli.rs` -- dispatch `smoke-local`; USAGE line.
- `crates/am-app/src/run.rs`, `crates/am-app/src/providers.rs` -- `RunContext` gains `raw_stream: Option<Arc<dyn RawStreamSink>>` (None everywhere but the smoke path); `wired_providers` hands it to the OpenAI-compatible provider only for reserved local Accounts.
- `crates/am-domain/src/runtime.rs` -- `RuntimeLayout::raw_streams()` (AD-32 only source of runtime paths); `RawStreamSink` port next to `LlmProvider` (`fn odd(&self, account, run_id, step_id, bytes)`).
- `crates/am-providers/src/openai_compat.rs` -- buffer the response SSE body per call (cap 1 MiB); at end, if `looks_odd` (stray think tag in content or reasoning, answer repeated 2+ times, empty answer) and a sink is set, call it. No change to parsing.
- `crates/am-app/src/raw_stream.rs` (new) -- `FileRawStream` (the only code that writes the file): 0700 dir, 0600 file via `OpenOptions::mode`, header line, `<run>-<step>-<n>.raw.untrusted`.
- `fixtures/projects/smoke-local/` (new) -- `company.yaml` (default model `local-ollama` / `qwen3.5:4b`), one seat with Tables capability, table `smoke-notes`, workflow `smoke`: step `note` (`table:`), step `confirm` (`gate: review`), after `note`'s `table_write`.
- `justfile` -- `smoke-local` recipe (builds `agentic`, runs `agentic smoke-local`; help comment holds the checklist); `validate` loop gains the fixture.
- `docs/smoke-log.md` (new) -- checklist, Keychain entry text, line format, first dated line (owner step).
- `docs/deferred-register.md` -- DR-234 note only if the file confirms or clears it (owner step, not this build); DR-170 unchanged until 9.10.
- Read only: `crates/am-app/tests/run_rows.rs` (in-process pattern), `gate_tty.rs`, `crates/am-testkit` (`FakeLlm`, `FakeTerminal`, `FakeSecretStore`), `.github/workflows/ci.yml`.

## Tasks & Acceptance

**Execution:**
- [ ] `crates/am-app/tests/smoke_local.rs`, `crates/am-providers/tests/raw_stream.rs`, `crates/am-e2e/tests/trust/rule_smoke_local.rs` -- write first from the ticket and the matrix; log the red run before any `src/` change -- tests-first gate.
- [ ] `fixtures/projects/smoke-local/**` -- fixture; `just validate` passes on it.
- [ ] `crates/am-domain/src/runtime.rs` -- `raw_streams()` and `RawStreamSink`.
- [ ] `crates/am-providers/src/openai_compat.rs` -- odd-reply detection and sink call.
- [ ] `crates/am-app/src/{raw_stream,smoke,cli,run,providers}.rs` -- subcommand, sink wiring, refusals in words.
- [ ] `justfile`, `docs/smoke-log.md` -- recipe, checklist, format.

**Acceptance Criteria:**
- Given the smoke fixture and `FakeLlm`, when `smoke_local` runs in-process (FakeTerminal answering the gate), then the run succeeds with one `table_write` row and history, in `just check`.
- Given two runs, when each finishes, then both used `SMOKE_PROJECT_ID` and the same runtime folder.
- Given no server answers, when `just smoke-local` runs in a terminal, then it exits 1 naming Ollama and LM Studio, with zero requests beyond 127.0.0.1 and no keychain read.
- Given `AGENTIC_SMOKE_RAW_STREAM` unset, when a fake stream has a stray `</think>`, then no file exists; given it set on a local Account, then one file exists at the `RuntimeLayout` path, mode 0600, header `untrusted: true`, containing no secret canary placed in the request headers.
- Given the same stream through a keyed or non-smoke project, then nothing is saved.
- Given the repo, then a scan finds no workflow naming `smoke-local` or the variable, no code reading `raw_streams()` outside `raw_stream.rs`, and the variable named only in `smoke.rs` and `docs/smoke-log.md`.

## Implementation Notes

### Red run (tester, 2026-12-01)

Tests written before any `src/` change: `crates/am-app/tests/smoke_local.rs` (807 lines, 18 tests: the matrix rows first run, second run, queued second start, no server, no tool-capable model, not a terminal, `CI`, raw option off/on, odd and clean replies, empty answer, other project, non-reserved Account; the file writer; the binary's dispatch), `crates/am-providers/tests/raw_stream.rs` (275 lines, 9 tests: stray tag in content and reasoning, repeated answer, empty answer, clean replies, parsing unchanged, response bytes only, 1 MiB cap), `crates/am-e2e/tests/trust/rule_smoke_local.rs` (216 lines, 8 tests, target added to `crates/am-e2e/Cargo.toml`), and the fixture `fixtures/projects/smoke-local/` (validates, exit 0). API fixed by the tests is in each file's header. Note for the build: adding `raw_stream` to `RunContext` breaks every existing struct-literal `RunContext` in `crates/am-app/tests/` (and `GateContext` users that build one); each needs `raw_stream: None` (rewriting them is part of the build, not of this red run).

Commands and output:

```
$ CARGO_TARGET_DIR=/Users/hiteshmamgain/cargo-target/agentic-manager cargo nextest run -p am-app --test smoke_local
error[E0432]: unresolved import `am_app::smoke`
  --> crates/am-app/tests/smoke_local.rs:49:13
error[E0432]: unresolved import `am_domain::RawStreamSink`
  --> crates/am-app/tests/smoke_local.rs:54:16
error[E0433]: cannot find `raw_stream` in `am_app`
   --> crates/am-app/tests/smoke_local.rs:733:24
error: could not compile `am-app` (test "smoke_local") due to 4 previous errors

$ cargo nextest run -p am-providers --test raw_stream
error[E0432]: unresolved import `am_domain::RawStreamSink`
  --> crates/am-providers/tests/raw_stream.rs:30:47
error: could not compile `am-providers` (test "raw_stream") due to 1 previous error

$ cargo nextest run -p am-e2e --test rule_smoke_local
     Summary [   0.067s] 8 tests run: 2 passed, 6 failed, 0 skipped
        FAIL the_adapter_gains_detection_only_and_the_register_keeps_dr_234
        FAIL the_smoke_command_never_opens_the_secret_store
        FAIL the_command_the_recipe_and_the_validate_loop_exist
        FAIL only_the_writer_names_the_raw_file_suffix
        FAIL raw_streams_is_read_only_by_the_one_writer
          left: []  right: ["crates/am-app/src/raw_stream.rs"]
        FAIL the_raw_option_is_named_only_in_smoke_rs_and_the_smoke_log
          left: []  right: ["crates/am-app/src/smoke.rs", "docs/smoke-log.md"]
```

The 2 passing trust tests guard the fixture and the CI scan (already true, kept as regression guards).

### Test corrections (implementer, 2026-12-01, manager decisions)

- `smoke_local::a_second_start_while_one_waits_at_its_gate_queues`: the run row of a run held at a gate is `running` (engine contract); the literal `waiting_human` became `running`, and the test also asserts the held step is `waiting_human`.
- The table name is derived from the fixture's `tables/` folder at test time in `smoke_local.rs` and `rule_smoke_local.rs`, so no fixture noun is spelled under `crates/` (denylist, AD-23). `#[allow(clippy::type_complexity)]` on the test's `Recorder`.

### Red run of review round 1 (implementer, 2026-12-01)

Tests added before any `src/` change (items 1 to 4 and 6 of the review):

```
$ cargo nextest run -p am-providers --test raw_stream
        FAIL am-providers::raw_stream a_tag_split_across_deltas_is_odd
     Summary 10 tests run: 9 passed, 1 failed

$ cargo nextest run -p am-app --test smoke_local   (items 1 to 3, run without the item 4 test, which does not compile yet)
        FAIL a_server_without_the_fixtures_default_model_is_refused
        FAIL a_smoke_project_without_the_fixed_id_is_refused
        FAIL a_queued_start_is_not_a_success_and_prints_no_checklist   (left: 0, right: 0: a queued start exits 0)

$ cargo nextest run -p am-app --test smoke_local; cargo nextest run -p am-config --test create_from_template
error[E0425]: cannot find function `create_project_from_template` in crate `am_config`
error[E0560]: struct `GateContext` has no field named `raw_stream`
   (the_gate_continuation_and_the_queued_start_it_makes_reach_the_sink; four tests in create_from_template.rs)
```

## Plan Change Log

## Review Triage Log

### 2026-12-01 — Review pass (quick, Sonnet)
- verdicts: 11 findings — 6 patched tests first, 3 rejected, 2 checks that held.
- findings:
  - `[medium]` `[patch]` preflight passed on any tool model, not the fixture's own Account and model — now requires the fixture's default; refuses naming the models seen.
  - `[high]` `[patch]` gate hand-off and the success checklist rested on matching `waiting_human` in output text, so a wording change or a queued start skipped the gate and printed success — now read from the journal; a run that never reached its gate exits 1 with no checklist; output streams.
  - `[medium]` `[patch]` fixture files copied with `std::fs::write` from am-app (AGENTS.md: only am-config writes project config) — `am_config::create_project_from_template`, temp sibling then rename; `seed_project_id` atomic.
  - `[medium]` `[patch]` a crash could leave a half-made smoke project reused under a generated id — atomic creation; a smoke project without the fixed id is refused in words.
  - `[low]` `[patch]` raw stream not saved for queued starts or the gate continuation — sink passed through `GateContext` and `next_queued`.
  - `[low]` `[patch]` a tag split across deltas was not flagged odd — a tail is carried across deltas.
  - `[low]` `[patch]` `const WORKFLOW: &str = "smoke"` in crates/ — the workflow id and default model are read from the fixture.
  - `[low]` `[reject]` ScopedRawStream names the file from the running run/step guessed from the journal — developer-only file name; the content is what DR-234 needs.
  - `[low]` `[reject]` `repeats` flags text like "hahaha" — only adds a developer-only file.
  - `[low]` `[reject]` preflight discovery GETs are not in the audit — the checklist now says so.

## Design Notes

- **Raw-stream mechanism (decided, not an owner question):** an environment variable read only by `smoke-local`, then a typed sink passed down, is the simplest option that keeps the switch out of config, the UI and `agentic run` (so no AD-15 field to classify). A hidden flag would add parser surface to `run`. The sink sits at the adapter, the only place the raw bytes exist, so nothing else changes. The new `RuntimeLayout::raw_streams()` folder is a runtime path under AD-32, added where all of them live; no AD changes. Fix for DR-234 is deliberately not made.
- Odd-reply test reuses 2.6's thinking fixtures streams (`run_thinking.rs`).
- Keychain: smoke creates no entry today; the checklist text names `agentic-manager` / `backup-key:<smoke id>` and `security delete-generic-password -s agentic-manager -a backup-key:<smoke id>`, flagged "from story 9.10".
- Estimate: code about 560 lines (smoke 300, raw_stream 90, adapter 70, layout/port 30, cli/run/providers wiring 50, justfile 20); tests about 700 lines; fixture and docs about 90 lines. Below the 4,000-line stop.

## Verification

**Commands:**
- `cargo nextest run -p am-app smoke_local && cargo nextest run -p am-providers raw_stream && cargo nextest run -p am-e2e rule_smoke_local` -- expected: red first (logged), then green.
- `just check` -- expected: green, including `validate` on `fixtures/projects/smoke-local/`.
- `grep -rn "smoke-local\|AGENTIC_SMOKE_RAW_STREAM" .github` -- expected: no match.

**Manual checks (owner, first weekly run):**
- In a real terminal with Ollama running `qwen3.5:4b`: `just smoke-local`; answer the gate; confirm the checklist (run succeeded, output schema-valid after at most one repair, one `table_write` row with history, keychain gained no entry, audit egress only to 127.0.0.1).
- Optionally `AGENTIC_SMOKE_RAW_STREAM=1 just smoke-local` a few times; inspect any file under the printed path for DR-234.
- Append the dated line (date, server, model, result, notes) to `docs/smoke-log.md`.

## Questions for the owner

None. (Planner decisions recorded above: env-var mechanism, new `raw_streams()` runtime folder, smoke project under `agentic-manager-smoke/`.)

## Auto Run Result

- Change: `just smoke-local` runs the new `agentic smoke-local` subcommand: it refuses without a terminal or in CI, preflights the fixture's own default Account and model on loopback, makes (atomically, through `am_config::create_project_from_template`) or reuses one smoke project with a fixed id outside the repository, runs the fixture workflow (one step, one gate answered on the terminal, one `table_write`), reads the outcome from the journal, and prints the owner's checklist. Developer-only raw-stream option `AGENTIC_SMOKE_RAW_STREAM` (DR-234): odd local replies saved 0600 under `RuntimeLayout::raw_streams()`, untrusted, never read back. `docs/smoke-log.md` created.
- Size: production code about 760 lines; tests about 1,400 lines; fixture and docs about 100 lines.
- Review (quick, Sonnet): 11 findings; 6 patched tests first, 3 rejected, 2 held (triage log).
- Verification: red runs logged before every src change; `just check` 2,118 passed, 8 skipped.
- Live owner step (2026-12-01): `just smoke-local` on Ollama with qwen3.5:4b passed (run 01a2300b-9db4 succeeded; gate approved on the terminal; one `table_write` row with history; no egress beyond 127.0.0.1); its dated line is in `docs/smoke-log.md`. Earlier attempts showed the gate prompt's 10-minute timeout and the queue behaving as designed.
