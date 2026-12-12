//! Epic 3 story 8, the store slice (AD-8, AD-9, AD-19, AD-25; owner Q1,
//! Q6): migration 0015 (`0015_call_tries.sql`, additive). Every try of a
//! turn is its own `model_calls` row that says which Account and model
//! served it, its turn, and its kind (`first`, `retry` or `fallback`), all
//! fixed at the reservation; a try that was left says why (`left_reason`:
//! `transient`, `error`, `timeout`, `refusal` or `breaker`) and in which
//! run-log words (`left_words`), set once at its settlement. A run may be
//! `queued` (story 3.8's queue of manual starts): only `QueueRun` writes
//! one, only `StartQueuedRun` starts it (pinning its snapshot and writing
//! its steps then), and only `CancelQueuedRun` cancels it.
//!
//! The API pinned here (tester, 2026-12-01; the plan's Code Map):
//!
//! ```text
//! WriteCommand::ReserveCall { .., account: String, model: String, turn: i64, try_kind: TryKind }
//! WriteCommand::SettleCall { call_id, usage, left: Option<Left>, .. }   // story 3.9 adds `reply`
//! WriteCommand::MarkLost { call_id, left: Option<Left> }
//! WriteCommand::QueueRun { run_id, workflow, origin }                      // audited run.queued
//! WriteCommand::StartQueuedRun { run_id, steps, config_hash, accounts_sha256,
//!     destinations }                                                       // audited run.started
//! WriteCommand::CancelQueuedRun { run_id }                                 // audited run.cancelled
//! am_store::{TryKind::{First, Retry, Fallback},
//!     LeftReason::{Transient, Error, Timeout, Refusal, Breaker}, Left { reason, words }}
//! CallRow { .., account, model: Option<String>, turn: Option<i64>, try_kind: Option<TryKind>,
//!     left_reason: Option<LeftReason>, left_words: Option<String> }        // None before 0015
//! Reader::queued_runs(workflow) -> Vec<RunRow>                             // oldest first
//! SCHEMA_VERSION >= 15 (16 since story 3.9's migration 0016)
//! ```
//!
//! Written before the migration exists (tests first, 2026-12-01).
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use am_domain::money::{CallPrice, Rate};
use am_domain::{Actor, RuntimeLayout, Taint, Usage};
use am_store::{
    AttemptWrites, CallPurpose, CallRow, Left, LeftReason, Reader, SCHEMA_VERSION, Store,
    StoreError, TryKind, WriteCommand, new_id,
};
use rusqlite::{Connection, params};
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
/// The schema version before migration 0015.
const BEFORE_TRIES: i64 = 14;
const RETRY_WORDS: &str = "Link Zero failed (HTTP 503); retried in 1 s (try 2 of 3).";

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn no_rate() -> Rate {
    Rate {
        currency: "EUR".into(),
        company_micro_per_usd: None,
        snapshot: "none".into(),
        prices_updated: None,
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Store::open(&db).unwrap();
    Rig {
        _dir: dir,
        db,
        store,
    }
}

impl Rig {
    fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    /// A running run of one step `a` of `workflow`, its attempt started:
    /// `(run id, step run id)`.
    fn attempt(&self, workflow: &str) -> (String, String) {
        let run = Uuid::now_v7().to_string();
        self.exec(WriteCommand::CreateRun {
            run_id: run.clone(),
            workflow: workflow.into(),
            origin: "manual".into(),
            steps: vec!["a".into()],
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        })
        .unwrap();
        let step = self.reader().steps(&run).unwrap().remove(0).id;
        self.exec(WriteCommand::StartAttempt {
            step_run_id: step.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-work".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        })
        .unwrap();
        (run, step)
    }

    fn reserve(&self, step: &str, account: &str, model: &str, turn: i64, kind: TryKind) -> String {
        let call = new_id();
        let seq = self.reader().calls_for_step(step).unwrap().len() as i64 + 1;
        self.exec(WriteCommand::ReserveCall {
            step_run_id: step.into(),
            call_id: call.clone(),
            call_seq: seq,
            price: CallPrice::local(),
            rate: no_rate(),
            counted_input_tokens: 10,
            max_output_tokens: 256,
            week: "2026-11-30".into(),
            team: "core".into(),
            taint: Taint::Clean,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: account.into(),
            model: model.into(),
            turn,
            try_kind: kind,
            window: None,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        })
        .unwrap();
        call
    }

    fn call(&self, run: &str, id: &str) -> CallRow {
        self.reader()
            .calls_for_run(run)
            .unwrap()
            .into_iter()
            .find(|c| c.id == id)
            .unwrap()
    }

    fn audit_text(&self) -> String {
        let mut out = Vec::new();
        self.reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn raw(&self) -> Connection {
        Connection::open(&self.db).unwrap()
    }
}

fn left(reason: LeftReason, words: &str) -> Option<Left> {
    Some(Left {
        reason,
        words: words.into(),
    })
}

// ---------------------------------------------------------------- tries

/// The try columns are journaled at the reservation and fixed after it: a
/// raw update of `account`, `model`, `turn` or `try_kind` is refused by a
/// trigger.
#[test]
fn the_try_columns_are_fixed_after_reserve() {
    let r = rig();
    let (run, step) = r.attempt("wf");
    let first = r.reserve(&step, "local-ollama", "qwen3.5:4b", 1, TryKind::First);
    let retry = r.reserve(&step, "local-ollama", "qwen3.5:4b", 1, TryKind::Retry);
    let fallback = r.reserve(&step, "local-lmstudio", "gpt-oss-20b", 1, TryKind::Fallback);

    let c = r.call(&run, &first);
    assert_eq!(c.account.as_deref(), Some("local-ollama"));
    assert_eq!(c.model.as_deref(), Some("qwen3.5:4b"));
    assert_eq!(c.turn, Some(1));
    assert_eq!(c.try_kind, Some(TryKind::First));
    assert_eq!((c.left_reason, c.left_words), (None, None));
    assert_eq!(r.call(&run, &retry).try_kind, Some(TryKind::Retry));
    let f = r.call(&run, &fallback);
    assert_eq!(f.try_kind, Some(TryKind::Fallback));
    assert_eq!(f.account.as_deref(), Some("local-lmstudio"));

    for set in [
        "account = 'other'",
        "model = 'other'",
        "turn = 9",
        "try_kind = 'retry'",
    ] {
        let refused = r.raw().execute(
            &format!("UPDATE model_calls SET {set} WHERE id = ?1"),
            params![first],
        );
        assert!(refused.is_err(), "{set} must be refused");
    }
    let bad = r.raw().execute(
        "UPDATE model_calls SET try_kind = 'other' WHERE id = ?1",
        params![first],
    );
    assert!(bad.is_err());
    let audit = r.audit_text();
    let reserved: Vec<&str> = audit
        .lines()
        .filter(|l| l.contains("\"action\":\"model_call.reserved\"") && l.contains(&fallback))
        .collect();
    assert_eq!(reserved.len(), 1);
    for key in [
        "\"account\":\"local-lmstudio\"",
        "\"model\":\"gpt-oss-20b\"",
        "\"try_kind\":\"fallback\"",
        "\"turn\":1",
    ] {
        assert!(reserved[0].contains(key), "{key}: {}", reserved[0]);
    }
}

/// `left_*` is set once, at the settlement that leaves the try: the reason
/// and the run-log words are read back; a raw update of either is refused
/// afterwards; a serving try's settlement leaves them NULL; the audit
/// carries the reason (the words are the engine's and may be shown).
#[test]
fn left_is_set_once_at_settlement() {
    let r = rig();
    let (run, step) = r.attempt("wf");
    let failed = r.reserve(&step, "local-ollama", "m", 1, TryKind::First);
    r.exec(WriteCommand::SettleCall {
        call_id: failed.clone(),
        usage: None,
        left: left(LeftReason::Transient, RETRY_WORDS),
        reply: None,
    })
    .unwrap();
    let served = r.reserve(&step, "local-ollama", "m", 1, TryKind::Retry);
    r.exec(WriteCommand::SettleCall {
        call_id: served.clone(),
        usage: Some(Usage {
            input_tokens: 10,
            output_tokens: 2,
        }),
        left: None,
        reply: None,
    })
    .unwrap();

    let c = r.call(&run, &failed);
    assert_eq!(c.left_reason, Some(LeftReason::Transient));
    assert_eq!(
        c.left_words.as_ref().map(am_store::person_words),
        Some(RETRY_WORDS)
    );
    let s = r.call(&run, &served);
    assert_eq!((s.left_reason, s.left_words), (None, None));
    for set in ["left_reason = 'error'", "left_words = 'other words'"] {
        let refused = r.raw().execute(
            &format!("UPDATE model_calls SET {set} WHERE id = ?1"),
            params![failed],
        );
        assert!(refused.is_err(), "{set} after settlement must be refused");
    }
    let refused = r.raw().execute(
        "UPDATE model_calls SET left_reason = 'error' WHERE id = ?1",
        params![served],
    );
    assert!(refused.is_err(), "a served try is never marked left later");
    let audit = r.audit_text();
    let settled: Vec<&str> = audit
        .lines()
        .filter(|l| l.contains("\"action\":\"model_call.settled\"") && l.contains(&failed))
        .collect();
    assert_eq!(settled.len(), 1);
    assert!(
        settled[0].contains("\"left_reason\":\"transient\""),
        "{}",
        settled[0]
    );
}

/// A try cut at its per-call limit is marked lost with its left reason
/// `timeout` (settled at its reservation); every reason is accepted.
#[test]
fn mark_lost_records_why_the_try_was_left() {
    let r = rig();
    let (run, step) = r.attempt("wf");
    let cut = r.reserve(&step, "local-ollama", "m", 1, TryKind::First);
    r.exec(WriteCommand::MarkLost {
        call_id: cut.clone(),
        left: left(
            LeftReason::Timeout,
            "Link Zero timed out; used fallback Link One.",
        ),
    })
    .unwrap();
    let c = r.call(&run, &cut);
    assert!(c.settled);
    assert_eq!(c.left_reason, Some(LeftReason::Timeout));
    for reason in [LeftReason::Error, LeftReason::Refusal, LeftReason::Breaker] {
        let id = r.reserve(&step, "local-ollama", "m", 2, TryKind::First);
        r.exec(WriteCommand::SettleCall {
            call_id: id.clone(),
            usage: None,
            left: left(reason.clone(), "words"),
            reply: None,
        })
        .unwrap();
        assert_eq!(r.call(&run, &id).left_reason, Some(reason));
    }
}

// ------------------------------------------------------------ migration

fn layout(root: &Path) -> RuntimeLayout {
    RuntimeLayout::at(root.join("rt"))
}

fn user_version(conn: &Connection) -> i64 {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap()
}

/// A version-14 database migrates to 15: the new columns exist, every old
/// row keeps NULL in them (read back as `None`), and the old rows are
/// otherwise as they were.
#[test]
fn version_14_migrates_to_15_with_old_rows_null() {
    // Story 3.9 adds migration 0016: a version-14 database migrates
    // through 15 to the latest.
    const { assert!(SCHEMA_VERSION >= 15) };
    let dir = tempfile::tempdir().unwrap();
    let rt = layout(dir.path()).dir().to_path_buf();
    std::fs::create_dir(&rt).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = layout(dir.path()).state_db();
    am_store::testing::database_at_version(&path, BEFORE_TRIES).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            r#"
            INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
              VALUES ('r1', 'wf', 'manual', 'succeeded', '2026-11-30T10:00:00.000Z', '2026-11-30T10:00:09.000Z', 'h');
            INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
              VALUES ('s1', 'r1', 'a', 0, 1, 'queued', NULL, 0, '2026-11-30T10:00:00.000Z');
            UPDATE step_runs SET status = 'running', started_at = '2026-11-30T10:00:01.000Z',
              updated_at = '2026-11-30T10:00:01.000Z' WHERE id = 's1';
            INSERT INTO model_calls (id, step_run_id, call_seq, status, settled, input_tokens, output_tokens, created_at, purpose)
              VALUES ('c1', 's1', 1, 'settled', 1, 12, 7, '2026-11-30T10:00:02.000Z', 'turn');
            "#,
        )
        .unwrap();

    let (store, report) = am_store::open_runtime(&layout(dir.path()), "test-mac".into()).unwrap();

    assert!(
        report
            .applied
            .iter()
            .any(|m| (m.from, m.to) == (BEFORE_TRIES, BEFORE_TRIES + 1)),
        "{report:?}"
    );
    assert_eq!(
        user_version(&Connection::open(&path).unwrap()),
        SCHEMA_VERSION
    );
    let call = store
        .reader()
        .unwrap()
        .calls_for_run("r1")
        .unwrap()
        .remove(0);
    assert_eq!(call.input_tokens, Some(12));
    assert_eq!(call.account, None);
    assert_eq!(call.model, None);
    assert_eq!(call.turn, None);
    assert_eq!(call.try_kind, None);
    assert_eq!(call.left_reason, None);
    assert_eq!(call.left_words, None);
}

// ------------------------------------------------------------ migration 0030

/// The schema version before story 4.28's migration 0030.
const BEFORE_UNTRUSTED_WORDS: i64 = 29;

/// The words of call `c1` and item `i1` as a schema-29 database holds them.
const OLD_LEFT_WORDS: &str = "Link Zero failed (its stream reported an error; Ollama said: 'bad').";
const OLD_FAILURE_BODY: &str = "Link Zero failed. Re-run step a.";
const OLD_QUESTION_BODY: &str = "Step b needs a bigger window.";

/// A schema-29 database in the runtime folder of `root`, made by hand: a
/// left try with its words (`c1`), a served try (`c2`), an open Failure
/// item (`i1`) and a resolved Question item (`i2`).
fn database_at_29(root: &Path) -> PathBuf {
    let rt = layout(root).dir().to_path_buf();
    std::fs::create_dir(&rt).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = layout(root).state_db();
    am_store::testing::database_at_version(&path, BEFORE_UNTRUSTED_WORDS).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            r#"
INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
  VALUES ('r1', 'wf', 'manual', 'running', '2026-12-10T09:00:00.000Z', '2026-12-10T09:00:00.000Z', 'h');
INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
  VALUES ('s1', 'r1', 'a', 0, 1, 'queued', NULL, 0, '2026-12-10T09:00:00.000Z');
INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
  VALUES ('s2', 'r1', 'b', 1, 1, 'queued', NULL, 0, '2026-12-10T09:00:00.000Z');
UPDATE step_runs SET status = 'running', started_at = '2026-12-10T09:00:01.000Z',
  updated_at = '2026-12-10T09:00:01.000Z' WHERE id IN ('s1', 's2');
INSERT INTO model_calls (id, step_run_id, call_seq, status, settled, input_tokens, output_tokens, created_at, purpose, account, model, turn, try_kind, left_reason, left_words, settled_at)
  VALUES ('c1', 's1', 1, 'settled', 1, 12, 0, '2026-12-10T09:00:02.000Z', 'turn', 'local-ollama', 'm', 1, 'first', 'error', 'Link Zero failed (its stream reported an error; Ollama said: ''bad'').', '2026-12-10T09:00:03.000Z');
INSERT INTO model_calls (id, step_run_id, call_seq, status, settled, input_tokens, output_tokens, created_at, purpose, account, model, turn, try_kind, settled_at)
  VALUES ('c2', 's2', 1, 'settled', 1, 12, 3, '2026-12-10T09:00:02.000Z', 'turn', 'local-ollama', 'm', 1, 'first', '2026-12-10T09:00:03.000Z');
INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at)
  VALUES ('i1', 'failure', 'open', 'r1', 's1', 's1', 0, 'Step a failed', 'Link Zero failed. Re-run step a.', '2026-12-10T09:00:04.000Z');
INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at)
  VALUES ('i2', 'question', 'open', 'r1', 's2', 's2', 0, 'Step b asks', 'Step b needs a bigger window.', '2026-12-10T09:00:04.000Z');
UPDATE inbox_items SET status = 'resolved', decision = 'answer', note = 'use the fallback', resolved_by = '{"Human":{"person":"owner","hat":"Owner"}}', resolved_at = '2026-12-10T09:00:05.000Z' WHERE id = 'i2';
            "#,
        )
        .unwrap();
    path
}

