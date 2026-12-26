//! Story 5.16 (AD-32, AD-15, AD-16): a folder with no company is held in the
//! pre-open state, and the wizard's create makes the project there, in
//! process, over am-testkit's `FakeProjectIdentity`. One test per matrix row
//! that needs the fake or a fail point; the rows as the owner runs them are
//! in `serve_wizard.rs`.
//!
//! The API pinned here (tester, 2026-12-26):
//!
//! ```text
//! am_app::runtime::pre_open(&Places, &dyn ProjectIdentity, &Path) -> Result<PreOpen, Refusal>
//! PreOpen::create(&NewCompanyInput) -> Result<Opened, CreateRefusal>   // &self or &mut self
//! NewCompanyInput { name: String, timezone: String, currency: String }
//! CreateRefusal { kind: CreateRefusalKind, words: String }
//! CreateRefusalKind::{CompanyExists, OpenElsewhere, Invalid, Failed}
//!     (both also reachable as am_server's: the port's own types)
//! am_app::runtime::testing::FailPoint::BeforeCompanyCreate
//! ```
//!
//! The marker and the pre-open lock last until the `PreOpen` and what it
//! opened are dropped. Written before any of it exists.
#![forbid(unsafe_code)]
#![cfg(unix)]
// `PreOpen::create` may take `&self` or `&mut self`.
#![allow(unused_mut)]

use std::path::{Path, PathBuf};

use am_app::runtime::testing::{FailPoint, fail_at, fail_writer_at};
use am_app::runtime::{
    CreateRefusal, CreateRefusalKind, Marker, NewCompanyInput, OpenRequest, Opened, Places,
    PreOpen, Prompt, Refusal, open_project, open_project_unchanged, pre_open, read_mac_id, records,
};
use am_domain::runtime::{OPEN_MARKER, open_marker};
use am_domain::{ConfigHistory, HistoryKind, ProjectId, RuntimeLayout};
use am_store::StoreConfigHistory;
use am_testkit::FakeProjectIdentity;

const COMPANY: &str = "schema_version: 1\nname: Example\ntimezone: UTC\ncurrency: EUR\n";
const HUMAN_OWNER: &str = r#""actor":{"hat":"Owner","kind":"human","person":"owner"}"#;
const FOREIGN: &str = "mac_name: Other Mac\nmac_id: 0190f5a8-0000-7000-8000-00000000abcd\npid: 4242\nopened_at: 2026-12-25T10:00:00.000Z\n";

/// A temporary HOME with its places, and a folder for projects.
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

impl Env {
    fn folder(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        std::fs::create_dir_all(&root).unwrap();
        root.canonicalize().unwrap()
    }

    fn pre_open(&self, root: &Path) -> Result<PreOpen, Refusal> {
        pre_open(&self.places, &self.fake, root)
    }

    fn held(&self, root: &Path) -> PreOpen {
        self.pre_open(root)
            .unwrap_or_else(|e| panic!("not held: {}", e.0))
    }

    fn open(&self, root: &Path) -> Result<Opened, Refusal> {
        let req = OpenRequest {
            root: root.to_path_buf(),
            confirm_move: false,
            take_over: false,
        };
        open_project(&self.places, &self.fake, &req, &mut NoPrompt)
    }

    fn layout(&self, id: &ProjectId) -> RuntimeLayout {
        self.places.base.project(id)
    }

    fn runtime_folders(&self) -> Vec<String> {
        let Ok(rd) = std::fs::read_dir(self.places.base.dir()) else {
            return Vec::new();
        };
        let mut v: Vec<String> = rd
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| ProjectId::parse(n).is_some())
            .collect();
        v.sort();
        v
    }

    fn index(&self) -> String {
        std::fs::read_to_string(self.places.base.root_index()).unwrap_or_default()
    }

    /// No runtime folder, no root record and no index entry.
    fn assert_no_project(&self) {
        assert!(
            self.runtime_folders().is_empty(),
            "{:?}",
            self.runtime_folders()
        );
        assert!(records(&self.places.base).is_empty());
        let index = self.index();
        assert!(
            !index
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .any(|w| ProjectId::parse(w).is_some()),
            "an index entry: {index}"
        );
    }

    /// The state a create that crashed leaves: a runtime folder that records
    /// this root, with no store, no History and no `company.yaml`.
    fn crashed_create(&self, root: &Path) -> ProjectId {
        std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
        fail_at(Some(FailPoint::AfterRootRecord));
        let refused = self.open(root);
        fail_at(None);
        assert!(refused.is_err(), "the crash is simulated");
        std::fs::remove_file(root.join("company.yaml")).unwrap();
        let _ = std::fs::remove_file(open_marker(root));
        let recorded = records(&self.places.base);
        assert_eq!(recorded.len(), 1);
        recorded[0].project_id
    }
}

