//! Story 5.33 (AD-7, AD-15, AD-16): an accept of config migrations that
//! fails part-way puts the files it wrote back, last one first, and stops at
//! the first it cannot put back. Written before the rollback exists.
//!
//! What these tests pin:
//! - `WriteError::MigrationPutBack { file, cause, left }`: the accept did
//!   not finish at `file`; `left` holds each file that was not put back
//!   (`NotPutBack { file, why }`), empty when every file is as it was;
//! - `NotPutBackWhy::{SavedSince, Refused, StoppedAt}`;
//! - each write keeps its `migration` entry and each return adds one `undo`
//!   entry naming it;
//! - every seat is written before `tools.yaml`, and `tools.yaml` is put back
//!   before any seat;
//! - an accept that gives the project any access carries no tracked hash, so
//!   the approved grant set never follows it.
//!
//! The project is `fixtures/projects/hosts-v1` with a workflow file: `tools.yaml`
//! lists `egress_hosts` and the seat `searcher` can fetch.
#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use am_config::{
    ConfigWriter, FailPoint, NotPutBack, NotPutBackWhy, WriteError, accept_migrations,
    config_files, grant_files, hash_grant_files, held_widenings, load, migration_offers,
};
use am_domain::{
    Actor, ConfigHistory, HistoryEntry, HistoryError, HistoryKind, NewIntent, PendingIntent,
};
use am_testkit::InMemoryConfigHistory;
use common::{copy_of, edit, hosts_of, write};

const TOOLS: &str = "tools.yaml";
const SEARCHER: &str = "seats/searcher.md";
const OWNER: &str = "seats/owner.md";
const QUIET: &str = "seats/quiet.md";
const WORKFLOW: &str = "workflows/digest.yaml";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn read(root: &Path, rel: &str) -> Vec<u8> {
    std::fs::read(root.join(rel)).unwrap()
}

fn all_bytes(root: &Path) -> BTreeMap<String, Vec<u8>> {
    config_files(root)
        .into_iter()
        .map(|f| {
            let b = read(root, &f);
            (f, b)
        })
        .collect()
}

fn project() -> tempfile::TempDir {
    let dir = copy_of("hosts-v1");
    write(
        dir.path(),
        WORKFLOW,
        "schema_version: 1\nname: Digest\nteam: core\nsteps:\n  - id: only\n    seat: searcher\n    instruction: List the new items.\n",
    );
    dir
}

/// What the rig does while the accept runs.
#[derive(Default)]
struct Plan {
    /// The migration write of this file fails there, once.
    fault: Option<(String, FailPoint)>,
    /// When the migration of the first file begins, the second is saved by
    /// somebody else.
    save: Option<(String, String)>,
    /// As `save`, but the second is removed.
    remove: Option<(String, String)>,
    /// This file is changed by somebody else (`Some`: its new text; `None`:
    /// removed) once its own migration write has failed.
    late: Option<(String, Option<String>)>,
    /// This file is saved by somebody once a write of it was given up.
    given_up: Option<String>,
    /// Somebody restores these old bytes just before the app does.
    original: Option<(String, Vec<u8>)>,
    /// History fails once at this file's migration entry: `true` when the
    /// entry was recorded all the same.
    history_fails: Option<(String, bool)>,
    /// The disk refuses to put this file back.
    keep: Option<String>,
    /// The app is killed once this file is written, before its entry.
    kill: Option<String>,
    began: Vec<(HistoryKind, String)>,
    tracked: Vec<Option<String>>,
}

struct Rig {
    inner: Arc<InMemoryConfigHistory>,
    root: PathBuf,
    writer: Mutex<Weak<ConfigWriter>>,
    plan: Mutex<Plan>,
}

impl Rig {
    fn fail_at(&self, at: Option<FailPoint>) {
        if let Some(w) = self.writer.lock().unwrap().upgrade() {
            w.fail_at(at);
        }
    }
}

