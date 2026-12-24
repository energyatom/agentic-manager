//! Story 4.51, extended by the owner on 2026-12-24 (DR-419; AD-32): `agentic
//! projects forget [--project <id|path>]` takes known projects whose folders
//! no longer exist off this Mac's list, after a typed `yes`, and deletes no
//! runtime data. Fakes, a temporary HOME per test and a canary key only.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/not_mounted.rs"]
mod not_mounted;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_app::cli::{AccountsContext, ProjectsContext, accounts, projects};
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_domain::net::EgressDirectory;
use am_domain::{
    AuditSink, EgressClient, IdentityError, ProjectId, ProjectIdentity, RootIdentity, SecretStore,
    SecretString, VolumeState,
};
use am_testkit::{FakeProjectIdentity, FakeSecretStore, FakeTerminal};

const CANARY: &str = "sk-ant-canary-forget-1f2e3d4c5b6a-FORG";
const COMPANY: &str = "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n";
const DEAD: usize = 23;

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

struct Mac {
    dir: tempfile::TempDir,
    places: Places,
}

fn mac() -> Mac {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Mac { dir, places }
}

fn aside(root: &Path) -> PathBuf {
    root.with_extension("aside")
}

/// Every file under `dir`, with its bytes.
fn files(dir: &Path, into: &mut BTreeMap<PathBuf, Vec<u8>>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, into);
        } else {
            into.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
}

struct Ran {
    code: i32,
    shown: String,
    said: String,
    reads: usize,
}

impl Ran {
    fn all(&self) -> String {
        format!("{}\n{}", self.shown, self.said)
    }
}

impl Mac {
    fn open(&self, root: &Path) -> ProjectId {
        let req = OpenRequest {
            root: root.to_path_buf(),
            confirm_move: false,
            take_over: false,
        };
        let identity = FakeProjectIdentity::new("Test Mac");
        drop(open_project(&self.places, &identity, &req, &mut NoPrompt).unwrap());
        am_config::read_company(root).unwrap().project_id.unwrap()
    }

    /// A project opened once on this Mac.
    fn project(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
        let root = root.canonicalize().unwrap();
        self.open(&root);
        root
    }

    /// `n` known projects whose folders are gone, by path. (Renamed, so that
    /// no later folder reuses an inode on Linux.)
    fn dead(&self, n: usize) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = (0..n).map(|i| self.project(&format!("dead-{i}"))).collect();
        for root in &roots {
            std::fs::rename(root, aside(root)).unwrap();
        }
        roots.sort();
        roots
    }

    fn unplugged(&self) -> PathBuf {
        let root = self.project("unplugged");
        not_mounted::recorded_there(&self.places, &root);
        std::fs::rename(&root, aside(&root)).unwrap();
        root
    }

    fn known(&self) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = am_app::runtime::records(&self.places.base)
            .into_iter()
            .map(|r| r.root.path)
            .collect();
        roots.sort();
        roots
    }

    fn id_of(&self, root: &Path) -> ProjectId {
        am_app::runtime::records(&self.places.base)
            .into_iter()
            .find(|r| r.root.path == root)
            .unwrap()
            .project_id
    }

    /// Every file of the runtime base.
    fn runtime(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut out = BTreeMap::new();
        files(self.places.base.dir(), &mut out);
        out
    }

    fn audit(&self) -> Vec<String> {
        let reader = am_store::user::UserReader::open(&self.places.user).unwrap();
        let mut out = Vec::new();
        reader.export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .filter(|l| l.contains("project.forgotten"))
            .map(str::to_string)
            .collect()
    }

    fn forget_as(
        &self,
        identity: Arc<dyn ProjectIdentity>,
        term: FakeTerminal,
        args: &[&str],
    ) -> Ran {
        let ctx = ProjectsContext {
            places: self.places.clone(),
            identity,
            terminal: Box::new(term.clone()),
        };
        let args: Vec<String> = std::iter::once(&"forget")
            .chain(args)
            .map(|a| a.to_string())
            .collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = projects(&args, ctx, &mut out, &mut err);
        Ran {
            code,
            shown: term.shown(),
            said: format!(
                "{}\n{}",
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap()
            ),
            reads: term.reads(),
        }
    }

    fn forget(&self, typed: &str, args: &[&str]) -> Ran {
        let term = FakeTerminal::new();
        term.line(typed);
        self.forget_as(not_mounted::identity(), term, args)
    }

    async fn accounts(
        &self,
        keychain: &Arc<FakeSecretStore>,
        typed: &[&str],
        args: &[&str],
    ) -> (i32, String) {
        let term = FakeTerminal::new();
        for line in typed {
            term.line(line);
        }
        let ctx = AccountsContext {
            places: self.places.clone(),
            identity: not_mounted::identity(),
            terminal: Box::new(term.clone()),
            secrets: keychain.clone(),
            egress: Arc::new(|_: Arc<dyn EgressDirectory>, _: Arc<dyn AuditSink>| {
                am_testkit::FakeEgress::new() as Arc<dyn EgressClient>
            }),
        };
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = accounts(&args, ctx, &mut out, &mut err).await;
        let said = format!(
            "{}\n{}\n{}",
            term.shown(),
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap()
        );
        (code, said)
    }
}

