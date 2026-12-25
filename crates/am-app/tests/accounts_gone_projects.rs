//! Story 4.51 (register DR-419; AD-15, AD-32; owner, 2026-12-24): the Account
//! commands give more than two projects they could not reach as a count and
//! the first two paths, those that may come back first, and count the ones
//! whose folders no longer exist. `remove` refuses
//! while any project could not be checked, and nothing forces it (story
//! 5.5a); for one on a disk that is not connected it says to connect the
//! disk. (`migrate`'s sentence is in `accounts_migrate.rs`.) Fakes, a temporary HOME per test
//! and a canary key only.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/not_mounted.rs"]
mod not_mounted;

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "support/account_desk.rs"]
mod account_desk;
use account_desk::accounts;
use am_app::cli::AccountsContext;
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_domain::net::EgressDirectory;
use am_domain::{AuditSink, EgressClient, ProjectIdentity};
use am_testkit::{FakeProjectIdentity, FakeSecretStore, FakeTerminal};

const CANARY: &str = "sk-ant-canary-gone-1f2e3d4c5b6a-GONE";
const ROTATED: &str = "sk-ant-canary-gone-6a5b4c3d2e1f-NEXT";
const COMPANY: &str = "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n";
/// How many the owner's real `accounts add` listed.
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
    keychain: Arc<FakeSecretStore>,
}

fn mac() -> Mac {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Mac {
        dir,
        places,
        keychain: FakeSecretStore::new(),
    }
}

fn aside(root: &Path) -> PathBuf {
    root.with_extension("aside")
}

