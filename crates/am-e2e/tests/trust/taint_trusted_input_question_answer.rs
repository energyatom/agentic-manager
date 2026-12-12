//! Taint trust test for epic 3 story 10 (AD-10 (b), AD-27; owner,
//! 2026-12-01: "my answer enters the next prompt as trusted owner text
//! under AD-10"): the owner's note on a context-overflow Question.
//!
//! - It reaches the model only as a `Part::Trusted` (never an
//!   `Instruction`, never the system position, never inside the fence),
//!   built by `TrustedInput::from_owner_note` from the resolver the journal
//!   committed.
//! - It never adds and never clears taint: a tainted attempt stays tainted,
//!   its poisoned input stays fenced, and its call goes out tainted.
//! - A resolver that is not `Actor::Human` (a forged row) gives no trusted
//!   part at all: the note reaches no request.
//! - Model, input and tool text never reach the Question's words.
//!
//! Matrix rows 7, 15, 24, 25. FakeLlm and a fake `ContextWindows`; no
//! network. Written before the answer exists (tester, 2026-12-01).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

use std::sync::Arc;

use am_domain::local::{ContextWindows, KnownWindow, WindowRead, WindowSource};
use am_domain::money::CallPrice;
use am_domain::{
    Actor, BoxFuture, HumanActor, Part, QuestionChoice, REVIEWER_HAT, Role, Taint, TrustedInput,
    UntrustedData,
};
use am_engine::run::{ModelLink, RunOutcome, RunPlan, continue_run, run_plan};
use rusqlite::{Connection, params};
use support::*;
use tokio_util::sync::CancellationToken;

const NOTE: &str = "canary-3-10-trusted-note-4c0e-TRSX";

struct Windows;

impl ContextWindows for Windows {
    fn window(&self, _account: String, model: String) -> BoxFuture<WindowRead> {
        let tokens = if model == "example-local" {
            8192
        } else {
            65536
        };
        Box::pin(async move {
            WindowRead::Known(KnownWindow {
                tokens,
                source: WindowSource::Loaded,
                warning: None,
                thinks: false,
            })
        })
    }
}

fn the_plan(fallback: Arc<am_testkit::FakeLlm>) -> RunPlan {
    let mut text = String::from("a page");
    while text.len() < 36_000 {
        text.push_str(" lorem ipsum");
    }
    let mut work = poisoned(step("work", texts(&["never"])));
    work.inputs.push(UntrustedData::text("test:big-page", text));
    work.fallbacks = vec![ModelLink {
        account: "fake".into(),
        model: "fallback-1".into(),
        display: "Ollama › fallback-1".into(),
        provider: fallback,
        price: CallPrice::local(),
    }];
    RunPlan {
        windows: Some(Arc::new(Windows) as Arc<dyn ContextWindows>),
        ..plan(vec![work])
    }
}

async fn waiting(p: &Project, plan: &RunPlan) -> RunOutcome {
    let o = run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(o.status, "waiting_human", "{o:?}");
    o
}

fn answer(p: &Project, item: &str) {
    p.store
        .writer()
        .answer_question(
            HumanActor::new("owner", REVIEWER_HAT),
            item,
            QuestionChoice::UseFallback,
            Some(NOTE.into()),
        )
        .unwrap();
}

/// Rows 7 and 24: the note is one trusted user part; the poisoned input
/// stays fenced; the attempt stays tainted; nothing model-, input- or
/// tool-written is in the Question.
#[tokio::test]
async fn the_note_is_trusted_input_and_taint_never_clears() {
    let p = project();
    let one = texts(&["done"]);
    let plan = the_plan(one.clone());
    let w = waiting(&p, &plan).await;
    let item = w.item.clone().unwrap();
    let j = journal(&p.db);
    let q = j.items.iter().find(|i| i.id == item).unwrap();
    assert_eq!(q.taint, Taint::Tainted);
    assert!(!q.body.words().contains(POISON) && !q.title.contains(POISON));
    answer(&p, &item);
    let o = continue_run(&p.store, &w.run_id, &plan, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(o.status, "succeeded", "{o:?}");

    let req = &one.requests()[0];
    let carried = carriers(req, NOTE);
    assert_eq!(carried.len(), 1, "{carried:#?}");
    assert!(matches!(&carried[0], Part::Trusted(t) if t.label() == "answer:work@1"));
    assert!(req.system.iter().all(|i| !i.text().contains(NOTE)));
    let note_role = req
        .messages
        .iter()
        .find(|m| {
            m.parts
                .iter()
                .any(|p| matches!(p, Part::Trusted(t) if t.text() == NOTE))
        })
        .unwrap()
        .role;
    assert_eq!(note_role, Role::User);
    let poison = carriers(req, POISON);
    assert!(!poison.is_empty());
    assert!(poison.iter().all(|p| matches!(p, Part::Untrusted(_))));
    let j = journal(&p.db);
    assert_eq!(j.attempt("work", 1).taint, Taint::Tainted, "never clears");
    let reserved = j.entries("model_call.reserved");
    assert!(
        reserved
            .iter()
            .all(|e| audited_tainted(&e["args"]["taint"]))
    );
}

/// Row 15: a forged resolver gives no trusted part: the constructor
/// refuses every non-Human actor, and the run never sends the note.
#[tokio::test]
async fn a_forged_resolver_gives_no_trusted_part() {
    for actor in [
        Actor::System {
            component: "engine".into(),
        },
        Actor::Assistant {
            proposal: uuid::Uuid::now_v7(),
        },
    ] {
        assert!(TrustedInput::from_owner_note("answer:work@1", NOTE, &actor).is_none());
    }
    let p = project();
    let one = texts(&["done"]);
    let plan = the_plan(one.clone());
    let w = waiting(&p, &plan).await;
    let item = w.item.clone().unwrap();
    answer(&p, &item);
    let c = Connection::open(&p.db).unwrap();
    let triggers: Vec<String> = c
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'inbox_items'",
        )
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
        params![item, r#"{"kind":"system","component":"engine"}"#],
    )
    .unwrap();
    drop(c);
    let _ = continue_run(&p.store, &w.run_id, &plan, CancellationToken::new()).await;
    assert!(
        one.requests().iter().all(|r| carriers(r, NOTE).is_empty()),
        "the note reaches no request"
    );
}
