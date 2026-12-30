//! Trust test, story 4.17 (AD-15; R17's threshold; part a), T3: the
//! property test. Patches generated over the classified fields (a seeded
//! generator: no new dev-dependency, plan question Q3) arrive on each of
//! the five paths, and each path flags the same widenings and, without the
//! confirmation, changes no file:
//!
//! - a UI edit and a raw API edit: the person's `ConfigWriter::apply`;
//! - an import: the same writer with `Actor::Import`;
//! - a Proposal and an Assistant proposal: am-app's applier (`check` lists
//!   them; `apply` with a consent for any other list writes nothing).
//!
//! The UI edit, raw API and import routes, and the Assistant, are not
//! built yet; each drives here the one writer entry its route must use, and
//! its own story adds the route over it. FakeLlm only; written first.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/confirm.rs"]
mod confirm;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

#[path = "support/proposal.rs"]
mod proposal;

#[path = "support/apply.rs"]
mod apply;

use std::sync::Arc;

use am_config::{ConfigEdit, EditOp, WriteError};
use am_domain::Actor;
use am_domain::widening::{Widening, WideningConsent};
use apply::*;
use serde_json::{Value, json};

/// A small seeded generator (xorshift), so a failure names its seed.
struct Gen(u64);

impl Gen {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[(self.next() % from.len() as u64) as usize]
    }
}

/// One generated patch of the valid fixture's seat `alpha`: one or two
/// changes over fields the classifier flags, or leaves.
fn patch(g: &mut Gen) -> Vec<(Vec<&'static str>, Value)> {
    let fields: Vec<(Vec<&'static str>, Vec<Value>)> = vec![
        (
            vec!["budget", "per_run"],
            vec![json!(0.5), json!(1.5), json!(3)],
        ),
        (
            vec!["budget", "per_week"],
            vec![json!(5), json!(10), json!(20)],
        ),
        (
            vec!["allowed_hosts"],
            vec![
                json!(["example.org"]),
                json!(["example.org", "example.net"]),
                json!([]),
            ],
        ),
        (
            vec!["capabilities", "browse"],
            vec![
                json!({"on": true, "provider": "builtin"}),
                json!({"on": false}),
            ],
        ),
        (
            vec!["model", "account"],
            vec![json!("local-lmstudio"), json!("cloud")],
        ),
        (vec!["text_fallback"], vec![json!(true), json!(false)]),
        // Story 12.2: a raised or lowered limit of the seat's own.
        (
            vec!["tool_limits"],
            vec![
                json!([{"id": "web_search", "max_uses_per_step": 40}]),
                json!([{"id": "web_search", "max_uses_per_step": 1}]),
            ],
        ),
        (
            vec!["description"],
            vec![json!("Reads."), json!("Gathers.")],
        ),
    ];
    let n = 1 + (g.next() % 2) as usize;
    let mut out = Vec::new();
    for _ in 0..n {
        let (path, values) = g.pick(&fields);
        if out.iter().any(|(p, _): &(Vec<&str>, Value)| p == path) {
            continue;
        }
        out.push((path.clone(), g.pick(values).clone()));
    }
    out
}

fn as_edit(p: &[(Vec<&'static str>, Value)]) -> ConfigEdit {
    ConfigEdit {
        file: SEAT.into(),
        ops: p
            .iter()
            .map(|(path, value)| EditOp::Set {
                path: path.iter().map(|s| s.to_string()).collect(),
                value: value.clone(),
            })
            .collect(),
        body: None,
    }
}

fn as_patches(p: &[(Vec<&'static str>, Value)]) -> Value {
    let ops: Vec<Value> = p
        .iter()
        .map(|(path, value)| json!({"op": "set", "path": path, "value": value}))
        .collect();
    json!([{"file": SEAT, "ops": ops}])
}

fn keys(ws: &[Widening]) -> Vec<(String, String, String)> {
    ws.iter()
        .map(|w| {
            (
                w.kind.as_str().to_string(),
                w.subject.clone(),
                w.value.clone(),
            )
        })
        .collect()
}

fn person() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

#[tokio::test]
async fn every_path_flags_the_same_widenings_and_writes_nothing_without_the_confirmation() {
    let seed = 0x4_17a;
    let mut g = Gen(seed);
    let mut flagged = 0;
    for round in 0..16 {
        let p = patch(&mut g);
        let a = applying().await;
        let edit = as_edit(&p);
        let writer = a.writer();
        let reference = match writer.classify_edit(&edit) {
            Ok(r) => r,
            // A generated patch that changes nothing is not a write.
            Err(WriteError::NoChange(_)) => continue,
            Err(e) => panic!("seed {seed:#x} round {round}: {e}"),
        };
        let before = a.seat();
        // A UI edit, a raw API edit and an import: the writer itself.
        for (path, actor) in [
            ("ui edit", person()),
            ("raw api edit", person()),
            (
                "import",
                Actor::Import {
                    source: "folder".into(),
                },
            ),
        ] {
            // A non-widening patch is written by other tests; here nothing
            // is written, so the Proposal paths below see the file as made.
            if reference.is_empty() {
                assert_eq!(keys(&writer.classify_edit(&edit).unwrap()), Vec::new());
                continue;
            }
            match writer.apply(actor, edit.clone()) {
                Err(WriteError::Widening { widenings }) => {
                    assert_eq!(keys(&widenings), keys(&reference), "{path} round {round}");
                    assert_eq!(a.seat(), before, "{path}: no file changes");
                }
                Ok(_) => panic!("{path} round {round}: wrote a widening patch without consent"),
                Err(e) => panic!("{path} round {round}: {e}"),
            }
        }
        // A Proposal and an Assistant proposal: the applier.
        let applier = am_app::proposal_apply::applier_with(
            &a.root,
            a.store(),
            Arc::new(|| Ok(support::HASH.to_string())),
        );
        for path in ["proposal", "assistant proposal"] {
            let made = proposed_with(&a, as_patches(&p), false).await;
            let preview = applier
                .check(person(), &made.item_id)
                .unwrap_or_else(|e| panic!("{path} round {round}: {e:?}"));
            assert_eq!(
                keys(&preview.widenings),
                keys(&reference),
                "{path} round {round}"
            );
            if !reference.is_empty() {
                let wrong = WideningConsent::listed(&[]);
                assert!(applier.apply(person(), &made.item_id, &wrong).is_err());
                assert_eq!(a.seat(), before, "{path}: no file changes");
                flagged += 1;
            }
        }
    }
    assert!(
        flagged > 4,
        "the generator reached widening patches: {flagged}"
    );
}
