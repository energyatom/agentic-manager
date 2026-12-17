//! Epic 4 story 34 ('4.33b'; AD-10, AD-15, AD-16, AD-28; owner,
//! 2026-12-15): the History entry of an apply is bound to the Proposal's
//! own change, made after it was created, at the store.
//!
//! - `ConfigHistory::begin_proposal_intent(Actor, intent, proposal_id)` (a person only)
//!   opens an intent bound to the Proposal; its commit records the
//!   application naming exactly that entry, resolves the item `apply` as
//!   the person and audits `proposal.applied` (no text).
//! - Refused at the intent, nothing written: a tainted-origin Proposal, a
//!   resolved or closed item, a file the Proposal does not name, an `undo`
//!   intent, a second binding, a Proposal already applied.
//! - A raw application row naming another file's entry, an earlier entry,
//!   an `undo` entry or a non-Human entry is aborted by the store; an
//!   application is never changed or deleted.
//! - While an apply is pending, Dismiss and a re-proposal are refused; a
//!   dropped intent releases it.
//! - A person's Stop closes the run's open Proposal items, a re-proposal's
//!   too (4.33a builder question 3).
//! - No `WriteCommand` or `Writer` method takes a History id for a
//!   Proposal; the application is inserted in one place.
//!
//! Written before the code.
#![forbid(unsafe_code)]

#[path = "support/proposal_rig.rs"]
mod proposal_rig;

use am_domain::{Actor, ConfigHistory, Decision, HistoryKind, HumanActor, NewIntent, Taint};
use am_store::{StopBy, StoreConfigHistory, WriteCommand};
use proposal_rig::*;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};

const FILE: &str = "seats/a-seat.yaml";

fn sha(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

fn intent(file: &str, kind: HistoryKind, ref_entry: Option<String>) -> NewIntent {
    let (before, after) = (b"limits: {}\n".to_vec(), b"limits: {x: 3}\n".to_vec());
    NewIntent {
        file: file.into(),
        kind,
        ref_entry,
        before_sha256: sha(&before),
        after_sha256: sha(&after),
        diff: String::new(),
        before,
        after,
        audit: vec![],
        tracked_before_sha256: None,
    }
}

fn history(r: &Rig) -> StoreConfigHistory {
    StoreConfigHistory::new(&r.store).unwrap()
}

fn person() -> Actor {
    owner().into()
}

/// One committed History entry of `file` by `actor`.
fn entry(
    r: &Rig,
    actor: Actor,
    file: &str,
    kind: HistoryKind,
    ref_entry: Option<String>,
) -> String {
    let h = history(r);
    let id = h
        .begin_intent(actor.clone(), intent(file, kind, ref_entry))
        .unwrap();
    h.commit_entry(actor, id.clone()).unwrap();
    id
}

fn applications(db: &std::path::Path) -> i64 {
    Connection::open(db)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM proposal_applications", [], |r| {
            r.get(0)
        })
        .unwrap()
}

#[test]
fn a_bound_intent_commits_as_the_proposals_own_application() {
    let r = rig();
    let p = r.propose(&r.begin(Taint::Clean), &[]);
    let h = history(&r);
    let id = h
        .begin_proposal_intent(
            person(),
            intent(FILE, HistoryKind::Edit, None),
            p.id.clone(),
        )
        .expect("a person binds an apply");
    let e = h.commit_entry(person(), id.clone()).unwrap();
    assert_eq!(e.id, id);

    let app = r
        .reader()
        .proposal_application(&p.id)
        .unwrap()
        .expect("the application");
    assert_eq!(app.history_id, id, "exactly the entry its own intent made");
    assert_eq!(app.item_id, p.item_id);
    assert_eq!(app.undone_by, None);
    let item = r.reader().inbox_item(&p.item_id).unwrap().unwrap();
    assert_eq!(item.decision, Some(Decision::Apply));
    assert!(
        item.resolved_by
            .as_deref()
            .unwrap()
            .contains("\"kind\":\"human\"")
    );
    let audited = r.entries("proposal.applied");
    assert_eq!(audited.len(), 1, "{audited:#?}");
    assert_eq!(audited[0]["actor"]["kind"], "human");
    let text = serde_json::to_string(&audited).unwrap();
    assert!(!text.contains(SUMMARY_CANARY) && !text.contains(PATCH_CANARY));

    // Undo is read from History.
    let undo = entry(&r, person(), FILE, HistoryKind::Undo, Some(id.clone()));
    let app = r.reader().proposal_application(&p.id).unwrap().unwrap();
    assert_eq!(app.undone_by.as_deref(), Some(undo.as_str()));
}

