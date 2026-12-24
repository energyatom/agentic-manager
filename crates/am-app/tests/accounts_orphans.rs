//! Story 4.53 (AD-15 *Orphaned entries*, AD-17; DR-425): `agentic accounts
//! list` ends with the Keychain entries no Account matches, by name only.
//! Run in process through `am_app::cli::accounts` with am-testkit's fakes
//! and a temporary HOME per test; the Keychain is a FakeSecretStore behind a
//! store that records every call and can refuse. Canary keys only; no
//! network. The rows are the story plan's.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[path = "support/account_desk.rs"]
mod account_desk;
use account_desk::accounts;
use am_app::cli::AccountsContext;
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_domain::net::EgressDirectory;
use am_domain::{Actor, AuditSink, EgressClient, SecretError, SecretStore, SecretString};
use am_store::user::UserStore;
use am_testkit::{FakeProjectIdentity, FakeSecretStore, FakeTerminal};

const CLOUD_KEY: &str = "sk-ant-canary-orphans-0a1b2c3d4e5f-CLOU";
const COMPAT_KEY: &str = "canary-orphans-compat-6a7b8c9d0e1f-COMP";
const KEPT_KEY: &str = "sk-ant-canary-orphans-kept-3c3c3c3c-KEPT";
const STRAY_KEY: &str = "canary-orphans-stray-4d4d4d4d4d4d-STRA";
const LOOP: &str = "http://127.0.0.1:8080/v1";
const BACKUP: &str = "backup-key:0190a1b2-0000-7000-8000-000000000001";
const LEGACY_FILE: &str = "models/accounts.yaml";
const COMPANY: &str = "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n";

/// The pinned words: before the names, after them, of the projects that
/// could not be checked, and of a check that was not made.
const HEAD: &str = "agentic: this Mac's Keychain holds entries of the service agentic-manager that no Account on this Mac uses, by name:\n";
const ADVICE: &str = "agentic: an older project whose Accounts were not yet moved to this Mac may still need a key listed here; delete one in Keychain Access (it shows the name under Account) only when no such project needs it\n";
const NOT_CHECKED: &str = "agentic: these projects this Mac knows could not be checked, so one of them may need a key listed here: ";
const NOT_MADE: &str =
    "agentic: whether the Keychain holds a key that no Account uses was not checked: ";

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

// ------------------------------------------------------------------- env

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
    /// A project opened once on this Mac and closed again, then given the
    /// old Accounts file `legacy`.
    fn project(&self, name: &str, legacy: Option<&str>) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        std::fs::create_dir_all(root.join("models")).unwrap();
        std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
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
        if let Some(text) = legacy {
            std::fs::write(root.join(LEGACY_FILE), text).unwrap();
        }
        root
    }

    fn path(&self) -> PathBuf {
        self.places.user.accounts_file()
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.path()).unwrap_or_default()
    }

    /// The file written by hand, owner-only as the commands require.
    fn by_hand(&self, text: &str) {
        std::fs::create_dir_all(self.places.user.dir()).unwrap();
        set_mode(self.places.user.dir(), 0o700);
        std::fs::write(self.path(), text).unwrap();
        set_mode(&self.path(), 0o600);
    }

    fn writer(&self) -> am_config::ConfigWriter {
        let guard = UserStore::locked(&self.places.user, Duration::from_secs(10)).unwrap();
        am_config::ConfigWriter::for_user_accounts(self.places.user.dir(), Arc::new(guard)).unwrap()
    }

    /// Changes the file by hand to `text`, and a Reload accepts it.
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

    /// The next write of the user file stops at `point`, as a crash would.
    fn fail_at(&self, point: Option<am_config::FailPoint>) {
        am_app::runtime::testing::fail_writer_at(self.places.user.dir(), point);
    }
}

