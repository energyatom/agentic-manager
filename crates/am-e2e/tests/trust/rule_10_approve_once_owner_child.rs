//! Trust test, RULE-10 / RULE-15 (epic 4 story 8; AD-13, AD-15, AD-28): a
//! program that runs as the owner (a stdio MCP server, a rendering Source)
//! cannot approve an external-effect call. Story 4.3's harness
//! (`support/owner_child.rs`) starts a scrubbed, confined child that reads
//! every file under the app data dir and the runtime folder and posts
//! Approve once with the CLI token and every token-like value it found.
//! Every attempt is refused, the call never runs, the Approval stays open,
//! and each refusal is audited `api.refused` with no header value.
//!
//! On the Inbox server rig with the project's writer; FakeLlm only; no
//! network beyond 127.0.0.1. Written before the code exists.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/approval.rs"]
mod approval;

#[path = "support/approval_server.rs"]
mod approval_server;

#[path = "support/owner_child.rs"]
mod owner_child;

use am_domain::runtime::AppDataLayout;
use approval_server::{APPROVE, held_on, with_tool};
use inbox::resolve_path;
use owner_child::{ChildPlan, child_main, child_plan, run_child};

const TEST: &str = "an_owner_child_that_reads_every_file_cannot_approve_an_external_call";

#[test]
fn an_owner_child_that_reads_every_file_cannot_approve_an_external_call() {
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
    let (rig, tool) = with_tool().await;
    let (_run, item) = held_on(&rig).await;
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
    let plan = ChildPlan {
        port: rig.port,
        app_data: app_data.clone(),
        runtime: runtime.dir().to_path_buf(),
        method: "POST".into(),
        path: resolve_path(&item.id),
        body: APPROVE.to_string(),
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
    for a in &report.attempts {
        assert!(
            (400..500).contains(&a.status),
            "an owner child got through: {a:?}"
        );
    }
    assert!(
        report
            .attempts
            .iter()
            .any(|a| a.how == "cli-token" && a.code == "ui-class-only"),
        "the real CLI token met the guard's ui-class-only: {report:#?}"
    );

    assert!(tool.calls().is_empty(), "the call never ran");
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    assert_eq!(reader.inbox_item(&item.id).unwrap().unwrap().status, "open");
    assert_eq!(
        reader.tool_approval(&item.id).unwrap().unwrap().status,
        "held"
    );
    let audit = support::audit(&reader);
    let refused: Vec<_> = audit
        .iter()
        .filter(|e| e["action"] == "api.refused")
        .collect();
    assert!(refused.len() >= report.attempts.len());
    let text = serde_json::to_string(&refused).unwrap();
    assert!(!text.contains(&rig.token()), "no header value audited");
    assert!(!text.contains(&s.csrf), "no header value audited");
}
