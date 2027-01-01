//! Story 12.43 (DR-622): a path in a suggested command is one plain
//! argument, whatever the folder is called; a path with a control character
//! gets no command and is shown with that character escaped. One case for
//! each message of the story plan's list; those that need a rig of their own
//! are in `service_cli.rs`, `golden_local.rs`, `smoke_local.rs`,
//! `gate_cli.rs` and am-e2e's `trust/rule_15_permissions.rs` (the start).
//! No command is run, no network, no real model.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "support/pasted.rs"]
mod pasted;

use am_app::cli::{
    GateContext, ReleaseContext, RunContext, SchedulesContext, fixed, gate, import, lineage,
    release, run, schedules_with, sources, status,
};
use am_app::department::DepartmentContext;
use am_app::runtime::{
    OpenRequest, Places, Prompt, find_runtime, open_project, open_project_unchanged,
    recorded_runtime,
};
use am_app::sources::SourcesContext;
use am_config::ModelRef;
use am_config::department::{ExportRefusal, ImportRefusal};
use am_domain::runtime::{AppDataLayout, legacy_dir, open_marker};
use am_domain::{LlmProvider, MacId, ProjectId};
use am_engine::limits::ExecLimits;
use am_engine::scheduler::{CatchUp, ScheduleSpec, config_notice, schedule_notice};
use am_store::StoreError;
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeTerminal, copy_tree, fixture};
use pasted::{CONTROL_NAMES, ODD, ODD_NAMES, assert_suggests};

const CLOCK: &str = "2026-12-14T12:00:00Z";
const COMPANY: &str = "schema_version: 1\nname: Example\ntimezone: UTC\ncurrency: EUR\n";
const SERVE: &[&str] = &["agentic", "serve", "--project"];
const VALIDATE: &[&str] = &["agentic", "validate"];

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

struct Env {
    dir: tempfile::TempDir,
    places: Places,
    fake: Arc<FakeProjectIdentity>,
}

/// An environment for a folder of each kind of name: one with everything a
/// shell acts on, and each with a control character.
fn names() -> Vec<&'static str> {
    [ODD].into_iter().chain(CONTROL_NAMES).collect()
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    Env {
        places: Places::under(&home.join("Library/Application Support"), &home),
        fake: Arc::new(FakeProjectIdentity::new("Test Mac")),
        dir,
    }
}

fn args(words: &[&str], root: &Path) -> Vec<String> {
    words
        .iter()
        .copied()
        .chain(["--project", root.to_str().unwrap()])
        .map(str::to_string)
        .collect()
}

/// What `command` wrote to its error output; it must refuse.
fn refused(command: impl FnOnce(&mut Vec<u8>) -> i32) -> String {
    let mut err = Vec::new();
    let code = command(&mut err);
    let err = String::from_utf8(err).unwrap();
    assert_eq!(code, 1, "{err}");
    err
}

impl Env {
    fn folder(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        std::fs::create_dir_all(&root).unwrap();
        root.canonicalize().unwrap()
    }

    fn project(&self, name: &str, company: &str) -> PathBuf {
        let root = self.folder(name);
        std::fs::write(root.join("company.yaml"), company).unwrap();
        root
    }

    fn copy_of(&self, project: &str, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        copy_tree(&fixture(&format!("projects/{project}")), &root);
        root.canonicalize().unwrap()
    }

    fn try_open(&self, root: &Path) -> Result<ProjectId, String> {
        let request = OpenRequest {
            root: root.to_path_buf(),
            confirm_move: false,
            take_over: false,
        };
        open_project(&self.places, self.fake.as_ref(), &request, &mut NoPrompt)
            .map(|o| o.project_id)
            .map_err(|e| e.0)
    }

    fn run_ctx(&self) -> RunContext {
        let none: am_app::cli::Providers =
            Arc::new(|_: &ModelRef| Err::<Arc<dyn LlmProvider>, _>("no model".to_string()));
        RunContext {
            places: self.places.clone(),
            identity: self.fake.clone(),
            terminal: Box::new(FakeTerminal::new()),
            providers: fixed(none),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: ExecLimits::new(),
            raw_stream: None,
        }
    }

