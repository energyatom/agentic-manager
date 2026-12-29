//! Story 5.19 (AD-32, AD-15, AD-16): a project that stays closed for a
//! reason its owner can settle is held, with the reason, and a decision
//! opens it: in process over am-testkit's `FakeProjectIdentity`. One test
//! per row of the story's matrix that needs the fake or a fail point; the
//! pages are in `web/e2e/decisions.spec.ts`.
//!
//! The API pinned here:
//!
//! ```text
//! open_or_hold(&Places, &dyn ProjectIdentity, &OpenRequest, &mut dyn Prompt) -> Result<Look, Refusal>
//! Look::{Open(Box<Opened>), Held(Box<Held>)}
//! Held::{reason() -> Option<&Reason>, words() -> &str, shown() -> String}
//! Held::check(&mut self, &dyn ProjectIdentity) -> Result<Option<Opened>, Refusal>
//! Held::decide(&mut self, &dyn ProjectIdentity, Action, shown: &str)
//!     -> Result<Option<Opened>, DecideRefusal>      // None: another reason follows
//! DecideRefusal { kind: DecideRefusalKind::{Changed, NotOffered, Failed}, words, opened }
//! ```
//!
//! Written before any of it exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use am_app::runtime::testing::{FailPoint, fail_at, fail_writer_at};
use am_app::runtime::{
    Action, DecideRefusal, DecideRefusalKind, Held, Look, Marker, OpenRequest, Opened, Places,
    Prompt, Reason, Refusal, open_or_hold, open_project, open_project_unchanged, records,
};
use am_domain::runtime::{OPEN_MARKER, legacy_dir, open_marker};
use am_domain::{ConfigHistory, HistoryKind, IdentityError, MacId, ProjectId, RuntimeLayout};
use am_store::{SCHEMA_VERSION, StoreConfigHistory};
use am_testkit::{FakeProjectIdentity, copy_tree};
use serde_json::Value;

const COMPANY: &str = "# By hand.\nschema_version: 1   # first\n\nname: Example   \n# zone\ntimezone: UTC\ncurrency: EUR\n";

struct Env {
    dir: tempfile::TempDir,
    places: Places,
    fake: FakeProjectIdentity,
}

/// A terminal nobody sits at.
struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, question: &str) -> bool {
        panic!("nothing is asked: {question}")
    }
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env {
        dir,
        places,
        fake: FakeProjectIdentity::new("Test Mac"),
    }
}

fn request(root: &Path) -> OpenRequest {
    OpenRequest {
        root: root.to_path_buf(),
        confirm_move: false,
        take_over: false,
    }
}

impl Env {
    /// A project that was opened once and closed.
    fn project(&self, name: &str) -> (PathBuf, ProjectId) {
        let root = self.dir.path().join("projects").join(name);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
        let root = root.canonicalize().unwrap();
        let id = self.open(&root).project_id;
        (root, id)
    }

    fn copy(&self, from: &Path, name: &str) -> PathBuf {
        let to = self.dir.path().join("projects").join(name);
        copy_tree(from, &to);
        to.canonicalize().unwrap()
    }

    fn open(&self, root: &Path) -> Opened {
        open_project(&self.places, &self.fake, &request(root), &mut NoPrompt)
            .unwrap_or_else(|e| panic!("not opened: {e}"))
    }

    fn look(&self, root: &Path) -> Result<Look, Refusal> {
        open_or_hold(&self.places, &self.fake, &request(root), &mut NoPrompt)
    }

    fn held(&self, root: &Path) -> Held {
        match self.look(root).unwrap_or_else(|e| panic!("refused: {e}")) {
            Look::Held(held) => *held,
            Look::Open(_) => panic!("it opened"),
        }
    }

    fn decide(&self, held: &mut Held, action: Action) -> Result<Option<Opened>, DecideRefusal> {
        let shown = held.shown();
        held.decide(&self.fake, action, &shown)
    }

