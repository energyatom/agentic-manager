//! Story 1.7: the hash-chained audit log (AD-25, R10). One test per row of
//! the story's I/O matrix at the store level: redacted `args` per command,
//! the JSON Lines export and its chain check (clean, altered, removed,
//! reordered, not JSON), audited migrations, and a chain written by story
//! 1.6 binaries (no `args`, the spike's hash formula) that keeps verifying
//! after the migration. The RULE-16 trust test is
//! `am-e2e/tests/trust/rule_16_audit_log.rs`; the CLI is `am-app/tests/audit_cli.rs`.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use am_domain::{Actor, Taint, Usage};
use am_store::audit::{CONTENT_HMAC, TARGET_HMAC};
use am_store::audit_key::AuditKey;
use am_store::{
    OpenReport, Reader, SCHEMA_VERSION, Store, StoreError, TriggerRow, WriteCommand, verify_jsonl,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn sys() -> Actor {
    Actor::System {
        component: "test".into(),
    }
}

/// The runtime folder the store opens (story 1.13): `rt/` in `root`.
fn layout(root: &Path) -> am_domain::RuntimeLayout {
    am_domain::RuntimeLayout::at(root.join("rt"))
}

fn db(root: &Path) -> PathBuf {
    layout(root).state_db()
}

fn open_project(root: &Path) -> Result<(Store, OpenReport), StoreError> {
    am_store::open_runtime(&layout(root), "test-mac".into())
}

fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// The hash of the config snapshot the run is pinned to (story 3.1).
fn config_hash() -> String {
    sha256_hex("the config files")
}

/// A project after a run, a settle, a trigger and an `Audit` with a hash.
fn populated(root: &Path) -> Store {
    let (store, _) = open_project(root).unwrap();
    let w = store.writer();
    w.exec(
        sys(),
        WriteCommand::CreateRun {
            run_id: "run-1".into(),
            workflow: "wf-1".into(),
            origin: "manual".into(),
            steps: vec!["a".into(), "b".into()],
            config_hash: Some(config_hash()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        },
    )
    .unwrap();
    let steps = store.reader().unwrap().steps("run-1").unwrap();
    let (a, b) = (steps[0].id.clone(), steps[1].id.clone());
    w.exec(
        sys(),
        WriteCommand::StartStep {
            step_run_id: a.clone(),
        },
    )
    .unwrap();
    for (call, seq) in [("call-1", 1), ("call-2", 2)] {
        w.exec(
            sys(),
            WriteCommand::ReserveCall {
                step_run_id: a.clone(),
                call_id: call.into(),
                call_seq: seq,
                // Story 3.7: the writer prices the call from its terms (fake:
                // 3.00 and 15.00 USD per million tokens, 0.92 EUR per USD).
                price: am_domain::money::CallPrice {
                    input_micro_usd_per_mtok: 3_000_000,
                    output_micro_usd_per_mtok: 15_000_000,
                    local: false,
                },
                rate: am_domain::money::Rate {
                    currency: "EUR".into(),
                    company_micro_per_usd: Some(920_000),
                    snapshot: "rates-1".into(),
                    prices_updated: Some("2026-11-01".into()),
                },
                counted_input_tokens: 1_000,
                max_output_tokens: 4_096,
                week: "2026-11-23".into(),
                team: "core".into(),
                // Story 3.3: raised, never lowered (AD-10).
                taint: Taint::Clean,
                purpose: am_store::CallPurpose::Turn,
                prompt: vec![],
                account: "test-account".into(),
                model: "test-model".into(),
                turn: seq,
                try_kind: am_store::TryKind::First,
                window: None,
                caps: am_store::CallCaps::none("2026-11".to_string()),
            },
        )
        .unwrap();
    }
    w.exec(
        sys(),
        WriteCommand::SettleCall {
            call_id: "call-1".into(),
            usage: Some(Usage {
                input_tokens: 11,
                output_tokens: 7,
            }),
            left: None,
            reply: None,
        },
    )
    .unwrap();
    w.exec(
        sys(),
        WriteCommand::MarkLost {
            call_id: "call-2".into(),
            left: None,
        },
    )
    .unwrap();
    w.exec(
        sys(),
        WriteCommand::FinishStep {
            step_run_id: a,
            status: "succeeded".into(),
            output: Some("the first step's answer".into()),
        },
    )
    .unwrap();
    // Story 3.3: the writer enforces AD-8's transitions, so step b starts
    // before it finishes (a queued step never finishes, and `skipped` is
    // not a step state).
    w.exec(
        sys(),
        WriteCommand::StartStep {
            step_run_id: b.clone(),
        },
    )
    .unwrap();
    w.exec(
        sys(),
        WriteCommand::FinishStep {
            step_run_id: b,
            status: "failed".into(),
            output: None,
        },
    )
    .unwrap();
    w.exec(
        sys(),
        WriteCommand::FinishRun {
            run_id: "run-1".into(),
            status: "succeeded".into(),
        },
    )
    .unwrap();
    w.exec(
        sys(),
        WriteCommand::UpsertTrigger {
            trigger: TriggerRow {
                id: "trigger-1".into(),
                cron: "0 9 * * *".into(),
                tz: "UTC".into(),
                catch_up: "once".into(),
                state: "active".into(),
                next_fire: Some("2026-11-21T09:00:00.000Z".into()),
                last_fired: None,
            },
        },
    )
    .unwrap();
    w.exec(
        sys(),
        WriteCommand::RecordFire {
            trigger_id: "trigger-1".into(),
            scheduled_for: "2026-11-21T09:00:00.000Z".into(),
            kind: "on_time".into(),
            next_fire: "2026-11-22T09:00:00.000Z".into(),
        },
    )
    .unwrap();
    w.exec(
        sys(),
        WriteCommand::Audit {
            action: "folder.read".into(),
            target: "root-1:notes/a.md".into(),
            outcome: "ok".into(),
            hash: Some(sha256_hex("the file's bytes")),
            args: Default::default(),
        },
    )
    .unwrap();
    store
}

fn export_of(reader: &Reader) -> (String, u64, String) {
    let mut out = Vec::new();
    let (count, head) = reader.export_audit_jsonl(&mut out).unwrap();
    (String::from_utf8(out).unwrap(), count, head)
}

fn export(store: &Store) -> (String, u64, String) {
    export_of(&store.reader().unwrap())
}

fn entries(text: &str) -> Vec<Value> {
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn entry<'a>(all: &'a [Value], action: &str) -> &'a Value {
    all.iter()
        .find(|e| e["action"] == action)
        .unwrap_or_else(|| panic!("no {action} entry"))
}

// ------------------------------------------------------------ export shape

#[test]
fn export_has_one_object_per_entry_with_the_nine_fields() {
    let dir = tempfile::tempdir().unwrap();
    let store = populated(dir.path());
    let (text, count, head) = export(&store);
    let all = entries(&text);
    assert_eq!(all.len() as u64, count);
    let rows: i64 = Connection::open(db(dir.path()))
        .unwrap()
        .query_row("SELECT count(*) FROM audit_log", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows as u64, count);
    for e in &all {
        let mut keys: Vec<&str> = e.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                "action",
                "actor",
                "args",
                "at",
                "entry_hash",
                "outcome",
                "prev_hash",
                "seq",
                "target"
            ]
        );
        assert!(e["actor"].is_object(), "{e}");
    }
    assert_eq!(all[0]["prev_hash"], "genesis");
    assert_eq!(all.last().unwrap()["entry_hash"], head.as_str());
    let ok = verify_jsonl(text.as_bytes()).unwrap();
    assert_eq!((ok.entries, ok.head), (count, head));
    assert_eq!(store.reader().unwrap().verify_audit_chain().unwrap(), None);
}

