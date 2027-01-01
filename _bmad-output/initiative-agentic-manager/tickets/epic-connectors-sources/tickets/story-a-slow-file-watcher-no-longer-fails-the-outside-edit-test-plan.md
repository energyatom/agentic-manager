---
title: 'A slow file watcher no longer fails the outside-edit test'
type: bugfix
ticket: 68
created: '2027-01-02'
status: built
route: full
risk: low
review: verify-only
review_loop_iteration: 0
context: []
source_seal: 9d1d85496315562da5fe40465014e221aaaf59104bdc1d0133375814092f3c9f
---

## Intent

**Problem (DR-661):** `config_reload_outside_edit_waits_for_reload_on_a_real_store` (`crates/am-e2e/tests/config_reload.rs`) waited a fixed 10 s for the event of an outside save and failed twice in the commit gate ("no event within 10s") while the 100,000-file test ran and `fseventsd` sat at full CPU. Alone it passes every time.

**Approach:** tests only. The test saves, waits one second for the event and saves the same bytes again while none has come, up to 30 s.

## Cause (read-only inspection, then trial)

- `ConfigSession::open_in` starts the `notify` watcher before its first read, then scans (`crates/am-config/src/session.rs`). notify 8.2.2's FSEvents backend creates a "since now" stream with latency 0 and `watch()` returns once the stream is started, not once `fseventsd` has registered it. An edit that lands in that gap, or an event that `fseventsd` holds back when busy, is not delivered; the stream works for later edits.
- The app does not miss an outside save in use: a save after the stream is live is seen, a repeated save of the same bytes re-runs the comparison, and a watcher error marks every scope for a full compare. Only the first moments after `open` are exposed, and a person saving a file by hand is never that fast. No product fault found; no product file changed.
- Not forced: 37 runs of the unchanged test under 8 busy loops (and file churn) all passed; the busy `fseventsd` of the gate could not be reproduced on demand. The cause is named from the notify source and the two gate failures, and is stated as such.

## Tasks & Acceptance

- `crates/am-e2e/tests/config_reload.rs`: add `save_and_await_event` (save, wait `RESAVE` = 1 s, save the same bytes again, until `WAIT` = 30 s) and use it for step 1 and step 4 in place of `next()`.
  - Given a session open on a copy of the valid project, when another process saves the seat file, then exactly one `ChangedOnDisk` arrives and nothing applies before Reload (unchanged assertions: `quiet`, hash, history, audit).
  - Given a watcher that never delivers, when the save is made, then the test fails after 30 s (the panic is kept).
- No assertion is weakened or removed; the second test in the file is untouched.

## Implementation Notes

Tests only: no file under `crates/*/src`, `xtask/src`, `web/src` or `templates/` changed, so the plan gate's Red run heading does not apply.

### Red run

Not applicable: no source file changes, and the failure needs a busy `fseventsd` that could not be forced (see Cause). The unchanged test passed 37 of 37 runs under load here.

## Verification

- `cargo test -p am-e2e --test config_reload` (both tests), 50 times alone and 20 times under load (`yes` loops).
- `cargo clippy -p am-e2e --test config_reload -- -D warnings`, `cargo fmt`.

## Finishes

- finished 2027-01-01T21:28:25Z, source 9d1d85496315
