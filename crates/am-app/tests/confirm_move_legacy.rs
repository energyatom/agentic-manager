//! Story 5.42 (AD-32, DR-512): Confirm move writes its audit entry before it
//! re-points the project, also while the project still holds an old runtime
//! folder or a move out of it was not finished. A stop before the entry
//! changes nothing the decision is about; a stop after it is finished by the
//! next start, which asks nothing again.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use am_app::runtime::testing::{FailPoint, fail_at};
use am_app::runtime::{
    Action, DecideRefusal, DecideRefusalKind, Held, Look, OpenRequest, Opened, Places, Prompt,
    Reason, open_or_hold, open_project, records,
};
use am_domain::runtime::{LEGACY_COPY_PREFIX, OPEN_MARKER, legacy_dir, open_marker};
use am_domain::{MacId, ProjectId, RuntimeLayout};
use am_store::legacy::{self, FailPoint as MoveStop};
use am_store::{Reader, SCHEMA_VERSION};
use am_testkit::{FakeProjectIdentity, copy_tree};
use serde_json::Value;

/// How far the old folder's move out of `a` was when its disk went away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Old {
    /// Not begun: `b` holds the old folder.
    Whole,
    /// Stopped once the files were copied: `b` holds the old folder.
    Copied,
    /// Stopped once it had left the project: `b` holds none.
    Gone,
    /// The same, and `b` was copied before, so it still holds one.
    GoneButInB,
}

/// Nobody is asked anything.
struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, question: &str) -> bool {
        panic!("nothing is asked: {question}")
    }
}

struct Env {
    _dir: tempfile::TempDir,
    places: Places,
    fake: FakeProjectIdentity,
    id: ProjectId,
    a: PathBuf,
    b: PathBuf,
    /// How many old folders are kept in the end: `b`'s, and what the stopped
    /// move had taken of `a`'s.
    kept: usize,
}

/// The project at `a`, whose disk is away, and its copy `b`.
fn env(old: Old) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    let id = ProjectId::mint();
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    let old_dir = legacy_dir(&a);
    std::fs::create_dir_all(old_dir.join("knowledge/seat-one")).unwrap();
    std::fs::set_permissions(&old_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(
        a.join("company.yaml"),
        format!(
            "schema_version: 1\nproject_id: {id}\nname: Example\ntimezone: UTC\ncurrency: EUR\n"
        ),
    )
    .unwrap();
    std::fs::write(old_dir.join("knowledge/seat-one/guide.md"), "# Guide\n").unwrap();
    let db = old_dir.join("state.db");
    am_store::testing::database_at_version(&db, SCHEMA_VERSION - 1).unwrap();
    am_store::testing::insert_fixture_trigger(&db, "old-row").unwrap();
    let a = a.canonicalize().unwrap();
    if old != Old::Gone {
        copy_tree(&a, &b);
    }
    let fake = FakeProjectIdentity::new("Test Mac");
    match old {
        Old::Whole => fail_at(Some(FailPoint::AfterRootRecord)),
        Old::Copied => legacy::testing::fail_at(Some(MoveStop::AfterCopy)),
        Old::Gone | Old::GoneButInB => legacy::testing::fail_at(Some(MoveStop::AfterRename)),
    }
    let stopped = open_project(&places, &fake, &request(&a), &mut NoPrompt);
    assert!(stopped.is_err(), "the first open stops part-way");
    drop(stopped);
    no_faults();
    if old == Old::Gone {
        copy_tree(&a, &b);
    }
    fake.unmount(&FakeProjectIdentity::identity_of(&a).unwrap().volume);
    Env {
        _dir: dir,
        places,
        fake,
        id,
        b: b.canonicalize().unwrap(),
        a,
        kept: match old {
            Old::Whole | Old::Gone => 1,
            Old::Copied | Old::GoneButInB => 2,
        },
    }
}

fn no_faults() {
    fail_at(None);
    legacy::testing::fail_at(None);
}

fn request(root: &Path) -> OpenRequest {
    OpenRequest {
        root: root.to_path_buf(),
        confirm_move: false,
        take_over: false,
    }
}

/// What the decision is about, byte for byte: the project folder (its
/// `company.yaml`, the marker, the old folder), the root record, the index.
type State = (BTreeMap<PathBuf, Vec<u8>>, Vec<u8>, Vec<u8>);

impl Env {
    fn layout(&self) -> RuntimeLayout {
        self.places.base.project(&self.id)
    }

