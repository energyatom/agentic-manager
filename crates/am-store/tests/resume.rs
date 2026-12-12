//! Epic 3 story 9, the store slice (AD-8, AD-9, AD-10, AD-24, AD-25; owner
//! answers of 2026-12-01: Q1 option 1, Q5 option 1 with its three
//! conditions, Q6 option 1): migration 0016 (`0016_resume.sql`, additive).
//!
//! - A settled tool turn journals its reply (the assistant message: its
//!   text, its tool calls and its taint) with the settlement, once
//!   (`turn_replies`, append-only); never any thinking text (DR-221: a reply
//!   holds only `ChatOutcome.text` and the tool calls).
//! - An `untrusted` tool result is journaled on its tool call's row at its
//!   finish, once, with its taint, which is always tainted (AD-10).
//! - Each journaled entry is size-limited: a reply or a result over
//!   [`am_store::JOURNAL_ENTRY_LIMIT`] bytes is refused in words that name
//!   the limit, and nothing is written (never truncated silently).
//! - Each resume commits one record (`run_resumes`, `resume_lost_calls`)
//!   naming every call it marked lost, with their amounts summed from the
//!   ledger in USD and the company currency (`RecordResume`, audited
//!   `run.resumed` with counts, ids and amounts only).
//! - `CancelInterruptedRun` (Q6, a person's `agentic stop`): open calls
//!   lost at their reservation, issued tool calls failed, running steps and
//!   the run cancelled, in one transaction.
//! - `Reader::interrupted_runs()` lists what `agentic resume` takes.
//!
//! The API pinned here (tester, 2026-12-01; the plan's Code Map):
//!
//! ```text
//! SCHEMA_VERSION == 16
//! am_store::JOURNAL_ENTRY_LIMIT: usize == 1_048_576     // bytes, per entry
//! am_store::TurnReply { text: String, tool_calls_json: String, taint: Taint }
//! am_store::UntrustedText { text: String, taint: Taint, label: Option<String> }   // label: review round 2, R6
//! WriteCommand::SettleCall { call_id, usage, left, reply: Option<TurnReply> }
//! WriteCommand::FinishToolCall { tool_call_id, status, result: Option<UntrustedText> }
//! WriteCommand::RecordResume { run_id: String, lost: Vec<String> }   // System(resume)
//! WriteCommand::CancelInterruptedRun { run_id: String }              // Human only
//! Reader::interrupted_runs() -> Vec<RunRow>
//! Reader::turn_replies(step_run_id) -> Vec<TurnReplyRow>             // call order
//! Reader::resumes(run_id) -> Vec<ResumeRow>                          // oldest first
//! am_store::TurnReplyRow { call_id, step_run_id, text, tool_calls_json, taint }
//! am_store::ResumeRow { id, run_id, at, lost_usd: i64, lost_company: i64,
//!     currency: String, lost: Vec<String> }
//! ToolCallRow { .., result_text: Option<String>, result_taint: Option<Taint> }
//! ```
//!
//! Written before the migration exists (tests first, 2026-12-01).
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use am_domain::money::{CallPrice, Rate};
use am_domain::{
    Actor, Decision, HumanActor, InboxKind, REVIEWER_HAT, RuntimeLayout, Taint, Usage,
};
use am_store::{
    AttemptWrites, CallPurpose, JOURNAL_ENTRY_LIMIT, NewInboxItem, Reader, SCHEMA_VERSION, Store,
    StoreError, TryKind, TurnReply, UntrustedText, WriteCommand, new_id,
};
use rusqlite::{Connection, params};
use uuid::Uuid;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
/// The schema version before migration 0016.
const BEFORE_RESUME: i64 = 15;

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

