//! Trust test, story 4.17b (AD-15; owner Q18, DR-378): a price added for a
//! model that had none and a rate added for the company currency that had
//! none are widening on each of the five paths. As part a's T3
//! (`widening_paths.rs`):
//!
//! - a UI edit and a raw API edit: the person's `ConfigWriter::apply`;
//! - an import: the same writer with `Actor::Import`;
//! - a Proposal and an Assistant proposal: am-app's applier (`check` lists
//!   them; `apply` with a consent for any other list writes nothing; with
//!   the list it showed it applies, auditing each widening).
//!
//! Each path lists the same widenings and, without the confirmation,
//! changes no file. FakeLlm only; written before the classifier changes.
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

const PRICES: &str = "models/prices.yaml";

fn person() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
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

/// The `config.widened` audit rows: (target, kind, file).
fn widened(a: &Applying) -> Vec<(String, String, String)> {
    let c = rusqlite::Connection::open(a.db()).unwrap();
    let mut st = c
        .prepare("SELECT target, args FROM audit_log WHERE action = 'config.widened' ORDER BY seq")
        .unwrap();
    st.query_map([], |r| {
        let target: String = r.get(0)?;
        let args: String = r.get(1)?;
        Ok((target, args))
    })
    .unwrap()
    .map(|row| {
        let (target, args) = row.unwrap();
        let args: Value = serde_json::from_str(&args).unwrap();
        (
            target,
            args["kind"].as_str().unwrap_or_default().to_string(),
            args["file"].as_str().unwrap_or_default().to_string(),
        )
    })
    .collect()
}

fn prices(a: &Applying) -> Vec<u8> {
    std::fs::read(a.root.join(PRICES)).unwrap()
}

/// One change of `models/prices.yaml`: (path, value).
struct Change {
    kind: &'static str,
    subject: &'static str,
    path: Vec<&'static str>,
    value: Value,
}

fn price_added() -> Change {
    Change {
        kind: "price_added",
        subject: "anthropic/example-new",
        path: vec!["models", "1"],
        value: json!({
            "provider": "anthropic",
            "model": "example-new",
            "input_usd_per_mtok": 4.25,
            "output_usd_per_mtok": 17.5
        }),
    }
}

/// The `valid` fixture's company currency is EUR, with no rate.
fn rate_added() -> Change {
    Change {
        kind: "rate_added",
        subject: "EUR",
        path: vec!["rates"],
        value: json!([{"currency": "EUR", "per_usd": 0.92}]),
    }
}

fn as_edit(c: &Change) -> ConfigEdit {
    ConfigEdit {
        file: PRICES.into(),
        ops: vec![EditOp::Set {
            path: c.path.iter().map(|s| s.to_string()).collect(),
            value: c.value.clone(),
        }],
        body: None,
    }
}

fn as_patches(c: &Change) -> Value {
    json!([{"file": PRICES, "ops": [
        {"op": "set", "path": c.path, "value": c.value}
    ]}])
}

async fn every_path_lists_it_and_writes_nothing_without_the_confirmation(c: Change) {
    let a = applying().await;
    let writer = a.writer();
    let edit = as_edit(&c);
    let reference = writer.classify_edit(&edit).unwrap();
    assert!(
        reference
            .iter()
            .any(|w| w.kind.as_str() == c.kind && w.subject == c.subject),
        "{} on {}: {:?}",
        c.kind,
        c.subject,
        keys(&reference)
    );
    let before = prices(&a);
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
        match writer.apply(actor, edit.clone()) {
            Err(WriteError::Widening { widenings }) => {
                assert_eq!(keys(&widenings), keys(&reference), "{} {path}", c.kind);
                assert_eq!(prices(&a), before, "{} {path}: no file changes", c.kind);
            }
            Ok(_) => panic!("{} {path}: wrote a widening change without consent", c.kind),
            Err(e) => panic!("{} {path}: {e}", c.kind),
        }
    }
    // A Proposal and an Assistant proposal: the applier.
    let applier = am_app::proposal_apply::applier_with(
        &a.root,
        a.store(),
        Arc::new(|| Ok(support::HASH.to_string())),
    );
    for path in ["proposal", "assistant proposal"] {
        let made = proposed_with(&a, as_patches(&c), false).await;
        let preview = applier
            .check(person(), &made.item_id)
            .unwrap_or_else(|e| panic!("{} {path}: {e:?}", c.kind));
        assert_eq!(
            keys(&preview.widenings),
            keys(&reference),
            "{} {path}",
            c.kind
        );
        let wrong = WideningConsent::listed(&[]);
        assert!(
            applier.apply(person(), &made.item_id, &wrong).is_err(),
            "{} {path}: applied with a consent for no widening",
            c.kind
        );
        assert_eq!(prices(&a), before, "{} {path}: no file changes", c.kind);
        assert!(widened(&a).is_empty(), "{} {path}: nothing audited", c.kind);
        // The last one applies with the list it showed.
        if path == "assistant proposal" {
            let shown = WideningConsent::listed(&preview.widenings);
            applier
                .apply(person(), &made.item_id, &shown)
                .unwrap_or_else(|e| panic!("{} {path}: {e:?}", c.kind));
            assert_ne!(prices(&a), before, "{} {path}: applied", c.kind);
            let rows = widened(&a);
            assert!(
                rows.contains(&(
                    c.subject.to_string(),
                    c.kind.to_string(),
                    PRICES.to_string()
                )),
                "{} {path}: audited once: {rows:?}",
                c.kind
            );
            assert_eq!(rows.len(), reference.len(), "{} {path}: {rows:?}", c.kind);
        }
    }
}

#[tokio::test]
async fn a_price_added_is_flagged_alike_on_every_path() {
    every_path_lists_it_and_writes_nothing_without_the_confirmation(price_added()).await;
}

#[tokio::test]
async fn a_company_currency_rate_added_is_flagged_alike_on_every_path() {
    every_path_lists_it_and_writes_nothing_without_the_confirmation(rate_added()).await;
}
