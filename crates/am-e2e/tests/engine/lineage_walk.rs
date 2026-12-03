//! Epic 3 story 17, lineage computed from the journal (AD-43, AD-10,
//! AD-40, AD-41; R16; owner requirements 2026-12-03). The walk of
//! `am_engine::lineage::lineage_of` over a chain across two runs: the
//! first step, three fan-out branches (each its own Account and model,
//! the first local), the fan-in, a hand-off into another department's
//! workflow and the document version that run writes.
//!
//! FakeLlm only; generic ids (AD-23: the sample's own are in
//! `fixtures/`). Written before `am_engine::lineage` exists.
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/fanout.rs"]
mod fanout;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/lineage.rs"]
mod rig;

use std::sync::Arc;

use am_domain::LlmProvider;
use am_store::Reader;
use fanout::*;
use handoff::*;
use rig::*;
use support::*;

fn expected_shape() -> Vec<(String, Option<String>)> {
    vec![
        (FIRST.to_string(), None),
        (FAN.to_string(), Some(SEATS[0].to_string())),
        (FAN.to_string(), Some(SEATS[1].to_string())),
        (FAN.to_string(), Some(SEATS[2].to_string())),
        (FAN_IN.to_string(), None),
        (TAKE.to_string(), None),
    ]
}

/// The lineage of the report's version lists, producers first, `first`, the
/// three branches in declared order, the fan-in and the receiving step; each
/// branch carries its own Account and model, local or frontier, its tokens
/// and its settled cost; the fan-in reads one `branch_output` per branch,
/// and the receiving step's `handoff` input names the delivery and the
/// sending fan-in; the delivery's own run is the sender's.
#[tokio::test]
async fn the_lineage_of_a_version_lists_the_chain_producers_first() {
    let p = project();
    let c = full_chain(&p).await;

    let l = lineage(&p.db, &c.version);

    assert_eq!(l.target_kind, "document_version");
    assert_eq!(l.target_id, c.version);
    assert_eq!(shape_of(&l), expected_shape());
    for (i, seat) in SEATS.iter().enumerate() {
        let n = node_of(&l, FAN, Some(seat));
        assert_eq!(n.models.len(), 1, "{seat}: {:#?}", n.models);
        assert_eq!(n.models[0].account, format!("fake-{seat}"));
        assert_eq!(n.models[0].model, format!("model-of-{seat}"));
        assert!(!n.models[0].fallback);
        assert_eq!(n.models[0].local, i == 0, "{seat} local or frontier");
        assert_eq!(
            (n.input_tokens, n.output_tokens),
            (USAGE.0 as i64, USAGE.1 as i64),
            "{seat}"
        );
        assert_eq!(
            n.cost_micro_usd == 0,
            i == 0,
            "{seat}: {}",
            n.cost_micro_usd
        );
        assert_eq!(n.seat.as_deref(), Some(*seat));
        assert_eq!(n.department.as_deref(), Some(TEAM));
        assert!(n.duration_ms.is_some(), "{seat} has a duration");
    }
    let gather = node_of(&l, FAN_IN, None);
    let from: Vec<Option<String>> = gather
        .inputs
        .iter()
        .filter(|i| i.kind == "branch_output")
        .map(|i| i.from.clone())
        .collect();
    let branch_ids: Vec<Option<String>> = SEATS
        .iter()
        .map(|s| Some(node_of(&l, FAN, Some(s)).id.clone()))
        .collect();
    assert_eq!(from, branch_ids);
    let take = node_of(&l, TAKE, None);
    assert_eq!(take.department.as_deref(), Some(OTHER_TEAM));
    let hand = take
        .inputs
        .iter()
        .find(|i| i.kind == "handoff")
        .expect("the receiving step's hand-off input");
    assert_eq!(hand.from.as_deref(), Some(gather.id.as_str()));
    let d = delivery_from(&p.db, &c.sent.run_id, FAN_IN);
    assert_eq!(hand.delivery.as_deref(), Some(d.id.as_str()));
    assert_eq!(hand.label, d.label);
    let v = take.version.as_ref().expect("the step wrote the version");
    assert_eq!(v.id, c.version);
    assert_eq!(v.document_id, DOCUMENT);
    assert_eq!(take.run_id.as_deref(), Some(c.taken.run_id.as_str()));
    assert_eq!(gather.run_id.as_deref(), Some(c.sent.run_id.as_str()));
}