fn resume() -> Actor {
    Actor::System {
        component: "resume".into(),
    }
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// A company in EUR at 0.92 per USD.
fn eur() -> Rate {
    Rate {
        currency: "EUR".into(),
        company_micro_per_usd: Some(920_000),
        snapshot: "a".repeat(64),
        prices_updated: Some("2026-11-20".into()),
    }
}

fn cloud() -> CallPrice {
    CallPrice {
        input_micro_usd_per_mtok: 3_000_000,
        output_micro_usd_per_mtok: 15_000_000,
        local: false,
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

    fn exec_as(&self, actor: Actor, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(actor, cmd)
    }

    /// A running run of `steps` of `workflow`, its first attempt started:
    /// `(run id, first step run id)`.
    fn attempt_of(&self, workflow: &str, steps: &[&str]) -> (String, String) {
        let run = Uuid::now_v7().to_string();
        self.exec(WriteCommand::CreateRun {
            run_id: run.clone(),
            workflow: workflow.into(),
            origin: "manual".into(),
            steps: steps.iter().map(|s| s.to_string()).collect(),
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        })
        .unwrap();
        let step = self.reader().steps(&run).unwrap().remove(0).id;
        self.start(&step, Some("entries"));
        (run, step)
    }

    fn attempt(&self) -> (String, String) {
        self.attempt_of("wf", &["a"])
    }

    fn start(&self, step: &str, table: Option<&str>) {
        self.exec(WriteCommand::StartAttempt {
            step_run_id: step.into(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-work".into(),
                table: table.map(str::to_string),
                document: None,
            },
            started_at: am_store::now(),
        })
        .unwrap();
    }

    /// A priced reservation of 2,000 counted tokens and 1,000 output tokens.
    fn reserve(&self, step: &str, turn: i64) -> String {
        let call = new_id();
        let seq = self.reader().calls_for_step(step).unwrap().len() as i64 + 1;
        self.exec(WriteCommand::ReserveCall {
            step_run_id: step.into(),
            call_id: call.clone(),
            call_seq: seq,
            price: cloud(),
            rate: eur(),
            counted_input_tokens: 2_000,
            max_output_tokens: 1_000,
            week: "2026-11-30".into(),
            team: "core".into(),
            taint: Taint::Clean,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: "test-account".into(),
            model: "test-model".into(),
            turn,
            try_kind: TryKind::First,
            window: None,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        })
        .unwrap();
        call
    }

    fn issue_tool(&self, step: &str, seq: i64, tool: &str) -> String {
        let id = new_id();
        self.exec(WriteCommand::RecordToolCall {
            tool_call_id: id.clone(),
            step_run_id: step.into(),
            call_seq: seq,
            tool: tool.into(),
            status: "issued".into(),
        })
        .unwrap();
        id
    }

    fn audit_lines(&self, action: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .filter(|l| l.contains(&format!("\"action\":\"{action}\"")))
            .map(str::to_string)
            .collect()
    }

    fn raw(&self) -> Connection {
        Connection::open(&self.db).unwrap()
    }

    fn ledger_of(&self, run: &str, call: &str) -> am_store::LedgerRow {
        self.reader()
            .ledger_for_run(run)
            .unwrap()
            .into_iter()
            .find(|l| l.model_call_id == call)
            .unwrap()
    }
}

fn reply(text: &str, taint: Taint) -> Option<TurnReply> {
    Some(TurnReply {
        text: text.into(),
        tool_calls_json: r#"[{"id":"call-1","name":"table_write","arguments_json":"{}"}]"#.into(),
        taint,
    })
}

fn usage() -> Option<Usage> {
    Some(Usage {
        input_tokens: 1_200,
        output_tokens: 90,
    })
}

// ------------------------------------------------------------- the reply

/// Q5: a tool turn's reply commits with its settlement, read back in call
/// order with its taint; the row is append-only (no update, no delete, never
/// replaced) and a settlement without a reply journals none.
#[test]
fn a_tool_turn_reply_commits_with_its_settlement_once() {
    let r = rig();
    let (_run, step) = r.attempt();
    let first = r.reserve(&step, 1);
    r.exec(WriteCommand::SettleCall {
        call_id: first.clone(),
        usage: usage(),
        left: None,
        reply: reply("recording", Taint::Clean),
    })
    .unwrap();
    let second = r.reserve(&step, 2);
    r.exec(WriteCommand::SettleCall {
        call_id: second.clone(),
        usage: usage(),
        left: None,
        reply: None,
    })
    .unwrap();

    let replies = r.reader().turn_replies(&step).unwrap();
    assert_eq!(replies.len(), 1, "{replies:#?}");
    assert_eq!(replies[0].call_id, first);
    assert_eq!(replies[0].step_run_id, step);
    assert_eq!(replies[0].text, "recording");
    assert!(replies[0].tool_calls_json.contains("table_write"));
    assert_eq!(replies[0].taint, Taint::Clean);

    for sql in [
        "UPDATE turn_replies SET text = 'other' WHERE call_id = ?1",
        "UPDATE turn_replies SET taint = 1 WHERE call_id = ?1",
        "DELETE FROM turn_replies WHERE call_id = ?1",
        "INSERT OR REPLACE INTO turn_replies (call_id, step_run_id, text, tool_calls_json, taint) VALUES (?1, 'x', 'y', '[]', 0)",
        "INSERT INTO turn_replies (call_id, step_run_id, text, tool_calls_json, taint) VALUES (?1, 'x', 'y', '[]', 0)",
    ] {
        assert!(
            r.raw().execute(sql, params![first]).is_err(),
            "append-only: {sql}"
        );
    }
    assert_eq!(r.reader().turn_replies(&step).unwrap(), replies);
}

/// Q5 condition (b), AD-10: a reply carries the attempt's taint at rest; a
/// tainted attempt's reply journaled clean is refused in words, with nothing
/// written (the call stays open).
#[test]
fn a_tainted_attempts_reply_keeps_its_taint() {
    let r = rig();
    let (run, step) = r.attempt();
    // An untrusted tool result taints the attempt with the next reservation.
    let call = {
        let id = new_id();
        r.exec(WriteCommand::ReserveCall {
            step_run_id: step.clone(),
            call_id: id.clone(),
            call_seq: 1,
            price: cloud(),
            rate: eur(),
            counted_input_tokens: 10,
            max_output_tokens: 10,
            week: "2026-11-30".into(),
            team: "core".into(),
            taint: Taint::Tainted,
            purpose: CallPurpose::Turn,
            prompt: vec![],
            account: "a".into(),
            model: "m".into(),
            turn: 1,
            try_kind: TryKind::First,
            window: None,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        })
        .unwrap();
        id
    };
    let refused = r.exec(WriteCommand::SettleCall {
        call_id: call.clone(),
        usage: usage(),
        left: None,
        reply: reply("recording", Taint::Clean),
    });
    let words = format!(
        "{}",
        refused.expect_err("a clean reply of a tainted attempt")
    );
    assert!(words.contains("taint"), "{words}");
    assert!(r.reader().turn_replies(&step).unwrap().is_empty());
    assert!(
        !r.reader()
            .calls_for_run(&run)
            .unwrap()
            .iter()
            .any(|c| c.settled),
        "nothing was written"
    );

    r.exec(WriteCommand::SettleCall {
        call_id: call,
        usage: usage(),
        left: None,
        reply: reply("recording", Taint::Tainted),
    })
    .unwrap();
    assert_eq!(
        r.reader().turn_replies(&step).unwrap()[0].taint,
        Taint::Tainted
    );
}

/// Q5 condition (c): a reply over the journal's entry limit is refused in
/// words that name the limit, and nothing is written: not the reply, not a
/// shortened reply, not the settlement. One at the limit is kept whole.
#[test]
fn an_over_size_reply_is_refused_in_words_never_truncated() {
    assert_eq!(JOURNAL_ENTRY_LIMIT, 1_048_576);
    let r = rig();
    let (run, step) = r.attempt();
    let call = r.reserve(&step, 1);
    let big = "x".repeat(JOURNAL_ENTRY_LIMIT + 1);

    let refused = r.exec(WriteCommand::SettleCall {
        call_id: call.clone(),
        usage: usage(),
        left: None,
        reply: reply(&big, Taint::Clean),
    });

    let words = format!("{}", refused.expect_err("an over-size reply"));
    assert!(
        words.contains("1048576") || words.contains("1 MiB") || words.contains("1,048,576"),
        "names the limit: {words}"
    );
    assert!(r.reader().turn_replies(&step).unwrap().is_empty());
    assert!(!r.reader().calls_for_run(&run).unwrap()[0].settled);
    let stored: i64 = r
        .raw()
        .query_row("SELECT COUNT(*) FROM turn_replies", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, 0, "no shortened copy");

    let whole = "y".repeat(JOURNAL_ENTRY_LIMIT);
    r.exec(WriteCommand::SettleCall {
        call_id: call,
        usage: usage(),
        left: None,
        reply: reply(&whole, Taint::Clean),
    })
    .unwrap();
    assert_eq!(
        r.reader().turn_replies(&step).unwrap()[0].text.len(),
        JOURNAL_ENTRY_LIMIT
    );
}

// ------------------------------------------------------------ the result

/// Q5 and condition (b): an untrusted tool result is journaled on its tool
/// call's row at its finish, with its taint (always tainted: AD-10); it is
/// set once (a raw update is refused); a result journaled clean is refused
/// in words; a finish with no result keeps both columns empty.
#[test]
fn an_untrusted_result_is_journaled_once_with_its_taint() {
    let r = rig();
    let (_run, step) = r.attempt();
    let call = r.reserve(&step, 1);
    r.exec(WriteCommand::SettleCall {
        call_id: call,
        usage: usage(),
        left: None,
        reply: reply("reading", Taint::Clean),
    })
    .unwrap();
    let read = r.issue_tool(&step, 1, "fixture_read");
    let refused = r.exec(WriteCommand::FinishToolCall {
        tool_call_id: read.clone(),
        status: "succeeded".into(),
        result: Some(UntrustedText {
            text: "page text".into(),
            taint: Taint::Clean,
            label: None,
        }),
    });
    let words = format!("{}", refused.expect_err("a clean untrusted result"));
    assert!(words.contains("taint"), "{words}");

    r.exec(WriteCommand::FinishToolCall {
        tool_call_id: read.clone(),
        status: "succeeded".into(),
        result: Some(UntrustedText {
            text: "page text".into(),
            taint: Taint::Tainted,
            label: None,
        }),
    })
    .unwrap();
    let other = r.issue_tool(&step, 2, "fixture_read");
    r.exec(WriteCommand::FinishToolCall {
        tool_call_id: other.clone(),
        status: "failed".into(),
        result: None,
    })
    .unwrap();

    let calls = r.reader().tool_calls(&step).unwrap();
    let read_row = calls.iter().find(|c| c.id == read).unwrap();
    assert_eq!(read_row.result_text.as_deref(), Some("page text"));
    assert_eq!(read_row.result_taint, Some(Taint::Tainted));
    assert_eq!(read_row.result_kind.as_deref(), Some("untrusted"));
    let other_row = calls.iter().find(|c| c.id == other).unwrap();
    assert_eq!(
        (other_row.result_text.clone(), other_row.result_taint),
        (None, None)
    );
    for sql in [
        "UPDATE tool_calls SET result_text = 'other' WHERE id = ?1",
        "UPDATE tool_calls SET result_taint = 0 WHERE id = ?1",
    ] {
        assert!(
            r.raw().execute(sql, params![read]).is_err(),
            "set once: {sql}"
        );
    }
    for sql in [
        "UPDATE tool_calls SET result_text = 'late' WHERE id = ?1",
        "UPDATE tool_calls SET result_taint = 1 WHERE id = ?1",
    ] {
        assert!(
            r.raw().execute(sql, params![other]).is_err(),
            "never set after the finish: {sql}"
        );
    }
}

/// Q5 condition (c): a tool result over the entry limit is refused in words
/// naming the limit; the tool call stays `issued` and nothing is written.
#[test]
fn an_over_size_result_is_refused_in_words_never_truncated() {
    let r = rig();
    let (_run, step) = r.attempt();
    let call = r.reserve(&step, 1);
    r.exec(WriteCommand::SettleCall {
        call_id: call,
        usage: usage(),
        left: None,
        reply: reply("reading", Taint::Clean),
    })
    .unwrap();
    let read = r.issue_tool(&step, 1, "fixture_read");

    let refused = r.exec(WriteCommand::FinishToolCall {
        tool_call_id: read.clone(),
        status: "succeeded".into(),
        result: Some(UntrustedText {
            text: "z".repeat(JOURNAL_ENTRY_LIMIT + 1),
            taint: Taint::Tainted,
            label: None,
        }),
    });

    let words = format!("{}", refused.expect_err("an over-size result"));
    assert!(
        words.contains("1048576") || words.contains("1 MiB") || words.contains("1,048,576"),
        "names the limit: {words}"
    );
    let row = r.reader().tool_calls(&step).unwrap().remove(0);
    assert_eq!(row.status, "issued");
    assert_eq!(row.result_text, None);
}

// ------------------------------------------------------------ the record

/// Q1 option 1, P2: a resume's record names each call it marked lost; its
/// amounts are the sum of their ledger settlements (each at its
/// reservation) in USD and the company currency; it is audited `run.resumed`
/// as `System(resume)` with counts, ids and amounts, never text.
#[test]
fn the_record_sums_the_lost_calls_from_the_ledger() {
    let r = rig();
    let (run, step) = r.attempt();
    let lost = r.reserve(&step, 1);
    r.exec_as(
        resume(),
        WriteCommand::MarkLost {
            call_id: lost.clone(),
            left: None,
        },
    )
    .unwrap();

    r.exec_as(
        resume(),
        WriteCommand::RecordResume {
            run_id: run.clone(),
            lost: vec![lost.clone()],
        },
    )
    .unwrap();

    let ledger = r.ledger_of(&run, &lost);
    assert_eq!(ledger.state, "settled");
    assert_eq!(ledger.settled_micro_usd, Some(ledger.reserved_micro_usd));
    assert_eq!(ledger.settled_micro_company, ledger.reserved_micro_company);
    let records = r.reader().resumes(&run).unwrap();
    assert_eq!(records.len(), 1, "{records:#?}");
    let rec = &records[0];
    assert_eq!(rec.run_id, run);
    assert_eq!(rec.lost, vec![lost.clone()]);
    assert_eq!(rec.lost_usd, ledger.reserved_micro_usd);
    assert_eq!(Some(rec.lost_company), ledger.reserved_micro_company);
    assert_eq!(rec.currency, "EUR");
    assert!(rec.lost_usd > 0, "a priced call: {rec:?}");
    let audited = r.audit_lines("run.resumed");
    assert_eq!(audited.len(), 1, "{audited:#?}");
    assert!(
        audited[0].contains("\"component\":\"resume\""),
        "{}",
        audited[0]
    );
    assert!(
        audited[0].contains(&lost),
        "names the lost call: {}",
        audited[0]
    );
    assert!(
        audited[0].contains(&rec.lost_usd.to_string()),
        "the amount: {}",
        audited[0]
    );
}

/// Row 1: a resume that lost nothing still commits its record, with no
/// lost call and zero amounts.
#[test]
fn a_resume_that_lost_nothing_records_it() {
    let r = rig();
    let (run, _step) = r.attempt();
    r.exec_as(
        resume(),
        WriteCommand::RecordResume {
            run_id: run.clone(),
            lost: vec![],
        },
    )
    .unwrap();
    let records = r.reader().resumes(&run).unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0].lost.is_empty());
    assert_eq!((records[0].lost_usd, records[0].lost_company), (0, 0));
}

