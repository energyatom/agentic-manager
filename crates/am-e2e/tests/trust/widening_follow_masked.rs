//! Trust test, story 4.18a, review round 1 of PR 213, finding 1 (MEDIUM;
//! AD-15, AD-16 "outside edits cannot widen silently"): an app write never
//! launders a widening into the approved grant set because a narrowing
//! hand edit of another file hid it from the writer's guard.
//!
//! The follow-on makes the next version "the approved set with this one
//! file replaced", but the writer's guard judges the write against the
//! files on disk. Scenario, end to end through the real config writer, the
//! project store and `am_app::grant_hold::check`:
//!
//! 1. `review-gates` plus a person's seat `signer` and a workflow `signoff`
//!    whose gate step is on `signer`; opened, approved by the owner
//!    (version 1).
//! 2. A narrowing hand edit: `workflows/signoff.yaml` removed (no History).
//! 3. The app's write (through the config writer, consented as its guard
//!    asks): `signer` gets a model. With `signoff` gone from disk the guard
//!    sees no gate on `signer`, so it does not list "a model stands where a
//!    person reviewed".
//! 4. The hand edit is put back (`signoff.yaml` as it was).
//!
//! Expected: every start is HELD, naming the gate widening: no person
//! approved a model at `signoff`'s human gate. The fix (review round 1):
//! the follow-on runs only when the approved set's hash equals the hash of
//! every tracked file as the writer read them before the write (pinned in
//! `crates/am-store/tests/grant_set_follow_tracked.rs`), so here the set
//! stays at version 1.
//!
//! The API used is in `support/grant.rs`. FakeLlm only.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

use std::sync::Arc;

use am_config::{ConfigEdit, ConfigWriter, EditOp, held_widenings};
use am_domain::widening::WideningConsent;
use am_store::{GrantReason, Store, StoreConfigHistory};
use grant::*;
use serde_json::json;

const SIGNER_FILE: &str = "seats/signer.md";
const SIGNER: &str = "---\nschema_version: 2\nname: Signer\nrole: Human seat\nteam: left\ndescription: The person who signs the left team's work off. It has no model.\n---\nA person fills this seat.\n";
const SIGNOFF_FILE: &str = "workflows/signoff.yaml";
const SIGNOFF: &str = "schema_version: 2\nname: Signoff\nteam: left\ndescription: The left team makes a piece of work; a person signs it off.\nsteps:\n  - id: make\n    seat: maker\n    instruction: Make the piece of work in a few lines.\n  - id: sign\n    seat: signer\n    instruction: Sign the piece of work off.\n    gate: review\n";
/// The classifier's words for a model at `signoff/sign`'s human gate.
const GATE_SENTENCE: &str =
    "Gives seat signer, a person's seat at signoff/sign's human gate, a model";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_narrowing_hand_edit_never_lets_an_app_write_launder_a_gate_widening() {
    let cli = support::cli();
    let root = cli.copy_of("review-gates");
    std::fs::write(root.join(SIGNER_FILE), SIGNER).unwrap();
    std::fs::write(root.join(SIGNOFF_FILE), SIGNOFF).unwrap();
    cli.open_once(&root);
    let db = cli.db(&root);
    let store = Store::open(&db).unwrap();
    assert_eq!(approve(&store, &root, GrantReason::FirstLoad), 1);
    let v1 = approved(&db).unwrap();
    assert!(
        held_widenings(&root, Some(&v1.files), &snapshot_now(&root)).is_empty(),
        "nothing held after the approval"
    );

    // 2. The narrowing hand edit: the workflow removed, no History.
    std::fs::remove_file(root.join(SIGNOFF_FILE)).unwrap();
    assert!(
        held_widenings(&root, Some(&v1.files), &snapshot_now(&root)).is_empty(),
        "a removed workflow narrows"
    );

    // 3. The app's write: `signer` gets a model, consented as the guard asks.
    let history = Arc::new(StoreConfigHistory::new(&store).unwrap());
    let writer = ConfigWriter::open(&root, history).unwrap();
    let edit = ConfigEdit {
        file: SIGNER_FILE.into(),
        ops: vec![EditOp::Set {
            path: vec!["model".into()],
            value: json!({"account": "local-lmstudio", "model": "example-left"}),
        }],
        body: None,
    };
    let found = writer.classify_edit(&edit).unwrap();
    assert!(
        found.iter().all(|w| !w.sentence.contains(GATE_SENTENCE)),
        "the guard does not see the gate (its workflow is not on disk): {found:#?}"
    );
    let written = if found.is_empty() {
        writer.apply(support::owner(), edit)
    } else {
        writer.apply_confirmed(support::owner(), edit, &WideningConsent::listed(&found))
    };
    written.expect("the app's write of the seat's model");
    drop(writer);

    // 4. The hand edit put back.
    std::fs::write(root.join(SIGNOFF_FILE), SIGNOFF).unwrap();

    // Held: no person approved a model at signoff's human gate.
    let set = approved(&db).unwrap();
    let words = am_app::grant_hold::check(&store, &root, &snapshot_now(&root), "")
        .expect_err(&format!(
            "a model at a person's gate that no person approved must hold the start (approved set version {}, reason {:?})",
            set.version, set.reason
        ));
    assert!(held(&words), "{words}");
    assert!(words.contains(GATE_SENTENCE), "{words}");
    drop(store);

    let ran = cli.run(&root, "signoff", answering()).await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    assert!(held(&ran.all()), "{}", ran.all());
    assert!(ran.all().contains(GATE_SENTENCE), "{}", ran.all());
    assert_eq!(runs(&db), 0, "zero runs");
}