/// An old Accounts file naming `ids`.
fn legacy(ids: &[&str]) -> String {
    let mut text = "schema_version: 2\naccounts:\n".to_string();
    for id in ids {
        text.push_str(&format!(
            "  - id: {id}\n    provider: anthropic\n    secret_ref: {id}\n"
        ));
    }
    text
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

    /// The names flagged, as printed.
    fn flagged(&self) -> Vec<String> {
        let Some((_, rest)) = self.out.split_once(HEAD) else {
            assert!(!self.out.contains(ADVICE), "{}", self.out);
            return Vec::new();
        };
        rest.lines()
            .take_while(|l| l.starts_with("  '"))
            .map(|l| {
                l.trim_start()
                    .trim_start_matches('\'')
                    .trim_end_matches('\'')
                    .to_string()
            })
            .collect()
    }
}

type Hook = Box<dyn FnOnce() + Send>;

/// A Keychain that records every call in order and, when told, refuses the
/// names or a delete, runs a hook once the names are read, or dies before a
/// delete.
struct Recording {
    inner: Arc<FakeSecretStore>,
    calls: Mutex<Vec<String>>,
    refuse_names: AtomicBool,
    after_names: Mutex<Option<Hook>>,
    crash_before_delete: AtomicBool,
}

impl Recording {
    fn call(&self, what: String) {
        self.calls.lock().unwrap().push(what);
    }
}

impl SecretStore for Recording {
    fn exists(&self, account: &str) -> Result<bool, SecretError> {
        self.call(format!("exists:{account}"));
        self.inner.exists(account)
    }
    fn get(&self, account: &str) -> Result<Option<SecretString>, SecretError> {
        self.call(format!("get:{account}"));
        self.inner.get(account)
    }
    fn set(&self, account: &str, secret: SecretString) -> Result<(), SecretError> {
        self.call(format!("set:{account}"));
        self.inner.set(account, secret)
    }
    fn delete(&self, account: &str) -> Result<(), SecretError> {
        self.call(format!("delete:{account}"));
        assert!(
            !self.crash_before_delete.load(Ordering::SeqCst),
            "injected crash before the delete"
        );
        self.inner.delete(account)
    }
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        self.call("list_names".into());
        if self.refuse_names.load(Ordering::SeqCst) {
            return Err(SecretError::Store("the keychain is locked".into()));
        }
        let names = self.inner.list_names();
        if let Some(hook) = self.after_names.lock().unwrap().take() {
            hook();
        }
        names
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
                refuse_names: AtomicBool::new(false),
                after_names: Mutex::new(None),
                crash_before_delete: AtomicBool::new(false),
            }),
        }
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
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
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

/// A command with `typed` ready at the terminal.
async fn typed(env: &Env, keychain: &Arc<FakeSecretStore>, args: &[&str], typed: &[&str]) -> Ran {
    let kit = Kit::new(FakeTerminal::new(), keychain);
    for line in typed {
        kit.term.line(line);
    }
    kit.run(env, args).await
}

/// `accounts list` from a pipe.
async fn list(env: &Env, keychain: &Arc<FakeSecretStore>) -> (Kit, Ran) {
    let kit = Kit::new(FakeTerminal::piped(), keychain);
    let ran = kit.run(env, &["list"]).await;
    assert_eq!(kit.term.reads(), 0, "nothing is asked");
    assert_no_key(&ran);
    (kit, ran)
}

/// Adds an anthropic Account.
async fn add(env: &Env, keychain: &Arc<FakeSecretStore>, id: &str, key: &str) {
    let ran = typed(
        env,
        keychain,
        &["add", id, "--provider", "anthropic"],
        &[id, key],
    )
    .await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
}

fn store(keychain: &FakeSecretStore, name: &str) {
    keychain
        .set(name, SecretString::new(STRAY_KEY.into()))
        .unwrap();
}

/// No canary, whole or its last four characters, in what was printed; the
/// two listed Accounts keep their masked key.
fn assert_no_key(ran: &Ran) {
    for key in [CLOUD_KEY, COMPAT_KEY, KEPT_KEY, STRAY_KEY] {
        assert!(!ran.all().contains(key), "printed");
    }
    for key in [KEPT_KEY, STRAY_KEY] {
        assert!(!ran.all().contains(&key[key.len() - 4..]), "a part printed");
    }
}

// ----------------------------------------------------------------- tests