/// The record names only calls of its run that are `lost`: an open call, a
/// settled one or another run's call is refused in words with nothing
/// written; only `System(resume)` records a resume.
#[test]
fn the_record_names_only_this_runs_lost_calls() {
    let r = rig();
    let (run, step) = r.attempt();
    let open = r.reserve(&step, 1);
    let (other_run, other_step) = r.attempt_of("other", &["a"]);
    let other = r.reserve(&other_step, 1);
    r.exec_as(
        resume(),
        WriteCommand::MarkLost {
            call_id: other.clone(),
            left: None,
        },
    )
    .unwrap();

    for (what, lost) in [
        ("an open call", open.clone()),
        ("another run's call", other),
    ] {
        let refused = r.exec_as(
            resume(),
            WriteCommand::RecordResume {
                run_id: run.clone(),
                lost: vec![lost],
            },
        );
        assert!(refused.is_err(), "{what} is refused");
    }
    let refused = r.exec_as(
        owner(),
        WriteCommand::RecordResume {
            run_id: run.clone(),
            lost: vec![],
        },
    );
    assert!(refused.is_err(), "a person records no resume");
    assert!(r.reader().resumes(&run).unwrap().is_empty());
    assert!(r.reader().resumes(&other_run).unwrap().is_empty());
}

