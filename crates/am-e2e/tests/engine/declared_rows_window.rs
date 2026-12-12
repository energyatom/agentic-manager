//! Epic 4 story 21, matrix row 8 (AD-27, AD-36 *Declared-table rows*;
//! story 3.10's overflow Question): a step's declared-table rows fit the
//! 1 MiB bound but not its model's window. AD-27's window check still
//! applies to them: the step waits with story 3.10's Question, its model is
//! never called, and nothing is cut; once the owner picks the fallback, the
//! fallback's request holds every row whole, each in its own fence.
//!
//! FakeLlm and a fake `ContextWindows` (the pattern of
//! `context_overflow.rs`); no network. Written before the declared-table
//! read exists.
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use am_domain::local::{ContextWindows, KnownWindow, WindowRead, WindowSource};
use am_domain::money::CallPrice;
use am_domain::{BoxFuture, HumanActor, InboxKind, Part, QuestionChoice, REVIEWER_HAT, Taint};
use am_engine::run::{Limits, ModelLink, RunPlan, StepPlan, continue_run, run_plan};
use am_testkit::{FakeLlm, ScriptedTurn};
use serde_json::json;
use support::*;
use tokio_util::sync::CancellationToken;

const FALLBACK_MODEL: &str = "fallback-1";

/// Windows by model id.
#[derive(Default)]
struct Windows(Mutex<BTreeMap<String, WindowRead>>);

impl ContextWindows for Windows {
    fn window(&self, _account: String, model: String) -> BoxFuture<WindowRead> {
        let read = self
            .0
            .lock()
            .unwrap()
            .get(&model)
            .cloned()
            .unwrap_or(WindowRead::NotChecked);
        Box::pin(async move { read })
    }
}

fn loaded(tokens: u32) -> WindowRead {
    WindowRead::Known(KnownWindow {
        tokens,
        source: WindowSource::Loaded,
        warning: None,
        thinks: false,
    })
}

/// Row `n`'s title: its canary, then about 14,000 characters of words.
fn long_title(n: usize) -> String {
    let mut text = format!("canary-window-row-{n}-7d3e");
    while text.len() < 14_000 {
        text.push_str(" lorem ipsum");
    }
    text
}

/// Three rows of `entries`, about 42 KB of text in all (far under 1 MiB,
/// far over an 8,192-token window), written by a clean run on an empty
/// table.
async fn three_long_rows(p: &Project) {
    let mut turns: Vec<ScriptedTurn> = (0..3)
        .map(|n| {
            ScriptedTurn::text("recording").tool_call(
                "table_write",
                &insert(json!({ "ref": format!("r-{n}"), "title": long_title(n) })).to_string(),
            )
        })
        .collect();
    turns.push(ScriptedTurn::text("recorded"));
    let fill = StepPlan {
        limits: Limits {
            iterations: 6,
            tool_calls: 6,
            ..Limits::default()
        },
        ..writing(step("fill", Arc::new(FakeLlm::new(turns))))
    };
    let outcome = run_plan(
        &p.store,
        owner(),
        "manual",
        &plan(vec![fill]),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(rows_of(&p.db, TABLE).len(), 3);
}

/// Row 8: the rows fit 1 MiB but not link 0's 8,192-token window: the step
/// waits with one Question and no call; nothing is cut. Answered "use the
/// fallback", the fallback's request holds each row whole in its own fence
/// and the attempt (tainted by the rows) succeeds.
#[tokio::test]
async fn declared_rows_past_the_window_wait_with_the_overflow_question() {
    let p = project();
    three_long_rows(&p).await;
    let zero = texts(&["link 0 must never be called"]);
    let one = texts(&["read on the fallback"]);
    let mut read = writing(step("read", zero.clone()));
    read.display = "LM Studio › example-local".into();
    read.fallbacks = vec![ModelLink {
        account: "fake".into(),
        model: FALLBACK_MODEL.into(),
        display: "Ollama › fallback-1".into(),
        provider: one.clone(),
        price: CallPrice::local(),
    }];
    let windows = Windows::default();
    windows
        .0
        .lock()
        .unwrap()
        .insert("example-local".into(), loaded(8192));
    windows
        .0
        .lock()
        .unwrap()
        .insert(FALLBACK_MODEL.into(), loaded(65536));
    let run = RunPlan {
        windows: Some(Arc::new(windows) as Arc<dyn ContextWindows>),
        ..plan(vec![read])
    };

    let waiting = run_plan(&p.store, owner(), "manual", &run, CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    assert_eq!(zero.calls(), 0, "no call on the window that is too small");
    let j = journal(&p.db);
    let questions: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Question)
        .collect();
    assert_eq!(questions.len(), 1, "{:#?}", j.items);
    for n in 0..3 {
        let canary = format!("canary-window-row-{n}-7d3e");
        assert!(!questions[0].title.contains(&canary));
        assert!(!questions[0].body.words().contains(&canary));
    }
    let attempt = j.attempt("read", 1);
    assert_eq!(
        j.inputs_of(&attempt.id)
            .iter()
            .filter(|i| i.kind == "row")
            .count(),
        3,
        "the rows were read at the start"
    );

    p.store
        .writer()
        .answer_question(
            HumanActor::new("owner", REVIEWER_HAT),
            waiting.item.as_deref().unwrap(),
            QuestionChoice::UseFallback,
            None,
        )
        .unwrap();
    let outcome = continue_run(&p.store, &waiting.run_id, &run, CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(zero.calls(), 0);
    let request = &one.requests()[0];
    for (n, row) in rows_of(&p.db, TABLE).iter().enumerate() {
        let label = format!("row:{TABLE}/{}@{}", row.row_id, row.version);
        let text = fenced(&user_parts(request), &label);
        assert!(
            text.contains(&long_title(n)),
            "row {n} whole, nothing cut ({} of {} bytes)",
            text.len(),
            long_title(n).len()
        );
        let canary = format!("canary-window-row-{n}-7d3e");
        for carrier in carriers(request, &canary) {
            assert!(
                matches!(&carrier, Part::Untrusted(d) if d.label() == label),
                "{carrier:?}"
            );
        }
    }
    assert_eq!(journal(&p.db).attempt("read", 1).taint, Taint::Tainted);
}
