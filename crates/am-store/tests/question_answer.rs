//! Epic 3 story 10 at the store (AD-8, AD-10, AD-15, AD-24, AD-25, AD-27,
//! AD-28; owner answers Q1 to Q3, 2026-12-01): the context-overflow pause,
//! the Human-only answer to its Question and the engine's apply, once.
//!
//! - `WriteCommand::PauseForOverflow { step_run_id, overflow, choices, item }`
//!   (System only): a `running` attempt waits (`waiting_human`) with one
//!   Question offering `choices` and one `context_overflows` record, in one
//!   transaction (3.3's `PauseStep` checks); a second overflow on the same
//!   attempt is refused.
//! - `Writer::answer_question(by: HumanActor, item_id, choice, note)`: the
//!   one way a choice Question is answered: an offered choice and an
//!   optional note under ticket 4's rules; AD-8's Human edge
//!   `waiting_human → running`; one `inbox.resolved` entry with the choice
//!   and the note's sha256, never its text. `resolve_inbox_item(Answer)`
//!   refuses an item that offers choices.
//! - `WriteCommand::ApplyAnswer { item_id, words }` (System only): applied
//!   once, from committed rows; refuses an open item and a resolver that is
//!   not `Actor::Human` (a forged row). Use fallback: one `question_answer`
//!   step input from the item (the note is never copied). Split input: the
//!   attempt and the run end `failed` with `words`.
//! - `ReserveCall.window` journals the window a call was checked against,
//!   its source and its warning (D7, D13).
//!
//! Written before migration 0018 and the commands exist (tester,
//! 2026-12-01).
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::local::WindowSource;
use am_domain::{Actor, Decision, HumanActor, InboxKind, QuestionChoice, REVIEWER_HAT, Taint};
use am_store::{
    AttemptWrites, CallWindow, InboxItemRow, LeftReason, NewInboxItem, NewOverflow, Reader, RunRow,
    SCHEMA_VERSION, StepInput, StepRow, Store, StoreError, WriteCommand, new_id,
};
use rusqlite::{Connection, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

const NOTE: &str = "Use the summary section first.";
const NOTE_CANARY: &str = "canary-3-10-note-5b1d-QANS";
const SPLIT_WORDS: &str = "you chose Split input at step `work`: split its input (for example across steps) and run it again; nothing was cut";

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

fn reviewer() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

fn both() -> Vec<QuestionChoice> {
    vec![QuestionChoice::SplitInput, QuestionChoice::UseFallback]
}

fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn audited_clean(arg: &Value) -> bool {
    arg == &Value::from(0) || arg == &Value::Bool(false)
}

fn audited_tainted(arg: &Value) -> bool {
    arg == &Value::from(1) || arg == &Value::Bool(true)
}

/// Every actor but the app's engine.
fn not_the_engine() -> Vec<Actor> {
    let id = Uuid::now_v7();
    vec![
        Actor::from(reviewer()),
        Actor::Seat {
            seat: "seat-a".into(),
            run: id,
            step: "work".into(),
        },
        Actor::Assistant { proposal: id },
        Actor::Import {
            source: "an import".into(),
        },
    ]
}

#[derive(Debug, PartialEq)]
struct State {
    steps: Vec<StepRow>,
    items: Vec<InboxItemRow>,
    run: RunRow,
    inputs: Vec<Vec<StepInput>>,
    audit: usize,
    overflow: Option<am_store::OverflowRow>,
}

struct Rig {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
    run: String,
    item: String,
    overflow: String,
}

/// A run of `work` then `after`; `work`'s attempt 1 is `running` (tainted
/// when asked) and nothing else happened.
fn running(taint: Taint) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Store::open(&db).unwrap();
    let run = new_id();
    store
        .writer()
        .exec(
            engine(),
            WriteCommand::CreateRun {
                run_id: run.clone(),
                workflow: "wf".into(),
                origin: "manual".into(),
                steps: vec!["work".into(), "after".into()],
                config_hash: None,
                accounts_sha256: None,
                destinations: Vec::new(),
                branches: vec![],
                hand_offs: vec![],
            },
        )
        .unwrap();
    let r = Rig {
        _dir: dir,
        db,
        store,
        run,
        item: new_id(),
        overflow: new_id(),
    };
    let inputs = if taint.is_tainted() {
        vec![StepInput {
            kind: "untrusted".into(),
            from_step_run: None,
            from_item: None,
            from_row: None,
            label: "test:poisoned-page".into(),
            taint: Taint::Tainted,
        }]
    } else {
        vec![]
    };
    let work = r.latest("work");
    r.exec(WriteCommand::StartAttempt {
        step_run_id: work.id,
        inputs,
        taint: Taint::Clean,
        prompt: vec![],
        writes: AttemptWrites {
            seat: "seat-a".into(),
            table: None,
            document: None,
        },
        started_at: am_store::now(),
    })
    .unwrap();
    r
}