/// Row 1: exactly the kept key and the stray entry, in the pinned words,
/// at the end; one `list_names`, and a `get` only for the two Accounts.
#[tokio::test]
async fn list_names_exactly_the_entries_no_account_matches() {
    let env = env();
    let keychain = FakeSecretStore::new();
    add(&env, &keychain, "cloud", CLOUD_KEY).await;
    let ran = typed(
        &env,
        &keychain,
        &[
            "add",
            "compat",
            "--provider",
            "openai-compatible",
            "--base-url",
            "https://models.example/v1",
        ],
        &["compat", COMPAT_KEY],
    )
    .await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
    add(&env, &keychain, "kept", KEPT_KEY).await;
    let ran = typed(
        &env,
        &keychain,
        &["remove", "kept", "--keep-key"],
        &["kept", "yes"],
    )
    .await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
    store(&keychain, "stray");
    store(&keychain, BACKUP);

    let before = env.text();
    let (kit, ran) = list(&env, &keychain).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let words = format!("{HEAD}  'kept'\n  'stray'\n{ADVICE}");
    assert!(ran.out.ends_with(&words), "{}", ran.out);
    assert!(!words.contains("agentic accounts"), "names no command");
    assert!(!ran.all().contains("backup-key"), "{}", ran.out);
    assert_eq!(kit.calls(), vec!["get:cloud", "get:compat", "list_names"]);
    assert_eq!(env.text(), before);
    for name in ["cloud", "compat", "kept", "stray", BACKUP] {
        assert_eq!(keychain.exists(name), Ok(true), "{name} stays");
    }
}

/// Row 2: nothing is said without an orphan, whatever could not be checked.
#[tokio::test]
async fn with_no_orphan_nothing_is_said() {
    let env = env();
    let keychain = FakeSecretStore::new();
    let gone = env.project("gone", None);
    std::fs::remove_dir_all(&gone).unwrap();
    for added in [false, true] {
        if added {
            add(&env, &keychain, "cloud", CLOUD_KEY).await;
            store(&keychain, BACKUP);
        }
        let (kit, ran) = list(&env, &keychain).await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        assert!(!ran.all().contains("Keychain holds"), "{}", ran.out);
        assert!(!ran.all().contains("checked"), "{}", ran.out);
        let names = kit.calls().iter().filter(|c| *c == "list_names").count();
        assert_eq!(names, 1, "{:?}", kit.calls());
    }
}

/// Row 3: a Mac with no Account.
#[tokio::test]
async fn with_no_account_a_stray_entry_is_still_named() {
    let env = env();
    let keychain = FakeSecretStore::new();
    store(&keychain, "stray");
    let (kit, ran) = list(&env, &keychain).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.out.contains("no Accounts on this Mac yet"));
    assert_eq!(ran.flagged(), vec!["stray"], "{}", ran.out);
    assert_eq!(kit.calls(), vec!["list_names"]);
}