#[test]
fn args_are_redacted_ids_hashes_counts_and_statuses() {
    let dir = tempfile::tempdir().unwrap();
    let store = populated(dir.path());
    let (text, _, _) = export(&store);
    let all = entries(&text);

    assert_eq!(
        entry(&all, "run.created")["args"],
        json!({"config_hash": config_hash(), "origin": "manual", "steps": 2, "workflow": "wf-1"})
    );
    // Story 3.7 (row 26, owner Q4): the writer's amounts, in both
    // currencies, with the flags; never a caller's `cost_micro_usd`. Usage
    // 11/7 at 3.00 and 15.00 per million is 138 micro-USD, x 0.92 = 126.96,
    // rounded up to 127 micro-EUR.
    assert_eq!(
        entry(&all, "model_call.settled")["args"],
        json!({
            "at_reservation": false,
            "currency": "EUR",
            "input_tokens": 11,
            "output_tokens": 7,
            "over_reservation": false,
            "settled_micro_company": 127,
            "settled_micro_usd": 138,
        })
    );
    assert_eq!(
        entry(&all, "model_call.reserved")["args"]["reserved_micro_usd"],
        64_440
    );
    assert_eq!(
        entry(&all, "model_call.reserved")["args"]["reserved_micro_company"],
        59_285
    );
    let finished: Vec<&Value> = all
        .iter()
        .filter(|e| e["action"] == "step.finished")
        .collect();
    assert_eq!(
        finished[0]["args"],
        json!({"output_sha256": sha256_hex("the first step's answer"), "status": "succeeded"})
    );
    assert_eq!(
        finished[1]["args"],
        json!({"output_sha256": null, "status": "failed"})
    );
    assert_eq!(
        entry(&all, "run.finished")["args"],
        json!({"status": "succeeded"})
    );
    assert_eq!(
        entry(&all, "folder.read")["args"],
        json!({"sha256": sha256_hex("the file's bytes")})
    );
    assert_eq!(entry(&all, "trigger.fired")["args"]["kind"], "on_time");
    assert!(!text.contains("the first step's answer"), "{text}");
}

