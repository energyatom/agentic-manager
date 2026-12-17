//! Story 4.18b, from PR 213's round-2 lows (L1; AD-15, AD-16): an accept
//! of migration offers wrote each step with `tracked_before_sha256` from a
//! fresh scan taken right before the step. A tracked file saved outside
//! between two steps was then carried in the intent's hash without ever
//! being judged, so the approved grant set could follow it.
//!
//! Pinned (plan, Boundaries): the accept scans the tracked files once and
//! advances that map by each step it writes; each intent's
//! `tracked_before_sha256` is `am_config::hash_grant_files` of that map, as
//! `apply_migration` does. With an outside save of `seats/beta.md` while
//! the first step's intent is opened, the second intent's hash is of the
//! files as first scanned with the first step applied. Written before the
//! fix.
#![forbid(unsafe_code)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use am_config::{ConfigWriter, accept_migrations, grant_files, hash_grant_files, migration_offers};
use am_domain::{Actor, ConfigHistory, HistoryEntry, HistoryError, NewIntent, PendingIntent};
use am_testkit::InMemoryConfigHistory;
use common::{copy_of, edit};

const SEAT: &str = "seats/alpha.md";
const WORKFLOW: &str = "workflows/digest.yaml";
const OTHER: &str = "seats/beta.md";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// The in-memory History, keeping each intent's hash; on the first intent
/// it saves `OTHER` outside (once).
struct Recording {
    inner: InMemoryConfigHistory,
    tracked: Mutex<Vec<(String, Option<String>)>>,
    root: PathBuf,
}

impl ConfigHistory for Recording {
    fn begin_intent(&self, actor: Actor, intent: NewIntent) -> Result<String, HistoryError> {
        let mut t = self.tracked.lock().unwrap();
        if t.is_empty() {
            let path = self.root.join(OTHER);
            let mut text = std::fs::read_to_string(&path).unwrap();
            text.push_str("\nSaved outside between two steps.\n");
            std::fs::write(&path, text).unwrap();
        }
        t.push((intent.file.clone(), intent.tracked_before_sha256.clone()));
        drop(t);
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

fn at_v1(root: &Path, rel: &str) {
    edit(root, rel, "schema_version: 2", "schema_version: 1");
}

#[test]
fn each_accept_step_carries_the_hash_of_the_one_scan_advanced_by_the_steps_before_it() {
    let dir = copy_of("valid");
    let root = dir.path().to_path_buf();
    at_v1(&root, SEAT);
    at_v1(&root, WORKFLOW);
    let offers = migration_offers(&root).unwrap();
    let files: Vec<&str> = offers.iter().map(|o| o.file.as_str()).collect();
    assert_eq!(files, vec![SEAT, WORKFLOW], "two offers: {files:?}");

    let first = grant_files(&root);
    let mut stepped = first.clone();
    stepped.insert(SEAT.to_string(), offers[0].after.clone());

    let history = Arc::new(Recording {
        inner: InMemoryConfigHistory::default(),
        tracked: Mutex::new(Vec::new()),
        root: root.clone(),
    });
    let w = ConfigWriter::open(&root, history.clone()).unwrap();
    accept_migrations(&w, owner(), offers).expect("the accept applies");

    let tracked = history.tracked.lock().unwrap().clone();
    assert_eq!(tracked.len(), 2, "{tracked:?}");
    assert_eq!(tracked[0].0, SEAT);
    assert_eq!(
        tracked[0].1.as_deref(),
        Some(hash_grant_files(&first).as_str()),
        "the first step: the files as scanned once"
    );
    assert_eq!(tracked[1].0, WORKFLOW);
    assert_eq!(
        tracked[1].1.as_deref(),
        Some(hash_grant_files(&stepped).as_str()),
        "the second step: that scan with the first step applied, not a rescan holding the outside save"
    );
}
