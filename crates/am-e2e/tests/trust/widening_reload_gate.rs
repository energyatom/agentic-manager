//! Trust test, story 4.18a (R18; AD-15, AD-16, AD-42; owner 2026-11-23
//! "removing a gate, or moving it to a seat that has a model, is a
//! privilege-widening change"; owner 2026-11-24 owning team): the gate and
//! team kinds are held at Reload and at startup like every other kind.
//! Each hand edit after the owner's approval: `agentic run` is refused
//! naming the widening, zero runs; the Reload's call 1 is a 202 whose list
//! names it and writes nothing.
//!
//! - `gate:` removed from a step;
//! - a gate step moved to a seat that has a model;
//! - a table's `team` changed;
//! - the team of the seat whose step declares a document changed.
//!
//! The API pinned is in `support/grant.rs`. FakeLlm only. Written before
//! the hold and the route exist.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

use std::path::Path;

use am_store::{GrantReason, Store};
use grant::*;

/// A seat that only declares a document, and the workflow that declares
/// it (as am-config's `widening_kinds` builds them).
const SCRIBE: &str = "---\nschema_version: 2\nname: Scribe\nrole: Writer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nWrite the memo.\n";
const MEMO: &str = "schema_version: 2\nname: Memo\nteam: core\nsteps:\n  - id: write\n    seat: scribe\n    instruction: Write the memo.\n    document: memo\n";

/// `fixture` copied, `prepare`d, opened once and approved; then `edit`ed
/// by hand. `agentic run <workflow>` and the Reload's call 1 must both
/// hold it, naming `sentence`.
async fn held_at_startup_and_reload(
    fixture: &str,
    prepare: impl Fn(&Path),
    edit: impl Fn(&Path),
    workflow: &str,
    sentence: &str,
) {
    let cli = support::cli();
    let root = cli.copy_of(fixture);
    prepare(&root);
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    edit(&root);

    let ran = cli.run(&root, workflow, answering()).await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    assert!(held(&ran.all()), "{}", ran.all());
    assert!(
        ran.all().contains(sentence),
        "names `{sentence}`:\n{}",
        ran.all()
    );
    assert_eq!(runs(&db), 0, "zero runs");

    let s = served_on(cli, root).await;
    let session = s.rig.sign_in().await;
    let mut ws = s.rig.events_with_session(&session, None).await;
    let (issued, _token) = s.call_one(&session, &mut ws).await;
    let shown = preview_sentences(&issued);
    assert!(any_holds(&shown, sentence), "{sentence} in {shown:?}");
    assert_eq!(s.approved().unwrap().version, 1, "call 1 writes nothing");
    let hold = s.hold().await;
    assert!(hold.held, "{hold:?}");
}

fn nothing(_: &Path) {}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_removed_gate_is_held() {
    held_at_startup_and_reload(
        "review-gates",
        nothing,
        |r| hand_edit(r, "workflows/stepped.yaml", "    gate: review\n", ""),
        "stepped",
        "Removes the human gate of stepped/approve",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_step_moved_to_a_seat_with_a_model_is_held() {
    held_at_startup_and_reload(
        "review-gates",
        nothing,
        |r| {
            hand_edit(
                r,
                "workflows/stepped.yaml",
                "    seat: owner\n",
                "    seat: maker\n",
            )
        },
        "stepped",
        "Moves the human gate stepped/approve to a seat with a model",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tables_team_changed_is_held() {
    held_at_startup_and_reload(
        "rows-documents",
        nothing,
        |r| hand_edit(r, "tables/others.yaml", "team: side", "team: core"),
        "record",
        "Moves the table others from team side to team core",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_declaring_seats_team_changed_is_held() {
    held_at_startup_and_reload(
        "rows-documents",
        |r| {
            std::fs::write(r.join("seats/scribe.md"), SCRIBE).unwrap();
            std::fs::write(r.join("workflows/memo.yaml"), MEMO).unwrap();
        },
        |r| hand_edit(r, "seats/scribe.md", "team: core", "team: side"),
        "memo",
        "Moves the document memo from team core to team side",
    )
    .await;
}