#[test]
fn an_audit_entry_without_a_hash_has_null_args() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    store
        .writer()
        .exec(
            sys(),
            WriteCommand::Audit {
                action: "egress.blocked".into(),
                target: "host-1".into(),
                outcome: "not on the allow-list".into(),
                hash: None,
                args: Default::default(),
            },
        )
        .unwrap();
    let (text, _, _) = export(&store);
    assert_eq!(
        entry(&entries(&text), "egress.blocked")["args"],
        Value::Null
    );
    verify_jsonl(text.as_bytes()).unwrap();
}

// ------------------------------------------------------------ chain check

#[test]
fn an_altered_middle_line_is_named_by_seq_and_line() {
    let dir = tempfile::tempdir().unwrap();
    let store = populated(dir.path());
    let (text, _, _) = export(&store);
    let mut all = entries(&text);
    let i = all.len() / 2;
    let seq = all[i]["seq"].as_i64().unwrap();
    all[i]["outcome"] = json!("refused");
    let bad: String = all
        .iter()
        .map(|e| serde_json::to_string(e).unwrap() + "\n")
        .collect();
    let brk = verify_jsonl(bad.as_bytes()).unwrap_err();
    assert_eq!((brk.line, brk.seq), (i as u64 + 1, Some(seq)));
}

#[test]
fn a_removed_line_names_the_first_entry_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = populated(dir.path());
    let (text, _, _) = export(&store);
    let mut lines: Vec<&str> = text.lines().collect();
    let i = lines.len() / 2;
    let next_seq = entries(&text)[i + 1]["seq"].as_i64().unwrap();
    lines.remove(i);
    let bad = lines.join("\n") + "\n";
    let brk = verify_jsonl(bad.as_bytes()).unwrap_err();
    // The entry that followed the removed one now sits on line i + 1.
    assert_eq!((brk.line, brk.seq), (i as u64 + 1, Some(next_seq)));
    assert!(brk.reason.contains("missing"), "{}", brk.reason);
}

#[test]
fn swapped_lines_name_the_first_entry_out_of_place() {
    let dir = tempfile::tempdir().unwrap();
    let store = populated(dir.path());
    let (text, _, _) = export(&store);
    let mut lines: Vec<&str> = text.lines().collect();
    let i = lines.len() / 2;
    lines.swap(i, i + 1);
    let seq_now_first = entries(&text)[i + 1]["seq"].as_i64().unwrap();
    let bad = lines.join("\n") + "\n";
    let brk = verify_jsonl(bad.as_bytes()).unwrap_err();
    assert_eq!((brk.line, brk.seq), (i as u64 + 1, Some(seq_now_first)));
}

/// The export with line `index` (0-based) rewritten by `edit`.
fn edited(text: &str, index: usize, edit: impl FnOnce(&mut Value)) -> String {
    let mut all = entries(text);
    edit(&mut all[index]);
    all.iter()
        .map(|e| serde_json::to_string(e).unwrap() + "\n")
        .collect()
}