#[test]
fn the_intent_is_refused_outside_the_approved_shape() {
    let r = rig();
    let h = history(&r);
    let bind = |p: &str, file: &str, kind: HistoryKind, ref_entry: Option<String>| {
        h.begin_proposal_intent(person(), intent(file, kind, ref_entry), p.to_string())
    };

    // Tainted origin.
    let bad = r.propose(&r.begin(Taint::Tainted), &[]);
    let e = bind(&bad.id, FILE, HistoryKind::Edit, None).unwrap_err();
    assert!(e.to_string().contains("untrusted"), "{e}");

    // An entry of the file from before the Proposal's run (round 2, M1:
    // one made after it refuses every binding).
    let earlier = entry(&r, person(), FILE, HistoryKind::Edit, None);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let p = r.propose(&r.begin(Taint::Clean), &[]);
    // A file it does not name.
    let e = bind(&p.id, "seats/other.yaml", HistoryKind::Edit, None).unwrap_err();
    assert!(e.to_string().contains("does not name"), "{e}");
    // An undo.
    assert!(bind(&p.id, FILE, HistoryKind::Undo, Some(earlier)).is_err());
    // No such Proposal.
    assert!(bind(&am_store::new_id(), FILE, HistoryKind::Edit, None).is_err());

    // A second binding while one is pending.
    let first = bind(&p.id, FILE, HistoryKind::Edit, None).unwrap();
    let e = bind(&p.id, FILE, HistoryKind::Edit, None).unwrap_err();
    assert!(e.to_string().contains("pending"), "{e}");
    h.commit_entry(person(), first).unwrap();
    // Applied already.
    assert!(bind(&p.id, FILE, HistoryKind::Edit, None).is_err());

    // A dismissed item.
    let q = r.propose(&r.begin(Taint::Clean), &[]);
    r.store
        .writer()
        .resolve_inbox_item(owner(), &q.item_id, Decision::Dismiss, None)
        .unwrap();
    assert!(bind(&q.id, FILE, HistoryKind::Edit, None).is_err());

    assert_eq!(applications(&r.db), 1, "only the one");
    assert_eq!(r.reader().config_intents().unwrap().len(), 0);
}

#[test]
fn a_raw_application_of_a_foreign_entry_is_aborted_and_applications_never_change() {
    let r = rig();
    // An entry of the file from before the Proposal.
    let earlier = entry(&r, person(), FILE, HistoryKind::Edit, None);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let p = r.propose(&r.begin(Taint::Clean), &[]);
    let other_file = entry(&r, person(), "seats/other.yaml", HistoryKind::Edit, None);
    let by_system = entry(
        &r,
        Actor::System {
            component: "config-writer".into(),
        },
        FILE,
        HistoryKind::Edit,
        None,
    );
    let mine = entry(&r, person(), FILE, HistoryKind::Edit, None);
    let undo = entry(&r, person(), FILE, HistoryKind::Undo, Some(mine.clone()));

    let c = Connection::open(&r.db).unwrap();
    let insert = |history_id: &str| {
        c.execute(
            "INSERT INTO proposal_applications (proposal_id, item_id, history_id, applied_by, applied_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![p.id, p.item_id, history_id, serde_json::to_string(&person()).unwrap(), am_store::ts(am_store::now())],
        )
    };
    for (what, id) in [
        ("another file's", &other_file),
        ("an earlier", &earlier),
        ("a non-Human", &by_system),
        ("an undo", &undo),
    ] {
        assert!(insert(id).is_err(), "{what} entry was accepted");
    }
    assert_eq!(applications(&r.db), 0);
    // The one that fits is accepted, and then never changes.
    insert(&mine).unwrap();
    assert!(
        c.execute(
            "UPDATE proposal_applications SET history_id = ?1",
            params![undo]
        )
        .is_err()
    );
    assert!(c.execute("DELETE FROM proposal_applications", []).is_err());
    assert_eq!(applications(&r.db), 1);
}