/// The same chain from the receiving run's id, from its step run's id, and
/// from the Draft item of the version: the same nodes in the same order.
#[tokio::test]
async fn a_run_a_step_run_and_an_inbox_item_give_the_same_chain() {
    let p = project();
    let c = full_chain(&p).await;
    let want = lineage(&p.db, &c.version);
    let take_id = node_of(&want, TAKE, None).id.clone();
    let draft = journal(&p.db)
        .items
        .into_iter()
        .find(|i| i.kind == am_domain::InboxKind::Draft && i.run_id == c.taken.run_id)
        .expect("the version's Draft item");

    for id in [c.taken.run_id.clone(), take_id, draft.id] {
        let got = lineage(&p.db, &id);
        assert_eq!(shape_of(&got), shape_of(&want), "from {id}");
    }
}

/// Every node and input of the walk equals the journal, the walk covers
/// every step run of both runs, and the node costs sum to the ledger of the
/// run chain, in USD and in the company currency; the local branch costs 0.
#[tokio::test]
async fn every_node_and_input_equals_the_journal_and_the_costs_sum_to_the_ledger() {
    let p = project();
    let c = full_chain(&p).await;
    let runs = [c.sent.run_id.as_str(), c.taken.run_id.as_str()];

    let l = lineage(&p.db, &c.version);

    equals_journal(&p.db, &l, &runs, true);
    let usd: i64 = l.nodes.iter().map(|n| n.cost_micro_usd).sum();
    let company: i64 = l.nodes.iter().map(|n| n.cost_micro_company).sum();
    assert!(usd > 0, "the priced steps cost something");
    assert_eq!(usd, ledger_sum(&p.db, &runs));
    assert_eq!(company, ledger_company_sum(&p.db, &runs));
}

/// A property test over randomised FakeLlm runs (the seed picks how many
/// branches there are and which ones fail): the walk from the sending run
/// equals the journal: every step run of the run is a node, every node's
/// row, inputs, tokens and cost equal the journal's, and the costs sum to
/// the run's ledger.
#[tokio::test]
async fn over_randomised_runs_the_walk_equals_the_journal() {
    let mut seed: u64 = 0x2026_1203;
    for round in 0..16 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let width = 2 + ((seed >> 33) % 2) as usize;
        let mut fails_at: Vec<bool> = (0..width).map(|i| (seed >> (40 + i)) & 1 == 1).collect();
        if fails_at.iter().all(|f| *f) {
            fails_at[0] = false;
        }
        let models: Vec<Option<Arc<dyn LlmProvider>>> = (0..width)
            .map(|i| (!fails_at[i]).then(|| paid(&says(SEATS[i])) as Arc<dyn LlmProvider>))
            .collect();
        let p = project();
        let out = drive(&p.store, &sending(models, round % 2 == 0, GATHERED)).await;
        assert_eq!(
            out.status, "succeeded",
            "round {round} {fails_at:?}: {out:?}"
        );

        let l = lineage(&p.db, &out.run_id);

        equals_journal(&p.db, &l, &[out.run_id.as_str()], true);
        let usd: i64 = l.nodes.iter().map(|n| n.cost_micro_usd).sum();
        assert_eq!(
            usd,
            ledger_sum(&p.db, &[out.run_id.as_str()]),
            "round {round}"
        );
        let reader = Reader::open(&p.db).unwrap();
        for (i, f) in fails_at.iter().enumerate() {
            let n = node_of(&l, FAN, Some(SEATS[i]));
            assert_eq!(
                n.status != "succeeded",
                *f,
                "round {round} branch {i}: {}",
                n.status
            );
            let kind = node_of(&l, FAN_IN, None)
                .inputs
                .iter()
                .find(|x| x.from.as_deref() == Some(n.id.as_str()))
                .map(|x| x.kind.clone());
            assert_eq!(
                kind.as_deref(),
                Some(if *f {
                    "branch_missing"
                } else {
                    "branch_output"
                }),
                "round {round} branch {i}"
            );
        }
        drop(reader);
    }
}