    /// The error words of `agentic run hello`.
    async fn run(&self, root: &Path) -> String {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&args(&["hello"], root), self.run_ctx(), &mut out, &mut err).await;
        let err = String::from_utf8(err).unwrap();
        assert_eq!(code, 1, "{err}");
        err
    }

    fn status(&self, root: &Path) -> String {
        refused(|err| status(&args(&[], root), &self.places, &mut Vec::new(), err))
    }

    fn lineage(&self, root: &Path) -> String {
        refused(|err| lineage(&args(&["x"], root), &self.places, &mut Vec::new(), err))
    }
}

// ------------------------------------------------------------ owner-only

/// `StoreError::LoosePermissions`, with each name.
#[test]
fn the_stores_chmod_takes_the_folder_as_one_argument() {
    for name in ODD_NAMES.into_iter().chain(CONTROL_NAMES) {
        let path = Path::new("/one").join(name);
        let words = StoreError::LoosePermissions {
            path: path.clone(),
            mode: 0o755,
        }
        .to_string();
        assert_suggests(&words, &["chmod", "700"], &path, &[]);
    }
}

/// The check of this Mac's app data, for the folder and for a file in it.
#[test]
fn the_app_data_check_takes_the_path_as_one_argument() {
    let env = env();
    for name in ODD_NAMES.into_iter().chain(CONTROL_NAMES) {
        let layout = AppDataLayout::new(env.folder(name));
        let chmod = |path: &Path, mode| {
            std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
        };
        chmod(layout.dir(), 0o755);
        let words = am_app::user::owner_only(&layout).unwrap_err();
        assert_suggests(&words, &["chmod", "700"], layout.dir(), &[]);
        chmod(layout.dir(), 0o700);
        let file = layout.accounts_file();
        std::fs::write(&file, "x").unwrap();
        chmod(&file, 0o644);
        let words = am_app::user::owner_only(&layout).unwrap_err();
        assert_suggests(&words, &["chmod", "600"], &file, &[]);
    }
}

// ------------------------------------------------------- opening a project

#[test]
fn the_read_only_lookup_takes_the_project_as_one_argument() {
    for name in names() {
        let env = env();
        let root = env.project(name, COMPANY);
        let words = |root: &Path| find_runtime(&env.places, root).unwrap_err().0;
        assert_suggests(&words(&root), SERVE, &root, &[]);
        let id = ProjectId::mint();
        env.project(name, &format!("{COMPANY}project_id: {id}\n"));
        assert!(words(&root).contains("no runtime folder"));
        assert_suggests(&words(&root), SERVE, &root, &[]);
        std::fs::create_dir(legacy_dir(&root)).unwrap();
        assert!(words(&root).contains("old runtime folder"));
        assert_suggests(&words(&root), SERVE, &root, &[]);
    }
}

#[test]
fn a_disk_that_is_away_takes_the_project_as_one_argument() {
    for name in names() {
        let env = env();
        let first = env.project("first", COMPANY);
        env.try_open(&first).unwrap();
        let root = env.dir.path().join("projects").join(name);
        copy_tree(&first, &root);
        let root = root.canonicalize().unwrap();
        let volume = FakeProjectIdentity::identity_of(&first).unwrap().volume;
        env.fake.unmount(&volume);
        let words = env.try_open(&root).unwrap_err();
        assert_suggests(&words, SERVE, &root, &["--confirm-move"]);
    }
}

#[test]
fn a_project_open_on_another_mac_takes_the_project_as_one_argument() {
    for name in names() {
        let env = env();
        let root = env.project(name, COMPANY);
        // Never opened here: the command that changes nothing says how to.
        let unchanged = || match open_project_unchanged(&env.places, env.fake.as_ref(), &root) {
            Ok(_) => panic!("it must be refused"),
            Err(e) => e.0,
        };
        assert_suggests(&unchanged(), SERVE, &root, &[]);

        env.try_open(&root).unwrap();
        let marker = format!(
            "mac_name: Studio Mac\nmac_id: {}\npid: 4242\nopened_at: 2026-11-20T10:00:00.000Z\n",
            MacId::mint()
        );
        std::fs::write(open_marker(&root), marker).unwrap();
        let words = env.try_open(&root).unwrap_err();
        assert!(words.contains("Studio Mac"), "{words}");
        assert_suggests(&words, SERVE, &root, &["--take-over"]);
        assert!(unchanged().contains("Studio Mac"));
        assert_suggests(&unchanged(), SERVE, &root, &["--take-over"]);
    }
}

