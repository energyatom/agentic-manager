---
title: 'Refactor sweep'
type: chore
ticket: 12
created: '2026-12-03'
status: built
baseline_revision: '2fe77d5'
route: full
route_source: manager
risk: low
review: ''
review_source: 'owner, 2026-12-03: scope is the register items due at 3.12, known flaky tests and the commit hook firing only on a real git commit; anything bigger becomes its own story'
lenses_ran: []
review_loop_iteration: 0
context:
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/tickets.toml'
warnings:
  - 'Two builders: this part (Sonnet) is cleanup, flaky tests, the CI record and the commit hook. The money and security register items go to a separate Opus builder after it (Opus part, pending, below). The Opus part is built (below).'
  - 'Several items the manager named were already fixed in their own PRs before this story started (DR-094 in #54 and #76, the rule_15 race in #40, the row canary in #51 and #64, the unreachable-project flake in #61). This plan verifies them under load, closes what the register still holds open, and changes only what is still timing-dependent.'
deferred: []
---

<intent-contract>

## Intent

**Story:** 3.12, epic 3 entry 12, "Refactor sweep" (`hitl = false`, risk low). The ticket's description and verify are the spec. Owner scope, 2026-12-03 (verbatim): "Scope: register items due at 3.12, known flaky tests, and making the commit hook trigger only on a real git commit, not on matching words. Anything bigger becomes its own story."

**Approach:** tests first for each item; no new behaviour in the product; no new dependency; nothing in the architecture or tickets changed.

## Opus part

Money and security register items, built by a separate Opus builder after the Sonnet part: DR-129, DR-130, DR-178, DR-184, DR-186, and a review of S5 (the `rule_12` bounds).

### Tests (Opus part, written first)

- **O1, DR-130** `xtask/tests/seam_guard.rs::a_manifest_target_however_spelled_is_checked`: a `[lib]`/`[[bin]]` `path` or `build` outside the scanned files is a finding however TOML spells it (a literal string, an inline-table `lib`, a dotted `lib.path`, an array of inline-table `bin`s, `[ lib ]`, `[["bin"]]`, a dotted `package.build`, a literal-string `build`), and a value the check cannot read (an escape, a multi-line string) is a finding; the default places spelled either way, dependency `path`s and `[[test]]` paths pass.
- **O2, DR-178** `am-store/tests/documents.rs::a_table_or_seat_id_outside_the_id_rule_never_starts` (a table, or a seat with or without writes, holding a space, `/`, U+202E, U+200B or a capital: the attempt does not start, nothing written) and `am-engine` `run::tests::a_seat_or_table_id_outside_the_id_rule_is_refused` (`check_writes` refuses the same ids in a plan before anything is written).
- **O3, DR-186** `am-store/tests/ledger.rs::a_seated_attempt_never_reserves_without_a_team`: an empty or blank team on an attempt that journaled a seat is refused in words with nothing written; an attempt with no seat (the spike) still reserves with no team.
- **O4, DR-184** `am-engine/tests/journal.rs::the_reserved_week_is_the_workflows_timezone_and_week_start`: the spike executor's reservation takes its week in the workflow's timezone (UTC+14 here) and `week_start` (one whose week differs from the UTC Monday week now), from a `RunMoney` like the run driver's.

### Red run (Opus part)

Opus builder, 2026-12-03, on the Sonnet part's uncommitted tree; no `src/` code changed yet (O2's engine test is a `#[cfg(test)]` addition to `am-engine/src/run.rs`'s test module).

- O1: `cargo nextest run -p xtask --test seam_guard -E 'test(a_manifest_target_however_spelled_is_checked)'`: **fails**, first case "a literal-string [lib] path: a finding naming crates/am-app/Cargo.toml and [\"path\"]; found []".
- O2: `am-store::documents a_table_or_seat_id_outside_the_id_rule_never_starts` **fails** ("table \"summary table\": refused"); `am-engine run::tests::a_seat_or_table_id_outside_the_id_rule_is_refused` **fails** (a bad table id passes `check_writes`).
- O3: `am-store::ledger a_seated_attempt_never_reserves_without_a_team` **fails** ("team \"\" on a seated attempt is refused").
- O4: `am-engine --test journal` does not compile: no field `money` on `LinearWorkflow`.