/// A tainted plan input of the first step marks every input below it: the
/// journal's own mark, carried by each edge and node, down the branches,
/// the fan-in and across the hand-off into the receiving step. A clean run
/// marks none.
#[tokio::test]
async fn a_tainted_input_is_marked_at_every_node_below_it() {
    let tainted = project();
    let models: Vec<Option<Arc<dyn LlmProvider>>> = SEATS
        .iter()
        .map(|s| Some(paid(&says(s)) as Arc<dyn LlmProvider>))
        .collect();
    let c = chain_of(&tainted, &sending(models, true, GATHERED)).await;

    let l = lineage(&tainted.db, &c.version);

    assert_eq!(l.nodes.len(), 6);
    for n in &l.nodes {
        assert!(n.taint, "{} is tainted", n.step_key);
        let produced: Vec<_> = n.inputs.iter().filter(|i| i.from.is_some()).collect();
        for i in produced {
            assert!(i.taint, "{}'s {} input is marked", n.step_key, i.kind);
        }
    }
    assert!(
        node_of(&l, FIRST, None).inputs.iter().any(|i| i.taint),
        "the plan input itself is marked"
    );

    let clean = project();
    let c = full_chain(&clean).await;
    let l = lineage(&clean.db, &c.version);
    assert!(l.nodes.iter().all(|n| !n.taint), "{l:#?}");
    assert!(
        l.nodes.iter().flat_map(|n| &n.inputs).all(|i| !i.taint),
        "{l:#?}"
    );
}

/// Deleting one branch's step run shows that node as removed, with no
/// invented seat, model or cost, and the fan-in's edge to it kept; every
/// other node is as before.
#[tokio::test]
async fn a_deleted_run_is_shown_as_removed() {
    let p = project();
    let c = full_chain(&p).await;
    let before = lineage(&p.db, &c.version);
    let gone = node_of(&before, FAN, Some(SEATS[1])).id.clone();
    {
        let raw = rusqlite::Connection::open(&p.db).unwrap();
        raw.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        raw.execute("DELETE FROM step_runs WHERE id = ?1", [&gone])
            .unwrap();
    }

    let after = lineage(&p.db, &c.version);

    assert_eq!(after.nodes.len(), before.nodes.len());
    let removed: Vec<_> = after.nodes.iter().filter(|n| n.removed).collect();
    assert_eq!(removed.len(), 1, "{removed:#?}");
    assert_eq!(removed[0].id, gone);
    assert_eq!(removed[0].seat, None);
    assert!(removed[0].models.is_empty());
    assert_eq!(removed[0].cost_micro_usd, 0);
    let gather = node_of(&after, FAN_IN, None);
    assert!(
        gather
            .inputs
            .iter()
            .any(|i| i.from.as_deref() == Some(gone.as_str())),
        "the fan-in still names the removed branch: {:#?}",
        gather.inputs
    );
    for n in after.nodes.iter().filter(|n| !n.removed) {
        let was = before.nodes.iter().find(|b| b.id == n.id).unwrap();
        assert_eq!(n, was, "{} is unchanged", n.step_key);
    }
}

/// An id no table holds is refused in words, naming the id.
#[tokio::test]
async fn an_unknown_id_is_refused_in_words() {
    let p = project();
    let _ = full_chain(&p).await;
    let reader = Reader::open(&p.db).unwrap();

    let e = am_engine::lineage::lineage_of(&reader, "no-such-id-0001").unwrap_err();

    assert!(e.to_string().contains("no-such-id-0001"), "{e}");
}
