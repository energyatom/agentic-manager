//! Story 4.52 (AD-15 *Remove*, *Record*; AD-17; AD-25; DR-425): removing an
//! Account deletes its Keychain entry itself. Story 5.5a: the removal is the
//! Account card's; `remove <id> [--keep-key]` here drives its desk through
//! `support/account_desk.rs`, every other word `am_app::cli::accounts`,
//! with am-testkit's fakes and a temporary HOME per test; the Keychain is a
//! FakeSecretStore behind a store that records every call and can refuse or
//! crash. Canary keys only; no network. The rows are the story plan's.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/widening.rs"]
mod widening_confirm;
use widening_confirm::ConfirmAll as _;
#[path = "support/account_desk.rs"]
mod account_desk;
#[path = "support/not_mounted.rs"]
mod not_mounted;
#[path = "support/user_lock_wait.rs"]
mod user_lock_wait;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use account_desk::accounts;
use am_app::cli::AccountsContext;
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_domain::net::EgressDirectory;
use am_domain::{
    Actor, AuditSink, EgressClient, HistoryEntry, SecretError, SecretStore, SecretString,
};
use am_store::user::{UserReader, UserStore};
use am_testkit::{FakeProjectIdentity, FakeSecretStore, FakeTerminal};

const CANARY: &str = "sk-ant-canary-remove-0a1b2c3d4e5f-WXYZ";
const ROTATED: &str = "sk-ant-canary-rotated-7c7c7c7c-ROTA";
const LEFTOVER: &str = "canary-left-by-an-earlier-setup-LEFT";
const OTHER: &str = "canary-of-another-entry-OTHR";
const USER_FILE: &str = "accounts.yaml";
const LOOP: &str = "http://127.0.0.1:8080/v1";
const OLLAMA: &str = "http://127.0.0.1:11500";
const YES: &str = "yes";
/// The settled words (owner) for an entry that went between two runs.
const GONE: &str = "The key was there when the removal started and is gone now.";
const DELETED: &str = "was deleted from this Mac's Keychain";
/// Story 5.5a: where a removal is made, and finished.
const FINISH: &str = "Account card in Models & Costs";

const COMPANY: &str = "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n";
const LOCAL_MODEL: &str = "model:\n  account: local-lmstudio\n  model: example-local\n";

fn seat(rest: &str) -> String {
    format!(
        "---\nschema_version: 2\nname: Alpha\nrole: Analyst\nteam: core\n{rest}---\nDo the work.\n"
    )
}

fn fallback_seat(account: &str) -> String {
    seat(&format!(
        "{LOCAL_MODEL}fallback:\n  - account: {account}\n    model: example-large\n"
    ))
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

// ------------------------------------------------------------------- env

/// A temporary HOME with its places, and a folder for projects.
struct Env {
    dir: tempfile::TempDir,
    places: Places,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env { dir, places }
}

impl Env {
    /// A project holding `files`, opened once on this Mac and closed again.
    fn project(&self, name: &str, files: &[(&str, String)]) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
        for (rel, text) in files {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let root = root.canonicalize().unwrap();
        let req = OpenRequest {
            root: root.clone(),
            confirm_move: false,
            take_over: false,
        };
        drop(
            open_project(
                &self.places,
                &FakeProjectIdentity::new("Test Mac"),
                &req,
                &mut NoPrompt,
            )
            .unwrap(),
        );
        root
    }

    /// A project this Mac knows on a volume that is not mounted.
    fn unreachable(&self, name: &str, account: &str) -> String {
        let gone = self.project(name, &[("seats/alpha.md", fallback_seat(account))]);
        let text = gone.display().to_string();
        not_mounted::recorded_there(&self.places, &gone);
        std::fs::remove_dir_all(&gone).unwrap();
        text
    }

    fn path(&self) -> PathBuf {
        self.places.user.accounts_file()
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.path()).unwrap_or_default()
    }

    fn has(&self, id: &str) -> bool {
        am_config::accounts_file(self.places.user.dir()).has(id)
    }

    fn reader(&self) -> UserReader {
        UserReader::open(&self.places.user).unwrap()
    }

    fn history(&self) -> Vec<HistoryEntry> {
        self.reader().config_history(None).unwrap()
    }

    fn audit(&self) -> String {
        let mut out = Vec::new();
        self.reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn pending(&self) -> usize {
        self.reader().config_intents().unwrap().len()
    }

    fn writer(&self) -> am_config::ConfigWriter {
        let guard = UserStore::locked(&self.places.user, Duration::from_secs(10)).unwrap();
        am_config::ConfigWriter::for_user_accounts(self.places.user.dir(), Arc::new(guard)).unwrap()
    }

    /// Everything a refused command must leave as it was.
    fn state(&self) -> (String, usize, String) {
        (self.text(), self.history().len(), self.audit())
    }

    /// Changes the file by hand to `text`, and a Reload accepts it (a write
    /// a crash left pending is settled first, on the bytes it left).
    fn accepted_hand_edit(&self, text: &str) {
        self.writer().reconcile(owner()).unwrap();
        std::fs::write(self.path(), text).unwrap();
        let sha = am_config::accounts_file(self.places.user.dir())
            .sha256
            .unwrap();
        self.writer()
            .take_in_outside_edit(owner(), &sha)
            .unwrap()
            .expect("the hand edit is a change");
    }

    /// The file written by hand, owner-only as the commands require.
    fn by_hand(&self, text: &str) {
        use std::os::unix::fs::PermissionsExt as _;
        let only_owner = |path: &std::path::Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        std::fs::create_dir_all(self.places.user.dir()).unwrap();
        only_owner(self.places.user.dir(), 0o700);
        std::fs::write(self.path(), text).unwrap();
        only_owner(&self.path(), 0o600);
    }

    /// The next write of the user file stops at `point`, as a crash would.
    fn fail_at(&self, point: Option<am_config::FailPoint>) {
        am_app::runtime::testing::fail_writer_at(self.places.user.dir(), point);
    }

    /// The `account_removed` notes of `id` with `reason`, oldest first.
    fn removals(&self, id: &str, reason: &str) -> Vec<String> {
        self.audit()
            .lines()
            .filter(|l| {
                has(l, "kind", "account_removed")
                    && has(l, "account", id)
                    && has(l, "reason", reason)
            })
            .map(str::to_string)
            .collect()
    }

    /// What each `remove_started` of `id` recorded.
    fn started(&self, id: &str) -> Vec<String> {
        self.removals(id, "remove_started")
            .iter()
            .map(|l| field(l, "keychain_entry"))
            .collect()
    }

    /// What each finished removal of `id` recorded.
    fn removed(&self, id: &str) -> Vec<String> {
        self.removals(id, "removed")
            .iter()
            .map(|l| field(l, "keychain_entry"))
            .collect()
    }
}

fn has(line: &str, key: &str, value: &str) -> bool {
    line.contains(&format!("\"{key}\":\"{value}\""))
}

fn field(line: &str, key: &str) -> String {
    let at = line
        .find(&format!("\"{key}\":\""))
        .unwrap_or_else(|| panic!("no {key} in {line}"))
        + key.len()
        + 4;
    line[at..].split('"').next().unwrap().to_string()
}

// ------------------------------------------------------------------- kit

struct Ran {
    code: i32,
    out: String,
    err: String,
    shown: String,
}

impl Ran {
    fn all(&self) -> String {
        format!("{}\n{}\n{}", self.out, self.err, self.shown)
    }
}

type Hook = Box<dyn FnOnce() + Send>;

/// A Keychain that records every call in order and, when told, refuses
/// `exists` or `delete`, runs a hook before a delete, or dies there.
struct Recording {
    inner: Arc<FakeSecretStore>,
    calls: Mutex<Vec<String>>,
    refuse_exists: AtomicBool,
    refuse_delete: AtomicBool,
    at_delete: Mutex<Option<Hook>>,
    /// The process dies (a panic) `before delete` or `after delete`.
    crash_at: Mutex<Option<&'static str>>,
}

impl Recording {
    fn call(&self, kind: &str, account: &str) {
        self.calls.lock().unwrap().push(format!("{kind}:{account}"));
    }

    fn crash_if(&self, step: &str) {
        let at = *self.crash_at.lock().unwrap();
        assert!(at != Some(step), "injected crash {step}");
    }
}

impl SecretStore for Recording {
    fn exists(&self, account: &str) -> Result<bool, SecretError> {
        self.call("exists", account);
        if self.refuse_exists.load(Ordering::SeqCst) {
            return Err(SecretError::Store("the keychain is locked".into()));
        }
        self.inner.exists(account)
    }
    fn get(&self, account: &str) -> Result<Option<SecretString>, SecretError> {
        self.call("get", account);
        self.inner.get(account)
    }
    fn set(&self, account: &str, secret: SecretString) -> Result<(), SecretError> {
        self.call("set", account);
        self.inner.set(account, secret)
    }
    /// Not recorded: `list`'s one search is of no Account (story 4.53).
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        self.inner.list_names()
    }
    fn delete(&self, account: &str) -> Result<(), SecretError> {
        self.call("delete", account);
        if self.refuse_delete.load(Ordering::SeqCst) {
            return Err(SecretError::Store("the keychain is locked".into()));
        }
        if let Some(hook) = self.at_delete.lock().unwrap().take() {
            hook();
        }
        self.crash_if("before delete");
        let done = self.inner.delete(account);
        self.crash_if("after delete");
        done
    }
}