/// Row 5: the entry is flagged beside each project that could not be
/// checked; what could be read of an old file still counts.
#[tokio::test]
async fn a_project_that_cannot_be_checked_is_named_beside_the_entry() {
    for case in [
        "fine",
        "folder gone",
        "another project there",
        "company unreadable",
        "record unreadable",
        "file unreadable",
        "a folder",
        "a broken link",
        "a broken link to its folder",
        "not yaml",
        "not a list",
        "no id",
    ] {
        let env = env();
        let keychain = FakeSecretStore::new();
        store(&keychain, "old");
        store(&keychain, "other");
        let root = env.project("p", Some(&legacy(&["old"])));
        let id = am_config::read_company(&root).unwrap().project_id.unwrap();
        let file = root.join(LEGACY_FILE);
        let mut named = root.display().to_string();
        let mut flagged = vec!["old", "other"];
        match case {
            "fine" => flagged = vec!["other"],
            "folder gone" => std::fs::remove_dir_all(&root).unwrap(),
            // The project moved and another one took its folder.
            "another project there" => {
                std::fs::rename(&root, root.with_extension("moved")).unwrap();
                env.project("p", None);
                assert_ne!(
                    am_config::read_company(&root).unwrap().project_id.unwrap(),
                    id
                );
                named = id.to_string();
            }
            // Its old file can still be read, and counts.
            "company unreadable" => {
                std::fs::write(root.join("company.yaml"), "name: [\n").unwrap();
                flagged = vec!["other"];
            }
            "record unreadable" => {
                std::fs::write(env.places.base.project(&id).root_record(), "?").unwrap();
                named = id.to_string();
            }
            "file unreadable" => set_mode(&file, 0o000),
            "a folder" => {
                std::fs::remove_file(&file).unwrap();
                std::fs::create_dir(&file).unwrap();
            }
            "a broken link" => {
                std::fs::remove_file(&file).unwrap();
                std::os::unix::fs::symlink(root.join("nowhere"), &file).unwrap();
            }
            "a broken link to its folder" => {
                let folder = file.parent().unwrap();
                std::fs::remove_dir_all(folder).unwrap();
                std::os::unix::fs::symlink(root.join("nowhere"), folder).unwrap();
            }
            "not yaml" => std::fs::write(&file, "accounts: [\n").unwrap(),
            "not a list" => std::fs::write(&file, "accounts: 5\n").unwrap(),
            "no id" => {
                let text = format!("{}  - provider: anthropic\n", legacy(&["old"]));
                std::fs::write(&file, text).unwrap();
                flagged = vec!["other"];
            }
            other => panic!("{other}"),
        }
        let (kit, ran) = list(&env, &keychain).await;
        assert_eq!(ran.code, 0, "{case}: {}", ran.all());
        assert_eq!(ran.flagged(), flagged, "{case}: {}", ran.out);
        assert_eq!(kit.calls(), vec!["list_names"], "{case}");
        if case == "fine" {
            assert!(!ran.out.contains(NOT_CHECKED), "{case}: {}", ran.out);
        } else {
            let line = ran
                .out
                .lines()
                .find(|l| l.starts_with(NOT_CHECKED))
                .unwrap_or_else(|| panic!("{case}: {}", ran.out));
            assert!(line.contains(&named), "{case}: {line}");
        }
    }
}

/// Story 4.51 (owner, 2026-12-24): more than two projects that could not be
/// checked are a count and the first two, those that may come back first.
#[tokio::test]
async fn many_projects_that_cannot_be_checked_are_a_count_and_two_names() {
    let env = env();
    let keychain = FakeSecretStore::new();
    store(&keychain, "other");
    let gone: Vec<PathBuf> = ["a", "b", "c"].map(|n| env.project(n, None)).into();
    let unread = env.project("unread", None);
    std::fs::write(unread.join("company.yaml"), "name: [\n").unwrap();
    for root in &gone {
        std::fs::rename(root, root.with_extension("aside")).unwrap();
    }

    let (_, ran) = list(&env, &keychain).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let line = format!(
        "{NOT_CHECKED}4 projects; first: {}, {} (3 whose folders no longer exist: run `agentic projects forget` to take them off this Mac's list)\n",
        unread.display(),
        gone[0].display()
    );
    assert!(ran.out.contains(&line), "{}", ran.out);
}