fn input(name: &str, timezone: &str, currency: &str) -> NewCompanyInput {
    NewCompanyInput {
        name: name.into(),
        timezone: timezone.into(),
        currency: currency.into(),
    }
}

fn example() -> NewCompanyInput {
    input("Example", "Europe/Berlin", "EUR")
}

fn refused(r: Result<Opened, CreateRefusal>) -> CreateRefusal {
    match r {
        Ok(_) => panic!("the create must be refused"),
        Err(e) => {
            assert!(!e.words.trim().is_empty(), "a refusal has words");
            e
        }
    }
}

fn open_refused(r: Result<Opened, Refusal>) -> String {
    match r {
        Ok(_) => panic!("the open must be refused"),
        Err(e) => e.0,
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

fn id_of(root: &Path) -> Option<ProjectId> {
    am_config::read_company(root).unwrap().project_id
}

fn audit(o: &Opened) -> Vec<String> {
    let mut out = Vec::new();
    o.store
        .reader()
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

/// The one audit entry of `action`.
fn the_entry(o: &Opened, action: &str) -> String {
    let log = audit(o);
    let mut of_action: Vec<&String> = log
        .iter()
        .filter(|l| l.contains(&format!("\"action\":\"{action}\"")))
        .collect();
    assert_eq!(of_action.len(), 1, "{action}: {log:#?}");
    of_action.remove(0).clone()
}

/// One created project: its file, History, audit, grant set and first step.
fn assert_created(e: &Env, root: &Path, o: &Opened) {
    assert_made(e, root, o);
    let created = the_entry(o, "config.created");
    assert!(created.contains(HUMAN_OWNER), "{created}");
}

/// [`assert_created`] but for the entry that says who finished the create.
fn assert_made(e: &Env, root: &Path, o: &Opened) {
    assert_eq!(names(root), vec![OPEN_MARKER, "company.yaml"]);
    assert_eq!(id_of(root), Some(o.project_id));
    let uuid = uuid::Uuid::parse_str(&o.project_id.to_string()).unwrap();
    assert_eq!(uuid.get_version_num(), 7);

    let entries = StoreConfigHistory::new(&o.store)
        .unwrap()
        .entries(None)
        .unwrap();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0].kind, HistoryKind::Create);
    assert_eq!(entries[0].file, "company.yaml");
    assert_eq!(
        entries[0].after,
        std::fs::read(root.join("company.yaml")).unwrap()
    );
    let asked = the_entry(o, "config.intent_opened");
    assert!(asked.contains(HUMAN_OWNER), "{asked}");

    let reader = o.store.reader().unwrap();
    let set = reader.approved_grant_set().unwrap().expect("a grant set");
    assert_eq!(set.version, 1);
    assert!(set.files.contains_key("company.yaml"));
    assert_eq!(reader.wizard_steps().unwrap(), [1]);

    assert_eq!(o.layout, e.layout(&o.project_id));
    assert_eq!(e.runtime_folders(), [o.project_id.to_string()]);
    let recorded = records(&e.places.base);
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].root.path, root);
    assert!(e.index().contains(&o.project_id.to_string()));
}

// ----------------------------------------------------------- the pre-open state

/// EMPTY_FOLDER: only the marker and the pre-open lock are written.
#[test]
fn an_empty_folder_is_held_with_a_marker_and_a_lock_and_no_runtime_folder() {
    let e = env();
    let root = e.folder("a");
    let held = e.held(&root);
    assert_eq!(names(&root), vec![OPEN_MARKER]);
    let marker = Marker::parse(&std::fs::read_to_string(open_marker(&root)).unwrap()).unwrap();
    assert_eq!(marker.mac_name, "Test Mac");
    assert_eq!(marker.pid, std::process::id());
    let mac = read_mac_id(&e.places.app_data).unwrap().expect("a Mac id");
    assert_eq!(marker.mac_id, mac.to_string());
    let identity = FakeProjectIdentity::identity_of(&root).unwrap();
    assert!(
        e.places
            .base
            .pre_open_lock(&identity.volume, identity.file_id)
            .exists()
    );
    e.assert_no_project();
    drop(held);
    assert!(names(&root).is_empty(), "the marker goes at a clean stop");
    e.assert_no_project();
    drop(e.held(&root));
}