    fn held(&self, root: &Path) -> Held {
        match open_or_hold(&self.places, &self.fake, &request(root), &mut NoPrompt) {
            Ok(Look::Held(held)) => *held,
            Ok(Look::Open(_)) => panic!("it opened"),
            Err(e) => panic!("refused: {e}"),
        }
    }

    fn decide(&self, held: &mut Held, action: Action) -> Result<Option<Opened>, DecideRefusal> {
        let shown = held.shown();
        held.decide(&self.fake, action, &shown)
    }

    /// `b`, held because the recorded disk is away.
    fn away(&self) -> Held {
        let held = self.held(&self.b);
        assert!(matches!(held.reason(), Some(Reason::DiskAway { .. })));
        held
    }

    /// A start on `root` with nobody to ask.
    fn start(&self, root: &Path) -> Opened {
        open_project(&self.places, &self.fake, &request(root), &mut NoPrompt)
            .unwrap_or_else(|e| panic!("not opened: {e}"))
    }

    fn recorded(&self) -> PathBuf {
        let mut all = records(&self.places.base);
        assert_eq!(all.len(), 1, "{all:?}");
        all.remove(0).root.path
    }

    fn state(&self) -> State {
        (
            files(&self.b),
            std::fs::read(self.layout().root_record()).unwrap(),
            std::fs::read(self.places.base.root_index()).unwrap(),
        )
    }

    /// `b` is the project now, with its old state and one entry for the
    /// decision and one for the old folder.
    fn assert_moved(&self, o: &Opened, what: &str) {
        assert_eq!(o.project_id, self.id, "{what}");
        assert_eq!(self.recorded(), self.b, "{what}");
        let reader = o.store.reader().unwrap();
        assert!(has_row(o, "old-row"), "{what}: no state is lost");
        assert_eq!(reader.verify_audit_chain().unwrap(), None, "{what}");
        assert_one_entry(&reader, &self.a, what);
        assert_eq!(entries(&reader, "project.legacy_moved").len(), 1, "{what}");
        assert!(!legacy_dir(&self.b).exists(), "{what}");
        assert_eq!(
            names(&self.b),
            [OPEN_MARKER, "company.yaml"],
            "{what}: only the marker is added"
        );
        let mut kept = names(o.layout.dir());
        kept.retain(|n| n.starts_with(LEGACY_COPY_PREFIX));
        assert_eq!(kept.len(), self.kept, "{what}: {kept:?}");
        let kept = o.layout.dir().join(&kept[0]);
        assert!(kept.join("state.db").is_file(), "{what}");
        let guide = o.layout.knowledge("seat-one").join("guide.md");
        assert_eq!(
            std::fs::read_to_string(guide).unwrap(),
            "# Guide\n",
            "{what}"
        );
        let journal = legacy::read_journal(&o.layout).unwrap().unwrap();
        assert!(!journal.unfinished(), "{what}");
    }
}

fn has_row(o: &Opened, id: &str) -> bool {
    o.store.reader().unwrap().trigger(id).unwrap().is_some()
}

fn entries(reader: &Reader, action: &str) -> Vec<Value> {
    let mut out = Vec::new();
    reader.export_audit_jsonl(&mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|e| e["action"] == action)
        .collect()
}