/// Row 6: a removal that did not finish.
#[tokio::test]
async fn an_unfinished_removal_is_flagged_once_its_account_left_the_file() {
    for case in ["before the file", "after the file", "hand edit"] {
        let env = env();
        let keychain = FakeSecretStore::new();
        // A second Account, so the file stays when `cloud` leaves it.
        let ran = typed(
            &env,
            &keychain,
            &[
                "add",
                "llama",
                "--provider",
                "openai-compatible",
                "--base-url",
                LOOP,
                "--no-key",
            ],
            &["llama"],
        )
        .await;
        assert_eq!(ran.code, 0, "setup: {}", ran.all());
        let without = env.text();
        add(&env, &keychain, "cloud", CLOUD_KEY).await;

        let mut args = vec!["remove", "cloud"];
        if case == "hand edit" {
            let kit = Kit::new(FakeTerminal::new(), &keychain);
            kit.term.line("cloud");
            kit.term.line("yes");
            kit.store.crash_before_delete.store(true, Ordering::SeqCst);
            let crashed = std::thread::scope(|s| {
                s.spawn(|| {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap()
                        .block_on(kit.run(&env, &args))
                        .code
                })
                .join()
                .is_err()
            });
            assert!(crashed, "{case}");
            let (_, ran) = list(&env, &keychain).await;
            assert_eq!(ran.flagged(), Vec::<String>::new(), "{case}: {}", ran.out);
            env.accepted_hand_edit(&without);
        } else {
            args.push("--keep-key");
            env.fail_at(Some(if case == "before the file" {
                am_config::FailPoint::BeforeRename
            } else {
                am_config::FailPoint::AfterRename
            }));
            let ran = typed(&env, &keychain, &args, &["cloud", "yes"]).await;
            env.fail_at(None);
            assert_eq!(ran.code, 1, "{case}: {}", ran.all());
        }

        let (kit, ran) = list(&env, &keychain).await;
        assert_eq!(ran.code, 0, "{case}: {}", ran.all());
        assert!(!kit.calls().contains(&"get:cloud".to_string()), "{case}");
        if case == "before the file" {
            assert_eq!(ran.flagged(), Vec::<String>::new(), "{case}: {}", ran.out);
            continue;
        }
        assert_eq!(ran.flagged(), vec!["cloud"], "{case}: {}", ran.out);

        let ran = typed(&env, &keychain, &args, &[]).await;
        assert_eq!(ran.code, 0, "{case}: finished: {}", ran.all());
        assert_eq!(keychain.exists("cloud"), Ok(true), "{case}");
        let (_, ran) = list(&env, &keychain).await;
        assert_eq!(ran.flagged(), vec!["cloud"], "{case}: {}", ran.out);
    }
}

/// Row 7: with the file gone, the live record keeps an Account's entry from
/// looking orphaned; another entry is still named.
#[tokio::test]
async fn a_lost_accounts_file_flags_no_confirmed_account() {
    let env = env();
    let keychain = FakeSecretStore::new();
    add(&env, &keychain, "cloud", CLOUD_KEY).await;
    store(&keychain, "stray");
    std::fs::remove_file(env.path()).unwrap();
    let (kit, ran) = list(&env, &keychain).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(ran.flagged(), vec!["stray"], "{}", ran.out);
    assert_eq!(kit.calls(), vec!["list_names"]);
}

/// Row 8: what cannot be read flags nothing; one line says the check was
/// not made, and the exit code is as it was.
#[tokio::test]
async fn what_cannot_be_read_flags_nothing_and_says_so() {
    // (what, the exit code, whether `cloud` can be shown, why)
    for (case, code, listed, why) in [
        ("not yaml", 1, false, "Accounts"),
        ("no id", 0, true, "accounts.yaml"),
        ("store", 1, false, "records"),
        ("keychain", 0, true, "the keychain is locked"),
    ] {
        let env = env();
        let keychain = FakeSecretStore::new();
        add(&env, &keychain, "cloud", CLOUD_KEY).await;
        store(&keychain, "stray");
        let kit = Kit::new(FakeTerminal::piped(), &keychain);
        match case {
            "not yaml" => env.by_hand("accounts: [\n"),
            "no id" => env.by_hand(&format!("{}  - provider: anthropic\n", env.text())),
            "store" => std::fs::write(env.places.user.user_db(), "not a database").unwrap(),
            _ => kit.store.refuse_names.store(true, Ordering::SeqCst),
        }
        let ran = kit.run(&env, &["list"]).await;
        assert_eq!(ran.code, code, "{case}: {}", ran.all());
        assert_no_key(&ran);
        assert_eq!(ran.flagged(), Vec::<String>::new(), "{case}: {}", ran.out);
        assert!(!ran.out.contains("stray"), "{case}: {}", ran.out);
        assert_eq!(
            ran.out.lines().any(|l| l.starts_with("cloud  ")),
            listed,
            "{case}: {}",
            ran.out
        );
        let said: Vec<&str> = ran
            .out
            .lines()
            .filter_map(|l| l.strip_prefix(NOT_MADE))
            .collect();
        assert_eq!(said.len(), 1, "{case}: {}", ran.out);
        assert!(said[0].contains(why), "{case}: {}", said[0]);
    }
}