/// With no argument: the gone ones as a count and two paths, one `yes`, and
/// only their root records and index lines go. Every other file of the
/// runtime base is byte-identical; a project that is there and one on an
/// unmounted volume stay known; each one forgotten is audited as the
/// owner's.
#[test]
fn forgets_every_gone_project_and_deletes_no_data() {
    let mac = mac();
    let real = mac.project("real");
    let dead = mac.dead(DEAD);
    let unplugged = mac.unplugged();
    let ids: Vec<ProjectId> = dead.iter().map(|d| mac.id_of(d)).collect();
    let mut before = mac.runtime();

    let ran = mac.forget("yes", &[]);

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(ran.reads, 1, "{}", ran.all());
    let list = format!(
        "{DEAD} projects; first: {}, {}",
        dead[0].display(),
        dead[1].display()
    );
    assert!(ran.shown.contains(&list), "{}", ran.shown);
    assert_eq!(ran.all().matches("/dead-").count(), 2, "{}", ran.all());
    assert!(ran.shown.contains("Nothing is deleted"), "{}", ran.shown);
    let base = mac.places.base.dir().display().to_string();
    assert!(ran.shown.contains(&base), "says where: {}", ran.shown);
    assert_eq!(mac.known(), [real, unplugged]);

    let index = mac.places.base.root_index();
    let mut after = mac.runtime();
    before.remove(&index);
    let lines = String::from_utf8(after.remove(&index).unwrap()).unwrap();
    assert_eq!(lines.lines().count(), 2, "{lines}");
    let audit = mac.audit();
    assert_eq!(audit.len(), DEAD);
    for id in ids {
        assert!(!lines.contains(&id.to_string()));
        assert!(
            before
                .remove(&mac.places.base.project(&id).root_record())
                .is_some()
        );
        let entry = audit
            .iter()
            .find(|l| l.contains(&id.to_string()))
            .expect("audited");
        assert!(entry.contains("owner"), "{entry}");
    }
    assert_eq!(after, before, "every other runtime file");

    let again = mac.forget("yes", &[]);
    assert_eq!((again.code, again.reads), (0, 0), "{}", again.all());
}

/// Anything but `yes`, and a stdin that is not a terminal, change nothing.
#[test]
fn without_a_typed_yes_nothing_changes() {
    let mac = mac();
    mac.dead(2);
    let before = mac.runtime();
    for (what, code) in [
        ("no", 1),
        ("", 1),
        ("time out", 1),
        ("ctrl-c", 130),
        ("piped", 1),
    ] {
        let term = match what {
            "piped" => FakeTerminal::piped(),
            _ => FakeTerminal::new(),
        };
        match what {
            "time out" => term.time_out(),
            "ctrl-c" => term.interrupt(),
            "piped" => {}
            typed => term.line(typed),
        }
        let ran = mac.forget_as(not_mounted::identity(), term, &[]);
        assert_eq!(ran.code, code, "{what}: {}", ran.all());
        assert!(
            ran.said.contains("Nothing was changed"),
            "{what}: {}",
            ran.all()
        );
        assert_eq!(mac.runtime(), before, "{what}");
    }
}

