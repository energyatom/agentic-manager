//! Epic 4 story 33 ('4.33a'; AD-10, AD-15, AD-28; owner, 2026-12-15:
//! questions 4 and 8): a person's re-proposal at the store.
//!
//! - `Writer::repropose(HumanActor, item_id, snapshot_hash)` makes, in one
//!   transaction, a new Proposal (same patches, summary and sources, each
//!   source's taint the higher of the stored and the current one, class
//!   never lower than its predecessor's, `predecessor_id`, created by the
//!   person, the predecessor's run, no step run or call, the given
//!   snapshot hash), its Proposal item (no step run, taint never lower than
//!   the predecessor item's) and resolves the predecessor item `repropose`
//!   as the person; audited `proposal.reproposed`.
//! - Refused, nothing written: a tainted-origin predecessor, a dismissed or
//!   already re-proposed item, an item that is not a Proposal item.
//! - The generic resolve refuses `repropose` (and still `apply`).
//! - DR-368: kind `proposal` is refused on `PauseStep` and `FailWithItem`;
//!   the card refuses a Proposal item without its row.
//!
//! API pinned in `support/proposal_rig.rs`. Written before the code.
#![forbid(unsafe_code)]

#[path = "support/proposal_rig.rs"]
mod proposal_rig;

use am_domain::proposal::ProposalClass;
use am_domain::{Actor, Decision, InboxKind, Taint};
use am_store::{NewInboxItem, WriteCommand, new_id};
use proposal_rig::*;
use rusqlite::{Connection, params};

#[test]
fn repropose_is_a_decision_of_a_proposal_item() {
    assert_eq!(Decision::Repropose.as_str(), "repropose");
    assert_eq!(Decision::parse("repropose"), Some(Decision::Repropose));
    assert_eq!(Decision::ALL.len(), 11);
    assert_eq!(
        Decision::allowed_for(InboxKind::Proposal),
        &[Decision::Apply, Decision::Dismiss, Decision::Repropose]
    );
}

#[test]
fn a_person_reproposes_an_ordinary_proposal() {
    let r = rig();
    let row = r.tainted_row();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[("row", &row)]);
    let pred_item = r.reader().inbox_item(&p.item_id).unwrap().unwrap();

    let id = r
        .store
        .writer()
        .repropose(owner(), &p.item_id, NOW_HASH)
        .expect("a person re-proposes");
    let n = r.reader().proposal(&id).unwrap().expect("the new Proposal");
    assert_ne!(n.id, p.id);
    assert_eq!(n.class, ProposalClass::Ordinary, "never lower");
    assert_eq!(n.predecessor_id.as_deref(), Some(p.id.as_str()));
    assert_eq!(n.run_id, p.run_id);
    assert_eq!(n.step_run_id, None);
    assert_eq!(n.call_seq, None);
    assert_eq!(n.snapshot_hash, NOW_HASH);
    assert!(n.privilege_widening);
    assert_eq!(n.summary.text, p.summary.text);
    assert_eq!(n.patches.edit_ops(), p.patches.edit_ops());
    assert_eq!(n.sources.len(), 1);
    assert_eq!(n.sources[0].taint, Taint::Tainted);
    assert_eq!(n.estimate_micro, p.estimate_micro);
    assert!(
        n.created_by.contains("\"kind\":\"human\""),
        "made by the person: {}",
        n.created_by
    );

    let item = r.reader().inbox_item(&n.item_id).unwrap().unwrap();
    assert_eq!(item.kind, InboxKind::Proposal);
    assert_eq!(item.status, "open");
    assert_eq!(item.run_id, p.run_id);
    assert_eq!(item.step_run_id, None);
    assert!(item.taint >= pred_item.taint);
    assert_eq!(item.title, pred_item.title);

    let old = r.reader().inbox_item(&p.item_id).unwrap().unwrap();
    assert_eq!(old.status, "resolved");
    assert_eq!(old.decision, Some(Decision::Repropose));
    assert!(matches!(old.resolver(), Some(Actor::Human { .. })));

    // One approvable copy, the new one.
    let open: Vec<String> = r
        .reader()
        .approvable_proposals()
        .unwrap()
        .into_iter()
        .map(|x| x.id)
        .collect();
    assert_eq!(open, vec![n.id.clone()]);
    assert_eq!(r.reader().proposal_card(&n.item_id).unwrap().id, n.id);

    let entries = r.entries("proposal.reproposed");
    assert_eq!(entries.len(), 1, "{entries:#?}");
    assert_eq!(entries[0]["actor"]["kind"], "human");
    let all = serde_json::to_string(&r.audit()).unwrap();
    assert!(!all.contains(SUMMARY_CANARY), "no model text in the audit");

    // A re-proposal of the re-proposal is allowed and keeps the class.
    let again = r
        .store
        .writer()
        .repropose(owner(), &n.item_id, NOW_HASH)
        .expect("again");
    assert_eq!(
        r.reader()
            .proposal(&again)
            .unwrap()
            .unwrap()
            .predecessor_id
            .as_deref(),
        Some(n.id.as_str())
    );
}