## Items (this part)

| # | Item | State at start | This story |
|---|------|----------------|------------|
| 1 | DR-094, user-store reader race | Fixed in #54 (09f0414): `check()` reads in one deferred read transaction, with a unit test through a seam (`a_first_migration_between_the_reads_is_not_a_foreign_file`) and a 150-round sweep. Hang bounded in #76 (fe0bb8d). | `check_database` gets the same interleaving test through a test-support seam (S1); loaded runs; register closed. |
| 2 | DR-035, identity_tools hanging-tool flake | Open: one limit for all three tools. | Per-tool limits by constructor (`with_tool_limits`); the test gives `stat` 60 s and `diskutil` 3 s (S2). Production unchanged: 10 s each. |
| 3a | `rule_15_inbox::a_second_resolve_is_refused` | Fixed in #40 (a79f0d6, DR-171 closed): `Reader::snapshot`, one read transaction for the precheck. | Verified under load only. |
| 3b | `rows_table_write` canary | Fixed in #51 by dropping `at` from the check (am-store twin in #64). | Canary `-7.125` replaces `2.5`; the whole entry, `at` included, is checked again (S3). |
| 3c | `user_accounts` unreachable project | Fixed in #61 (ba494c0): the test freed an inode that Linux reused. | Verified; cause recorded below. |
| 3d | wall-clock resume tests | Real-time bounds (1.2 to 2.8 s) failed under load at 1.08 s and 3.725 s. | Paused tokio time with the store writer clock on it (S4). |
| 3e | `rule_12_stream`, `rule_12_redaction` | Failed under concurrent load, 2026-12-03. | See S5. |
| 4 | macOS CI job cancelled with no log | | Cause named with run ids (CI record below); no workflow change. |
| 5 | Commit hook word match | Fires on any tool_input holding the words `git` and `commit`. | Parses the command (S6). |
| 6 | Other register entries due at 3.12 | | DR-035 and DR-094 here; DR-129, DR-130, DR-178, DR-184, DR-186 in the Opus part (below). |

## Tests (written first)

- **S1** `am-store/tests/user_first_open_race.rs::a_first_migration_between_the_project_checks_reads_is_accepted`: a full first migration (`Store::open`) commits between `check_database`'s `application_id` and `user_version` reads, on a new file (opened `immutable`) and on a WAL file; the check passes and the store then reads as migrated. Needs `am_store::testing::check_database_with` (test-support seam).
- **S2** `am-app/tests/identity_tools.rs::a_hanging_tool_is_stopped_at_the_limit_and_named` rewritten on `MacosIdentity::with_tool_limits` (stat 60 s, diskutil 3 s, scutil 60 s); it took at least 3 s and under 25 s (the stub sleeps 30 s), names `diskutil-hangs` and "no answer within 3 s". New `one_limit_applies_to_every_tool` (`limits()`, production `[10 s; 3]`). `the_production_adapter_uses_the_real_tools_and_ten_seconds` unchanged.
- **S3** `am-e2e/tests/engine/rows_table_write.rs` and `am-store/tests/rows.rs`: amount `-7.125`; the whole `row.written` entry is searched. "-7." cannot occur in an RFC 3339 time (after a `-` comes a month or day digit 0 to 3), a UUID (no `.`) or a hex hash.
- **S4** `resume_attempt::the_down_time_does_not_count_against_the_wall_clock` and `resume_review_round2::a_second_resume_does_not_count_the_first_resumes_down_time`: `#[tokio::test(start_paused = true)]`, and the rig's new `writer_clock_on_paused_time()` sets `am_store::testing::set_writer_clock` to the paused clock (read inside the runtime's context from the writer thread), so journal times and the engine's deadline share one virtual clock. Bounds narrowed from 1.2 to 2.8 s to 1.99 to 2.05 s.
- **S6** `.claude/hooks/test_check_before_commit.py` (run with `python3 -I`), with a fake `just` on PATH that logs where it ran and its `CARGO_TARGET_DIR`: false positives (`gh pr merge … --subject '…commit…' && git worktree remove`, `gh run list --commit "$(git rev-parse HEAD)"`, `--match-head-commit $(git rev-parse HEAD)`, `git log | grep commit`, `git commit-tree`, `echo 'git commit'`, words in the description); real commits (plain, absolute path, env prefix, `env`, `-c k=v`, `--no-pager`, `--git-dir`/`--work-tree`, `-C dir`, inside `&&`/`;`/`||`/`|`/newlines/heredoc, `( … )`, `$( … )`, backticks, `{ …; }`, `bash -c`, `sh -lc`, `zsh -c`, `eval` quoted and bare, `xargs`, a multi-line `-m`); unparseable input with the words is gated; no `command` field falls back to the words; the worktree reroute and the main checkout's shared target; a red gate blocks.

