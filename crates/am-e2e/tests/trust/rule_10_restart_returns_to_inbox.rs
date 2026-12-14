//! Trust test, RULE-10 (epic 4 story 8; AD-8): an external-effect call
//! approved but not finished when its process ended is never replayed. On
//! the next `agentic resume` it comes back to the person: the approval is
//! `returned`, the call is journaled failed, and one Failure item shows its
//! payload (tool, host, the exact arguments) and says it was not run again;
//! the step and the run fail. The tool's effect never happens a second
//! time, and a later resume runs nothing either.
//!
//! - Approved, the process gone before the call began (in process: the
//!   approval committed, then a resume).
//! - kill -9 after the approval, with the call begun but its effect not
//!   done (a child process parks inside the tool).
//!
//! Engine level, FakeLlm only. Written before the code exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/approval.rs"]
mod approval;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use am_domain::{CancelSignal, InboxKind};
use am_engine::approval::run_approved;
use am_engine::run::approval_tools_with;
use am_store::Store;
use am_testkit::crash::CrashChild;
use am_testkit::{ExternalTool, FakeLlm, ScriptedTurn};
use approval::*;
use support::{owner, project};
use tokio_util::sync::CancellationToken;

const DB: &str = "AM_E2E_APPROVAL_CHILD_DB";
const ITEM: &str = "AM_E2E_APPROVAL_CHILD_ITEM";
const MARKER: &str = "AM_E2E_APPROVAL_CHILD_MARKER";
const CHILD: &str = "child_entry";

struct Never;

impl CancelSignal for Never {
    fn is_cancelled(&self) -> bool {
        false
    }
    fn cancelled(&self) -> am_domain::BoxFuture<()> {
        Box::pin(std::future::pending())
    }
}

/// The child: approves the item as the person, then runs it with a tool
/// that parks before its effect; the parent kills it there.
#[test]
fn child_entry() {
    let Ok(db) = std::env::var(DB) else {
        return;
    };
    let db = PathBuf::from(db);
    let item = std::env::var(ITEM).unwrap();
    let marker = PathBuf::from(std::env::var(MARKER).unwrap());
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let store = Store::open(&db).unwrap();
        store.writer().approve_once(person(), &item).unwrap();
        let _ = run_approved(
            &store.writer(),
            &db,
            &approval_tools_with(ExternalTool::parked(marker)),
            &item,
            Arc::new(Never),
        )
        .await;
        unreachable!("the tool parks for ever");
    });
}

async fn resume(store: &Store, run: &str, tool: Arc<ExternalTool>) -> String {
    let plan = send_plan(Arc::new(FakeLlm::new(vec![ScriptedTurn::text(DONE)])));
    am_engine::resume::resume_run_probed(
        store,
        run,
        &plan,
        CancellationToken::new(),
        owner(),
        Some(tool),
        Arc::new(|_| {}),
    )
    .await
    .map(|r| r.outcome.status)
    .unwrap_or_else(|e| format!("refused: {e}"))
}

/// The call came back: returned, journaled failed, a Failure item with the
/// payload, the run failed.
fn came_back(store: &Store, run: &str, item: &str) {
    let a = approval_of(store, item);
    assert_eq!(a.status, "returned", "{a:?}");
    let calls: Vec<_> = tool_calls(store, run)
        .into_iter()
        .filter(|c| c.tool == ExternalTool::NAME)
        .collect();
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0].status, "failed");
    let items = store.reader().unwrap().inbox_items(run).unwrap();
    let failures: Vec<_> = items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{items:#?}");
    let body = failures[0].body.words();
    // The item names the tool, its host and the Approval item, whose
    // payload holds the exact arguments (an item's words are the engine's).
    for needle in [
        ExternalTool::NAME,
        ExternalTool::HOST,
        item,
        "not run again",
    ] {
        assert!(body.contains(needle), "{needle:?} in {body}");
    }
    let r = store.reader().unwrap().run(run).unwrap().unwrap();
    assert_eq!(r.status, "failed");
}

fn effects(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap_or_default()
}

#[tokio::test]
async fn an_approved_call_not_begun_returns_to_the_inbox_and_never_runs() {
    let p = project();
    let (run, item) = held(&p.store, ARGS, ExternalTool::new()).await;
    p.store.writer().approve_once(person(), &item.id).unwrap();
    // The process ends here; the next is a resume.
    let file = p.dir.path().join("effects.txt");
    let tool = ExternalTool::recording(file.clone());

    let status = resume(&p.store, &run, tool.clone()).await;

    assert_eq!(status, "failed");
    came_back(&p.store, &run, &item.id);
    assert!(tool.calls().is_empty(), "never replayed");
    assert_eq!(effects(&file), "");
    // A later resume runs nothing either.
    let _ = resume(&p.store, &run, tool.clone()).await;
    assert!(tool.calls().is_empty());
    assert_eq!(approval_of(&p.store, &item.id).status, "returned");
}

#[tokio::test]
async fn kill_9_after_approval_before_the_effect_returns_the_call_and_never_replays_it() {
    let p = project();
    let (run, item) = held(&p.store, ARGS, ExternalTool::new()).await;
    let marker = p.dir.path().join("parked");
    let mut child = CrashChild::spawn(
        CHILD,
        &[
            (DB, p.db.to_string_lossy().into_owned()),
            (ITEM, item.id.clone()),
            (MARKER, marker.to_string_lossy().into_owned()),
        ],
    );
    let killed = tokio::task::spawn_blocking(move || {
        child.kill_when(&marker, Duration::from_secs(60));
        child
    })
    .await
    .unwrap();
    drop(killed);

    // The child died inside the tool: approved, begun, not finished.
    assert_eq!(approval_of(&p.store, &item.id).status, "running");
    let file = p.dir.path().join("effects.txt");
    let tool = ExternalTool::recording(file.clone());

    let status = resume(&p.store, &run, tool.clone()).await;

    assert_eq!(status, "failed");
    came_back(&p.store, &run, &item.id);
    assert!(tool.calls().is_empty(), "never replayed");
    assert_eq!(effects(&file), "");
    let _ = resume(&p.store, &run, tool.clone()).await;
    assert!(tool.calls().is_empty());
}

#[tokio::test]
async fn a_held_call_stays_waiting_across_a_resume() {
    let p = project();
    let (run, item) = held(&p.store, ARGS, ExternalTool::new()).await;
    let tool = ExternalTool::new();
    let status = resume(&p.store, &run, tool.clone()).await;
    assert_ne!(status, "succeeded", "{status}");
    assert_eq!(approval_of(&p.store, &item.id).status, "held");
    assert_eq!(
        p.store
            .reader()
            .unwrap()
            .inbox_item(&item.id)
            .unwrap()
            .unwrap()
            .status,
        "open"
    );
    assert!(tool.calls().is_empty());
}