impl ConfigHistory for Rig {
    fn begin_intent(&self, actor: Actor, intent: NewIntent) -> Result<String, HistoryError> {
        let mut plan = self.plan.lock().unwrap();
        plan.began.push((intent.kind, intent.file.clone()));
        plan.tracked.push(intent.tracked_before_sha256.clone());
        if intent.kind == HistoryKind::Migration {
            if let Some((at, target)) = plan.save.clone()
                && at == intent.file
            {
                let path = self.root.join(&target);
                let mut text = std::fs::read_to_string(&path).unwrap();
                text.push_str("# saved meanwhile\n");
                std::fs::write(&path, text).unwrap();
            }
            if let Some((at, target)) = plan.remove.clone()
                && at == intent.file
            {
                std::fs::remove_file(self.root.join(target)).unwrap();
            }
            if let Some((at, point)) = plan.fault.clone()
                && at == intent.file
            {
                self.fail_at(Some(point));
            }
        } else {
            // As the store does.
            if intent.ref_entry.is_none() {
                return Err(HistoryError::Store("an undo names its entry".into()));
            }
            if let Some((file, bytes)) = plan.original.clone()
                && file == intent.file
            {
                std::fs::write(self.root.join(file), bytes).unwrap();
            }
            if plan.keep.as_ref() == Some(&intent.file) {
                self.fail_at(Some(FailPoint::BeforeRename));
            }
        }
        self.inner.begin_intent(actor, intent)
    }
    fn commit_entry(&self, actor: Actor, intent_id: String) -> Result<HistoryEntry, HistoryError> {
        let file = self
            .inner
            .pending_intents()?
            .into_iter()
            .find(|p| p.id == intent_id)
            .map(|p| p.intent.file);
        let kill = self.plan.lock().unwrap().kill.clone();
        assert!(kill.is_none() || kill != file, "the app is killed here");
        let fails = self.plan.lock().unwrap().history_fails.clone();
        if let Some((at, recorded)) = fails
            && Some(&at) == file.as_ref()
        {
            if recorded {
                self.plan.lock().unwrap().history_fails = None;
                self.inner.commit_entry(actor, intent_id)?;
            }
            return Err(HistoryError::Store("busy".into()));
        }
        self.inner.commit_entry(actor, intent_id)
    }
    fn drop_intent(&self, actor: Actor, intent_id: String) -> Result<(), HistoryError> {
        self.fail_at(None);
        if let Some(file) = self.plan.lock().unwrap().given_up.take() {
            std::fs::write(self.root.join(file), "schema_version: 1\n# theirs\n").unwrap();
        }
        self.inner.drop_intent(actor, intent_id)
    }
    fn reconcile_intent(
        &self,
        actor: Actor,
        intent_id: String,
    ) -> Result<HistoryEntry, HistoryError> {
        self.fail_at(None);
        if self.plan.lock().unwrap().history_fails.take().is_some() {
            return Err(HistoryError::Store("busy".into()));
        }
        self.inner.reconcile_intent(actor, intent_id)
    }
    fn pending_intents(&self) -> Result<Vec<PendingIntent>, HistoryError> {
        let mut plan = self.plan.lock().unwrap();
        if let Some((file, text)) = plan.late.clone()
            && plan.began.contains(&(HistoryKind::Migration, file.clone()))
        {
            plan.late = None;
            let path = self.root.join(file);
            match text {
                Some(text) => std::fs::write(path, text).unwrap(),
                None => std::fs::remove_file(path).unwrap(),
            }
        }
        self.inner.pending_intents()
    }
    fn entries(&self, file: Option<String>) -> Result<Vec<HistoryEntry>, HistoryError> {
        self.inner.entries(file)
    }
    fn entry(&self, id: String) -> Result<Option<HistoryEntry>, HistoryError> {
        self.inner.entry(id)
    }
}