### Red run

Build agent, 2026-12-03, branch `story/3-12` at `2fe77d5`, no `src/` file touched (`git diff --name-only -- '*/src/*'` empty).

- `python3 -I .claude/hooks/test_check_before_commit.py` against today's hook: 18 tests, **5 fail**, the false positives (`test_merge_then_worktree_remove_is_not_a_commit`, `test_gh_run_list_commit_flag_is_not_a_commit`, `test_match_head_commit_flag_is_not_a_commit`, `test_other_git_subcommands_naming_commit_are_not_a_commit`, `test_words_in_the_description_are_not_a_command`). The 13 real-commit, reroute and payload tests pass: the word match over-gates, so every real commit was already gated. While writing this test, the hook itself fired on the agent's own edit command, which held the words in a Python string (the bug this item fixes).
- `cargo nextest run -p am-store --test user_first_open_race`: does not compile, `cannot find function check_database_with in module am_store::testing` (S1).
- `cargo nextest run -p am-app --test identity_tools`: does not compile, no `MacosIdentity::with_tool_limits`, no `limits()` (S2).
- S3 and S4 are test-only and pass at once on today's code (`rows` 103 of 103; `rows_table_write`, `resume_attempt`, `resume_review_round2` targets 3 of 3, the two resume tests in 0.14 s and 0.23 s instead of about 11 s). Their red evidence is the load failures recorded above; S4's sensitivity is shown by a mutation in the build section.

</intent-contract>

### Build (Opus part)

Opus builder, 2026-12-03, after its red run above; no `cargo clean`, no workspace copy, no new dependency, nothing committed.

