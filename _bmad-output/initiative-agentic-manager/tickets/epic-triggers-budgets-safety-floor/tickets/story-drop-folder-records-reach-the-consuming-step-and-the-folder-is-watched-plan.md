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

## Review round 1 fixes

Round 1 (independent Opus, on ad212ac) found three mediums and three lows.
The fixes, tests first:

1. Content made from a record reaches a cloud model one step later. Until
   story 4.17, an attempt whose inputs trace back through the journal to a
   `record` edge (step outputs, loop-backs, review notes, hand-offs into a
   step or another run with their output, document or rows payloads, a
   review's payload, rows by the step run that wrote them) does not start
   on a non-local model or fallback; a cloud AI reviewer of such a hand-off
   fails the gate. Same worded refusal, zero bytes, no file name. Computed
   on read by one recursive query over `step_inputs`, `handoff_deliveries`,
   `review_inputs`, `review_verdicts`, `document_versions` and
   `row_history`; nothing stored twice.
2. A loop-back's or a person's Return's new attempt of the step reads the
   records its run's first started attempt of that step journaled, never
   newer ones; the cursor still moves in the step's commit.
3. The watch: a file over the Source's `max_bytes_per_load` is not waiting
   (the status's `tooLarge` counts it); after a load that took nothing, no
   load starts until the waiting files change, and a failure tried again
   later waits 1 minute, doubling to 1 hour, so one Failure item per try,
   not per look.
4. A folder still settling is looked at again on its own, its wait
   doubling from `SETTLE` + 100 ms to 60 s.
5. Until story 4.9, an attempt that holds or derives from a record is
   offered only this Mac's built-in local tools (never `ask_seat`, a
   network tool or a runner's tool), and a call to another is refused
   naming story 4.9; `agentic validate` refuses a reading step on a seat
   granted one.
6. Overlapping runs of one workflow read the same new records: registered
   (DR-358, low).
7. A test drives the real endpoint-to-local mapping through `agentic run`.

### Red run (round 1 fixes)

2026-12-14, before any src change: `cargo nextest run -p am-e2e --test
rule_08_derived_records --test connectors_consume --test connectors_watch`:
17 run, 10 failed. The later cloud step, the cloud fallback, the cloud
reviewer, the cloud receiver in another run and the cloud step reading the
record step's rows all ran (`succeeded` or `waiting_human`, the cloud
model called); the loop-back's second attempt read no record; the Return's
second attempt read only the newer record; the record step was offered
the fixture tool; the over-limit file counted as waiting; the took-nothing
load ran 11 times in 3 s. The endpoint test passed (the mapping exists; it
pins it). `-p am-config --test step_sources`: the new off-Mac tools test
failed (no error). `-p am-app --lib drop_watch`: does not compile (no
`Looks`, `may_load`, `after_nothing`, `SETTLE_FIRST`, `SETTLE_MAX`,
`RETRY_FIRST`, `RETRY_MAX`).

### Built (round 1 fixes)

Production code about 540 lines added, 86 removed (am-app 220, am-store 97
with the recursive query, am-engine 176, am-config 31, am-domain 13, am-api
3); tests about 680 (a new trust target `rule_08_derived_records` with 9
tests, 2 watch tests, 1 consume test, 1 config test, 2 am-app unit tests).
The story's production code is now about 2,100 lines.

- The trace is `Reader::records_upstream(TraceSeeds)`, one `WITH RECURSIVE`
  query over the journal; the engine seeds it with the attempt, the step
  runs and row images its inputs name and the delivery it reads, at the end
  of `inputs_of` (every early return there is a refusal) and, for an AI
  review, before the review step starts. A gate makes no call and is not
  checked.
- The tool rule is `am_domain::tool_manifest::keeps_records_on_this_mac`:
  a built-in tool with no network need, apart from `ask_seat`, `remember`,
  `workspace_write` and `write_file` (their effect leaves the journal).
  `Run::step_facts` drops the other grants of an attempt that traces to a
  record; a call to one fails the step naming story 4.9. `agentic
  validate` refuses a reading step on a seat granted one.
- `check-deps` reserves a call named `derived(`, so the engine's function
  is `made_from_records`; the trace check runs inside `inputs_of`, the one
  site `read_rows` may sit.

Paths the journal cannot trace (none is implemented yet, so nothing flows
through them today; each is closed for a record-holding attempt by the tool
rule): workspace files (`workspace_write`), linked-folder writes
(`write_file`), a seat's memory (`remember`) and `ask_seat`. An event
trigger carries no payload (only its chain's taint), so it is no path.

Green: the four targets above plus `rule_08_drop_folder`,
`connectors_retry_held`, `-p am-config --test step_sources`, `-p am-app
--lib drop_watch`; clippy `-D warnings`, fmt and the xtask guards.

## Review round 2 fixes

Round 2 (independent Opus, on 058e449; the last review, by the owner's
rule) closed round 1's mediums and found:

1. A new file whose first load fails for a cause outside it went quiet
   with no retry time (the retry flag was read before the load).
2. `left` counts what no load takes (a subfolder, a link, a stale
   download), so with one retryable failure the watch loaded at every
   rescan.
   Fix for both: after a load, list the folder again; the folder stays
   quiet unless a waiting file was never tried, with a retry time when one
   failed for a cause outside it. The first retry wait is a `WatchParts`
   field, so a test drives the real flow in under a second.
3. A file over the bytes a load is told too large from its size, before
   it is hashed.
4. The pinned-endpoint test now says what it pins, and asserts 4.32's own
   refusal for an Ollama cloud model on `local-ollama`.
6. A local server's cloud model (an Ollama `-cloud` or `:cloud` tag)
   forwards the prompt off this Mac though its endpoint is loopback: a
   record-holding or record-derived attempt, or reviewer, on one (own model
   or fallback) is refused with the same words. Latent gaps registered
   (DR-359).

### Red run (round 2 fixes)

2026-12-14, before any src change: `-p am-e2e --test
rule_08_derived_records --test connectors_consume`: 13 run, 2 failed (the
step on `gpt-oss:120b-cloud` and the later step with a `:cloud` fallback
ran and succeeded; `agentic run` on `local-ollama` with a `:cloud` model
exited 0 and sent the record). `--test connectors_watch` does not compile
(no `WatchParts::retry`); `-p am-app --lib drop_watch` does not compile
(`after_nothing` takes no first wait).

### Built (round 2 fixes)

- `drop_watch::look` lists the folder again after a load (`files_waiting`,
  now with `untried`): empty or a never-tried file clears quiet; otherwise
  quiet with a retry time when one failed for a cause outside it.
  `WatchParts::retry` is the first retry wait (`agentic serve`: 60 s).
- `LocalRepository::acquire_up_to(max_bytes)` counts a file over the limit
  from its metadata and never opens it; `acquire` is `acquire_up_to(MAX)`.
- `am_domain::net::forwards_off_this_mac(model)` (an `-cloud` or `:cloud`
  tag); `source_inputs::on_this_mac` is false when the model or a fallback
  forwards, so the record step, a record-derived step and an AI reviewer of
  record-derived work are refused with the same words, 0 bytes sent. The
  app reads Ollama's `/api/show` only for the context window, not at plan
  time, so the name decides.
- DR-359 registers the latent gaps (must close).
- Green: the five 4.32 e2e files (28), am-connectors, am-domain, am-app,
  am-engine (1187), clippy, check-deps, check-forbid, denylist,
  seam-guard, register.
