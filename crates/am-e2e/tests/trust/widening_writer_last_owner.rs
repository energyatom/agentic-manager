//! Trust test, story 4.18d (PR 219 question 1 (c); PR 217 question 7;
//! AD-15): the last owner of a document id on the writer path. A write
//! the app makes (a Proposal, an import, the API) that declares an id no
//! step declares any more is classified with the id's last owner, as the
//! hold (4.18b) classifies a hand edit: the takeover of its kept versions
//! by another team is listed, so a consent that does not list it writes
//! nothing. When the History cannot say how many versions the id holds or
//! who last owned it, the write is refused with nothing written.
//!
//! Pins (plan, Boundaries):
//!
//! ```text
//! am_domain::ConfigHistory::document_version_count(&self, doc: String) -> Result<u32, HistoryError>
//! am_domain::ConfigHistory::approved_file_sets(&self)
//!     -> Result<Vec<BTreeMap<String, Vec<u8>>>, HistoryError>   // latest first; both default to Err
//! ```
//!
//! A project store with one version of `note-a` (an engine run of a
//! document step); the `review-local` files approved as version 1 (`note-a`
//! declared by `author`, team `makers`), then version 2 with no step
//! declaring it. No model beyond FakeLlm, no network. Written before the
//! change.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_config::{ConfigEdit, ConfigWriter, EditOp};
use am_domain::widening::{WideningConsent, WideningKind};
use am_domain::{ConfigHistory, HistoryEntry, HistoryError, NewIntent, PendingIntent};
use am_engine::run::run_plan;
use am_store::{GrantApproval, GrantReason, Store, StoreConfigHistory};
use support::*;
use tokio_util::sync::CancellationToken;

const NOTE: &str = "workflows/note.yaml";
const RECEIVED: &str = "workflows/received.yaml";
const DECLARED: &str = "    document: note-a\n";
const HANDOFF: &str = "    handoff:\n      to: checkers/received\n      payload: document:note-a\n      review:\n        seat: critic\n        max_returns: 2\n";

fn edit(root: &Path, rel: &str, from: &str, to: &str) {
    let path = root.join(rel);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{rel} has no `{from}`");
    std::fs::write(path, text.replacen(from, to, 1)).unwrap();
}

fn approve(store: &Store, root: &Path, reason: GrantReason) {
    store
        .writer()
        .approve_grant_set(
            owner(),
            GrantApproval {
                reason,
                files: am_config::grant_files(root),
                outside_edits: Vec::new(),
                widened: Vec::new(),
            },
        )
        .unwrap();
}