fn rig(root: &Path, plan: Plan) -> (Arc<ConfigWriter>, Arc<Rig>) {
    let rig = Arc::new(Rig {
        inner: Arc::new(InMemoryConfigHistory::default()),
        root: root.to_path_buf(),
        writer: Mutex::new(Weak::new()),
        plan: Mutex::new(plan),
    });
    let w = Arc::new(ConfigWriter::open(root, rig.clone()).unwrap());
    *rig.writer.lock().unwrap() = Arc::downgrade(&w);
    (w, rig)
}

/// The accept that does not finish: where, and what was not put back.
fn unfinished(root: &Path, w: &ConfigWriter) -> (String, Vec<NotPutBack>) {
    match accept_migrations(w, owner(), migration_offers(root).unwrap()) {
        Err(WriteError::MigrationPutBack { file, left, .. }) => (file, left),
        other => panic!("expected MigrationPutBack, got {other:?}"),
    }
}

/// The write order of the project's files.
fn order(root: &Path) -> Vec<String> {
    migration_offers(root)
        .unwrap()
        .into_iter()
        .map(|o| o.file)
        .collect()
}

fn kinds_of(history: &InMemoryConfigHistory, file: &str) -> Vec<HistoryKind> {
    history
        .entries(Some(file.to_string()))
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect()
}

/// The project's bytes after an accept nothing cut.
fn uncut() -> BTreeMap<String, Vec<u8>> {
    let dir = project();
    let (w, _) = rig(dir.path(), Plan::default());
    accept_migrations(&w, owner(), migration_offers(dir.path()).unwrap()).unwrap();
    all_bytes(dir.path())
}

#[test]
fn a_fault_at_each_file_leaves_every_file_as_it_was_with_both_entries_in_history() {
    for point in [FailPoint::BeforeRename, FailPoint::AfterRename] {
        for (k, at) in order(project().path()).into_iter().enumerate() {
            let dir = project();
            let root = dir.path();
            let before = all_bytes(root);
            let files = order(root);
            let (w, rig) = rig(
                root,
                Plan {
                    fault: Some((at.clone(), point)),
                    ..Plan::default()
                },
            );

            let (file, left) = unfinished(root, &w);

            assert_eq!(file, at, "{point:?}");
            assert!(left.is_empty(), "{point:?} at {at}: {left:?}");
            assert_eq!(all_bytes(root), before, "{point:?} at {at}");
            let written = if point == FailPoint::AfterRename {
                k + 1
            } else {
                k
            };
            for (i, f) in files.iter().enumerate() {
                let expected = if i < written {
                    vec![HistoryKind::Migration, HistoryKind::Undo]
                } else {
                    Vec::new()
                };
                assert_eq!(kinds_of(&rig.inner, f), expected, "{point:?} at {at}: {f}");
                let entries = rig.inner.entries(Some(f.clone())).unwrap();
                if let [there, back] = entries.as_slice() {
                    assert_eq!(back.ref_entry.as_ref(), Some(&there.id), "{f}");
                    assert_eq!(back.after, before[f], "{f}");
                    assert_eq!(back.who(), "You (Owner)", "{f}");
                }
            }
            assert!(rig.inner.pending_intents().unwrap().is_empty());
            // Nothing is lost: the same accept then goes through.
            w.fail_at(None);
            rig.plan.lock().unwrap().fault = None;
            accept_migrations(&w, owner(), migration_offers(root).unwrap()).unwrap();
            assert_eq!(all_bytes(root), uncut(), "{point:?} at {at}");
        }
    }
}

