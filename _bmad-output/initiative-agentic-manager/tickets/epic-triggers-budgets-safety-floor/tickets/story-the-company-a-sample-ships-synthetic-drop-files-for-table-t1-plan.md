---
title: 'The Company A sample ships synthetic drop files for Table T1'
type: feature
ticket: '19'
created: '2026-12-18'
status: built
baseline_revision: '89d3597'
route: full
route_source: auto
risk: medium
review: ''
review_source: ''
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: []
deferred: []
source_seal: 4b7ea1fd5a239d5f666368685fdc53a12c85a167bcdfc826af98e594bcf6caec
---

# Plan: story 4.19, the sample's synthetic drop files

<intent-contract>

## Intent

A template (the Company A sample) ships the synthetic files of a Local Repository Source under `runtime-seed/drop/<source-id>/`. When the template is applied to a project, a person's command copies them into that project's runtime folder, `drop/<source-id>/`, so the first load of the Source has files to take. Nothing else is written, and nothing is ever replaced.

## Boundaries & Constraints

Always:
- Conservative reading (manager, 2026-12-18): the sample carries the files; the apply copies them into the runtime folder's drop folder; a load then handles them by the Source's policy.
- Only `Actor::Human` applies the seed. The copy never overwrites a different existing file (the whole apply is refused first, nothing written), never follows a link (template side or runtime side), and stays under the runtime folder named by `am_domain::RuntimeLayout` (`drop(source)`); the checks and the create-then-verify copy are the ones story 4.11b's seed copy uses (`import_apply::still_here`, the plain-folder test), shared, not copied or weakened.
- Template side: `runtime-seed/drop/<source-id>/<name>` only; the source folder must be a plain folder, each file a plain regular file (no link, no hard-link trick: opened and checked against the walked inode), a plain name (`[A-Za-z0-9._-]`, no leading dot, no unfinished-download ending), at most 1 MiB and 32 files per Source; the Source must exist in the template (`sources/<id>.yaml`).
- Synthetic data only: the sample's files are CSV text with the Source's mapping columns, distinct item ids, status `new`, no key, URL, address or formula-like field.
- No migration, no new crate, no new dependency, no sample name in `crates/` or `web/src`.

Ask first / never:
- Never read or write the project folder; never touch `drop-archive/` or `records/`.
- No xlsx binary is shipped (see Questions).

## Estimate

Code about 260 lines (`sample_seed.rs`, a small export in `import_apply.rs`); tests about 330 lines; sample data 2 CSV files.

## Tasks & Acceptance

- [ ] `crates/am-app/tests/sample_drop_seed.rs`: failing first.
- [ ] `crates/am-app/src/sample_seed.rs` and the shared checks.
- [ ] `templates/samples/<sample>/runtime-seed/drop/<source>/*.csv`.
- [ ] `just check`-equivalent: fmt, clippy, the new tests, `agentic validate templates/samples/<sample>`, `cargo xtask denylist`.

## Questions for the PR (recommendation each)

1. The sample's Source writes to a table, and `run_load` refuses a table output until epic 12 story 9 ("table loads come later"). So this story cannot make one load fill T1; that half of its verify waits on 12.9. Recommendation: Sofia moves that clause of the verify to 12.9 (which then loads these files), or reorders 12.9 before 4.19.
2. Binary xlsx: this builder writes files only through text tools, so no xlsx is shipped, only CSV. Recommendation: add one small synthetic xlsx when 12.9 builds the table load (it needs one to test calamine anyway).
3. Nothing calls `seed_drop_files` yet: no command applies a whole sample (the first-run wizard, epic 5, does). Recommendation: epic 5's apply calls it after the project opens, as the person.

</intent-contract>

## Implementation Notes

### Red run

Before any source change, `CARGO_TARGET_DIR=~/cargo-target/s419 cargo nextest run -p am-app --test sample_drop_seed --no-fail-fast`:

```text
error[E0432]: unresolved import `am_app::sample_seed`
error: could not compile `am-app` (test "sample_drop_seed") due to 1 previous error
error: command `cargo test --no-run --message-format=json-render-diagnostics --package=am-app --test=sample_drop_seed` exited with code 101
```

### What was built

- `crates/am-app/src/sample_seed.rs` (266 lines): `seed_drop_files(template, layout, by) -> DropSeedReport { copied, unchanged }`.
- `crates/am-app/src/import_apply.rs`: story 4.11b's plain-folder test and create-then-verify copy became `pub(crate)` free functions (`plain_folder`, `copy_new`, `still_here`), unchanged in what they check; `copy_new` takes the file and folder modes (4.11b passes the old defaults 0o666 and 0o777, the drop copy 0o600 and 0o700).
- `templates/samples/company-a/runtime-seed/drop/t1-drop/items-week-1.csv` and `items-week-2.csv`: nine synthetic rows, status `new`.
- `crates/am-app/tests/sample_drop_seed.rs` (362 lines, 14 tests).
- Green: the 14 new tests, am-app `department_cli` and `golden_local`, am-e2e `widening_import_*`, all 573 am-config tests, `xtask` denylist, runtime-paths, check-forbid, check-deps, register, fixed-hosts, seam-guard, clippy `-D warnings` on am-app.
- Not run here: `agentic validate --template` (the hook refused running the built binary by path; the commit's gate runs `just validate`).

## Finishes

- finished 2026-12-17T19:42:15Z, source 4b7ea1fd5a23
