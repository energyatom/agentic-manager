//! Shared rig of epic 3 story 17's engine tests (lineage from the journal;
//! AD-10, AD-17, AD-27, AD-29, AD-40 to AD-43). Included by path next to
//! `support/mod.rs` (as `crate::support`), `support/fanout.rs` (as
//! `crate::fanout`) and `support/handoff.rs` (as `crate::handoff`) from the
//! `lineage_*` targets only.
//!
//! The chain is the reference flow's shape, made generic (AD-23): the
//! sending run `wf` of team `core` is `first`, a fan-out `spread` over three
//! seats (each its own Account and model; the first one local, the others
//! priced) and the fan-in `gather`; `gather`'s output is handed into the
//! workflow `wf-recv` of team `side`, whose one step `take` writes the
//! document [`DOCUMENT`]: the lineage of that document's version walks
//! `take` <- the delivery <- `gather` <- the three branches <- `first`.
//!
//! The API these helpers pin (tester, 2026-12-03; the plan's "Names the
//! red-run tests compile against"):
//!
//! ```text
//! am_engine::lineage::lineage_of(&Reader, id) -> Result<Lineage, LineageError>
//! Lineage { target_kind, target_id, nodes: Vec<Node> }; Lineage::to_json() -> Value
//! Node { id, removed, run_id, workflow, step_key, attempt, branch, seat, department,
//!        status, taint, started_at, finished_at, duration_ms, models: Vec<ModelUse>,
//!        input_tokens, output_tokens, cost_micro_usd, cost_micro_company, repairs,
//!        review_of, version: Option<NodeVersion>, inputs: Vec<Input>, verdicts: Vec<VerdictView> }
//! Input { kind, label, taint, from, delivery, item, verdict, row_seq }
//! ModelUse { account, model, fallback, local }
//! NodeVersion { id, document_id, version, review, taint, bytes }
//! VerdictView { id, verdict, code, note, actor, taint, return_no, shown_version,
//!               review_step, item, delivery }
//! am_app::lineage::{Format::{Text, Json, Markdown}, print_from_db(&Path, &str, Format, out, err) -> i32}
//! am_app::cli::lineage(args, &Places, out, err) -> i32
//! ```
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use am_domain::money::{CallPrice, Rate};
use am_domain::{LlmProvider, Taint};
use am_engine::lineage::{Lineage, Node, lineage_of};
use am_engine::run::{RunMoney, RunOutcome, RunPlan, StepPlan};
use am_store::{HandOffPayload, Reader};
use am_testkit::{FakeLlm, ScriptedTurn};

use crate::fanout::*;
use crate::handoff::*;
use crate::support::*;

/// What every priced answer reports as its usage.
pub const USAGE: (u64, u64) = (1_000, 100);

/// The step of the receiving workflow.
pub const TAKE: &str = "take";

/// Fake cloud terms: 3.00 in, 15.00 out, USD per million tokens.
pub fn cloud() -> CallPrice {
    CallPrice {
        input_micro_usd_per_mtok: 3_000_000,
        output_micro_usd_per_mtok: 15_000_000,
        local: false,
    }
}

/// A company in EUR (0.92 per USD, fake).
pub fn eur() -> RunMoney {
    RunMoney {
        rate: Rate {
            currency: "EUR".into(),
            company_micro_per_usd: Some(920_000),
            snapshot: "c".repeat(64),
            prices_updated: Some("2026-11-20".into()),
        },
        timezone: jiff::tz::TimeZone::UTC,
        week_start: jiff::civil::Weekday::Monday,
        budgets: Default::default(),
    }
}

/// A model that answers `text` once, reporting [`USAGE`].
pub fn paid(text: &str) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(text).usage(USAGE.0, USAGE.1),
    ]))
}

/// `step` on the cloud terms.
pub fn cloudy(step: StepPlan) -> StepPlan {
    StepPlan {
        price: Some(cloud()),
        max_output_tokens: Some(1_024),
        ..step
    }
}

