---
title: 'An import never stores a key that stands in a file''s name'
type: 'bugfix'
ticket: '73'
created: '2027-01-01'
status: built
baseline_revision: '5f9baa890b41883bafab3898f8a057eed46c1a3b'
route: 'full'
route_source: 'pinned'
risk: 'high'
review: 'quick'
review_source: 'pinned'
lenses_ran: ['quick']
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
warnings: []
deferred: []
source_seal: 277b793304fe68b475ceec365e2cf562bca9842c2f83f66fd36160036d3f9ef7
---

<intent-contract>

## Intent

**Problem:** Before an import is planned, the app looks for keys in the content of each file it would write or seed, but not in the file's path (DR-649). A zip or folder with a file whose name holds a key carries the key into the import's record in the project database, into History and into the project folder.

**Approach:** `plan_import` looks at every path of the import by the rule the content is looked at by, and refuses the whole import before it plans anything. Every way in (the app's zip route, the terminal with a zip or a folder, and the apply of a stored import) goes through it, before anything is recorded.

## Boundaries & Constraints

**Always:**
- Every path counts: written, seeded, and only named in the review as not imported.
- The refusal says that a name looks like a key and how many files there are, and never shows a name. It comes before any other refusal that could quote a path.
- The rule is the content's (`checks::has_secret_prefix`, so `am_domain::redaction::holds_secret_whole`).
- Canary values only in tests.

**Never:**
- No file is renamed or left out to let an import through.
- What is found in the content stays as it is.
- No edit to `crates/am-domain/src/redaction.rs` (story 12.49), to planning documents or to the decision record. No new dependency, migration or config field.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected | Test |
|---|---|---|---|
| Seat file | `seats/<key>.md`; as a zip through the route, as a zip and as a folder in the terminal | refused (422 `import-invalid`; exit 1), "1 file", no name shown; no record, no History entry; canary nowhere in the answer, log, audit export, the project's runtime folder (raw `state.db` and `-wal`) or the project, which is unchanged | `widening_import_dialog` |
| Seed file | `runtime-seed/knowledge/team/<key>.md`; same three ways | the same | same |
| Folder name | `runtime-seed/knowledge/<key>/guide.md`; same three ways | the same | same |
| Not taken | `notes/<key>.txt` beside a good seat; same three ways | the same | same |
| Several, and a name another check would quote | three such paths, one with a control character, and both company files | one refusal, "3 files", no part of the key | `department_import` |
| A whole secret value the app knows | a registered value of no known shape in a path | refused, as in content | `department_import` |
| A short word | `seats/sk-short.md` | planned | `department_import` |
| Recorded before this story | a stored import with such a path | review and apply refused; project unchanged | `widening_import_dialog` |
| The import's own name, in the terminal | a folder `team-<key>` with good files | recorded; the record's source has the key redacted, as the app's has | `widening_import_dialog` |
| Templates | the sample, the blank department, every role | planned as before | `department_import` |

</intent-contract>

## Code Map

- `crates/am-config/src/department.rs` `plan_import` (~1017) -- the one planner; `check_names` (~912) and its refusals quote paths, so the new check stands before it. The content check is at ~1131. `ImportRefusal` (~844).
- `crates/am-config/src/checks.rs` `has_secret_prefix` -- the content's rule; reuse.
- `crates/am-app/src/import_desk.rs` `planned` -- plans, then records; `named_safely` redacts the zip's own name; `review` plans a stored import again.
- `crates/am-app/src/department.rs` `import_checked` -- plans, then `record`, which stores the source's name as it is: the key in it reaches the database.
- `crates/am-app/src/import_apply.rs` `planned` -- plans a stored import again before the apply.
- `crates/am-e2e/tests/trust/widening_import_dialog.rs`, `support/import.rs` -- the rig. `am_testkit::leak_scan::Scanner` reads raw files.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-e2e/tests/trust/{widening_import_dialog.rs,support/import.rs}`, `crates/am-config/tests/department_import.rs` -- the matrix, failing first
- [x] `crates/am-config/src/department.rs` -- `ImportRefusal::KeyInName(usize)` and its check, first in `plan_import` after the project folder is found
- [x] `crates/am-app/src/{department.rs,import_desk.rs}` -- the terminal's record names its source through `named_safely`

**Acceptance Criteria:**
- Given an import with a key in any path, when it is opened in the app or the terminal, then it is refused in words with the count and nothing is recorded or written.
- Given the Company A sample or any template, when it is imported, then it is planned as before.

## Implementation Notes

The tests and the code were written by the builder itself, in the workflow's two phases and with its gate between them, not by two subagents: the change is about 30 lines.

### Red run

2027-01-01, before any change under a `src/` folder. W is the worktree's absolute path; after `export CARGO_TARGET_DIR=~/cargo-target/s573`:

`cargo nextest run --manifest-path W/Cargo.toml -p am-e2e -p am-config -E 'binary(widening_import_dialog) or binary(department_import)' --no-fail-fast` (exit 100). 45 tests ran and 6 failed; the long paths are cut with `…`. `every_template_is_still_planned` passes before and after: it guards against a rule that is too wide.

```text
        FAIL [   0.141s] (10/45) am-config::department_import import_paths_are_looked_at_by_the_contents_rule
    planned, not refused: []
        FAIL [   0.215s] (15/45) am-config::department_import keys_in_import_paths_are_counted_and_never_shown
    the import holds both department.yaml and company.yaml; an import brings its teams from one of them
        FAIL [   2.578s] (24/45) am-e2e::widening_import_dialog an_import_recorded_with_a_key_in_a_path_is_not_applied
    assertion `left == right` failed: the review
      left: 200
     right: 422
        FAIL [   3.677s] (41/45) am-e2e::widening_import_dialog the_terminal_records_a_source_named_as_a_key_without_the_key
    the key is recorded
        FAIL [  15.249s] (44/45) am-e2e::widening_import_dialog a_zip_with_a_key_in_a_path_is_refused_and_leaves_no_trace
        "a seat file: answered 200",
        "a seat file: recorded",
        "a seat file: in the audit log",
        "a seat file: …/state.db-wal: offset 16055: raw",
        "a seed file: …/state.db-wal: offset 16409: raw",
        "a folder name: …/state.db-wal: offset 16403: raw",
        "a file not taken: answered 200",
        "a file not taken: recorded",
        FAIL [  19.420s] (45/45) am-e2e::widening_import_dialog the_terminal_refuses_a_key_in_a_path_and_leaves_no_trace
        "a seat file, zip: exit 0",
        "a seat file, zip: recorded",
        "a seat file, zip: …/state.db: offset 851511: raw",
        "a seat file, folder: …/state.db: offset 851511: raw",
        "a seed file, zip: …/state.db: offset 851865: raw",
        "a folder name, zip: …/state.db: offset 851859: raw",
```

"In the audit log" there means that an entry was added; the key itself was found raw in `state.db` and its write-ahead log.

## Plan Change Log

## Review Triage Log

### 2027-01-01 — Review pass (quick lens, one reviewer without this context)

- verdicts: 2 findings — high 0, medium 0, low 2, false 0, maybe-false 0
- findings:
  - `[low]` `[reject]` In the terminal, `read_folder` refuses a link, a control character or too deep a folder before `plan_import` runs, in words that quote the path and do not count keys — true, but the import is refused with nothing read or recorded, and the command's output is redacted, so the key is not shown. The order this plan asks for is `plan_import`'s. The fix would add a check at seven places.
  - `[low]` `[patch]` The log claim was not really tested: the test's logger covered one thread, and nothing asserted that the log was scanned — the tests now use one logger for the whole process, write a line from another thread, and assert that the log file has a line and was scanned.

## Auto Run Result

**Summary:** `plan_import` first counts the paths that hold a key, by the content's rule, and refuses the whole import with the count and no name. The app's zip route, the terminal's zip and folder, and the review and apply of a stored import all go through it. The terminal also records its source's own name with a key redacted, as the app does.

**Files:** `crates/am-config/src/department.rs` (the check and its words), `crates/am-app/src/department.rs` and `import_desk.rs` (the source's name); tests in `department_import.rs`, `widening_import_dialog.rs` and `support/import.rs`.

**Review:** 2 lows, one patched in the tests, one rejected (above). Follow-up by this workflow: false. The ticket asks for a separate verify-only security reviewer, who comes next.

**Verification:** 124 import, department and template tests passed. `just check` runs in the commit.

**Residual risks:** a record made before this story keeps its path in the database; it can no longer be reviewed or applied. A name that looks like a key but is none (`hf_` and 8 more characters, for example) refuses the import until it is renamed, as the same word in a file's content does.

## Design Notes

- **Count.** Files are counted, not distinct names: a folder whose name holds a key counts once for each file in it. A folder with no file in it is not in what the readers return, and so is never recorded.
- **The source's own name.** The ticket says that no import record holds the canary and that the rule holds for the terminal. The app already redacts the zip's own name (story 11, review round 1), and the terminal did not. Redacting, not refusing, is that story's choice and is kept.
- **The rule's limits** are the content's: a key broken by other characters, or behind a letter, is not seen.

## Verification

**Commands** (each after `export CARGO_TARGET_DIR=~/cargo-target/s573`):
- `cargo nextest run --manifest-path W/Cargo.toml -p am-e2e -p am-config -p am-app -E 'binary(/import/) or binary(department_cli) or binary(templates)'` -- expected: all pass
- `just check` in the commit's pre-commit hook -- expected: pass

## Finishes

- finished 2027-01-01T18:08:06Z, source 277b793304fe
