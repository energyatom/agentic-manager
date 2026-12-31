---
title: "The audit log never holds a plain hash of a file that a Source loads"
type: bugfix
ticket: '55'
created: '2026-12-31'
status: built
baseline_revision: 'ff10f16'
route: oneshot
route_source: auto
risk: high
review: 'separate verify-only security review of the PR'
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: b7590116bf55fe410da9a331a434536125dc5353ea6d0e7be7ba57f0d9de45ff
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** (DR-603, security, must close) When a Source loads a file, six audit entries hold the plain `sha256` of the whole file: `load.claimed`, `load.record_stored`, `load.claim_failed`, `load.start_failed`, `load.cleanup_ran` and `load.held_released`. A pasted list of links is such a file and can hold tokens, so the log still has the value that story 53 took out of the paste's own entry.

**Approach:** First list everything that reads the hash from these entries. Then write it in all six as story 53 does: `content_hmac_sha256`, HMAC-SHA256 under the project's key of `content`, a NUL and the file's bytes. The working tables keep the plain hash. Entries from before stay as they are and still verify. The key is never logged or exported.

</frozen-after-approval>

## Implementation Notes

### First step: everything that reads the hash of these six entries

Searched in `crates/`, `xtask/` and `web/src/`: the six action names, and every use of `audit_args`, `has_audit_entry`, `config_note_args`, `export_audit_jsonl`, `verify_jsonl`, `verify_audit_chain` and `FROM audit_log`.

