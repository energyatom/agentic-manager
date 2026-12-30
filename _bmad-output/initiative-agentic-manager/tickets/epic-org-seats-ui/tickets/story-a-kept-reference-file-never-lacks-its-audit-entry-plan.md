---
title: 'A kept reference file never lacks its audit entry'
type: bugfix
ticket: '47'
created: '2026-12-31'
status: built
baseline_revision: '21e60aec08df5fc8f6fc8a05fbd5b2f30b78fb36'
route: oneshot
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: ba03f21fe23f6b49b3446883dbd4e935de69798aa67827880c1405f6d5c790a1
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** (DR-574, security) Adding a reference file saves the copy, then writes its audit entry. When the entry cannot be written the app says so, but the next try finds the same file and answers OK, so the entry stays missing and nobody is told.

**Approach:** Answer OK only when the audit entry for that seat, name and content exists. When it is missing, the retry writes it, or says again that it cannot. Fix the same gap in pasted links if it is there. No file is written over or deleted, and the entry holds none of the file's text.

</frozen-after-approval>

## Implementation Notes

Oneshot, estimated under 100 lines of code in `crates/am-app/src/seat_files.rs`; about 190 in the end, with one read method in `crates/am-store/src/audit.rs`. The ticket is the approved intent; no open question.

### Does the gap exist for pasted links?

Yes, in another shape. Each paste makes a list with a new name (`links-<time>.txt`), so the retry used to answer OK with a second list and its own entry, while the first list stayed in the drop folder with no entry, to be loaded like any other. The red run shows it: two lists after two tries.

### Decisions

- **What counts as the entry:** same action, same target (`<seat>/<name>`), same `sha256`: `Reader::has_audit_entry`, new in am-store's `audit.rs`. The log stores a target redacted, so these two entries now also have `target_sha256`, the hash of the whole target, and that decides. An entry from before this story has no such hash and counts by its target as stored; where that is redacted it cannot say which file it is for, so adding that file again writes one more entry, once.
- **Why am-store:** see the change log; am-app may not name `redact`.
- **Whose name:** on a disk that takes `GUIDE.md` for `guide.md`, the entry and the answer name the file that is there.
- **A log that cannot be read is not an OK:** the try is refused with the same words as a failed write.
- **Pasted links:** before a new list is made, the lists the app named (`links-<time>.txt`, plain files, never a link) that hold exactly these links and have no entry get theirs, and the answer names the first of them. When all of them have entries, a paste is a new list, as before.
- **One at a time:** a lock in the module covers "look, then write", so two requests at once cannot write two entries for one file.
- **Who is named:** the retry's entry names the person who retried; only a person gets this far (`by_a_person`).

### Limits, accepted

- A list that a load has taken and removed before the retry cannot be given its entry any more; the load has its own entries, and the retry makes a new list with one.

### Red run

Before any change under `src/`. `cargo nextest run -p am-app --test access_desk --no-fail-fast`:

```
        FAIL [   1.608s] (11/43) am-app::access_desk a_kept_file_without_its_entry_gets_it_on_the_next_try
    thread 'a_kept_file_without_its_entry_gets_it_on_the_next_try' (66081080) panicked at crates/am-app/tests/access_desk.rs:1562:23:
    no entry, no OK: KeptFileDto { file: "guide.md", size: 11 }

        FAIL [   1.234s] (15/43) am-app::access_desk a_pasted_list_without_its_entry_gets_it_on_the_next_try
    thread 'a_pasted_list_without_its_entry_gets_it_on_the_next_try' (66081172) panicked at crates/am-app/tests/access_desk.rs:1654:9:
    assertion `left == right` failed: one list, try 2
      left: 2
     right: 1

        FAIL [   1.304s] (27/43) am-app::access_desk another_files_entry_does_not_stand_in_for_a_missing_one
    thread 'another_files_entry_does_not_stand_in_for_a_missing_one' (66081268) panicked at crates/am-app/tests/access_desk.rs:1601:5:
    assertion `left == right` failed
      left: [("scout/one.md", "30b5061f9468a257a0773ac313cd742c8fda549db9ccb228c2ed2067f7dc8715")]
     right: [("scout/one.md", "30b5061f9468a257a0773ac313cd742c8fda549db9ccb228c2ed2067f7dc8715"), ("scout/two.md", "30b5061f9468a257a0773ac313cd742c8fda549db9ccb228c2ed2067f7dc8715"), ("scout/one.md", "de36f4dd3adcfb77ae99a6d4d4af6423f1bc9e6d34664badf43889bd7a75ccb3")]
────────────
     Summary [   5.863s] 43 tests run: 40 passed, 3 failed, 0 skipped
error: test run failed
```

