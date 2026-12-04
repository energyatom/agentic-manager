---
title: "A step reads its declared table's rows"
type: feature
ticket: 21
created: '2026-12-04'
status: built
baseline_revision: '9881abf9163e0864f1a6e05ae12dfac13b7ebea9'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-rows-reaching-later-steps-plan.md'
warnings: [oversized]
deferred:
  - summary: >-
      Rows delivered by a `rows` hand-off are not counted toward 4.21's 1 MiB row-text bound per attempt.
    evidence: |-
      Round 2 review. Delivered rows are read by 3.15's read_delivered path; within_bound sees only the slot and declared reads. Unverified whether a delivery over 1 MiB can reach a model; a test with a rows hand-off over 1 MiB would settle it.
    location: >-
      crates/am-engine/src/run.rs inputs_of / hand_off_input
    severity: medium (unverified)
---

<intent-contract>

## Intent

**Problem:** Story 3.13's golden-local run on Ollama failed at F1's `produce` (DR-275): `produce` declares Table T1 and is told to read its rows, but nothing fills the step's row input from its declared table, and the scratch copy holds no rows, so the model invented row ids and every `table_write` was refused.

**Approach:** At each attempt's start the engine lists the step's declared table's current rows and reads each through story 3.22's one read site (`am-engine/src/row_inputs.rs`, `Reader::row_snapshot`): one `row` input edge per row, each row's text fenced as `UntrustedData`, the attempt tainted (arch AD-36, *Declared-table rows*, amended 2026-12-04). At most 1 MiB of row text per attempt; over that the step fails in words naming the limit, never cutting a row. `agentic golden-local ... --seed-rows <file>` seeds clearly labelled test rows from `fixtures/golden-local/rows.json` into the scratch copy's table only, under `Actor::Import`, tainted at rest; `just golden-local` passes that file.

## Boundaries & Constraints