/// `--project` takes one, by its id or its path, and leaves the others.
#[test]
fn one_project_by_id_or_path() {
    let mac = mac();
    let dead = mac.dead(3);
    let id = mac.id_of(&dead[0]);
    let runtime = mac.places.base.project(&id).dir().display().to_string();

    let ran = mac.forget("yes", &["--project", &id.to_string()]);
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.shown.contains(&dead[0].display().to_string()));
    assert!(ran.shown.contains(&runtime), "{}", ran.shown);
    assert_eq!(mac.known(), dead[1..]);

    // As typed: not the canonical path (macOS: /var is /private/var).
    let typed = mac.dir.path().join("projects/dead-1");
    let ran = mac.forget("yes", &["--project", &typed.display().to_string()]);
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(mac.known(), dead[2..]);
}

/// A recorded root found somewhere else on its volume.
struct Moved(FakeProjectIdentity);

impl ProjectIdentity for Moved {
    fn root(&self, root: &Path) -> Result<RootIdentity, IdentityError> {
        self.0.root(root)
    }
    fn locate(&self, recorded: &RootIdentity) -> Result<VolumeState, IdentityError> {
        Ok(VolumeState::Mounted {
            root: Some(aside(&recorded.path)),
        })
    }
    fn mac_name(&self) -> Result<String, IdentityError> {
        self.0.mac_name()
    }
}

/// Refused before any prompt unless the folder is known to be gone: a
/// folder that is there (also with no `company.yaml`), one that moved, one
/// on an unmounted volume, one the tools cannot place, and one this Mac
/// does not know. With no argument those are passed over.
#[test]
fn a_project_that_is_not_gone_is_refused() {
    let mac = mac();
    let real = mac.project("real");
    let emptied = mac.project("emptied");
    std::fs::remove_file(emptied.join("company.yaml")).unwrap();
    let unplugged = mac.unplugged();
    let dead = mac.dead(1).remove(0);
    let before = mac.runtime();
    let failing = || {
        let identity = FakeProjectIdentity::new("Test Mac");
        identity.fail_locate(IdentityError::Tool {
            tool: "fake diskutil".into(),
            output: "no answer".into(),
        });
        Arc::new(identity) as Arc<dyn ProjectIdentity>
    };
    let moved =
        || Arc::new(Moved(FakeProjectIdentity::new("Test Mac"))) as Arc<dyn ProjectIdentity>;
    let usual = || not_mounted::identity() as Arc<dyn ProjectIdentity>;
    let nowhere = mac.dir.path().join("nowhere");
    let cases: [(&Path, Arc<dyn ProjectIdentity>, &str); 6] = [
        (&real, usual(), "still exists"),
        (&emptied, usual(), "still exists"),
        (&unplugged, usual(), "not mounted"),
        (&dead, moved(), "moved"),
        (&dead, failing(), "no answer"),
        (&nowhere, usual(), "does not know"),
    ];
    for (root, identity, why) in cases {
        let term = FakeTerminal::new();
        term.line("yes");
        let path = root.display().to_string();
        let ran = mac.forget_as(identity, term, &["--project", &path]);
        assert_eq!(ran.code, 1, "{why}: {}", ran.all());
        assert_eq!(ran.reads, 0, "{why}: {}", ran.all());
        assert!(ran.said.contains(why), "{why}: {}", ran.all());
        assert_eq!(mac.runtime(), before, "{why}");
    }
    let term = FakeTerminal::new();
    term.line("yes");
    let ran = mac.forget_as(failing(), term, &[]);
    assert_eq!((ran.code, ran.reads), (0, 0), "{}", ran.all());
    assert_eq!(mac.runtime(), before, "nothing known to be gone");
}