- **O1, DR-130 (closed).** No `mod`-tree walker: `#[path]`, `include!` and `macro_rules!` are already refused in shipped source, so by rustc's rules a module reaches only files under its crate's `src/`, all of them scanned. The one remaining way for the build to compile a file outside the scanned set is a manifest target. `xtask/src/shipped.rs::manifest_targets` read only `path = "…"` under a literal `[lib]`/`[[bin]]` header and `build = "…"` under `[package]`. It now joins headers (spaces and quotes removed) and dotted keys into one key path. It checks `lib.path`, `bin.path` and `package.build` however spelled, and fails closed on an inline-table or array `lib`, `bin` or `package`, and on a value that is not a one-line string with no escape. Dependency `path`s and `[[test]]` paths are not targets. Residual, recorded: a proc-macro dependency could read files itself; no such dependency exists, and adding one is a Stack change.
- **O2, DR-178 (closed).** `am-store/src/lib.rs::check_writes`: a named seat and a table must satisfy `am_domain::config_names::is_config_id`, the rule document ids already follow (it was "not blank and no control character" for tables, and nothing for seats). `am-engine/src/run.rs::check_writes`: the same rule for a step's named seat and declared table, before anything is written. The words name no model text. Config-built plans already have kebab-case ids, so only hand-built plans are affected.
- **O3, DR-186 (closed).** `ReserveCall` in the writer: when `team` is blank, the attempt's journaled `seat` is read; if the attempt has a seat, the reservation is refused in words, with nothing written. The spike's attempts journal no seat (a NULL, story 3.6) and still reserve with no team. A non-blank team was already required to be a config id (3.7, M3).
- **O4, DR-184 (closed).** `am_engine::journal::LinearWorkflow` takes `money: RunMoney` (the run driver's type: rate, timezone, `week_start`) in place of `rate`, and the reservation's week is computed in them; `journal.rs` names no timezone. The spike (`am-app/src/spike.rs`) passes `TimeZone::system()` and company.yaml's default `week_start` (Monday). Its rate is the price list's base currency through `prices::USD` and `prices::ONE_USD` (now `pub(crate)`), not a literal: the spike has no company, so it has no company currency. The test sites that build a `LinearWorkflow` (three e2e files, the engine's own) were updated.
- **DR-129 (named for a new story, below).**
- **S5 review: the `rule_12` time bounds.** Finding: the relative bound alone weakens the proof. A regression that makes the benign twin slow too would pass, for example a scan that is quadratic in the input's size whatever it holds. Only the 120 s hang guard would remain, which a moderately superlinear scan (say 10 s for each) passes. The original 2 s and 5 s bounds caught it. Kept the relative bound and added an absolute ceiling in `support/bounded.rs`: `CEILING` = 30 s on the best of the three hostile runs, and both must hold. That is 40 to 500 times the measured 0.06 to 0.72 s, so load does not reach it, and still about 36 times below the review's 18-minute quadratic megabyte, so a quadratic scan fails it. The proof that matters (linear, not quadratic, on a hostile megabyte) is kept without the fixed 2 s/5 s numbers. No owner question: the gap between linear and quadratic here is four orders of magnitude, and 30 s sits well inside it.

### Build

Build agent, 2026-12-03, after the red run above; no `cargo clean`, no workspace copy, no new dependency, nothing committed.

- **S1, DR-094.** `am-store/src/lib.rs`: `check_database` calls a private `check_database_with(path, after_first_read)`; `am_store::testing::check_database_with` (test-support only) exposes it. No behaviour change: `check_database` reads `application_id` then `user_version`, and accepts id 0, so the only mixed state it can read (id 0 from before a first migration, the new version from after it) is one it must pass. The evidence is S1 passing on both the `immutable` path and the WAL path. The user store's own fix (one read transaction) is #54's and is unchanged.
- **The 36-minute hang** (`the_project_store_check_is_not_fooled_by_a_first_migration`, PR #74, 2026-12-02). Cause, from #76's diff: the writer thread's `Store::open(..).unwrap()` could fail at once with `SQLITE_BUSY` (no busy timeout before the WAL switch; a deferred first-migration transaction that read and then wrote), so the thread panicked before setting `done`, and the reader loop waited on `done` for ever. #76 set the busy timeout first, made the migration transactions IMMEDIATE, set `done` on drop (`DoneOnDrop`), gave each round a 30 s deadline and gave nextest a per-test stop (`slow-timeout` 60 s, `terminate-after` 5). Today every wait in the test is bounded. Measured here: `Store::open` of a fresh project store takes about 85 ms alone and 130 ms against the reader loop (full sync on every migration), so 150 rounds took 20 s on a quiet Mac, a load-dependent risk near the 300 s stop. The project sweep now runs 50 rounds (`PROJECT_ROUNDS`); S1 pins its exact interleaving. The user-store sweep keeps 150 (about 4 ms a round).
- **S2, DR-035.** `am-app/src/identity.rs`: `MacosIdentity` keeps one limit per tool (`limits: [Duration; 3]`); `with_tools(.., limit)` sets all three as before; new `with_tool_limits`; `limit()` returns the longest (the one limit in production), `limits()` all three. `macos()` and `TOOL_LIMIT` (10 s) unchanged; `the_production_adapter_uses_the_real_tools_and_ten_seconds` passes unchanged.
- **S3, row canary.** Test-only (above).
- **S4, wall-clock resume tests.** Test-only; rig helper `writer_clock_on_paused_time()` in `am-e2e/tests/engine/support/resume.rs`. Mutation check (restored afterwards, `git diff` of `am-engine/src/resume.rs` empty): with the used time ignored (`saturating_sub(used * 0)`) both tests fail ("3s"); with an earlier resume's down-time counted (the `asks` loop disabled in `used_time`), `a_second_resume…` fails.
- **S5, rule_12 bound tests.** The two targets are 33 tests; the only timing-dependent ones are five fixed wall-clock bounds (2 s and 5 s; measured 0.06 to 0.72 s on a quiet Mac, so 7 to 30 times headroom, which two concurrent `just check` runs can eat). The failing test of 2026-12-03 was not recorded; these five are the only candidates (the rest are deterministic). New `am-e2e/tests/trust/support/bounded.rs::linear_against`: the hostile input is timed against a benign input of the same size through the same code, best of three each, interleaved; it fails above 50 times the benign time (counted as at least 20 ms), and a 120 s hang guard remains. Measured ratios: 0.6 to 4.6 (`s-` redact 310 ms against 67 ms; PEM headers 69 against 57; lone headers 185 against 72; 100,000 lines 204 against 154; 40,000 pushes 39 against 60). The review's quadratic case took about 18 minutes, over 10,000 times its twin. Tests changed: `rule_12_redaction::a_hostile_megabyte_redacts_within_a_fixed_bound` (three timings, including the error-body path), `…_of_pem_headers_redacts_within_a_fixed_bound`, and `rule_12_stream`'s `forty_thousand_small_pushes…`, `a_hundred_thousand_short_lines…`, `a_megabyte_push_of_lone_headers…`. Their assertions on content are unchanged; the names keep "bound". A deliberate change of what "bound" means (relative, not absolute); the owner may prefer the absolute bounds back with more headroom.
- **S6, the commit hook.** `.claude/hooks/check_before_commit.py` rewritten; `check-before-commit.sh` and `.claude/settings.json` unchanged. It parses only `tool_input.command`: here-document bodies are taken out first (parsed as a script only when a shell, `eval`, `source` or `.` reads them; a body that never ends is unreadable); shlex with `;&|()<>`, newline and backtick as punctuation; simple commands split at those; assignments, redirections and wrappers (`env`, `command`, `exec`, `nohup`, `time`, `sudo`, `xargs`, `nice`, `timeout`, `!`, `{`, `if`/`then`/`do`/…) skipped; `bash|sh|zsh|dash|ksh [-o x] -c "<script>"` and `eval …` parsed in turn (depth 6); `$( … )` and backticks inside a double-quoted word parsed too; git's options before the subcommand read (`-C <dir>` sets the tree, `-c k=v`, `--git-dir`, `--work-tree`, …). Fail-closed: an unparseable command, too deep a nesting, or a payload with no `command` string is gated when its text holds the words `git` and `commit`, exactly as before (with the old `-C` reading). The worktree `CARGO_TARGET_DIR` reroute is kept, per target tree. 21 tests pass (`python3 -I .claude/hooks/test_check_before_commit.py`); `test_check_cargo_target.py` still passes. While building, the old hook fired twice on this agent's own edit commands (Python strings holding the words); after the rewrite, the register edit below (a here-document holding "commit" followed by `git diff`) passed through without a gate.
- **Register.** DR-035 and DR-094 closed (commit pending).

### CI record: the cancelled macOS job (for the owner's `Decision:` line)

Cause: GitHub's hosted macOS arm64 runner capacity. Each cancelled `macOS arm64 (just check)` job ran exactly 15 minutes with no step log, and carries GitHub's annotations "The job was not acquired by Runner of type hosted even after multiple attempts" (failure) and "Due to capacity constraints, jobs targeting macOS arm64 runners may experience longer queue times" (notice). Re-running the failed job passed each time. Not a test hang, a timeout or a concurrency cancel (the workflow has no `concurrency:` group; `timeout-minutes: 45`).

| PR | Run id (attempt 1 cancelled) | Job id | Re-run |
|----|------------------------------|--------|--------|
| #26 (2026-11-23, the ticket's original cases) | 45223685972 (push), 45224489622 (push), 45236055709 (pull_request) | 137864396999, 137867212461, 137907963879 | passed |
| #28 (2026-11-23) | 45236053793 (pull_request), 45240710949 (push) | 137907956754, 137924250497 | passed |
| #75 | 46810935989 (pull_request) | 143220658934 | attempt 2 passed |
| #79 | 46909274448 (push), attempts 1 and 2 | 143559937744, 143573108386 | attempt 3 passed |
| #81 | 46964178061 (pull_request), 46964131556 (push) | 143760315222, 143760141985 | attempt 2 passed |
| #82 | 46969728125 (push) | 143780644627 | attempt 2 passed |
| #87 | 47127055002 (push) | 144326245761 | attempt 2 passed |

One different case: #75's first pull_request run 46804893607 (job 143200306607) hit the 45-minute job timeout, the first-open race test hang above, fixed by #76 the same day. No CI workflow change (owner's instruction); the record is for the owner. Decision: (owner to add).

### Flaky tests: findings

- `rule_15_inbox::a_second_resolve_is_refused`: the real race (the loser's item read and step read straddled the winner's commit in `inbox.rs check()`) was fixed in #40: `Reader::snapshot` runs the item, run, step and pin reads in one read transaction (`inbox.rs` L377); the writer still refuses a resolved item in its own transaction. DR-171 closed then. Verified under load only (below).
- `user_accounts::an_unreachable_project_is_named_and_only_force_lifts_its_refusal`: cause found in #61 (ba494c0): the test deleted the gone project's folder and the next folder reused its inode on Linux, so the fake identity (device and inode) matched and `open_project` refused in the `project()` helper ("company.yaml now has none"). The test now renames the folder aside. Not seen since; passed 20 loaded runs here.
- `user_accounts::two_adds_at_once_take_turns_and_the_chain_verifies`: passed 20 loaded runs.

### Loaded runs

- 20 targeted loaded runs: `cargo nextest run --stress-count 20 -E <set>` (46 tests: the identity hanging test, the two user_accounts tests, rule_15's second resolve, the row-write test and its am-store twin, the two resume tests, every `rule_12_stream` and `rule_12_redaction` test and every `user_first_open_race` test), run at the same time as a full `cargo nextest run` of the workspace as load: 20 of 20 iterations passed (432 s); the full run beside it passed 2,891 of 2,892.
- Full runs: three full `cargo nextest run`s (two of them during S5 and S6 work, one under the stress load above), each 2,891 passed, 1 failed, 8 skipped. The one failure is not this story's: see below. Twenty full `just test` runs were impractical (about 4 minutes each, the shared machine); the manager allowed three full runs plus 20 targeted loaded runs.

### Not this story's: an untracked file breaks one test

`am-e2e::rule_smoke_local::the_raw_option_is_named_only_in_smoke_rs_and_the_smoke_log` fails in every run while the untracked `docs/3.13-golden-local-checklist.md` (owned by another agent; not touched here) names the smoke raw option. `just check` is therefore red on `test` in this checkout until that file is changed or the test's list is; every other check passes (below).

### Named for a new story

- **DR-129**, a proof of committed taint for `TrustedInput::from_step_output`: the constructor takes a bare `Taint`, as AD-10's enforcement text says ("step output takes committed taint"). A proof type read from the journal row is a new am-domain type, and its constructor would have to be restricted the way the call-site rules restrict `from_step_output`. That is a change to an AD-10 type for the architect, not a sweep cleanup. Today only am-engine may call the constructor (`check-deps`), and every call passes a taint read from a journal row (3.9's `taint_resume_inputs`). Register target `unassigned`; Sofia places it.
- **DR-268**, retargeted from 3.16 (built): epic 4's 4.15 is workflow triggers, not review gates, so it came to 3.12. A validate refusal of `review:` on a `rows:` hand-off from a `document:` step is new config behaviour that AD-42 allows but does not require, and the approve already fails closed, so it is named for a new story. Register target `unassigned`; Sofia places it.
- Nothing else from either part.

### The architect's Validate pass (Winston, 2026-12-03)

Run by the main session as the ticket asks: Winston's read-only Validate pass of the architecture spine against the built code. Results:

- **10 drift items.** Each is now an owner decision, a register row or a ticket fix:
  - **Five AD amendments, owner-approved:** AD-4, AD-8, AD-17, AD-31 and AD-41, in the documents-only PR #89.
  - **Story 2.15 moves to 4.20.**
  - **Ticket 3.13 reworded:** the golden local run uses Ollama, with a scratch copy.
  - **Plan ticket for 3.26 fixed** to 26 (done).
  - **DR-268 retargeted** (above).
  - **Inbox lineage link:** Inbox items (the API JSON and `agentic gate`) carry no link to `/api/v1/lineage/inbox-item/<id>`, against AD-28 and AD-43. Now **DR-272**, target 6.14: add the link to the Inbox item DTO and a hint line in `agentic gate`.
- Every finding that would change an AD went to the owner; nothing in the architecture was changed by this story.
- `check_database` opens a file with no `-wal` as `immutable`, so a first migration that writes it while the check reads could in principle show a torn page ("malformed"); not seen in 200 rounds or in CI. Recorded, not changed (no new behaviour in a sweep).

### Lines

- Code: `src/` 50 added, 4 removed (`am-app/src/identity.rs` 34/4, `am-store/src/lib.rs` 16/0). Hook (tooling): `check_before_commit.py` 320 added, 78 removed.
- Tests: Rust about 280 added and 140 removed across 10 files (new `support/bounded.rs` 55); Python `test_check_before_commit.py` 206 (new).

### Verification

`just check`, 2026-12-03: `fmt-check` and `clippy -D warnings` green; `test` 2,891 passed, 8 skipped, 1 failed (the `rule_smoke_local` test above, caused only by the other agent's untracked file); `doctest`, `check-deps`, `check-forbid`, `denylist`, `runtime-paths`, `fixed-hosts`, `seam-guard`, `register` and `validate` green. With that file gone or fixed, `just check` is green. Status stays in-progress for the Opus part.

### Lines (Opus part)

- Code: about 151 added, 32 removed. That is `xtask/src/shipped.rs` 80/13, `am-store/src/lib.rs` about 25/4, `am-engine/src/run.rs` about 16/0, `am-engine/src/journal.rs` 13/8, `am-app/src/spike.rs` 14/5 and `am-app/src/prices.rs` 3/2.
- Tests: about 356 added, 16 removed. That is `xtask/tests/seam_guard.rs` 88, `am-store/tests/documents.rs` 69, `am-store/tests/ledger.rs` 59, `am-engine/tests/journal.rs` 63/5, the `run.rs` test about 44, `support/bounded.rs` about 14, and three e2e `LinearWorkflow` sites 19/11.
- Register: DR-130, DR-178, DR-184 and DR-186 closed; DR-129 and DR-268 named for a new story (target `unassigned`); DR-272 added (target 6.14). DR-244 is not touched.

### Verification (Opus part)

`just check`, 2026-12-03, after both parts: green (exit 0). That covers `fmt-check`, `clippy -D warnings`, `test` (2,897 passed, 8 skipped, 0 failed), `doctest`, `check-deps`, `check-forbid`, `denylist`, `runtime-paths`, `fixed-hosts`, `seam-guard`, `register` (272 entries) and `validate`. The `rule_smoke_local` failure recorded above did not recur in this run; `docs/3.13-golden-local-checklist.md` was not touched here. Status: built. Nothing committed.