**Always:**
- Only the step's declared table is read, and only when it is within the seat's team grant: `plan.table` is `Some`, `plan.grants` holds `table_write` (the Tables capability on) and `table.team == plan.seat_team` (the same test ToolGate uses to offer `table_write`, `toolgate.rs` ~L408). Otherwise the step reads no table rows (validate already refuses such configs). No other table's rows reach the step.
- Row text is `UntrustedData` only, inside the labelled fence; the attempt is tainted whatever the row's mark; the edge carries at least the row's at-rest taint (3.22 rules unchanged). Never a `TrustedInput` or an `Instruction`; text never in `prompt_parts` (`text: None`).
- Taint never launders (AD-10): the tainted attempt's output, its hand-off payloads and the rows it writes carry the taint onward (existing machinery; proven by tests).
- Read at each attempt's start, through `read_rows` only, inside `fn inputs_of` (check-deps rules of 3.22 unchanged: one `.row_snapshot(` in `fn read_rows`; `read_rows`/`RowRead` only in `row_inputs.rs` and `run.rs`'s `fn inputs_of`). A resumed (running) attempt re-reads exactly the rows it journaled (3.9 R5): its declared-table row list comes from its journaled `row` edges for that table, never a fresh listing.
- Rows named in `plan.row_inputs` (the 3.22 slot, test-support seam) come first; declared-table rows already named there are not read twice (no duplicate refusal from `read_rows`).
- Bound (owner, 2026-12-04): `ROW_TEXT_MAX_BYTES = 1_048_576` bytes of row text (the stored `data` bytes) per attempt, over all rows the attempt reads. Over it: the step fails before it starts (the `inputs.refused` → FailBeforeStart path, Failure item), in words naming the limit ("1 MiB (1,048,576 bytes)") and the table, holding no row data; no model call; no row cut. The listing's byte sizes are checked before any row content is loaded. No row-count cap. Within the bound, AD-27's window check still applies (overflow pauses with story 3.10's question; nothing truncated).
- Audit holds no row data (3.22). An empty declared table adds no part and leaves the step clean.
- Seeding: only from `agentic golden-local`, only into the freshly made scratch project's runtime store, never into `templates/samples/company-a`, the repository or the template (refused in words, nothing written, if the scratch root or its state db lies inside the repo or the template). Seed rows come from a file whose path is given on the command line (`--seed-rows <file>`); no table, row or sample noun in `crates/`. Each row is written through the store's new import row command, `Writer::apply_row_import`, under `Actor::Import { source: "golden-local test rows" }`, insert only, stored with taint `Tainted`, after-image with no run provenance. check-deps allows `apply_row_import` in shipped code only in `crates/am-store/src/` and `crates/am-app/src/golden_local.rs` (AD-21's named Import call site).
- The seed fixture's rows each carry `golden-local test row` in their key value (`item_id`) and their `text`, the status `processed` (the status `produce` moves on), fixed UUIDv7 row ids.
- golden-local's tool profile is unchanged: only `table_write` and `write_document` offered.

**Never:**
- No new tool (no `table_read`), no new config key, no new prompt content type, no new crate, no migration (the 0010 schema already allows an Import after-image with no provenance).
- No row cut, truncated or summarised; no row text in any audit entry, error words, Inbox item or `prompt_parts`.
- `agentic run`, `agentic serve` and every other command never seed; `just check` never runs golden-local.
- Do not touch `templates/`, the reference sample, any AD, ticket or the deferred register's DR-275 status (it stays `open`).
- No department vocabulary in `crates/` (`table-t1`, `company-a`, `d2-head`, …): tests read them from `fixtures/`.

## I/O & Edge-Case Matrix

| # | Scenario | Input / State | Expected Output / Behavior | Error Handling |
|---|----------|--------------|---------------------------|----------------|
| 1 | Three rows | Step declares `entries` (own team, Tables on); `entries` holds 3 rows | Attempt start journals 3 `row` edges, each `row:entries/<id>@<version>` with `from_row` = that row's current after-image `seq`; the provider request holds each row's text only inside its own fence (not system, not instruction, not trusted); attempt tainted; `prompt_parts` row parts have `text: None` | — |
| 2 | Retry | The same step's 2nd attempt (a later `looping` step loops back once) after a 4th row was added | Attempt 2 re-reads the table now: 4 edges, tainted | — |
| 3 | Clean row | A row written by a clean seat step (taint 0) | Edge taint 0; the reading attempt taint 1 | — |
| 4 | No table | Step declares no table (rows exist in `entries`) | No `row` edge, no row text in the request, stays clean (absent other untrusted input) | — |
| 5 | Other tables | Rows in `others` (team `side`) and another own-team table; step declares `entries`; also a step declaring `others` from a seat of team `core` | Only `entries` rows reach the first step; the other-team step reads no rows | — |
| 6 | Empty table | Step declares `entries`, which holds no row | No row part, no edge, attempt clean | — |
| 7 | Over 1 MiB | `entries` rows totalling > 1,048,576 bytes of data (e.g. 17 × ~63 KiB) | Step fails before start; run fails; words name "1 MiB" / "1,048,576 bytes" and the table; no model call; no row data in words, audit or Inbox | Worded failure |
| 8 | Window overflow | Rows fit 1 MiB but not the model's window (fake `ContextWindows`, small `loaded` window) | Step waits with 3.10's overflow Question; no call; nothing truncated | Question item |
| 9 | Hand-off taint | Golden F1 with a tainted row in T1 read through the declared table (no test seam) | produce tainted; its deliveries, every later attempt and every Draft tainted; same compact lines as the `tainted-row` snapshot variant | — |
| 10 | Seed command | `golden-local <sample> <flow> --seed-rows fixtures/golden-local/rows.json` on fakes | Scratch T1 holds exactly the file's rows (data equal), each history image actor `Import`, no run provenance, taint 1; produce's request shows them fenced; produce's `table_write` update of a seeded row id succeeds, of an invented id is refused; sample hashes byte-identical before/after and `git status --short templates/` empty | — |
| 11 | Seed refused | Scratch root (or its state db) inside the repo or the template; a missing/invalid seed file; a seed table the scratch project lacks | Refused in words, exit non-zero, no row written, template unchanged | Worded |
| 12 | Never elsewhere | `agentic run` on a copy of the sample; repo scan | Table empty after `run`; check-deps: `apply_row_import` outside am-store only in `golden_local.rs`; planted in `run.rs` / am-server fails naming file:line | CI fails |
| 13 | Import command | `apply_row_import` with a non-Import actor, an existing row id, data past `ROW_MAX_BYTES`/`ROW_MAX_COLUMNS`, non-object JSON | Refused in words without row data, nothing written; a good import writes version 1, taint 1, `row.written` audited (actor Import, op insert, no data) | Worded |

</intent-contract>

## Code Map

- `crates/am-store/src/rows.rs` -- add the import row command (fn `apply_row_import(conn, actor, &RowImport)`, own transaction): actor must be `Actor::Import { .. }`; insert only; row id new in the table; data a JSON object within `ROW_MAX_BYTES`/`ROW_MAX_COLUMNS` (reuse the seat path's checks/helpers); writes the after-image (`row_history`, version 1, taint 1, actor JSON, all provenance columns NULL, op `insert`) then `table_rows`; appends `row.written` (ids, op, version, taint, column count; never data). Add `pub struct RowImport { table_id: String, row_id: Uuid, data_json: String }` (Debug prints bytes only) and `pub struct RowRef { row_id: String, bytes: i64 }` (data-free) with `Reader::table_row_refs(table_id) -> Result<Vec<RowRef>, StoreError>`: the table's current rows in creation order (`ORDER BY created_at, rowid`), with `length(CAST(data AS BLOB))`.
- `crates/am-store/src/lib.rs` -- `Writer::apply_row_import(&self, actor: Actor, import: RowImport)` via a new `Command::RowImport`; re-export `RowImport`, `RowRef`. Module docs list it.
- `crates/am-engine/src/row_inputs.rs` -- add `pub const ROW_TEXT_MAX_BYTES: usize = 1 << 20;` and `pub fn declared_rows(reader, table: &DeclaredTable, named: &[RowInput], journaled: Option<&[StepInput]>) -> Result<Result<Vec<RowInput>, String>, StoreError>`: fresh attempt → `table_row_refs` minus rows already in `named`, refusing (Ok(Err)) when `named`'s rows plus listed bytes exceed the bound (words name the limit and table, no data); resumed attempt → the rows of its journaled `row` edges whose label starts `row:<table>/`, minus `named`. Add a post-read bound check helper over the total part text bytes (covers slot rows). Names no `Instruction`/`TrustedInput`.
- `crates/am-engine/src/run.rs` `fn inputs_of` (~L2273) -- build the row list = `plan.row_inputs` + (if declared table within grant) `declared_rows(...)`; then the existing `read_rows` call and taint; then the total-bytes bound → `inputs.refused`. Keep the edit inside `fn inputs_of` (check-deps).
- `crates/am-app/src/golden_local.rs` -- parse optional `--seed-rows <file>` after `<template> <workflow>` (usage updated); after `make_scratch`, `seed_test_rows`: refuse if scratch root or `layout.state_db()` lies inside the repo or the template; read the JSON file (`{"table": "...", "rows": [{"row_id": "<uuid>", "data": {...}}]}`); refuse a table the scratch snapshot lacks; open the project (`runtime::open_project`, `NoQuestion`-style prompt), write each row with `apply_row_import` under `Actor::Import { source: "golden-local test rows" }`, drop the store before `run_by_ref`; print `agentic golden-local: seeded <n> test rows into table <id> of the scratch copy`. Expose `pub fn seed_test_rows(places, identity, root, template, seed) -> Result<usize, String>` via `am_app::cli` for tests. Checklist gains one line about the seeded rows.
- `crates/am-app/Cargo.toml` -- add `serde_json.workspace = true` (Stack crate already pinned in the workspace) and `uuid` if not reachable (workspace crate).
- `xtask/src/deps.rs` -- new rule: token `apply_row_import` in shipped code only in `crates/am-store/src/` and `crates/am-app/src/golden_local.rs`; finding `file:line:` + token; summary line mentions it. Alias (`use … as`, `type`) refused like the row command.
- `justfile` -- `golden-local` passes `--seed-rows fixtures/golden-local/rows.json`.
- `fixtures/golden-local/rows.json` (new) -- `table: table-t1`, three rows: fixed UUIDv7 row ids, `item_id` `golden-local-test-row-1..3`, `received` RFC 3339, `text` starting `golden-local test row N:` and a short plain line, `status: processed`.
- `docs/3.13-golden-local-checklist.md` -- one line: the scratch copy's T1 holds seeded test rows (tainted, Import); the sample never does.
- Reuse, do not change: `read_rows`, `printable_unescaped`, 3.22's store checks of row edges, `toolgate.rs` offer rule, `make_scratch` refusals, golden support `seed_tainted_row`.
- Existing tests that may change (supersession): engine/e2e tests where a `writing` step runs after rows already exist in its declared table now see that step tainted and row edges journaled; update their expectations only where the new read is the cause, and list each in Implementation Notes. `rule_golden_local.rs`'s usage/scan tests if they pin the usage string.

## Tasks & Acceptance

**Execution:**
- [ ] Tests first (phase 1, no `src/` change): `crates/am-e2e/tests/trust/taint_rows_declared_read.rs` (new, `[[test]]` in am-e2e `Cargo.toml`) -- matrix rows 1–7; `crates/am-e2e/tests/engine/declared_rows_window.rs` (new) -- row 8; `crates/am-e2e/tests/golden/golden_so_far.rs` -- add `a_tainted_row_in_the_declared_table_taints_everything_after_it` (row 9, no seam, same `tainted-row` snapshot section); `crates/am-store/tests/row_import.rs` (new) -- row 13 and `table_row_refs`; `crates/am-app/tests/golden_local.rs` -- rows 10, 11, 12 (`run` part) and the fixture's labels; `xtask/tests/check_deps.rs` -- row 12 rule with planted files; `fixtures/golden-local/rows.json`. Log the red run.
- [ ] `crates/am-store/src/rows.rs`, `lib.rs` -- import command and `table_row_refs`.
- [ ] `crates/am-engine/src/row_inputs.rs`, `run.rs` -- declared-table rows and the bound.
- [ ] `xtask/src/deps.rs` -- the Import call-site rule.
- [ ] `crates/am-app/src/golden_local.rs`, `Cargo.toml`, `justfile`, `docs/3.13-golden-local-checklist.md` -- seeding.
- [ ] Fix superseded expectations; `just check` green.

**Acceptance Criteria:**
- Given each matrix row, when its test runs on FakeLlm/FakeClock, then the journal, request, taint, failure words and files match the row.
- Given the workspace, when `just check` runs, then it is green, including `rule_08*`/`taint_rows_*` suites, `cargo xtask check-deps` and `just golden` (snapshots changed only where produce now reads rows; ideally none).
- Given `just golden-local` on the owner's Mac (outside this story's done), when it runs, then the scratch T1 holds the three labelled test rows and the sample is unchanged; DR-275 stays open until the owner's full, error-free F1 run.

## Implementation Notes

### Red run (tester, 2026-12-04, baseline 9881abf, no `src/` change)

Tests written (phase 1):
- `crates/am-e2e/tests/trust/taint_rows_declared_read.rs` (new, `[[test]] taint_rows_declared_read`): rows 1–7 plus the Boundaries' "named rows first, not read twice".
- `crates/am-e2e/tests/engine/declared_rows_window.rs` (new, `[[test]] declared_rows_window`): row 8.
- `crates/am-e2e/tests/golden/golden_so_far.rs`: `a_tainted_row_in_the_declared_table_taints_everything_after_it` (row 9, no seam, compared with the `variant tainted-row` section).
- `crates/am-store/tests/row_import.rs` (new): row 13 and `table_row_refs`.
- `crates/am-app/tests/golden_local.rs`: rows 10, 11, 12 (`run` part), the fixture's labels; the usage test now also refuses `--seed-rows` with no file, with an extra argument after it, and before the two positionals (rewritten older test).
- `crates/am-e2e/tests/trust/rule_golden_local.rs` (rewritten older tests): `the_command_and_the_recipes_exist` asserts the recipe passes `--seed-rows fixtures/golden-local/rows.json`; `the_checklist_names_the_command_and_its_variables` asserts the checklist names "test rows".
- `xtask/tests/check_deps.rs`: row 12's rule with planted files, and the shipped-tree check.
- `fixtures/golden-local/rows.json` (new): `table-t1`, three rows, fixed UUIDv7 ids `0193a6f0-1c00-7000-8000-00000000000{1,2,3}`, `item_id` `golden-local-test-row-N`, `text` `golden-local test row N: …`, `status: processed`.
- Test-only manifest change: `serde_json.workspace = true` in am-app's `[dev-dependencies]` (the seed tests read the fixture as JSON); `Cargo.lock` follows. The implementer still adds it to `[dependencies]` for `src/`.

Commands and failing output:

1. `cargo nextest run -p am-store --test row_import` — compile error naming the missing API:
   ```
   error[E0432]: unresolved imports `am_store::RowImport`, `am_store::RowRef`  (no `RowImport` / `RowRef` in the root)
   error[E0599]: no method named `apply_row_import` found for struct `Writer` in the current scope  (row_import.rs:107)
   error[E0599]: no method named `table_row_refs` found for struct `Reader` in the current scope  (row_import.rs:311, :322)
   error: could not compile `am-store` (test "row_import") due to 4 previous errors
   ```
2. `cargo nextest run -p am-e2e --test taint_rows_declared_read --test declared_rows_window --no-fail-fast` — 9 run, 2 passed, 7 failed:
   ```
   FAIL taint_rows_declared_read a_step_reads_every_row_of_its_declared_table_fenced
        one edge per row, in creation order  left: []  right: ["row:entries/…@1", "row:entries/…@1", "row:entries/…@1"]
   FAIL taint_rows_declared_read a_steps_next_attempt_rereads_its_table   left: 0  right: 3
   FAIL taint_rows_declared_read a_clean_rows_edge_is_clean_and_its_reader_tainted   panicked: an edge `row:entries/…@1`: []
   FAIL taint_rows_declared_read only_the_declared_tables_rows_reach_the_step   left: []  right: ["row:entries/…@1"]
   FAIL taint_rows_declared_read more_than_one_mib_of_rows_fails_the_step_before_it_starts   left: "succeeded"  right: "failed"
   FAIL taint_rows_declared_read named_rows_come_first_and_are_not_read_twice   left: [named row only]  right: [named, then the other two]
   FAIL declared_rows_window declared_rows_past_the_window_wait_with_the_overflow_question   left: "succeeded"  right: "waiting_human"
   PASS a_step_without_a_table_reads_no_row, an_empty_declared_table_adds_nothing  (rows 4 and 6 are guards: they hold today and must stay green)
   ```
3. `cargo nextest run -p am-e2e --test golden_so_far --test rule_golden_local --no-fail-fast -E 'test(a_tainted_row_in_the_declared_table_taints_everything_after_it) | test(the_command_and_the_recipes_exist) | test(the_checklist_names_the_command_and_its_variables)'` — 3 run, 3 failed:
   ```
   FAIL golden_so_far a_tainted_row_in_the_declared_table_taints_everything_after_it
        the golden snapshot differs at variant tainted-row:
          + step produce attempt 1 branch - succeeded taint 0   - … taint 1
          + delivery from step produce taint 0                  - … taint 1
          + item draft open step produce taint 0                - … taint 1
   FAIL rule_golden_local the_command_and_the_recipes_exist   `just golden-local` passes the seed rows: … golden-local templates/samples/company-a f1
   FAIL rule_golden_local the_checklist_names_the_command_and_its_variables   the checklist names the seeded test rows
   ```
4. `cargo nextest run -p am-app --test golden_local --no-fail-fast` — compile error naming the missing API:
   ```
   error[E0432]: unresolved import `am_app::cli::seed_test_rows`  --> crates/am-app/tests/golden_local.rs:56
   error: could not compile `am-app` (test "golden_local") due to 1 previous error
   ```
   With a throwaway stub of `seed_test_rows` in the test file only (reverted at once; to prove the rest type-checks and fails for the right reason): 23 run, 20 passed, 3 failed — `seed_rows_writes_the_files_rows_into_the_scratch_copy_only` and `a_missing_or_bad_seed_file_is_refused_and_no_row_is_written` (exit 2, "usage: agentic golden-local <template folder> <workflow>"), `seeding_is_refused_inside_the_repo_or_the_template` (no refusal). `agentic_run_never_seeds`, the usage test and the fixture test pass today (guards).
5. `cargo nextest run -p xtask --test check_deps --no-fail-fast -E 'test(import)'` — 2 failed:
   ```
   FAIL the_import_row_command_is_named_only_by_the_store_and_golden_local   the engine's driver: must fail:   (no rule yet; the allowed tree passes)
   FAIL the_shipped_tree_names_the_import_command_only_in_the_store_and_golden_local   am-store defines apply_row_import: []
   ```

API the tests fix (build exactly this):
- am-store: `pub struct RowImport { pub table_id: String, pub row_id: uuid::Uuid, pub data_json: String }` (Debug prints no data); `pub struct RowRef { pub row_id: String, pub bytes: i64 }` (Debug derivable: it holds no data); both re-exported at `am_store::`. `Writer::apply_row_import(&self, actor: Actor, import: RowImport) -> Result<(), StoreError>`: `Actor::Import { .. }` only; insert only (an existing row id refused); data a JSON object within `ROW_MAX_BYTES` / `ROW_MAX_COLUMNS`; refusals' `to_string()` hold no row data; writes version 1, taint `Tainted`, after-image actor = the Import actor, `run_id`/`step_run_id`/`seat`/`call_seq`/`tool_call_id` all `None`, op `insert`; one `row.written` entry: `actor.kind == "import"`, `target == "row:<table>/<id>"`, `args.op == "insert"`, `args.version == 1`, `args.taint` 1 or true, no data, no hash of it; chain verifies. `Reader::table_row_refs(&self, table_id: &str) -> Result<Vec<RowRef>, StoreError>`: creation order; `bytes == RowRecord.data.len()`; unknown table → empty.
- am-engine (behaviour, through `run_plan` / `continue_run`): a step with `table: Some(t)`, `grants ∋ table_write`, `t.team == seat_team` journals one `row` edge per current row of `t` (label `row:<table>/<id>@<version>`, `from_row` = current after-image seq, taint ≥ the row's), `plan.row_inputs` rows first, no duplicate; each row text in its own `Part::Untrusted` fence; the row's `prompt_parts` row kind `Untrusted`, `text: None`; attempt `Taint::Tainted`; empty table or no table → nothing, attempt clean; other-team declared table → no row edge (whether `run_plan` refuses or runs). Over `ROW_TEXT_MAX_BYTES = 1_048_576`: `RunOutcome.status == "failed"`, `reason` contains `1 MiB`, `1,048,576 bytes` and the table id, no row data; a Failure Inbox item; the attempt's `started_at` is `None`, no inputs, no prompt parts; no model call. Within the bound but past the window: `waiting_human` with one Question, no call; after `UseFallback` the fallback's request holds each row whole.
- am-app: `agentic golden-local <template folder> <workflow> [--seed-rows <file>]` (exactly that order; `--seed-rows` without a file, an extra argument, or the flag first → exit 2). On success it prints `agentic golden-local: seeded <n> test rows into table <id> of the scratch copy` on stdout. Seed file shape `{"table": "<id>", "rows": [{"row_id": "<uuid>", "data": {…}}]}`; every row is checked before any is written. Refusals (exit ≠ 0, no model call, no row written) name: the missing file's path; the bad row id (`not-a-uuid`); the row id whose data is not an object; the table the scratch project lacks; the file for not-JSON or no `rows`. `pub fn am_app::cli::seed_test_rows(places: &Places, identity: &dyn ProjectIdentity, root: &Path, template: &Path, seed: &Path) -> Result<usize, String>`: refuses (no folder made, nothing opened) a root inside the template or the repository, and a `places` whose state db would lie inside the repository; otherwise opens the project and returns the rows written (3 for the fixture). The seeded after-images carry `Actor::Import { source: "golden-local test rows" }`. `agentic run` refuses `--seed-rows` (its existing unknown-option refusal).
- justfile: `golden-local` recipe line contains `--seed-rows fixtures/golden-local/rows.json`. `docs/3.13-golden-local-checklist.md` contains "test rows".
- xtask check-deps: `apply_row_import` in shipped code only in `crates/am-store/src/` and `crates/am-app/src/golden_local.rs`; a finding names `<file>:<line>` and `apply_row_import` (call by method, split/spaced, by path with spaced `::`); an `as` or `type` alias of `RowImport` anywhere in `crates/` is a finding naming `<file>:<line>` and `RowImport`; allowed sites never appear as `<file>:` in the findings.

Superseded older tests: none identified before the read exists. When the declared-table read lands, the implementer runs `just check` and lists here every existing engine/e2e test whose `writing` step now starts on a non-empty declared table (now tainted, with row edges), changing only expectations the new read causes (plan, Code Map).

### Implementation (implementer, 2026-12-04, over 9881abf on `story/4-21`, main checkout, shared cache; no `cargo clean`, no copy, nothing committed)

No red-run test was weakened, skipped or deleted; every one passes as written.

**Built, as the API list fixes it:**
- **am-store** `rows.rs`: `RowImport` (hand-written `Debug`: table, row id, data byte count), `RowRef` (derived `Debug`, data-free), `apply_row_import` (own immediate transaction: `Actor::Import` only; insert only; `object()` and `within_caps()` reused from the seat path; a raw-length guard at 2 × `ROW_MAX_BYTES` before parsing; after-image version 1, taint 1, all provenance columns NULL, op `insert`; then `table_rows`; then `row.written` with `columns`, `op`, `taint`, `version`, never data), `Reader::table_row_refs` (`length(CAST(data AS BLOB))`, `ORDER BY created_at, rowid`). `lib.rs`: `Command::RowImport`, `Writer::apply_row_import`, re-exports, module docs.
- **am-engine** `row_inputs.rs`: `ROW_TEXT_MAX_BYTES = 1 << 20`; `declared_rows` (fresh: `table_row_refs` of the declared table and of any named row's table, the named rows' bytes plus the listed rows' bytes checked against the bound before any content is loaded; resumed: the rows of the journaled `row` edges labelled `row:<table>/…`, never a fresh listing; named rows excluded either way); `within_bound` (post-read total over every read part's text, covers slot rows); `rows_already_read` (see choice 2). `run.rs` `fn inputs_of` only: row list = `plan.row_inputs` + the declared table's rows when `table.team == seat_team` and `grants ∋ table_write`; then the one `read_rows` call; then `within_bound`; any refusal goes to `inputs.refused` (FailBeforeStart, Failure item). Words: "it reads N bytes of row text from table `T`, over the limit of 1 MiB (1,048,576 bytes) of row text an attempt reads; no row is cut, so the step does not start (…)".
- **xtask** `deps.rs`: `import_findings` — `apply_row_import` outside `crates/am-store/src/` and `crates/am-app/src/golden_local.rs` is a finding (`file:line:` and the token); an `as`/`type` alias of `RowImport` is a finding in every file; summary line and module docs say so.
- **am-app** `golden_local.rs`: `<template> <workflow> [--seed-rows <file>]` (exactly that order; anything else exit 2); the seed file is read and every row checked (UUID, no repeat, object, within the row caps) before anything is made; after `make_scratch`, `seed_test_rows` refuses a root or a state db inside the repository or the template (nearest existing ancestor canonicalised), a project with no `project_id`, a table the scratch snapshot lacks; then opens the project (`open_project`, `NoQuestion`), writes each row with `apply_row_import` under `Actor::Import { source: "golden-local test rows" }`, drops the project, and prints `agentic golden-local: seeded <n> test rows into table <id> of the scratch copy`. Checklist gains one line when seeded. `cli.rs` re-exports `seed_test_rows`. `Cargo.toml`: `serde_json` and `uuid` (workspace, Stack) in `[dependencies]`.
- `justfile` `golden-local` passes `--seed-rows fixtures/golden-local/rows.json` (plus a comment line); `docs/3.13-golden-local-checklist.md` gains the seeded-test-rows line.

**Implementer's choices (engineering, none changes an AD or owner answer):**
1. The over-bound words carry the listed byte total (a size, never data).
2. Rows the attempt already reads through a `rows` hand-off (delivered `row` edges in `inputs.rows`) are excluded from the declared-table read by table and row id, as slot rows are, so a step that both receives a delivered row and declares its table never gets a duplicate-label refusal. No dedicated test (no existing fixture hands rows into a step that declares the same table).
3. The seed file is checked twice (before the scratch copy is made, and inside `seed_test_rows`, which is the public API): a bad file makes nothing.

### Superseded expectations

Each changed only because a `writing` step (or fan-out branch) now reads its declared table's rows at its start; no other test changed.

| File | Test | Was | Now, and why |
|------|------|-----|--------------|
| `crates/am-app/tests/smoke_local.rs` | `a_second_run_reuses_the_project_and_the_runtime_folder` | second smoke run approved with `a` alone | the second run's step reads the row run 1 wrote, so it is tainted and its Review asks for the typed item id (story 3.4 condition 2); new helper `good_typing_the_id` types the open tainted item's id after `a` (read from the journal while the prompt waits); asserts the step is tainted |
| `crates/am-e2e/tests/engine/fanout_table_write.rs` | `two_branches_updating_one_row_at_one_version_one_lands_and_the_other_gets_a_stale_version_as_untrusted` | the winning branch stays `Clean` | each branch reads the shared row through its declared table, so the winner is `Tainted` and journals a `row` edge |
| `crates/am-e2e/tests/trust/taint_fanout.rs` | `a_tainted_branch_writes_only_the_declared_table_and_its_rows_are_tainted_at_rest` | the clean branch and its row stay `Clean` | the other branch is `Clean` (and its row clean) only if it journaled no `row` edge; if it started after the tainted branch's insert it read that row, is `Tainted`, and its row carries the taint (see Risk 1) |
| `crates/am-e2e/tests/trust/taint_rows_at_rest.rs` | `taint_never_falls_on_a_clean_rewrite` | the rewriting step stays `Clean` | it reads the tainted row through its declared table: `Tainted`, with a tainted `row` edge; the row/after-image assertions are unchanged |
| `crates/am-e2e/tests/trust/taint_rows_no_read_path.rs` | `no_row_content_reaches_a_later_model_request` | no canary anywhere in B's (`revise`) requests | B declares `entries`: each canary is in B's requests exactly once, only inside its row's fence `row:entries/<id>@1`, never system; A and C unchanged |
| same | `no_step_input_names_a_row` | B's inputs name no row; B `Clean` after a clean producer | B journals exactly one `row` edge per row (`@1`, `from_row` set, no step run or item) and is `Tainted` either way; C unchanged |
| same | `the_slot_is_the_one_read_path_and_it_fences_and_taints` | A's, B's and C's inputs name no row | B's `row` edges name only its declared table; A and C unchanged; module docs say the declared table is the second fenced, tainting read path |

**Risk 1 (for the manager):** fan-out branches that declare the same table read each other's rows if a sibling's write commits before their attempt starts, so a sibling's taint depends on start order. It is AD-10-correct (taint never launders) and ran the same way in 6 of 6 repeated runs, but `taint_fanout`'s expectation is written to hold either way.

**Size (owner rule: code and test lines apart; `git diff --numstat 9881abf` plus untracked files):**
- **Code (src, justfile, docs):** +661 / −18. am-app `golden_local.rs` +275/−7, `cli.rs` +1/−1; am-engine `row_inputs.rs` +165/−2, `run.rs` +28/−4; am-store `rows.rs` +120, `lib.rs` +25/−1; xtask `deps.rs` +43/−2; `justfile` +3/−1; checklist doc +1. Manifests: am-app `Cargo.toml` +7 (3 the tester's dev-dependency, 4 mine), `Cargo.lock` +2. Fixture `fixtures/golden-local/rows.json` 32 (the tester's). Within the plan's 450–650 estimate (slightly over), far under the ~4,000 stop.
- **Tests:** the tester's red-run lines +2,010/−4 (new `taint_rows_declared_read.rs` 554, `declared_rows_window.rs` 196, `row_import.rs` 350; `golden_local.rs` +628/−4, `check_deps.rs` +166, `golden_so_far.rs` +93, `rule_golden_local.rs` +12, am-e2e `Cargo.toml` +11). Mine, superseded expectations only: +162/−33 (`smoke_local.rs` +41/−1, `fanout_table_write.rs` +15/−3, `taint_fanout.rs` +16/−3, `taint_rows_at_rest.rs` +18/−5, `taint_rows_no_read_path.rs` +72/−21).

**Verification:**
- `cargo nextest run -p am-store --test row_import`: 7/7.
- `cargo nextest run -p am-e2e --test taint_rows_declared_read --test declared_rows_window`: 9/9.
- `cargo nextest run -p am-e2e --test golden_so_far`: 17/17, snapshots unchanged (no `golden/` file changed).
- `cargo nextest run -p am-app --test golden_local`: 23/23.
- `cargo nextest run -p xtask --test check_deps` with `rule_golden_local`: 68/68; `cargo xtask check-deps` passes.
- `just check`: exit 0 — fmt-check, clippy `-D warnings`, nextest 3,151 run, 3,151 passed, 8 skipped; doctests; check-deps, check-forbid, denylist, runtime-paths, fixed-hosts, seam-guard, register; `agentic validate` 0 errors (company-a 0 warnings).
- `git status --short templates/`: empty.
- Not run: `just golden-local` on a real Ollama (owner step; DR-275 stays open).

### Open owner question: fan-out branches on one declared table (coordinator, 2026-12-04)

Fan-out branches that declare the same table read its rows at each branch attempt's own start. So a branch that starts after a sibling's `table_write` has committed reads that row and is tainted. A branch that starts earlier does not, so a branch's taint can depend on start order. Taint only ever errs toward more taint, never less (AD-10). Not changed in this story; the owner decides.

- **(a) As built:** each branch reads the table's current rows at its own start, as AD-36 says for every attempt. Taint can differ by start order. The `taint_fanout` test pins the invariant "a branch is tainted if and only if it journaled a `row` edge".
- **(b) One snapshot per fan-out:** every branch reads the same snapshot, taken when the fan-out starts, so taint is deterministic.
  - The engine pins each listed row's after-image `seq` once, at the fan-out's start, and journals it so resume reads the same images.
  - Each branch then reads those pinned images through `read_rows`, as `read_delivered` does for hand-offs.
  - Rough size: about 250 to 400 code lines, possibly a small migration to journal the pin, and about 300 to 500 test lines. It also needs an AD-36 wording change, because "current rows at each attempt's start" would no longer hold for branches.
- **Recommendation: (a) for v0.1.**
  - It matches AD-36 and AD-10 as written.
  - The variance only ever adds taint, which is the safe direction.
  - It touches no AD.
  - (b) can follow later as its own story if the owner wants deterministic branch taint.

### Review fixes (implementer, 2026-12-04)

- `run.rs` `run_step`: the `RowRefused` re-read-once guard now covers any attempt that reads rows (slot rows, or a declared table within the grant, through the new `declared_table_read`, the same test `inputs_of` uses). Tests: `a_declared_row_that_moves_before_the_start_is_read_again_once`, `a_declared_row_that_moves_again_fails_the_step_in_words` (`taint_rows_reader_start.rs`, the 3.22 clock seam).
- `row_inputs.rs` `declared_rows`: the pre-check counts only the declared-table rows it will read; `named` (slot rows, delivered rows) only excludes duplicates; `within_bound` stays the post-read check. Choice 1's word "listed byte total" unchanged.
- `row_inputs.rs` in-crate test `a_resumed_attempt_reads_its_journaled_declared_rows_only` (raw SQL rig; no check-deps exemption).
- `golden_local.rs` `seed_test_rows`: also refuses a root or state db inside the nearest ancestor of the canonical template holding `.git`.
- `fixtures/golden-local/rows.json`: `item_id` is now `golden-local test row N` (plan Boundaries); `crates/am-app/tests/golden_local.rs` `the_seed_fixture_holds_three_labelled_test_rows_of_the_sample_table` checks that phrase (was `golden-local-test-row`), the one test line changed to match the plan.
- `crates/am-app/Cargo.toml`: the redundant `serde_json` dev-dependency removed.
- Round 1 fixes checked before round 2 (2026-12-04): two tests added where a fix had none. `seeding_is_refused_inside_another_checkout_of_the_template` (`crates/am-app/tests/golden_local.rs`) covers the `.git` ancestor check. `only_the_declared_rows_it_reads_count_before_the_read` (in-crate, `row_inputs.rs`) covers the pre-check that counts declared rows only.

### Review fixes, round 2 (2026-12-04)

- `run.rs` `inputs_of`: an attempt is resumed, and reads only its journaled rows, only when it is `running` and has started (`started_at` set, the same test `drive` uses). A fan-in that a person's Continue moved to `running` before its start now lists and reads its declared table's rows fresh. Before, it started silently with none. The red run failed with `left: []`. Test: `a_fan_in_started_by_continue_reads_its_declared_tables_rows` (`crates/am-e2e/tests/engine/fanout_branch_failure.rs`).
- `xtask` `deps.rs`: `seed_test_rows` may appear in shipped code only in `golden_local.rs` and its re-export in `cli.rs`. A planted call in am-app's `run.rs` fails, naming the file, the line and the token (`check_deps.rs`).
- `golden_local.rs` `lies_inside`: a path none of whose ancestors resolves is taken as inside, so seeding fails closed. In-crate test: `a_path_that_does_not_resolve_is_taken_as_inside`.
- `crates/am-app/tests/golden_local.rs`: the not-a-uuid case's `item_id` is now `golden-local test row 9`, so the check for "no row data in the words" can catch a leak.

## Plan Change Log

## Review Triage Log

### 2026-12-04 — Review pass (round 1, Opus quick lens)
- verdicts: 9 findings — high 1, medium 3, low 4, false 1, maybe-false 0
- findings:
  - `high` `patch` run_step's RowRefused retry guard covers only slot rows; a declared-table row moved between `inputs_of` and `StartAttempt` returns a raw StoreError — verified at run.rs L2779 (`if !step.row_inputs.is_empty()`); fix: guard every attempt that reads rows.
  - `medium` `patch` The 1 MiB pre-check counts a hand-off's delivered rows at their current size, which the post-read check never counts, and words name only the declared table — verified in `declared_rows`'s byte sum over `named`; fix: delivered rows only exclude duplicates.
  - `medium` `patch` The resumed-attempt branch of `declared_rows` has no test — verified (no resume test in the new files); fix: in-crate unit test.
  - `low` `reject` taint_rows_at_rest's clean-rewrite test no longer isolates the row taint floor — the floor stays covered at the store level (`crates/am-store/tests/rows.rs` `row_taint_only_rises`, `a_rows_taint_never_falls_by_its_own_guard`); an engine writer of a declared table is now always tainted by its read, so the engine scenario cannot exist.
  - `false` `reject` taint_fanout's expectation depends on start order — the assertion is "the branch is tainted iff it journaled a row edge", which is AD-10's rule itself, not a weakened check; either order is a correct outcome.
  - `medium` `patch` seed_test_rows's repository check uses the build-time path and fails open when it cannot be canonicalized — verified (`lies_inside` returns false on canonicalize error); fix: also refuse inside the nearest `.git` ancestor of the template.
  - `low` `reject` A store refusal partway through seeding leaves earlier rows in the scratch copy — every row is pre-checked before any write; a mid-way refusal needs a fresh scratch db to already hold the id, and the scratch copy is disposable; the fix would need batching across transactions.
  - `low` `patch` Fixture `item_id`s do not contain the phrase `golden-local test row` — direct correction of the fixture.
  - `low` `patch` serde_json is in both [dependencies] and [dev-dependencies] of am-app — direct deletion.

### 2026-12-04 — Review pass (round 2, Opus quick lens; last allowed round)
- verdicts: 5 findings — high 0, medium 0, low 3, false 0, maybe-false 2
- findings:
  - `maybe-false` `defer` Rows delivered by a `rows` hand-off are not counted toward the 1 MiB bound. In `inputs_of`, a step that takes a delivery returns at `hand_off_input` (run.rs ~L2167) before the declared-table read, so the claimed delivered-plus-declared total does not arise. A delivered payload alone over 1 MiB goes through 3.15's pre-existing `read_delivered` path, not this story's read. Deferred as medium (unverified); a test with a `rows` hand-off over 1 MiB would settle it.
  - `maybe-false` `reject` A delivered row hides the declared table's current row. The early return above means the declared read is skipped whenever a delivery is read, so `rows_already_read` only matters for a delivery `hand_off_input` declines. Showing that path carries rows would settle it; if true it would be low.
  - `low` `reject` The import command does not check the table's declared columns, types or status values. Its only caller is golden-local's dev seeding from a checked-in fixture, which is valid and tested. Checking columns would add a second validator beside am-tools' `table_write`, which is more complexity than this case warrants.
  - `low` `patch` The argument parser accepts `--seed-rows` as the workflow. Fixed with `!workflow.starts_with("--")` in the 4-argument pattern; am-app `golden_local` 24/24 and clippy pass.
  - `low` `reject` The stdout line re-reads the seed file for the table id. It matters only if the file changes mid-command, and only for the printed line; avoiding the re-read would change a public test-facing signature.
- Second pair of round-2 reviewers (Opus; engine/store and app/xtask), merged into this round. Verdicts: 7 findings: medium 2, low 4, false 1.
  - `medium` `patch` A fan-in that a person's Continue starts (`running`, `started_at` NULL) is treated as resumed, so `declared_rows` reads only its (empty) journal and the step silently starts without its table's rows. That fails open: the DR-275 symptom. Verified at `run.rs` L2018 (`run_step` for `Running` with no start). Fix: resumed only when `started_at` is set. Test added (red, then green).
  - `medium` `patch` `seed_test_rows` is public and re-exported, and check-deps watched only `apply_row_import`, so another am-app command could seed a real project without naming the import command. Not reachable today. Fix: a check-deps token rule for `seed_test_rows` (only `golden_local.rs` and `cli.rs`), with a planted-call test.
  - `false` `reject` Delivered rows plus declared rows can pass 1 MiB together. A step that reads a delivery returns at `hand_off_input` (`run.rs` ~L2167) before the declared-table read, so the two never combine. This also settles the earlier `maybe-false` items above.
  - `low` `defer` The pre-read check counts stored `data` bytes. The post-read `within_bound` counts the `printable_unescaped` text, which can be smaller, so slot rows are bounded by their unescaped text. Declared rows stay bound by stored bytes before any load. Logged for a later story; no row is cut either way.
  - `low` `patch` `lies_inside` fell back to the raw path when no ancestor resolved (`..` past a missing folder). It now fails closed. In-crate test added.
  - `low` `reject` The success line re-reads the seed file. Same as the item above.
  - `low` `patch` The not-a-uuid test row used a hyphenated label that the no-data check cannot catch. It now uses the spaced label.
- Left open after the last round (not changed): a step that reads a hand-off delivery skips its declared-table read (the early return above). So a receiving step that also declares a table does not see that table's rows at its start. That predates this story's code path, and AD-36's wording for such steps is the owner's call. Recorded here for the coordinator; it is not fixed in this story.

## Design Notes

- **Why list ids then read each:** keeps 3.22's single content read site (`row_snapshot` in `read_rows`); the new reader `table_row_refs` returns ids and byte sizes only (data-free, like `row_receipt`), so the byte bound is checked before any row content is loaded (a table may be large; no row cap).
- **Why a sibling import command instead of widening `apply_row_write`:** the seat command's journal checks (attempt, call key, Seat actor) stay untouched; `apply_row_import` is the AD-21 "later Import write path" with its own named call site, the same tables, triggers and caps. Engineering choice (owner rules: internal layout).
- **Seed file on the command line:** keeps table/row nouns out of `crates/` (AD-23); `just golden-local` names the fixture. Fixed row ids so a FakeLlm script can update a seeded row by id.
- **Within-grant test equals ToolGate's offer test** (own team, `table_write` granted), so a step reads exactly the table it may write; granted (other-team) reads stay epic 7 story 2's.
- **Retry** is taken as the step's next attempt (loop-back), which re-runs `inputs_of`; a call retry within one attempt shares the attempt's taint already.
- **Size:** code ~450–650 lines; tests ~900–1,200 lines. Far under the ~3,600-line stop.

## Verification

**Commands:**
- `cargo nextest run -p am-store --test row_import` -- pass
- `cargo nextest run -p am-e2e --test taint_rows_declared_read --test declared_rows_window --test taint_rows_reader --test taint_rows_reader_fence --test taint_rows_reader_start --test taint_rows_no_read_path --test taint_rows_declared_table` -- pass (use the actual `[[test]]` names)
- `cargo nextest run -p am-e2e --test golden_so_far` -- pass
- `cargo nextest run -p am-app --test golden_local` -- pass
- `cargo nextest run -p xtask --test check_deps` and `cargo xtask check-deps` -- pass
- `just check` -- green
- `git status --short templates/` -- empty

## Auto Run Result

- **Summary:** a step that declares a table within its seat's team grant reads that table's current rows at each attempt's start, through 3.22's one read site. Each row's text is fenced as UntrustedData and taints the attempt. Over 1 MiB of row text, the step fails before it starts, in words naming the limit; no row is cut. `agentic golden-local --seed-rows <file>` seeds labelled test rows into the scratch copy only, through the new store command `apply_row_import` under `Actor::Import`, tainted at rest; check-deps allows that command only in am-store and `golden_local.rs`. `just golden-local` passes `fixtures/golden-local/rows.json`.
- **Files changed:**
  - `am-store` `rows.rs` and `lib.rs`: `RowImport`, `RowRef`, `apply_row_import`, `table_row_refs`.
  - `am-engine` `row_inputs.rs` and `run.rs`: `declared_rows`, `within_bound`, `declared_table_read`, the retry guard.
  - `am-app` `golden_local.rs`, `cli.rs`, `Cargo.toml`: seeding.
  - `xtask` `deps.rs`: the Import call-site rule.
  - `justfile`, the checklist doc, and the fixture.
  - Tests are listed in the Red run section.
- **Review:**
  - Round 1: 6 fixes (1 high, 3 medium, 2 low), 3 rejected.
  - Round 2 (last round; two passes merged): 5 fixes (2 medium, 3 low), 1 deferred (low), 4 rejected or false. The delivered-rows bound turned out not reachable (early return).
- **Follow-up review recommended:** false. This was the last allowed round; what is left is logged above.
- **Verification:**
  - `just check` exit 0 after the round 2 fixes: nextest 3,158 passed, 8 skipped; check-deps and validate clean.
- **Residual risks:**
  - The fan-out owner question above.
  - A hand-off-receiving step skips its declared-table read (logged in round 2).
  - The pre-read and post-read checks measure different byte counts (deferred, low).
  - DR-275 stays open until the owner's golden-local run on Ollama.