struct Kit {
    term: FakeTerminal,
    store: Arc<Recording>,
}

impl Kit {
    fn new(term: FakeTerminal, keychain: &Arc<FakeSecretStore>) -> Kit {
        Kit {
            term,
            store: Arc::new(Recording {
                inner: keychain.clone(),
                calls: Mutex::new(Vec::new()),
                refuse_exists: AtomicBool::new(false),
                refuse_delete: AtomicBool::new(false),
                at_delete: Mutex::new(None),
                crash_at: Mutex::new(None),
            }),
        }
    }

    fn typing(keychain: &Arc<FakeSecretStore>, typed: &[&str]) -> Kit {
        let kit = Kit::new(FakeTerminal::new(), keychain);
        for line in typed {
            kit.term.line(line);
        }
        kit
    }

    fn calls(&self) -> Vec<String> {
        self.store.calls.lock().unwrap().clone()
    }

    async fn run(&self, env: &Env, args: &[&str]) -> Ran {
        let factory = Arc::new(
            move |_directory: Arc<dyn EgressDirectory>, _audit: Arc<dyn AuditSink>| {
                am_testkit::FakeEgress::new() as Arc<dyn EgressClient>
            },
        );
        let ctx = AccountsContext {
            places: env.places.clone(),
            identity: not_mounted::identity(),
            terminal: Box::new(self.term.clone()),
            secrets: self.store.clone(),
            egress: factory,
        };
        let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = accounts(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
            shown: self.term.shown(),
        }
    }
}

/// Runs the command on its own thread and tells whether it crashed there.
fn crashes(kit: &Kit, env: &Env, args: &[&str]) -> bool {
    std::thread::scope(|s| {
        s.spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(kit.run(env, args))
                .code
        })
        .join()
        .is_err()
    })
}

/// The id and `yes` typed, whatever `args` say.
async fn confirmed(env: &Env, keychain: &Arc<FakeSecretStore>, args: &[&str]) -> (Kit, Ran) {
    let kit = Kit::typing(keychain, &[args[1], YES]);
    let ran = kit.run(env, args).await;
    (kit, ran)
}

/// `remove <args>` on a terminal where nobody types anything.
async fn untyped(env: &Env, keychain: &Arc<FakeSecretStore>, args: &[&str]) -> (Kit, Ran) {
    let kit = Kit::new(FakeTerminal::new(), keychain);
    let ran = kit.run(env, args).await;
    assert_eq!(kit.term.reads(), 0, "nothing is asked: {}", ran.all());
    (kit, ran)
}

const REMOVE: [&str; 2] = ["remove", "cloud"];
const KEEP: [&str; 3] = ["remove", "cloud", "--keep-key"];

/// `cloud` (anthropic), added with the canary.
async fn cloud(env: &Env, keychain: &Arc<FakeSecretStore>) {
    let kit = Kit::typing(keychain, &["cloud", CANARY]);
    let ran = kit
        .run(env, &["add", "cloud", "--provider", "anthropic"])
        .await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
}

/// A keyless Account on this Mac.
async fn keyless(env: &Env, keychain: &Arc<FakeSecretStore>, id: &str, provider: &str, url: &str) {
    let kit = Kit::typing(keychain, &[id]);
    let args = [
        "add",
        id,
        "--provider",
        provider,
        "--base-url",
        url,
        "--no-key",
    ];
    let ran = kit.run(env, &args).await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
    assert!(kit.calls().is_empty(), "a keyless add makes no call");
}

/// Where a removal of `cloud` is cut short.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cut {
    BeforeDelete,
    AfterDelete,
    BeforeFile,
    /// The file is written, its History entry is not committed.
    AfterFile,
}

async fn cut(env: &Env, keychain: &Arc<FakeSecretStore>, args: &[&str], at: Cut) {
    let kit = Kit::typing(keychain, &[args[1], YES]);
    match at {
        Cut::BeforeDelete | Cut::AfterDelete => {
            let step = if at == Cut::BeforeDelete {
                "before delete"
            } else {
                "after delete"
            };
            *kit.store.crash_at.lock().unwrap() = Some(step);
            assert!(crashes(&kit, env, args), "{at:?}: it crashed there");
        }
        Cut::BeforeFile | Cut::AfterFile => {
            env.fail_at(Some(if at == Cut::BeforeFile {
                am_config::FailPoint::BeforeRename
            } else {
                am_config::FailPoint::AfterRename
            }));
            let ran = kit.run(env, args).await;
            env.fail_at(None);
            assert_eq!(ran.code, 1, "{at:?}: {}", ran.all());
        }
    }
    assert_eq!(env.has(args[1]), at != Cut::AfterFile, "{at:?}: the file");
    assert!(env.removed(args[1]).is_empty(), "{at:?}: not recorded yet");
}

