---
title: 'A seat file survives a power cut while it is put back'
type: chore
ticket: 51
created: '2026-12-31'
status: built
baseline_revision: '21e60aec08df5fc8f6fc8a05fbd5b2f30b78fb36'
route: oneshot
route_source: auto
risk: low
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
context: []
source_seal: a9dafd171d8fc4b65d2c20910c1ae786a74d59e737cc7696e5f0ba27e3d0178d
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** When a removal finds that a seat's file has changed, `bring_back` (`crates/am-config/src/writer.rs`) puts the file back by a hard link and then removes the temporary name. The folder is not synced after that, so a power cut can leave the disk at any step before it. By the code the next start loses nothing, but only one of the states has a test (DR-580, from DR-563 (1)).

**Approach:** Tests only, in `crates/am-config/tests/seat_removal.rs`. For each state a power cut can leave, a test makes that state by hand, starts again and finds the person's file whole under its own name, byte for byte, with no newer file written over; with both names the start says where the second one is. Each test is shown to fail on a trial change that is not committed. No source file changes. If a test shows that a file can be lost, stop and report.

</frozen-after-approval>

## Implementation Notes

Oneshot: one test file, 88 lines of tests, 0 lines of code.

### The states, and why there are no others

The removal renames `<name>` to `.<name>.am-removing` (step 1), sees other bytes there, links it back to `<name>` (step 2) and removes the temporary name (step 3). Nothing after step 1 is synced on this path, so the disk holds the folder as it was after some step:

| Cut | `<name>` | `.<name>.am-removing` | Test |
|---|---|---|---|
| before step 1 is on disk | the person's file | none | own name alone |
| after step 1 | none | the person's file | temporary name alone |
| after step 2 | the person's file | the same file | both names |
| after step 3 | the person's file | none | own name alone |

- Two names, each there or not, give four combinations. The fourth, neither name, is never made by a step: the rename moves the one name in one operation, and the temporary name goes only after the link stands. It would need the disk to keep step 3 and lose step 2. The tests rest on the file system keeping changes to one folder in order, as APFS and other journaling file systems do; they do not prove it.
- The next start puts the file back with the same two steps, so a cut during that leaves the same states.
- The removal's intent was committed before step 1 and is dropped only after the put-back, so it can still be pending. Each test keeps it pending: the start must drop it, not finish the removal. If the cut loses the intent as well, there is nothing to finish.
- This holds for volumes with hard links, which the put-back needs. Without them the start cannot put the file back; see the first line of the Review Triage Log.
- A person may save a newer file under the name while the older one is aside. That is a second form of "both names" (two different files) and has its own test.
- The steps change names only, never the bytes. Whether the other program's own save reached the disk is up to that program.
- The tests make the states by hand and cut no real power.

### Red run

First run, on the unchanged code: there was no red. The four new tests passed at once, so the code already does what the ticket asks. `cargo nextest run -p am-config --test seat_removal --no-fail-fast`:

```
PASS [   0.931s] ( 5/20) am-config::seat_removal a_power_cut_with_the_file_under_both_names_loses_nothing_and_the_start_says_so
PASS [   0.949s] ( 6/20) am-config::seat_removal a_power_cut_with_the_file_under_its_own_name_alone_loses_nothing
PASS [   1.003s] ( 9/20) am-config::seat_removal a_power_cut_with_the_file_under_its_temporary_name_alone_loses_nothing
PASS [   1.003s] (10/20) am-config::seat_removal a_power_cut_never_puts_the_file_back_over_a_newer_one
Summary [   1.515s] 20 tests run: 20 passed, 0 skipped
```

That each test can fail is shown by the trial changes below, made in `writer.rs` after this run and taken back.

### Trial changes (none committed)

Each was one edit of `crates/am-config/src/writer.rs`, run with `cargo nextest run -p am-config --test seat_removal --no-fail-fast -E 'test(power_cut)'` and taken back by the reverse edit. Afterwards `git status` showed no change under `src/`, and all 20 tests passed.

After a first round of trials 1 and 2 the tests were changed to check the files before what the start says, so that a lost file shows as such. The outputs are of the final tests.

1. The put-back at the start is taken out (`ConfigWriter::open`). 3 of 4 fail; the own-name state passes, as nothing has to be put back there:

```
FAIL [   0.218s] (3/4) am-config::seat_removal a_power_cut_with_the_file_under_its_temporary_name_alone_loses_nothing
  assertion `left == right` failed: own name
    left: None
FAIL [   0.215s] (2/4) am-config::seat_removal a_power_cut_never_puts_the_file_back_over_a_newer_one
FAIL [   0.231s] (4/4) am-config::seat_removal a_power_cut_with_the_file_under_both_names_loses_nothing_and_the_start_says_so
  assertion `left == right` failed: []   (nothing is said)
Summary [   0.232s] 4 tests run: 1 passed, 3 failed, 16 skipped
```

2. `bring_back` renames over the name instead of linking. 2 of 4 fail, and the older file replaces the newer one:

```
FAIL [   0.295s] (4/4) am-config::seat_removal a_power_cut_never_puts_the_file_back_over_a_newer_one
  assertion `left == right` failed: own name
    left: Some("...My own words.\r\nNo last line end")
   right: Some("...Newer words.\r\nNo last line end")
FAIL [   0.273s] (1/4) am-config::seat_removal a_power_cut_with_the_file_under_both_names_loses_nothing_and_the_start_says_so
  assertion `left == right` failed: []   (nothing is said)
Summary [   0.296s] 4 tests run: 2 passed, 2 failed, 16 skipped
```

3. The start finishes the pending removal instead of dropping it (`settle_as` deletes the file). All 4 fail, the own-name state among them:

```
FAIL [   0.248s] (2/4) am-config::seat_removal a_power_cut_with_the_file_under_its_own_name_alone_loses_nothing
  assertion `left == right` failed: own name
    left: None
Summary [   0.256s] 4 tests run: 0 passed, 4 failed, 16 skipped
```

### Choices

- The next start is `ConfigWriter::open` and then `reconcile`, on the same History, as the app does it. That the app prints the line about a file left aside is already tested in `crates/am-app/tests/serve_project.rs`.
- `a_file_left_aside_by_a_crash_is_put_back` stays as it is: it has no pending intent and covers a later removal too.
- DR-580 is not closed here, because the diff holds tests only; Sofia closes it.

## Review Triage Log

Quick review, one round, by inspection. No unmet criterion and no bug in the tests; three findings about the plan's claims.

- low, not fixed here (source, not caused by this story), for the register: on a volume without hard links, a cut with the file under its temporary name alone and the intent pending. Read in the code, not run: `open` cannot put the file back and says where it is, and `settle_as` then takes the missing name for a finished removal and writes a History entry for it. The person's bytes stay whole under the temporary name and the start names them, so nothing is lost, but History records a removal that was refused. The plan's claim now names the limit.
- low, fixed in the plan: "synced" said more than the code shows about the intent; now "committed", with what follows if the cut loses it.
- low, fixed in the plan: the line count was the estimate; it is 88.

## Verification

**Commands:**
- `cargo nextest run -p am-config --test seat_removal` -- expected: all pass
- `git diff --stat origin/main` -- expected: the test file and this plan only

## Finishes

- finished 2026-12-30T19:37:24Z, source a9dafd171d8f