/// Branch `seat` on `provider`, its own model name, priced unless `local`.
pub fn branch_of(seat: &str, provider: Arc<dyn LlmProvider>, local: bool) -> StepPlan {
    let b = StepPlan {
        model: format!("model-of-{seat}"),
        ..branch(seat, provider)
    };
    if local { b } else { cloudy(b) }
}

/// The sending plan: `first`, `spread` over `seats` of [`SEATS`] (the
/// models in order, the first local), the fan-in `gather` and `gather`'s
/// output handed into [`RECV_WF`]. A branch given `None` fails. With
/// `poison`, `first` reads an untrusted plan input.
pub fn sending(
    models: Vec<Option<Arc<dyn LlmProvider>>>,
    poison: bool,
    gather_says: &str,
) -> RunPlan {
    let seats: Vec<&str> = SEATS[..models.len()].to_vec();
    let need = models.iter().filter(|m| m.is_some()).count().max(1) as u32;
    let branches: Vec<StepPlan> = models
        .into_iter()
        .zip(&seats)
        .enumerate()
        .map(|(i, (m, seat))| {
            let m: Arc<dyn LlmProvider> = m.unwrap_or_else(|| fails() as Arc<dyn LlmProvider>);
            branch_of(seat, m, i == 0)
        })
        .collect();
    let join = join_of(
        &seats,
        am_engine::run::JoinWait::All,
        need,
        am_engine::run::BranchFailure::Continue,
    );
    let mut p = fan_plan(branches, 4, Some((join, cloudy(fan_in(paid(gather_says))))));
    if poison {
        p.steps[0] = poisoned(p.steps[0].clone());
    }
    p.money = eur();
    p.hand_offs = vec![into_workflow(FAN_IN, HandOffPayload::Output)];
    p
}

/// The receiving plan: [`TAKE`] writes [`DOCUMENT`].
pub fn receiving_plan() -> RunPlan {
    RunPlan {
        money: eur(),
        ..receiving(vec![documenting(
            cloudy(step(TAKE, paid("The report body."))),
            DOCUMENT,
        )])
    }
}

/// The two runs of one chain.
pub struct Chain {
    pub sent: RunOutcome,
    pub taken: RunOutcome,
    /// The id of the document version the receiving run wrote.
    pub version: String,
}

/// Runs the sending plan, then the receiving run it queued.
pub async fn chain_of(p: &Project, sender: &RunPlan) -> Chain {
    let sent = drive(&p.store, sender).await;
    let taken = start_receiver(&p.store, &receiving_plan())
        .await
        .expect("the hand-off queued a receiving run");
    assert_eq!(taken.status, "succeeded", "{taken:?}");
    let version = versions(&p.db)
        .into_iter()
        .find(|v| v.run_id == taken.run_id)
        .expect("the receiving run wrote a version")
        .id;
    Chain {
        sent,
        taken,
        version,
    }
}

/// The three-branch chain, every branch answering, nothing poisoned.
pub async fn full_chain(p: &Project) -> Chain {
    let models: Vec<Option<Arc<dyn LlmProvider>>> = SEATS
        .iter()
        .map(|s| Some(paid(&says(s)) as Arc<dyn LlmProvider>))
        .collect();
    chain_of(p, &sending(models, false, GATHERED)).await
}

/// The lineage of `id` as a fresh read-only connection sees it.
pub fn lineage(db: &Path, id: &str) -> Lineage {
    let reader = Reader::open(db).unwrap();
    lineage_of(&reader, id).unwrap_or_else(|e| panic!("lineage of {id}: {e}"))
}

/// The `(step key, branch)` of each node, in order.
pub fn shape_of(l: &Lineage) -> Vec<(String, Option<String>)> {
    l.nodes
        .iter()
        .map(|n| (n.step_key.clone(), n.branch.clone()))
        .collect()
}