/// `id`'s removal did not finish: no key is used, `list` reads none, and
/// every place that says so names the card, never that it was removed.
async fn unfinished(env: &Env, keychain: &Arc<FakeSecretStore>, id: &str, at: &str) -> [String; 3] {
    let kit = Kit::new(FakeTerminal::piped(), keychain);
    let test = kit.run(env, &["test", id, "--model", "m"]).await;
    assert_eq!(test.code, 1, "{at}: {}", test.all());
    assert!(kit.calls().is_empty(), "{at}: test: {:?}", kit.calls());
    let kit = Kit::new(FakeTerminal::piped(), keychain);
    let list = kit.run(env, &["list"]).await;
    let get = format!("get:{id}");
    assert!(!kit.calls().contains(&get), "{at}: list reads no key");
    let line = list
        .out
        .lines()
        .find(|l| l.split_whitespace().next() == Some(id))
        .unwrap_or_else(|| panic!("{at}: listed: {}", list.all()))
        .to_string();
    let check = am_app::key_use::check(&env.places, id)
        .err()
        .unwrap_or_else(|| panic!("{at}: the key-use check refuses"))
        .words(id);
    let all = [test.err, line, check];
    for words in &all {
        assert!(words.contains(FINISH), "{at}: {words}");
        assert!(words.contains("did not finish"), "{at}: {words}");
        assert!(!words.contains("was removed"), "{at}: {words}");
    }
    all
}

/// No canary, whole or its last four characters, in a file of the app data
/// dir or in what was printed.
fn assert_no_key(env: &Env, ran: &[&Ran]) {
    for key in [CANARY, ROTATED, LEFTOVER, OTHER] {
        for ran in ran {
            assert!(!ran.all().contains(key), "printed");
            assert!(!ran.all().contains(&key[key.len() - 4..]), "a part printed");
        }
        for name in [USER_FILE, "user.db", "user.db-wal"] {
            let bytes = std::fs::read(env.places.user.dir().join(name)).unwrap_or_default();
            assert!(
                !bytes.windows(key.len()).any(|w| w == key.as_bytes()),
                "{name} holds a key"
            );
        }
        assert!(!env.audit().contains(key));
    }
}

// ----------------------------------------------------------------- tests

/// Row 1: one `exists`, one `delete`, nothing read; the start is recorded
/// before the delete and the file changes after it; one History entry and
/// one `removed` say the key was deleted.
#[tokio::test]
async fn removing_a_keyed_account_deletes_its_key_and_says_so() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let history = env.history().len();

    let kit = Kit::typing(&keychain, &["cloud", YES]);
    let seen = Arc::new(Mutex::new(None));
    let (places, saw) = (env.places.clone(), seen.clone());
    *kit.store.at_delete.lock().unwrap() = Some(Box::new(move || {
        let mut audit = Vec::new();
        UserReader::open(&places.user)
            .unwrap()
            .export_audit_jsonl(&mut audit)
            .unwrap();
        let file = am_config::accounts_file(places.user.dir());
        *saw.lock().unwrap() = Some((String::from_utf8(audit).unwrap(), file.has("cloud")));
    }));
    let ran = kit.run(&env, &REMOVE).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    // Story 5.5a: the desk's sentence, as the dialog shows it (the prompts
    // after it are the test's own).
    assert!(
        ran.shown.starts_with("Removing the Account 'cloud' (provider anthropic, https://api.anthropic.com) from this Mac, for every project. The key will be deleted from this Mac's Keychain, and it still works at the provider until you revoke it there.\n"),
        "{}",
        ran.shown
    );
    assert_eq!(kit.term.reads(), 2, "the id, then yes");
    assert_eq!(kit.calls(), vec!["exists:cloud", "delete:cloud"]);
    assert_eq!(keychain.exists("cloud"), Ok(false), "the entry is gone");
    assert!(!env.has("cloud"));

    let (audit, in_file) = seen.lock().unwrap().take().expect("the delete ran");
    assert!(in_file, "the file still held it at the delete");
    assert!(audit.contains("\"reason\":\"remove_started\""), "{audit}");
    assert!(!audit.contains("\"reason\":\"removed\""), "{audit}");
    assert_eq!(env.started("cloud"), vec!["present"]);
    assert_eq!(env.removed("cloud"), vec!["deleted"]);
    for line in env
        .audit()
        .lines()
        .filter(|l| l.contains("account_removed"))
    {
        assert!(has(line, "person", "owner"), "by the owner: {line}");
    }

    let entries = env.history();
    assert_eq!(entries.len(), history + 1, "one History entry");
    let entry = entries.last().unwrap();
    assert!(entry.diff.contains("'cloud'") && entry.diff.contains(DELETED));
    assert!(entry.diff.contains("-  - id: cloud"), "{}", entry.diff);
    assert!(ran.out.contains(DELETED), "{}", ran.out);
    assert!(ran.out.contains(&entry.id), "{}", ran.out);
    assert!(ran.out.contains("needs a new key"), "Undo: {}", ran.out);
    assert!(!ran.out.contains("can be undone"), "{}", ran.out);
    assert_no_key(&env, &[&ran]);

    let (kit, ran) = untyped(&env, &keychain, &REMOVE).await;
    assert_eq!(ran.code, 1);
    assert!(ran.err.contains("no Account with the id given"));
    assert!(kit.calls().is_empty());
}

/// Row 2: without the typed id and then `yes` there is no Keychain call and
/// nothing is written: planning a removal does neither. (Story 5.5a: the
/// server checks the id and the yes, in am-server's accounts_api.rs; the
/// pipe and the Ctrl-C after yes went with the terminal.)
#[tokio::test]
async fn without_the_id_and_yes_nothing_happens() {
    // (what, the lines typed, what the terminal does then, the exit code)
    let cases: [(&str, &[&str], &str, i32); 11] = [
        ("a wrong id", &["clout", YES], "", 1),
        ("y", &["cloud", "y"], "", 1),
        ("YES", &["cloud", "YES"], "", 1),
        ("an empty answer", &["cloud", ""], "", 1),
        ("end of input at the id", &[], "", 1),
        ("end of input at yes", &["cloud"], "", 1),
        ("yes typed ahead", &["cloud"], "typed ahead", 1),
        ("Ctrl-C at the id", &[], "interrupt", 130),
        ("Ctrl-C at yes", &["cloud"], "interrupt", 130),
        ("time-out at the id", &[], "time out", 1),
        ("time-out at yes", &["cloud"], "time out", 1),
    ];
    // Every case is run before any fails the test, each on its own Mac and
    // with its own typed lines, so one case never hides another.
    let mut wrong = Vec::new();
    for (what, lines, then, code) in cases {
        for args in [&REMOVE[..], &KEEP[..]] {
            let env = env();
            let keychain = FakeSecretStore::new();
            cloud(&env, &keychain).await;
            let before = env.state();
            let term = FakeTerminal::new();
            for line in lines {
                term.line(line);
            }
            match then {
                "interrupt" => term.interrupt(),
                "time out" => term.time_out(),
                "typed ahead" => term.type_ahead(YES),
                _ => {}
            }
            let kit = Kit::new(term, &keychain);
            let ran = kit.run(&env, args).await;
            let refused = ran.code == code
                && kit.calls().is_empty()
                && env.state() == before
                && keychain.exists("cloud") == Ok(true);
            if !refused {
                wrong.push(format!("{what} {args:?}: exit {}", ran.code));
            }
        }
    }
    assert!(wrong.is_empty(), "not refused: {wrong:#?}");
}