/// The record and its lost calls are append-only.
#[test]
fn the_record_is_append_only() {
    let r = rig();
    let (run, step) = r.attempt();
    let lost = r.reserve(&step, 1);
    r.exec_as(
        resume(),
        WriteCommand::MarkLost {
            call_id: lost.clone(),
            left: None,
        },
    )
    .unwrap();
    r.exec_as(
        resume(),
        WriteCommand::RecordResume {
            run_id: run.clone(),
            lost: vec![lost.clone()],
        },
    )
    .unwrap();
    for sql in [
        "UPDATE run_resumes SET lost_usd = 0",
        "DELETE FROM run_resumes",
        "UPDATE resume_lost_calls SET call_id = 'x'",
        "DELETE FROM resume_lost_calls",
    ] {
        assert!(r.raw().execute(sql, []).is_err(), "append-only: {sql}");
    }
    assert_eq!(r.reader().resumes(&run).unwrap()[0].lost, vec![lost]);
}

/// AC10, P2: a second `MarkLost` of a call already lost changes nothing:
/// its ledger row, its `settled_at` and its status are as the first left
/// them, and a second record cannot name it again.
#[test]
fn a_second_mark_lost_changes_nothing() {
    let r = rig();
    let (run, step) = r.attempt();
    let lost = r.reserve(&step, 1);
    r.exec_as(
        resume(),
        WriteCommand::MarkLost {
            call_id: lost.clone(),
            left: None,
        },
    )
    .unwrap();
    r.exec_as(
        resume(),
        WriteCommand::RecordResume {
            run_id: run.clone(),
            lost: vec![lost.clone()],
        },
    )
    .unwrap();
    let ledger = r.ledger_of(&run, &lost);
    let call = r.reader().calls_for_run(&run).unwrap().remove(0);

    let _ = r.exec_as(
        resume(),
        WriteCommand::MarkLost {
            call_id: lost.clone(),
            left: None,
        },
    );
    let again = r.exec_as(
        resume(),
        WriteCommand::RecordResume {
            run_id: run.clone(),
            lost: vec![lost.clone()],
        },
    );

    assert!(again.is_err(), "a call is named lost by one record only");
    assert_eq!(r.ledger_of(&run, &lost), ledger);
    assert_eq!(r.reader().calls_for_run(&run).unwrap().remove(0), call);
    assert_eq!(r.reader().resumes(&run).unwrap().len(), 1);
}