/// Story 4.28 matrix M10 (DR-299, owner 2026-12-11; AD-7, AD-10): a
/// schema-29 database with a `left_words` row and open and resolved Inbox
/// items opens at 30 behind AD-7's pre-migration copy (still at 29). The
/// migration is additive: every old row reads marked untrusted through the
/// column defaults (`left_words_untrusted = 1`, `body_untrusted = 1`, the
/// Question too), no old value changed, and the reader hands the words out
/// typed (`CallRow.left_words` as `UntrustedData` labelled
/// `model_call:<id>`, `InboxItemRow.body` as `ItemBody::Untrusted` labelled
/// `inbox:<id>`) with the same words a person reads. Lowering either mark
/// by SQL aborts.
#[test]
fn migration_0030_marks_every_old_word_untrusted_and_changes_no_value() {
    assert_eq!(SCHEMA_VERSION, 33);
    let dir = tempfile::tempdir().unwrap();
    let path = database_at_29(dir.path());

    let (store, report) = am_store::open_runtime(&layout(dir.path()), "test-mac".into()).unwrap();

    let step = report
        .applied
        .iter()
        .find(|m| (m.from, m.to) == (BEFORE_UNTRUSTED_WORDS, BEFORE_UNTRUSTED_WORDS + 1))
        .unwrap_or_else(|| panic!("29 → 30 is applied: {report:?}"));
    let backup = step.backup.clone().expect("AD-7's pre-migration copy");
    assert!(backup.is_file(), "{}", backup.display());
    assert_eq!(
        user_version(&Connection::open(&backup).unwrap()),
        BEFORE_UNTRUSTED_WORDS
    );
    let conn = Connection::open(&path).unwrap();
    assert_eq!(user_version(&conn), SCHEMA_VERSION);

    // Raw: the marks are the defaults, the old values are as they were.
    let calls: Vec<(String, Option<String>, i64)> = conn
        .prepare("SELECT id, left_words, left_words_untrusted FROM model_calls ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        calls,
        vec![
            ("c1".to_string(), Some(OLD_LEFT_WORDS.to_string()), 1),
            ("c2".to_string(), None, 1),
        ]
    );
    let items: Vec<(String, String, String, i64)> = conn
        .prepare("SELECT id, status, body, body_untrusted FROM inbox_items ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        items,
        vec![
            (
                "i1".to_string(),
                "open".to_string(),
                OLD_FAILURE_BODY.to_string(),
                1
            ),
            (
                "i2".to_string(),
                "resolved".to_string(),
                OLD_QUESTION_BODY.to_string(),
                1
            ),
        ]
    );

    // Typed: the reader hands the words out as untrusted data.
    let reader = store.reader().unwrap();
    let c1 = reader
        .calls_for_run("r1")
        .unwrap()
        .into_iter()
        .find(|c| c.id == "c1")
        .unwrap();
    let words = c1.left_words.as_ref().expect("c1's words");
    assert_eq!(words.label(), "model_call:c1");
    assert_eq!(am_store::person_words(words), OLD_LEFT_WORDS);
    for (id, body) in [("i1", OLD_FAILURE_BODY), ("i2", OLD_QUESTION_BODY)] {
        let item = reader.inbox_item(id).unwrap().unwrap();
        match &item.body {
            am_store::ItemBody::Untrusted(d) => {
                assert_eq!(d.label(), format!("inbox:{id}"));
                assert_eq!(am_store::person_words(d), body);
            }
            other => panic!("{id}: an old item reads untrusted: {other:?}"),
        }
        assert_eq!(item.body.words(), body, "{id}: the same words");
        assert!(item.body.untrusted().is_some());
    }

    // Lowering either mark by SQL aborts.
    for (sql, what) in [
        (
            "UPDATE model_calls SET left_words_untrusted = 0 WHERE id = 'c1'",
            "a call's mark",
        ),
        (
            "UPDATE inbox_items SET body_untrusted = 0 WHERE id = 'i1'",
            "an open item's mark",
        ),
        (
            "UPDATE inbox_items SET body_untrusted = 0 WHERE id = 'i2'",
            "a resolved item's mark",
        ),
    ] {
        assert!(conn.execute(sql, []).is_err(), "lowering {what} aborts");
    }
    let marks: i64 = conn
        .query_row(
            "SELECT (SELECT SUM(left_words_untrusted) FROM model_calls) + (SELECT SUM(body_untrusted) FROM inbox_items)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(marks, 4, "every mark still raised");
}

/// Story 4.28 (DR-299): a try left after the migration is written with its
/// mark raised and read back as untrusted data labelled `model_call:<id>`,
/// its words unchanged; a served try has no words.
#[test]
fn a_new_left_try_is_marked_untrusted() {
    let r = rig();
    let (run, step) = r.attempt("wf");
    let failed = r.reserve(&step, "local-ollama", "m", 1, TryKind::First);
    r.exec(WriteCommand::SettleCall {
        call_id: failed.clone(),
        usage: None,
        left: left(LeftReason::Transient, RETRY_WORDS),
        reply: None,
    })
    .unwrap();
    let c = r.call(&run, &failed);
    let words = c.left_words.as_ref().expect("its words");
    assert_eq!(words.label(), format!("model_call:{failed}"));
    assert_eq!(am_store::person_words(words), RETRY_WORDS);
    let mark: i64 = r
        .raw()
        .query_row(
            "SELECT left_words_untrusted FROM model_calls WHERE id = ?1",
            params![failed],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(mark, 1);
}

// --------------------------------------------------------------- queued

/// `queued` is written only by `QueueRun` (no steps, no snapshot, audited
/// `run.queued` as the person who started it); a raw update of a run to
/// `queued` is refused; `StartQueuedRun` moves it to `running` once,
/// pinning its snapshot and writing its steps then; `queued_runs` lists
/// the workflow's queued runs oldest first.
#[test]
fn queued_is_accepted_only_from_queue_run() {
    let r = rig();
    let (active, _) = r.attempt("gated");
    let first = Uuid::now_v7().to_string();
    let second = Uuid::now_v7().to_string();
    for id in [&first, &second] {
        r.store
            .writer()
            .exec(
                owner(),
                WriteCommand::QueueRun {
                    run_id: id.clone(),
                    workflow: "gated".into(),
                    origin: "manual".into(),
                },
            )
            .unwrap();
    }

    let queued: Vec<String> = r
        .reader()
        .queued_runs("gated")
        .unwrap()
        .into_iter()
        .map(|x| x.id)
        .collect();
    assert_eq!(queued, vec![first.clone(), second.clone()]);
    let row = r.reader().run(&first).unwrap().unwrap();
    assert_eq!(row.status, "queued");
    assert_eq!(row.config_hash, None);
    assert!(r.reader().steps(&first).unwrap().is_empty());
    assert!(r.reader().queued_runs("other").unwrap().is_empty());
    let refused = r.raw().execute(
        "UPDATE runs SET status = 'queued' WHERE id = ?1",
        params![active],
    );
    assert!(refused.is_err(), "a running run never becomes queued");
    let audit = r.audit_text();
    let q: Vec<&str> = audit
        .lines()
        .filter(|l| l.contains("\"action\":\"run.queued\""))
        .collect();
    assert_eq!(q.len(), 2);
    assert!(q[0].contains("\"kind\":\"human\""), "{}", q[0]);

    let start = |id: &str| {
        r.exec(WriteCommand::StartQueuedRun {
            run_id: id.into(),
            steps: vec!["a".into(), "b".into()],
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            hand_offs: vec![],
        })
    };
    // Review round 2, R1: a queued run starts only once the workflow's
    // active run has ended.
    assert!(start(&first).is_err(), "not beside the active run");
    r.exec(WriteCommand::FinishRun {
        run_id: active.clone(),
        status: "failed".into(),
    })
    .unwrap();
    start(&first).unwrap();
    let row = r.reader().run(&first).unwrap().unwrap();
    assert_eq!(row.status, "running");
    assert_eq!(row.config_hash.as_deref(), Some(HASH));
    assert_eq!(r.reader().steps(&first).unwrap().len(), 2);
    assert!(start(&first).is_err(), "a run starts from the queue once");
    assert!(start(&active).is_err(), "a running run is not queued");
    assert!(r.audit_text().contains("\"action\":\"run.started\""));
}

/// `CancelQueuedRun` cancels a queued run (finished, audited
/// `run.cancelled`), refuses any other, and a cancelled run never starts.
#[test]
fn a_queued_run_is_cancelled_only_while_queued() {
    let r = rig();
    let (active, _) = r.attempt("gated");
    let q = Uuid::now_v7().to_string();
    r.exec(WriteCommand::QueueRun {
        run_id: q.clone(),
        workflow: "gated".into(),
        origin: "manual".into(),
    })
    .unwrap();

    r.store
        .writer()
        .exec(owner(), WriteCommand::CancelQueuedRun { run_id: q.clone() })
        .unwrap();

    let row = r.reader().run(&q).unwrap().unwrap();
    assert_eq!(row.status, "cancelled");
    assert!(row.finished_at.is_some());
    assert!(
        r.exec(WriteCommand::CancelQueuedRun { run_id: q.clone() })
            .is_err()
    );
    assert!(
        r.exec(WriteCommand::CancelQueuedRun {
            run_id: active.clone()
        })
        .is_err()
    );
    assert!(
        r.exec(WriteCommand::StartQueuedRun {
            run_id: q.clone(),
            steps: vec!["a".into()],
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            hand_offs: vec![],
        })
        .is_err(),
        "a cancelled run never starts"
    );
    assert!(r.audit_text().contains("\"action\":\"run.cancelled\""));
}

// ------------------------------------------------------- review round 2
//
// Story 3.8 review round 2 (the manager's triage, 2026-12-01): R1, the
// writer's side. Written before the fixes (tester, 2026-12-01).

/// Queues a run of `workflow` as the owner: its id.
fn queue(r: &Rig, workflow: &str) -> String {
    let q = Uuid::now_v7().to_string();
    r.store
        .writer()
        .exec(
            owner(),
            WriteCommand::QueueRun {
                run_id: q.clone(),
                workflow: workflow.into(),
                origin: "manual".into(),
            },
        )
        .unwrap();
    q
}

/// Review round 2, R1 (AD-19): one active run per workflow is enforced in
/// the writer's transaction, whatever process writes: `CreateRun` is
/// refused while the workflow has an unfinished run that is not queued;
/// nothing is written.
#[test]
fn the_writer_refuses_a_second_active_run_of_a_workflow() {
    let r = rig();
    r.attempt("gated");
    let runs_before = r.reader().runs().unwrap().len();

    let second = r.exec(WriteCommand::CreateRun {
        run_id: Uuid::now_v7().to_string(),
        workflow: "gated".into(),
        origin: "manual".into(),
        steps: vec!["a".into()],
        config_hash: Some(HASH.into()),
        accounts_sha256: None,
        destinations: Vec::new(),
        branches: vec![],
        hand_offs: vec![],
    });

    assert!(
        second.is_err(),
        "a second unfinished run of the workflow is refused"
    );
    assert_eq!(r.reader().runs().unwrap().len(), runs_before);
}

/// Review round 2, R1 (AD-19): `StartQueuedRun` is refused while the
/// workflow has an unfinished run that is not queued; the run stays
/// `queued`.
#[test]
fn the_writer_starts_no_queued_run_beside_an_active_one() {
    let r = rig();
    let (active, _) = r.attempt("gated");
    let q = queue(&r, "gated");

    let started = r.exec(WriteCommand::StartQueuedRun {
        run_id: q.clone(),
        steps: vec!["a".into()],
        config_hash: Some(HASH.into()),
        accounts_sha256: None,
        destinations: Vec::new(),
        hand_offs: vec![],
    });

    assert!(
        started.is_err(),
        "a queued run does not start while run {active} is active"
    );
    assert_eq!(r.reader().run(&q).unwrap().unwrap().status, "queued");
}

/// Review round 2, R1: `CancelQueuedRun` is a person's command
/// (`Actor::Human`): refused for the engine; the owner's is taken.
#[test]
fn only_a_person_cancels_a_queued_run() {
    let r = rig();
    r.attempt("gated");
    let q = queue(&r, "gated");

    let by_engine = r.exec(WriteCommand::CancelQueuedRun { run_id: q.clone() });

    assert!(by_engine.is_err(), "only a person cancels a queued run");
    assert_eq!(r.reader().run(&q).unwrap().unwrap().status, "queued");
    r.store
        .writer()
        .exec(owner(), WriteCommand::CancelQueuedRun { run_id: q.clone() })
        .unwrap();
    assert_eq!(r.reader().run(&q).unwrap().unwrap().status, "cancelled");
}