/// Row 3: a crash before the file is written leaves the Account in the file
/// with no key used; the same command finishes it, with no second start.
#[tokio::test]
async fn a_crash_before_the_file_write_is_finished_by_the_same_command() {
    for (at, calls, outcome, says) in [
        (
            Cut::BeforeDelete,
            vec!["exists:cloud", "delete:cloud"],
            "deleted",
            DELETED,
        ),
        (Cut::AfterDelete, vec!["exists:cloud"], "gone", GONE),
        (Cut::BeforeFile, vec!["exists:cloud"], "gone", GONE),
    ] {
        let env = env();
        let keychain = FakeSecretStore::new();
        cloud(&env, &keychain).await;
        cut(&env, &keychain, &REMOVE, at).await;
        unfinished(&env, &keychain, "cloud", &format!("{at:?}")).await;

        let (kit, ran) = confirmed(&env, &keychain, &REMOVE).await;
        assert_eq!(ran.code, 0, "{at:?}: {}", ran.all());
        assert_eq!(kit.term.reads(), 2, "{at:?}: the id and yes again");
        assert!(
            ran.shown
                .contains("will be deleted from this Mac's Keychain")
        );
        assert_eq!(kit.calls(), calls, "{at:?}");
        assert_eq!(env.started("cloud"), vec!["present"], "{at:?}: one start");
        assert_eq!(env.removed("cloud"), vec![outcome], "{at:?}");
        let entry = env.history().pop().unwrap();
        assert!(entry.diff.contains(says), "{at:?}: {}", entry.diff);
        assert!(ran.out.contains(says), "{at:?}: {}", ran.out);
        assert!(!env.has("cloud"), "{at:?}");
        assert_eq!(env.pending(), 0, "{at:?}");
        assert_no_key(&env, &[&ran]);
    }
}

/// Row 4: a rerun records what it finds: an entry a person deleted in
/// between is `gone`, none at either time is `absent`, and one that
/// appeared since is deleted and recorded so.
#[tokio::test]
async fn what_a_rerun_finds_decides_what_it_records() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    cut(&env, &keychain, &REMOVE, Cut::BeforeDelete).await;
    keychain.delete("cloud").unwrap();
    let (kit, ran) = confirmed(&env, &keychain, &REMOVE).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(kit.calls(), vec!["exists:cloud"]);
    assert_eq!(env.removed("cloud"), vec!["gone"]);
    assert!(ran.out.contains(GONE), "{}", ran.out);

    for appears in [false, true] {
        let env = self::env();
        let keychain = FakeSecretStore::new();
        cloud(&env, &keychain).await;
        keychain.delete("cloud").unwrap();
        cut(&env, &keychain, &REMOVE, Cut::BeforeFile).await;
        assert_eq!(env.started("cloud"), vec!["absent"]);
        if appears {
            keychain
                .set("cloud", SecretString::new(LEFTOVER.into()))
                .unwrap();
        }
        let (kit, ran) = confirmed(&env, &keychain, &REMOVE).await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        let diff = env.history().pop().unwrap().diff;
        if appears {
            assert_eq!(kit.calls(), vec!["exists:cloud", "delete:cloud"]);
            assert_eq!(env.removed("cloud"), vec!["deleted"]);
            assert!(diff.contains(DELETED), "{diff}");
        } else {
            assert_eq!(kit.calls(), vec!["exists:cloud"]);
            assert_eq!(env.started("cloud"), vec!["absent"], "one start");
            assert_eq!(env.removed("cloud"), vec!["absent"]);
            for words in [&diff, &ran.out] {
                assert!(!words.contains("was deleted"), "{words}");
                assert!(!words.contains("is gone now"), "{words}");
            }
        }
        assert_eq!(keychain.exists("cloud"), Ok(false));
        assert_no_key(&env, &[&ran]);
    }
}

/// Row 5: the file is written and the commit is not. The same command is
/// not refused as unknown, asks nothing and makes no Keychain call; no
/// pending write is left and the removal is recorded once, by the settling
/// of the write, with what the run that made it did. A run after that is
/// unknown, also when another command settled it.
#[tokio::test]
async fn a_crash_after_the_file_write_is_finished_without_asking() {
    for (args, outcome) in [(&REMOVE[..], "deleted"), (&KEEP[..], "kept")] {
        for between in [false, true] {
            let env = env();
            let keychain = FakeSecretStore::new();
            cloud(&env, &keychain).await;
            let history = env.history().len();
            cut(&env, &keychain, args, Cut::AfterFile).await;
            assert_eq!(env.pending(), 1);
            let mut more = 1;
            if between {
                let list = Kit::new(FakeTerminal::piped(), &keychain)
                    .run(&env, &["list"])
                    .await;
                assert_eq!(list.code, 0, "{}", list.all());
                assert_eq!(env.pending(), 1, "list settles nothing");
                keyless(&env, &keychain, "llama", "openai-compatible", LOOP).await;
                more = 2;
            } else {
                let (kit, ran) = untyped(&env, &keychain, args).await;
                assert_eq!(ran.code, 0, "{args:?}: {}", ran.all());
                assert!(kit.calls().is_empty(), "{:?}", kit.calls());
                assert!(ran.out.contains("removal"), "{}", ran.out);
                assert!(ran.out.contains("is finished"), "{}", ran.out);
                assert_no_key(&env, &[&ran]);
            }
            assert_eq!(env.pending(), 0, "{args:?}");
            assert_eq!(env.removed("cloud"), vec![outcome], "{args:?}");
            assert_eq!(env.history().len(), history + more, "{args:?}");
            assert_eq!(keychain.exists("cloud"), Ok(outcome == "kept"));

            let before = env.state();
            let (kit, ran) = untyped(&env, &keychain, args).await;
            assert_eq!(ran.code, 1, "{}", ran.all());
            assert!(ran.err.contains("no Account with the id given"));
            assert!(kit.calls().is_empty());
            assert_eq!(env.state(), before);
        }
    }
}

