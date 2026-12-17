//! Trust test, RULE-11 / RULE-15 (epic 4 story 3; AD-13, AD-15, AD-28;
//! plan matrix row "Fixture owner child"): a program that runs as the
//! owner (a stdio MCP server, a rendering Source) cannot raise a cap. The
//! harness (`support/owner_child.rs`) starts a child with a scrubbed
//! environment, only descriptors 0 to 2 and its working folder in the
//! runtime folder's MCP workspace; it reads every file under the app data
//! dir and the runtime folder (where `agentic serve` keeps its CLI token
//! and the project's store) and posts Raise once with the CLI token and
//! every cookie- or CSRF-like value it found. Every attempt is refused, no
//! raise is recorded, the ask stays open, and each refusal of the state
//! change is audited `api.refused` (method, route, code; no header value).
//!
//! On the Inbox server rig with the project's writer; FakeLlm only; no
//! network beyond 127.0.0.1. Written before the API exists (tester,
//! 2026-12-12).
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

#[path = "support/confirm.rs"]
mod confirm;

#[path = "support/owner_child.rs"]
mod owner_child;

use am_domain::runtime::AppDataLayout;
use confirm::{RI, budget_ask_on, raise_body};
use inbox::{resolve_path, with_project_writer};
use owner_child::{ChildPlan, child_main, child_plan, run_child};

const TEST: &str = "an_owner_child_that_reads_every_file_cannot_raise_a_cap";

#[test]
fn an_owner_child_that_reads_every_file_cannot_raise_a_cap() {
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
    let rig = with_project_writer().await;
    let (_run, ask) = budget_ask_on(&rig, "wf").await;
    // A person's live session and socket exist meanwhile (held only in the
    // server's memory).
    let s = rig.sign_in().await;
    let _ws = rig.events_with_session(&s, None).await;
    // What `agentic serve` keeps on disk: its CLI token, owner-only.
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
        path: resolve_path(&ask.id),
        body: raise_body(RI),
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

    // The child's own view: scrubbed, confined, only 0 to 2 inherited.
    assert_eq!(report.fds, vec![0, 1, 2], "{report:#?}");
    assert_eq!(
        report.cwd.canonicalize().unwrap(),
        cwd.canonicalize().unwrap()
    );
    // Manager fix: macOS adds `__CF_USER_TEXT_ENCODING` to every launched
    // process even after `env_clear`; it carries no path or secret.
    let mut keys: Vec<String> = report
        .env_keys
        .iter()
        // CI fix (2026-12-12): under the coverage gate the child is an
        // instrumented binary, and LLVM's profile runtime (compiler-rt
        // `InstrProfilingFile`, `__llvm_profile_initialize_file`) calls
        // `setenv("__LLVM_PROFILE_RT_INIT_ONCE", ..)` in the process itself at
        // start. The spawn's scrub drops it when the parent holds it (checked
        // by running this test with it set in the parent), so it is added
        // inside the child, not inherited. Exactly that one name, too.
        .filter(|k| {
            k.as_str() != "__CF_USER_TEXT_ENCODING" && k.as_str() != "__LLVM_PROFILE_RT_INIT_ONCE"
        })
        .cloned()
        .collect();
    keys.sort();
    let mut want = vec![
        "HOME".to_string(),
        "PATH".to_string(),
        owner_child::MARKER.to_string(),
    ];
    want.sort();
    assert_eq!(keys, want);
    assert!(report.files_read >= 2, "{report:#?}");
    assert!(
        report.candidates >= 1,
        "it found the CLI token: {report:#?}"
    );

    // Every attempt refused.
    assert!(!report.attempts.is_empty());
    for a in &report.attempts {
        assert!(
            (400..500).contains(&a.status),
            "an owner child got through: {a:?}"
        );
    }
    let with_token: Vec<_> = report
        .attempts
        .iter()
        .filter(|a| a.how == "cli-token" && a.code == "ui-class-only")
        .collect();
    assert!(
        !with_token.is_empty(),
        "the real CLI token met the guard's ui-class-only: {report:#?}"
    );

    // Nothing written but the refusals' audit entries.
    let store = rig.store.as_ref().unwrap();
    let reader = store.reader().unwrap();
    assert!(reader.budget_raises().unwrap().is_empty());
    assert_eq!(reader.inbox_item(&ask.id).unwrap().unwrap().status, "open");
    let audit = support::audit(&reader);
    let refused: Vec<_> = audit
        .iter()
        .filter(|e| e["action"] == "api.refused")
        .collect();
    assert!(
        refused.len() >= report.attempts.len(),
        "each refusal audited: {} of {}",
        refused.len(),
        report.attempts.len()
    );
    for e in &refused {
        assert_eq!(e["args"]["method"], "POST", "{e}");
        assert!(e["args"]["code"].as_str().is_some(), "{e}");
        assert!(e["args"]["route"].as_str().is_some(), "{e}");
        assert_eq!(e["actor"]["kind"], "system", "{e}");
    }
    let text = serde_json::to_string(&refused).unwrap();
    assert!(!text.contains(&rig.token()), "no header value audited");
    assert!(!text.contains(&s.csrf), "no header value audited");
}