Three other new tests passed on the old code. They pin what the fix must not break: one entry for a name the log redacts, one entry when a file is added many times at once, and no entry for a link, a person's own file or another list in the drop folder. After the red run only the key-shaped name in the first of them was respelled.

## Plan Change Log

- After review round 2, the commit's gate refused the code: `xtask check-deps` lets only listed sink files name `redact`, and `seat_files.rs` is not one. The list is not widened. The lookup moved into am-store's `audit.rs`, and `target_sha256` is now on every entry of the two actions, which also closes round 1's "a secret registered later". No review round has seen this part. The tests failed first:

```
a_name_that_is_redacted_later_keeps_its_one_entry: assertion `left == right` failed  left: 2  right: 1
error[E0432]: unresolved import `am_store::audit::TARGET_HASH`
error[E0599]: no method named `has_audit_entry` found for struct `Reader` in the current scope
   --> crates/am-store/tests/audit.rs:862:14
xtask::check_deps current_workspace_passes: crates/am-app/src/seat_files.rs:15: names redact, one of the redaction layer's checks
```

- The gate run before that stopped at `am-e2e::rule_09_key_use_off_worker key_use_does_not_block_the_runtime_while_the_lock_is_held` ("the Account lab is not known"), the flake of DR-357 (closed 2026-12-14). It is outside this story, and its file passed alone (7 of 7).

## Review Triage Log

### Round 1 (one read-only reviewer): 2 medium, 4 low

The tests came first and failed (`cargo nextest run -p am-app --test access_desk --no-fail-fast`, 47 run, 3 failed):

```
a_name_in_other_letters_gets_the_entry_of_the_file_that_is_there: assertion `left == right` failed  left: "GUIDE.md"  right: "guide.md"
a_redacted_names_entry_does_not_stand_in_for_another: called `Result::unwrap_err()` on an `Ok` value: KeptFileDto { .. size: 5 }
every_list_of_the_same_links_gets_its_entry: called `Result::unwrap_err()` on an `Ok` value: PastedLinksDto { file: "links-20260102T000000000Z.txt", .. }
```

| Finding | Verdict | Result |
|---|---|---|
| On a disk that ignores case, the entry named a file that is not there, and the real name's stayed missing | medium | Fixed: `name_there` |
| Two names the log redacts to the same text shared one entry, so OK could be answered without one | medium | Fixed: `target_sha256` |
| A list that cannot be read was passed over, and a second one made | low | Fixed: refused; one a load has just taken away is still passed over |
| No test for an unreadable log, or for two lists without entries | low | Added |
| A secret registered later changes how the name is redacted, so a second entry is possible | low | Accepted at first; fixed later, see the change log |
| One read of the log for each earlier list of the same links, under the lock | low | Not changed: loads take lists away, so few are ever there |

### Round 2 (the same reviewer): no medium or higher, 4 low

Both mediums and the fixed lows of round 1 are closed. A hook refused the reviewer's read of this plan (a `sed` over it), so the reviewer judged from source and tests alone. The sharpened test failed first:

```
every_list_of_the_same_links_gets_its_entry: assertion `left == right` failed: links-20261230T194328281Z.txt could not be saved. The project's runtime folder cannot be written, ..  left: Invalid  right: Failed
```

| Finding | Verdict | Result |
|---|---|---|
| The refusal for an unreadable list spoke of another file and of the folder | low | Fixed: it names the list |
| `name_there` fell back to the typed name when it found none | low | Fixed: refused |
| An entry with a redacted name from before this story gets a second one | low | Accepted: the old entry cannot say which file it is for; in the decisions above |
| A hard link in the seat's folder could give the other link's name | low | Not changed: the app never makes one |

## Verification

**Commands:**
- `cargo nextest run -p am-app --test access_desk` and `cargo nextest run -p am-store --test audit` -- expected: all pass
- the commit's `just check` -- expected: green

## Finishes

- finished 2026-12-30T19:44:46Z, source 0de2b4a8f9f1
- finished 2026-12-30T20:10:00Z, source ba03f21fe23f