/// Row 6: after the typed id and `yes` recorded a start, the Account left
/// the file another way (an accepted hand edit). The command asks and
/// deletes nothing, and commits the missing record with a History entry
/// that changed nothing.
#[tokio::test]
async fn an_unfinished_removal_whose_account_left_the_file_is_recorded() {
    // (start: entry there, --keep-key; entry there now; the calls; outcome)
    for (there, keep_start, now, calls, outcome) in [
        (true, false, false, vec!["exists:cloud"], "gone"),
        (true, false, true, vec!["exists:cloud"], "kept"),
        (false, false, false, vec![], "absent"),
        (true, true, true, vec![], "kept"),
    ] {
        for args in [&REMOVE[..], &KEEP[..]] {
            let at = format!("{there} {keep_start} {now} {args:?}");
            let env = env();
            let keychain = FakeSecretStore::new();
            keyless(&env, &keychain, "llama", "openai-compatible", LOOP).await;
            let without = env.text();
            cloud(&env, &keychain).await;
            if !there {
                keychain.delete("cloud").unwrap();
            }
            let start = if keep_start { &KEEP[..] } else { &REMOVE[..] };
            let cut_at = if there && !keep_start && now {
                Cut::BeforeDelete
            } else {
                Cut::BeforeFile
            };
            cut(&env, &keychain, start, cut_at).await;
            env.accepted_hand_edit(&without);
            let history = env.history().len();

            let (kit, ran) = untyped(&env, &keychain, args).await;
            assert_eq!(ran.code, 0, "{at}: {}", ran.all());
            assert_eq!(ran.shown, "", "{at}: no sentence");
            assert_eq!(kit.calls(), calls, "{at}");
            assert_eq!(env.removed("cloud"), vec![outcome], "{at}");
            assert_eq!(env.text(), without, "{at}: the file stays");
            assert_eq!(env.history().len(), history + 1, "{at}");
            let entry = env.history().pop().unwrap();
            assert_eq!(entry.before, entry.after, "{at}");
            assert!(entry.diff.contains("'cloud'"), "{at}: {}", entry.diff);
            assert!(ran.out.contains("is finished"), "{at}: {}", ran.out);
            match outcome {
                "gone" => assert!(ran.out.contains(GONE) && entry.diff.contains(GONE)),
                "kept" => assert!(ran.out.contains("Keychain Access"), "{at}: {}", ran.out),
                _ => assert!(ran.out.contains("no key"), "{at}: {}", ran.out),
            }
            // A deletion the owner confirmed and did not get is said.
            let not_done = outcome == "kept" && !keep_start && args.len() == 2;
            for words in [&entry.diff, &ran.out] {
                let says = words.contains("The deletion you confirmed did not happen");
                assert_eq!(says, not_done, "{at}: {words}");
            }
            assert_eq!(keychain.exists("cloud"), Ok(now), "{at}: nothing deleted");

            let err = env.writer().undo_any(owner(), &entry.id).unwrap_err();
            assert!(err.to_string().contains("removal"), "{at}: {err}");
            let (_, third) = untyped(&env, &keychain, args).await;
            assert!(third.err.contains("no Account with the id given"));
        }
    }
}

/// Row 6, review round 1: the same for a keyless Account whose removal
/// started with `--keep-key`: no words claim it had a key. When a key of an
/// earlier setup may be there, they say so.
#[tokio::test]
async fn an_unfinished_keyless_removal_never_claims_a_key() {
    for keyed_before in [false, true] {
        let env = env();
        let keychain = FakeSecretStore::new();
        keyless(&env, &keychain, "llama", "openai-compatible", LOOP).await;
        let without = env.text();
        if keyed_before {
            cloud(&env, &keychain).await;
            let args = [
                "change",
                "cloud",
                "--provider",
                "openai-compatible",
                "--base-url",
                LOOP,
                "--no-key",
            ];
            let (_, ran) = confirmed(&env, &keychain, &args).await;
            assert_eq!(ran.code, 0, "{}", ran.all());
        } else {
            keyless(&env, &keychain, "cloud", "openai-compatible", LOOP).await;
        }
        cut(&env, &keychain, &KEEP, Cut::BeforeFile).await;
        env.accepted_hand_edit(&without);

        let (kit, ran) = untyped(&env, &keychain, &REMOVE).await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        assert!(kit.calls().is_empty(), "{:?}", kit.calls());
        assert_eq!(env.removed("cloud").last().unwrap(), "kept");
        let diff = env.history().pop().unwrap().diff;
        for words in [&diff, &ran.out] {
            assert!(!words.contains("Its key"), "{keyed_before}: {words}");
        }
        assert!(
            diff.contains("Any key an earlier setup of 'cloud' left was kept"),
            "{diff}"
        );
        let may = ran.out.contains("may still be in the Keychain");
        assert_eq!(may, keyed_before, "{}", ran.out);
        assert_eq!(ran.out.contains("It had no key"), !keyed_before);
        assert_eq!(keychain.exists("cloud"), Ok(keyed_before));
    }
}

/// Review round 1: every command of the usage text starts in one column.
#[tokio::test]
async fn the_usage_lines_are_aligned() {
    let env = env();
    let keychain = FakeSecretStore::new();
    let (_, ran) = untyped(&env, &keychain, &["test"]).await;
    assert_eq!(ran.code, 2);
    let columns: Vec<usize> = ran
        .err
        .lines()
        .filter(|l| l.starts_with("usage: ") || l.trim_start().starts_with("agentic accounts"))
        .map(|l| l.find("agentic accounts").unwrap())
        .collect();
    // Story 5.5a: `add` and `remove` are no longer among them; story 5.5b:
    // nor are `migrate` and the other forms of `change`.
    assert_eq!(columns, vec![7; 5], "{}", ran.err);
}

/// Row 7: an accepted hand edit took a confirmed Account out of the file.
/// The owner confirmed no removal, so everything is asked first; then the
/// entry is deleted and the removal recorded once, the file as it is.
#[tokio::test]
async fn a_live_record_without_its_entry_takes_the_whole_flow() {
    let env = env();
    let keychain = FakeSecretStore::new();
    keyless(&env, &keychain, "llama", "openai-compatible", LOOP).await;
    let without = env.text();
    cloud(&env, &keychain).await;
    let with = env.text();

    // Not accepted, and the file lost.
    std::fs::write(env.path(), &without).unwrap();
    for lost in [false, true] {
        if lost {
            std::fs::remove_file(env.path()).unwrap();
        }
        let before = env.state();
        let (kit, ran) = untyped(&env, &keychain, &REMOVE).await;
        assert_eq!(ran.code, 1, "{}", ran.all());
        assert!(ran.err.contains("outside the app"), "{}", ran.err);
        assert!(kit.calls().is_empty());
        assert_eq!(env.state(), before);
    }
    env.by_hand(&with);
    env.accepted_hand_edit(&without);
    let before = env.state();

    for typed in [&[][..], &["clout", YES], &["cloud", "no"]] {
        let kit = Kit::typing(&keychain, typed);
        let ran = kit.run(&env, &REMOVE).await;
        assert_eq!(ran.code, 1, "{typed:?}: {}", ran.all());
        assert!(
            ran.shown
                .contains("(provider anthropic, https://api.anthropic.com:443)"),
            "the live record's destination: {}",
            ran.all()
        );
        assert!(
            ran.shown
                .contains("will be deleted from this Mac's Keychain")
        );
        assert!(kit.calls().is_empty(), "{typed:?}");
        assert_eq!(env.state(), before, "{typed:?}: the record still stands");
        assert_eq!(keychain.exists("cloud"), Ok(true));
    }

    let named = env.project("p", &[("seats/alpha.md", fallback_seat("cloud"))]);
    let (kit, ran) = untyped(&env, &keychain, &REMOVE).await;
    assert!(ran.err.contains("still named by"), "{}", ran.err);
    assert!(kit.calls().is_empty());
    std::fs::write(named.join("seats/alpha.md"), seat(LOCAL_MODEL)).unwrap();

    let (kit, ran) = confirmed(&env, &keychain, &REMOVE).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(kit.calls(), vec!["exists:cloud", "delete:cloud"]);
    assert_eq!(env.text(), without, "byte-identical");
    assert_eq!(env.started("cloud"), vec!["present"]);
    assert_eq!(env.removed("cloud"), vec!["deleted"]);
    assert_eq!(keychain.exists("cloud"), Ok(false));
    assert_no_key(&env, &[&ran]);
}

