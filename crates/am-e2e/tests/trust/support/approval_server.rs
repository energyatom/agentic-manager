//! Story 4.8's server rig: 3.2's rig (`crate::server`) on an open project
//! whose writer the server holds, with the pin check of story 3.4
//! (`crate::inbox`) and the test runner the server runs an approved call
//! with (`AppStateBuilder::approval_tools`, given
//! `am_engine::run::approval_tools_with`, the test-only seam). Needs
//! `crate::approval` and `crate::support` too.
#![allow(dead_code)]

use std::sync::Arc;

use am_domain::{Clock, RuntimeLayout};
use am_engine::approval::ApprovalTools;
use am_engine::scheduler::UnsavedStop;
use am_server::{AppState, FixtureRoute, PinCheck, bind, router_with_fixture, serve_router};
use am_store::{InboxItemRow, Store};
use am_testkit::{ExternalTool, FakeClock};

use crate::approval::{ARGS, held};
use crate::inbox::{FakePin, PINNED};
use crate::server::{Rig, T0, private_dir};

/// The rig and the external tool its server runs approved calls with.
pub async fn with_tool() -> (Rig, Arc<ExternalTool>) {
    let tool = ExternalTool::new();
    let rig = with(am_engine::run::approval_tools_with(tool.clone()), PINNED).await;
    (rig, tool)
}

/// Review round 1: the rig with `tools` as the server's approving tools and
/// a pin check that finds `pinned`.
pub async fn with(tools: ApprovalTools, pinned: &str) -> Rig {
    with_hold(tools, FakePin::new(pinned), UnsavedStop::default()).await
}

/// Story 12.40: the rig whose server holds after a stop that could not be
/// saved once `unsaved` does.
pub async fn with_hold(tools: ApprovalTools, pin: Arc<dyn PinCheck>, unsaved: UnsavedStop) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let rt = dir.path().join("rt");
    private_dir(&rt);
    let layout = RuntimeLayout::at(rt);
    let store = Store::open(&layout.state_db()).unwrap();
    serving(dir, layout, store, tools, pin, unsaved).await
}

/// Story 12.40: another server on `rig`'s project, as after a restart: the
/// store is the same, and what the first held only in memory is gone.
pub async fn restarted(rig: Rig, tools: ApprovalTools) -> Rig {
    let (store, layout) = (rig.store.unwrap(), rig.runtime.unwrap());
    let pin = FakePin::new(PINNED);
    serving(rig.dir, layout, store, tools, pin, UnsavedStop::default()).await
}

async fn serving(
    dir: tempfile::TempDir,
    layout: RuntimeLayout,
    store: Store,
    tools: ApprovalTools,
    pin: Arc<dyn PinCheck>,
    unsaved: UnsavedStop,
) -> Rig {
    let clock = FakeClock::at(T0);
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .clock(clock.clone() as Arc<dyn Clock>)
        .project_db(layout.state_db())
        .project_writer(store.writer())
        .pin_check(pin)
        .approval_tools(tools)
        .unsaved_stop(unsaved)
        .build();
    let fixture = FixtureRoute::new();
    let router = router_with_fixture(state.clone(), fixture.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    Rig {
        state,
        port,
        clock,
        fixture,
        store: Some(store),
        runtime: Some(layout),
        dir,
    }
}

/// A run on the rig's project held at its external call (made with a tool
/// of its own, which never runs): the run and its Approval item.
pub async fn held_on(rig: &Rig) -> (String, InboxItemRow) {
    held(rig.store.as_ref().unwrap(), ARGS, ExternalTool::new()).await
}

pub const APPROVE: &str = r#"{"decision":"approve_once"}"#;
pub const DENY: &str = r#"{"decision":"deny"}"#;

pub fn approve_with(token: &str) -> String {
    serde_json::json!({"decision": "approve_once", "confirmToken": token}).to_string()
}