/// SECOND_SERVE: the folder is held once; the refusal names the first
/// process, and a `company.yaml` that appeared meanwhile changes nothing.
#[test]
fn a_held_folder_is_not_held_twice_nor_opened_by_another() {
    let e = env();
    let root = e.folder("a");
    let held = e.held(&root);
    let pid = std::process::id().to_string();
    let again = match e.pre_open(&root) {
        Ok(_) => panic!("held twice"),
        Err(e) => e.0,
    };
    assert!(again.contains(&pid), "names the first process: {again}");

    std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
    let other = open_refused(e.open(&root));
    assert!(other.contains(&pid), "names the first process: {other}");
    assert_eq!(
        std::fs::read_to_string(root.join("company.yaml")).unwrap(),
        COMPANY,
        "no id was written"
    );
    e.assert_no_project();

    drop(held);
    assert!(e.open(&root).is_ok(), "free once the first one stopped");
}

/// SECOND_SERVE: nor is it opened by a command that writes in a project this
/// Mac knows, whose `company.yaml` was away when the folder was held.
#[test]
fn a_held_folder_of_a_known_project_is_not_opened_by_a_command() {
    let e = env();
    let root = e.folder("a");
    let file = root.join("company.yaml");
    std::fs::write(&file, COMPANY).unwrap();
    drop(e.open(&root).unwrap_or_else(|r| panic!("{}", r.0)));
    let company = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    let held = e.held(&root);
    std::fs::write(&file, &company).unwrap();

    let words = match open_project_unchanged(&e.places, &e.fake, &root) {
        Ok(_) => panic!("opened while another holds the folder"),
        Err(r) => r.0,
    };
    let pid = std::process::id().to_string();
    assert!(words.contains(&pid), "names the holder: {words}");
    assert_eq!(std::fs::read(&file).unwrap(), company);
    drop(held);
    assert!(open_project_unchanged(&e.places, &e.fake, &root).is_ok());
}

// ----------------------------------------------------------- create

/// CREATE.
#[test]
fn create_makes_the_project_with_one_history_entry_and_its_first_grant_set() {
    let e = env();
    let root = e.folder("a");
    let mut held = e.held(&root);
    let opened = held
        .create(&example())
        .unwrap_or_else(|r| panic!("{}", r.words));
    assert_created(&e, &root, &opened);
    let snapshot = am_config::load(&root).unwrap().snapshot.unwrap();
    assert_eq!(snapshot.company().name, "Example");
    assert_eq!(snapshot.company().timezone, "Europe/Berlin");
    assert_eq!(snapshot.company().currency, "EUR");
}

/// RESTART: the project opens again as itself, and its steps are kept.
#[test]
fn a_created_project_opens_again_as_the_same_project() {
    let e = env();
    let root = e.folder("a");
    let mut held = e.held(&root);
    let opened = held
        .create(&example())
        .unwrap_or_else(|r| panic!("{}", r.words));
    let id = opened.project_id;
    let bytes = std::fs::read(root.join("company.yaml")).unwrap();
    drop(opened);
    drop(held);
    assert_eq!(names(&root), vec!["company.yaml"], "the marker goes");

    let again = e.open(&root).unwrap_or_else(|r| panic!("{}", r.0));
    assert_eq!(again.project_id, id);
    let reader = again.store.reader().unwrap();
    assert_eq!(reader.wizard_steps().unwrap(), [1]);
    assert_eq!(reader.approved_grant_set().unwrap().unwrap().version, 1);
    assert_eq!(std::fs::read(root.join("company.yaml")).unwrap(), bytes);
}

/// APPEARED.
#[test]
fn a_company_that_appeared_is_never_overwritten() {
    let e = env();
    let root = e.folder("a");
    let mut held = e.held(&root);
    std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
    let r = refused(held.create(&example()));
    assert_eq!(r.kind, CreateRefusalKind::CompanyExists, "{}", r.words);
    assert!(r.words.contains("company.yaml"), "{}", r.words);
    assert_eq!(
        std::fs::read_to_string(root.join("company.yaml")).unwrap(),
        COMPANY
    );
    e.assert_no_project();
}