/// Row 8: an unfinished removal is not a finished one: `change` confirms
/// the Account again instead. An `ollama` Account, which `change` does not
/// take, is only finished.
#[tokio::test]
async fn an_unfinished_removal_can_be_confirmed_again_instead() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    cut(&env, &keychain, &REMOVE, Cut::AfterDelete).await;
    for words in unfinished(&env, &keychain, "cloud", "keyed").await {
        let other = "agentic accounts change cloud --new-key";
        assert!(words.contains(other), "{words}");
    }
    let kit = Kit::typing(&keychain, &["cloud", YES, ROTATED]);
    let ran = kit.run(&env, &["change", "cloud", "--new-key"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(am_app::key_use::check(&env.places, "cloud").is_ok());

    for (id, provider, url) in [
        ("llama", "openai-compatible", LOOP),
        ("olla", "ollama", OLLAMA),
    ] {
        keyless(&env, &keychain, id, provider, url).await;
        cut(&env, &keychain, &["remove", id], Cut::BeforeFile).await;
        for words in unfinished(&env, &keychain, id, provider).await {
            // Story 5.5b: a keyless one is confirmed on the card.
            assert_eq!(words.contains("Confirm…"), id == "llama", "{words}");
            assert!(!words.contains("accounts change"), "{words}");
        }
    }
    let (kit, ran) = confirmed(&env, &keychain, &["change", "llama", "--no-key"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(kit.calls().is_empty());
    assert!(am_app::key_use::check(&env.places, "llama").is_ok());
    let (_, ran) = confirmed(&env, &keychain, &["remove", "olla"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    keyless(&env, &keychain, "olla", "ollama", OLLAMA).await;
}

/// Row 9: a project's backup key is a Keychain entry of the same service,
/// and no spelling of its id reaches the Keychain, in the file or not.
#[tokio::test]
async fn a_backup_key_is_never_reached() {
    let env = env();
    let id = "backup-key:0190a1b2-0000-7000-8000-000000000001";
    let keychain = FakeSecretStore::with(id, OTHER);
    for by_hand in [false, true] {
        if by_hand {
            env.by_hand(&format!(
                "schema_version: 2\naccounts:\n  - id: \"{id}\"\n    provider: anthropic\n    secret_ref: \"{id}\"\n"
            ));
        }
        for args in [vec!["remove", id], vec!["remove", id, "--keep-key"]] {
            let (kit, ran) = confirmed(&env, &keychain, &args).await;
            assert_eq!(ran.code, 1, "{by_hand}: {}", ran.all());
            assert!(ran.err.contains("no Account with the id given"));
            assert!(kit.calls().is_empty(), "{by_hand}: {:?}", kit.calls());
            assert_eq!(kit.term.reads(), 0, "{by_hand}");
        }
    }
    assert_eq!(keychain.exists(id), Ok(true));
}

/// Row 10: a Keychain that cannot say whether the entry is there refuses
/// with nothing written; one that refuses the delete leaves the Account in
/// the file and the entry in place, to be finished later.
#[tokio::test]
async fn a_keychain_that_refuses_removes_nothing() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let before = env.state();

    let kit = Kit::typing(&keychain, &["cloud", YES]);
    kit.store.refuse_exists.store(true, Ordering::SeqCst);
    let ran = kit.run(&env, &REMOVE).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(kit.calls(), vec!["exists:cloud"]);
    assert_eq!(env.state(), before, "nothing written");
    // The way out is the dialog's switch.
    assert!(
        ran.err.to_lowercase().contains("keep the key"),
        "{}",
        ran.err
    );
    assert!(am_app::key_use::check(&env.places, "cloud").is_ok());

    let kit = Kit::typing(&keychain, &["cloud", YES]);
    kit.store.refuse_delete.store(true, Ordering::SeqCst);
    let ran = kit.run(&env, &REMOVE).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(kit.calls(), vec!["exists:cloud", "delete:cloud"]);
    assert!(ran.err.contains(FINISH), "{}", ran.err);
    assert!(env.has("cloud"));
    assert_eq!(keychain.exists("cloud"), Ok(true));
    assert!(env.removed("cloud").is_empty());
    unfinished(&env, &keychain, "cloud", "refused delete").await;

    let (_, ran) = confirmed(&env, &keychain, &REMOVE).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.removed("cloud"), vec!["deleted"]);
}

/// Row 11: `--keep-key` makes no Keychain call and is recorded; it finishes
/// an interrupted removal too, asking whether the entry is there only when
/// that one's start found it.
#[tokio::test]
async fn keep_key_leaves_the_entry_and_is_recorded() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    let (kit, ran) = confirmed(&env, &keychain, &KEEP).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(kit.calls().is_empty(), "{:?}", kit.calls());
    for part in [
        "Removing the Account 'cloud' (provider anthropic, https://api.anthropic.com) from this Mac, for every project.",
        "stays in this Mac's Keychain",
        "as the entry 'cloud' of service agentic-manager, and it still works at the provider until you revoke it there.",
    ] {
        assert!(ran.shown.contains(part), "{part}: {}", ran.shown);
    }
    assert!(!ran.shown.contains("--keep-key"), "{}", ran.shown);
    assert_eq!(keychain.exists("cloud"), Ok(true));
    assert_eq!(env.started("cloud"), vec!["kept"]);
    assert_eq!(env.removed("cloud"), vec!["kept"]);
    let diff = env.history().pop().unwrap().diff;
    assert!(diff.contains("was kept"), "{diff}");
    assert!(ran.out.contains("stays in the Keychain"), "{}", ran.out);
    assert_no_key(&env, &[&ran]);

    for (first, at, calls, outcome) in [
        (&REMOVE[..], Cut::AfterDelete, vec!["exists:cloud"], "gone"),
        (&REMOVE[..], Cut::BeforeDelete, vec!["exists:cloud"], "kept"),
        (&KEEP[..], Cut::BeforeFile, vec![], "kept"),
    ] {
        let env = self::env();
        let keychain = FakeSecretStore::new();
        cloud(&env, &keychain).await;
        cut(&env, &keychain, first, at).await;
        let (kit, ran) = confirmed(&env, &keychain, &KEEP).await;
        assert_eq!(ran.code, 0, "{at:?}: {}", ran.all());
        assert_eq!(kit.calls(), calls, "{at:?}");
        assert_eq!(env.removed("cloud"), vec![outcome], "{at:?}");
        assert_eq!(env.started("cloud").len(), 1, "{at:?}: one start");
        let diff = env.history().pop().unwrap().diff;
        assert_eq!(diff.contains(GONE), outcome == "gone", "{diff}");
        assert_eq!(diff.contains("was kept"), outcome == "kept", "{diff}");
    }

    // A start that kept the key, finished without the flag, deletes it.
    let env = self::env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    cut(&env, &keychain, &KEEP, Cut::BeforeFile).await;
    let (kit, ran) = confirmed(&env, &keychain, &REMOVE).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(kit.calls(), vec!["exists:cloud", "delete:cloud"]);
    assert_eq!(env.started("cloud"), vec!["kept", "present"]);
    assert_eq!(env.removed("cloud"), vec!["deleted"]);

    // Keeping the key belongs to a removal only.
    let args = ["change", "cloud", "--keep-key"];
    let (_, ran) = untyped(&env, &keychain, &args).await;
    assert_eq!(ran.code, 2, "{}", ran.all());
}

/// Row 12: an entry already deleted by hand is no error.
#[tokio::test]
async fn an_entry_deleted_by_hand_is_no_error() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    keychain.delete("cloud").unwrap();
    let (kit, ran) = confirmed(&env, &keychain, &REMOVE).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(kit.calls(), vec!["exists:cloud"]);
    assert_eq!(env.started("cloud"), vec!["absent"]);
    assert_eq!(env.removed("cloud"), vec!["absent"]);
    let diff = env.history().pop().unwrap().diff;
    for words in [&diff, &ran.out] {
        assert!(words.contains("no key"), "{words}");
        assert!(words.contains("to delete"), "{words}");
        assert!(!words.contains("was deleted"), "{words}");
    }
}

/// Row 13: a keyless Account's removal deletes the key an earlier setup of
/// its id left, and says so before the id is asked.
#[tokio::test]
async fn a_keyless_removal_deletes_what_an_earlier_setup_left() {
    // Left by a `--no-key` change; by a removal that kept it; with no
    // record of it in the user store; and none at all.
    for origin in ["change", "removal", "unrecorded", "none"] {
        let env = env();
        let keychain = FakeSecretStore::new();
        match origin {
            "change" => {
                cloud(&env, &keychain).await;
                let args = [
                    "change",
                    "cloud",
                    "--provider",
                    "openai-compatible",
                    "--base-url",
                    LOOP,
                    "--no-key",
                ];
                let (kit, ran) = confirmed(&env, &keychain, &args).await;
                assert_eq!(ran.code, 0, "{}", ran.all());
                assert!(kit.calls().is_empty(), "a keyless change makes no call");
            }
            "removal" => {
                cloud(&env, &keychain).await;
                let (_, ran) = confirmed(&env, &keychain, &KEEP).await;
                assert_eq!(ran.code, 0, "{}", ran.all());
                keyless(&env, &keychain, "cloud", "openai-compatible", LOOP).await;
            }
            _ => {
                if origin == "unrecorded" {
                    keychain
                        .set("cloud", SecretString::new(LEFTOVER.into()))
                        .unwrap();
                }
                keyless(&env, &keychain, "cloud", "openai-compatible", LOOP).await;
            }
        }
        let list = Kit::new(FakeTerminal::piped(), &keychain);
        list.run(&env, &["list"]).await;
        assert!(list.calls().is_empty(), "{origin}: list makes no call");

        let (kit, ran) = confirmed(&env, &keychain, &REMOVE).await;
        assert_eq!(ran.code, 0, "{origin}: {}", ran.all());
        assert!(
            ran.shown.starts_with(&format!(
                "Removing the Account 'cloud' (provider openai-compatible, {LOOP}) from this Mac, for every project. It has no key, and any key an earlier setup of 'cloud' left in this Mac's Keychain will be deleted.\nTo confirm, type the Account's id (cloud) within 2 minutes: "
            )),
            "{origin}: {}",
            ran.shown
        );
        let diff = env.history().pop().unwrap().diff;
        if origin == "none" {
            assert_eq!(kit.calls(), vec!["exists:cloud"]);
            assert_eq!(env.removed("cloud").last().unwrap(), "absent");
            assert!(ran.out.contains("no key"), "{}", ran.out);
            assert!(!diff.contains("was deleted"), "{diff}");
        } else {
            assert_eq!(kit.calls(), vec!["exists:cloud", "delete:cloud"]);
            assert_eq!(env.removed("cloud").last().unwrap(), "deleted");
            for words in [&diff, &ran.out] {
                assert!(words.contains("an earlier setup"), "{origin}: {words}");
                assert!(words.contains(DELETED), "{origin}: {words}");
            }
        }
        assert_eq!(keychain.exists("cloud"), Ok(false), "{origin}");
        assert_no_key(&env, &[&ran]);

        // Added again and removed with `--keep-key`: nothing may remain.
        keyless(&env, &keychain, "cloud", "openai-compatible", LOOP).await;
        let (kit, ran) = confirmed(&env, &keychain, &KEEP).await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        assert!(kit.calls().is_empty());
        assert!(!ran.out.contains("may still be"), "{origin}: {}", ran.out);
    }
}

/// Row 14: a seat, a fallback, a capability or a Source that names the
/// Account, and an unreachable project, refuse before any prompt, whether
/// the key is kept or not. Story 5.5a: nothing forces it; the project here is
/// on a disk that is not connected, so the refusal says to connect it and
/// never to forget the project (owner, 2026-12-24).
#[tokio::test]
async fn a_named_account_or_an_unreachable_project_still_refuses() {
    let own_model = seat("model:\n  account: cloud\n  model: example-large\n");
    let capability = seat(&format!(
        "{LOCAL_MODEL}capabilities:\n  web_search:\n    on: true\n    provider: cloud\n"
    ));
    let source = "schema_version: 2\ntype: web-search\nowner_seat: alpha\naccount: cloud\noutput:\n  records: true\n";
    for (what, file, text) in [
        ("a seat", "seats/alpha.md", own_model),
        ("a fallback", "seats/alpha.md", fallback_seat("cloud")),
        ("a capability", "seats/alpha.md", capability),
        ("a Source", "sources/search.yaml", source.to_string()),
    ] {
        let env = env();
        let keychain = FakeSecretStore::new();
        cloud(&env, &keychain).await;
        let mut files = vec![(file, text)];
        if what == "a Source" {
            files.push(("seats/alpha.md", seat(LOCAL_MODEL)));
        }
        env.project("p", &files);
        let before = env.state();
        for args in [&REMOVE[..], &KEEP[..]] {
            let (kit, ran) = untyped(&env, &keychain, args).await;
            assert_eq!(ran.code, 1, "{what}: {}", ran.all());
            assert!(ran.err.contains("still named by"), "{what}: {}", ran.err);
            assert!(ran.err.contains(file), "{what}: {}", ran.err);
            assert!(kit.calls().is_empty(), "{what}");
            assert_eq!(env.state(), before, "{what}");
        }
    }

    for keep in [false, true] {
        let env = env();
        let keychain = FakeSecretStore::new();
        let gone = env.unreachable("gone", "cloud");
        cloud(&env, &keychain).await;
        let before = env.state();
        let plain = if keep { &KEEP[..] } else { &REMOVE[..] };
        let (kit, ran) = untyped(&env, &keychain, plain).await;
        assert_eq!(ran.code, 1, "{}", ran.all());
        let connect = format!("connect the disk that holds {gone}");
        assert!(ran.err.contains(&connect), "{}", ran.err);
        assert!(!ran.err.contains("projects forget"), "{}", ran.err);
        assert!(!ran.err.contains("--force"), "{}", ran.err);
        assert!(kit.calls().is_empty());
        assert_eq!(env.state(), before);
        assert_eq!(keychain.exists("cloud"), Ok(true));
    }
}

/// Row 15: only the entry of the Account's own id is deleted, never the one
/// a `secret_ref` names. The file here was never written by the app, so the
/// start of the removal adopts it with a History entry of its own.
#[tokio::test]
async fn an_entry_a_secret_ref_names_is_left_alone() {
    let env = env();
    let keychain = FakeSecretStore::with("other", OTHER);
    keychain
        .set("cloud", SecretString::new(CANARY.into()))
        .unwrap();
    env.by_hand(
        "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    secret_ref: other\n",
    );

    let (kit, ran) = confirmed(&env, &keychain, &REMOVE).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(kit.calls(), vec!["exists:cloud", "delete:cloud"]);
    assert_eq!(keychain.exists("other"), Ok(true));
    assert_eq!(keychain.exists("cloud"), Ok(false));
    assert!(ran.shown.contains("left alone"), "{}", ran.shown);
    assert!(!env.has("cloud"));
    assert_eq!(env.started("cloud"), vec!["present"]);
    assert_eq!(env.removed("cloud"), vec!["deleted"]);
    assert_eq!(env.history().len(), 2);
    assert_no_key(&env, &[&ran]);
}

/// Row 16: what the sentence said must still hold under the lock: a hand
/// edit, another command that confirmed the Account again, or a project
/// that now names it, while a prompt waited, refuses the removal.
#[tokio::test]
async fn a_change_while_the_prompt_waits_refuses() {
    for what in ["hand edit", "new key", "reference"] {
        let env = Arc::new(env());
        let keychain = FakeSecretStore::new();
        cloud(&env, &keychain).await;
        let project = env.project("p", &[("seats/alpha.md", seat(LOCAL_MODEL))]);
        let kit = Kit::typing(&keychain, &["cloud"]);
        let (inside, store) = (env.clone(), keychain.clone());
        kit.term.line_and(YES, move || match what {
            "hand edit" => {
                let text = format!("{}# by hand\n", inside.text());
                std::fs::write(inside.path(), text).unwrap();
            }
            "new key" => {
                let other = Kit::typing(&store, &["cloud", YES, ROTATED]);
                let args = ["change", "cloud", "--new-key"];
                assert!(!crashes(&other, &inside, &args));
            }
            _ => std::fs::write(project.join("seats/alpha.md"), fallback_seat("cloud")).unwrap(),
        });
        let ran = kit.run(&env, &REMOVE).await;
        assert_eq!(ran.code, 1, "{what}: {}", ran.all());
        assert!(ran.err.contains("No Account was removed"), "{}", ran.err);
        assert!(kit.calls().is_empty(), "{what}: {:?}", kit.calls());
        assert!(env.started("cloud").is_empty(), "{what}");
        assert_eq!(keychain.exists("cloud"), Ok(true), "{what}");
        assert!(env.has("cloud"), "{what}");
    }
}

/// Story 5.77 (DR-656; AD-15 (3)): a removal during which another Account is
/// saved, after its first look and before it gets `user.lock`. It is refused
/// as changed, makes no Keychain call and leaves everything as that save left
/// it.
fn refused_by_another_save(env: &Env, keychain: &Arc<FakeSecretStore>, typed: &[&str]) {
    let kit = Kit::typing(keychain, typed);
    let held = keychain.exists("cloud");
    let (ran, left) = user_lock_wait::other_save_before_the_lock(
        &env.places,
        || kit.run(env, &REMOVE),
        || env.state(),
    );
    assert_eq!(ran.code, 1, "{}", ran.all());
    for words in [
        "changed since you were shown this",
        "No Account was removed",
        "start again",
    ] {
        assert!(ran.err.contains(words), "{words}: {}", ran.err);
    }
    assert!(kit.calls().is_empty(), "{:?}", kit.calls());
    assert_eq!(env.state(), left, "as the other save left it");
    assert!(env.has(user_lock_wait::OTHER_ID));
    assert_eq!(keychain.exists("cloud"), held);
    assert_eq!(env.reader().verify_audit_chain().unwrap(), None);
    assert_no_key(env, &[&ran]);
}

/// Started again after that refusal, the removal ends with `outcome`.
async fn removed_when_started_again(
    env: &Env,
    keychain: &Arc<FakeSecretStore>,
    typed: &[&str],
    outcome: &str,
) {
    let ran = Kit::typing(keychain, typed).run(env, &REMOVE).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.started("cloud"), vec!["present"], "one start");
    assert_eq!(env.removed("cloud"), vec![outcome]);
    assert!(!env.has("cloud") && env.has(user_lock_wait::OTHER_ID));
    assert_eq!(keychain.exists("cloud"), Ok(false));
    assert_eq!(env.reader().verify_audit_chain().unwrap(), None);
    assert_no_key(env, &[&ran]);
}

