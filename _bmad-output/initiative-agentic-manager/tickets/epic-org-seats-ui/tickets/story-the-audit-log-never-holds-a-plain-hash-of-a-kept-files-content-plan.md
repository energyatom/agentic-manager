---
title: "The audit log never holds a plain hash of a kept file's content"
type: bugfix
ticket: '53'
created: '2026-12-31'
status: built
baseline_revision: '87fb3b641ce2d59fbf5f49fb1d3f0609d6187d30'
route: oneshot
route_source: auto
risk: high
review: 'separate verify-only security review of the PR'
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: 3c9b2b0f7dd507553cca59478bedfe6da1e3699b24e0a3012a5147b18e71121a
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** (DR-598, security, must close) The audit entries for a kept reference file (`knowledge.file-kept`) and for a list of pasted links (`inbox.links-pasted`) hold the plain `sha256` of the content. A pasted list can hold tokens in its URLs, and whoever can read the log or an export can test a guess against a plain hash.

**Approach:** First list everything that reads this hash. Then write it as HMAC-SHA256 under the project's key from story 47 (`audit-target.key`), under a name of its own, with no plain hash in a new entry. Entries from before stay as they are, still verify and still count in the lookup. The key is never logged or exported.

</frozen-after-approval>

## Implementation Notes

### First step: everything that reads the hash

Searched in `crates/`, `xtask/` and `web/src/`: every use of `has_audit_entry`, `audit_args`, `config_note_args`, `export_audit_jsonl`, `verify_jsonl`, `verify_audit_chain` and `FROM audit_log`, the two action names, and every `sha256` field of an audit entry.