/// A store holding one version of `note-a`; a copy of `review-local`
/// approved with `note-a` declared by the makers, then approved again with
/// no step declaring it.
async fn undeclared_with_one_version() -> (Project, tempfile::TempDir, PathBuf) {
    let p = project();
    let step = documenting(step("write", texts(&["- one\n- two\n"])), "note-a");
    let outcome = run_plan(
        &p.store,
        owner(),
        "manual",
        &plan(vec![step]),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("review-local");
    am_testkit::copy_tree(&am_testkit::fixture("projects/review-local"), &root);
    let root = root.canonicalize().unwrap();
    approve(&p.store, &root, GrantReason::FirstLoad);
    edit(&root, NOTE, DECLARED, "");
    edit(&root, NOTE, HANDOFF, "");
    approve(&p.store, &root, GrantReason::Reload);
    (p, dir, root)
}

/// The app's edit: the checkers' step declares `note-a`.
fn declare_from_checkers() -> ConfigEdit {
    ConfigEdit {
        file: RECEIVED.into(),
        ops: vec![EditOp::Set {
            path: vec!["steps".into(), "0".into(), "document".into()],
            value: serde_json::Value::String("note-a".into()),
        }],
        body: None,
    }
}

fn writer(store: &Store, root: &Path) -> ConfigWriter {
    ConfigWriter::open(root, Arc::new(StoreConfigHistory::new(store).unwrap())).unwrap()
}

#[tokio::test]
async fn an_app_write_that_takes_over_kept_versions_lists_the_takeover() {
    let (p, _dir, root) = undeclared_with_one_version().await;
    let w = writer(&p.store, &root);
    let before = std::fs::read(root.join(RECEIVED)).unwrap();

    let shown = w.classify_edit(&declare_from_checkers()).unwrap();
    let takeover: Vec<_> = shown
        .iter()
        .filter(|x| x.kind == WideningKind::OwningTeam && x.sentence.contains("takes over"))
        .collect();
    assert_eq!(takeover.len(), 1, "{shown:#?}");
    for word in ["note-a", "makers", "checkers", "1 version"] {
        assert!(takeover[0].sentence.contains(word), "{word}: {shown:#?}");
    }

    // A consent that leaves the takeover out writes nothing.
    let without: Vec<_> = shown
        .iter()
        .filter(|x| !x.sentence.contains("takes over"))
        .cloned()
        .collect();
    let refused = w.apply_confirmed(
        owner(),
        declare_from_checkers(),
        &WideningConsent::listed(&without),
    );
    assert!(refused.is_err(), "a consent without the takeover");
    assert_eq!(std::fs::read(root.join(RECEIVED)).unwrap(), before);

    // The person who saw it confirms it: written.
    w.apply_confirmed(
        owner(),
        declare_from_checkers(),
        &WideningConsent::listed(&shown),
    )
    .expect("the consent lists exactly what it widens");
}

#[tokio::test]
async fn declaring_it_again_from_its_last_owner_lists_no_takeover() {
    let (p, _dir, root) = undeclared_with_one_version().await;
    let w = writer(&p.store, &root);
    let again = ConfigEdit {
        file: NOTE.into(),
        ops: vec![EditOp::Set {
            path: vec!["steps".into(), "0".into(), "document".into()],
            value: serde_json::Value::String("note-a".into()),
        }],
        body: None,
    };

    let shown = w.classify_edit(&again).unwrap();
    assert!(
        !shown.iter().any(|x| x.sentence.contains("takes over")),
        "{shown:#?}"
    );
}

/// Review round 1 (low 4): when the files as they are do not load (here
/// company.yaml deleted by hand, and the checkers' step edited by hand to
/// declare `note-a`), every id the write's result declares counts as new:
/// the create that puts company.yaml back names the takeover.
#[tokio::test]
async fn a_write_over_files_that_do_not_load_still_names_the_takeover() {
    let (p, _dir, root) = undeclared_with_one_version().await;
    let w = writer(&p.store, &root);
    let company = std::fs::read(root.join("company.yaml")).unwrap();
    std::fs::remove_file(root.join("company.yaml")).unwrap();
    edit(
        &root,
        RECEIVED,
        "  - id: ",
        "  - document: note-a\n    id: ",
    );

    let refused = w.create(
        owner(),
        am_config::ConfigCreate {
            file: "company.yaml".into(),
            bytes: company,
            audit: Vec::new(),
        },
    );
    let words = refused
        .expect_err("the takeover is not consented")
        .to_string();
    for word in ["takes over", "note-a", "makers", "1 version"] {
        assert!(words.contains(word), "{word}: {words}");
    }
    assert!(!root.join("company.yaml").exists(), "nothing written");
}

/// A History that cannot answer (the trait's defaults): the write that
/// declares a new id is refused, nothing written; one that declares none
/// is not asked.
struct Unanswering(StoreConfigHistory);

impl ConfigHistory for Unanswering {
    fn begin_intent(
        &self,
        actor: am_domain::Actor,
        intent: NewIntent,
    ) -> Result<String, HistoryError> {
        self.0.begin_intent(actor, intent)
    }
    fn commit_entry(
        &self,
        actor: am_domain::Actor,
        intent_id: String,
    ) -> Result<HistoryEntry, HistoryError> {
        self.0.commit_entry(actor, intent_id)
    }
    fn drop_intent(&self, actor: am_domain::Actor, intent_id: String) -> Result<(), HistoryError> {
        self.0.drop_intent(actor, intent_id)
    }
    fn reconcile_intent(
        &self,
        actor: am_domain::Actor,
        intent_id: String,
    ) -> Result<HistoryEntry, HistoryError> {
        self.0.reconcile_intent(actor, intent_id)
    }
    fn pending_intents(&self) -> Result<Vec<PendingIntent>, HistoryError> {
        self.0.pending_intents()
    }
    fn entries(&self, file: Option<String>) -> Result<Vec<HistoryEntry>, HistoryError> {
        self.0.entries(file)
    }
    fn entry(&self, id: String) -> Result<Option<HistoryEntry>, HistoryError> {
        self.0.entry(id)
    }
}

#[tokio::test]
async fn a_history_that_cannot_say_who_owned_an_id_refuses_the_write() {
    let (p, _dir, root) = undeclared_with_one_version().await;
    let history = Arc::new(Unanswering(StoreConfigHistory::new(&p.store).unwrap()));
    let w = ConfigWriter::open(&root, history).unwrap();
    let before = std::fs::read(root.join(RECEIVED)).unwrap();

    assert!(w.classify_edit(&declare_from_checkers()).is_err());
    let refused = w.apply_confirmed(
        owner(),
        declare_from_checkers(),
        &WideningConsent::listed(&[]),
    );
    let words = refused.expect_err("refused").to_string();
    assert!(words.contains("note-a"), "{words}");
    assert_eq!(std::fs::read(root.join(RECEIVED)).unwrap(), before);

    // A write that declares no new id never asks.
    let goal = ConfigEdit {
        file: RECEIVED.into(),
        ops: vec![EditOp::Set {
            path: vec!["description".into()],
            value: serde_json::Value::String("The checkers read it.".into()),
        }],
        body: None,
    };
    w.apply_confirmed(owner(), goal, &WideningConsent::listed(&[]))
        .expect("no new declaration, nothing to ask");
}