// ------------------------------------------------------------ Q6's stop

/// Q6: a person's stop of an interrupted run, in one transaction: the open
/// call lost and settled at its reservation, the issued tool call failed,
/// the running step and the run `cancelled`; audited as the person.
#[test]
fn cancel_interrupted_run_settles_and_cancels_in_one_transaction() {
    let r = rig();
    let (run, step) = r.attempt_of("wf", &["a", "b"]);
    let settled = r.reserve(&step, 1);
    r.exec(WriteCommand::SettleCall {
        call_id: settled,
        usage: usage(),
        left: None,
        reply: reply("reading", Taint::Clean),
    })
    .unwrap();
    let tool = r.issue_tool(&step, 1, "fixture_read");
    let open = r.reserve(&step, 2);

    r.exec_as(
        owner(),
        WriteCommand::CancelInterruptedRun {
            run_id: run.clone(),
        },
    )
    .unwrap();

    let reader = r.reader();
    assert_eq!(reader.run(&run).unwrap().unwrap().status, "cancelled");
    let steps = reader.steps(&run).unwrap();
    assert_eq!(steps[0].status, "cancelled");
    assert_ne!(steps[1].status, "running", "nothing starts: {steps:#?}");
    let call = reader
        .calls_for_run(&run)
        .unwrap()
        .into_iter()
        .find(|c| c.id == open)
        .unwrap();
    assert_eq!(call.status, "lost");
    assert!(call.settled);
    let ledger = r.ledger_of(&run, &open);
    assert_eq!(ledger.settled_micro_usd, Some(ledger.reserved_micro_usd));
    assert_eq!(ledger.settled_micro_company, ledger.reserved_micro_company);
    assert_eq!(reader.tool_calls(&step).unwrap()[0].status, "failed");
    assert!(
        reader
            .ledger_for_run(&run)
            .unwrap()
            .iter()
            .all(|l| l.state == "settled"),
        "no reservation left open"
    );
    let cancelled = r.audit_lines("run.cancelled");
    assert_eq!(cancelled.len(), 1, "{cancelled:#?}");
    assert!(
        cancelled[0].contains("\"person\":\"owner\""),
        "{}",
        cancelled[0]
    );
    let _ = tool;
}