/// The first line (0-based) whose `args` is an object, after the migrations.
fn first_with_args(text: &str) -> usize {
    entries(text)
        .iter()
        .position(|e| e["args"].is_object())
        .expect("an entry with args")
}

#[test]
fn moving_args_into_the_outcome_through_a_nul_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let store = populated(dir.path());
    let (text, _, _) = export(&store);
    let i = first_with_args(&text);
    let seq = entries(&text)[i]["seq"].as_i64().unwrap();
    // The hashed bytes are the same: `outcome NUL args NUL` either way.
    let bad = edited(&text, i, |e| {
        let args = serde_json::to_string(&e["args"]).unwrap();
        let outcome = format!("{}\u{0}{args}", e["outcome"].as_str().unwrap());
        e["outcome"] = json!(outcome);
        e["args"] = Value::Null;
    });
    let brk = verify_jsonl(bad.as_bytes()).unwrap_err();
    assert_eq!((brk.line, brk.seq), (i as u64 + 1, Some(seq)));
    assert!(brk.reason.contains("NUL"), "{}", brk.reason);
}

#[test]
fn the_writer_refuses_a_field_with_a_nul_byte() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    let (_, before, _) = export(&store);
    let err = store
        .writer()
        .exec(
            sys(),
            WriteCommand::Audit {
                action: "folder.read".into(),
                target: "root-1:a.md".into(),
                outcome: "ok\u{0}{\"sha256\":\"x\"}".into(),
                hash: None,
                args: Default::default(),
            },
        )
        .unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)), "{err:?}");
    assert_eq!(export(&store).1, before, "nothing written");
}

#[test]
fn an_edited_middle_seq_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let store = populated(dir.path());
    let (text, _, _) = export(&store);
    let i = entries(&text).len() / 2;
    let bad = edited(&text, i, |e| e["seq"] = json!(9999));
    let brk = verify_jsonl(bad.as_bytes()).unwrap_err();
    assert_eq!((brk.line, brk.seq), (i as u64 + 1, Some(9999)));
    assert!(
        brk.reason.contains(&format!("expected entry {}", i + 1)),
        "{}",
        brk.reason
    );
}

#[test]
fn an_extra_top_level_field_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let store = populated(dir.path());
    let (text, _, _) = export(&store);
    let i = entries(&text).len() / 2;
    let bad = edited(&text, i, |e| e["approved_by"] = json!("someone"));
    let brk = verify_jsonl(bad.as_bytes()).unwrap_err();
    assert_eq!(brk.line, i as u64 + 1);
    assert!(brk.reason.contains("approved_by"), "{}", brk.reason);
}

#[test]
fn an_extra_actor_field_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let store = populated(dir.path());
    let (text, _, _) = export(&store);
    let i = entries(&text).len() / 2;
    let bad = edited(&text, i, |e| e["actor"]["person"] = json!("someone"));
    let brk = verify_jsonl(bad.as_bytes()).unwrap_err();
    assert_eq!(brk.line, i as u64 + 1);
    assert!(brk.reason.contains("actor"), "{}", brk.reason);
}

#[test]
fn an_audit_hash_that_is_not_sha256_hex_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    let (_, before, _) = export(&store);
    for hash in [
        "the row's private content".to_string(),
        sha256_hex("x").to_uppercase(),
        sha256_hex("x")[..63].to_string(),
        format!("{}0", sha256_hex("x")),
    ] {
        let err = store
            .writer()
            .exec(
                sys(),
                WriteCommand::Audit {
                    action: "folder.read".into(),
                    target: "root-1:a.md".into(),
                    outcome: "ok".into(),
                    hash: Some(hash.clone()),
                    args: Default::default(),
                },
            )
            .unwrap_err();
        assert!(matches!(err, StoreError::Invalid(_)), "{hash}: {err:?}");
    }
    let (text, after, _) = export(&store);
    assert_eq!(after, before, "nothing written");
    assert!(!text.contains("private content"));
}

#[test]
fn a_line_that_is_not_json_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let store = populated(dir.path());
    let (text, _, _) = export(&store);
    let mut lines: Vec<&str> = text.lines().collect();
    lines.insert(3, "this is {not json");
    let bad = lines.join("\n") + "\n";
    let brk = verify_jsonl(bad.as_bytes()).unwrap_err();
    assert_eq!((brk.line, brk.seq), (4, None));
    assert!(brk.to_string().contains("line 4"), "{brk}");
}