#[test]
fn a_stop_on_a_changed_or_copied_project_takes_it_as_one_argument() {
    for name in names() {
        let env = env();
        let first = env.project("first", COMPANY);
        env.try_open(&first).unwrap();
        let words = |root: &Path| {
            recorded_runtime(&env.places, env.fake.as_ref(), root)
                .unwrap_err()
                .0
        };
        let copy = env.dir.path().join("projects").join(name);
        copy_tree(&first, &copy);
        let copy = copy.canonicalize().unwrap();
        assert!(words(&copy).contains("it is a copy"));
        assert_suggests(&words(&copy), SERVE, &copy, &[]);

        // Opened under its own id, which is then changed by hand.
        std::fs::write(copy.join("company.yaml"), COMPANY).unwrap();
        env.try_open(&copy).unwrap();
        let other = ProjectId::mint();
        std::fs::create_dir_all(env.places.base.project(&other).dir()).unwrap();
        env.project(name, &format!("{COMPANY}project_id: {other}\n"));
        assert!(words(&copy).contains("project id changed"));
        assert_suggests(&words(&copy), SERVE, &copy, &[]);
    }
}

/// `agentic status` and `agentic lineage`: no database, and an older one.
#[test]
fn a_missing_or_older_database_takes_the_project_as_one_argument() {
    for name in names() {
        let env = env();
        let root = env.project(name, COMPANY);
        let id = env.try_open(&root).unwrap();
        let db = env.places.base.project(&id).state_db();
        rusqlite::Connection::open(&db)
            .unwrap()
            .pragma_update(None, "user_version", am_store::SCHEMA_VERSION - 1)
            .unwrap();
        for words in [env.status(&root), env.lineage(&root)] {
            assert!(words.contains("older than this app"), "{words}");
            assert_suggests(&words, SERVE, &root, &[]);
        }
        std::fs::remove_file(&db).unwrap();
        for words in [env.status(&root), env.lineage(&root)] {
            assert!(words.contains("no project database"), "{words}");
            assert_suggests(&words, SERVE, &root, &[]);
        }
    }
}

// --------------------------------------------------------- a broken config

/// Every command that refuses a project whose `tools.yaml` has an error.
#[tokio::test]
async fn a_broken_tools_file_takes_the_project_as_one_argument() {
    for name in names() {
        let env = env();
        let root = env.copy_of("one-step", name);
        std::fs::write(
            root.join("tools.yaml"),
            "schema_version: 2\nmcp_servers: 7\n",
        )
        .unwrap();
        let clock = am_testkit::FakeClock::at(CLOCK);
        let mut said = vec![("run", env.run(&root).await)];

        let ctx = GateContext {
            places: env.places.clone(),
            identity: env.fake.clone(),
            terminal: Box::new(FakeTerminal::new()),
            providers: env.run_ctx().providers,
            clock: clock.clone(),
            limits: ExecLimits::new(),
            raw_stream: None,
        };
        let mut err = Vec::new();
        gate(&args(&[], &root), ctx, &mut Vec::new(), &mut err).await;
        said.push(("gate", String::from_utf8(err).unwrap()));

        let ctx = SchedulesContext {
            places: env.places.clone(),
            identity: env.fake.clone(),
            terminal: Box::new(FakeTerminal::new()),
            clock: clock.clone(),
        };
        let words =
            refused(|err| schedules_with(&args(&["pause", "x"], &root), ctx, &mut Vec::new(), err));
        said.push(("schedules", words));

        let ctx = ReleaseContext {
            places: env.places.clone(),
            identity: env.fake.clone(),
            terminal: Box::new(FakeTerminal::new()),
            clock,
        };
        let words = refused(|err| release(&args(&[], &root), ctx, &mut Vec::new(), err));
        said.push(("stop --release", words));

        let ctx = SourcesContext {
            places: env.places.clone(),
            identity: env.fake.clone(),
            terminal: Box::new(FakeTerminal::new()),
            extract: Err("no parser in this test".into()),
            egress: Arc::new(|_, _, _| FakeEgress::new()),
        };
        let mut err = Vec::new();
        sources(&args(&["load", "x"], &root), ctx, &mut Vec::new(), &mut err).await;
        said.push(("sources", String::from_utf8(err).unwrap()));

        let ctx = DepartmentContext {
            places: env.places.clone(),
            identity: env.fake.clone(),
            terminal: Box::new(FakeTerminal::new()),
            extract: Err("no parser in this test".into()),
            caps: am_extract::ExtractCaps::default(),
        };
        let mut err = Vec::new();
        import(&args(&["x"], &root), ctx, &mut Vec::new(), &mut err).await;
        said.push(("import", String::from_utf8(err).unwrap()));

        for (command, words) in said {
            assert!(words.contains("has an error"), "{command}: {words}");
            assert_suggests(&words, VALIDATE, &root, &[]);
        }
    }
}

