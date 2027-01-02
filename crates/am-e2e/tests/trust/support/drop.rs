//! The drop-folder rig (story 4.7, AD-39, AD-30): a stream copy of
//! `fixtures/projects/drop-folder` opened once (so its runtime folder
//! exists), files put in a Source's drop folder with a settled modified
//! time, and `agentic sources load <id>` run in process with am-testkit's
//! interactive `FakeTerminal`. The extract child is am-e2e's
//! `extract_child` (the same body as `agentic-extract`), handed to the
//! load as an `IsolatedCommand` made for tests; the load still builds
//! each extractor through `checked_for(<drop folder>)`. No network, no
//! model.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use am_app::extract::IsolatedCommand;
use am_app::runtime::{OpenRequest, Opened, Places, Prompt, open_project};
use am_domain::RuntimeLayout;
use am_store::Reader;
use am_testkit::{FakeProjectIdentity, FakeTerminal};

pub const HOST: &str = "Test Mac";

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

#[derive(Debug)]
pub struct Ran {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Ran {
    pub fn all(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }
    /// The load run's id, from the `load <id> <status>` line.
    pub fn run_id(&self) -> String {
        self.out
            .lines()
            .find_map(|l| l.strip_prefix("load ")?.split_whitespace().next())
            .unwrap_or_else(|| panic!("no `load <id>` line: {}", self.all()))
            .to_string()
    }
}

/// The extract child binary built beside these tests.
pub fn child() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_extract_child"))
}

/// An egress client that refuses every request: a drop folder's load makes
/// none (story 12.1).
pub fn no_network() -> am_app::cli::RunEgress {
    struct Refuses;
    impl am_domain::EgressClient for Refuses {
        fn send(
            &self,
            request: am_domain::HttpRequest,
        ) -> am_domain::BoxFuture<Result<am_domain::HttpResponse, am_domain::EgressError>> {
            panic!("a request left this test: {}", request.url)
        }
    }
    Arc::new(|_directory, _secrets, _audit| Arc::new(Refuses) as Arc<dyn am_domain::EgressClient>)
}

/// The test's isolated command: the extract child, tied to the file at
/// `helper` (its own folder is the one `checked_for` keeps a load out of).
pub fn isolated(helper: &Path) -> IsolatedCommand {
    IsolatedCommand::for_tests(
        helper.to_path_buf(),
        vec![am_extract::child::MODE.into()],
        helper.to_path_buf(),
    )
    .expect("the helper is a file")
}

pub struct Env {
    pub dir: tempfile::TempDir,
    pub places: Places,
    pub root: PathBuf,
    pub layout: RuntimeLayout,
    pub helper: PathBuf,
}

