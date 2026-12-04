---
title: 'Golden Company A run'
type: feature
ticket: 13
created: '2026-12-04'
status: in-review
baseline_revision: '3854dc51f8e1e20424ae0e08532297aa6b5ec49c'
route: full
route_source: auto
risk: high
review: ''
review_source: ''
lenses_ran: []
review_loop_iteration: 0
context:
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/docs/3.13-golden-local-checklist.md'
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** `golden_so_far` still runs a cut-down copy of F1 (no review hand-off, no Owner gate), nothing checks am-engine and am-store coverage, and the owner has no command to run F1 on a real local model, nor a raw stream to settle DR-234.

**Approach:** F1's `approve` gains `gate: review`; the copy, its removed list and the drift tests go; `golden_so_far` (run by `just golden` and `just check`) runs the real F1 from the sample to its end on scripted FakeLlm, with D1-Head's review returning once then approving and the Owner's gate answered by a scripted `agentic gate`, and snapshots tables, documents, ledger per branch, Inbox and R1's lineage; three variants (failed branch asks, kill -9 mid-fan-out, tainted row across the hand-offs). `agentic golden-local` (from `just golden-local`) copies the sample into a scratch project outside the repo, sets one local model on every model seat there, and runs F1 with the owner at the terminal; a developer-only raw-stream switch saves odd local replies (DR-234). CI gains the 80% line-coverage gate on am-engine and am-store.

## Boundaries & Constraints

**Always:**
- The reference sample changes only by `gate: review` on F1's `approve`; a test hashes every sample file before and after a golden-local run and finds them byte-identical.
- Scratch project: a new folder under the OS temp dir (never inside the repo or the template), a fresh UUIDv7 `project_id`, model set by am-config only, fallbacks dropped in the copy.
- golden and golden-local offer the model only `table_write` and `write_document`; each attempt's offered tool names are journaled, so the run's journal shows it.
- Raw-stream switch `AGENTIC_GOLDEN_RAW_STREAM=1`: off by default, read only in `golden_local.rs`, refused under `CI`, reserved local Accounts only, only for the scratch project it made; the file is 0600 in a 0700 folder under `RuntimeLayout::raw_streams()`, header `"untrusted": true`, `.raw.untrusted` suffix, response bytes only, never read back; a test proves path, mode, mark and no secret canary.
- Model choice: `AGENTIC_GOLDEN_MODEL` (default `qwen3.5:4b`) on the reserved Account `local-ollama` (`AGENTIC_GOLDEN_ACCOUNT` may name `local-lmstudio`; anything else refused).

**Never:**
- No CI workflow runs golden-local or names either variable; no UI, API route, config field or flag on `run` for them.
- No thinking-tag fix (DR-234), no `num_ctx` change (DR-244), no new crate dependency, no AD change, no edit to planning documents.
- No keychain read or write in golden-local.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Golden baseline | sample F1, scripts per seat | run succeeds; review returns once then approves; gate approved by scripted `agentic gate`; snapshot matches | none |
| Failed branch | one branch's script faults | fan-in asks: a Question in the Inbox, run waits | none |
| Kill mid-fan-out | a branch call hangs, future dropped | `agentic resume` finishes; journal differs only by the lost call and the record | none |
| Tainted row | fixture-tainted row read by produce | every later attempt, delivery and Draft tainted; baseline clean at produce | none |
| golden-local | Ollama with model | scratch copy made, run, gate asked on the terminal, checklist printed with scratch path | exit 1 naming what to start |
| golden-local in CI / piped | `CI` set or no terminal | refused, nothing made | exit 2 |
| Raw switch off / on | odd local reply | nothing / one 0600 untrusted file | write failure is a warning |

</frozen-after-approval>

## Code Map

