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

#[path = "support/account_desk.rs"]
mod account_desk;
use account_desk::accounts;
use am_app::cli::{AccountsContext, ProjectsContext, projects};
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

    /// The outcomes recorded for `id`, in order.
    fn outcomes(&self, id: &ProjectId) -> Vec<String> {
        let id = id.to_string();
        self.audit()
            .iter()
            .filter(|l| l.contains(&id))
            .map(|l| {
                let (_, rest) = l.split_once("\"outcome\":\"").expect("an outcome");
                rest.split('"').next().unwrap().to_string()
            })
            .collect()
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

fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// With no argument: the gone ones as a count and two paths, one `yes`, and
/// only their root records and index lines go. Every other file of the
/// runtime base is byte-identical; a project that is there and one on an
/// unmounted volume stay known; each one forgotten is named in the result
/// and audited as the owner's, before and after its record goes.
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
    assert_eq!(ran.shown.matches("/dead-").count(), 2, "{}", ran.shown);
    for root in &dead {
        let line = format!("  {}", root.display());
        assert!(ran.said.lines().any(|l| l == line), "{line}: {}", ran.said);
    }
    assert!(ran.shown.contains("Nothing is deleted"), "{}", ran.shown);
    let effect = "the Account commands no longer check these projects";
    assert!(ran.shown.contains(effect), "{}", ran.shown);
    let base = mac.places.base.dir().display().to_string();
    assert!(ran.shown.contains(&base), "says where: {}", ran.shown);
    assert_eq!(mac.known(), [real, unplugged]);

    let index = mac.places.base.root_index();
    let mut after = mac.runtime();
    before.remove(&index);
    let lines = String::from_utf8(after.remove(&index).unwrap()).unwrap();
    assert_eq!(lines.lines().count(), 2, "{lines}");
    let audit = mac.audit();
    assert_eq!(audit.len(), 2 * DEAD);
    for id in ids {
        assert_eq!(mac.outcomes(&id), ["started", "ok"]);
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

/// Ctrl-C between two removals: what is done is named, the rest stays known
/// and unrecorded.
#[test]
fn ctrl_c_between_removals_stops_there() {
    let mac = mac();
    let dead = mac.dead(3);
    let ids: Vec<ProjectId> = dead.iter().map(|d| mac.id_of(d)).collect();
    let term = FakeTerminal::new();
    term.line("yes");
    term.interrupt_on_check(2);

    let ran = mac.forget_as(not_mounted::identity(), term, &[]);

    assert_eq!(ran.code, 130, "{}", ran.all());
    let known = mac.known();
    assert_eq!(known.len(), 2, "{}", ran.all());
    assert!(ran.said.contains("2 projects stay"), "{}", ran.said);
    assert!(!ran.said.contains("Nothing was changed"), "{}", ran.said);
    for (root, id) in dead.iter().zip(&ids) {
        let listed = known.contains(root);
        assert_eq!(ran.said.contains(&root.display().to_string()), !listed);
        let recorded: &[&str] = if listed { &[] } else { &["started", "ok"] };
        assert_eq!(mac.outcomes(id), recorded);
    }
}

/// A removal that fails after it was recorded as started never leaves an
/// `ok` for a project still listed.
#[test]
fn a_removal_that_fails_is_not_recorded_as_done() {
    let mac = mac();
    let dead = mac.dead(2);
    let id = mac.id_of(&dead[0]);
    let folder = mac.places.base.project(&id).dir().to_path_buf();
    set_mode(&folder, 0o500);

    let ran = mac.forget("yes", &[]);

    set_mode(&folder, 0o700);
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(mac.known(), dead[..1]);
    assert_eq!(mac.outcomes(&id), ["started", "failed"]);
    let not = format!("{} was not forgotten", dead[0].display());
    assert!(ran.said.contains(&not), "{}", ran.said);
}

/// A permission error is not "gone": with its record or the root index
/// unreadable, a project is still named as not checked.
#[tokio::test]
async fn a_project_whose_record_cannot_be_looked_up_is_named() {
    for case in ["folder and index", "index alone"] {
        let mac = mac();
        let keychain = FakeSecretStore::new();
        keychain
            .set("stray", SecretString::new(CANARY.into()))
            .unwrap();
        let id = mac.id_of(&mac.project("p"));
        let layout = mac.places.base.project(&id);
        let index = mac.places.base.root_index();
        match case {
            "index alone" => std::fs::remove_file(layout.root_record()).unwrap(),
            _ => set_mode(layout.dir(), 0o000),
        }
        set_mode(&index, 0o000);

        let (code, said) = mac.accounts(&keychain, &[], &["list"]).await;

        set_mode(layout.dir(), 0o700);
        set_mode(&index, 0o600);
        assert_eq!(code, 0, "{case}: {said}");
        assert!(said.contains(&id.to_string()), "{case}: {said}");
    }
}

/// Anything but a `yes` typed at the prompt, a Ctrl-C right after it, and a
/// stdin that is not a terminal, change nothing.
#[test]
fn without_a_typed_yes_nothing_changes() {
    let mac = mac();
    mac.dead(2);
    let before = mac.runtime();
    for (what, code) in [
        ("no", 1),
        ("", 1),
        ("time out", 1),
        ("typed ahead", 1),
        ("ctrl-c", 130),
        ("ctrl-c after yes", 130),
        ("piped", 1),
    ] {
        let term = match what {
            "piped" => FakeTerminal::piped(),
            _ => FakeTerminal::new(),
        };
        match what {
            "time out" => term.time_out(),
            "typed ahead" => term.type_ahead("yes"),
            "ctrl-c" => term.interrupt(),
            "ctrl-c after yes" => {
                term.line("yes");
                term.interrupt_on_check(1);
            }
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
    assert_eq!(mac.outcomes(&mac.id_of(&dead[0])), [""; 0]);
    assert_eq!(mac.audit().len(), 2);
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