impl Env {
    /// The fixture project with its home in a fresh temporary folder.
    pub fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        Env::with_home(dir, home, child())
    }

    /// The fixture project with its home at `home` (inside `dir`), and the
    /// load's extract helper `helper`.
    pub fn with_home(dir: tempfile::TempDir, home: PathBuf, helper: PathBuf) -> Env {
        Env::of_project("drop-folder", dir, home, helper)
    }

    /// Story 12.1: another fixture project, its first load confirmed.
    pub fn confirmed_project(project: &str) -> Env {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        Env::of_project(project, dir, home, child()).confirm_first_load()
    }

    fn of_project(project: &str, dir: tempfile::TempDir, home: PathBuf, helper: PathBuf) -> Env {
        std::fs::create_dir_all(&home).unwrap();
        let places = Places::under(&home.join("Library/Application Support"), &home);
        let root = dir.path().join("projects").join(project);
        am_testkit::copy_tree(&am_testkit::fixture(&format!("projects/{project}")), &root);
        let root = root.canonicalize().unwrap();
        let opened = open(&places, &root);
        let layout = opened.layout.clone();
        drop(opened);
        Env {
            dir,
            places,
            root,
            layout,
            helper,
        }
    }

    /// Story 4.18a (AD-15, AD-16): [`Env::new`] with the fixture copy's
    /// first load confirmed by the owner, as the earlier tests' person, through
    /// the store's one typed command (a first load is held until then).
    pub fn confirmed() -> Env {
        Env::new().confirm_first_load()
    }

    /// [`Env::with_home`], with the first load confirmed as in
    /// [`Env::confirmed`].
    pub fn confirmed_with_home(dir: tempfile::TempDir, home: PathBuf, helper: PathBuf) -> Env {
        Env::with_home(dir, home, helper).confirm_first_load()
    }

    fn confirm_first_load(self) -> Env {
        self.owner_approves(am_store::GrantReason::FirstLoad);
        self
    }

    /// Story 4.18a: the owner confirms the project's files as they are now,
    /// standing for the owner's Reload of a test's own hand edit (a hand
    /// edit that widens is held until a person confirms it).
    pub fn owner_confirms_files(&self) {
        self.owner_approves(am_store::GrantReason::Reload);
    }

    fn owner_approves(&self, reason: am_store::GrantReason) {
        let opened = self.open();
        opened
            .store
            .writer()
            .approve_grant_set(
                am_domain::HumanActor::new("owner", "Owner").into(),
                am_store::GrantApproval {
                    reason,
                    files: am_config::grant_files(&self.root),
                    outside_edits: Vec::new(),
                    widened: Vec::new(),
                },
            )
            .expect("the owner confirms the project's files");
        drop(opened);
    }

    pub fn open(&self) -> Opened {
        open(&self.places, &self.root)
    }

    pub fn reader(&self) -> Reader {
        Reader::open(&self.layout.state_db()).unwrap()
    }

    pub fn drop_dir(&self, source: &str) -> PathBuf {
        self.layout.drop(source)
    }

    pub fn archive_dir(&self, source: &str) -> PathBuf {
        self.layout.drop_archive(source)
    }

    /// Writes `name` in `source`'s drop folder, modified a minute ago (a
    /// file whose writing has finished). It is written and settled outside
    /// the folder and moved in, so that a watch never sees it new (story
    /// 12.64: on a busy machine the gap between a write and the settling
    /// was long enough for a load to pass over it and a later one to take it).
    pub fn put(&self, source: &str, name: &str, bytes: &[u8]) -> PathBuf {
        let dir = self.drop_dir(source);
        private_dir(&dir);
        let staging = self.dir.path().join("staging");
        std::fs::create_dir_all(&staging).unwrap();
        let staged = staging.join(format!("{source}-{name}"));
        std::fs::write(&staged, bytes).unwrap();
        settle(&staged);
        let path = dir.join(name);
        std::fs::rename(&staged, &path).unwrap();
        path
    }

    /// `agentic sources load <source> --project <root>`, in process.
    pub async fn load(&self, source: &str) -> Ran {
        self.load_with(source, Ok(isolated(&self.helper)), FakeTerminal::new())
            .await
    }

    pub async fn load_with(
        &self,
        source: &str,
        extract: Result<IsolatedCommand, String>,
        term: FakeTerminal,
    ) -> Ran {
        self.sources(&["load", source], extract, term, no_network())
            .await
    }

    /// `agentic sources <args> --project <root>`, in process, its requests
    /// made by `egress` (story 12.1).
    pub async fn sources(
        &self,
        args: &[&str],
        extract: Result<IsolatedCommand, String>,
        term: FakeTerminal,
        egress: am_app::cli::RunEgress,
    ) -> Ran {
        let mut argv: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        argv.push("--project".into());
        argv.push(self.root.to_string_lossy().into_owned());
        let ctx = am_app::sources::SourcesContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new(HOST)),
            terminal: Box::new(term),
            extract,
            egress,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::sources::sources(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    /// The names left in a folder (none when it does not exist).
    pub fn names(&self, dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = match std::fs::read_dir(dir) {
            Ok(entries) => entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect(),
            Err(_) => Vec::new(),
        };
        names.sort();
        names
    }

    /// The records of `source`, oldest first.
    pub fn records(&self, source: &str) -> Vec<am_store::SourceRecordRow> {
        self.reader().source_records(source).unwrap()
    }

    /// The open Inbox items of a run.
    pub fn items(&self, run_id: &str) -> Vec<am_store::InboxItemRow> {
        self.reader().inbox_items(run_id).unwrap()
    }
}

pub fn open(places: &Places, root: &Path) -> Opened {
    open_project(
        places,
        &FakeProjectIdentity::new(HOST),
        &OpenRequest {
            root: root.to_path_buf(),
            confirm_move: false,
            take_over: false,
        },
        &mut NoPrompt,
    )
    .unwrap()
}

/// A folder made owner-only, as the runtime folder's are.
pub fn private_dir(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

/// Sets a file's modified time a minute back.
pub fn settle(path: &Path) {
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(60))
        .unwrap();
}

/// A writer that keeps a file recently changed (its bytes written again
/// every 50 ms) until [`KeepWriting::stop`], so that a file "being written"
/// stays so however long a slow machine takes to get to it (story 12.64).
pub struct KeepWriting {
    done: Arc<std::sync::atomic::AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl KeepWriting {
    /// Starts writing over `path`, which must exist.
    pub fn start(path: PathBuf) -> KeepWriting {
        use std::sync::atomic::Ordering;
        let bytes = std::fs::read(&path).unwrap();
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = done.clone();
        let thread = std::thread::spawn(move || {
            while !flag.load(Ordering::SeqCst) {
                std::fs::write(&path, &bytes).unwrap();
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        KeepWriting { done, thread }
    }

    /// Stops the writer and waits for it.
    pub fn stop(self) {
        self.done.store(true, std::sync::atomic::Ordering::SeqCst);
        self.thread.join().unwrap();
    }
}

/// sha256 hex of `bytes`.
pub fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(bytes))
}

/// The five kinds the ticket names, as bytes: a PDF with a text layer,
/// an xlsx, a docx (a zip package), a PNG and a text file.
pub fn five(tag: &str) -> Vec<(String, Vec<u8>)> {
    vec![
        (
            "report.pdf".into(),
            super::extract::pdf_pages(&[&format!("pdf text {tag}")]),
        ),
        (
            "sheet.xlsx".into(),
            super::extract::xlsx(&[&["ref", tag], &["a", "b"]]),
        ),
        (
            "letter.docx".into(),
            super::extract::zip_of(&[("word/document.xml", format!("<w>{tag}</w>").as_bytes())]),
        ),
        ("picture.png".into(), png(tag)),
        (
            "notes.txt".into(),
            format!("plain notes {tag}\n").into_bytes(),
        ),
    ]
}

/// A PNG's signature followed by `tag` (the load never parses it).
pub fn png(tag: &str) -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
    b.extend_from_slice(tag.as_bytes());
    b
}
