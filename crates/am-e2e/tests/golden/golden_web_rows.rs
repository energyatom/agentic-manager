//! Story 12.1 (AD-10, AD-39, AD-41): rows a web Source loads into the
//! sample company's table stay untrusted across departments. The golden
//! flow's first step reads the table and hands its document to the other
//! department, whose branch steps are then tainted, with the row in their
//! lineage; with an empty table the first step stays clean.
//!
//! The Source is the sample's own drop Source, turned into an http-reader
//! in a temporary copy; its page is built here and served by the scripted
//! transport. FakeLlm only, no network. Every sample id is read from
//! `fixtures/`.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/mod.rs"]
mod rig;

#[path = "../engine/support/schedule.rs"]
mod schedule;

#[path = "../engine/support/trigger.rs"]
mod trigger;

#[path = "../trust/support/egress.rs"]
mod egress;

#[path = "../trust/support/extract.rs"]
mod extract;

#[path = "../trust/support/drop.rs"]
mod drop_rig;

#[path = "../trust/support/web.rs"]
mod web;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use am_domain::Taint;
use am_testkit::{FakeProjectIdentity, FakeTerminal};
use rig::*;
use web::{LIST, egress_over, html};

/// The sample's drop Source as an http-reader reading [`LIST`], and its
/// owner seat allowed that host.
fn read_from_the_web(root: &Path, source: &str, owner: &str) {
    let file = root.join(format!("sources/{source}.yaml"));
    let text = read(&file);
    let turned = text.replace(
        "type: local-repository\n",
        &format!("type: http-reader\nscope:\n  url: {LIST}\nterms_checked: 2026-12-01\n"),
    );
    assert_ne!(turned, text, "the sample's drop Source");
    std::fs::write(&file, turned).unwrap();
    let file = root.join(format!("seats/{owner}.md"));
    let text = read(&file);
    let allowed = text.replacen(
        "\nknowledge: []\n",
        "\nknowledge: []\nallowed_hosts:\n  - docs.example.org\n",
        1,
    );
    assert_ne!(allowed, text, "the owner seat's front matter");
    std::fs::write(&file, allowed).unwrap();
}

/// A page whose table has the Source's four columns and one row.
fn table_page(columns: &[String], cells: &[&str]) -> String {
    let row = |tag: &str, cells: Vec<String>| {
        let cells: String = cells
            .iter()
            .map(|c| format!("<{tag}>{c}</{tag}>"))
            .collect();
        format!("<tr>{cells}</tr>")
    };
    format!(
        "<!DOCTYPE html><title>Items</title><table>{}{}</table>",
        row("th", columns.to_vec()),
        row("td", cells.iter().map(|c| c.to_string()).collect())
    )
}

/// Runs the golden flow, its table loaded from the web first when
/// `load_first`.
async fn branch_taints(load_first: bool) -> Flow {
    let g = golden();
    let sample = trigger::sample_json();
    let named = |k: &str| trigger::s(&sample["drop_source"][k]);
    let (source, owner, table) = (named("id"), named("owner"), named("table"));
    let cli = support::cli();
    let root = cli.copy_from(&g.sample_dir());
    read_from_the_web(&root, &source, &owner);
    cli.open_confirmed(&root);
    let snapshot = load(&g);
    let real = flow_of(&g, &snapshot);

    if load_first {
        let columns: Vec<String> = snapshot.tables()[&table]
            .columns
            .iter()
            .map(|c| c.id.clone())
            .collect();
        let transport = egress::ScriptedTransport::new();
        transport.on(
            LIST,
            html(&table_page(
                &columns,
                &[
                    "item-9001",
                    "2026-12-28T08:00:00Z",
                    "Words from a page",
                    "new",
                ],
            )),
        );
        let argv: Vec<String> = [
            "load",
            source.as_str(),
            "--project",
            &root.to_string_lossy(),
        ]
        .iter()
        .map(|a| a.to_string())
        .collect();
        let ctx = am_app::sources::SourcesContext {
            places: cli.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            extract: Ok(drop_rig::isolated(&drop_rig::child())),
            egress: egress_over(&transport),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::sources(&argv, ctx, &mut out, &mut err).await;
        assert_eq!(
            code,
            0,
            "{}{}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&err)
        );
        let rows = support::rows_of(&cli.db(&root), &table);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].taint, Taint::Tainted);
    }

    let primaries: BTreeSet<(String, String)> =
        seats_with_models(&snapshot, &real).into_values().collect();
    let router = Router::recording(&snapshot, &g.scripts, false);
    let factory = Factory::new(router, primaries);
    let ran = run_flow(&cli, &root, &g.workflow, factory.providers(), g.clock()).await;
    let j = support::journal(&cli.db(&root));
    let fan_out = fan_out_step(&real).id;
    let reader = am_store::Reader::open(&cli.db(&root)).unwrap();
    let spread: Vec<Branch> = j
        .steps
        .iter()
        .filter(|s| s.step_key.starts_with(&fan_out))
        .map(|s| Branch {
            taint: s.taint,
            from_a_row: am_engine::lineage::lineage_of(&reader, &s.id)
                .unwrap()
                .to_json()
                .to_string()
                .contains(&format!("row:{table}/")),
        })
        .collect();
    assert!(!spread.is_empty(), "no branch ran: {}", ran.err);
    Flow {
        first: j.attempt(&real.steps[0].id, 1).taint,
        spread,
    }
}

/// What the flow's run journaled.
struct Flow {
    /// The taint of the step that reads the table and hands off.
    first: Taint,
    spread: Vec<Branch>,
}

#[derive(Debug, PartialEq)]
struct Branch {
    taint: Taint,
    /// Its lineage reaches a row of the table.
    from_a_row: bool,
}

#[tokio::test]
async fn a_web_row_carried_in_a_hand_off_taints_the_receiving_steps() {
    let loaded = branch_taints(true).await;
    assert_eq!(loaded.first, Taint::Tainted);
    for branch in &loaded.spread {
        assert_eq!(
            *branch,
            Branch {
                taint: Taint::Tainted,
                from_a_row: true
            }
        );
    }
    // The control: the row alone taints the step that hands off. (The
    // flow's own web search taints each branch either way, so a branch's
    // lineage is what tells the row's path.)
    let empty = branch_taints(false).await;
    assert_eq!(empty.first, Taint::Clean);
    assert!(empty.spread.iter().all(|b| !b.from_a_row));
}