#[test]
fn dismiss_and_repropose_wait_while_an_apply_is_pending_and_a_drop_releases() {
    let r = rig();
    let p = r.propose(&r.begin(Taint::Clean), &[]);
    let h = history(&r);
    let id = h
        .begin_proposal_intent(
            person(),
            intent(FILE, HistoryKind::Edit, None),
            p.id.clone(),
        )
        .unwrap();
    let e = r
        .store
        .writer()
        .resolve_inbox_item(owner(), &p.item_id, Decision::Dismiss, None)
        .unwrap_err();
    assert!(e.to_string().contains("being applied"), "{e}");
    let e = r
        .store
        .writer()
        .repropose(owner(), &p.item_id, NOW_HASH)
        .unwrap_err();
    assert!(e.to_string().contains("being applied"), "{e}");
    h.drop_intent(person(), id).unwrap();
    r.store
        .writer()
        .resolve_inbox_item(owner(), &p.item_id, Decision::Dismiss, None)
        .expect("released");
}

#[test]
fn a_stop_closes_the_runs_open_proposal_items_and_a_stopped_runs_is_not_bound() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);
    let again = r
        .store
        .writer()
        .repropose(owner(), &p.item_id, NOW_HASH)
        .unwrap();
    let again = r.reader().proposal(&again).unwrap().unwrap();
    r.store
        .writer()
        .exec(
            person(),
            WriteCommand::StopRun {
                run_id: a.run.clone(),
                calls: vec![],
                by: StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap();
    let item = r.reader().inbox_item(&again.item_id).unwrap().unwrap();
    assert_eq!(item.closed.as_deref(), Some("run_cancelled"));
    let e = history(&r)
        .begin_proposal_intent(person(), intent(FILE, HistoryKind::Edit, None), again.id)
        .unwrap_err();
    assert!(
        e.to_string().contains("closed") || e.to_string().contains("stopped"),
        "{e}"
    );
}

#[test]
fn no_command_takes_a_history_id_for_a_proposal() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut inserts = Vec::new();
    for e in std::fs::read_dir(&src).unwrap() {
        let path = e.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if text.contains("INSERT INTO proposal_applications") {
            inserts.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    assert_eq!(inserts, vec!["proposal.rs".to_string()], "one insert");
    let lib = std::fs::read_to_string(src.join("lib.rs")).unwrap();
    let start = lib.find("pub enum WriteCommand {").unwrap();
    let body = &lib[start..];
    let body = &body[..body.find("\n}\n").unwrap()];
    assert!(
        !body.contains("history_id"),
        "no WriteCommand takes a History id"
    );
    let writer = &lib[lib.find("impl Writer {").unwrap()..];
    let writer = &writer[..writer.find("\n}\n").unwrap()];
    for line in writer
        .lines()
        .filter(|l| l.trim_start().starts_with("pub fn"))
    {
        assert!(
            !(line.contains("proposal") && line.contains("history")),
            "{line}"
        );
    }
    let _: fn(HumanActor) -> Actor = Actor::from;
}

/// AD-15 (story 4.33b): the person is proved by type only up to the API's
/// Inbox route, so the History port refuses every other actor, in words,
/// and nothing is written.
#[test]
fn only_a_person_binds_an_apply() {
    let r = rig();
    let p = r.propose(&r.begin(Taint::Clean), &[]);
    let h = history(&r);
    // Round 2, T-a: each kind built directly.
    for actor in [
        Actor::Seat {
            seat: "s".into(),
            run: uuid::Uuid::now_v7(),
            step: "propose".into(),
        },
        Actor::Assistant {
            proposal: uuid::Uuid::now_v7(),
        },
        Actor::Import {
            source: "a test import".into(),
        },
        Actor::System {
            component: "engine".into(),
        },
    ] {
        let e = h
            .begin_proposal_intent(actor, intent(FILE, HistoryKind::Edit, None), p.id.clone())
            .unwrap_err();
        assert!(
            e.to_string().contains("only a person applies a Proposal"),
            "{e}"
        );
    }
    assert!(r.reader().proposal_application(&p.id).unwrap().is_none());
    assert!(!r.reader().proposal_apply_pending(&p.item_id).unwrap());
}

// ------------------------------------------------------------ round 2

/// Round 2, M1 (AD-16): inside the intent's own transaction the store
/// refuses a binding once the file has a History entry at or after the
/// Proposal's snapshot (its run's start), so an edit landing between the
/// applier's check and its write is refused, nothing written.
#[test]
fn a_file_changed_since_the_snapshot_refuses_the_binding() {
    let r = rig();
    let p = r.propose(&r.begin(Taint::Clean), &[]);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let _landed = entry(&r, person(), FILE, HistoryKind::Edit, None);
    let e = history(&r)
        .begin_proposal_intent(
            person(),
            intent(FILE, HistoryKind::Edit, None),
            p.id.clone(),
        )
        .unwrap_err();
    assert!(e.to_string().contains("changed since"), "{e}");
    assert!(!r.reader().proposal_apply_pending(&p.item_id).unwrap());
    assert_eq!(applications(&r.db), 0);
}

/// Round 2, T-b: an open item whose run was cancelled by another path (no
/// Stop closed it) is refused at the binding.
#[test]
fn an_open_item_of_a_cancelled_run_refuses_the_binding() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);
    Connection::open(&r.db)
        .unwrap()
        .execute(
            "UPDATE runs SET status = 'cancelled' WHERE id = ?1",
            params![a.run],
        )
        .unwrap();
    let item = r.reader().inbox_item(&p.item_id).unwrap().unwrap();
    assert_eq!(
        (item.status.as_str(), item.closed.as_deref()),
        ("open", None)
    );
    let e = history(&r)
        .begin_proposal_intent(
            person(),
            intent(FILE, HistoryKind::Edit, None),
            p.id.clone(),
        )
        .unwrap_err();
    assert!(e.to_string().contains("was stopped"), "{e}");
    assert!(!r.reader().proposal_apply_pending(&p.item_id).unwrap());
}

