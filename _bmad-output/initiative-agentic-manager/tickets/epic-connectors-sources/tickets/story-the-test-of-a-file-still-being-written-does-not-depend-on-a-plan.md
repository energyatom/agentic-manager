---
title: 'The test of a file still being written does not depend on a fast machine'
type: story
ticket: 64
created: '2027-01-02'
status: built
route: full
risk: low
review: verify-only
review_loop_iteration: 0
context: []
source_seal: b262f268568bb7b20ec1eda89759fa2e515ac4bca4d1d64ae63a939e0e6bd376
---

## Intent

**Problem (DR-643, DR-668, DR-669):** `links_and_files_being_written_are_not_claimed` (`crates/am-e2e/tests/trust/connectors_incremental.rs`) writes `fresh.txt` and expects a load to pass over it as still being written. The app says so for 2 s after the last change (`SETTLE`). On a busy machine the load looks later than that, the file has settled and is loaded, which is right: the fault is in the test. The same count on the clock sat in `connectors_watch::a_file_dropped_while_the_watch_runs_is_loaded_once` through the rig's `Env::put`.

**Approach:** tests only. `SETTLE` and the app's rule stay.

## Cause

- `connectors_incremental`: the write of `fresh.txt` and the load are separated by however long the machine takes. Proven (Red run): with a 3 s wait between them the test fails today (two records, `fresh.txt` is loaded).
- `connectors_watch` (`Env::put`, `crates/am-e2e/tests/trust/support/drop.rs`): `put` wrote the file into the drop folder and only then set its modified time a minute back. The watch saw the write as an event; on a busy machine the gap to the settling was longer than its 200 ms debounce, so a load ran while the file was new (it passes over it, and makes a load run), and the settled file's own event made a second load run: `load_runs().len() == 1` fails. No product fault: the app's rule is right in both.

## Tasks & Acceptance

- `support/drop.rs`: `KeepWriting` (a writer that writes a file's own bytes again every 50 ms until stopped); `Env::put` writes and settles the file in `<temp>/staging` and moves it into the drop folder by `rename`, so the folder never holds it new.
- `connectors_incremental.rs`: `fresh.txt` is kept recently changed by `KeepWriting` until the load is over.
  - Given `fresh.txt` is being written all the while, when the load looks, however late, then it is not claimed, stays, and the load says why (assertions unchanged).
- No assertion is weakened; nothing skipped or retried; no file under `crates/*/src` changed. Other tests that count on the same 2 s: a search of `crates/*/tests` for a write followed by a load finds only these two (the others settle before linking or are hidden leftovers the app never counts).

## Implementation Notes

Tests only: no source file changed, so the plan gate's source rule does not apply; the Red run below is the failing run of the existing test with the late load the ticket names.

### Red run

`cargo test -p am-e2e --test connectors_incremental links_and_files` with `std::thread::sleep(3 s)` added between the writing of `fresh.txt` and the load (the test as it stood otherwise):

```
test links_and_files_being_written_are_not_claimed ... FAILED
panicked at crates/am-e2e/tests/trust/connectors_incremental.rs:85:5:
assertion `left == right` failed: [SourceRecordRow { ... file_name: "fresh.txt" ... }, SourceRecordRow { ... file_name: "plain.txt" ... }]
  left: 2
 right: 1
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 4 filtered out; finished in 4.19s
```

## Verification

- Trial: `SETTLE` set to 0 in the app (reverted, not committed): `links_and_files_being_written_are_not_claimed` fails (`left: 2, right: 1`).
- `links_and_files_being_written_are_not_claimed`: 50 of 50 runs pass alone, 20 of 20 under the machine's own load (load average 9 to 22; no extra `yes` loops started).
- `a_file_dropped_while_the_watch_runs_is_loaded_once`: 50 of 50 pass alone, 20 of 20 under that load.
- All of `connectors_incremental`, `connectors_cleanup`, `connectors_keyed_hash` pass; `connectors_watch` passes 13 of 13 with `--test-threads=1`. Run in parallel on this busy machine it fails 5 to 6 of 13 by 30 s timeouts, with or without this change (baseline run without it failed 6): not caused by it, not mended here.
- `cargo fmt --check`, `cargo clippy -p am-e2e --tests -- -D warnings`.

## Finishes

- finished 2027-01-02T00:48:36Z, source b262f268568b