    fn decided(&self, held: &mut Held, action: Action) -> Opened {
        self.decide(held, action)
            .unwrap_or_else(|e| panic!("refused: {}", e.words))
            .expect("the project opens")
    }

    fn layout(&self, id: &ProjectId) -> RuntimeLayout {
        self.places.base.project(id)
    }

    fn runtime_folders(&self) -> Vec<String> {
        let mut v = names(self.places.base.dir());
        v.retain(|n| ProjectId::parse(n).is_some());
        v
    }

    fn index(&self) -> String {
        std::fs::read_to_string(self.places.base.root_index()).unwrap()
    }

    /// The project folder's files, and what this Mac records of its roots.
    fn state(&self, root: &Path) -> (BTreeMap<PathBuf, Vec<u8>>, String, Vec<String>) {
        (files(root), self.index(), self.runtime_folders())
    }

    /// `b`, a copy of a project whose recorded volume is not mounted now.
    fn disk_away(&self) -> (PathBuf, PathBuf, ProjectId) {
        let (a, id) = self.project("a");
        let b = self.copy(&a, "b");
        self.fake
            .unmount(&FakeProjectIdentity::identity_of(&a).unwrap().volume);
        (a, b, id)
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// Every file under `dir`, with its bytes.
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

fn text(root: &Path) -> String {
    std::fs::read_to_string(root.join("company.yaml")).unwrap()
}

fn id_of(root: &Path) -> Option<ProjectId> {
    am_config::read_company(root).unwrap().project_id
}

/// Another Mac's marker in `root`.
fn mark(root: &Path) -> Marker {
    let marker = Marker {
        mac_name: "Studio Mac".into(),
        mac_id: MacId::mint().to_string(),
        pid: 4242,
        opened_at: "2026-11-21T14:02:00.000Z".into(),
    };
    std::fs::write(
        open_marker(root),
        format!(
            "mac_name: {}\nmac_id: {}\npid: {}\nopened_at: {}\n",
            marker.mac_name, marker.mac_id, marker.pid, marker.opened_at
        ),
    )
    .unwrap();
    marker
}

fn audit(o: &Opened) -> Vec<Value> {
    let mut out = Vec::new();
    o.store
        .reader()
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The one audit entry of `action`, by the owner.
fn the_entry(o: &Opened, action: &str) -> Value {
    let mut found: Vec<Value> = audit(o)
        .into_iter()
        .filter(|e| e["action"] == action)
        .collect();
    assert_eq!(found.len(), 1, "{action}: {found:#?}");
    let entry = found.remove(0);
    assert_eq!(entry["actor"]["person"], "owner", "{entry}");
    entry
}

fn refused(r: Result<Option<Opened>, DecideRefusal>) -> DecideRefusal {
    match r {
        Ok(_) => panic!("the decision must be refused"),
        Err(e) => {
            assert!(!e.words.trim().is_empty());
            e
        }
    }
}

// ------------------------------------------------------- open on another Mac

#[test]
fn another_macs_marker_holds_the_folder_and_nothing_changes() {
    let e = env();
    let (root, _) = e.project("a");
    let marker = mark(&root);
    let before = e.state(&root);
    let held = e.held(&root);
    assert_eq!(held.reason(), Some(&Reason::AnotherMac { marker }));
    assert_eq!(
        held.reason().unwrap().actions(),
        [Action::OpenHere].as_slice()
    );
    assert!(held.words().contains("Studio Mac"), "{}", held.words());
    assert_eq!(e.state(&root), before);
    drop(held);
    assert_eq!(e.state(&root), before);
}

#[test]
fn open_here_anyway_opens_it_and_records_the_other_mac_once() {
    let e = env();
    let (root, id) = e.project("a");
    let other = mark(&root);
    let company = text(&root);
    let mut held = e.held(&root);
    let o = e.decided(&mut held, Action::OpenHere);
    assert_eq!(o.project_id, id);
    let now = Marker::parse(&std::fs::read_to_string(open_marker(&root)).unwrap()).unwrap();
    assert_eq!(now.mac_name, "Test Mac");
    assert_ne!(now.mac_id, other.mac_id);
    assert_eq!(text(&root), company);
    let entry = the_entry(&o, "project.taken_over");
    assert!(entry.to_string().contains("Studio Mac"), "{entry}");
    assert_eq!(entry["args"]["reason"], "another-mac", "{entry}");
    drop(o);
    drop(held);
    assert_eq!(names(&root), ["company.yaml"]);
}

#[test]
fn a_marker_that_cannot_be_read_is_an_unknown_macs() {
    let e = env();
    let (root, _) = e.project("a");
    std::fs::write(open_marker(&root), "garbage").unwrap();
    let mut held = e.held(&root);
    assert!(matches!(held.reason(), Some(Reason::AnotherMac { .. })));
    e.decided(&mut held, Action::OpenHere);
}

#[test]
fn while_a_decision_waits_no_other_process_opens_the_folder() {
    let e = env();
    let (root, _) = e.project("a");
    mark(&root);
    let held = e.held(&root);
    let words = match e.look(&root) {
        Err(words) => words.0,
        Ok(_) => panic!("held twice"),
    };
    assert!(words.contains(&std::process::id().to_string()), "{words}");
    assert!(words.contains("decision"), "{words}");
    let words = match open_project_unchanged(&e.places, &e.fake, &root) {
        Err(words) => words.0,
        Ok(_) => panic!("opened"),
    };
    assert!(words.contains("decision"), "{words}");
    drop(held);
    e.held(&root);
}

// ------------------------------------------------- the disk that is not there

#[test]
fn a_disk_away_offers_the_move_and_a_new_project() {
    let e = env();
    let (a, b, id) = e.disk_away();
    let before = e.state(&b);
    let mut held = e.held(&b);
    let Some(Reason::DiskAway { recorded, .. }) = held.reason() else {
        panic!("{:?}", held.reason());
    };
    assert_eq!(recorded.path, a);
    assert_eq!(
        held.reason().unwrap().actions(),
        [Action::TreatAsNew, Action::ConfirmMove].as_slice()
    );
    assert_eq!(e.state(&b), before);
    let original = files(&a);
    let o = e.decided(&mut held, Action::ConfirmMove);
    assert_eq!(o.project_id, id);
    let recs = records(&e.places.base);
    assert_eq!(recs.len(), 1);
    assert_eq!(recs[0].root.path, b);
    assert_eq!(e.runtime_folders(), [id.to_string()]);
    let entry = the_entry(&o, "project.moved");
    assert!(
        entry.to_string().contains(&a.display().to_string()),
        "{entry}"
    );
    assert_eq!(files(&a), original);
}

#[test]
fn a_disk_away_treated_as_new_leaves_the_recorded_project() {
    let e = env();
    let (a, b, id) = e.disk_away();
    let mut held = e.held(&b);
    let o = e.decided(&mut held, Action::TreatAsNew);
    assert_new(&e, &b, id, &o);
    let recs = records(&e.places.base);
    let of_a = recs.iter().find(|r| r.project_id == id).unwrap();
    assert_eq!(of_a.root.path, a);
    the_entry(&o, "project.treated_as_new");
}

// ------------------------------------------------------------- the id changed

#[test]
fn a_changed_id_is_written_back_as_one_line_and_the_old_state_opens() {
    let e = env();
    for (name, change) in [
        (
            "edited",
            format!("project_id: {} # mine", ProjectId::mint()),
        ),
        ("malformed", "project_id: not an id".to_string()),
        ("removed", String::new()),
    ] {
        let (root, id) = e.project(name);
        let good = text(&root);
        let line = format!("project_id: {id}");
        let changed = if change.is_empty() {
            good.replace(&format!("{line}\n"), "")
        } else {
            good.replace(&line, &change)
        };
        std::fs::write(root.join("company.yaml"), &changed).unwrap();
        let mut held = e.held(&root);
        let Some(Reason::IdChanged { recorded, found }) = held.reason() else {
            panic!("{name}: {:?}", held.reason());
        };
        assert_eq!(*recorded, id);
        match found {
            Some(found) => assert!(change.contains(found.as_str()), "{name}: {found}"),
            None => assert_eq!(name, "removed"),
        }
        assert_eq!(
            held.reason().unwrap().actions(),
            [Action::TreatAsNew, Action::KeepState].as_slice()
        );
        let o = e.decided(&mut held, Action::KeepState);
        assert_eq!(o.project_id, id);
        let want = if name == "edited" {
            good.replace(&line, &format!("{line} # mine"))
        } else {
            good
        };
        assert_eq!(text(&root), want, "{name}");
        let entry = the_entry(&o, "project.id_kept");
        assert_eq!(entry["args"]["reason"], "id-changed");
        let history = StoreConfigHistory::new(&o.store).unwrap();
        // The mint, and this; the comment added by hand waits for a Reload.
        let entries = if name == "edited" { 1 } else { 2 };
        assert_eq!(history.entries(None).unwrap().len(), entries, "{name}");
    }
}

/// The new project of a treat-as-new: its own id, one History entry by the
/// owner, no approved grant set, one line of its file changed.
fn assert_new(e: &Env, root: &Path, old: ProjectId, o: &Opened) {
    assert_ne!(o.project_id, old);
    let uuid = uuid::Uuid::parse_str(&o.project_id.to_string()).unwrap();
    assert_eq!(uuid.get_version_num(), 7);
    assert_eq!(id_of(root), Some(o.project_id));
    assert_eq!(
        text(root),
        COMPANY.replace(
            "schema_version: 1   # first\n",
            &format!(
                "schema_version: 1   # first\nproject_id: {}\n",
                o.project_id
            )
        )
    );
    let entries = StoreConfigHistory::new(&o.store)
        .unwrap()
        .entries(None)
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].kind, HistoryKind::Edit);
    assert!(entries[0].who().starts_with("You"), "{}", entries[0].who());
    let reader = o.store.reader().unwrap();
    assert!(reader.approved_grant_set().unwrap().is_none());
    assert!(reader.unfinished_runs().unwrap().is_empty());
    assert_eq!(o.layout, e.layout(&o.project_id));
    let of_root: Vec<_> = records(&e.places.base)
        .into_iter()
        .filter(|r| r.root.path == root)
        .collect();
    assert_eq!(of_root.len(), 1, "{of_root:?}");
    assert_eq!(of_root[0].project_id, o.project_id);
    let entry = the_entry(o, "project.treated_as_new");
    assert!(entry.to_string().contains(&old.to_string()), "{entry}");
}

#[test]
fn a_changed_id_treated_as_new_keeps_the_old_state_on_disk() {
    let e = env();
    let (root, id) = e.project("a");
    let other = ProjectId::mint();
    let changed = text(&root).replace(&id.to_string(), &other.to_string());
    std::fs::write(root.join("company.yaml"), changed).unwrap();
    let mut held = e.held(&root);
    let o = e.decided(&mut held, Action::TreatAsNew);
    assert_new(&e, &root, id, &o);
    assert!(
        e.layout(&id).state_db().exists(),
        "the old state is not deleted"
    );
    assert!(!e.index().contains(&id.to_string()), "{}", e.index());
    let new = o.project_id;
    drop(o);
    drop(held);
    assert_eq!(e.open(&root).project_id, new, "it opens on its own next");
}

// ----------------------------------------------------------------- the copy

#[test]
fn a_copy_treated_as_new_leaves_the_original_byte_for_byte() {
    let e = env();
    let (a, id) = e.project("a");
    let b = e.copy(&a, "b");
    let original = (files(&a), files(e.layout(&id).dir()));
    let mut held = e.held(&b);
    let Some(Reason::Copy { original: at, .. }) = held.reason() else {
        panic!("{:?}", held.reason());
    };
    assert_eq!(at.path, a);
    assert_eq!(
        held.reason().unwrap().actions(),
        [Action::TreatAsNew].as_slice()
    );
    let o = e.decided(&mut held, Action::TreatAsNew);
    assert_new(&e, &b, id, &o);
    assert_eq!((files(&a), files(e.layout(&id).dir())), original);
    drop(o);
    drop(held);
    assert_eq!(e.open(&a).project_id, id);
}

/// A copy of a project that is open holds that Mac's marker too.
#[test]
fn a_copy_with_another_macs_marker_asks_both_before_anything_is_written() {
    let e = env();
    let (a, id) = e.project("a");
    let b = e.copy(&a, "b");
    mark(&b);
    let before = e.state(&b);
    let mut held = e.held(&b);
    assert!(matches!(held.reason(), Some(Reason::Copy { .. })));
    let next = e.decide(&mut held, Action::TreatAsNew);
    assert!(next.is_ok_and(|o| o.is_none()), "another reason follows");
    assert!(matches!(held.reason(), Some(Reason::AnotherMac { .. })));
    assert_eq!(held.waiting(), Some(Action::TreatAsNew));
    assert_eq!(e.state(&b), before, "nothing is written yet");
    let o = e.decided(&mut held, Action::OpenHere);
    assert_new(&e, &b, id, &o);
    the_entry(&o, "project.taken_over");
}

// ----------------------------------------------- out of date, faults, retries

#[test]
fn a_file_or_a_reason_that_changed_is_refused_and_shown_as_it_is_now() {
    let e = env();
    let (a, _) = e.project("a");
    let b = e.copy(&a, "b");
    let mut held = e.held(&b);
    let shown = held.shown();
    std::fs::write(b.join("company.yaml"), format!("{}# more\n", text(&b))).unwrap();
    let before = e.state(&b);
    let r = refused(held.decide(&e.fake, Action::TreatAsNew, &shown));
    assert_eq!(r.kind, DecideRefusalKind::Changed);
    assert!(r.opened.is_none());
    assert_ne!(held.shown(), shown, "the page shows it as it is");
    assert_eq!(e.state(&b), before);

    // The reason itself: a marker that another Mac wrote anew.
    let (c, _) = e.project("c");
    mark(&c);
    let mut held = e.held(&c);
    let shown = held.shown();
    let newer = mark(&c);
    let r = refused(held.decide(&e.fake, Action::OpenHere, &shown));
    assert_eq!(r.kind, DecideRefusalKind::Changed);
    assert_eq!(held.reason(), Some(&Reason::AnotherMac { marker: newer }));
    // What the page did not show, or does not offer, is refused too.
    let r = refused(held.decide(&e.fake, Action::OpenHere, "something else"));
    assert_eq!(r.kind, DecideRefusalKind::Changed);
    let r = refused(e.decide(&mut held, Action::TreatAsNew));
    assert_eq!(r.kind, DecideRefusalKind::NotOffered);
    e.decided(&mut held, Action::OpenHere);
}

#[test]
fn a_reason_that_is_gone_is_refused_and_the_project_opens_as_a_start_would() {
    let e = env();
    let (root, _) = e.project("a");
    mark(&root);
    let mut held = e.held(&root);
    std::fs::remove_file(open_marker(&root)).unwrap();
    let r = refused(e.decide(&mut held, Action::OpenHere));
    assert_eq!(r.kind, DecideRefusalKind::Changed);
    let o = r.opened.expect("nothing keeps it closed");
    assert!(
        !audit(&o)
            .iter()
            .any(|e| e["action"] == "project.taken_over")
    );
}

/// FAULT, for each decision: the store opened, the audit not yet recorded.
#[test]
fn a_fault_before_the_audit_changes_nothing_and_a_retry_works() {
    let e = env();
    let (marked, _) = e.project("marked");
    mark(&marked);
    let (edited, id) = e.project("edited");
    let changed = text(&edited).replace(&id.to_string(), &ProjectId::mint().to_string());
    std::fs::write(edited.join("company.yaml"), changed).unwrap();
    let (a, _) = e.project("a");
    let copied = e.copy(&a, "copied");
    let moved = e.copy(&a, "moved");
    for (root, action) in [
        (&marked, Action::OpenHere),
        (&edited, Action::KeepState),
        (&edited, Action::TreatAsNew),
        (&copied, Action::TreatAsNew),
        (&moved, Action::ConfirmMove),
    ] {
        if action == Action::ConfirmMove {
            e.fake
                .unmount(&FakeProjectIdentity::identity_of(&a).unwrap().volume);
        }
        let before = e.state(root);
        let mut held = e.held(root);
        fail_at(Some(FailPoint::BeforeDecisionAudit));
        let r = refused(e.decide(&mut held, action));
        fail_at(None);
        assert_eq!(r.kind, DecideRefusalKind::Failed, "{action:?}");
        assert_eq!(e.state(root), before, "{action:?}");
        if action != Action::KeepState {
            e.decided(&mut held, action);
        }
    }
}

/// CRASH: the audit and the root record stand, `company.yaml` was not
/// written. The next open says the id changed, and Keep finishes it.
#[test]
fn a_stop_before_company_yaml_is_finished_by_keep() {
    let e = env();
    let (a, id) = e.project("a");
    let b = e.copy(&a, "b");
    let mut held = e.held(&b);
    fail_writer_at(&b, Some(am_config::FailPoint::BeforeRename));
    refused(e.decide(&mut held, Action::TreatAsNew));
    fail_writer_at(&b, None);
    drop(held);
    assert_eq!(id_of(&b), Some(id));
    let mut held = e.held(&b);
    let Some(Reason::IdChanged { recorded, found }) = held.reason() else {
        panic!("{:?}", held.reason());
    };
    assert_ne!(*recorded, id);
    assert_eq!(found.as_deref(), Some(id.to_string().as_str()));
    let recorded = *recorded;
    let o = e.decided(&mut held, Action::KeepState);
    assert_eq!(o.project_id, recorded);
    assert_eq!(id_of(&b), Some(recorded));
    drop(o);
    assert_eq!(e.open(&a).project_id, id);
}

// ------------------------------------- what a decision must not take with it

/// Review round 1 (AD-16): other edits made by hand beside the id wait for a
/// Reload, as they would had the person put the id back by hand.
#[test]
fn keep_takes_no_other_hand_edit_in() {
    let e = env();
    let (root, id) = e.project("a");
    let other = ProjectId::mint().to_string();
    let edited = text(&root)
        .replace(&id.to_string(), &other)
        .replace("timezone: UTC", "timezone: Europe/Berlin");
    std::fs::write(root.join("company.yaml"), &edited).unwrap();
    let mut held = e.held(&root);
    let o = e.decided(&mut held, Action::KeepState);
    assert_eq!(text(&root), edited.replace(&other, &id.to_string()));
    the_entry(&o, "project.id_kept");
    let history = StoreConfigHistory::new(&o.store).unwrap();
    let outside = am_config::outside_changes(&root, &history).unwrap();
    assert_eq!(outside, ["company.yaml"], "the timezone waits for a Reload");
    assert!(history.pending_intents().unwrap().is_empty());
}

/// Review round 1: a first decision waits for the last one. When what it
/// waited on is gone, neither Check again nor a refused decision applies it.
#[test]
fn a_waiting_decision_is_never_applied_by_a_look_or_a_refusal() {
    let e = env();
    let (a, _) = e.project("a");
    for by_check in [true, false] {
        let b = e.copy(&a, if by_check { "b" } else { "c" });
        mark(&b);
        let mut held = e.held(&b);
        assert!(
            e.decide(&mut held, Action::TreatAsNew)
                .is_ok_and(|o| o.is_none())
        );
        if by_check {
            // The same reason still: nothing moves.
            let shown = held.shown();
            assert!(held.check(&e.fake).unwrap().is_none());
            assert_eq!(held.shown(), shown);
        }
        std::fs::remove_file(open_marker(&b)).unwrap();
        let before = e.state(&b);
        if by_check {
            assert!(held.check(&e.fake).unwrap().is_none(), "nothing opens");
        } else {
            let r = refused(e.decide(&mut held, Action::OpenHere));
            assert_eq!(r.kind, DecideRefusalKind::Changed);
            assert!(r.opened.is_none());
        }
        assert_eq!(e.state(&b), before);
        assert!(
            matches!(held.reason(), Some(Reason::Copy { .. })),
            "asked again"
        );
    }
}

/// Verify pass: a page that names a waiting decision is out of date once that
/// decision is dropped, though the reason it asks about is the same.
#[test]
fn what_was_shown_changes_when_the_waiting_decision_goes() {
    let e = env();
    let (a, _) = e.project("a");
    let b = e.copy(&a, "b");
    mark(&b);
    let mut held = e.held(&b);
    let next = e.decide(&mut held, Action::TreatAsNew);
    assert!(next.is_ok_and(|o| o.is_none()));
    let (shown, reason) = (held.shown(), held.reason().cloned());
    assert_eq!(held.waiting(), Some(Action::TreatAsNew));
    std::fs::remove_dir_all(&a).unwrap();
    assert!(held.check(&e.fake).unwrap().is_none());
    assert_eq!(held.reason().cloned(), reason, "the other Mac still");
    assert_eq!(held.waiting(), None);
    assert_ne!(held.shown(), shown);
    let r = refused(held.decide(&e.fake, Action::OpenHere, &shown));
    assert_eq!(r.kind, DecideRefusalKind::Changed);
}

/// Review round 2: a first try that stopped between the new project's root
/// record and the old one's removal leaves no second claim on the folder.
#[test]
fn a_second_try_at_a_new_project_leaves_one_record_of_the_folder() {
    let e = env();
    let (root, id) = e.project("a");
    let changed = text(&root).replace(&id.to_string(), &ProjectId::mint().to_string());
    std::fs::write(root.join("company.yaml"), changed).unwrap();
    let mut held = e.held(&root);
    fail_at(Some(FailPoint::AfterNewRecord));
    let r = refused(e.decide(&mut held, Action::TreatAsNew));
    fail_at(None);
    assert_eq!(r.kind, DecideRefusalKind::Failed);
    assert_eq!(
        records(&e.places.base).len(),
        2,
        "the old one and the try's"
    );
    let o = e.decided(&mut held, Action::TreatAsNew);
    let new = o.project_id;
    let left = records(&e.places.base);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].project_id, new);
    drop(o);
    drop(held);
    assert_eq!(e.open(&root).project_id, new, "nothing is asked again");
}