/// Q6: only a person stops a run; a finished run, a queued run and a run
/// that only waits at an open gate are refused, with nothing changed.
#[test]
fn cancel_interrupted_run_refuses_what_is_not_interrupted() {
    let r = rig();
    let (run, step) = r.attempt();
    let refused = r.exec_as(
        engine(),
        WriteCommand::CancelInterruptedRun {
            run_id: run.clone(),
        },
    );
    assert!(refused.is_err(), "System never stops a run this way");
    assert_eq!(r.reader().run(&run).unwrap().unwrap().status, "running");

    r.exec(WriteCommand::FinishStep {
        step_run_id: step,
        status: "succeeded".into(),
        output: Some("done".into()),
    })
    .unwrap();
    r.exec(WriteCommand::FinishRun {
        run_id: run.clone(),
        status: "succeeded".into(),
    })
    .unwrap();
    assert!(
        r.exec_as(
            owner(),
            WriteCommand::CancelInterruptedRun {
                run_id: run.clone()
            }
        )
        .is_err(),
        "a finished run"
    );

    let (gated, gate) = r.attempt_of("gated", &["approve"]);
    // `attempt_of` started it; a gate waits through `PauseStep`.
    r.exec(WriteCommand::PauseStep {
        step_run_id: gate,
        inputs: vec![],
        taint: Taint::Clean,
        item: NewInboxItem {
            id: new_id(),
            kind: InboxKind::Review,
            payload: None,
            taint: Taint::Clean,
            title: "Review".into(),
            body: "Review the work.".into(),
            max_returns: Some(2),
        },
    })
    .unwrap();
    assert!(
        r.exec_as(
            owner(),
            WriteCommand::CancelInterruptedRun {
                run_id: gated.clone()
            }
        )
        .is_err(),
        "a run waiting at an open gate is not interrupted"
    );
    assert_eq!(r.reader().run(&gated).unwrap().unwrap().status, "running");
}