#[test]
fn a_tainted_item_stays_tainted_on_its_reproposal() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);
    // The item's taint rises after the Proposal (a later tainted call
    // cannot lower nor raise the Proposal; the item is raised directly).
    Connection::open(&r.db)
        .unwrap()
        .execute(
            "UPDATE inbox_items SET taint = 1 WHERE id = ?1",
            params![p.item_id],
        )
        .unwrap();
    let id = r
        .store
        .writer()
        .repropose(owner(), &p.item_id, NOW_HASH)
        .unwrap();
    let n = r.reader().proposal(&id).unwrap().unwrap();
    assert_eq!(n.class, ProposalClass::Ordinary);
    let item = r.reader().inbox_item(&n.item_id).unwrap().unwrap();
    assert_eq!(
        item.taint,
        Taint::Tainted,
        "never lower than the predecessor item's"
    );
}

#[test]
fn a_tainted_origin_proposal_is_never_reproposed() {
    let r = rig();
    let a = r.begin(Taint::Tainted);
    let p = r.propose(&a, &[]);
    assert_eq!(p.class, ProposalClass::TaintedOrigin);
    let before = r.state();
    let words = r
        .store
        .writer()
        .repropose(owner(), &p.item_id, NOW_HASH)
        .expect_err("tainted origin")
        .to_string();
    assert!(words.contains("untrusted"), "{words}");
    assert_eq!(r.state(), before);
}

#[test]
fn a_closed_or_resolved_or_other_item_is_not_reproposed() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);
    r.store
        .writer()
        .resolve_inbox_item(owner(), &p.item_id, Decision::Dismiss, None)
        .unwrap();
    let before = r.state();
    assert!(
        r.store
            .writer()
            .repropose(owner(), &p.item_id, NOW_HASH)
            .is_err()
    );
    assert!(
        r.store
            .writer()
            .repropose(owner(), "no-such-item", NOW_HASH)
            .is_err()
    );
    assert_eq!(r.state(), before);

    // Re-proposed already: the second one is refused.
    let b = r.begin(Taint::Clean);
    let q = r.propose(&b, &[]);
    r.store
        .writer()
        .repropose(owner(), &q.item_id, NOW_HASH)
        .unwrap();
    let before = r.state();
    assert!(
        r.store
            .writer()
            .repropose(owner(), &q.item_id, NOW_HASH)
            .is_err()
    );
    assert_eq!(r.state(), before);
}

#[test]
fn the_generic_resolve_refuses_repropose_and_apply() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let p = r.propose(&a, &[]);
    let before = r.state();
    for d in [Decision::Repropose, Decision::Apply] {
        assert!(
            r.store
                .writer()
                .resolve_inbox_item(owner(), &p.item_id, d, None)
                .is_err(),
            "{d:?}"
        );
    }
    assert_eq!(r.state(), before);
}

/// DR-368: the generic item paths refuse kind `proposal`.
#[test]
fn no_generic_item_path_makes_a_proposal_item() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let item = |id: &str| NewInboxItem {
        id: id.into(),
        kind: InboxKind::Proposal,
        payload: None,
        taint: Taint::Clean,
        title: "A proposed change waits for you".into(),
        body: "no row".into(),
        max_returns: None,
    };
    let before = r.state();
    assert!(
        r.exec(WriteCommand::PauseStep {
            step_run_id: a.id.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            item: item(&new_id()),
        })
        .is_err()
    );
    assert!(
        r.exec(WriteCommand::FailWithItem {
            step_run_id: a.id.clone(),
            settle: None,
            output: None,
            item: item(&new_id()),
        })
        .is_err()
    );
    assert_eq!(r.state(), before);
}

/// DR-368: a Proposal item without its row is refused by the card.
#[test]
fn the_card_refuses_a_proposal_item_without_its_row() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let c = Connection::open(&r.db).unwrap();
    c.execute(
        "INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, title, body, created_at, body_untrusted) VALUES ('orphan', 'proposal', 'open', ?1, ?2, 't', 'b', '2026-12-16T00:00:00.000Z', 0)",
        params![a.run, a.id],
    )
    .unwrap();
    let words = r
        .reader()
        .proposal_card("orphan")
        .expect_err("no row")
        .to_string();
    assert!(words.contains("no Proposal record"), "{words}");
    assert!(
        r.store
            .writer()
            .repropose(owner(), "orphan", NOW_HASH)
            .is_err()
    );
    // Not a Proposal item at all.
    assert!(r.reader().proposal_card("no-such-item").is_err());
}