/// [`running`], paused at an overflow whose Question offers `choices`.
fn paused_with(taint: Taint, choices: Vec<QuestionChoice>) -> Rig {
    let r = running(taint);
    r.pause(choices).unwrap();
    r
}

fn paused() -> Rig {
    paused_with(Taint::Clean, both())
}

impl Rig {
    fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    fn exec(&self, cmd: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().exec(engine(), cmd)
    }

    fn latest(&self, key: &str) -> StepRow {
        self.reader()
            .steps(&self.run)
            .unwrap()
            .into_iter()
            .filter(|s| s.step_key == key)
            .max_by_key(|s| s.attempt)
            .unwrap()
    }

    fn overflow_record(&self) -> NewOverflow {
        NewOverflow {
            id: self.overflow.clone(),
            turn: 1,
            link_index: 0,
            account: "local-lmstudio".into(),
            model: "google/gemma-4-e4b".into(),
            prompt_tokens: 38_000,
            output_tokens: 1_000,
            window: 32_768,
            window_source: WindowSource::Loaded,
            warning: None,
        }
    }

    fn question(&self) -> NewInboxItem {
        NewInboxItem {
            id: self.item.clone(),
            kind: InboxKind::Question,
            payload: None,
            taint: Taint::Clean,
            title: "Step work does not fit LM Studio › google/gemma-4-e4b".into(),
            body: "The prompt is about 38,000 tokens, plus 1,000 for the answer; LM Studio › google/gemma-4-e4b holds 32,768 (its loaded window). Nothing was sent and nothing was cut.".into(),
            max_returns: None,
        }
    }

    fn pause_as(&self, actor: Actor, choices: Vec<QuestionChoice>) -> Result<(), StoreError> {
        let work = self.latest("work");
        self.store.writer().exec(
            actor,
            WriteCommand::PauseForOverflow {
                step_run_id: work.id,
                overflow: self.overflow_record(),
                choices,
                item: self.question(),
            },
        )
    }

    fn pause(&self, choices: Vec<QuestionChoice>) -> Result<(), StoreError> {
        self.pause_as(engine(), choices)
    }

    fn answer(&self, choice: QuestionChoice, note: Option<&str>) -> Result<(), StoreError> {
        self.store.writer().answer_question(
            reviewer(),
            &self.item,
            choice,
            note.map(str::to_string),
        )
    }

    fn apply_as(&self, actor: Actor, words: Option<&str>) -> Result<(), StoreError> {
        self.store.writer().exec(
            actor,
            WriteCommand::ApplyAnswer {
                item_id: self.item.clone(),
                words: words.map(str::to_string),
            },
        )
    }

    fn apply(&self, words: Option<&str>) -> Result<(), StoreError> {
        self.apply_as(engine(), words)
    }

    fn item_row(&self) -> InboxItemRow {
        self.reader().inbox_item(&self.item).unwrap().unwrap()
    }