/// Round 2, L2: a clock stepped back behind the Proposal's creation is
/// refused at the binding, before anything is written, so no intent is
/// left pending that its commit (the application trigger) could never
/// record.
#[test]
fn a_clock_behind_the_proposal_refuses_the_binding_before_any_write() {
    let r = rig();
    let p = r.propose(&r.begin(Taint::Clean), &[]);
    let c = Connection::open(&r.db).unwrap();
    c.execute_batch(&format!(
        "DROP TRIGGER proposals_never_change;
         UPDATE proposals SET created_at = '2999-01-01T00:00:00.000Z' WHERE id = '{}';",
        p.id
    ))
    .unwrap();
    let e = history(&r)
        .begin_proposal_intent(
            person(),
            intent(FILE, HistoryKind::Edit, None),
            p.id.clone(),
        )
        .unwrap_err();
    assert!(e.to_string().contains("clock"), "{e}");
    assert_eq!(r.reader().config_intents().unwrap().len(), 0);
}

/// Round 2, L1: the application trigger also refuses a tainted-origin
/// Proposal, and an application whose person is not the entry's.
#[test]
fn the_trigger_refuses_a_tainted_proposal_and_another_persons_application() {
    let r = rig();
    let bad = r.propose(&r.begin(Taint::Tainted), &[]);
    let p = r.propose(&r.begin(Taint::Clean), &[]);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let mine = entry(&r, person(), FILE, HistoryKind::Edit, None);
    let c = Connection::open(&r.db).unwrap();
    let insert = |proposal: &str, item: &str, by: &str| {
        c.execute(
            "INSERT INTO proposal_applications (proposal_id, item_id, history_id, applied_by, applied_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![proposal, item, mine, by, am_store::ts(am_store::now())],
        )
    };
    let owner_json = serde_json::to_string(&person()).unwrap();
    assert!(
        insert(&bad.id, &bad.item_id, &owner_json).is_err(),
        "a tainted-origin Proposal's application was accepted"
    );
    assert!(
        insert(
            &p.id,
            &p.item_id,
            r#"{"kind":"human","person":"mallory","hat":"Owner"}"#
        )
        .is_err(),
        "another person's application was accepted"
    );
    assert_eq!(applications(&r.db), 0);
    insert(&p.id, &p.item_id, &owner_json).unwrap();
}