#[test]
fn an_empty_export_verifies_with_no_entries() {
    let ok = verify_jsonl("".as_bytes()).unwrap();
    assert_eq!((ok.entries, ok.head.as_str()), (0, "genesis"));
}

// ------------------------------------------------------------ reading

#[test]
fn export_reads_while_the_writer_holds_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let store = populated(dir.path());
    // A separate read-only Reader on the file, the way the CLI opens it.
    let reader = Reader::open(&db(dir.path())).unwrap();
    let (text, count, _) = export_of(&reader);
    assert!(count > 0);
    verify_jsonl(text.as_bytes()).unwrap();
    drop(store);
}

#[test]
fn export_refuses_a_database_newer_than_the_binary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    am_store::testing::database_at_version(&path, SCHEMA_VERSION + 1).unwrap();
    let reader = Reader::open(&path).unwrap();
    let mut out = Vec::new();
    let err = reader.export_audit_jsonl(&mut out).unwrap_err();
    assert!(matches!(err, StoreError::TooNew { .. }), "{err:?}");
    assert!(out.is_empty());
}

// ------------------------------------------------------------ migrations

fn migrated_targets(text: &str) -> Vec<String> {
    entries(text)
        .iter()
        .filter(|e| e["action"] == "store.migrated")
        .map(|e| {
            assert_eq!(e["args"], Value::Null, "{e}");
            assert_eq!(
                e["actor"],
                json!({"kind": "system", "component": "migrations"})
            );
            e["target"].as_str().unwrap().to_string()
        })
        .collect()
}

#[test]
fn a_new_project_audits_every_migration_step_the_first_included() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    let (text, _, _) = export(&store);
    let want: Vec<String> = (1..=SCHEMA_VERSION)
        .map(|v| format!("schema version {v}"))
        .collect();
    assert_eq!(migrated_targets(&text), want);
    let first = &entries(&text)[0];
    assert_eq!(first["target"], "schema version 1");
    assert_eq!(first["outcome"], "from version 0 to 1");
    verify_jsonl(text.as_bytes()).unwrap();
}

#[test]
fn an_older_project_audits_the_one_step_it_applies() {
    let dir = tempfile::tempdir().unwrap();
    let ag = layout(dir.path()).dir().to_path_buf();
    std::fs::create_dir(&ag).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&ag, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    am_store::testing::database_at_version(&ag.join("state.db"), SCHEMA_VERSION - 1).unwrap();
    let (store, report) = open_project(dir.path()).unwrap();
    assert_eq!(report.applied.len(), 1);
    let (text, _, _) = export(&store);
    assert_eq!(
        migrated_targets(&text),
        vec![format!("schema version {SCHEMA_VERSION}")]
    );
    let e = entry(&entries(&text), "store.migrated").clone();
    let backup = report.applied[0].backup.clone().unwrap();
    assert_eq!(
        e["outcome"],
        format!(
            "from version {} to {SCHEMA_VERSION}, backup: {}",
            SCHEMA_VERSION - 1,
            backup.display()
        )
    );
}

// ------------------------------------------------------------ 1.6 chain

/// The spike's (story 1.6) formula: sha256 over prev, at, actor, action,
/// target and outcome, each followed by a NUL byte.
fn spike_hash(
    prev: &str,
    at: &str,
    actor: &str,
    action: &str,
    target: &str,
    outcome: &str,
) -> String {
    let mut h = Sha256::new();
    for part in [prev, at, actor, action, target, outcome] {
        h.update(part.as_bytes());
        h.update([0u8]);
    }
    hex::encode(h.finalize())
}