// ------------------------------------------------- interrupted, defined

/// Design Notes, "Interrupted, defined": an unfinished run that is not
/// queued, with a step running (not a resolved gate), a call unsettled, a
/// tool call issued, a gate resolved and not applied, or a step queued with
/// nothing running or waiting. A run waiting at an open gate, a queued run
/// and a finished run are not interrupted.
#[test]
fn interrupted_runs_lists_only_what_resume_takes() {
    let r = rig();
    // Running with an open call.
    let (in_flight, step) = r.attempt_of("one", &["a"]);
    r.reserve(&step, 1);
    // Between steps: a step succeeded, the next queued, nothing running.
    let (between, first) = r.attempt_of("two", &["a", "b"]);
    r.exec(WriteCommand::FinishStep {
        step_run_id: first,
        status: "succeeded".into(),
        output: Some("done".into()),
    })
    .unwrap();
    // Waiting at an open gate: not interrupted.
    let (waiting, gate) = r.attempt_of("three", &["approve"]);
    let review = new_id();
    r.exec(WriteCommand::PauseStep {
        step_run_id: gate.clone(),
        inputs: vec![],
        taint: Taint::Clean,
        item: NewInboxItem {
            id: review.clone(),
            kind: InboxKind::Review,
            payload: None,
            taint: Taint::Clean,
            title: "Review".into(),
            body: "Review the work.".into(),
            max_returns: Some(2),
        },
    })
    .unwrap();
    // A gate resolved and not applied (DR-147): interrupted.
    let (resolved, gate2) = r.attempt_of("four", &["approve"]);
    let review2 = new_id();
    r.exec(WriteCommand::PauseStep {
        step_run_id: gate2,
        inputs: vec![],
        taint: Taint::Clean,
        item: NewInboxItem {
            id: review2.clone(),
            kind: InboxKind::Review,
            payload: None,
            taint: Taint::Clean,
            title: "Review".into(),
            body: "Review the work.".into(),
            max_returns: Some(2),
        },
    })
    .unwrap();
    r.store
        .writer()
        .resolve_inbox_item(
            HumanActor::new("owner", REVIEWER_HAT),
            &review2,
            Decision::Approve,
            None,
        )
        .unwrap();
    // Queued behind `one`: not interrupted.
    let queued = Uuid::now_v7().to_string();
    r.exec_as(
        owner(),
        WriteCommand::QueueRun {
            run_id: queued.clone(),
            workflow: "one".into(),
            origin: "manual".into(),
        },
    )
    .unwrap();

    let ids: Vec<String> = r
        .reader()
        .interrupted_runs()
        .unwrap()
        .into_iter()
        .map(|run| run.id)
        .collect();

    assert!(ids.contains(&in_flight), "{ids:?}");
    assert!(ids.contains(&between), "{ids:?}");
    assert!(ids.contains(&resolved), "{ids:?}");
    assert!(!ids.contains(&waiting), "an open gate waits: {ids:?}");
    assert!(
        !ids.contains(&queued),
        "a queued run waits its turn: {ids:?}"
    );
    assert_eq!(ids.len(), 3, "{ids:?}");
    let _ = review;
}