#[test]
fn a_write_the_disk_refuses_is_named_with_its_cause() {
    use std::os::unix::fs::PermissionsExt;
    let dir = project();
    let root = dir.path();
    let before = all_bytes(root);
    let folder = root.join("workflows");
    let mode = |m| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let (w, _) = rig(root, Plan::default());

    let err = accept_migrations(&w, owner(), migration_offers(root).unwrap()).unwrap_err();
    mode(0o755);

    let WriteError::MigrationPutBack { file, cause, left } = err else {
        panic!("expected MigrationPutBack, got {err:?}");
    };
    assert_eq!(file, WORKFLOW);
    assert!(left.is_empty(), "{left:?}");
    assert!(
        matches!(&*cause, WriteError::Io { source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied),
        "{cause:?}"
    );
    assert_eq!(all_bytes(root), before);
}

#[test]
fn an_outside_save_is_kept_and_the_files_before_it_stay_updated() {
    let files = order(project().path());
    for (k, saved) in files.iter().enumerate().take(files.len() - 1) {
        let dir = project();
        let root = dir.path();
        let before = all_bytes(root);
        let offers = migration_offers(root).unwrap();
        let (w, _) = rig(
            root,
            Plan {
                fault: Some((WORKFLOW.into(), FailPoint::AfterRename)),
                save: Some((WORKFLOW.into(), saved.clone())),
                ..Plan::default()
            },
        );

        let (file, mut left) = unfinished(root, &w);

        assert_eq!(file, WORKFLOW);
        // The file that could not be put back comes first, then those never
        // reached, back to the first one written.
        assert_eq!(left[0].file, *saved);
        left.reverse();
        let named: Vec<&str> = left.iter().map(|l| l.file.as_str()).collect();
        assert_eq!(named, files[..=k], "saved {saved}");
        for (i, f) in files.iter().enumerate() {
            let now = read(root, f);
            if i < k {
                assert_eq!(now, offers[i].after, "{f} was written before {saved}");
                assert!(
                    matches!(&left[i].why, NotPutBackWhy::StoppedAt { file } if file == saved),
                    "{:?}",
                    left[i]
                );
            } else if i == k {
                let mut kept = offers[i].after.clone();
                kept.extend_from_slice(b"# saved meanwhile\n");
                assert_eq!(now, kept, "the save of {f} stands");
                assert!(matches!(left[i].why, NotPutBackWhy::SavedSince));
            } else {
                assert_eq!(now, before[f], "{f} was written after {saved}");
            }
        }
    }
}

/// Review round 1: the file whose write failed after its rename is one the
/// accept wrote. Changed by somebody since, it stops the return like any
/// other, so no seat goes back while `tools.yaml` stays new.
#[test]
fn a_change_of_the_file_that_failed_after_its_rename_stops_the_return_there() {
    for text in [Some("schema_version: 2\n# theirs\n".to_string()), None] {
        for (k, at) in order(project().path()).into_iter().enumerate() {
            let dir = project();
            let root = dir.path();
            let before = all_bytes(root);
            let offers = migration_offers(root).unwrap();
            let (w, _) = rig(
                root,
                Plan {
                    fault: Some((at.clone(), FailPoint::AfterRename)),
                    late: Some((at.clone(), text.clone())),
                    ..Plan::default()
                },
            );

            let (file, left) = unfinished(root, &w);

            assert_eq!(file, at);
            assert_eq!(left.len(), k + 1, "{at}: {left:?}");
            assert!(
                matches!(left[0].why, NotPutBackWhy::SavedSince),
                "{at}: {left:?}"
            );
            assert_eq!(left[0].file, at);
            let theirs = std::fs::read_to_string(root.join(&at)).ok();
            assert_eq!(theirs, text, "what somebody did with {at} stands");
            for (i, o) in offers.iter().enumerate() {
                if i < k {
                    assert_eq!(read(root, &o.file), o.after, "{} before {at}", o.file);
                } else if i > k {
                    assert_eq!(
                        read(root, &o.file),
                        before[&o.file],
                        "{} after {at}",
                        o.file
                    );
                }
            }
        }
    }
}

#[test]
fn a_file_removed_while_the_others_are_written_is_a_change_not_a_disk_refusal() {
    let dir = project();
    let root = dir.path();
    let before = all_bytes(root);
    let (w, _) = rig(
        root,
        Plan {
            remove: Some((SEARCHER.into(), WORKFLOW.into())),
            ..Plan::default()
        },
    );

    let err = accept_migrations(&w, owner(), migration_offers(root).unwrap()).unwrap_err();

    let WriteError::MigrationPutBack { file, cause, left } = err else {
        panic!("expected MigrationPutBack, got {err:?}");
    };
    assert_eq!(file, WORKFLOW);
    assert!(left.is_empty(), "{left:?}");
    assert!(
        matches!(&*cause, WriteError::ChangedSince { .. }),
        "{cause:?}"
    );
    let mut expected = before;
    expected.remove(WORKFLOW);
    assert_eq!(all_bytes(root), expected);
}

/// Review round 2: a file the app never wrote does not stop the return of
/// the ones it did.
#[test]
fn a_file_removed_just_before_its_own_write_lets_the_others_go_back() {
    let dir = project();
    let root = dir.path();
    let mut expected = all_bytes(root);
    let (w, _) = rig(
        root,
        Plan {
            remove: Some((WORKFLOW.into(), WORKFLOW.into())),
            ..Plan::default()
        },
    );

    let (file, left) = unfinished(root, &w);

    assert_eq!(file, WORKFLOW);
    assert!(left.is_empty(), "{left:?}");
    expected.remove(WORKFLOW);
    assert_eq!(all_bytes(root), expected);
}

/// Review round 2: the disk refused the write, and then somebody saved the
/// file: it is not as it was, so the cause says that it changed.
#[test]
fn a_save_after_a_refused_write_is_said_as_a_change() {
    use std::os::unix::fs::PermissionsExt;
    let dir = project();
    let root = dir.path();
    let mut expected = all_bytes(root);
    let offers = migration_offers(root).unwrap();
    let (w, _) = rig(
        root,
        Plan {
            given_up: Some(WORKFLOW.into()),
            ..Plan::default()
        },
    );
    let folder = root.join("workflows");
    let mode = |m| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let err = accept_migrations(&w, owner(), offers).unwrap_err();
    mode(0o755);

    let WriteError::MigrationPutBack { cause, left, .. } = err else {
        panic!("expected MigrationPutBack, got {err:?}");
    };
    assert!(left.is_empty(), "{left:?}");
    assert!(
        matches!(&*cause, WriteError::ChangedSince { .. }),
        "{cause:?}"
    );
    expected.insert(WORKFLOW.into(), b"schema_version: 1\n# theirs\n".to_vec());
    assert_eq!(all_bytes(root), expected);
}

/// Review round 2: History fails once after a file's rename, whether or not
/// the entry was recorded; the file still goes back, naming its migration.
#[test]
fn a_file_history_failed_on_once_is_put_back_with_the_others() {
    for recorded in [false, true] {
        for at in order(project().path()) {
            let dir = project();
            let root = dir.path();
            let before = all_bytes(root);
            let (w, rig) = rig(
                root,
                Plan {
                    history_fails: Some((at.clone(), recorded)),
                    ..Plan::default()
                },
            );

            let (file, left) = unfinished(root, &w);

            assert_eq!(file, at);
            assert!(left.is_empty(), "{at}, recorded {recorded}: {left:?}");
            assert_eq!(all_bytes(root), before, "{at}, recorded {recorded}");
            let entries = rig.inner.entries(Some(at.clone())).unwrap();
            let [there, back] = entries.as_slice() else {
                panic!("{at}, recorded {recorded}: {entries:?}");
            };
            assert_eq!(back.ref_entry.as_ref(), Some(&there.id));
        }
    }
}

/// Review round 2: a file somebody restored first is as it was.
#[test]
fn a_file_somebody_restored_first_does_not_stop_the_return() {
    let dir = project();
    let root = dir.path();
    let before = all_bytes(root);
    let (w, _) = rig(
        root,
        Plan {
            fault: Some((WORKFLOW.into(), FailPoint::BeforeRename)),
            original: Some((TOOLS.into(), before[TOOLS].clone())),
            ..Plan::default()
        },
    );

    let (_, left) = unfinished(root, &w);

    assert!(left.is_empty(), "{left:?}");
    assert_eq!(all_bytes(root), before);
}

/// Review round 2: an Undo of the return would give `tools.yaml` its new
/// version alone, and the hosts would be in neither place.
#[test]
fn no_undo_or_restore_updates_one_file_past_the_accept() {
    let dir = project();
    let root = dir.path();
    let before = all_bytes(root);
    let (w, rig) = rig(
        root,
        Plan {
            fault: Some((WORKFLOW.into(), FailPoint::BeforeRename)),
            ..Plan::default()
        },
    );
    unfinished(root, &w);
    let entries = rig.inner.entries(Some(TOOLS.into())).unwrap();
    let [there, back] = entries.as_slice() else {
        panic!("{entries:?}");
    };

    for err in [
        w.undo(owner(), &back.id).unwrap_err(),
        w.restore(owner(), &there.id).unwrap_err(),
    ] {
        assert!(err.to_string().contains("its version alone"), "{err}");
    }

    assert_eq!(all_bytes(root), before);
}

#[test]
fn an_accept_from_an_assistant_patch_writes_nothing() {
    let dir = project();
    let root = dir.path();
    let before = all_bytes(root);
    let (w, rig) = rig(root, Plan::default());
    let actor = Actor::Assistant {
        proposal: uuid::Uuid::now_v7(),
    };

    let err = accept_migrations(&w, actor, migration_offers(root).unwrap()).unwrap_err();

    assert!(matches!(err, WriteError::NotOwner { .. }), "{err:?}");
    assert_eq!(all_bytes(root), before);
    assert!(rig.plan.lock().unwrap().began.is_empty());
}

#[test]
fn tools_yaml_that_cannot_be_put_back_leaves_the_seat_its_hosts() {
    for saved in [false, true] {
        let dir = project();
        let root = dir.path();
        let (w, rig) = rig(
            root,
            Plan {
                fault: Some((WORKFLOW.into(), FailPoint::BeforeRename)),
                keep: (!saved).then(|| TOOLS.to_string()),
                save: saved.then(|| (WORKFLOW.to_string(), TOOLS.to_string())),
                ..Plan::default()
            },
        );

        let (_, left) = unfinished(root, &w);

        assert_eq!(left.len(), order(project().path()).len() - 1, "{left:?}");
        let tools = left.iter().find(|l| l.file == TOOLS).expect("tools.yaml");
        if saved {
            assert!(matches!(tools.why, NotPutBackWhy::SavedSince), "{tools:?}");
        } else {
            assert!(
                matches!(tools.why, NotPutBackWhy::Refused { .. }),
                "{tools:?}"
            );
        }
        let seat = String::from_utf8(read(root, SEARCHER)).unwrap();
        assert!(seat.contains("- docs.example.org"), "{seat}");

        // What is left can be finished, and ends as an uncut accept does.
        w.fail_at(None);
        *rig.plan.lock().unwrap() = Plan::default();
        accept_migrations(&w, owner(), migration_offers(root).unwrap()).unwrap();
        let snap = load(root).unwrap().snapshot.expect("the project loads");
        assert_eq!(hosts_of(&snap, "searcher"), ["docs.example.org"]);
        assert_eq!(hosts_of(&snap, "owner"), ["docs.example.org"]);
        assert!(hosts_of(&snap, "quiet").is_empty());
        for f in [SEARCHER, OWNER, QUIET, WORKFLOW] {
            assert_eq!(read(root, f), uncut()[f], "{f}");
        }
    }
}

#[test]
fn every_seat_is_written_before_tools_yaml_and_tools_yaml_is_put_back_before_any_seat() {
    let dir = project();
    let root = dir.path();
    let (w, rig) = rig(
        root,
        Plan {
            fault: Some((WORKFLOW.into(), FailPoint::BeforeRename)),
            ..Plan::default()
        },
    );
    // Whatever order the caller hands the offers in.
    let mut offers = migration_offers(root).unwrap();
    offers.reverse();

    accept_migrations(&w, owner(), offers).unwrap_err();

    let began = rig.plan.lock().unwrap().began.clone();
    let place = |kind, file: &str| {
        began
            .iter()
            .position(|(k, f)| *k == kind && f == file)
            .unwrap_or_else(|| panic!("no {kind:?} of {file}: {began:?}"))
    };
    for seat in [SEARCHER, OWNER, QUIET] {
        assert!(place(HistoryKind::Migration, seat) < place(HistoryKind::Migration, TOOLS));
        assert!(place(HistoryKind::Undo, TOOLS) < place(HistoryKind::Undo, seat));
    }
}

#[test]
fn a_kill_after_each_file_leaves_offers_that_end_with_the_same_bytes() {
    let whole = uncut();
    for at in order(project().path()) {
        let dir = project();
        let root = dir.path();
        let (w, rig) = rig(
            root,
            Plan {
                kill: Some(at.clone()),
                ..Plan::default()
            },
        );
        let offers = migration_offers(root).unwrap();
        let died = catch_unwind(AssertUnwindSafe(|| accept_migrations(&w, owner(), offers)));
        assert!(died.is_err(), "killed at {at}");

        // The next start: what was written is recorded, the rest is offered.
        let again = ConfigWriter::open(root, rig.inner.clone()).unwrap();
        again
            .reconcile(Actor::System {
                component: "config-writer".into(),
            })
            .unwrap();
        assert_eq!(kinds_of(&rig.inner, &at), [HistoryKind::Migration]);
        let rest = migration_offers(root).unwrap();
        assert!(rest.iter().all(|o| o.file != at));
        if !rest.is_empty() {
            assert!(load(root).unwrap().snapshot.is_none(), "still held");
            accept_migrations(&again, owner(), rest).unwrap();
        }
        assert_eq!(all_bytes(root), whole, "killed at {at}");
    }
}

/// The accept gives two seats a host, so no step says what it was judged
/// against, and the approved set cannot follow it; the hold then lists
/// exactly the hosts, read against the files as they were approved.
#[test]
fn an_accept_that_widens_carries_no_tracked_hash_and_the_hold_names_the_hosts() {
    let dir = project();
    let root = dir.path();
    let approved = grant_files(root);
    let (w, rig) = rig(root, Plan::default());

    accept_migrations(&w, owner(), migration_offers(root).unwrap()).unwrap();

    let tracked = rig.plan.lock().unwrap().tracked.clone();
    assert!(tracked.iter().all(Option::is_none), "{tracked:?}");
    let snap = load(root).unwrap().snapshot.unwrap();
    let held: Vec<String> = held_widenings(root, Some(&approved), &snap)
        .into_iter()
        .map(|w| w.sentence)
        .collect();
    assert_eq!(
        held,
        [
            "Lets seat owner reach docs.example.org.",
            "Lets seat searcher reach docs.example.org."
        ]
    );
}

#[test]
fn an_accept_that_grants_nothing_new_carries_the_hash_and_nothing_is_held() {
    let dir = project();
    let root = dir.path();
    // Only an entry the step drops: no seat gains a host.
    edit(root, TOOLS, "  - docs.example.org\n", "");
    let approved = grant_files(root);
    let (w, rig) = rig(root, Plan::default());

    accept_migrations(&w, owner(), migration_offers(root).unwrap()).unwrap();

    let tracked = rig.plan.lock().unwrap().tracked.clone();
    assert_eq!(tracked[0], Some(hash_grant_files(&approved)));
    assert!(tracked.iter().all(Option::is_some));
    let snap = load(root).unwrap().snapshot.unwrap();
    assert!(held_widenings(root, Some(&approved), &snap).is_empty());
}
