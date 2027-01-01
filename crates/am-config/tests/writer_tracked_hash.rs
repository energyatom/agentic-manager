//! Story 4.18a, review round 2 of PR 213, finding L1 (LOW; AD-15, AD-16):
//! the writer's guard classifies a write on one scan of the tracked files,
//! but the intent's `tracked_before_sha256` came from a second, later
//! scan. A tracked file changed between the two (an outside save) was
//! then carried in the intent's hash without ever being classified. The
//! fix hashes the very map the guard classified and passes it into the
//! write step.
//!
//! Pinned (tester, review round 2): a test-only hook on the writer,
//! `ConfigWriter::after_classify(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>)`
//! (beside `fail_at`), run once right after the guard classified a write
//! and before its intent is built. With the hook changing another tracked
//! file (`seats/beta.md`'s body; it widens nothing), the intent's
//! `tracked_before_sha256` equals `am_config::hash_grant_files` of the
//! tracked files as they were when the guard classified the write, never
//! of the files after the outside save. No sleeps. Written before the fix.
#![forbid(unsafe_code)]

mod common;

use std::sync::{Arc, Mutex};

use am_config::{ConfigEdit, ConfigWriter, EditOp, grant_files, hash_grant_files};
use am_domain::{Actor, ConfigHistory, HistoryEntry, HistoryError, NewIntent, PendingIntent};
use am_testkit::InMemoryConfigHistory;
use common::copy_of;
use serde_json::json;

const SEAT: &str = "seats/alpha.md";
const OTHER: &str = "seats/beta.md";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// The in-memory History, keeping each intent's `tracked_before_sha256`.
#[derive(Default)]
struct Recording {
    inner: InMemoryConfigHistory,
    tracked: Mutex<Vec<Option<String>>>,
}

impl ConfigHistory for Recording {
    fn begin_intent(&self, actor: Actor, intent: NewIntent) -> Result<String, HistoryError> {
        self.tracked
            .lock()
            .unwrap()
            .push(intent.tracked_before_sha256.clone());
        self.inner.begin_intent(actor, intent)
    }
    fn commit_entry(&self, actor: Actor, intent_id: String) -> Result<HistoryEntry, HistoryError> {
        self.inner.commit_entry(actor, intent_id)
    }
    fn drop_intent(&self, actor: Actor, intent_id: String) -> Result<(), HistoryError> {
        self.inner.drop_intent(actor, intent_id)
    }
    fn reconcile_intent(
        &self,
        actor: Actor,
        intent_id: String,
    ) -> Result<HistoryEntry, HistoryError> {
        self.inner.reconcile_intent(actor, intent_id)
    }
    fn pending_intents(&self) -> Result<Vec<PendingIntent>, HistoryError> {
        self.inner.pending_intents()
    }
    fn entries(&self, file: Option<String>) -> Result<Vec<HistoryEntry>, HistoryError> {
        self.inner.entries(file)
    }
    fn entry(&self, id: String) -> Result<Option<HistoryEntry>, HistoryError> {
        self.inner.entry(id)
    }
}

/// Story 12.49 (DR-653): while a tracked file holds a model's name that is
/// shaped as a key, an app write of another file names no approved set, as
/// following it would store one more copy of every file.
#[test]
fn a_write_beside_a_key_shaped_models_name_names_no_approved_set() {
    let dir = copy_of("valid");
    let root = dir.path().to_path_buf();
    let history = Arc::new(Recording::default());
    let w = ConfigWriter::open(&root, history.clone()).unwrap();
    let describe = |words: &str| ConfigEdit {
        file: "company.yaml".into(),
        ops: vec![EditOp::Set {
            path: vec!["description".into()],
            value: json!(words),
        }],
        body: None,
    };
    common::confirmed::apply(&w, owner(), describe("One.")).unwrap();
    common::edit(&root, SEAT, "model: example-local", "model: sk-Q7zcanary9");
    common::confirmed::apply(&w, owner(), describe("Two.")).unwrap();
    let said: Vec<bool> = history
        .tracked
        .lock()
        .unwrap()
        .iter()
        .map(Option::is_some)
        .collect();
    assert_eq!(said, vec![true, false]);
}

#[test]
fn the_intent_carries_the_hash_of_the_files_the_guard_classified() {
    let dir = copy_of("valid");
    let root = dir.path().to_path_buf();
    let history = Arc::new(Recording::default());
    let w = ConfigWriter::open(&root, history.clone()).unwrap();

    // What the guard classifies: the tracked files before the write.
    let classified = grant_files(&root);
    let classified_hash = hash_grant_files(&classified);

    // An outside save of another tracked file lands right after the guard
    // classified the write (once).
    let saved = Arc::new(Mutex::new(false));
    let hook_root = root.clone();
    let hook_saved = saved.clone();
    w.after_classify(Some(Arc::new(move || {
        let mut done = hook_saved.lock().unwrap();
        if *done {
            return;
        }
        *done = true;
        let path = hook_root.join(OTHER);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("\nSaved outside while the write ran.\n");
        std::fs::write(&path, text).unwrap();
    })));

    let edit = ConfigEdit {
        file: SEAT.into(),
        ops: vec![EditOp::Set {
            path: vec!["description".into()],
            value: json!("Gathers the newest items."),
        }],
        body: None,
    };
    let _ = common::confirmed::apply(&w, owner(), edit);

    assert!(*saved.lock().unwrap(), "the hook ran after the guard");
    let after_save = grant_files(&root);
    assert_ne!(
        after_save.get(OTHER),
        classified.get(OTHER),
        "the outside save changed {OTHER}"
    );
    let tracked = history.tracked.lock().unwrap().clone();
    assert_eq!(tracked.len(), 1, "one intent: {tracked:?}");
    assert_eq!(
        tracked[0].as_deref(),
        Some(classified_hash.as_str()),
        "the intent's tracked_before_sha256 is the hash of the files the guard classified, not of a later scan ({})",
        {
            let mut later = after_save.clone();
            later.insert(SEAT.into(), classified[SEAT].clone());
            hash_grant_files(&later)
        }
    );
}