/// Review round 2: a folder in the marker's place cannot be replaced, so it
/// is said before anything is written.
#[test]
fn a_folder_in_the_markers_place_is_held_with_words() {
    let e = env();
    let (root, _) = e.project("a");
    std::fs::create_dir(open_marker(&root)).unwrap();
    let before = e.state(&root);
    let held = e.held(&root);
    assert_eq!(e.state(&root), before);
    assert_eq!(held.reason(), None);
    assert!(held.words().contains(OPEN_MARKER), "{}", held.words());
}

/// Review round 1: the marker is written in the folder, never through a link.
#[test]
fn a_marker_that_is_a_link_is_replaced_and_its_target_kept() {
    let e = env();
    let (root, _) = e.project("a");
    let outside = e.dir.path().join("dotfile");
    std::fs::write(&outside, "mine\n").unwrap();
    std::os::unix::fs::symlink(&outside, open_marker(&root)).unwrap();
    let mut held = e.held(&root);
    let o = e.decided(&mut held, Action::OpenHere);
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine\n");
    assert!(open_marker(&root).symlink_metadata().unwrap().is_file());
    drop(o);
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine\n");
}

/// Review round 1: a start's flag settles nothing for the page.
#[test]
fn a_flag_on_the_command_line_leaves_the_page_the_first_reason() {
    let e = env();
    let (_, b, id) = e.disk_away();
    mark(&b);
    let mut req = request(&b);
    req.confirm_move = true;
    let look = open_or_hold(&e.places, &e.fake, &req, &mut NoPrompt);
    let Ok(Look::Held(mut held)) = look else {
        panic!("it is held");
    };
    assert!(matches!(held.reason(), Some(Reason::DiskAway { .. })));
    let next = e.decide(&mut held, Action::ConfirmMove);
    assert!(next.is_ok_and(|o| o.is_none()));
    assert_eq!(e.decided(&mut held, Action::OpenHere).project_id, id);
}