/// The node of step `key` (and branch `seat`).
pub fn node_of<'a>(l: &'a Lineage, key: &str, branch: Option<&str>) -> &'a Node {
    l.nodes
        .iter()
        .find(|n| n.step_key == key && n.branch.as_deref() == branch)
        .unwrap_or_else(|| panic!("no node {key}/{branch:?}: {:#?}", shape_of(l)))
}

/// Every node and input of `l` equals the journal (the ticket's property):
/// a node is a step run row with the same key, attempt, status, taint and
/// branch; its inputs are the step run's `step_inputs` (and `review_inputs`)
/// in order with the same kind, label and taint; its tokens and settled
/// cost are its calls' and ledger rows'; a removed node has no row. When
/// `whole`, the nodes are exactly the step runs of `runs`.
pub fn equals_journal(db: &Path, l: &Lineage, runs: &[&str], whole: bool) {
    let j = journal(db);
    let mut seen = BTreeSet::new();
    for n in &l.nodes {
        assert!(seen.insert(n.id.clone()), "node {} listed twice", n.id);
        let row = j.steps.iter().find(|s| s.id == n.id);
        if n.removed {
            assert!(row.is_none(), "{} is removed but a row exists", n.id);
            continue;
        }
        let row = row.unwrap_or_else(|| panic!("node {} has no journal row", n.id));
        assert_eq!(n.step_key, row.step_key);
        assert_eq!(n.attempt, row.attempt);
        assert_eq!(n.status, row.status);
        assert_eq!(n.taint, row.taint == Taint::Tainted, "{}", n.id);
        assert_eq!(n.branch, row.branch_key);
        let want: Vec<(String, String, bool)> = j.inputs[&n.id]
            .iter()
            .map(|i| (i.kind.clone(), i.label.clone(), i.taint == Taint::Tainted))
            .collect();
        let got: Vec<(String, String, bool)> = n
            .inputs
            .iter()
            .map(|i| (i.kind.clone(), i.label.clone(), i.taint))
            .collect();
        assert_eq!(got, want, "the inputs of {}", n.id);
        let calls: Vec<_> = j.calls.iter().filter(|c| c.step_run_id == n.id).collect();
        assert_eq!(
            n.input_tokens,
            calls.iter().filter_map(|c| c.input_tokens).sum::<i64>(),
            "{}",
            n.id
        );
        assert_eq!(
            n.output_tokens,
            calls.iter().filter_map(|c| c.output_tokens).sum::<i64>(),
            "{}",
            n.id
        );
        let cost: i64 = j
            .ledger
            .iter()
            .filter(|r| r.step_run_id == n.id)
            .filter_map(|r| r.settled_micro_usd)
            .sum();
        assert_eq!(n.cost_micro_usd, cost, "the cost of {}", n.id);
    }
    if whole {
        let mut want = BTreeSet::new();
        for r in runs {
            let reader = Reader::open(db).unwrap();
            for s in reader.steps(r).unwrap() {
                want.insert(s.id);
            }
        }
        assert_eq!(
            seen, want,
            "the nodes are exactly the step runs of the runs"
        );
    }
}

/// The sum of the settled ledger of `runs`, in USD micro-units.
pub fn ledger_sum(db: &Path, runs: &[&str]) -> i64 {
    let reader = Reader::open(db).unwrap();
    runs.iter()
        .flat_map(|r| reader.ledger_for_run(r).unwrap())
        .filter_map(|l| l.settled_micro_usd)
        .sum()
}

/// The sum of the settled ledger of `runs`, in company micro-units.
pub fn ledger_company_sum(db: &Path, runs: &[&str]) -> i64 {
    let reader = Reader::open(db).unwrap();
    runs.iter()
        .flat_map(|r| reader.ledger_for_run(r).unwrap())
        .filter_map(|l| l.settled_micro_company)
        .sum()
}
