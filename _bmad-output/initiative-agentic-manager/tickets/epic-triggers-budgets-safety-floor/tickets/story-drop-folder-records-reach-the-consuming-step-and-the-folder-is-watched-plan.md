---
title: 'Drop-folder records reach the consuming step, and the folder is watched'
type: feature
ticket: '32'
created: '2026-12-14'
status: built
baseline_revision: 'ab119dc'
route: full
---

# Plan: story 4.32 (4.7b), consume and watch

Ticket: epic-triggers-budgets-safety-floor `tickets.toml` id 32 (split from 7 on
2026-12-14). Builds on 4.7 (PR 184). Binding: AD-39 (cursor per step, records
untrusted), AD-30 (drop folders; a drop-folder record reaches a cloud model only
after the folder two-step), AD-31 (file parts, chips), AD-32 (layout), AD-15
(the confirmation story 4.17 classifies), AD-10 (taint). Owner answers:
`docs/owner-answers-2026-12-14.md` and the owner answers to PR 184 in the ticket.
Security sensitive: untrusted files and names reach a model; data leaving the
Mac; a Human-only release of held files.

## Shape

- **Config (am-config).** A workflow step's `inputs:` lists `source:<id>`
  strings (AD-36 "drop-folder files or file records" as a named input; AD-39's
  `source:<id>`). Checked: the Source exists, is `local-repository`, writes
  records (not a table), and is owned by the step's seat (a Source is its
  owner seat's, AD-39); refused on a gate step and on a fan-out step. Kept as
  `Step::sources`. No `refresh: before_step` (not in this ticket).
- **Store (am-store), migration 0044.**
  - `step_inputs.from_record` (a `record` edge names one `source_records` row;
    its label is `source:<source-id>/<file name>@<sha256>`, taint 1, and it
    taints the reader; never changed), journaled by `StartAttempt`.
  - `source_cursors (workflow, step_key, source_id, last_seq)`: advanced by a
    trigger on the step run's move to `succeeded`, inside that commit, to the
    highest record the attempt's `record` edges name; it only rises. A failed
    or stopped step never moves it.
  - `start_failure_releases`: the owner's release of a held file, one row per
    release (Human only, audited, `agentic sources load <id> --retry-held`);
    each release gives the file three more start tries, counted on the
    release's own row (rises by one, never past 3, never deleted). The 4.7
    count and its triggers are unchanged: a release is not a reset and not a
    delete; `held` = count 3 and no release with tries left.
  - Reads: cursor, records after a cursor, one record by hash, last load of a
    Source (time, status, counts), held files.
- **Domain port (am-domain).** `RecordFiles`: a record copy's bytes by Source
  and sha256, at most `max`, checked against the hash.
- **Connector (am-connectors).** `RecordCopies` implements it over
  `records/<source-id>/<sha256>` (no link followed, regular file, owner-only
  folder, hash checked). `LocalRepository::leftovers` lists the hidden
  `.loaded-<sha256>` files a crash mid-cleanup left.
- **Engine (am-engine), `source_inputs.rs`.** `StepPlan::source_inputs`
  (`None`: reads none). At a fresh attempt's start: every record of each named
  Source after the step's cursor; a resumed attempt reads exactly its
  journaled `record` edges. If the step's model or any fallback is not on this
  Mac (`price.local`, decided from the Account's pinned endpoint by
  `am_app::prices::locality`, never a provider name) and there is any record,
  the step fails before it starts with words naming the Source, the count and
  each record's hash prefix (never a file name), and no model call: zero bytes
  of any record (or its name) leave the Mac until story 4.17's two-step.
  Otherwise each record is one `record` edge and fenced `UntrustedData`
  labelled `source:<id>/<name>@<sha256>`:
  - text record: `file`, `sha256`, the extract's notice when it has one, then
    the text;
  - file record: when the step's provider's `check_file_parts` accepts it
    (and it is at most 32 MiB), the native file part under the record's
    label, then its fenced description (`file`, `sha256`, media type,
    notice) labelled `about:<label>` (a slot holds one part per label; the
    store admits an `about:` part only beside a journaled `record` edge);
    otherwise the description alone, under the record's label, saying it
    was not sent and why (zero bytes).
  Every record taints the attempt (AD-10).
