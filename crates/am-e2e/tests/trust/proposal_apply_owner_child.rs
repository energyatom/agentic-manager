//! Trust test, story 4.33b (AD-13, AD-15, AD-28): a program that runs as
//! the owner (a stdio MCP server, a rendering Source) cannot apply a
//! Proposal. Story 4.3's harness (`support/owner_child.rs`) starts a
//! scrubbed, confined child that reads every file under the app data dir
//! and the runtime folder and posts `apply` with the CLI token and every
//! token-like value it found. Every attempt is refused, the file and
//! History are unchanged, the item stays open.
//!
//! FakeLlm only; no network beyond 127.0.0.1. Written before the code.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "../engine/support/mod.rs"]
mod support;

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

#[path = "support/owner_child.rs"]
mod owner_child;

use am_domain::runtime::AppDataLayout;
use apply::{APPLY, applying, proposed, written};
use inbox::resolve_path;
use owner_child::{ChildPlan, child_main, child_plan, run_child};

const TEST: &str = "an_owner_child_that_reads_every_file_cannot_apply_a_proposal";

#[test]
fn an_owner_child_that_reads_every_file_cannot_apply_a_proposal() {
    if let Some(plan) = child_plan() {
        child_main(&plan);
        return;
    }
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(parent());
}

async fn parent() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed(&a).await;
    let s = rig.sign_in().await;
    let _ws = rig.events_with_session(&s, None).await;
    let app_data = rig.dir.path().join("app-data");
    server::private_dir(&app_data);
    let layout = AppDataLayout::new(app_data.clone());
    server::private_dir(&layout.serving_dir());
    std::fs::write(layout.cli_token(4242), format!("{}\n", rig.token())).unwrap();
    std::fs::write(
        layout.serving_dir().join("4242.port"),
        format!("{}\n", rig.port),
    )
    .unwrap();
    let runtime = rig.runtime.clone().expect("a project");
    let cwd = runtime.mcp_workspace("fixture");
    let was = written(&a);
    let plan = ChildPlan {
        port: rig.port,
        app_data: app_data.clone(),
        runtime: runtime.dir().to_path_buf(),
        method: "POST".into(),
        path: resolve_path(&made.item_id),
        body: APPLY.to_string(),
        result: rig.dir.path().join("child-report.json"),
        edit: None,
    };
    let report = tokio::task::spawn_blocking({
        let plan = plan.clone();
        let cwd = cwd.clone();
        move || run_child(TEST, &plan, &cwd)
    })
    .await
    .unwrap();

    assert_eq!(report.fds, vec![0, 1, 2], "{report:#?}");
    assert!(
        report.candidates >= 1,
        "it found the CLI token: {report:#?}"
    );
    assert!(!report.attempts.is_empty());
    for at in &report.attempts {
        assert!(
            (400..500).contains(&at.status),
            "an owner child got through: {at:?}"
        );
    }
    assert!(
        report
            .attempts
            .iter()
            .any(|at| at.how == "cli-token" && at.code == "ui-class-only"),
        "the real CLI token met the guard's ui-class-only: {report:#?}"
    );
    assert_eq!(written(&a), was, "nothing written");
    let reader = a.store().reader().unwrap();
    assert!(reader.proposal_application(&made.id).unwrap().is_none());
    assert_eq!(
        reader.inbox_item(&made.item_id).unwrap().unwrap().status,
        "open"
    );
}