/// CONFIG_NO_COMPANY: files of a project without its `company.yaml`.
#[test]
fn a_folder_with_config_but_no_company_is_not_created_over() {
    let e = env();
    let root = e.folder("a");
    let seat = "---\nschema_version: 2\nname: Alpha\nrole: Analyst\nteam: core\n---\nRead.\n";
    std::fs::create_dir(root.join("seats")).unwrap();
    std::fs::write(root.join("seats/alpha.md"), seat).unwrap();
    // Whether the folder is held is the builder's to settle; what must hold
    // is that nothing creates a company there.
    if let Ok(mut held) = e.pre_open(&root) {
        refused(held.create(&example()));
    }
    assert!(!root.join("company.yaml").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("seats/alpha.md")).unwrap(),
        seat
    );
    e.assert_no_project();
}

/// OTHER_MAC: another Mac's marker is not ours to replace.
#[test]
fn a_folder_open_on_another_mac_is_shown_but_not_created_in() {
    let e = env();
    let root = e.folder("a");
    std::fs::write(open_marker(&root), FOREIGN).unwrap();
    let mut held = e.held(&root);
    assert_eq!(
        std::fs::read_to_string(open_marker(&root)).unwrap(),
        FOREIGN
    );
    let r = refused(held.create(&example()));
    assert_eq!(r.kind, CreateRefusalKind::OpenElsewhere, "{}", r.words);
    assert!(r.words.contains("Other Mac"), "{}", r.words);
    drop(held);
    assert_eq!(names(&root), vec![OPEN_MARKER]);
    assert_eq!(
        std::fs::read_to_string(open_marker(&root)).unwrap(),
        FOREIGN
    );
    e.assert_no_project();
}

/// OTHER_MAC: once that marker gave way to one of this Mac, which this
/// process did not write, the create marks the folder itself and is whole.
#[test]
fn a_folder_this_mac_marked_meanwhile_is_created_in() {
    let e = env();
    let root = e.folder("a");
    std::fs::write(open_marker(&root), FOREIGN).unwrap();
    let mut held = e.held(&root);
    let mac = read_mac_id(&e.places.app_data).unwrap().expect("a Mac id");
    let mine = FOREIGN.replace("0190f5a8-0000-7000-8000-00000000abcd", &mac.to_string());
    std::fs::write(open_marker(&root), mine).unwrap();
    let opened = held
        .create(&example())
        .unwrap_or_else(|r| panic!("{}", r.words));
    assert_created(&e, &root, &opened);
    let marker = Marker::parse(&std::fs::read_to_string(open_marker(&root)).unwrap()).unwrap();
    assert_eq!(marker.pid, std::process::id());
}

/// BAD_INPUT.
#[test]
fn bad_input_is_refused_in_words_and_nothing_is_written() {
    let e = env();
    let root = e.folder("a");
    let mut held = e.held(&root);
    for bad in [
        input("", "UTC", "EUR"),
        input("   ", "UTC", "EUR"),
        input("Example", "", "EUR"),
        input("Example", "Mars/Olympus", "EUR"),
        input("Example", "UTC", ""),
        input("Example", "UTC", "euro"),
        // Well formed, and no currency.
        input("Example", "UTC", "ZZZ"),
    ] {
        let r = refused(held.create(&bad));
        assert_eq!(r.kind, CreateRefusalKind::Invalid, "{}", r.words);
        assert_eq!(names(&root), vec![OPEN_MARKER]);
        e.assert_no_project();
    }
    assert!(held.create(&example()).is_ok(), "then a good one works");
}

// ----------------------------------------------------------- failures

/// FAULT: a failure after the store opened and before the create committed
/// leaves nothing, and the same wizard can try again.
#[test]
fn a_failure_before_the_create_leaves_nothing_and_a_retry_works() {
    let e = env();
    let root = e.folder("a");
    let mut held = e.held(&root);
    fail_at(Some(FailPoint::BeforeCompanyCreate));
    let r = held.create(&example());
    fail_at(None);
    let r = refused(r);
    assert_eq!(r.kind, CreateRefusalKind::Failed, "{}", r.words);
    assert_eq!(names(&root), vec![OPEN_MARKER]);
    e.assert_no_project();

    let opened = held
        .create(&example())
        .unwrap_or_else(|r| panic!("{}", r.words));
    assert_created(&e, &root, &opened);
}