#[test]
fn a_chain_written_by_1_6_binaries_verifies_after_migrating_and_writing() {
    let dir = tempfile::tempdir().unwrap();
    let ag = layout(dir.path()).dir().to_path_buf();
    std::fs::create_dir(&ag).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&ag, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = ag.join("state.db");
    am_store::testing::database_at_version(&path, 2).unwrap();
    // Entries as 1.6 wrote them: no args column, the spike's formula.
    {
        let c = Connection::open(&path).unwrap();
        let actor = r#"{"kind":"system","component":"scheduler"}"#;
        let mut prev = "genesis".to_string();
        for (i, (action, target)) in [("run.created", "run-0"), ("run.finished", "run-0")]
            .iter()
            .enumerate()
        {
            let at = format!("2026-11-19T10:00:0{i}.000Z");
            let h = spike_hash(&prev, &at, actor, action, target, "ok");
            c.execute(
                "INSERT INTO audit_log (at, actor, action, target, outcome, prev_hash, entry_hash) VALUES (?1, ?2, ?3, ?4, 'ok', ?5, ?6)",
                params![at, actor, action, target, prev, h],
            )
            .unwrap();
            prev = h;
        }
    }
    let old_rows: Vec<(i64, String)> = {
        let c = Connection::open(&path).unwrap();
        c.prepare("SELECT seq, entry_hash FROM audit_log ORDER BY seq")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };

    // An older binary's database still exports and verifies (read-only, no args column).
    let (text, count, _) = export_of(&Reader::open(&path).unwrap());
    assert_eq!(count, 2);
    verify_jsonl(text.as_bytes()).unwrap();

    let (store, _) = open_project(dir.path()).unwrap();
    // A free entry stands in for a row-less command (story 3.18: FinishRun
    // on an unknown run is refused now).
    store
        .writer()
        .exec(
            sys(),
            WriteCommand::Audit {
                action: "run.finished".into(),
                target: "run-0".into(),
                outcome: "ok".into(),
                hash: None,
                args: Default::default(),
            },
        )
        .unwrap();
    store
        .writer()
        .exec(
            sys(),
            WriteCommand::Audit {
                action: "folder.read".into(),
                target: "root-1:a.md".into(),
                outcome: "ok".into(),
                hash: Some(sha256_hex("bytes")),
                args: Default::default(),
            },
        )
        .unwrap();

    let (text, count, head) = export(&store);
    // One migration entry per step from version 2 (one step when story 1.7
    // wrote this; story 1.8 added the config History tables).
    let steps = (SCHEMA_VERSION - 2) as u64;
    assert_eq!(count, 2 + steps + 2, "two old, the migrations, two new");
    let all = entries(&text);
    // The old entries were never recomputed.
    for (e, (seq, h)) in all.iter().zip(&old_rows) {
        assert_eq!(e["seq"], *seq);
        assert_eq!(e["entry_hash"], h.as_str());
        assert_eq!(e["args"], Value::Null);
    }
    let ok = verify_jsonl(text.as_bytes()).unwrap();
    assert_eq!((ok.entries, ok.head), (count, head));
    assert_eq!(store.reader().unwrap().verify_audit_chain().unwrap(), None);
}