- **App (am-app).** Plan builder fills `source_inputs` from `Step::sources`
  with `RecordCopies`. `drop_watch.rs`: in `agentic serve`, a notify watcher on
  each declared local-repository Source's drop folder plus a periodic rescan,
  debounced; it starts 4.7's load (System, origin `trigger`) only when a file
  is waiting, and once at start (files dropped while stopped). The status
  read (files waiting, held, leftovers, last load). `--retry-held` on
  `agentic sources load`.
- **Server (am-server, am-api).** `GET /api/v1/sources/{id}/status` (CLI
  class read) through a port am-app gives; `POST
  /api/v1/sources/{id}/retry-held` refuses every caller in words naming the
  terminal command.
- **Default drop folder per seat or workflow:** left to epic 5's seat sheet
  (the ticket allows it); not small here (a config-writer create path).

## Size estimate (production code, before building)

am-config 120, am-store 300 (SQL 110), am-domain 30, am-connectors 90,
am-engine 260, am-app 420, am-server and am-api 130, am-testkit 10
(test support): about 1,360. Under the 3,500 line; one story.

## Tests first

`crates/am-e2e/tests/trust/rule_08_drop_folder.rs` (the rule_08 drop-folder
case: file parts, refusals, fence, taint, incomplete notice, cloud refusal),
`connectors_consume.rs` (through `agentic run`: the cursor, a failed step),
`connectors_watch.rs` (watch, rescan, status route, leftovers),
`connectors_retry_held.rs` (terminal only, API refused, three more tries,
count untouched).

## Red run

(recorded below before any `src/` change)

2026-12-14, before any `src/` change: `cargo nextest run -p am-e2e --test
rule_08_drop_folder --test connectors_consume --test connectors_watch --test
connectors_retry_held` fails to compile, as expected: no
`StepPlan::source_inputs`, `am_engine::run::SourceInputs`,
`am_connectors::RecordCopies`, `am_app::drop_watch`,
`am_app::sources::ProjectSourceStatus`, `AppStateBuilder::source_status`,
`Reader::{source_cursor, held_files}` or `FakeLlm::with_capabilities` (4
targets, 14 errors). `cargo nextest run -p am-config --test step_sources`
fails to compile: no `Step::sources` (1 error). The fixture's new
`workflows/consume.yaml` (`inputs: [source:drops]`) is refused by the
loader as an unknown key until the key exists.

## Built

Production code (src, migrations, manifests; tests and fixtures apart): about
1,600 lines (am-app 560, am-store 320 with 122 of SQL, am-engine 270,
am-config 190, am-connectors 115, am-server 85, am-domain 30, am-api 30,
am-testkit 6). Tests and fixtures: about 1,100 lines.

Changes from the shape above, made while building:

- A file record that is attached is two parts (the file part under the
  record's label, its description under `about:<label>`), because the
  journal holds one prompt part per label in a slot; the rule_08 test reads
  the incomplete-PDF notice from the `about:` fence.
- `INPUT_KINDS` gains `record`; `run_load`'s writer closure is `Sync` so the
  watch runs the load on a spawned task (no behaviour change).
- The watch looks again after `SETTLE` when a file is still being written
  (`LocalRepository::settling`), so a file dropped while it runs loads
  without waiting for the rescan.

Green: `cargo nextest run -p am-e2e --test rule_08_drop_folder --test
connectors_consume --test connectors_watch --test connectors_retry_held`
(13 tests) and `-p am-config --test step_sources` (6 tests); the changed crates' own suites (1,479 tests), clippy `-D warnings`, fmt and the denylist. The fixture workflow is `consume` (a kebab-case stem would be denylisted vocabulary).