/// The owner's one entry for the move away from `from`.
fn assert_one_entry(reader: &Reader, from: &Path, what: &str) {
    let found = entries(reader, "project.moved");
    assert_eq!(found.len(), 1, "{what}: {found:#?}");
    assert_eq!(found[0]["actor"]["person"], "owner", "{what}");
    assert_eq!(found[0]["args"]["reason"], "disk-away", "{what}");
    assert_eq!(
        found[0]["args"]["old_root"],
        from.display().to_string(),
        "{what}"
    );
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() {
            out.extend(files(&path));
        } else {
            out.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    out
}

fn failed(r: Result<Option<Opened>, DecideRefusal>, what: &str) {
    match r {
        Ok(_) => panic!("{what}: the decision must stop"),
        Err(e) => assert_eq!(e.kind, DecideRefusalKind::Failed, "{what}: {}", e.words),
    }
}

// ------------------------------------------------- a stop before the entry

/// The ticket's first test: nothing is re-pointed before the entry stands,
/// and the same decision works afterwards.
fn a_fault_before_the_entry_changes_nothing(old: Old) {
    let e = env(old);
    let before = e.state();
    let mut held = e.away();
    fail_at(Some(FailPoint::BeforeDecisionAudit));
    let r = e.decide(&mut held, Action::ConfirmMove);
    no_faults();
    assert_eq!(
        e.recorded(),
        e.a,
        "{old:?}: the root record was re-pointed before its audit entry"
    );
    assert!(e.state() == before, "{old:?}: something else changed");
    failed(r, "before the entry");
    let o = e
        .decide(&mut held, Action::ConfirmMove)
        .unwrap_or_else(|e| panic!("refused: {}", e.words))
        .expect("it opens");
    e.assert_moved(&o, "the second try");
}

#[test]
fn a_fault_before_the_entry_changes_nothing_with_an_old_folder() {
    a_fault_before_the_entry_changes_nothing(Old::Whole);
}

#[test]
fn a_fault_before_the_entry_changes_nothing_with_a_move_stopped_after_its_copy() {
    a_fault_before_the_entry_changes_nothing(Old::Copied);
}

#[test]
fn a_fault_before_the_entry_changes_nothing_with_a_move_stopped_after_its_rename() {
    a_fault_before_the_entry_changes_nothing(Old::Gone);
    a_fault_before_the_entry_changes_nothing(Old::GoneButInB);
}

/// A decision that did not take effect leaves nothing of `b` in the project
/// at `a` when its disk is back.
#[test]
fn a_decision_that_stopped_before_its_entry_leaves_the_recorded_project_its_own_state() {
    for old in [Old::Whole, Old::Copied] {
        let e = env(old);
        let db = legacy_dir(&e.b).join("state.db");
        am_store::testing::insert_fixture_trigger(&db, "row-of-b").unwrap();
        let mut held = e.away();
        fail_at(Some(FailPoint::BeforeDecisionAudit));
        failed(e.decide(&mut held, Action::ConfirmMove), "before the entry");
        no_faults();
        drop(held);
        e.fake
            .mount(&FakeProjectIdentity::identity_of(&e.a).unwrap().volume);
        let o = e.start(&e.a);
        assert_eq!(e.recorded(), e.a, "{old:?}");
        assert!(has_row(&o, "old-row"), "{old:?}");
        assert!(!has_row(&o, "row-of-b"), "{old:?}");
        let reader = o.store.reader().unwrap();
        assert!(entries(&reader, "project.moved").is_empty(), "{old:?}");
    }
}

/// Another Mac's marker in the folder too: both decisions wait for the entry.
#[test]
fn with_another_macs_marker_too_nothing_changes_before_the_entry() {
    let e = env(Old::Whole);
    std::fs::write(
        open_marker(&e.b),
        format!(
            "mac_name: Studio Mac\nmac_id: {}\npid: 7\nopened_at: 2026-11-21T14:02:00.000Z\n",
            MacId::mint()
        ),
    )
    .unwrap();
    let before = e.state();
    let mut held = e.away();
    let next = e.decide(&mut held, Action::ConfirmMove);
    assert!(next.is_ok_and(|o| o.is_none()), "the marker is asked next");
    fail_at(Some(FailPoint::BeforeDecisionAudit));
    let r = e.decide(&mut held, Action::OpenHere);
    no_faults();
    assert_eq!(e.recorded(), e.a);
    assert!(e.state() == before, "something else changed");
    failed(r, "before the entry");
    let o = e
        .decide(&mut held, Action::OpenHere)
        .unwrap_or_else(|e| panic!("refused: {}", e.words))
        .expect("it opens");
    e.assert_moved(&o, "both decided");
    let reader = o.store.reader().unwrap();
    assert_eq!(entries(&reader, "project.taken_over").len(), 1);
}

/// Review round 1: nor a file that only `b` had, also when the copy itself
/// was the last thing done.
#[test]
fn a_file_only_the_abandoned_folder_had_does_not_stay_in_the_project() {
    let e = env(Old::Whole);
    std::fs::write(legacy_dir(&e.b).join("knowledge/seat-one/b.md"), "of b").unwrap();
    let in_store = e.layout().knowledge("seat-one").join("b.md");
    for in_the_copy in [true, false] {
        let mut held = e.away();
        if in_the_copy {
            legacy::testing::fail_at(Some(MoveStop::AfterCopy));
        } else {
            fail_at(Some(FailPoint::BeforeDecisionAudit));
        }
        failed(e.decide(&mut held, Action::ConfirmMove), "before the entry");
        no_faults();
        assert_eq!(e.recorded(), e.a);
        assert!(in_store.is_file(), "the abandoned copy");
    }
    e.fake
        .mount(&FakeProjectIdentity::identity_of(&e.a).unwrap().volume);
    let o = e.start(&e.a);
    assert!(!in_store.exists());
    assert!(has_row(&o, "old-row"));
}

/// Review round 1: a decision abandoned for `b` does not keep a folder that
/// never had an old one closed.
#[test]
fn an_abandoned_decision_does_not_block_a_folder_without_an_old_one() {
    let e = env(Old::Whole);
    std::fs::remove_dir_all(legacy_dir(&e.a)).unwrap();
    let mut held = e.away();
    fail_at(Some(FailPoint::BeforeDecisionAudit));
    failed(e.decide(&mut held, Action::ConfirmMove), "before the entry");
    no_faults();
    drop(held);
    // The folder it was for still has to have its own: it is not dropped.
    let aside = e.b.with_file_name("aside");
    std::fs::rename(legacy_dir(&e.b), &aside).unwrap();
    let mut held = e.away();
    let r = e.decide(&mut held, Action::ConfirmMove);
    assert!(r.is_err_and(|r| r.words.contains("put it back")));
    std::fs::rename(&aside, legacy_dir(&e.b)).unwrap();
    drop(held);
    e.fake
        .mount(&FakeProjectIdentity::identity_of(&e.a).unwrap().volume);
    let o = e.start(&e.a);
    assert_eq!(e.recorded(), e.a);
    assert!(!has_row(&o, "old-row"), "the store of b is not a's");
}

// -------------------------------------------------- a stop after the entry

/// Stops the decision for `old` at `stop`, once its entry stands.
fn stopped_after(old: Old, stop: impl Fn()) -> Env {
    let e = env(old);
    let mut held = e.away();
    stop();
    let r = e.decide(&mut held, Action::ConfirmMove);
    no_faults();
    failed(r, "after the entry");
    e
}

fn before_the_record() {
    fail_at(Some(FailPoint::AfterDecisionAudit));
}

#[test]
fn the_entry_is_in_the_store_before_the_root_record_names_the_new_folder() {
    for old in [Old::Whole, Old::Copied, Old::Gone, Old::GoneButInB] {
        let e = env(old);
        let before = e.state();
        let mut held = e.away();
        before_the_record();
        let r = e.decide(&mut held, Action::ConfirmMove);
        no_faults();
        failed(r, "after the entry");
        let reader = Reader::open(&e.layout().state_db()).unwrap();
        assert_one_entry(&reader, &e.a, "the entry stands");
        assert_eq!(e.recorded(), e.a, "{old:?}");
        assert!(e.state() == before, "{old:?}: something else changed");
    }
}

/// No state lost, no second entry, no second question.
#[test]
fn a_stop_after_each_later_step_is_finished_by_the_next_start() {
    let stops: [(&str, fn()); 4] = [
        ("before the record", before_the_record),
        ("after the record", || {
            fail_at(Some(FailPoint::AfterDecisionRecord))
        }),
        ("after the rename", || {
            legacy::testing::fail_at(Some(MoveStop::AfterRename))
        }),
        ("after the move", || {
            fail_at(Some(FailPoint::AfterLegacyMove))
        }),
    ];
    for old in [Old::Whole, Old::Copied, Old::Gone, Old::GoneButInB] {
        for (name, stop) in stops {
            let what = format!("{old:?}, {name}");
            let e = stopped_after(old, stop);
            let o = e.start(&e.b);
            e.assert_moved(&o, &what);
            drop(o);
            e.assert_moved(&e.start(&e.b), &format!("{what}, opened again"));
        }
    }
}

/// The page that is still open is told the project is open now.
#[test]
fn deciding_again_after_a_stop_opens_the_project_without_a_second_entry() {
    let e = env(Old::Whole);
    let mut held = e.away();
    before_the_record();
    failed(e.decide(&mut held, Action::ConfirmMove), "after the entry");
    no_faults();
    let Err(again) = e.decide(&mut held, Action::ConfirmMove) else {
        panic!("it is decided already");
    };
    assert_eq!(again.kind, DecideRefusalKind::Changed);
    let o = again.opened.expect("nothing keeps it closed");
    e.assert_moved(&o, "decided again");
}

/// The decision stands once its entry does: the folder it left is a copy
/// when its disk is back, and does not take the store with the entry away.
#[test]
fn the_folder_it_left_is_a_copy_once_the_entry_stands() {
    let e = stopped_after(Old::Whole, before_the_record);
    e.fake
        .mount(&FakeProjectIdentity::identity_of(&e.a).unwrap().volume);
    let held = e.held(&e.a);
    let Some(Reason::Copy { original, .. }) = held.reason() else {
        panic!("{:?}", held.reason());
    };
    assert_eq!(original.path, e.b);
    drop(held);
    assert!(legacy_dir(&e.a).join("state.db").is_file(), "not touched");
    e.assert_moved(&e.start(&e.b), "after the disk came back");
}

/// Review round 1: another project's decision that cannot be finished is
/// that project's trouble alone.
#[test]
fn a_decision_that_cannot_be_finished_blocks_no_other_project() {
    let e = stopped_after(Old::Whole, before_the_record);
    let journal = e.layout().legacy_journal();
    let text = std::fs::read_to_string(&journal).unwrap();
    let line = text.lines().find(|l| l.starts_with("decision: ")).unwrap();
    let id = line.split(' ').nth(1).unwrap();
    std::fs::write(&journal, text.replace(line, &format!("decision: {id} 00"))).unwrap();
    let other = e.b.with_file_name("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(
        other.join("company.yaml"),
        "schema_version: 1\nname: Other\ntimezone: UTC\ncurrency: EUR\n",
    )
    .unwrap();
    e.start(&other);
    let r = open_project(&e.places, &e.fake, &request(&e.b), &mut NoPrompt);
    assert!(r.is_err_and(|r| r.0.contains("cannot be read")));
}

// --------------------------------------------------------------- no fault

/// Review round 1: `a`'s old folder was kept already, and `b` holds another
/// one with other bytes: both are kept, neither is written over.
#[test]
fn a_second_old_folder_is_kept_beside_the_first() {
    let e = env(Old::GoneButInB);
    let guide = "knowledge/seat-one/guide.md";
    std::fs::write(legacy_dir(&e.b).join(guide), "# Of b\n").unwrap();
    let mut held = e.away();
    let o = e
        .decide(&mut held, Action::ConfirmMove)
        .unwrap_or_else(|e| panic!("refused: {}", e.words))
        .expect("it opens");
    e.assert_moved(&o, "both kept");
    let mut kept: Vec<String> = names(o.layout.dir())
        .into_iter()
        .filter(|n| n.starts_with(LEGACY_COPY_PREFIX))
        .map(|n| std::fs::read_to_string(o.layout.dir().join(n).join(guide)).unwrap())
        .collect();
    kept.sort();
    assert_eq!(kept, ["# Guide\n", "# Of b\n"]);
}

/// `--confirm-move` in a terminal takes the same order.
#[test]
fn the_command_line_flag_is_audited_first_too() {
    struct Yes;
    impl Prompt for Yes {
        fn interactive(&self) -> bool {
            true
        }
        fn ask(&mut self, _: &str) -> bool {
            true
        }
    }
    let e = env(Old::Whole);
    let before = e.state();
    let mut req = request(&e.b);
    req.confirm_move = true;
    fail_at(Some(FailPoint::BeforeDecisionAudit));
    let r = open_project(&e.places, &e.fake, &req, &mut Yes);
    no_faults();
    assert!(r.is_err());
    assert!(e.state() == before);
    let o = open_project(&e.places, &e.fake, &req, &mut Yes).unwrap_or_else(|e| panic!("{e}"));
    e.assert_moved(&o, "by the flag");
}

#[test]
fn confirm_move_opens_the_project_with_its_old_state_and_one_entry() {
    for old in [Old::Whole, Old::Copied, Old::Gone, Old::GoneButInB] {
        let e = env(old);
        let company = std::fs::read(e.b.join("company.yaml")).unwrap();
        let mut held = e.away();
        let o = e
            .decide(&mut held, Action::ConfirmMove)
            .unwrap_or_else(|e| panic!("refused: {}", e.words))
            .expect("it opens");
        e.assert_moved(&o, &format!("{old:?}"));
        assert!(
            o.lines.iter().any(|l| l.contains(LEGACY_COPY_PREFIX)),
            "{old:?}: the kept folder is reported: {:?}",
            o.lines
        );
        assert_eq!(std::fs::read(e.b.join("company.yaml")).unwrap(), company);
        drop(o);
        drop(held);
        let o = e.start(&e.b);
        let reader = o.store.reader().unwrap();
        assert_one_entry(&reader, &e.a, "opened again");
    }
}