    fn audit(&self) -> Vec<Value> {
        let mut out = Vec::new();
        self.reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn entries(&self, action: &str) -> Vec<Value> {
        self.audit()
            .into_iter()
            .filter(|e| e["action"] == action)
            .collect()
    }

    fn state(&self) -> State {
        let reader = self.reader();
        let steps = reader.steps(&self.run).unwrap();
        let inputs = steps
            .iter()
            .map(|s| reader.step_inputs(&s.id).unwrap())
            .collect();
        State {
            items: reader.inbox_items(&self.run).unwrap(),
            run: reader.run(&self.run).unwrap().unwrap(),
            inputs,
            audit: self.audit().len(),
            overflow: reader.overflow_for_item(&self.item).unwrap(),
            steps,
        }
    }

    fn raw(&self) -> Connection {
        Connection::open(&self.db).unwrap()
    }
}

fn refused(result: Result<(), StoreError>, what: &str) -> String {
    match result {
        Err(e) => e.to_string(),
        Ok(()) => panic!("{what}: refused, but it was written"),
    }
}

// ------------------------------------------------------------------ schema

#[test]
fn schema_is_version_18_and_left_reason_has_window() {
    // Story 3.11 adds migration 0019 (the stop's sent mark and close);
    // story 3.14 adds 0020 (branch rows and the join); story 3.15 adds
    // 0021 (hand-off deliveries).
    // Story 3.16 adds 0022 (review gates); story 3.16b adds 0023 (held
    // document versions).
    // Story 3.13 adds 0024 (offered tools per attempt).
    // Story 2.7 adds 0025 (capability probes).
    // Story 2.9 adds 0026 (file probes).
    // Story 4.22 adds 0027 (what a review is shown).
    // Story 4.28 adds 0030 (untrusted words); story 4.1 adds 0031 (schedules).
    assert_eq!(SCHEMA_VERSION, 52);
    assert_eq!(LeftReason::Window.as_str(), "window");
    assert_eq!(QuestionChoice::SplitInput.as_str(), "split_input");
    assert_eq!(QuestionChoice::UseFallback.as_str(), "use_fallback");
    assert_eq!(
        QuestionChoice::parse("use_fallback"),
        Some(QuestionChoice::UseFallback)
    );
    assert_eq!(QuestionChoice::parse("Use fallback"), None);
    // Story 3.14 adds the fan-in Question's three choices.
    assert_eq!(QuestionChoice::ALL.len(), 5);
}

// ------------------------------------------------------------------ the pause

/// Row 2: one transaction: the attempt waits, one Question with its
/// choices, one record; audited `step.waiting` and `inbox.created`.
#[test]
fn the_pause_waits_with_one_question_and_one_record() {
    let r = paused();
    let work = r.latest("work");
    assert_eq!(work.status.as_str(), "waiting_human");
    let item = r.item_row();
    assert_eq!(item.kind, InboxKind::Question);
    assert_eq!(item.status, "open");
    assert_eq!(item.choices, both());
    assert_eq!(item.choice, None);
    assert_eq!(item.step_run_id.as_deref(), Some(work.id.as_str()));
    let o = r
        .reader()
        .overflow_of(&work.id)
        .unwrap()
        .expect("the record");
    assert_eq!(o.id, r.overflow);
    assert_eq!(o.item_id, r.item);
    assert_eq!((o.turn, o.link_index), (1, 0));
    assert_eq!(
        (o.prompt_tokens, o.output_tokens, o.window),
        (38_000, 1_000, 32_768)
    );
    assert_eq!(o.window_source, WindowSource::Loaded);
    assert_eq!((o.choice, o.applied_at.clone()), (None, None));
    assert_eq!(r.entries("step.waiting").len(), 1);
    assert_eq!(r.entries("inbox.created").len(), 1);
}

/// The item's taint is at least the attempt's (3.3's rule).
#[test]
fn a_tainted_attempts_question_is_tainted() {
    let r = paused_with(Taint::Tainted, both());
    assert_eq!(r.item_row().taint, Taint::Tainted);
}

/// Only the engine pauses (AD-28); nothing changes on a refusal.
#[test]
fn only_the_engine_pauses() {
    for actor in not_the_engine() {
        let r = running(Taint::Clean);
        let before = r.state();
        refused(r.pause_as(actor.clone(), both()), &format!("{actor:?}"));
        assert_eq!(r.state(), before, "{actor:?}");
    }
}

/// One Question per attempt; empty or repeated choices are refused.
#[test]
fn a_second_pause_and_bad_choices_are_refused() {
    let r = paused();
    let before = r.state();
    let again = NewInboxItem {
        id: new_id(),
        ..r.question()
    };
    let work = r.latest("work");
    refused(
        r.exec(WriteCommand::PauseForOverflow {
            step_run_id: work.id,
            overflow: NewOverflow {
                id: new_id(),
                ..r.overflow_record()
            },
            choices: both(),
            item: again,
        }),
        "second pause",
    );
    assert_eq!(r.state(), before);
    for choices in [
        vec![],
        vec![QuestionChoice::SplitInput, QuestionChoice::SplitInput],
    ] {
        let r = running(Taint::Clean);
        let before = r.state();
        refused(r.pause(choices.clone()), &format!("{choices:?}"));
        assert_eq!(r.state(), before);
    }
}

// ------------------------------------------------------------------ the answer

/// Rows 6 and 26: the choice and note, AD-8's Human edge, one audit entry
/// with the choice and the note's sha256, never the text.
#[test]
fn an_answer_records_the_choice_and_audits_the_notes_hash_only() {
    let r = paused();
    r.answer(QuestionChoice::UseFallback, Some(NOTE)).unwrap();
    let item = r.item_row();
    assert_eq!(item.status, "resolved");
    assert_eq!(item.decision, Some(Decision::Answer));
    assert_eq!(item.choice, Some(QuestionChoice::UseFallback));
    assert_eq!(item.note.as_deref(), Some(NOTE));
    assert_eq!(item.resolver(), Some(Actor::from(reviewer())));
    assert_eq!(r.latest("work").status.as_str(), "running");
    let e = r.entries("inbox.resolved");
    assert_eq!(e.len(), 1);
    assert_eq!(e[0]["args"]["kind"], "question");
    assert_eq!(e[0]["args"]["decision"], "answer");
    assert_eq!(e[0]["args"]["choice"], "use_fallback");
    assert_eq!(e[0]["args"]["note_sha256"], sha256_hex(NOTE));
    assert!(audited_clean(&e[0]["args"]["taint"]), "{}", e[0]);
    let text = serde_json::to_string(&r.audit()).unwrap();
    assert!(!text.contains(NOTE), "the note never reaches the audit");
}

/// No note: none stored, `note_sha256` null. A note is optional on a choice.
#[test]
fn an_answer_without_a_note_has_no_hash() {
    let r = paused();
    r.answer(QuestionChoice::SplitInput, None).unwrap();
    assert_eq!(r.item_row().note, None);
    let e = r.entries("inbox.resolved");
    assert!(e[0]["args"]["note_sha256"].is_null(), "{}", e[0]);
}

/// Row 24's audit: a tainted attempt's answer is audited tainted (the item's
/// taint); the note is still only hashed.
#[test]
fn a_tainted_question_is_audited_tainted() {
    let r = paused_with(Taint::Tainted, both());
    r.answer(QuestionChoice::UseFallback, Some(NOTE)).unwrap();
    let e = r.entries("inbox.resolved");
    assert!(audited_tainted(&e[0]["args"]["taint"]), "{}", e[0]);
}

/// Rows 10 and 16: a choice the item does not offer is refused, nothing
/// written; a note that reads like the other choice is still the typed one.
#[test]
fn a_choice_not_offered_is_refused_and_a_note_never_picks_one() {
    let r = paused_with(Taint::Clean, vec![QuestionChoice::SplitInput]);
    let before = r.state();
    let words = refused(r.answer(QuestionChoice::UseFallback, None), "not offered");
    assert!(
        words.contains("use_fallback") || words.contains("Use fallback"),
        "{words}"
    );
    assert_eq!(r.state(), before);
    r.answer(QuestionChoice::SplitInput, Some("use fallback"))
        .unwrap();
    assert_eq!(r.item_row().choice, Some(QuestionChoice::SplitInput));
}

/// Rows 17 and 35: ticket 4's note rules; nothing written on a refusal.
#[test]
fn note_rules_are_ticket_4s() {
    let long = "a".repeat(2001);
    let bad: Vec<(&str, String)> = vec![
        ("2001 characters", long),
        ("a newline", "first\nsecond".into()),
        ("NUL", "a\u{0}b".into()),
        ("ESC", "a\u{1b}[31mb".into()),
        ("zero width", "a\u{200b}b".into()),
        ("bidi", "a\u{202e}b".into()),
        ("whitespace only", "   \t ".into()),
        ("empty", String::new()),
    ];
    for (what, note) in bad {
        let r = paused();
        let before = r.state();
        refused(r.answer(QuestionChoice::UseFallback, Some(&note)), what);
        assert_eq!(r.state(), before, "{what}");
    }
    let r = paused();
    let accents = "é".repeat(2000);
    r.answer(QuestionChoice::UseFallback, Some(&accents))
        .unwrap();
    assert_eq!(r.item_row().note.as_deref(), Some(accents.as_str()));
}

/// Row 18: a second answer is refused, naming who answered and when.
#[test]
fn a_second_answer_is_refused() {
    let r = paused();
    r.answer(QuestionChoice::UseFallback, None).unwrap();
    let before = r.state();
    let words = refused(r.answer(QuestionChoice::SplitInput, None), "second");
    assert!(words.contains("Reviewer"), "{words}");
    assert_eq!(r.state(), before);
}

/// The plan's first decision: the ticket-4 resolve cannot answer a choice Question (it would have
/// no choice); the Question stays open.
#[test]
fn the_plain_resolve_cannot_answer_a_choice_question() {
    let r = paused();
    let before = r.state();
    refused(
        r.store.writer().resolve_inbox_item(
            reviewer(),
            &r.item,
            Decision::Answer,
            Some(NOTE.into()),
        ),
        "plain resolve",
    );
    assert_eq!(r.state(), before);
}

// ------------------------------------------------------------------ the apply

/// Rows 6, 7 and 19: Use fallback: one `question_answer` input from the
/// item (no text), the record's `choice` and `applied_at`, the attempt
/// still `running`; a second apply changes nothing and says so.
#[test]
fn use_fallback_applies_once_with_one_input_and_no_text() {
    let r = paused();
    r.answer(QuestionChoice::UseFallback, Some(NOTE_CANARY))
        .unwrap();
    r.apply(None).unwrap();
    let work = r.latest("work");
    assert_eq!(work.status.as_str(), "running");
    let inputs: Vec<StepInput> = r
        .reader()
        .step_inputs(&work.id)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == "question_answer")
        .collect();
    assert_eq!(inputs.len(), 1, "{inputs:#?}");
    assert_eq!(inputs[0].from_item.as_deref(), Some(r.item.as_str()));
    assert_eq!(inputs[0].label, format!("answer:work@{}", work.attempt));
    assert_eq!(inputs[0].taint, Taint::Clean);
    assert!(!inputs[0].label.contains(NOTE_CANARY));
    let o = r.reader().overflow_for_item(&r.item).unwrap().unwrap();
    assert_eq!(o.choice, Some(QuestionChoice::UseFallback));
    assert!(o.applied_at.is_some());

