---
title: 'Local Repository core: drop folders loaded once, archived after the load'
type: feature
ticket: '7'
created: '2026-12-14'
status: review
baseline_revision: 'fa798db'
route: full
---

# Plan: story 4.7 (4.7a), Local Repository core

Ticket: epic-triggers-budgets-safety-floor `tickets.toml` id 7 (split 2026-12-14; 4.32 is
the consume-and-watch half and is not built here). Binding: AD-39 (load run, pipeline,
cleanup), AD-30 (drop folders, file records, the text extractor), AD-32 (`drop-archive/`),
AD-15 (`cleanup: delete` is widening), AD-10 (records are untrusted), AD-13 (the extract
child, 4.16's `checked_for`). Owner answers: `docs/owner-answers-2026-12-14.md`.
Stacked on the DR-350/DR-351 branch (`story/4-6-extract-fixes`, PR 183).

## Shape

- am-domain `sources.rs`: `CleanupPolicy` (archive default, delete, keep), `SourceSpec`,
  `LoadLimits`, the `Connector` port (acquire, read, keep a copy, cleanup), the
  `FileExtract` port (so am-engine never names the extractor), the `SourceState` port
  (claim lookup); `RuntimeLayout::drop`, `drop_archive`, `records_of`.
- am-store `0043_local_repository.sql`: `runs.kind` (`workflow` | `load`) and
  `runs.source_id`; `processed_files` (the claim, PK source + sha256, `claims` 1..2);
  `source_records` (taint fixed at 1, never updated or deleted); `source_items`; the
  `notices.kind` CHECK widened with `load_cleanup_failed`. `WriteCommand::Load(..)`:
  end interrupted loads, begin, claim, commit (record + item + claim state in one
  transaction), fail, finish (Failure item when a file failed), cleanup notice.
- am-connectors `local_repository.rs`: top-level regular files only (no symlink, no
  hard link, no dotfile, nothing modified in the last 2 s or changing while hashed),
  streamed sha256, content-addressed owner-only copy under `records/<source-id>/`,
  cleanup only of the very file that was hashed (device, inode, size and time checked),
  archive into `drop-archive/<source-id>/` (never inside the drop folder).
- am-engine `sources.rs`: `run_load` (begin → acquire → per file: limits, claim, read,
  extract, commit, cleanup → finish), `end_interrupted_loads`.
- am-config: `cleanup` on `sources/<id>.yaml` (local-repository only); `delete` is
  refused by the loader, naming story 4.17, until 4.17's classifier ships.
- am-app: `agentic sources load <id>` (interactive terminal, the owner's command),
  the `FileExtract` adapter built per load from
  `isolated_command(..).checked_for(<drop folder>)`.

## Tests first

`crates/am-e2e/tests/trust/connectors_cleanup.rs`, `connectors_incremental.rs`,
`connectors_pdf_warnings.rs`, `sandbox_load_isolated.rs`, on the fixture project
`fixtures/projects/drop-folder`.

## Red run

(recorded below before any `src/` change)

2026-12-14, before any `src/` change: `cargo nextest run -p am-e2e --test
connectors_cleanup --test connectors_incremental --test connectors_pdf_warnings
--test sandbox_load_isolated` fails to compile, as expected: no `am_app::sources`,
`am_engine::sources`, `am_connectors::LocalRepository`, `WriteCommand::Load`,
`LoadCommand`, `SourceRecordRow`, `Reader::{source_records, processed_files,
load_runs}`, `RuntimeLayout::{drop, drop_archive, records_of}`,
`am_domain::{CleanupPolicy, SourceSpec, LoadLimits}`, `IsolatedCommand::for_tests`,
`am_app::extract::file_extract` or `am_store::testing::fail_load_commit_of`
(4 targets, 48 errors).