// ------------------------------------------------------- no action, no words

#[test]
fn what_cannot_be_settled_is_held_with_its_words_and_no_action() {
    let e = env();
    // A database newer than the app.
    let (newer, id) = e.project("newer");
    let db = e.layout(&id).state_db();
    std::fs::remove_file(&db).unwrap();
    am_store::testing::database_at_version(&db, SCHEMA_VERSION + 1).unwrap();
    // An unreadable company.yaml, and a newer one.
    let (broken, _) = e.project("broken");
    std::fs::write(broken.join("company.yaml"), "schema_version: [1\n").unwrap();
    let (later, _) = e.project("later");
    std::fs::write(later.join("company.yaml"), "schema_version: 9\n").unwrap();
    // An old runtime folder beside runtime state.
    let (both, _) = e.project("both");
    std::fs::create_dir(legacy_dir(&both)).unwrap();
    for (root, says) in [
        (&newer, "newer than this app"),
        (&broken, "cannot be read"),
        (&later, "newer than this app"),
        (&both, "both"),
    ] {
        let before = e.state(root);
        let mut held = e.held(root);
        assert_eq!(held.reason(), None);
        assert!(held.words().contains(says), "{}", held.words());
        for action in [Action::OpenHere, Action::TreatAsNew] {
            let r = refused(e.decide(&mut held, action));
            assert_eq!(r.kind, DecideRefusalKind::NotOffered);
        }
        assert_eq!(e.state(root), before);
    }
    // An identity tool that fails.
    let (root, _) = e.project("tool");
    e.fake.fail_root(IdentityError::Tool {
        tool: "/usr/sbin/diskutil info".into(),
        output: "nothing".into(),
    });
    let held = e.held(&root);
    assert_eq!(held.reason(), None);
    assert!(held.words().contains("diskutil"), "{}", held.words());
}