| Reader | What it does with the hash | When it is keyed |
|---|---|---|
| `Reader::verify_audit_chain` | Hashes the stored text of `args` as it is; the value means nothing to it | No change; old and new entries verify together |
| `Reader::export_audit_jsonl`, `agentic audit export` | Copies `args` as it is | No change; the export has the keyed hash |
| `verify_jsonl`, `agentic audit verify` | Recomputes the chain from the export's nine fields | No change; needs neither the content nor the key |
| `Reader::has_audit_entry` | Compares a content hash, but its one caller (`recorded` in `am-app/src/seat_files.rs`) asks only for `knowledge.file-kept` and `inbox.links-pasted` | Not concerned |
| `Reader::audit_args` | Gives text arguments by key; no caller asks for a `load.*` action | Not concerned |
| `Reader::config_note_args` and its indexed form | Only notes of `config.*` heads | Not concerned |
| SQL over `audit_log` in `resume.rs`, `budget.rs`, `schedule.rs`, `stop_flag.rs`, `legacy.rs`, `user.rs` | Each names another action or another argument (`legacy.rs`: a decision's id) | Not concerned |
| SQL in `sources.rs` (`loads_since_by_fire`) | Reads `load.started` and its `scheduled_for`, no hash | Not concerned |
| What a load compares (`claim_of`, `cleanup_of`, `held`, `held_files`, `source_records`) | Reads the working tables, never the log | No change: the tables keep the plain hash |
| HTTP API, WebSocket, screens | None shows an audit entry | Not concerned |
| Tests | `connectors_retry_held.rs` counts `load.held_released` and reads its actor | No change |

**No reader needs the plain hash**, so the story goes on.

### Decisions

- **The hash needs the file's bytes, and the writer has none.** The writer knows a file only by its `sha256`. An HMAC of that hash would be another form than story 53's, and one list would then have two different hashes in the log. So the hash is taken where the bytes are read.
- **How the key reaches the entries:** the Store, Writer and connector never receive the key. Its type and its file's reader are in am-store (`audit_key.rs`), as since story 47. As in stories 47 and 53, the caller opens the key (`AuditKey::open`) and hands the writer only the finished hash. The key is in the load's own parts (`LoadDeps`), opened by `deps_of` in am-app, which knows the runtime folder. The connector is given only something to write the bytes to.
- **The writer cannot be given a plain hash by mistake:** the commands take a `ContentTag`, a type that only the key makes, not a `String`.
- **The bytes are streamed**, since a file may be large: the connector writes them into the key's hasher (`Connector::read_into`) and refuses when they no longer have the `sha256` that was listed. This is one more read of each file a load claims.
- **Order:** the hash is taken before the claim. A file that changed or cannot be read by then is not claimed; it stays in the drop folder and is named in the load's Failure item.
- **A file that failed before its claim is a retry for the watch** (review of PR 402, M1). It leaves no claim, so the watch took it for a file never tried and started a load at every look. The load now names such files in its outcome (`LoadOutcome::unread`, the plain sha256, in memory only), and the watch waits with them as with any file that failed for a cause outside it: 1 minute, doubling up to 1 hour. Nothing is written for the file, so the log has no entry that would need a hash, and a changed file is still not claimed. A file whose content changed has another sha256 at the next look, so it is loaded at once.
- **Names a listing has and the drop folder's path check refuses** (those starting with `~`) are not treated apart: they fail as before this story, with one Failure item for each try, and now back off as they did then.
- **A key that cannot be read** (a link, readable by others, not whole): no load starts and no held file is released, and the words name the key's file and what is wrong. Nothing is claimed and no `load.*` entry is written.
- **`load.held_released`:** a release is by a person, and the load right after it reads the same folder. The hash comes from the file in the drop folder. When the folder no longer lists that file (it is gone, or was written to in the last seconds), there are no bytes to take: the entry says `content_hmac_sha256: null`, never a plain hash. The working table still names the file.

### What this story does not change

- The working tables, the parser notice's detail (`notices`) and the names of record copies keep the plain hash. They are not the audit log.
- The terminal shows the owner the first 12 characters of the hash, as before. It is not logged.
- `load.page_read` and the other entries with a plain hash are in DR-604, for the owner.

### Red run

Before any change under `src/`. `cargo nextest run -p am-e2e --test connectors_keyed_hash --no-fail-fast`:

```
        FAIL [   1.277s] (1/6) am-e2e::connectors_keyed_hash the_release_of_a_file_that_is_gone_has_no_hash
    assertion `left == right` failed
      left: None
     right: Some(Null)
        FAIL [   1.303s] (2/6) am-e2e::connectors_keyed_hash a_key_that_cannot_be_read_stops_the_load
    load 01a2ccad-c8c2-70ef-b015-3d73418f168a succeeded: 0 loaded, 1 skipped, 0 failed, 0 left for later
      left: 0
     right: 1
        FAIL [   1.654s] (3/6) am-e2e::connectors_keyed_hash an_entry_of_an_older_version_still_verifies
        FAIL [   1.718s] (4/6) am-e2e::connectors_keyed_hash one_content_has_one_hash_in_a_project_and_another_elsewhere
      left: {"none"}
     right: {"4b121649013109fe9b55cc22e892d4c05d2dad039d30e292b1854047787b9d29"}
        FAIL [   1.927s] (5/6) am-e2e::connectors_keyed_hash what_a_broken_off_load_left_is_named_by_the_keyed_hash
    assertion `left == right` failed: {"action":"load.cleanup_ran", ... "args":{"ran":"left","sha256":"8205eadc0c3b42679b3f7ccd6a91b685514492dd8666c99cb3a8fd5c403acb5b"}, ...
        FAIL [   1.993s] (6/6) am-e2e::connectors_keyed_hash a_loaded_list_leaves_no_plain_hash_in_the_log
    {"action":"load.claimed", ... "args":{"claims":1,"sha256":"8205eadc0c3b42679b3f7ccd6a91b685514492dd8666c99cb3a8fd5c403acb5b"}, ...
     Summary [   1.994s] 6 tests run: 0 passed, 6 failed, 0 skipped
error: test run failed
```

`cargo nextest run -p am-store --test audit_key --no-fail-fast`, which stopped at the compile:

```
error[E0599]: no method named `content_tagger` found for struct `AuditKey` in the current scope
  --> crates/am-store/tests/audit_key.rs:71:30
error: could not compile `am-store` (test "audit_key") due to 2 previous errors
```

### Red run

For the review's M1, on a45341bc, before any further change under `src/`. `cargo nextest run -p am-e2e --test connectors_watch --no-fail-fast`:

```
        FAIL [   2.282s] ( 2/13) am-e2e::connectors_watch a_file_that_cannot_be_read_back_is_tried_again_with_a_back_off
    thread 'a_file_that_cannot_be_read_back_is_tried_again_with_a_back_off' (74871702) panicked at crates/am-e2e/tests/trust/connectors_watch.rs:407:5:
    10 loads: tries back off
        FAIL [   3.004s] ( 4/13) am-e2e::connectors_watch a_file_that_cannot_be_read_back_starts_no_load_at_every_look
    assertion `left == right` failed: no load per look
      left: (16, 16)
     right: (1, 1)
     Summary [   7.480s] 13 tests run: 11 passed, 2 failed, 0 skipped
error: test run failed
```

## Plan Change Log

- Reopened for the review of PR 402 (M1): the watch backs off for a file that failed before its claim. That a changed file is not claimed is still held by `a_file_that_changed_since_it_was_listed_is_not_claimed`.
- After the red run: one more test, `a_file_that_changed_since_it_was_listed_is_not_claimed`, for the new step between the listing and the claim. It uses the new parts of `LoadDeps`, so it was written with the code and has no red run of its own.

## Verification

- `cargo nextest run -p am-e2e --test connectors_keyed_hash` and `-p am-store --test audit_key` -- expected: all pass
- the commit's `just check` -- expected: green

## Finishes

- finished 2026-12-31T15:24:41Z, source c24a46f7d288
- finished 2026-12-31T15:47:31Z, source b7590116bf55