| Reader | What it does with the hash | When it is keyed | Test |
|---|---|---|---|
| `Reader::has_audit_entry` (`am-store/src/audit.rs`), called only by `recorded` in `am-app/src/seat_files.rs` | **The one reader of its value:** compares it with the hash of the bytes on disk, to say whether the entry exists | Must change: compares the keyed hash, and the plain one for an entry that has no keyed one | `an_entry_is_found_by_its_action_target_and_content`, `an_entry_of_an_older_version_still_counts_for_its_content` |
| The writer's check in `execute` (`am-store/src/lib.rs`) | `WriteCommand::Audit { hash }` must be 64 hex characters, and is stored as `sha256` | Not used by these two actions any more: `hash` is `None`, the keyed hash is an argument, as `target_hmac_sha256` is | the two above |
| `Reader::verify_audit_chain` | Hashes the stored text of `args` as it is; the value means nothing to it | No change; old and new entries verify together | `an_entry_of_an_older_version_still_counts_for_its_content` |
| `Reader::export_audit_jsonl` and `agentic audit export` (`am-app/src/cli.rs`) | Copies `args` as it is | No change; the export has the keyed hash under its own name | `no_plain_hash_of_the_content_is_kept_anywhere` |
| `verify_jsonl` and `agentic audit verify` | Recomputes the chain from the export's nine fields; any `args` | No change; never needed the content or the key | both of the above |
| `Reader::audit_args` | Gives every text argument by key; no caller in the app's own code reads these two actions | No change | `an_entry_of_an_older_version_still_counts_for_its_content` |
| `Reader::config_note_args` (and its indexed form) | Reads only `config.*` notes written with a config intent | Not concerned | -- |
| SQL over `audit_log` in `resume.rs`, `budget.rs`, `schedule.rs`, `sources.rs`, `stop_flag.rs`, `legacy.rs`, `user.rs` | Each names another action or another argument (`legacy.rs`: the decision's id) | Not concerned | -- |
| HTTP API, WebSocket, screens (`am-server`, `am-api`, `web/src`) | None shows or returns an audit entry; their `sha256` fields are of config files. `KeptFileDto` and `PastedLinksDto` have no hash | Not concerned | -- |
| Database backups, move of a legacy folder | Copy `state.db` whole | No change | -- |
| Tests | `access_desk.rs` (`audited`) and `audit.rs` compared the plain hash | Changed to the keyed one | -- |

**No reader needs the plain hash**, so the story goes on.

### Entries from before this story

Two forms are in real logs: `sha256` alone (before 47) and `sha256` with `target_hmac_sha256` (47). Neither is touched.

### Decisions

- **The name:** `content_hmac_sha256`, like `target_hmac_sha256`. It tells the two apart: an entry that has it is judged by it alone; one that has not, by its `sha256`. No version number and no migration.
- **The lookup takes the content**, not a hash of it: `has_audit_entry(key, action, target, content)`. The plain hash is then computed only inside am-store, only to read an old entry.
- **One key, two kinds of tag:** `AuditKey::tag` for a target, as before, and `AuditKey::tag_content` for content, which need not be text and is kept apart by a prefix (change log).
- **A lost key** gives a new one, and adding the file again writes one more entry, once: as for the target since 47.
- **What still shows:** two entries of one project with the same content have the same keyed hash. The lookup needs that, and it says nothing to one without the key.

### Other audit entries with a plain hash of content (listed, not changed)

For the owner; none of them is changed here.

| Entry | Field | Hash of |
|---|---|---|
| `load.claimed`, `load.record_stored`, `load.claim_failed`, `load.start_failed`, `load.cleanup_ran`, `load.held_released` (`sources.rs`) | `sha256` | the whole file a Source loads. **A pasted list is such a file:** its Source's next load writes the plain hash of the same list to the log |
| `load.page_read` (`pages.rs`) | `sha256` | a page that was read |
| `folder.read`, `folder.write` (`am-tools/src/lib.rs`) | `sha256` | a file of a linked folder |
| `approval.held` and the other `approval.*` (`approval.rs`) | `arguments_sha256` | a tool call's arguments |
| `inbox.resolved` (`lib.rs`, `overflow.rs`) | `note_sha256` | a person's note; short, so easy to guess |
| `step.finished`, `model_call.settled+step.finished`, `model_call.settled+step.looped_back`, `load.finished`, `review.verdict` | `output_sha256` | a step's output or the app's own words |
| `run.start_key` (`schedule.rs`) | `key_sha256` | the key a caller gives to start a run once |
| `config.*` (`config_history.rs`, `user.rs`) | `before_sha256`, `after_sha256` | a config file |
| a refused tool call (`am-engine/src/toolgate.rs`) | target `unknown:<sha256>` | the name of a tool that does not exist |

### Red run

Before any change under `src/`. `cargo nextest run -p am-app --test access_desk --no-fail-fast`:

```
        FAIL [   1.488s] (11/54) am-app::access_desk a_kept_file_without_its_entry_gets_it_on_the_next_try
    assertion `left == right` failed
      left: [("scout/guide.md", "eef862ac27487ec77e650ce0aadf95238c93e98245819a12cc8d9de56ca8f59e")]
     right: [("scout/guide.md", "65896552be6e78a36a28addb8c5ece620500a34e131c9399200291f9e6eb9e7c")]
        FAIL [   1.261s] (25/54) am-app::access_desk a_pasted_list_without_its_entry_gets_it_on_the_next_try
        FAIL [   1.017s] (31/54) am-app::access_desk another_files_entry_does_not_stand_in_for_a_missing_one
        FAIL [   1.185s] (35/54) am-app::access_desk an_entry_with_a_plain_hash_still_counts_for_its_content
    thread 'an_entry_with_a_plain_hash_still_counts_for_its_content' (73425759) panicked at crates/am-app/tests/access_desk.rs:1841:9:
        FAIL [   1.132s] (44/54) am-app::access_desk no_plain_hash_of_the_content_is_kept_anywhere
    thread 'no_plain_hash_of_the_content_is_kept_anywhere' (73425917) panicked at crates/am-app/tests/access_desk.rs:1800:17:
    a plain hash in hex in the export
     Summary [   5.769s] 54 tests run: 49 passed, 5 failed, 0 skipped
error: test run failed
```

`cargo nextest run -p am-store --test audit --no-fail-fast`, which stopped at the compile:

```
error[E0432]: unresolved import `am_store::audit::CONTENT_HMAC`
  --> crates/am-store/tests/audit.rs:13:23
error[E0308]: mismatched types
   --> crates/am-store/tests/audit.rs:866:56
866 |             .has_audit_entry(&project, action, target, text.as_bytes())
error: could not compile `am-store` (test "audit") due to 6 previous errors
```

### Red run: the verify-only review's finding

Before the fix. `cargo nextest run -p am-app --test access_desk --no-fail-fast`; the other five fail because they expect the new form of the hash:

```
        FAIL [   0.901s] ( 2/55) am-app::access_desk a_files_content_never_has_the_hash_of_a_target
    thread 'a_files_content_never_has_the_hash_of_a_target' (73751517) panicked at crates/am-app/tests/access_desk.rs:1835:5:
    assertion `left != right` failed
      left: "1e6b687168c3da22868bbeda5cabbe1656110ce1a1e141d22d6a830d54ef67a8"
     right: "1e6b687168c3da22868bbeda5cabbe1656110ce1a1e141d22d6a830d54ef67a8"
     Summary [   5.256s] 55 tests run: 49 passed, 6 failed, 0 skipped
```

`cargo nextest run -p am-store --test audit --no-fail-fast`:

```
error[E0599]: no method named `tag_content` found for struct `AuditKey` in the current scope
   --> crates/am-store/tests/audit.rs:848:58
error: could not compile `am-store` (test "audit") due to 4 previous errors
```

## Plan Change Log

- **Verify-only review of PR 398 (reopened):** can merge, with two small fixes. (1) A file whose content is its own target's words had one hash for both, since one key tagged both alike. The content is now tagged as `content`, a NUL, then the bytes (`AuditKey::tag_content`); a stored target holds no NUL, so the two never meet. A target's tag is as 47 wrote it. The form without the prefix was never in a merged version. (2) Stray tool text at the end of this plan is removed.
- The `load.*` entries become a story of their own (manager, 2026-12-31).

## Verification

- `cargo nextest run -p am-app -p am-store --test access_desk --test audit --test audit_key --test legacy --test audit_cli` -- expected: all pass (114 of 114)
- the commit's `just check` -- expected: green

## Finishes

- finished 2026-12-31T13:35:22Z, source 0b6ce6559cdc
- finished 2026-12-31T13:57:36Z, source 3c9b2b0f7dd5