#[test]
fn what_is_no_folder_or_is_open_here_is_still_refused() {
    let e = env();
    assert!(e.look(&e.dir.path().join("nowhere")).is_err());
    let (root, _) = e.project("a");
    let open = e.open(&root);
    let r = e.look(&root);
    assert!(r.is_err_and(|w| w.0.contains("already open on this Mac")));
    drop(open);
    assert!(matches!(e.look(&root), Ok(Look::Open(_))));
}

// ------------------------------------------------------------- check again

#[test]
fn check_again_writes_nothing_and_opens_what_nothing_holds() {
    let e = env();
    let (a, b, _) = e.disk_away();
    let mut held = e.held(&b);
    let (shown, before) = (held.shown(), e.state(&b));
    let again = held.check(&e.fake).unwrap();
    assert!(again.is_none());
    assert_eq!(held.shown(), shown, "nothing has changed");
    assert_eq!(e.state(&b), before);
    // The disk is back: this folder is a copy of the project on it.
    e.fake
        .mount(&FakeProjectIdentity::identity_of(&a).unwrap().volume);
    assert!(held.check(&e.fake).unwrap().is_none());
    assert!(matches!(held.reason(), Some(Reason::Copy { .. })));
    assert_ne!(held.shown(), shown);

    let (root, id) = e.project("c");
    mark(&root);
    let mut held = e.held(&root);
    std::fs::remove_file(open_marker(&root)).unwrap();
    let o = held.check(&e.fake).unwrap().expect("it opens");
    assert_eq!(o.project_id, id);
    assert_eq!(names(&root), [OPEN_MARKER, "company.yaml"]);
}