/// Story 5.77, REMOVE.
#[tokio::test]
async fn another_account_saved_before_the_lock_refuses_a_removal() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    refused_by_another_save(&env, &keychain, &["cloud", YES]);
    assert!(env.has("cloud"));
    assert!(env.started("cloud").is_empty(), "no start recorded");
    removed_when_started_again(&env, &keychain, &["cloud", YES], "deleted").await;
}

/// Story 5.77, REMOVE_STARTED: cut off after its start, before the key was
/// deleted.
#[tokio::test]
async fn another_account_saved_before_the_lock_refuses_a_started_removal() {
    let env = env();
    let keychain = FakeSecretStore::new();
    cloud(&env, &keychain).await;
    cut(&env, &keychain, &REMOVE, Cut::BeforeDelete).await;
    refused_by_another_save(&env, &keychain, &["cloud", YES]);
    assert!(env.has("cloud"));
    assert_eq!(env.started("cloud"), vec!["present"], "recorded once");
    assert!(env.removed("cloud").is_empty(), "no end recorded");
    removed_when_started_again(&env, &keychain, &["cloud", YES], "deleted").await;
}

/// Story 5.77, REMOVE_LEFT: the Account has left the file, so only the end is
/// to be recorded, and nothing is typed.
#[tokio::test]
async fn another_account_saved_before_the_lock_refuses_the_end_of_a_removal() {
    let env = env();
    let keychain = FakeSecretStore::new();
    keyless(&env, &keychain, "llama", "openai-compatible", LOOP).await;
    let without = env.text();
    cloud(&env, &keychain).await;
    cut(&env, &keychain, &REMOVE, Cut::BeforeFile).await;
    env.accepted_hand_edit(&without);
    refused_by_another_save(&env, &keychain, &[]);
    assert!(!env.has("cloud"));
    assert_eq!(env.started("cloud"), vec!["present"]);
    assert!(env.removed("cloud").is_empty(), "no end recorded");
    removed_when_started_again(&env, &keychain, &[], "gone").await;
}