    let before = r.state();
    match r.apply(None) {
        Ok(()) => {}
        Err(e) => {
            let words = e.to_string();
            assert!(
                words.contains("applied already") || words.contains("no change"),
                "{words}"
            );
        }
    }
    assert_eq!(r.state(), before, "a second apply changes nothing");

    // The note is stored once: on the item, nowhere else in the journal.
    let c = r.raw();
    let elsewhere: i64 = c
        .query_row(
            "SELECT (SELECT COUNT(*) FROM step_inputs WHERE label LIKE ?1)
                  + (SELECT COUNT(*) FROM context_overflows WHERE COALESCE(choice,'') LIKE ?1)
                  + (SELECT COUNT(*) FROM inbox_items WHERE id <> ?2 AND (note LIKE ?1 OR body LIKE ?1 OR title LIKE ?1))",
            params![format!("%{NOTE_CANARY}%"), r.item],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(elsewhere, 0);
    let text = serde_json::to_string(&r.audit()).unwrap();
    assert!(!text.contains(NOTE_CANARY));
    let applied = r.entries("question.applied");
    assert_eq!(applied.len(), 1, "one apply entry");
    assert_eq!(applied[0]["actor"]["kind"], "system");
    assert_eq!(applied[0]["args"]["choice"], "use_fallback");
}

/// Row 12 (Q3 (a)): Split input: the attempt and the run end `failed` with
/// the engine's words; no Failure item; the note reaches no input.
#[test]
fn split_input_fails_the_step_and_the_run_with_the_engines_words() {
    let r = paused();
    r.answer(QuestionChoice::SplitInput, Some(NOTE)).unwrap();
    let before = r.state();
    refused(r.apply(None), "Split input needs its words");
    assert_eq!(r.state(), before);
    r.apply(Some(SPLIT_WORDS)).unwrap();
    let work = r.latest("work");
    assert_eq!(work.status.as_str(), "failed");
    assert_eq!(work.output.as_deref(), Some(SPLIT_WORDS));
    assert_eq!(r.reader().run(&r.run).unwrap().unwrap().status, "failed");
    let items = r.reader().inbox_items(&r.run).unwrap();
    assert!(
        items.iter().all(|i| i.kind != InboxKind::Failure),
        "{items:#?}"
    );
    assert!(
        r.reader()
            .step_inputs(&work.id)
            .unwrap()
            .iter()
            .all(|i| i.kind != "question_answer")
    );
}

/// Use fallback carries no words.
#[test]
fn use_fallback_takes_no_words() {
    let r = paused();
    r.answer(QuestionChoice::UseFallback, None).unwrap();
    let before = r.state();
    refused(r.apply(Some("anything")), "words on a fallback");
    assert_eq!(r.state(), before);
}

/// Rows 13 and 36: only the engine applies; nothing changes.
#[test]
fn only_the_engine_applies() {
    for actor in not_the_engine() {
        let r = paused();
        r.answer(QuestionChoice::UseFallback, None).unwrap();
        let before = r.state();
        refused(r.apply_as(actor.clone(), None), &format!("{actor:?}"));
        assert_eq!(r.state(), before, "{actor:?}");
    }
}

/// An open Question has nothing to apply.
#[test]
fn an_open_question_is_not_applied() {
    let r = paused();
    let before = r.state();
    refused(r.apply(None), "open");
    assert_eq!(r.state(), before);
}

/// Row 15: a forged resolver (raw SQL, with the triggers dropped as an
/// attacker with the file would) is refused at the apply.
#[test]
fn a_forged_non_human_resolver_is_never_applied() {
    for forged in [
        r#"{"kind":"system","component":"engine"}"#,
        r#"{"kind":"assistant","proposal":"0190a6f2-0000-7000-8000-000000000000"}"#,
        "not json",
    ] {
        let r = paused();
        r.answer(QuestionChoice::UseFallback, Some(NOTE)).unwrap();
        let c = r.raw();
        let triggers: Vec<String> = c
            .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'inbox_items'")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for t in triggers {
            c.execute(&format!("DROP TRIGGER \"{t}\""), []).unwrap();
        }
        c.execute(
            "UPDATE inbox_items SET resolved_by = ?2 WHERE id = ?1",
            params![r.item, forged],
        )
        .unwrap();
        drop(c);
        let before = r.state();
        refused(r.apply(None), forged);
        assert_eq!(r.state(), before, "{forged}");
    }
}