/// Story 2.2 (AD-12, AD-25): an `Audit` command's named `args` (an egress
/// block's scheme, host, port, reason and caller id) are stored as the
/// entry's redacted `args`, next to its hash when it has one, read back by
/// `audit_args`, exported, and the chain verifies.
#[test]
fn an_audit_entrys_named_args_are_stored_and_exported() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    let args: std::collections::BTreeMap<String, String> = [
        ("scheme", "https"),
        ("host", "other.example.net"),
        ("port", "443"),
        ("reason", "not on the seat's allowed hosts"),
        ("seat", "s1"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    store
        .writer()
        .exec(
            Actor::System {
                component: "am-net".into(),
            },
            WriteCommand::Audit {
                action: "egress.blocked".into(),
                target: "https://other.example.net:443".into(),
                outcome: "blocked".into(),
                hash: None,
                args: args.clone(),
            },
        )
        .unwrap();
    store
        .writer()
        .exec(
            sys(),
            WriteCommand::Audit {
                action: "folder.read".into(),
                target: "root-1:a.md".into(),
                outcome: "ok".into(),
                hash: Some(sha256_hex("bytes")),
                args: [("root".to_string(), "root-1".to_string())]
                    .into_iter()
                    .collect(),
            },
        )
        .unwrap();

    let reader = store.reader().unwrap();
    assert_eq!(
        reader
            .audit_args("egress.blocked", "https://other.example.net:443")
            .unwrap(),
        vec![args.clone()]
    );
    let with_hash = reader.audit_args("folder.read", "root-1:a.md").unwrap();
    assert_eq!(with_hash.len(), 1);
    assert_eq!(with_hash[0].get("root").map(String::as_str), Some("root-1"));
    assert_eq!(
        with_hash[0].get("sha256").map(String::as_str),
        Some(sha256_hex("bytes").as_str()),
        "the hash is kept next to the args"
    );

    let (text, _, _) = export(&store);
    let blocked = entries(&text)
        .into_iter()
        .find(|e| e["action"] == "egress.blocked")
        .expect("exported");
    assert_eq!(blocked["args"]["host"], "other.example.net");
    assert_eq!(blocked["args"]["seat"], "s1");
    assert_eq!(
        blocked["actor"],
        json!({"kind": "system", "component": "am-net"})
    );
    verify_jsonl(text.as_bytes()).unwrap();
    assert_eq!(reader.verify_audit_chain().unwrap(), None);
}

/// Story 5.47 (DR-574): whether a file has its entry. The action, the hash
/// and the whole target count; a target the log redacts is told from another
/// by its keyed hash, and an entry from before there was one counts by its
/// plain target. Story 5.53: the content counts by its keyed hash too.
#[test]
fn an_entry_is_found_by_its_action_target_and_content() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    let project = AuditKey::open(&layout(dir.path())).unwrap();
    let key = |n: &str| ["s1/sk-ant-", "api03-c25unit", n, "-0123456789.md"].concat();
    let write = |target: &str, named: bool| {
        let args = named.then(|| (TARGET_HMAC.to_string(), project.tag(target)));
        let content = (CONTENT_HMAC.to_string(), project.tag_content(b"bytes"));
        let entry = WriteCommand::Audit {
            action: "file.kept".into(),
            target: target.into(),
            outcome: "ok".into(),
            hash: None,
            args: args.into_iter().chain([content]).collect(),
        };
        store.writer().exec(sys(), entry).unwrap();
    };
    write("s1/a.md", true);
    write("s1/old.md", false);
    write(&key("A"), true);
    write(&key("C"), false);

    let reader = store.reader().unwrap();
    let has = |action: &str, target: &str, text: &str| {
        reader
            .has_audit_entry(&project, action, target, text.as_bytes())
            .unwrap()
    };
    for target in ["s1/a.md", "s1/old.md", &key("A")] {
        assert!(has("file.kept", target, "bytes"), "{target}");
        assert!(!has("file.kept", target, "other"), "{target}");
        assert!(!has("file.gone", target, "bytes"), "{target}");
    }
    // The last was written with no hash of its target: not known, so not said.
    for target in ["s1/b.md", "s2/a.md", &key("B"), &key("C")] {
        assert!(!has("file.kept", target, "bytes"), "{target}");
    }
    // Under another project's key, no entry with a keyed hash counts.
    let elsewhere = am_domain::RuntimeLayout::at(dir.path().to_path_buf());
    let other = AuditKey::open(&elsewhere).unwrap();
    for target in ["s1/a.md", &key("A"), "s1/old.md"] {
        let has = reader.has_audit_entry(&other, "file.kept", target, b"bytes");
        assert!(!has.unwrap(), "{target}");
    }
    assert_eq!(reader.verify_audit_chain().unwrap(), None);
}