/// CRASHED_CREATE: what a crashed create left is taken up again, same id.
#[test]
fn a_crashed_create_is_finished_with_the_same_id() {
    let e = env();
    let root = e.folder("a");
    let id = e.crashed_create(&root);
    let mut held = e.held(&root);
    let opened = held
        .create(&example())
        .unwrap_or_else(|r| panic!("{}", r.words));
    assert_eq!(opened.project_id, id);
    assert_created(&e, &root, &opened);
}

/// CRASHED_CREATE: also when the crash came after the store was made.
#[test]
fn a_crashed_create_with_an_empty_store_is_finished_with_the_same_id() {
    let e = env();
    let root = e.folder("a");
    let id = e.crashed_create(&root);
    drop(am_store::open_runtime(&e.layout(&id), "Test Mac".into()).unwrap());
    let mut held = e.held(&root);
    let opened = held
        .create(&example())
        .unwrap_or_else(|r| panic!("{}", r.words));
    assert_eq!(opened.project_id, id);
    assert_created(&e, &root, &opened);
}

/// CRASHED_CREATE: also when the crash came while the store was being made,
/// before the migration that brings History (4).
#[test]
fn a_crashed_create_with_a_half_made_store_is_finished_with_the_same_id() {
    for version in [0, 3] {
        let e = env();
        let root = e.folder("a");
        let id = e.crashed_create(&root);
        let db = e.layout(&id).state_db();
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        am_store::testing::database_at_version(&db, version).unwrap();
        let mut held = e.held(&root);
        let opened = held
            .create(&example())
            .unwrap_or_else(|r| panic!("at version {version}: {}", r.words));
        assert_eq!(opened.project_id, id);
        assert_created(&e, &root, &opened);
    }
}

/// CRASHED_CREATE, its other half: a runtime folder with completed History
/// is a project whose `company.yaml` is gone. It is refused and kept.
#[test]
fn a_runtime_folder_with_history_is_never_reused_or_removed() {
    let e = env();
    let root = e.folder("a");
    std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
    let opened = e.open(&root).unwrap_or_else(|r| panic!("{}", r.0));
    let id = opened.project_id;
    let history = StoreConfigHistory::new(&opened.store).unwrap();
    let before = history.entries(None).unwrap().len();
    assert!(before > 0, "the id write is a completed entry");
    drop(history);
    drop(opened);
    std::fs::remove_file(root.join("company.yaml")).unwrap();

    if let Ok(mut held) = e.pre_open(&root) {
        refused(held.create(&example()));
    }
    assert!(!root.join("company.yaml").exists());
    assert_eq!(e.runtime_folders(), [id.to_string()]);
    let store = am_store::open_runtime_unchanged(&e.layout(&id), "Test Mac".into()).unwrap();
    let history = StoreConfigHistory::new(&store).unwrap();
    assert_eq!(history.entries(None).unwrap().len(), before, "kept whole");
}

/// Cut short after `company.yaml` was placed and before History committed:
/// the file is the owner's now, so its runtime folder stays, and the next
/// open finishes the create, its grant set and its wizard step (AD-16).
#[test]
fn a_create_cut_short_after_the_file_is_finished_by_the_next_open() {
    let e = env();
    let root = e.folder("a");
    let mut held = e.held(&root);
    fail_writer_at(&root, Some(am_config::FailPoint::AfterRename));
    let r = held.create(&example());
    fail_writer_at(&root, None);
    let r = refused(r);
    assert_eq!(r.kind, CreateRefusalKind::Failed, "{}", r.words);
    let id = id_of(&root).expect("the placed file holds the id");
    let bytes = std::fs::read(root.join("company.yaml")).unwrap();
    assert_eq!(e.runtime_folders(), [id.to_string()], "kept");
    drop(held);

    let opened = e.open(&root).unwrap_or_else(|r| panic!("{}", r.0));
    assert_eq!(opened.project_id, id);
    assert_made(&e, &root, &opened);
    // The owner asked for it; the app finished it (AD-16).
    let finished = the_entry(&opened, "config.reconciled");
    assert!(finished.contains("config-writer"), "{finished}");
    assert_eq!(std::fs::read(root.join("company.yaml")).unwrap(), bytes);
}

/// The port's refusal and am-app's are one type.
#[test]
fn the_refusal_is_the_ports_own() {
    let r: am_server::CreateRefusal = CreateRefusal {
        kind: am_server::CreateRefusalKind::Failed,
        words: "It could not be written.".into(),
    };
    assert_eq!(r.kind, CreateRefusalKind::Failed);
}