/// A run refused for its config: an error, and a migration that waits.
#[tokio::test]
async fn a_config_no_run_starts_on_takes_the_project_as_one_argument() {
    for name in names() {
        let env = env();
        let root = env.copy_of("one-step", name);
        std::fs::write(root.join("workflows/hello.yaml"), "schema_version: 2\n").unwrap();
        let words = env.run(&root).await;
        assert!(words.contains("no run can be built from it"), "{words}");
        assert_suggests(&words, VALIDATE, &root, &[]);

        let env = self::env();
        let root = env.copy_of("one-step", name);
        let seat = root.join("seats/alpha.md");
        let text = std::fs::read_to_string(&seat).unwrap();
        let old = text.replacen("schema_version: 2", "schema_version: 1", 1);
        std::fs::write(&seat, old).unwrap();
        let words = env.run(&root).await;
        assert!(words.contains("config migration"), "{words}");
        assert_suggests(&words, VALIDATE, &root, &[]);
    }
}

/// The export's and the import's own refusals of a broken project.
#[test]
fn an_export_or_import_of_a_broken_project_takes_it_as_one_argument() {
    for name in ODD_NAMES.into_iter().chain(CONTROL_NAMES) {
        let path = Path::new("/one").join(name);
        let root = path.to_str().unwrap().to_string();
        let export = ExportRefusal::Invalid { root: root.clone() }.to_string();
        assert_suggests(&export, VALIDATE, &path, &[]);
        let import = ImportRefusal::Invalid { root }.to_string();
        assert_suggests(&import, VALIDATE, &path, &[]);
    }
}

/// The notices of a paused schedule.
#[test]
fn a_notice_takes_the_project_as_one_argument() {
    let spec = ScheduleSpec {
        workflow: "hello".into(),
        index: 0,
        cron: "0 8 * * 2".into(),
        timezone: "UTC".into(),
        catch_up: CatchUp::Once,
    };
    for name in ODD_NAMES.into_iter().chain(CONTROL_NAMES) {
        let path = Path::new("/one").join(name);
        let notice = config_notice(1, &[], &path);
        assert_suggests(&notice.body, VALIDATE, &path, &[]);
        let notice = schedule_notice(&spec, "no such day", &path);
        assert_suggests(&notice.body, VALIDATE, &path, &[]);
    }
}

/// An ordinary path reads as before: no quotes.
#[test]
fn an_ordinary_path_is_not_quoted() {
    let path = Path::new("/Users/someone/projects/one_two-3.4");
    let words = StoreError::LoosePermissions {
        path: path.into(),
        mode: 0o755,
    }
    .to_string();
    assert!(words.contains("run `chmod 700 /Users/someone/projects/one_two-3.4` and"));
    let notice = config_notice(1, &[], path);
    assert!(
        notice
            .body
            .contains("Run `agentic validate /Users/someone/projects/one_two-3.4` to"),
        "{}",
        notice.body
    );
}