/// Story 5.53 (DR-598): the two older forms of an entry have a plain hash of
/// the content and still count by it, beside new ones; one that has a keyed
/// hash is judged by that alone. The chain and its export hold with all of
/// them, and no reader changes an old entry.
#[test]
fn an_entry_of_an_older_version_still_counts_for_its_content() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    let key = AuditKey::open(&layout(dir.path())).unwrap();
    // No UTF-8: a kept file can be anything.
    let content: &[u8] = &[0xff, 0x00, 0xfe, b'a'];
    let plain = hex::encode(Sha256::digest(content));
    let write = |target: &str, hash: Option<&String>, args: &[(&str, String)]| {
        let args = args.iter().map(|(k, v)| (k.to_string(), v.clone()));
        let entry = WriteCommand::Audit {
            action: "file.kept".into(),
            target: target.into(),
            outcome: "ok".into(),
            hash: hash.cloned(),
            args: args.collect(),
        };
        store.writer().exec(sys(), entry).unwrap();
    };
    let named = |target: &str| (TARGET_HMAC, key.tag(target));
    write("s1/first.md", Some(&plain), &[]);
    write("s1/second.md", Some(&plain), &[named("s1/second.md")]);
    let new = [named("s1/new.md"), (CONTENT_HMAC, key.tag_content(content))];
    write("s1/new.md", None, &new);
    let other = [
        named("s1/both.md"),
        (CONTENT_HMAC, key.tag_content(b"other")),
    ];
    write("s1/both.md", Some(&plain), &other);
    write("s1/none.md", None, &[named("s1/none.md")]);

    let reader = store.reader().unwrap();
    let has = |target: &str, content: &[u8]| {
        reader
            .has_audit_entry(&key, "file.kept", target, content)
            .unwrap()
    };
    for target in ["s1/first.md", "s1/second.md", "s1/new.md"] {
        assert!(has(target, content), "{target}");
        assert!(!has(target, &content[..3]), "{target}");
    }
    assert!(!has("s1/both.md", content), "the keyed hash decides");
    assert!(!has("s1/none.md", content), "no hash of the content");

    let args = reader.audit_args("file.kept", "s1/first.md").unwrap();
    assert_eq!(args, [[("sha256".to_string(), plain.clone())].into()]);
    let args = reader.audit_args("file.kept", "s1/new.md").unwrap();
    assert_eq!(args[0].get(CONTENT_HMAC), Some(&key.tag_content(content)));
    assert!(!args[0].contains_key("sha256"), "{args:?}");
    assert_eq!(reader.verify_audit_chain().unwrap(), None);
    let (text, _, _) = export(&store);
    verify_jsonl(text.as_bytes()).unwrap();
}

// ------------------------------------- ToolGate slice, review round 1 (3.23)
//
// Story 3.6's ToolGate slice, review triage round 1 (manager, 2026-11-25),
// R9: ToolGate audits each refusal as `toolgate.refused` with the call's
// taint as an argument. Only that entry's `taint` becomes the 0/1 flag
// every other entry writes; another `Audit` command's `taint` argument is
// kept as given (text); and a `toolgate.refused` taint other than `0` or
// `1` is refused, with nothing written. Written before the patch.

/// An `Audit` command of `action` whose one argument is `taint`.
fn with_taint(action: &str, taint: &str) -> WriteCommand {
    WriteCommand::Audit {
        action: action.into(),
        target: "tool:table_write run:r step:s".into(),
        outcome: "refused".into(),
        hash: None,
        args: [("taint".to_string(), taint.to_string())]
            .into_iter()
            .collect(),
    }
}

/// The `args.taint` of the last exported entry of `action`.
fn last_taint(store: &Store, action: &str) -> Value {
    let (text, _, _) = export(store);
    entries(&text)
        .into_iter()
        .rev()
        .find(|e| e["action"] == action)
        .unwrap_or_else(|| panic!("no {action} entry"))["args"]["taint"]
        .clone()
}

/// R9: `toolgate.refused` with taint `1` or `0` exports `args.taint` as the
/// number 1 or 0 (the flag `row.written` and `model_call.reserved` write),
/// and the chain verifies.
#[test]
fn a_toolgate_refusals_taint_is_a_flag() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    for (given, flag) in [("1", 1), ("0", 0)] {
        store
            .writer()
            .exec(sys(), with_taint("toolgate.refused", given))
            .unwrap();
        assert_eq!(
            last_taint(&store, "toolgate.refused"),
            json!(flag),
            "{given}"
        );
    }
    let (text, _, _) = export(&store);
    verify_jsonl(text.as_bytes()).unwrap();
}

/// R9: another `Audit` command's `taint` argument stays as given, text:
/// `1`, `0` and a word alike.
#[test]
fn another_audit_entrys_taint_stays_as_given() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    for given in ["1", "0", "high"] {
        store
            .writer()
            .exec(sys(), with_taint("egress.blocked", given))
            .unwrap();
        assert_eq!(
            last_taint(&store, "egress.blocked"),
            json!(given),
            "kept as given: {given}"
        );
    }
}

/// R9: a `toolgate.refused` taint other than `0` or `1` is refused, and
/// nothing is appended.
#[test]
fn a_toolgate_refusals_taint_other_than_0_or_1_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    let (_, before, _) = export(&store);
    for given in ["2", "true", "", " 1", "01", "tainted"] {
        let result = store
            .writer()
            .exec(sys(), with_taint("toolgate.refused", given));
        assert!(result.is_err(), "`{given}` is refused: {result:?}");
    }
    let (_, after, _) = export(&store);
    assert_eq!(after, before, "nothing was appended");
}