impl Mac {
    /// A project opened once on this Mac.
    fn project(&self, name: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
        let root = root.canonicalize().unwrap();
        let req = OpenRequest {
            root: root.clone(),
            confirm_move: false,
            take_over: false,
        };
        open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &req,
            &mut NoPrompt,
        )
        .unwrap();
        root
    }

    /// `n` known projects whose folders are gone. (Renamed, not deleted, so
    /// that no later folder reuses an inode on Linux.)
    fn dead(&self, n: usize) -> Vec<PathBuf> {
        let roots: Vec<PathBuf> = (0..n).map(|i| self.project(&format!("dead-{i}"))).collect();
        for root in &roots {
            std::fs::rename(root, aside(root)).unwrap();
        }
        roots
    }

    /// A known project on a volume that is not mounted.
    fn unplugged(&self) -> PathBuf {
        let root = self.project("unplugged");
        not_mounted::recorded_there(&self.places, &root);
        std::fs::rename(&root, aside(&root)).unwrap();
        root
    }

    async fn run_as(
        &self,
        identity: Arc<dyn ProjectIdentity>,
        term: FakeTerminal,
        args: &[&str],
    ) -> (i32, String) {
        let ctx = AccountsContext {
            places: self.places.clone(),
            identity,
            terminal: Box::new(term.clone()),
            secrets: self.keychain.clone(),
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

    /// The command with `typed` at its prompts: its exit code and all it
    /// said, on the terminal and in its output.
    async fn run(&self, typed: &[&str], args: &[&str]) -> (i32, String) {
        let term = FakeTerminal::new();
        for line in typed {
            term.line(line);
        }
        self.run_as(not_mounted::identity(), term, args).await
    }

    async fn add(&self) -> (i32, String) {
        let args = ["add", "cloud", "--provider", "anthropic"];
        self.run(&["cloud", CANARY], &args).await
    }
}

/// `said` gives the 24 projects `times` times as a count with two paths, the
/// one that may come back first, and names the command that drops the 23
/// that are gone.
fn counted(said: &str, unplugged: &str, times: usize, what: &str) {
    let list = format!("{} projects; first: {unplugged}, ", DEAD + 1);
    assert_eq!(said.matches(&list).count(), times, "{what}: {said}");
    assert_eq!(said.matches("/dead-").count(), times, "{what}: {said}");
    let gone = format!(
        "({DEAD} whose folders no longer exist: run `agentic projects forget` to take them off this Mac's list)"
    );
    assert_eq!(said.matches(&gone).count(), times, "{what}: {said}");
}

/// 23 known projects are gone and one is on an unmounted volume: `add`,
/// and `change --new-key` give a count and the first two paths, the
/// unmounted one always among them; a removal names every one and is
/// refused, with no way to force it (story 5.5a); no project's record
/// changes.
#[tokio::test]
async fn gone_projects_are_a_count_and_an_unmounted_one_is_named() {
    let mac = mac();
    mac.dead(DEAD);
    let unplugged = mac.unplugged().display().to_string();
    let known = am_app::runtime::records(&mac.places.base);
    assert_eq!(known.len(), DEAD + 1);

    let (code, said) = mac.add().await;
    assert_eq!(code, 0, "{said}");
    counted(&said, &unplugged, 1, "add");
    assert!(said.contains("not checked"), "{said}");

    let change = ["change", "cloud", "--new-key"];
    let (code, said) = mac.run(&["cloud", "yes", ROTATED], &change).await;
    assert_eq!(code, 0, "{said}");
    counted(&said, &unplugged, 1, "change");

    let (code, said) = mac.run(&[], &["remove", "cloud"]).await;
    assert_eq!(code, 1, "{said}");
    // Remove names every one of them (AD-15 *Remove*).
    assert_eq!(said.matches("/dead-").count(), DEAD, "{said}");
    assert!(said.contains(&unplugged), "{said}");
    let forget = format!("({DEAD} whose folders no longer exist: run `agentic projects forget`");
    assert!(said.contains(&forget), "{said}");
    let connect = format!("connect the disk that holds {unplugged}");
    assert!(said.contains(&connect), "{said}");
    assert!(!said.contains("--force"), "{said}");
    assert!(am_config::accounts_file(mac.places.user.dir()).has("cloud"));

    assert_eq!(am_app::runtime::records(&mac.places.base), known);
}

/// `remove` still refuses when the only project it could not check is gone.
#[tokio::test]
async fn one_gone_project_alone_still_refuses_a_remove() {
    let mac = mac();
    let dead = mac.dead(1);
    assert_eq!(mac.add().await.0, 0);

    let (code, said) = mac.run(&[], &["remove", "cloud"]).await;

    assert_eq!(code, 1, "{said}");
    let named = format!(
        "{} (1 whose folder no longer exists: run `agentic projects forget` to take it off this Mac's list)",
        dead[0].display()
    );
    assert!(said.contains(&named), "{said}");
    assert!(!said.contains("--force"), "{said}");
}

/// Gone is only what the identity tools say is gone: when they fail, the
/// project is named, and so is a folder that is there with no
/// `company.yaml`.
#[tokio::test]
async fn a_project_that_may_not_be_gone_is_named() {
    let mac = mac();
    let dead = mac.dead(1);
    let emptied = mac.project("emptied");
    std::fs::remove_file(emptied.join("company.yaml")).unwrap();
    let identity = FakeProjectIdentity::new("Test Mac");
    identity.fail_locate(am_domain::IdentityError::Tool {
        tool: "fake diskutil".into(),
        output: "no answer".into(),
    });
    let term = FakeTerminal::new();
    term.line("cloud");
    term.line(CANARY);

    let args = ["add", "cloud", "--provider", "anthropic"];
    let (code, said) = mac.run_as(Arc::new(identity), term, &args).await;

    assert_eq!(code, 0, "{said}");
    assert!(said.contains(&dead[0].display().to_string()), "{said}");
    assert!(said.contains(&emptied.display().to_string()), "{said}");
    assert!(!said.contains("no longer exist"), "{said}");
}

/// The count hides no change: while an `add` waits, the gone project comes
/// back and another one goes. The count is still 1, and the add is refused,
/// because the projects it did not check are not those that were confirmed.
/// (Until story 5.5a this was shown on `remove --force`, which is gone.)
#[tokio::test]
async fn another_project_gone_behind_the_same_count_refuses_the_add() {
    let mac = mac();
    let back = mac.dead(1).remove(0);
    let goes = mac.project("goes");
    let term = FakeTerminal::new();
    term.line_and("cloud", move || {
        std::fs::rename(aside(&back), &back).unwrap();
        std::fs::rename(&goes, aside(&goes)).unwrap();
    });
    term.line(CANARY);

    let args = ["add", "cloud", "--provider", "anthropic"];
    let (code, said) = mac.run_as(not_mounted::identity(), term, &args).await;

    assert_eq!(code, 1, "{said}");
    assert!(said.contains("changed"), "{said}");
    assert!(!am_config::accounts_file(mac.places.user.dir()).has("cloud"));
}

/// A project that goes while a `remove` waits refuses it: it could not be
/// checked for the Account.
#[tokio::test]
async fn a_project_that_goes_while_a_remove_waits_refuses_it() {
    let mac = mac();
    let goes = mac.project("goes");
    assert_eq!(mac.add().await.0, 0);
    let term = FakeTerminal::new();
    term.line("cloud");
    term.line_and("yes", move || {
        std::fs::rename(&goes, aside(&goes)).unwrap();
    });

    let args = ["remove", "cloud"];
    let (code, said) = mac.run_as(not_mounted::identity(), term, &args).await;

    assert_eq!(code, 1, "{said}");
    assert!(said.contains("changed since you were shown this"), "{said}");
    assert!(am_config::accounts_file(mac.places.user.dir()).has("cloud"));
}