/// A folder that comes back while the command waits stays known.
#[test]
fn a_folder_that_comes_back_meanwhile_is_kept() {
    let mac = mac();
    let dead = mac.dead(2);
    let back = dead[0].clone();
    let term = FakeTerminal::new();
    term.line_and("yes", move || std::fs::rename(aside(&back), &back).unwrap());

    let ran = mac.forget_as(not_mounted::identity(), term, &[]);

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.said.contains(&dead[0].display().to_string()),
        "{}",
        ran.all()
    );
    assert_eq!(mac.known(), dead[..1]);
    assert_eq!(mac.audit().len(), 1);
}

/// What the owner met: after `forget`, `accounts remove` needs no `--force`
/// and `accounts list` names no forgotten project beside an unused key,
/// though the runtime folders are still there. One whose record is damaged,
/// not forgotten, is still named.
#[tokio::test]
async fn the_account_commands_no_longer_see_them() {
    let mac = mac();
    let keychain = FakeSecretStore::new();
    let dead = mac.dead(3);
    let ids: Vec<ProjectId> = dead.iter().map(|d| mac.id_of(d)).collect();
    let add = ["add", "cloud", "--provider", "anthropic"];
    let (code, said) = mac.accounts(&keychain, &["cloud", CANARY], &add).await;
    assert_eq!(code, 0, "{said}");
    keychain
        .set("stray", SecretString::new(CANARY.into()))
        .unwrap();
    assert_eq!(
        mac.accounts(&keychain, &[], &["remove", "cloud"]).await.0,
        1
    );

    assert_eq!(mac.forget("yes", &[]).code, 0);

    let (code, said) = mac.accounts(&keychain, &[], &["list"]).await;
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("'stray'"), "{said}");
    assert!(!said.contains("could not be checked"), "{said}");
    for id in &ids {
        assert!(mac.places.base.project(id).dir().is_dir());
        assert!(!said.contains(&id.to_string()), "{said}");
    }
    let (code, said) = mac
        .accounts(&keychain, &["cloud", "yes"], &["remove", "cloud"])
        .await;
    assert_eq!(code, 0, "{said}");

    let damaged = mac.id_of(&mac.project("damaged"));
    std::fs::remove_file(mac.places.base.project(&damaged).root_record()).unwrap();
    let (_, said) = mac.accounts(&keychain, &[], &["list"]).await;
    assert!(said.contains(&damaged.to_string()), "{said}");
}

/// A forgotten project whose folder comes back opens again, with the data it
/// had.
#[test]
fn a_forgotten_project_that_comes_back_opens_with_its_data() {
    let mac = mac();
    let root = mac.dead(1).remove(0);
    let id = mac.id_of(&root);
    let layout = mac.places.base.project(&id);
    let kept = layout.dir().join("kept-by-the-test");
    std::fs::write(&kept, "data").unwrap();
    assert_eq!(mac.forget("yes", &[]).code, 0);
    assert!(mac.known().is_empty());

    std::fs::rename(aside(&root), &root).unwrap();

    assert_eq!(mac.open(&root), id);
    assert_eq!(mac.known(), [root]);
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "data");
}

#[test]
fn bad_usage_exits_two() {
    let mac = mac();
    mac.dead(1);
    let before = mac.runtime();
    for args in [
        &["--project"][..],
        &["--project", "a", "--project", "b"],
        &["--force"],
        &["extra"],
    ] {
        let ran = mac.forget("yes", args);
        assert_eq!((ran.code, ran.reads), (2, 0), "{args:?}: {}", ran.all());
    }
    let ctx = ProjectsContext {
        places: mac.places.clone(),
        identity: not_mounted::identity(),
        terminal: Box::new(FakeTerminal::new()),
    };
    assert_eq!(projects(&[], ctx, &mut Vec::new(), &mut Vec::new()), 2);
    assert_eq!(mac.runtime(), before);
}