- `templates/samples/company-a/workflows/f1.yaml` -- `approve` gains `gate: review` (DR-137).
- `fixtures/golden/so-far/` -- delete `workflow.yaml`, `golden.json` removed list; keep scripts and snapshot, moved to `fixtures/golden/f1/` (scripts gain d1-head review turns, a third d2-head turn; variants' expected lines in `snapshot.txt` sections).
- `crates/am-e2e/tests/golden/golden_so_far.rs`, `support/mod.rs` -- drop cut/drift/put-back/StoryBook; run real F1 (`run_flow`, then `am_app::cli::gate` with FakeTerminal), render documents, ledger per branch seat, lineage (`am_app::cli::lineage --format json`), offered tools from the journal; variants; sample hash test.
- `crates/am-store/migrations/0024_offered_tools.sql`, `crates/am-store/src/lib.rs` -- `WriteCommand::RecordOfferedTools { step_run_id, tools }` (append-only `attempt_tools`, insert-or-ignore), `Reader::offered_tools`.
- `crates/am-engine/src/run.rs` (`turns`, after `offered`) -- exec it.
- `crates/am-config/src/writer.rs` -- `set_every_seat_model(root, account, model)`: rewrites each model seat's `model:` and drops `fallback:`, before first open, atomic per file.
- `crates/am-app/src/golden_local.rs` (new), `cli.rs`, `main.rs` -- `agentic golden-local <template> <workflow>`; reuses smoke's `preflight` (made `pub(crate)`), `run::run_by_ref`, `gate::gate` in a loop while a step waits for a person.
- `crates/am-app/src/raw_stream.rs`, `providers.rs::raw_stream_for` -- `FileRawStream::for_project(layout, id)`; `RawStreamSink::project()` default `None` in `crates/am-domain/src/runtime.rs`; filter accepts the smoke id or the sink's own project.
- `crates/am-app/src/run.rs` (`plan_of`) -- `#[cfg(feature = "test-support")]` task-local extra row inputs per step key (tainted-row variant only); `crates/am-app/Cargo.toml` feature.
- `justfile` -- `golden` (the one test), `golden-local`, `coverage`; `.github/workflows/ci.yml` -- Linux job runs tests under `cargo llvm-cov nextest` (0.9.2) and fails under 80% lines on am-engine + am-store.
- `docs/3.13-golden-local-checklist.md`, `docs/deferred-register.md` (DR-112, DR-137 closed by this story).
- Facts found while planning (use them, do not re-derive):
  - With `gate: review` on `approve` (already in the working tree), the real F1 runs through produce, branches, consolidate and report, then fails at `report.review` because `fixtures/golden/so-far/scripts/d1-head.json` has no review turn. The golden `Router` serves a request from the seat whose instructions are a system part; the AI review step is `<step>.review` on the reviewer's seat (`crates/am-app/src/run.rs` `reviews_of`, `REVIEW_INSTRUCTION`); its reply must be exactly `{"verdict":"return","note":"..."}` or `{"verdict":"approve"}` (`crates/am-engine/src/verdict.rs`). A return re-runs `report` (a third d2-head turn).
  - `agentic run` returns 0 with the run `running` and `approve` `waiting_human`; the Owner's gate is then `am_app::cli::gate(&["--project", root], GateContext{.., terminal: FakeTerminal with .line(..)}, out, err)` (pattern: `crates/am-app/tests/review_cli.rs`, `crates/am-app/src/smoke.rs`). A tainted Review may need the typed confirmation the gate asks for; read its prompt.
  - Lineage: `am_app::cli::lineage(&[id, "--project", root, "--format", "json"], &places, out, err)`; the R1 version id from the store's documents.
  - Tainted row seeding pattern: `crates/am-e2e/tests/trust/taint_handoff_cross.rs` `tainted_row` (a poisoned engine step inserts a row); the sample's table columns come from the loaded snapshot, never spelled in `crates/` (AD-23, `spelled_ids`).
  - Kill mid-fan-out: reuse `copy_journal`'s `HangAt` with the real flow (call 1 is a branch call).
  - Raw stream tests: model on `crates/am-app/tests/smoke_local.rs` (`run_hello`, `Recorder`, `LEAK` stream, `wired_providers` over a `FakeEgress` with `am_testkit::Discovering::loaded`) and the scans in `crates/am-e2e/tests/trust/rule_smoke_local.rs` (that file's own assertions stay as they are).
- API the tests fix (the build implements exactly these):
  - `am_store::WriteCommand::RecordOfferedTools { step_run_id: String, tools: Vec<String> }`; `am_store::Reader::offered_tools(step_run_id: &str) -> Result<Vec<String>, StoreError>` (name order; empty when none).
  - `am_config::set_every_seat_model(root: &Path, account: &str, model: &str) -> Result<Vec<String>, String>` (the seat ids changed).
  - `am_app::cli::{GoldenContext, golden_local}` with `GoldenContext { places, identity, terminal, providers, clock, limits, egress, var, scratch_base: Option<PathBuf> }` (`scratch_base` None = OS temp dir; tests pass a temp dir) and `golden_local(args: &[String], ctx, out, err) -> i32`, args `<template folder> <workflow>`; it prints `agentic golden-local: scratch project: <path>`.
  - `am_app::raw_stream::FileRawStream::for_project(layout: RuntimeLayout, project: am_domain::ProjectId)`; `am_domain::RawStreamSink::project(&self) -> Option<String>` (default `None`).
  - `am_app::run::testing::with_row_inputs(rows: Vec<(String, am_domain::rows::RowInput)>, fut)` behind am-app feature `test-support` (am-e2e enables it as a dev-dependency feature).

## Tasks & Acceptance

**Execution:**
- [x] tests first: `crates/am-e2e/tests/golden/*`, `crates/am-e2e/tests/trust/rule_golden_local.rs`, `crates/am-app/tests/golden_local.rs`, `crates/am-store/tests/offered_tools.rs`, `crates/am-config/tests/seat_model.rs` -- red run logged.
- [x] sample edit, fixtures moved, copy deleted.
- [x] store + engine offered tools; am-config seat model; am-app golden-local + raw filter; test-support seam.
- [x] justfile, CI, checklist, register.

**Acceptance Criteria:**
- Given the sample, when `just golden` runs, then the real F1 ends `succeeded` and the snapshot (tables, documents, ledger per branch, Inbox, R1 lineage naming every seat with model and cost) matches; the variants match theirs.
- Given `git grep`, then no `so-far` copy, removed list or drift test remains; `golden_so_far` pins no refusal.
- Given golden-local on a fake local server, then the sample's file hashes are unchanged, the scratch project lies outside the repo, and only `table_write`/`write_document` are journaled as offered.
- Given the raw switch on and a fake stream with a stray think tag, then one 0600 untrusted file under the scratch run's runtime folder, no canary in it; off, none.
- Given `.github/`, then no workflow names golden-local or its variables, and coverage under 80% fails the job.

## Implementation Notes

### Red run (tester, 2026-12-04; no file under any `src/` touched)

Tests written (all outside `src/`):
- `crates/am-e2e/tests/golden/golden_so_far.rs` and `support/mod.rs`: rewritten. Cut/drift/put-back/StoryBook/removed list and the pinned refusal gone; the real F1 runs to its end (`run_flow`, then `answer_gate` = `am_app::cli::gate <item>` on a FakeTerminal typing `a` and the tainted Review's id); snapshot adds `offered tools [..]` per attempt (`Reader::offered_tools`), verdicts, deliveries, `document <id>` versions, `ledger step <key> seat <seat>` totals, R1 lineage (`--format json`) per node. Tests: baseline snapshot; second run equal; review returns once then accepts; Owner gate by scripted gate; offered tools journaled and only the two; R1 lineage names every model seat with model and cost; ledger per branch seat; sample byte-identical after a pass; no copy/removed list/drift/refusal remains; planted script, planted first-step instruction, empty hand-on; no network or keychain wired; variants failed-branch, kill mid-fan-out (resume, then gate), tainted-row (seeded via a poisoned engine step, read through `am_app::run::testing::with_row_inputs`).
- `fixtures/golden/so-far/` moved to `fixtures/golden/f1/`: `workflow.yaml` deleted, `golden.json` now only `about` + `clock`; `d1-head.json` gains two `report.review` turns (return, then accept), `d2-head.json` a third `report` turn; `snapshot.txt` rewritten (taken from a real run of the flow with today's code, the `offered tools` lines set by hand from the router's offered lines; three `variant <name>` sections, tainted-row's hand-written from the kill run's lines with the first step, its delivery and Draft tainted).
- `crates/am-e2e/tests/trust/rule_golden_local.rs` (+ `[[test]]` target), `crates/am-e2e/Cargo.toml` (am-app dev-dependency with `test-support`).
- `crates/am-app/tests/golden_local.rs`, `crates/am-store/tests/offered_tools.rs`, `crates/am-config/tests/seat_model.rs`.
- Older tests rewritten: the five `SCHEMA_VERSION == 23` pins (`question_answer`, `fanout_store`, `document_hold`, `review_store`, `handoff_store`) now pin 24.

Tester decisions (names the plan left open): the store table's rows are checked append-only by a raw `UPDATE`/`DELETE` refusal and an unknown attempt is refused; `golden_local` is `async`; a wrong number of arguments exits 2; an Account other than the two reserved ones exits non-zero naming both; no server / missing model / CI / piped make nothing under `scratch_base`; the scratch line is `agentic golden-local: scratch project: <path>` and the path appears again in the checklist; `just golden` is exactly `cargo nextest run -p am-e2e --test golden_so_far`; the Linux job names `cargo llvm-cov nextest`, `cargo-llvm-cov@0.9.2`, `--fail-under-lines 80`, am-engine and am-store; the seam is `pub mod testing` right under `#[cfg(feature = "test-support")]` in `run.rs`. Checked with temporary local stubs (reverted) that every golden test but the three snapshot/offered ones and tainted-row passes on today's engine, and that the golden sources are clippy-clean.

Command 1 (compile red: the missing API):
```
cargo nextest run -p am-store --test offered_tools -p am-config --test seat_model -p am-app --test golden_local -p am-e2e --test golden_so_far --no-fail-fast
error[E0599]: no variant named `RecordOfferedTools` found for enum `WriteCommand`  --> crates/am-store/tests/offered_tools.rs:94:33
error[E0599]: no method named `offered_tools` found for struct `Reader` in the current scope  --> crates/am-store/tests/offered_tools.rs:123:20 (and 8 more)
error[E0432]: unresolved import `am_config::set_every_seat_model`  --> crates/am-config/tests/seat_model.rs:24:56
error[E0432]: unresolved imports `am_app::cli::GoldenContext`, `am_app::cli::golden_local`  --> crates/am-app/tests/golden_local.rs:50:19
error[E0407]: method `project` is not a member of trait `RawStreamSink`  --> crates/am-app/tests/golden_local.rs:891:5
error[E0599]: no associated function or constant named `for_project` found for struct `FileRawStream`  --> crates/am-app/tests/golden_local.rs:917:44
error[E0433]: cannot find `testing` in `run`  --> crates/am-e2e/tests/golden/golden_so_far.rs:1066:28
error[E0599]: no method named `offered_tools` found for struct `am_store::Reader`  --> crates/am-e2e/tests/golden/support/mod.rs:719:10
error: could not compile `am-store` (test "offered_tools") due to 10 previous errors
error: could not compile `am-config` (test "seat_model") due to 1 previous error
error: could not compile `am-app` (test "golden_local") due to 7 previous errors
error: could not compile `am-e2e` (test "golden_so_far") due to 2 previous errors
```

Command 2 (runtime red: the repo scans and the schema pins):
```
cargo nextest run -p am-e2e --test rule_golden_local --test trust_targets -p am-store --test question_answer --test fanout_store --test document_hold --test review_store --test handoff_store -E 'binary(rule_golden_local) | binary(trust_targets) | test(schema)' --no-fail-fast
FAIL am-store::question_answer schema_is_version_18_and_left_reason_has_window   (question_answer.rs:324, 23 != 24)
FAIL am-store::fanout_store schema_is_version_20 / handoff_store schema_is_version_21 / review_store schema_is_version_22 / document_hold schema_is_version_23
FAIL am-e2e::rule_golden_local the_raw_switch_is_read_only_in_golden_local_rs        (rule_golden_local.rs:197)
FAIL am-e2e::rule_golden_local the_model_variables_are_read_only_in_golden_local_rs  (:216)
FAIL am-e2e::rule_golden_local golden_local_never_opens_the_secret_store            (:44, no golden_local.rs)
FAIL am-e2e::rule_golden_local the_test_support_seam_is_compiled_out_of_the_binary  (:261)
FAIL am-e2e::rule_golden_local the_command_and_the_recipes_exist                    (:310)
FAIL am-e2e::rule_golden_local ci_fails_the_linux_job_under_80_percent_lines_on_engine_and_store (:361)
FAIL am-e2e::rule_golden_local the_checklist_names_the_command_and_its_variables    (:382)
FAIL am-e2e::rule_golden_local the_register_closes_dr_112_and_dr_137                (:404)
PASS rule_golden_local no_workflow_names_golden_local_or_its_variables, no_ui_route_config_field_or_run_flag_names_golden_local; trust_targets (5, incl. golden_targets_listed, golden_so_far_runs_in_just_check)
Summary 21 tests run: 8 passed, 13 failed
```
`cargo fmt --all -- --check` and `cargo xtask denylist` are clean on the new test files.

### Build (coder, 2026-12-04)

- Store: migration `0024_offered_tools.sql` (append-only `attempt_tools`, primary key step run and tool, update and delete refused by triggers); `WriteCommand::RecordOfferedTools` (unknown step run refused; insert-or-ignore; audited `attempt.tools_offered` with the sorted names); `Reader::offered_tools`. Engine: `turns` records the offer once per attempt when it is not empty.
- am-config: `set_every_seat_model` rewrites a seat's top-level `model:` block and drops its `fallback:` block as text (body and every other byte kept), atomic per file, refused without `company.yaml` or with the open marker.
- am-app: `golden_local.rs` (`GoldenContext`, `golden_local`), dispatched by `main.rs`; it reuses smoke's `preflight` (now `pub(crate)`), `run::run_by_ref`, and a new `gate::gate_by_ref` (the gate on a context the caller keeps) in a loop while the newest run of the flow waits for a person. A second `Terminal` impl was not added, because `xtask/tests/release_deps.rs` allows only `OwnerTerminal` and its redacting wrapper. `RawStreamSink::project()` (default `None`, in `am-domain/src/llm.rs`, where the trait lives), `FileRawStream::for_project`, and `raw_stream_for` accepting the sink's own project. The test-support seam `run::testing::with_row_inputs` is a tokio task-local read by `plan_of`.
- CI: the Linux job keeps its plain `Tests` step and adds a `cargo llvm-cov nextest` step with `--fail-under-lines 80` and an `--ignore-filename-regex` that leaves only am-engine's and am-store's `src/` in the report; its timeout is raised to 90 minutes. The plain step stays because `crates/am-e2e/tests/trust_targets.rs` (`golden_so_far_runs_in_just_check`) pins the exact line `run: cargo nextest run --workspace --exclude am-desktop`, so the tests run twice on Linux.
- Test fixture fixes (no assertion changed): `crates/am-store/tests/offered_tools.rs` `attempt()` gives each run its own workflow name (a workflow has one active run, AD-19, so `each_attempt_has_its_own_offer` could not make its second attempt); `crates/am-app/tests/golden_local.rs` `owner_at_the_gate` looks for the open Review in every scratch project under the base (on `each_run_makes_a_fresh_scratch_project`'s second run it read the first, finished project and typed no id).
- Open, not changed: `crates/am-config/tests/seat_model.rs` `nothing_else_changes_byte_for_byte` asserts `!now.contains("fallback:")`. It cannot pass, because the sample's `d1-e2.md` keeps `text_fallback: true`, which the same file's first test requires to be kept. Left red for the manager to decide.

## Plan Change Log

## Review Triage Log

## Design Notes

- Offered tools per attempt, not per call: ToolGate's offer is fixed for an attempt; a separate command keeps the 54 `ReserveCall` literals untouched.
- Tainted-row variant: `agentic run` passes no row inputs (`table_read` waits for epic 4), so only a test-support seam can make produce read a row; it can only add an untrusted input, never clear taint, and is compiled out of the binary.
- Coverage on the Linux job (AD-47: the engine and store are platform-neutral), keeping the two-job CI the owner's merge rule counts.
- Estimate: code about 900 lines, tests about 1,800 changed.

## Verification

**Commands:**
- `cargo nextest run -p am-e2e --test golden_so_far` -- red first, then green.
- `cargo nextest run -p am-app --test golden_local -p am-e2e --test rule_golden_local` -- green.
- `just check` -- green.
- `git status --short templates/` -- only f1.yaml's one line.

**Manual checks (owner):**
- `docs/3.13-golden-local-checklist.md`: `just golden-local` on Ollama `qwen3.5:4b`, the DR-244 window check, optional raw switch.

### Test correction (coder, 2026-12-04)

- `seat_model::nothing_else_changes_byte_for_byte` asserted `!contains("fallback:")`, which `text_fallback: true` (a field the same file requires kept) also matches; corrected to "no top-level `fallback:` line", the plan's intent. No other assertion changed.

### Red run of the Opus review fix (coder, 2026-12-04)

```
$ cargo nextest run -p am-app --test golden_local a_sink_made_for
        FAIL am-app::golden_local a_sink_made_for_a_project_never_reaches_the_smoke_project
     Summary 3 tests run: 2 passed, 1 failed
```

## Review Triage Log (coder, 2026-12-04)

### Opus security review of the raw-stream switch, round 1
- 0 high, 0 medium, 1 low; all six owner requirements hold (off by default and never in CI; reserved local Accounts only; 0600/0700, untrusted mark, never read back; path from `RuntimeLayout::raw_streams()`; response bytes only, canary test; own scratch project only).
- `[low]` `[patch]` `raw_stream_for` also let a project-bound sink through for the smoke project — now decided by the sink's binding alone; test `a_sink_made_for_a_project_never_reaches_the_smoke_project` (red, then green).

## Owner change after review (2026-12-04): coverage in its own job

The owner kept the coverage gate per PR, as the ticket says, but moved it into its own parallel Linux job, `Linux coverage gate (80% lines, am-engine and am-store)`. That job frees runner disk first, because the plain and instrumented targets overran the runner disk with an ld "Bus error". It runs its steps only when `crates/am-engine/`, `crates/am-store/` or `ci.yml` changed. Otherwise it passes at once, so a required check never waits.

The Linux portability job runs the tests once again, and its limit is back to 45 minutes. `rule_golden_local`'s CI test was rewritten first and seen failing (`left: ["macos", "linux"]`, `right: [..., "coverage"]`), then the workflow change made it pass.

## Owner change (2026-12-04): weekly coverage backstop, DR-273

The per-PR job's change filter leaves a gap: a test change outside am-engine and am-store can lower their coverage unseen. That gap is recorded as DR-273, an accepted risk. The backstop is `.github/workflows/coverage-weekly.yml`, which runs the same gate on main every Monday at 03:00 UTC and on demand. It has no change filter and never runs on a PR. Its test, `a_weekly_coverage_run_on_main_backstops_the_change_filter`, was written first and seen failing (the file was missing), then the workflow made it pass.