/// D9: an answered, unapplied Question blocks every other step of the run.
#[test]
fn an_unapplied_answer_blocks_other_steps() {
    let r = paused();
    r.answer(QuestionChoice::UseFallback, None).unwrap();
    let after = r.latest("after");
    let words = refused(
        r.exec(WriteCommand::StartAttempt {
            step_run_id: after.id,
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-b".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        }),
        "after",
    );
    assert!(
        words.contains("not applied") || words.contains("has not applied"),
        "{words}"
    );
}

// ------------------------------------------------------------------ triggers

/// D7: the record is append-only but for one `NULL → value` fill of
/// `choice` and `applied_at`; a Question's choice is one it offers, set once.
#[test]
fn triggers_keep_the_record_and_the_choice() {
    let r = paused();
    let c = r.raw();
    for sql in [
        "UPDATE context_overflows SET window = 999999 WHERE item_id = ?1",
        "UPDATE context_overflows SET prompt_tokens = 1 WHERE item_id = ?1",
        "UPDATE context_overflows SET window_source = 'default' WHERE item_id = ?1",
        "DELETE FROM context_overflows WHERE item_id = ?1",
        "UPDATE inbox_items SET choices = '[\"use_fallback\",\"split_input\",\"other\"]' WHERE id = ?1",
        "UPDATE inbox_items SET choice = 'other' WHERE id = ?1",
    ] {
        assert!(c.execute(sql, params![r.item]).is_err(), "{sql}");
    }
    drop(c);
    r.answer(QuestionChoice::UseFallback, None).unwrap();
    r.apply(None).unwrap();
    let c = r.raw();
    for sql in [
        "UPDATE context_overflows SET applied_at = '2030-01-01T00:00:00.000Z' WHERE item_id = ?1",
        "UPDATE context_overflows SET applied_at = NULL WHERE item_id = ?1",
        "UPDATE context_overflows SET choice = 'split_input' WHERE item_id = ?1",
        "UPDATE inbox_items SET choice = 'split_input' WHERE id = ?1",
    ] {
        assert!(c.execute(sql, params![r.item]).is_err(), "{sql}");
    }
}

// ------------------------------------------------------------------ the call's window

/// D7 and D13: a reservation journals the window, its source and its
/// warning; an unchecked one journals none; the audit says whether it
/// warned, never the words.
#[test]
fn a_reservation_journals_the_window_its_source_and_warning() {
    let r = running(Taint::Clean);
    let work = r.latest("work");
    let warn = "the context window of `x` on `local-ollama` is not known (it could not be loaded, the server reports no maximum for it, and models/capabilities.yaml gives none), so it was checked against 4,096 tokens; load the model in the server, then run the step again.";
    let windows = [
        Some(CallWindow {
            tokens: 4096,
            source: WindowSource::Default,
            warning: Some(warn.into()),
        }),
        None,
    ];
    for (n, window) in windows.into_iter().enumerate() {
        r.exec(WriteCommand::ReserveCall {
            step_run_id: work.id.clone(),
            call_id: new_id(),
            call_seq: n as i64 + 1,
            price: am_domain::money::CallPrice::local(),
            rate: am_domain::money::Rate::none("EUR"),
            counted_input_tokens: 10,
            max_output_tokens: 10,
            week: "2026-11-30".into(),
            team: "core".into(),
            taint: Taint::Clean,
            purpose: am_store::CallPurpose::Turn,
            prompt: vec![],
            account: "local-ollama".into(),
            model: "x".into(),
            turn: n as i64 + 1,
            try_kind: am_store::TryKind::First,
            window,
            caps: am_store::CallCaps::none("2026-11".to_string()),
        })
        .unwrap();
        if n == 0 {
            // Settle it so the next one can be reserved.
            let calls = r.reader().calls_for_step(&work.id).unwrap();
            r.exec(WriteCommand::SettleCall {
                call_id: calls[0].id.clone(),
                usage: None,
                left: None,
                reply: None,
            })
            .unwrap();
        }
    }
    let calls = r.reader().calls_for_step(&work.id).unwrap();
    assert_eq!(calls[0].context_window, Some(4096));
    assert_eq!(calls[0].context_source, Some(WindowSource::Default));
    assert_eq!(calls[0].context_warning.as_deref(), Some(warn));
    assert_eq!(
        (
            calls[1].context_window,
            calls[1].context_source,
            calls[1].context_warning.clone()
        ),
        (None, None, None)
    );
    let reserved = r.entries("model_call.reserved");
    assert_eq!(reserved[0]["args"]["context_window"], 4096);
    assert_eq!(reserved[0]["args"]["context_source"], "default");
    assert_eq!(reserved[0]["args"]["context_warned"], true);
    assert!(reserved[1]["args"]["context_window"].is_null());
    let text = serde_json::to_string(&r.audit()).unwrap();
    assert!(
        !text.contains("models/capabilities.yaml gives none"),
        "never the words"
    );
}

// ------------------------------------------------------------------ review round 1

/// Review round 1, C2: a capped or default read's warning (D13) is kept on
/// the overflow record, as the call row keeps it, and never in the audit.
#[test]
fn an_overflow_keeps_its_window_warning() {
    let r = running(Taint::Clean);
    let warn = "the context window of `x` on `local-lmstudio` is not known (it could not be loaded (HTTP 500), the server reports no maximum for it, and models/capabilities.yaml gives none), so it was checked against 4,096 tokens; load the model in the server, then run the step again";
    let work = r.latest("work");
    r.exec(WriteCommand::PauseForOverflow {
        step_run_id: work.id.clone(),
        overflow: NewOverflow {
            window: 4096,
            window_source: WindowSource::Default,
            warning: Some(warn.into()),
            ..r.overflow_record()
        },
        choices: both(),
        item: r.question(),
    })
    .unwrap();
    let o = r.reader().overflow_of(&work.id).unwrap().unwrap();
    assert_eq!(o.warning.as_deref(), Some(warn));
    let text = serde_json::to_string(&r.audit()).unwrap();
    assert!(!text.contains("gives none"), "never the words in the audit");
    let c = r.raw();
    assert!(
        c.execute(
            "UPDATE context_overflows SET warning = NULL WHERE item_id = ?1",
            params![r.item]
        )
        .is_err(),
        "the warning is fixed"
    );
}
