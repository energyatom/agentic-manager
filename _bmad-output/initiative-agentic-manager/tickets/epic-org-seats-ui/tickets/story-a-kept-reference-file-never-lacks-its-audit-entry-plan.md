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
source_seal: 4bba01032f58f4cdc872393befd480696a5e5dc64eaff084c115fe7d6c46090e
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

### Red run: the keyed hash (owner, 2026-12-31)

Before any change under `src/` for it. `cargo nextest run -p am-app -p am-store --test access_desk --test audit --test audit_key --test legacy --no-fail-fast`, which stopped at the compile (so the new tests in `access_desk.rs` had no run of their own):

```
error[E0432]: unresolved import `am_store::audit_key`
  --> crates/am-store/tests/audit_key.rs:11:15
error[E0432]: unresolved import `am_store::audit::TARGET_HMAC`
  --> crates/am-store/tests/audit.rs:13:5
error[E0599]: no method named `audit_target_key` found for struct `RuntimeLayout` in the current scope
   --> crates/am-store/tests/legacy.rs:211:25
error[E0061]: this method takes 3 arguments but 4 arguments were supplied
   --> crates/am-store/tests/audit.rs:865:14
error: could not compile `am-store` (test "audit_key") due to 6 previous errors
error: could not compile `am-store` (test "legacy") due to 2 previous errors
error: could not compile `am-store` (test "audit") due to 4 previous errors
```

### Red run: the verify-only review's findings

Before the fixes. `cargo nextest run -p am-app -p am-store --test access_desk --test legacy --no-fail-fast`:

```
        FAIL [   1.268s] (17/71) am-app::access_desk a_key_that_cannot_be_used_is_not_an_ok
    thread 'a_key_that_cannot_be_used_is_not_an_ok' (70766416) panicked at crates/am-app/tests/access_desk.rs:1748:5:
    guide.md was saved, but the audit log could not be written. Nothing else was changed.
        FAIL [   0.079s] (49/71) am-store::legacy a_reserved_name_in_other_letters_is_not_taken
    thread 'a_reserved_name_in_other_letters_is_not_taken' (70767267) panicked at crates/am-store/tests/legacy.rs:234:9:
    AUDIT-TARGET.KEY
     Summary [   6.920s] 71 tests run: 69 passed, 2 failed, 0 skipped
```

## Plan Change Log

- **Verify-only review of the keyed hash (reopened):** one medium. On a disk that ignores case, a legacy folder's `AUDIT-TARGET.KEY` was taken over and then used as the key, so whoever supplied the folder knew it. Fixed: am-store's `reserved` compares in lower case, for every name it holds. One low, also fixed: the refusal for a key that cannot be used now says why, with the `chmod 600` advice. The other lows are registered by the manager.
- **Owner, 2026-12-31 (reopened):** no unsalted `target_sha256` in the audit log. The entries of the two actions now have `target_hmac_sha256` instead: HMAC-SHA256 of the whole target under a random 32-byte key of the project, `audit-target.key` in its runtime folder (`RuntimeLayout::audit_target_key`), mode 600. Where the points above or below say `target_sha256`, this replaces it; it never was in a merged version. This part gets a separate verify-only review before the merge.
  - **No new crate:** HMAC (RFC 2104) is written out over the pinned `sha2` and tested with RFC 4231's vectors; the key's 244 random bits are two v4 UUIDs, which `uuid` (already am-store's) takes from the OS random number generator.
  - **The key stays in am-store's `audit_key.rs`:** it has no accessor, no `Serialize` and a redacted `Debug`; it is in no log line and no error, and the audit export and the database backups read only `state.db`.
  - **Made once:** written in full to a file of its own, then linked to its name, so a crash leaves no cut key and two at once get one key. A key file that is a link, not 32 bytes or readable by others is refused (the try is not OK) and never replaced.
  - **Entries from before:** not touched; one without a keyed hash counts by its target as stored, as decided above. If the key file is lost a new one is made, and adding a file again writes one more entry, once.
  - **A legacy `.agentic` folder's file of that name is not taken over:** a project folder can come from someone else, who would then know the key.
  - The entry's `sha256` of the file's content is as it was before this story; the owner's answer is about the target.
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
- `cargo nextest run -p am-app -p am-store --test access_desk --test audit --test audit_key --test legacy` -- expected: all pass (100 of 100 with the keyed hash)
- the commit's `just check` -- expected: green

## Finishes

- finished 2026-12-30T19:44:46Z, source 0de2b4a8f9f1
- finished 2026-12-30T20:10:00Z, source ba03f21fe23f
- finished 2026-12-31T07:05:20Z, source d90df9e45f41
- finished 2026-12-31T07:55:34Z, source 4bba01032f58