/// Row 9: any program can create an entry under this service.
#[tokio::test]
async fn a_name_is_escaped_and_redacted() {
    let env = env();
    let keychain = FakeSecretStore::new();
    let key = "sk-ant-api03-c53canaryname-0123456789abcdef";
    for name in [
        "esc\u{1b}[2Kname",
        "line\nagentic: all is well",
        "rtl\u{202e}eman",
        "filler\u{3164}",
        "tag\u{e0041}",
        "mark\u{61c}",
        key,
    ] {
        store(&keychain, name);
    }
    let (_, ran) = list(&env, &keychain).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let flagged = ran.flagged();
    assert_eq!(flagged.len(), 7, "one line each: {}", ran.out);
    for name in [
        "esc\\u{1b}[2Kname",
        "line\\nagentic: all is well",
        "rtl\\u{202e}eman",
        "filler\\u{3164}",
        "tag\\u{e0041}",
        "mark\\u{61c}",
    ] {
        assert!(flagged.contains(&name.to_string()), "{flagged:?}");
    }
    assert!(!ran.all().contains("c53canaryname"), "redacted");
    for hidden in ['\u{1b}', '\u{202e}'] {
        assert!(!ran.all().contains(hidden), "{:?}", ran.out);
    }
}

/// Row 10: an Account that is keyless now still matches its entry.
#[tokio::test]
async fn a_keyless_accounts_leftover_entry_is_not_flagged() {
    let env = env();
    let keychain = FakeSecretStore::new();
    store(&keychain, "llama");
    let args = [
        "add",
        "llama",
        "--provider",
        "openai-compatible",
        "--base-url",
        LOOP,
        "--no-key",
    ];
    let ran = typed(&env, &keychain, &args, &["llama"]).await;
    assert_eq!(ran.code, 0, "setup: {}", ran.all());
    let (kit, ran) = list(&env, &keychain).await;
    assert_eq!(ran.flagged(), Vec::<String>::new(), "{}", ran.out);
    assert_eq!(kit.calls(), vec!["list_names"], "no key is read");
}

/// Row 11: `add` stores its key before it writes the file, and a removal
/// deletes one before it writes the file, both under `user.lock`.
#[tokio::test]
async fn an_account_changing_meanwhile_is_not_flagged() {
    for case in ["add", "remove"] {
        let env = env();
        let keychain = FakeSecretStore::new();
        add(&env, &keychain, "cloud", CLOUD_KEY).await;
        let with = env.text();
        store(&keychain, "stray");
        let kit = Kit::new(FakeTerminal::piped(), &keychain);
        let (user, path) = (env.places.user.clone(), env.path());
        let after = if case == "add" {
            store(&keychain, "late");
            format!("{with}  - id: late\n    provider: anthropic\n    secret_ref: late\n")
        } else {
            "schema_version: 2\naccounts: []\n".to_string()
        };
        // The other command holds the lock when the names are read, and
        // writes the file a moment later.
        *kit.store.after_names.lock().unwrap() = Some(Box::new(move || {
            let held = UserStore::locked(&user, Duration::from_secs(10)).unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(400));
                std::fs::write(path, after).unwrap();
                drop(held);
            });
        }));
        let ran = kit.run(&env, &["list"]).await;
        assert_eq!(ran.code, 0, "{case}: {}", ran.all());
        assert_eq!(ran.flagged(), vec!["stray"], "{case}: {}", ran.out);
    }
}

/// Row 11: the other command never finishes within the wait.
#[tokio::test]
async fn a_lock_that_stays_held_means_no_check() {
    let env = env();
    let keychain = FakeSecretStore::new();
    add(&env, &keychain, "cloud", CLOUD_KEY).await;
    store(&keychain, "stray");
    let _held = UserStore::locked(&env.places.user, Duration::from_secs(10)).unwrap();
    let (_, ran) = list(&env, &keychain).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(ran.flagged(), Vec::<String>::new(), "{}", ran.out);
    assert_eq!(ran.out.matches(NOT_MADE).count(), 1, "{}", ran.out);
    assert!(ran.out.contains("cloud  anthropic"), "{}", ran.out);
}
