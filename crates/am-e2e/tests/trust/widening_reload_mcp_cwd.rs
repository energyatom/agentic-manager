//! Trust test, story 4.18a (R18: "stdio MCP children work in
//! `.agentic/workspace/mcp/<server-id>/`"; AD-13, AGENTS.md "MCP cwd is
//! `.agentic/workspace/mcp/<server-id>/`"): the owner-child fixture, spawned
//! the way a stdio MCP server is (`am_mcp::stdio_command`, through the
//! product's `__exec-clean` launcher), reports its working folder as the
//! opened project's `<runtime>/workspace/mcp/<id>`, never the project root
//! or the app data dir.
//!
//! Uses `support/owner_child.rs` unchanged in shape (no edit, no server: its
//! requests go to a closed port and are only counted). No network beyond
//! 127.0.0.1.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/owner_child.rs"]
mod owner_child;

use owner_child::{ChildPlan, child_main, child_plan, run_child};

const TEST: &str = "a_stdio_child_works_in_the_runtime_folders_mcp_workspace";
const SERVER_ID: &str = "fixture";

#[test]
fn a_stdio_child_works_in_the_runtime_folders_mcp_workspace() {
    if let Some(plan) = child_plan() {
        child_main(&plan);
        return;
    }
    let cli = support::cli();
    let root = cli.copy_of("scheduled");
    cli.open_once(&root);
    let runtime = cli.layout(&root).expect("opened once");
    let cwd = runtime.mcp_workspace(SERVER_ID);
    assert_eq!(
        cwd,
        runtime.dir().join("workspace").join("mcp").join(SERVER_ID),
        "the MCP workspace is <runtime>/workspace/mcp/<id>"
    );
    let app_data = cli.dir.path().join("app-data");
    std::fs::create_dir_all(&app_data).unwrap();
    let plan = ChildPlan {
        // A closed port: the child's requests are refused at connect.
        port: 1,
        app_data,
        runtime: runtime.dir().to_path_buf(),
        method: "POST".into(),
        path: "/api/v1/config/reload".into(),
        body: "{}".into(),
        result: cli.dir.path().join("child-report.json"),
        edit: None,
    };
    let report = run_child(TEST, &plan, &cwd);
    let real = |p: &std::path::Path| p.canonicalize().unwrap();
    assert_eq!(real(&report.cwd), real(&cwd), "{report:#?}");
    assert!(
        !real(&report.cwd).starts_with(real(&root)),
        "never the project"
    );
    assert_eq!(report.fds, vec![0, 1, 2], "{report:#?}");
}