// ------------------------------------------------------------ migration

fn layout(root: &Path) -> RuntimeLayout {
    RuntimeLayout::at(root.join("rt"))
}

fn user_version(conn: &Connection) -> i64 {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap()
}

/// Matrix row 29: a version-15 database with an open call migrates to 16;
/// the new tables exist and are empty, the old tool call keeps empty result
/// columns, and the open call is still open (resume decides what it is).
#[test]
fn version_15_migrates_to_16() {
    // Story 3.20 adds migration 0017: a version-15 database migrates
    // through 16 to the latest.
    const { assert!(SCHEMA_VERSION >= 16) };
    let dir = tempfile::tempdir().unwrap();
    let rt = layout(dir.path()).dir().to_path_buf();
    std::fs::create_dir(&rt).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = layout(dir.path()).state_db();
    am_store::testing::database_at_version(&path, BEFORE_RESUME).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            r#"
            INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
              VALUES ('r1', 'wf', 'manual', 'running', '2026-11-30T10:00:00.000Z', '2026-11-30T10:00:00.000Z', 'h');
            INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
              VALUES ('s1', 'r1', 'a', 0, 1, 'queued', NULL, 0, '2026-11-30T10:00:00.000Z');
            UPDATE step_runs SET status = 'running', started_at = '2026-11-30T10:00:01.000Z',
              updated_at = '2026-11-30T10:00:01.000Z' WHERE id = 's1';
            INSERT INTO model_calls (id, step_run_id, call_seq, status, settled, created_at, purpose)
              VALUES ('c1', 's1', 1, 'reserved', 0, '2026-11-30T10:00:02.000Z', 'turn');
            INSERT INTO tool_calls (id, step_run_id, call_seq, tool, status, created_at)
              VALUES ('t1', 's1', 1, 'fixture_read', 'issued', '2026-11-30T10:00:02.000Z');
            "#,
        )
        .unwrap();

    let (store, report) = am_store::open_runtime(&layout(dir.path()), "test-mac".into()).unwrap();

    assert!(
        report
            .applied
            .iter()
            .any(|m| (m.from, m.to) == (BEFORE_RESUME, BEFORE_RESUME + 1)),
        "{report:?}"
    );
    assert_eq!(
        user_version(&Connection::open(&path).unwrap()),
        SCHEMA_VERSION
    );
    let reader = store.reader().unwrap();
    assert!(reader.turn_replies("s1").unwrap().is_empty());
    assert!(reader.resumes("r1").unwrap().is_empty());
    let tool = reader.tool_calls("s1").unwrap().remove(0);
    assert_eq!((tool.result_text, tool.result_taint), (None, None));
    assert!(!reader.calls_for_run("r1").unwrap()[0].settled);
    let ids: Vec<String> = reader
        .interrupted_runs()
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, vec!["r1".to_string()]);
}
