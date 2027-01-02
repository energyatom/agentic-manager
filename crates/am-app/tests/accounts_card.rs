//! Story 5.5a (AD-15, AD-17, AD-25; DR-425): the Account card's desk,
//! `am_app::accounts::card`, called as am-server's routes call it. The rows
//! are the plan's I/O matrix; what the older `accounts add` and `remove`
//! tests already hold (records, crash points, locks) runs on this same desk
//! through `support/account_desk.rs`. In process, a temporary HOME per
//! test, canary keys in a FakeSecretStore behind a recorder, FakeEgress; no
//! network. Written first.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/account_desk.rs"]
mod account_desk;
#[path = "support/not_mounted.rs"]
mod not_mounted;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use account_desk::person;
use am_api::{AccountCardDto, AccountDoneDto, AccountsDto};
use am_app::accounts::card::{CardParts, ProjectReads, desk};
use am_app::runtime::{OpenRequest, Opened, Places, Prompt, open_project};
use am_domain::money::{CallPrice, Rate};
use am_domain::net::{EgressDirectory, HttpMethod};
use am_domain::{
    Actor, AuditNote, AuditSink, BoxFuture, EgressClient, EgressError, HttpRequest, HttpResponse,
    SecretError, SecretStore, SecretString, Taint, Usage,
};
use am_server::{
    AccountRefusal, AccountRefusalKind, AccountsDesk, AddAsk, AddPlanned, ChangeAsk, ChangeKey,
    KeyStep, MigrateAsk, NewKey, RemoveAsk, RemovePlanned,
};
use am_store::user::{UserReader, UserStore};
use am_store::{
    AttemptWrites, CallPurpose, Left, LeftReason, Store, TryKind, WriteCommand, new_id,
};
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeResponse, FakeSecretStore};

const KEY: &str = "sk-ant-api03-c55aCard-0123456789abcdef-KEYA";
const EARLIER: &str = "sk-ant-api03-c55aEarlier-9876543210fedc-KEYB";
/// Story 5.5b: a new key of an OpenAI or compatible Account.
const OTHER: &str = "sk-c55bOther-5a5a5a5a5a5a5a5a5a5a5a5a-KEYC";
const OPENAI_MODELS: &str = "https://api.openai.com/v1/models";
const MOVED: &str = "https://models.example/v2";
const CONFIRM: &str = "Confirm…";
const LEGACY_FILE: &str = "models/accounts.yaml";
const ANTHROPIC_MODELS: &str = "https://api.anthropic.com/v1/models";
const ROUTER: &str = "https://openrouter.ai/api/v1";
const LOOP: &str = "http://127.0.0.1:8080/v1";
const NOT_LAN: &str =
    "Agentic Manager only calls servers on this Mac or on the internet, not on your local network.";
const LMS_NO_MODEL: &str =
    "LM Studio is running, but no model is loaded. Load one in LM Studio, then Check again.";
const OLL_NO_MODEL: &str =
    "Ollama is running, but no model is pulled. Run ollama pull <model>, then Check again.";
const REVOKED: &str =
    "Anthropic refused this key. Seats using it are on their fallback. Replace key…";
const WILL_DELETE: &str = "The key will be deleted from this Mac's Keychain";
/// The owner's words, 2026-12-24.
const UNPROVEN: &str = "couldn't check this key";
const UNFINISHED: &str = "Removal unfinished";
const CONNECT: &str = "connect the disk that holds ";
const FORGET: &str = "agentic projects forget";

const COMPANY: &str = "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n";

/// A seat called `name` that thinks with `account`.
fn seat(name: &str, account: &str) -> String {
    format!(
        "---\nschema_version: 2\nname: {name}\nrole: Analyst\nteam: core\nmodel:\n  account: {account}\n  model: example-large\n---\nDo the work.\n"
    )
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

// ------------------------------------------------------------- the keychain

/// Every Keychain call in order; it dies after a delete when told to.
struct Recording {
    inner: Arc<FakeSecretStore>,
    calls: Mutex<Vec<String>>,
    die_after_delete: Mutex<bool>,
}

impl Recording {
    fn call(&self, kind: &str, account: &str) {
        self.calls.lock().unwrap().push(format!("{kind}:{account}"));
    }
}

impl SecretStore for Recording {
    fn exists(&self, account: &str) -> Result<bool, SecretError> {
        self.call("exists", account);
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
    fn delete(&self, account: &str) -> Result<(), SecretError> {
        self.call("delete", account);
        let done = self.inner.delete(account);
        let die = std::mem::take(&mut *self.die_after_delete.lock().unwrap());
        assert!(!die, "injected crash after the delete");
        done
    }
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        self.inner.list_names()
    }
}

// ------------------------------------------------------------------- the env

/// What the check's client was built with.
struct CheckClient {
    directory: Arc<dyn EgressDirectory>,
    secrets: Arc<dyn SecretStore>,
}

struct Env {
    dir: tempfile::TempDir,
    places: Places,
    secrets: Arc<Recording>,
    /// Discovery and calls that are not the key check.
    egress: Arc<FakeEgress>,
    /// The key check.
    check: Arc<FakeEgress>,
    checks: Arc<Mutex<Vec<CheckClient>>>,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env {
        dir,
        places,
        secrets: Arc::new(Recording {
            inner: FakeSecretStore::new(),
            calls: Mutex::new(Vec::new()),
            die_after_delete: Mutex::new(false),
        }),
        egress: FakeEgress::new(),
        check: FakeEgress::new(),
        checks: Arc::default(),
    }
}

impl Env {
    fn desk(&self) -> Arc<dyn AccountsDesk> {
        self.desk_in(None)
    }

    fn desk_in(&self, project: Option<ProjectReads>) -> Arc<dyn AccountsDesk> {
        self.desk_asking(project, self.check.clone())
    }

    /// The desk whose one-Account client (the key check's, and story 5.24's
    /// question to a keyless server) is `check`.
    fn desk_asking(
        &self,
        project: Option<ProjectReads>,
        check: Arc<dyn EgressClient>,
    ) -> Arc<dyn AccountsDesk> {
        let (egress, checks) = (self.egress.clone(), self.checks.clone());
        desk(CardParts {
            places: self.places.clone(),
            identity: not_mounted::identity(),
            secrets: self.secrets.clone(),
            egress: Arc::new(move |_: Arc<dyn EgressDirectory>, _: Arc<dyn AuditSink>| {
                egress.clone() as Arc<dyn EgressClient>
            }),
            check_egress: Arc::new(
                move |directory: Arc<dyn EgressDirectory>,
                      secrets: Arc<dyn SecretStore>,
                      _: Arc<dyn AuditSink>| {
                    checks
                        .lock()
                        .unwrap()
                        .push(CheckClient { directory, secrets });
                    check.clone()
                },
            ),
            project,
        })
    }

    fn open(&self, root: &std::path::Path) -> Opened {
        open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &OpenRequest {
                root: root.to_path_buf(),
                confirm_move: false,
                take_over: false,
            },
            &mut NoPrompt,
        )
        .unwrap()
    }

    /// A project of these seats, `(file, text)`, known to this Mac.
    fn project(&self, name: &str, seats: &[(&str, String)]) -> PathBuf {
        let root = self.dir.path().join("projects").join(name);
        std::fs::create_dir_all(root.join("seats")).unwrap();
        std::fs::write(root.join("company.yaml"), COMPANY).unwrap();
        for (file, text) in seats {
            std::fs::write(root.join("seats").join(file), text).unwrap();
        }
        let root = root.canonicalize().unwrap();
        drop(self.open(&root));
        root
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.places.user.accounts_file()).unwrap_or_default()
    }

    fn has(&self, id: &str) -> bool {
        am_config::accounts_file(self.places.user.dir()).has(id)
    }

    fn audit(&self) -> String {
        let Ok(reader) = UserReader::open(&self.places.user) else {
            return String::new();
        };
        let mut out = Vec::new();
        reader.export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn history(&self) -> usize {
        UserReader::open(&self.places.user).map_or(0, |r| r.config_history(None).unwrap().len())
    }

    /// The audit lines of `kind` (and `reason`, when not empty) for `id`.
    fn notes(&self, kind: &str, reason: &str, id: &str) -> Vec<String> {
        self.audit()
            .lines()
            .filter(|l| {
                l.contains(&format!("\"kind\":\"{kind}\""))
                    && l.contains(&format!("\"account\":\"{id}\""))
                    && (reason.is_empty() || l.contains(&format!("\"reason\":\"{reason}\"")))
            })
            .map(str::to_string)
            .collect()
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut *self.secrets.calls.lock().unwrap())
    }

    fn stored(&self, id: &str) -> Option<String> {
        self.secrets
            .inner
            .get(id)
            .unwrap()
            .map(|k| k.expose_secret().to_string())
    }

    fn hold(&self, id: &str, key: &str) {
        self.secrets
            .inner
            .set(id, SecretString::new(key.to_string()))
            .unwrap();
    }

    /// What a refused command must leave as it was.
    fn state(&self) -> (String, usize, String) {
        (self.text(), self.history(), self.audit())
    }

    /// Plans and commits an add, as the page does.
    async fn add(&self, ask: impl Fn() -> AddAsk, key: NewKey) -> Result<AccountDoneDto, String> {
        let desk = self.desk();
        let planned = desk.plan_add(ask()).map_err(told)?;
        desk.add(person(), ask(), planned.binding, key)
            .await
            .map_err(told)
    }

    /// `cloud`, keyed with [`KEY`], added with no check; its calls cleared.
    async fn cloud(&self) {
        let done = self.add(cloud, unchecked(KEY)).await.unwrap();
        assert_eq!(done.id, "cloud");
        self.calls();
    }

    fn remove(&self, ask: impl Fn() -> RemoveAsk) -> Result<AccountDoneDto, String> {
        let desk = self.desk();
        let binding = match desk.plan_remove(ask()).map_err(told)? {
            RemovePlanned::Confirm { binding, .. } | RemovePlanned::Finish { binding, .. } => {
                binding
            }
        };
        desk.remove(person(), ask(), binding).map_err(told)
    }
}

/// The open project as serve hands it to the desk.
fn reads(root: &std::path::Path, open: &Opened) -> ProjectReads {
    account_desk::reads(root, &open.layout, &open.project_id, &open.store)
}

/// Everything a refusal tells the person.
fn told(r: AccountRefusal) -> String {
    let details = r.details.map(|d| d.to_string()).unwrap_or_default();
    format!("{} {} {details}", r.words, r.fix.unwrap_or_default())
}

fn cloud() -> AddAsk {
    AddAsk {
        id: "cloud".into(),
        provider: "anthropic".into(),
        name: None,
        base_url: None,
        no_key: false,
    }
}

fn compatible(id: &str, url: &str, no_key: bool) -> AddAsk {
    AddAsk {
        id: id.into(),
        provider: "openai-compatible".into(),
        name: None,
        base_url: Some(url.into()),
        no_key,
    }
}

fn typed(key: &str, check: bool, looks_wrong_ok: bool) -> NewKey {
    NewKey {
        key: Some(SecretString::new(key.to_string())),
        check,
        looks_wrong_ok,
    }
}

fn checked(key: &str) -> NewKey {
    typed(key, true, false)
}

fn unchecked(key: &str) -> NewKey {
    typed(key, false, false)
}

fn no_key(check: bool) -> NewKey {
    NewKey {
        key: None,
        check,
        looks_wrong_ok: false,
    }
}

fn gone(id: &str, keep_key: bool) -> RemoveAsk {
    RemoveAsk {
        id: id.into(),
        keep_key,
    }
}

fn sentence_of(planned: Result<RemovePlanned, AccountRefusal>) -> String {
    match planned.map_err(told).unwrap() {
        RemovePlanned::Confirm { sentence, .. } => sentence,
        RemovePlanned::Finish { .. } => panic!("nothing was confirmed yet"),
    }
}

async fn cards(desk: &Arc<dyn AccountsDesk>) -> AccountsDto {
    desk.cards().await.map_err(told).unwrap()
}

fn card<'a>(all: &'a AccountsDto, id: &str) -> &'a AccountCardDto {
    all.cards
        .iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("no card for {id}"))
}

/// Neither the key nor its last four characters.
fn no_canary(what: &str, text: &str) {
    for key in [KEY, EARLIER, OTHER] {
        assert!(!text.contains(key), "{what} holds a key");
        assert!(!text.contains(&key[key.len() - 4..]), "{what}: a part");
    }
}

// ----------------------------------------------------------------------- add

/// ADD_KEY: the sentence and the host before anything is asked; then one
/// GET of the model list, the key stored, the Account in the file and one
/// `account_added` with how it was confirmed and what the check answered.
#[tokio::test]
async fn a_checked_key_is_stored_and_recorded_with_its_status() {
    let env = env();
    env.check.respond(
        ANTHROPIC_MODELS,
        FakeResponse::json(200, r#"{"data":[{"id":"example-large"}]}"#),
    );
    let desk = env.desk();
    let planned = desk.plan_add(cloud()).map_err(told).unwrap();
    assert!(
        planned.sentence.contains("Adding the Account 'cloud'")
            && planned.sentence.contains("for every project"),
        "{}",
        planned.sentence
    );
    assert_eq!(planned.host_words, "Calls will go to api.anthropic.com");
    assert!(matches!(planned.key, KeyStep::New));
    assert_eq!(planned.binding.len(), 64, "a SHA-256: {}", planned.binding);
    assert!(!env.has("cloud"), "planning writes nothing");
    assert!(env.check.requests().is_empty(), "and calls nobody");
    env.calls();

    let done = desk
        .add(person(), cloud(), planned.binding, checked(KEY))
        .await
        .map_err(told)
        .unwrap();

    assert_eq!(done.key_check.as_deref(), Some("200"));
    no_canary("the answer", &done.words);
    assert!(env.has("cloud"));
    assert_eq!(env.stored("cloud").as_deref(), Some(KEY));
    let seen = env.check.requests();
    assert_eq!(seen.len(), 1, "one request");
    assert_eq!(seen[0].method, HttpMethod::Get);
    assert!(seen[0].url.starts_with(ANTHROPIC_MODELS), "{}", seen[0].url);
    assert!(seen[0].body.is_empty());
    assert_eq!(seen[0].auth.as_ref().unwrap().account_id, "cloud");
    let added = env.notes("account_added", "", "cloud");
    assert_eq!(added.len(), 1, "{added:?}");
    assert!(
        added[0].contains(r#""confirmation":"typed_id""#),
        "{}",
        added[0]
    );
    assert!(added[0].contains(r#""key_check":"200""#), "{}", added[0]);
    assert!(added[0].contains(r#""host":"api.anthropic.com""#));
    no_canary("the audit", &env.audit());
    no_canary("the file", &env.text());

    let all = cards(&env.desk()).await;
    let shown = card(&all, "cloud").key.clone().expect("a masked key");
    assert!(shown.ends_with(&KEY[KEY.len() - 4..]), "{shown}");
    assert!(shown.chars().count() <= 12 && !shown.contains("sk-ant"));
}

/// The check's client knows this one Account at its confirmed endpoint and
/// the app's own ports, and reads its key from memory: the Keychain has no
/// entry yet when the request goes.
#[tokio::test]
async fn the_check_knows_one_account_and_one_key() {
    let env = env();
    env.cloud().await;
    am_app::runtime::record_serving(&env.places.app_data, 4_567).unwrap();
    env.check
        .respond("openrouter.ai", FakeResponse::json(200, r#"{"data":[]}"#));

    env.add(|| compatible("router", ROUTER, false), checked(EARLIER))
        .await
        .unwrap();
    am_app::runtime::clear_serving(&env.places.app_data);

    let checks = env.checks.lock().unwrap();
    assert_eq!(checks.len(), 1);
    let CheckClient { directory, secrets } = &checks[0];
    let at = directory.account_endpoint("router").expect("its endpoint");
    assert_eq!(
        (at.scheme.as_str(), at.host.as_str(), at.port),
        ("https", "openrouter.ai", 443)
    );
    for id in ["cloud", "local-lmstudio", "local-ollama"] {
        assert!(directory.account_endpoint(id).is_none(), "{id}");
        assert!(secrets.get(id).ok().flatten().is_none(), "{id}'s key");
    }
    assert!(directory.own_ports().contains(&4_567));
    let calls = env.calls();
    assert!(
        !calls.iter().any(|c| c.starts_with("get:")),
        "the check reads no Keychain entry: {calls:?}"
    );
}

/// KEY_REFUSED: 401 and 403 are the provider's no. Nothing is stored or
/// written, and what the answer says (it may echo the key) is not shown.
#[tokio::test]
async fn a_refused_key_adds_nothing_and_its_echo_is_not_shown() {
    for status in [401, 403] {
        let env = env();
        env.check.respond(
            ANTHROPIC_MODELS,
            FakeResponse::json(
                status,
                &format!(r#"{{"error":{{"message":"invalid x-api-key: {KEY}"}}}}"#),
            ),
        );
        let desk = env.desk();
        let planned = desk.plan_add(cloud()).map_err(told).unwrap();

        let refused = desk
            .add(person(), cloud(), planned.binding, checked(KEY))
            .await
            .expect_err("refused");

        assert!(refused.kind == AccountRefusalKind::KeyRefused);
        let words = told(refused);
        assert!(
            words.contains("That key was refused by Anthropic. Check it and try again."),
            "{status}: {words}"
        );
        no_canary("the refusal", &words);
        assert!(!env.has("cloud"));
        assert_eq!(env.stored("cloud"), None);
        assert!(!env.calls().iter().any(|c| c.starts_with("set:")));
        assert!(env.notes("account_added", "", "cloud").is_empty());
        no_canary("the audit", &env.audit());
    }
}

/// CHECK_UNPROVEN: any other answer proves nothing about the key, so the
/// Account is added and the words are "couldn't check this key" (owner,
/// 2026-12-24) and why, by the status alone.
#[tokio::test]
async fn an_answer_that_proves_nothing_still_adds_and_says_so() {
    let echo = format!(r#"{{"error":{{"message":"canary body {KEY}"}}}}"#);
    for status in [404, 429, 500, 503] {
        let env = env();
        env.check
            .respond(ANTHROPIC_MODELS, FakeResponse::json(status, &echo));

        let done = env.add(cloud, checked(KEY)).await.unwrap();

        assert!(env.has("cloud"), "{status}");
        assert_eq!(env.stored("cloud").as_deref(), Some(KEY));
        assert!(
            done.words.contains(UNPROVEN) && done.words.contains(&status.to_string()),
            "{status}: {}",
            done.words
        );
        assert!(!done.words.contains("canary body"), "{}", done.words);
        no_canary("the words", &done.words);
        assert_eq!(done.key_check, Some(status.to_string()));
        let added = env.notes("account_added", "", "cloud");
        assert!(
            added[0].contains(&format!(r#""key_check":"{status}""#)),
            "{}",
            added[0]
        );
    }

    // No answer at all: the fake has no route.
    let env = env();
    let done = env.add(cloud, checked(KEY)).await.unwrap();
    assert!(env.has("cloud"));
    assert!(done.words.contains(UNPROVEN), "{}", done.words);
    assert_eq!(done.key_check.as_deref(), Some("no_answer"));
    let added = env.notes("account_added", "", "cloud");
    assert!(added[0].contains(r#""key_check":"no_answer""#));
}

/// Owner, 2026-12-24: skipping the check is chosen before it runs, never
/// after a refusal. So once a key was refused for an endpoint, this desk adds
/// no key there unchecked, under any id, until a check there is not refused.
#[tokio::test]
async fn a_refusal_cannot_be_skipped_afterwards() {
    let env = env();
    let desk = env.desk();
    let refusal = || FakeResponse::json(401, r#"{"error":{"message":"no"}}"#);
    env.check.respond(ANTHROPIC_MODELS, refusal());
    let planned = desk.plan_add(cloud()).map_err(told).unwrap();
    let refused = desk
        .add(person(), cloud(), planned.binding, checked(KEY))
        .await
        .expect_err("refused");
    assert!(refused.kind == AccountRefusalKind::KeyRefused);

    let other = || AddAsk {
        id: "cloud-two".into(),
        ..cloud()
    };
    for ask in [cloud as fn() -> AddAsk, other] {
        let planned = desk.plan_add(ask()).map_err(told).unwrap();
        let refused = desk
            .add(person(), ask(), planned.binding, unchecked(KEY))
            .await
            .expect_err("not skipped after a refusal");
        assert!(refused.kind == AccountRefusalKind::KeyRefused);
        let words = told(refused);
        no_canary("the refusal", &words);
        // This key was not sent, so nothing refused it.
        assert!(!words.contains("That key was refused"), "{words}");
    }
    assert!(!env.has("cloud") && !env.has("cloud-two"));
    assert_eq!(env.stored("cloud"), None);
    assert_eq!(env.checks.lock().unwrap().len(), 1, "one check was made");
}

/// CHECK_SKIPPED: no client is even built.
#[tokio::test]
async fn a_skipped_check_sends_nothing() {
    let env = env();
    let done = env.add(cloud, unchecked(KEY)).await.unwrap();
    assert!(env.has("cloud"));
    assert_eq!(done.key_check.as_deref(), Some("skipped"));
    assert!(env.checks.lock().unwrap().is_empty());
    assert!(env.check.requests().is_empty() && env.egress.requests().is_empty());
    let added = env.notes("account_added", "", "cloud");
    assert!(
        added[0].contains(r#""key_check":"skipped""#),
        "{}",
        added[0]
    );
}

/// KEY_SHAPE: what cannot be a key is refused before the check and before
/// the Keychain, and is not repeated.
#[tokio::test]
async fn a_key_that_cannot_be_one_is_refused_and_not_repeated() {
    let env = env();
    let before = env.state();
    for bad in [
        "",
        "   ",
        "sk-ant-api03-c55aCard 0123456789-KEYA",
        "\"sk-ant-api03-c55aCard-0123456789-KEYA\"",
        "sk-ant-api03-c55aCard\u{7}0123456789-KEYA",
        "sk-ant-api03-c55aCard\u{200b}0123456789-KEYA",
    ] {
        // `looks_wrong_ok` is a yes to a missing prefix, to nothing else.
        for ok in [false, true] {
            let words = env.add(cloud, typed(bad, true, ok)).await.unwrap_err();
            no_canary("the refusal", &words);
            assert!(!words.contains("c55aCard"), "{words}");
        }
    }
    let desk = env.desk();
    let planned = desk.plan_add(cloud()).map_err(told).unwrap();
    assert!(
        desk.add(person(), cloud(), planned.binding, no_key(true))
            .await
            .is_err(),
        "no key where one is asked for"
    );
    assert!(env.check.requests().is_empty());
    assert!(!env.calls().iter().any(|c| c.starts_with("set:")));
    assert_eq!(env.state(), before);
}

/// KEY_SHAPE: a key without its provider's prefix is refused once in
/// words, before any request, and stored only with a yes.
#[tokio::test]
async fn a_key_without_the_prefix_needs_a_yes() {
    let env = env();
    env.check
        .respond(ANTHROPIC_MODELS, FakeResponse::json(200, "{}"));
    let odd = "c55aNoPrefix-0123456789abcdef-KEYA";
    let desk = env.desk();
    let planned = desk.plan_add(cloud()).map_err(told).unwrap();

    let refused = desk
        .add(person(), cloud(), planned.binding, checked(odd))
        .await
        .expect_err("refused");
    assert!(refused.kind == AccountRefusalKind::KeyLooksWrong);
    let words = told(refused);
    assert!(words.contains("sk-ant-"), "it names the prefix: {words}");
    assert!(!words.contains("c55aNoPrefix") && !words.contains("KEYA"));
    assert!(env.check.requests().is_empty(), "nothing was sent");
    assert_eq!(env.stored("cloud"), None);

    env.add(cloud, typed(odd, true, true)).await.unwrap();
    assert_eq!(env.stored("cloud").as_deref(), Some(odd));
}

/// STORED_KEY: an entry an earlier setup left is named in the sentence; the
/// typed key must equal it, and it is never overwritten.
#[tokio::test]
async fn a_key_the_keychain_already_holds_must_be_typed_the_same() {
    let env = env();
    env.hold("cloud", EARLIER);
    env.check
        .respond(ANTHROPIC_MODELS, FakeResponse::json(200, "{}"));
    let planned = env.desk().plan_add(cloud()).map_err(told).unwrap();
    assert!(
        planned.sentence.contains("Keychain already holds a key"),
        "{}",
        planned.sentence
    );
    assert!(matches!(planned.key, KeyStep::SameAsStored));

    let before = env.state();
    let words = env.add(cloud, checked(KEY)).await.unwrap_err();
    assert!(words.contains("does not match"), "{words}");
    no_canary("the refusal", &words);
    assert_eq!(env.state(), before);
    assert_eq!(env.stored("cloud").as_deref(), Some(EARLIER), "unchanged");
    assert!(env.check.requests().is_empty(), "a wrong key is not sent");

    // AD-15 New-key check: an add that reuses an entry makes no request.
    let done = env.add(cloud, checked(EARLIER)).await.unwrap();
    assert!(env.checks.lock().unwrap().is_empty(), "no client is built");
    assert!(env.check.requests().is_empty(), "a stored key is not sent");
    assert_eq!(done.key_check.as_deref(), Some("skipped"));
    let added = env.notes("account_added", "", "cloud");
    assert!(
        added[0].contains(r#""key_check":"skipped""#),
        "{}",
        added[0]
    );
    assert!(env.has("cloud"));
    assert_eq!(env.stored("cloud").as_deref(), Some(EARLIER));
    assert!(
        !env.calls().iter().any(|c| c.starts_with("set:")),
        "never written over"
    );
}

/// COMPATIBLE_URL: the host in words before Add; after it, the models the
/// server reports. A keyless server on this Mac is asked with no key.
#[tokio::test]
async fn a_compatible_url_names_its_host_then_its_models() {
    let env = env();
    let remote = env
        .desk()
        .plan_add(compatible("router", ROUTER, false))
        .map_err(told)
        .unwrap();
    assert_eq!(remote.host_words, "Calls will go to openrouter.ai");
    let AddPlanned {
        host_words, key, ..
    } = env
        .desk()
        .plan_add(compatible("llama", LOOP, true))
        .map_err(told)
        .unwrap();
    assert_eq!(host_words, "On this Mac · 127.0.0.1:8080");
    assert!(matches!(key, KeyStep::None));
    env.calls();

    env.check.respond(
        "http://127.0.0.1:8080/v1/models",
        FakeResponse::json(200, r#"{"data":[{"id":"model-a"},{"id":"model-b"}]}"#),
    );
    let done = env
        .add(|| compatible("llama", LOOP, true), no_key(true))
        .await
        .unwrap();
    assert_eq!(done.models, ["model-a", "model-b"]);
    let seen = env.check.requests();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].auth.is_none(), "no credential");
    assert!(env.calls().is_empty(), "a keyless add asks no Keychain");
    let added = env.notes("account_added", "", "llama");
    assert!(added[0].contains(r#""key":"none""#), "{}", added[0]);
}

/// COMPATIBLE_URL: an address on the local network and the app's own port
/// are refused in one sentence, before anything is asked or issued.
#[tokio::test]
async fn a_lan_address_and_the_apps_own_port_are_refused_in_words() {
    let env = env();
    am_app::runtime::record_serving(&env.places.app_data, 8_080).unwrap();
    for (url, own) in [
        ("http://192.168.1.20:8080/v1", false),
        ("https://192.168.1.20/v1", false),
        ("http://10.0.0.5:1234/v1", false),
        (LOOP, true),
    ] {
        for no_key in [false, true] {
            let refused = env
                .desk()
                .plan_add(compatible("near", url, no_key))
                .err()
                .unwrap_or_else(|| panic!("{url} is refused"));
            let words = told(refused);
            assert!(words.contains(NOT_LAN), "{url}: {words}");
            if own {
                assert!(
                    words.contains("own server") && words.contains("8080"),
                    "it says why: {words}"
                );
            }
        }
    }
    am_app::runtime::clear_serving(&env.places.app_data);
    assert!(env.calls().is_empty());
    assert!(env.egress.requests().is_empty() && env.check.requests().is_empty());
}

/// STALE, add: the file, the Keychain entry or the request changed after
/// the sentence: refused, nothing written, no key sent or stored.
#[tokio::test]
async fn an_add_planned_on_an_older_state_is_refused() {
    let env = env();
    env.cloud().await;
    let router = || compatible("router", ROUTER, false);
    let desk = env.desk();

    // The file.
    let planned = desk.plan_add(router()).map_err(told).unwrap();
    env.add(|| compatible("llama", LOOP, true), no_key(false))
        .await
        .unwrap();
    let before = env.state();
    let refused = desk
        .add(person(), router(), planned.binding, checked(EARLIER))
        .await
        .expect_err("the file changed");
    assert!(refused.kind == AccountRefusalKind::Changed);
    no_canary("the refusal", &told(refused));
    assert_eq!(env.state(), before);

    // The entry.
    let planned = desk.plan_add(router()).map_err(told).unwrap();
    env.hold("router", KEY);
    let refused = desk
        .add(person(), router(), planned.binding, checked(EARLIER))
        .await
        .expect_err("the entry appeared");
    assert!(refused.kind == AccountRefusalKind::Changed);
    assert_eq!(env.stored("router").as_deref(), Some(KEY), "left alone");
    env.secrets.inner.delete("router").unwrap();

    // The request, and a binding that was never planned.
    let planned = desk.plan_add(router()).map_err(told).unwrap();
    let elsewhere = || compatible("router", "https://elsewhere.example/v1", false);
    for (ask, binding) in [
        (elsewhere(), planned.binding.clone()),
        (router(), String::new()),
        (router(), "0".repeat(64)),
    ] {
        assert!(
            desk.add(person(), ask, binding, checked(EARLIER))
                .await
                .is_err()
        );
    }
    assert_eq!(env.state(), before);
    assert_eq!(env.stored("router"), None);
    assert!(env.check.requests().is_empty(), "no key was sent");
}

/// Story 5.72 (DR-437): a key check during which something else happens.
struct Meanwhile {
    act: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    answers: Arc<FakeEgress>,
}

impl EgressClient for Meanwhile {
    fn send(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        let act = self.act.lock().unwrap().take();
        if let Some(act) = act {
            // Its own thread: a runtime cannot block inside another.
            std::thread::spawn(act).join().unwrap();
        }
        self.answers.send(request)
    }
}

/// The refusal of an add of `cloud` during whose key check, so after its
/// confirmation was compared and before the look under `user.lock`, `act`
/// happens. What `act` left is left as it was: nothing of the add is written
/// or stored.
async fn refused_when(env: &Arc<Env>, act: impl FnOnce(&Env) + Send + 'static) -> AccountRefusal {
    env.check.respond(
        ANTHROPIC_MODELS,
        FakeResponse::json(200, r#"{"data":[{"id":"example-large"}]}"#),
    );
    let after = Arc::new(Mutex::new(None));
    let (on, left) = (env.clone(), after.clone());
    let check = Arc::new(Meanwhile {
        act: Mutex::new(Some(Box::new(move || {
            act(&on);
            *left.lock().unwrap() = Some((on.state(), on.stored("cloud")));
        }))),
        answers: env.check.clone(),
    });
    let desk = env.desk_asking(None, check);
    let planned = desk.plan_add(cloud()).map_err(told).unwrap();
    let refused = desk
        .add(person(), cloud(), planned.binding, checked(KEY))
        .await
        .expect_err("something changed during the key check");
    assert_eq!(env.check.requests().len(), 1, "the first look had passed");
    let after = after.lock().unwrap().take().expect("it happened");
    assert_eq!((env.state(), env.stored("cloud")), after);
    refused
}

/// Adds `ask` from start to end, on a runtime of its own.
fn added(env: &Env, ask: impl Fn() -> AddAsk, key: NewKey) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(env.add(ask, key))
        .unwrap();
}

/// Story 5.72 (DR-437; AD-15 *Open*; owner, option B): the look under
/// `user.lock` is as strict as the first. Another Account the app itself
/// added since the sentence changed the file, so the add is refused.
#[tokio::test]
async fn an_account_added_during_the_key_check_refuses_the_add() {
    // The first Account of this Mac, then one more.
    for earlier in [false, true] {
        let env = Arc::new(env());
        if earlier {
            env.add(router, unchecked(EARLIER)).await.unwrap();
        }
        let refused = refused_when(&env, |env| {
            added(env, || compatible("llama", LOOP, true), no_key(false));
        })
        .await;
        assert!(refused.kind == AccountRefusalKind::Changed);
        let words = told(refused);
        assert!(
            words.contains("start again to see how things are now"),
            "{words}"
        );
        no_canary("the refusal", &words);
        assert!(env.has("llama") && !env.has("cloud"));
    }
}

/// Story 5.72: what the look under `user.lock` refused before, it refuses
/// still, each in its own words: the same id added, the file changed by hand,
/// a project that now names the id, a project that cannot be reached any
/// more, and a key that appeared under the id.
#[tokio::test]
async fn any_other_change_during_the_key_check_still_refuses_the_add() {
    type Act = fn(&Env);
    let acts: [(&str, Act, &str); 5] = [
        (
            "the same id",
            |env| added(env, cloud, unchecked(KEY)),
            "already has an Account 'cloud'",
        ),
        (
            "the file by hand",
            |env| {
                let text = format!("{}# by hand\n", env.text());
                std::fs::write(env.places.user.accounts_file(), text).unwrap();
            },
            "changed on disk outside the app",
        ),
        (
            "a project names it",
            |env| {
                env.project("alpha", &[("alpha.md", seat("Alpha", "cloud"))]);
            },
            "this was built on changed since you were shown it",
        ),
        (
            "a project is gone",
            |env| {
                let root = env.dir.path().join("projects/beta");
                std::fs::rename(&root, root.with_extension("aside")).unwrap();
            },
            "this was built on changed since you were shown it",
        ),
        (
            "a key appeared",
            |env| env.hold("cloud", EARLIER),
            "Keychain entry for 'cloud' changed",
        ),
    ];
    for (what, act, why) in acts {
        let env = Arc::new(env());
        env.add(router, unchecked(OTHER)).await.unwrap();
        env.project("beta", &[]);
        let words = told(refused_when(&env, act).await);
        assert!(words.contains(why), "{what}: {words}");
        no_canary(what, &words);
        assert_eq!(env.has("cloud"), what == "the same id", "{what}");
    }
}

/// Only a person adds or removes: no engine, seat or system actor.
#[tokio::test]
async fn only_a_person_adds_or_removes() {
    let env = env();
    env.cloud().await;
    let before = env.state();
    let engine = Actor::System {
        component: "engine".into(),
    };
    let assistant = Actor::Assistant {
        proposal: uuid::Uuid::now_v7(),
    };
    for by in [engine, assistant] {
        let desk = env.desk();
        let router = || compatible("router", ROUTER, false);
        let planned = desk.plan_add(router()).map_err(told).unwrap();
        assert!(
            desk.add(by.clone(), router(), planned.binding, unchecked(EARLIER))
                .await
                .is_err()
        );
        let RemovePlanned::Confirm { binding, .. } = desk
            .plan_remove(gone("cloud", false))
            .map_err(told)
            .unwrap()
        else {
            panic!("a whole flow");
        };
        env.calls();
        assert!(desk.remove(by, gone("cloud", false), binding).is_err());
        assert!(env.calls().is_empty(), "no Keychain call");
    }
    assert_eq!(env.state(), before);
}

/// Story 5.21: only a person replaces a key, too.
#[tokio::test]
async fn only_a_person_replaces_a_key() {
    let env = env();
    env.cloud().await;
    let before = env.state();
    env.calls();
    let engine = Actor::System {
        component: "engine".into(),
    };
    let assistant = Actor::Assistant {
        proposal: uuid::Uuid::now_v7(),
    };
    for by in [engine, assistant] {
        let desk = env.desk();
        let ask = || am_server::ReplaceAsk { id: "cloud".into() };
        let planned = desk.plan_replace(ask()).map_err(told).unwrap();
        let refused = desk
            .replace_key(by, ask(), planned.binding, unchecked(EARLIER))
            .await
            .expect_err("refused");
        assert!(refused.words.starts_with("Only a person"), "{refused:?}");
        assert!(env.calls().is_empty(), "no Keychain call");
    }
    assert_eq!(env.state(), before);
}

// -------------------------------------------------------------------- remove

/// REMOVE_KEYED: the sentence says the key goes; planning touches no
/// Keychain; the removal deletes the entry, never reading it.
#[tokio::test]
async fn removing_a_keyed_account_deletes_its_entry_unread() {
    let env = env();
    env.cloud().await;
    let sentence = sentence_of(env.desk().plan_remove(gone("cloud", false)));
    assert!(sentence.contains("'cloud'"), "{sentence}");
    assert!(sentence.contains(WILL_DELETE), "{sentence}");
    assert!(env.calls().is_empty(), "planning makes no Keychain call");

    let done = env.remove(|| gone("cloud", false)).unwrap();

    assert!(!env.has("cloud"));
    assert_eq!(env.stored("cloud"), None);
    let calls = env.calls();
    assert!(calls.contains(&"delete:cloud".to_string()), "{calls:?}");
    assert!(!calls.contains(&"get:cloud".to_string()), "{calls:?}");
    assert!(done.words.contains("deleted"), "{}", done.words);
    assert!(done.entry_id.is_some(), "History has it");
    let removed = env.notes("account_removed", "removed", "cloud");
    assert_eq!(removed.len(), 1);
    assert!(removed[0].contains(r#""keychain_entry":"deleted""#));
    // AD-15 Record gives a start no `confirmation`: as before this card.
    let started = env.notes("account_removed", "remove_started", "cloud");
    assert_eq!(started.len(), 1);
    assert!(!started[0].contains("confirmation"), "{}", started[0]);
    no_canary("the audit", &env.audit());
}

/// REMOVE_KEEP: the switch changes the sentence, and History says kept.
#[tokio::test]
async fn keeping_the_key_is_said_and_recorded() {
    let env = env();
    env.cloud().await;
    let sentence = sentence_of(env.desk().plan_remove(gone("cloud", true)));
    assert!(!sentence.contains(WILL_DELETE), "{sentence}");
    assert!(
        sentence.contains("stay") && sentence.contains("Keychain"),
        "{sentence}"
    );

    let done = env.remove(|| gone("cloud", true)).unwrap();

    assert!(!env.has("cloud"));
    assert_eq!(env.stored("cloud").as_deref(), Some(KEY));
    assert!(done.words.contains("kept"), "{}", done.words);
    assert!(!env.calls().iter().any(|c| c.starts_with("delete:")));
    let removed = env.notes("account_removed", "removed", "cloud");
    assert!(removed[0].contains(r#""keychain_entry":"kept""#));
}

/// A key confirmed for this destination, whose Account left the file by a
/// hand edit a Reload took in, was not the one the provider refused: adding
/// the Account again reuses it, unread, and does not say it was refused.
#[tokio::test]
async fn a_confirmed_key_is_reused_after_another_key_was_refused_there() {
    let env = env();
    env.cloud().await;
    edited_by_hand(&env, "schema_version: 2\naccounts: []\n");
    env.calls();
    let desk = env.desk();
    env.check.respond(
        "api.anthropic.com/v1/models",
        FakeResponse::json(401, r#"{"error":{"message":"no"}}"#),
    );
    let mut other = cloud();
    other.id = "other".into();
    let planned = desk.plan_add(other).map_err(told).unwrap();
    let mut other = cloud();
    other.id = "other".into();
    let refused = desk
        .add(person(), other, planned.binding, checked(EARLIER))
        .await;
    assert!(refused.err().unwrap().kind == AccountRefusalKind::KeyRefused);

    let planned = desk.plan_add(cloud()).map_err(told).unwrap();
    assert!(planned.key == KeyStep::Reused, "setup: still confirmed");
    desk.add(person(), cloud(), planned.binding, no_key(true))
        .await
        .map_err(told)
        .unwrap();
    assert!(env.has("cloud"));
    assert_eq!(env.stored("cloud").as_deref(), Some(KEY));
}

/// The dialog has no command line: a refusal names no option of one.
#[tokio::test]
async fn a_refusal_names_no_command_line_option() {
    let env = env();
    let mut fixed = cloud();
    fixed.base_url = Some(ROUTER.into());
    let mut keyless = cloud();
    keyless.no_key = true;
    for ask in [compatible("router", ROUTER, true), fixed, keyless] {
        let refused = env.desk().plan_add(ask).err().expect("refused");
        assert!(refused.kind == AccountRefusalKind::Invalid);
        let words = told(refused);
        assert!(!words.contains("--"), "{words}");
    }
}

/// REMOVE_KEYLESS: an entry from an earlier setup is named and deleted;
/// with none, the words say there was none.
#[tokio::test]
async fn a_keyless_removal_deletes_an_earlier_entry_or_says_there_was_none() {
    for earlier in [true, false] {
        let env = env();
        let llama = || compatible("llama", LOOP, true);
        env.add(llama, no_key(false)).await.unwrap();
        if earlier {
            env.hold("llama", EARLIER);
        }
        let sentence = sentence_of(env.desk().plan_remove(gone("llama", false)));
        assert!(
            sentence.contains("no key") && sentence.contains("earlier setup"),
            "{sentence}"
        );

        let done = env.remove(|| gone("llama", false)).unwrap();

        assert_eq!(env.stored("llama"), None);
        let removed = env.notes("account_removed", "removed", "llama");
        if earlier {
            assert!(done.words.contains("deleted"), "{}", done.words);
            assert!(removed[0].contains(r#""keychain_entry":"deleted""#));
        } else {
            assert!(
                done.words
                    .contains("There was no key in this Mac's Keychain to delete."),
                "{}",
                done.words
            );
            assert!(removed[0].contains(r#""keychain_entry":"absent""#));
        }
    }
}

/// REMOVE_BLOCKED: every seat that names the Account is listed with its
/// fix, no one is told a seat will fall back, and nothing is planned.
#[tokio::test]
async fn an_account_in_use_lists_every_seat_and_its_fix() {
    let env = env();
    env.cloud().await;
    env.project(
        "p",
        &[
            ("alpha.md", seat("Alpha", "cloud")),
            ("beta.md", seat("Beta", "cloud")),
            ("gamma.md", seat("Gamma", "local-lmstudio")),
        ],
    );
    let before = env.state();

    let refused = env
        .desk()
        .plan_remove(gone("cloud", false))
        .err()
        .expect("in use");

    assert!(refused.kind == AccountRefusalKind::InUse);
    let words = told(refused);
    for name in ["Alpha", "Beta"] {
        let fix = format!("Change {name}'s model, then remove");
        assert!(words.contains(&fix), "{fix}: {words}");
    }
    assert!(!words.contains("Gamma"), "{words}");
    assert!(!words.to_lowercase().contains("fall back"), "{words}");
    assert!(env.calls().is_empty(), "no Keychain call");
    assert_eq!(env.state(), before);

    // The card says who uses it, so the person sees it before Remove.
    let all = cards(&env.desk()).await;
    let used: Vec<&str> = card(&all, "cloud")
        .used_by
        .iter()
        .map(|u| u.place.as_str())
        .collect();
    assert_eq!(used.len(), 2, "{used:?}");
    assert!(used.iter().any(|u| u.contains("Alpha")), "{used:?}");
    assert!(used.iter().any(|u| u.contains("Beta")), "{used:?}");
    // So does a model server's own card.
    let local = &card(&all, "local-lmstudio").used_by;
    assert_eq!(local.len(), 1, "{local:?}");
    assert!(local[0].place.contains("Gamma"), "{local:?}");
    assert!(card(&all, "local-ollama").used_by.is_empty());
}

/// Once each seat points elsewhere the removal goes through, also with a
/// Source that renders pages in the project: that refusal stays with the
/// command line (owner, 2026-12-24).
#[tokio::test]
async fn the_removal_goes_through_once_every_seat_points_elsewhere() {
    let env = env();
    env.cloud().await;
    let root = env.project(
        "p",
        &[
            ("alpha.md", seat("Alpha", "cloud")),
            ("beta.md", seat("Beta", "cloud")),
        ],
    );
    std::fs::create_dir_all(root.join("sources")).unwrap();
    std::fs::write(
        root.join("sources/site.yaml"),
        "schema_version: 1\ntype: http-reader\nowner_seat: alpha\nrender: true\n",
    )
    .unwrap();
    for (file, name) in [("alpha.md", "Alpha"), ("beta.md", "Beta")] {
        let refused = env.desk().plan_remove(gone("cloud", false)).err();
        assert!(refused.expect("in use").kind == AccountRefusalKind::InUse);
        std::fs::write(root.join("seats").join(file), seat(name, "local-lmstudio")).unwrap();
    }

    env.remove(|| gone("cloud", false)).unwrap();

    assert!(!env.has("cloud"));
    assert_eq!(env.stored("cloud"), None);
}

/// A known project this Mac can no longer reach: its folder gone, or (when
/// `unmounted`) on a disk that is not connected. Moved aside, not deleted,
/// so no later folder reuses its inode on Linux.
fn away(env: &Env, name: &str, unmounted: bool) -> String {
    let root = env.project(name, &[("alpha.md", seat("Alpha", "local-lmstudio"))]);
    if unmounted {
        not_mounted::recorded_there(&env.places, &root);
    }
    std::fs::rename(&root, root.with_extension("aside")).unwrap();
    root.display().to_string()
}

/// The words of the refusal to plan `cloud`'s removal over projects that
/// were not checked: nothing written, no Keychain call, no way to force it.
fn refused_unchecked(env: &Env) -> String {
    let before = env.state();
    let refused = env
        .desk()
        .plan_remove(gone("cloud", false))
        .err()
        .expect("not checked");
    assert!(refused.kind == AccountRefusalKind::Unreachable);
    let words = told(refused);
    assert!(!words.contains("--force"), "{words}");
    assert!(env.calls().is_empty(), "no Keychain call");
    assert_eq!(env.state(), before);
    words
}

/// REMOVE_UNREACHABLE: projects whose folders are gone block the removal,
/// each is named, and the way out is `projects forget`.
#[tokio::test]
async fn a_gone_project_blocks_the_removal_and_names_forget() {
    let env = env();
    env.cloud().await;
    let names = [away(&env, "gone-one", false), away(&env, "gone-two", false)];
    let words = refused_unchecked(&env);
    for name in &names {
        assert!(words.contains(name), "{name}: {words}");
    }
    assert!(words.contains(FORGET), "{words}");
    assert!(!words.contains(CONNECT), "no disk is missing: {words}");
}

/// AD-15 *Remove* (owner, 2026-12-24): the card lists every project that
/// could not be checked, not a count and the first two.
#[tokio::test]
async fn every_unreachable_project_is_listed() {
    let env = env();
    env.cloud().await;
    let gone = ["one", "two", "three", "four"].map(|n| away(&env, n, false));
    let unplugged = away(&env, "away", true);
    let words = refused_unchecked(&env);
    for name in gone.iter().chain([&unplugged]) {
        assert!(words.contains(name), "{name}: {words}");
    }
    assert!(
        words.contains("4 whose folders no longer exist: run `agentic projects forget`"),
        "{words}"
    );
}

/// REMOVE_UNMOUNTED (owner, 2026-12-24): a project on a disk that is not
/// connected is not gone, so the words say to connect the disk and never
/// suggest forgetting it.
#[tokio::test]
async fn a_project_on_a_disconnected_disk_says_to_connect_it() {
    let env = env();
    env.cloud().await;
    let name = away(&env, "away", true);
    let words = refused_unchecked(&env);
    assert!(words.contains(&format!("{CONNECT}{name}")), "{words}");
    assert!(!words.contains("projects forget"), "{words}");
}

/// REMOVE_UNREACHABLE and REMOVE_UNMOUNTED together: each project gets its
/// own words, and forget is said of the gone one alone.
#[tokio::test]
async fn a_gone_and_a_disconnected_project_each_get_their_own_words() {
    let env = env();
    env.cloud().await;
    let gone = away(&env, "gone", false);
    let unplugged = away(&env, "away", true);
    let words = refused_unchecked(&env);
    assert!(words.contains(&gone), "{words}");
    assert!(words.contains(&format!("{CONNECT}{unplugged}")), "{words}");
    assert!(!words.contains(&format!("{CONNECT}{gone}")), "{words}");
    assert!(
        words.contains("1 whose folder no longer exists: run `agentic projects forget`"),
        "forget is for the one that is gone: {words}"
    );
}

/// STALE, remove: a seat, an unreachable project or the file appeared
/// after the sentence; or another choice about the key is sent with it.
#[tokio::test]
async fn a_removal_planned_on_an_older_state_is_refused() {
    let plan = |env: &Env| match env.desk().plan_remove(gone("cloud", false)) {
        Ok(RemovePlanned::Confirm { binding, .. }) => binding,
        _ => panic!("a whole flow"),
    };
    for what in ["seat", "project", "file", "keep"] {
        let env = env();
        env.cloud().await;
        let binding = plan(&env);
        let mut ask = gone("cloud", false);
        match what {
            "seat" => {
                env.project("p", &[("alpha.md", seat("Alpha", "cloud"))]);
            }
            "project" => {
                let root = env.project("q", &[("a.md", seat("Alpha", "local-lmstudio"))]);
                not_mounted::recorded_there(&env.places, &root);
                std::fs::remove_dir_all(&root).unwrap();
            }
            "file" => {
                env.add(|| compatible("llama", LOOP, true), no_key(false))
                    .await
                    .unwrap();
            }
            _ => ask = gone("cloud", true),
        }
        let before = env.state();
        env.calls();

        let refused = env.desk().remove(person(), ask, binding);

        assert!(refused.is_err(), "{what}");
        assert!(env.calls().is_empty(), "{what}: no Keychain call");
        assert_eq!(env.state(), before, "{what}: nothing written");
        assert_eq!(env.stored("cloud").as_deref(), Some(KEY), "{what}");
    }
}

/// REMOVE_UNFINISHED, cut after the file was written: the card says so and
/// offers to finish it; its plan's token, with nothing typed, records the one
/// removal and touches no key.
#[tokio::test]
async fn a_removal_cut_after_the_file_is_finished_with_its_token_alone() {
    let env = env();
    env.cloud().await;
    let point = Some(am_config::FailPoint::AfterRename);
    am_app::runtime::testing::fail_writer_at(env.places.user.dir(), point);
    let cut = env.remove(|| gone("cloud", false));
    am_app::runtime::testing::fail_writer_at(env.places.user.dir(), None);
    assert!(cut.is_err() && !env.has("cloud"));
    assert!(env.notes("account_removed", "removed", "cloud").is_empty());

    let all = cards(&env.desk()).await;
    let left = card(&all, "cloud");
    shown_unfinished(left);
    // An entry someone made since is not this removal's to delete.
    env.hold("cloud", EARLIER);
    env.calls();

    let planned = env.desk().plan_remove(gone("cloud", false));
    assert!(matches!(planned, Ok(RemovePlanned::Finish { .. })));
    // Only what the token was shown for ends it (AD-15 Retirement).
    let desk = env.desk();
    for binding in ["", "of something else"] {
        let refused = desk
            .remove(person(), gone("cloud", false), binding.into())
            .expect_err("not what was confirmed");
        assert!(refused.kind == AccountRefusalKind::Changed);
    }
    assert!(env.notes("account_removed", "removed", "cloud").is_empty());
    env.remove(|| gone("cloud", false)).unwrap();

    assert_eq!(env.notes("account_removed", "removed", "cloud").len(), 1);
    assert_eq!(env.stored("cloud").as_deref(), Some(EARLIER));
    let calls = env.calls();
    assert!(!calls.iter().any(|c| c.starts_with("delete:")), "{calls:?}");
    assert!(
        !cards(&env.desk())
            .await
            .cards
            .iter()
            .any(|c| c.id == "cloud")
    );
}

/// REMOVE_UNFINISHED, cut after the key was deleted: the Account is still
/// in the file, the card says the removal is not finished, and finishing it
/// records one removal.
#[tokio::test]
async fn a_removal_cut_after_the_key_is_shown_and_finished_once() {
    let env = env();
    env.cloud().await;
    let desk = env.desk();
    let Ok(RemovePlanned::Confirm { binding, .. }) = desk.plan_remove(gone("cloud", false)) else {
        panic!("a whole flow");
    };
    *env.secrets.die_after_delete.lock().unwrap() = true;
    let died = std::thread::spawn(move || {
        let _ = desk.remove(person(), gone("cloud", false), binding);
    })
    .join();
    assert!(died.is_err(), "it died after the delete");
    assert!(env.has("cloud") && env.stored("cloud").is_none());

    let all = cards(&env.desk()).await;
    let left = card(&all, "cloud");
    shown_unfinished(left);
    assert!(left.key.is_none(), "there is no key to show");

    env.remove(|| gone("cloud", false)).unwrap();
    assert!(!env.has("cloud"));
    assert_eq!(env.notes("account_removed", "removed", "cloud").len(), 1);
}

/// REMOVE_UNFINISHED, left by the retired CLI: its own start record, and the
/// key deleted, with the Account still in the file or already out of it.
/// The card says the same and finishes it, recording one removal.
#[tokio::test]
async fn a_removal_the_cli_left_is_shown_and_finished_once() {
    for in_file in [true, false] {
        let env = env();
        // A second Account, so the file stays when `cloud` leaves it.
        env.add(|| compatible("llama", LOOP, true), no_key(false))
            .await
            .unwrap();
        let without = env.text();
        env.cloud().await;
        started_by_the_cli(&env, "cloud");
        env.secrets.inner.delete("cloud").unwrap();
        if !in_file {
            // The write a crash cut, settled since: the file and its History
            // agree that the Account is out, and no end is recorded.
            edited_by_hand(&env, &without);
        }

        let all = cards(&env.desk()).await;
        shown_unfinished(card(&all, "cloud"));
        assert_ne!(card(&all, "llama").state, "unfinished");

        env.remove(|| gone("cloud", false)).unwrap();

        assert!(!env.has("cloud") && env.has("llama"), "{in_file}");
        let removed = env.notes("account_removed", "removed", "cloud");
        assert_eq!(removed.len(), 1, "{in_file}: {removed:?}");
        let started = env.notes("account_removed", "remove_started", "cloud");
        assert_eq!(started.len(), 1, "no second start: {started:?}");
    }
}

/// The card of a removal that did not finish, in the owner's words
/// (2026-12-24).
fn shown_unfinished(left: &AccountCardDto) {
    assert_eq!(left.state, "unfinished");
    assert_eq!(left.action.as_deref(), Some("Finish removing"));
    let words = left.words.as_deref().unwrap_or_default();
    assert!(words.contains(UNFINISHED), "{words}");
}

/// The record `agentic accounts remove` (story 4.52) committed before it
/// deleted a key, field for field: what a Mac may still hold.
fn started_by_the_cli(env: &Env, id: &str) {
    let note = AuditNote {
        action: "config.narrowed".into(),
        target: id.into(),
        args: [
            ("kind", "account_removed"),
            ("reason", "remove_started"),
            ("file", "accounts.yaml"),
            ("account", id),
            ("keychain_entry", "present"),
            ("key", "stored"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect(),
    };
    let history = UserReader::open(&env.places.user)
        .unwrap()
        .config_history(None)
        .unwrap();
    let after = &history.last().unwrap().after_sha256;
    UserStore::locked(&env.places.user, Duration::from_secs(10))
        .unwrap()
        .record_config_notes(&person(), "accounts.yaml", after, &[note])
        .unwrap();
}

/// The Accounts file as `text`, edited by hand and taken in, as a Reload
/// takes it in: History and the file agree again.
fn edited_by_hand(env: &Env, text: &str) {
    std::fs::write(env.places.user.accounts_file(), text).unwrap();
    let guard = UserStore::locked(&env.places.user, Duration::from_secs(10)).unwrap();
    let dir = env.places.user.dir();
    let sha = am_config::accounts_file(dir).sha256.unwrap();
    am_config::ConfigWriter::for_user_accounts(dir, Arc::new(guard))
        .unwrap()
        .take_in_outside_edit(person(), &sha)
        .unwrap()
        .expect("the file changed");
}

/// AD-15 Retirement: an Account whose record is live and whose removal never
/// started, though the file lost it to a hand edit, has a card too. No key
/// is read for it, the card says where its calls went and what names it, and
/// its Remove is the whole flow with its refusals, which deletes the key.
#[tokio::test]
async fn an_account_that_only_left_the_file_is_shown_and_removed_by_the_whole_flow() {
    let env = env();
    env.add(|| compatible("llama", LOOP, true), no_key(false))
        .await
        .unwrap();
    let without = env.text();
    env.cloud().await;
    let root = env.project("p", &[("alpha.md", seat("Alpha", "cloud"))]);
    edited_by_hand(&env, &without);
    assert!(!env.has("cloud") && env.has("llama"));
    env.calls();

    let all = cards(&env.desk()).await;
    let left = card(&all, "cloud");
    assert_eq!(left.state, "not-in-file");
    assert_eq!(left.action, None, "the page's own Remove");
    assert_eq!(left.provider, "anthropic");
    assert_eq!(left.host, "api.anthropic.com");
    assert!(!left.on_this_mac && left.key.is_none());
    let words = left.words.as_deref().unwrap_or_default();
    assert!(words.contains("no longer in accounts.yaml"), "{words}");
    assert_eq!(left.used_by.len(), 1, "{:?}", left.used_by);
    assert_eq!(all.cards.iter().filter(|c| c.id == "llama").count(), 1);
    assert_ne!(card(&all, "llama").state, "not-in-file");
    assert!(!env.calls().iter().any(|c| c == "get:cloud"));

    let blocked = env.remove(|| gone("cloud", false)).unwrap_err();
    assert!(blocked.contains("Change Alpha's model"), "{blocked}");
    std::fs::write(root.join("seats/alpha.md"), seat("Alpha", "llama")).unwrap();

    let sentence = sentence_of(env.desk().plan_remove(gone("cloud", false)));
    assert!(sentence.contains(WILL_DELETE), "{sentence}");
    assert!(sentence.contains("api.anthropic.com"), "{sentence}");
    assert_eq!(env.stored("cloud").as_deref(), Some(KEY), "only planned");
    env.remove(|| gone("cloud", false)).unwrap();

    assert_eq!(env.stored("cloud"), None);
    assert_eq!(env.notes("account_removed", "removed", "cloud").len(), 1);
    let all = cards(&env.desk()).await;
    assert!(!all.cards.iter().any(|c| c.id == "cloud"), "it is gone");
    assert!(env.has("llama"));
}

/// Story 5.25 (DR-435): while the hand edit that took the Account out is not
/// taken in, Remove refuses, so the card says to Reload or to put the file
/// back first, and the refusal names Reload and no command. Once the change
/// is taken in, the card says to remove it, and that works.
#[tokio::test]
async fn an_edit_not_taken_in_yet_says_to_reload_before_anything_else() {
    let env = env();
    env.add(|| compatible("llama", LOOP, true), no_key(false))
        .await
        .unwrap();
    let without = env.text();
    env.cloud().await;
    let with = env.text();
    std::fs::write(env.places.user.accounts_file(), &without).unwrap();

    let all = cards(&env.desk()).await;
    let left = card(&all, "cloud");
    assert_eq!(left.state, "not-in-file");
    let words = left.words.clone().unwrap_or_default();
    assert!(words.contains("no longer in accounts.yaml"), "{words}");
    assert!(words.contains("choose Reload"), "{words}");
    assert!(words.contains("put the file back"), "{words}");
    assert!(!words.to_lowercase().contains("remove"), "{words}");

    let before = env.state();
    env.calls();
    let refused = env.remove(|| gone("cloud", false)).unwrap_err();
    assert!(refused.contains("choose Reload"), "{refused}");
    assert!(!refused.contains("command"), "{refused}");
    assert!(!refused.contains("arrives with"), "{refused}");
    assert!(env.calls().is_empty(), "no Keychain call");
    assert_eq!(env.state(), before, "nothing written");
    assert_eq!(env.stored("cloud").as_deref(), Some(KEY));

    // The file put back: the Account's normal card.
    std::fs::write(env.places.user.accounts_file(), &with).unwrap();
    let all = cards(&env.desk()).await;
    let back = card(&all, "cloud");
    assert_eq!(back.state, "ready");
    assert_eq!(back.words, None);

    // Taken in: today's words, and they work.
    edited_by_hand(&env, &without);
    let all = cards(&env.desk()).await;
    let words = card(&all, "cloud").words.clone().unwrap_or_default();
    assert!(words.contains("Remove it to end its record"), "{words}");
    assert!(!words.contains("Reload"), "{words}");
    env.remove(|| gone("cloud", false)).unwrap();
    assert_eq!(env.stored("cloud"), None);
}

/// Story 5.25: the banner with the Reload the card names also shows for a
/// hand edit of accounts.yaml alone, until it is put back or taken in. Its
/// lines are never shown: a key of any shape may have been typed into it.
#[tokio::test]
async fn the_reload_banner_names_an_accounts_file_edited_by_hand() {
    let env = env();
    let root = env.project("p", &[("alpha.md", seat("Alpha", "local-lmstudio"))]);
    env.cloud().await;
    let with = env.text();
    let opened = env.open(&root);
    let editor = am_app::config_edit::editor_on_this_mac(&env.places, &root, &opened.store);
    assert_eq!(editor.outside().unwrap().state, "clean");

    let file = env.places.user.accounts_file();
    std::fs::write(&file, format!("{with}# canary-of-no-known-shape\n")).unwrap();
    let outside = editor.outside().unwrap();
    assert_eq!(outside.state, "changed");
    assert_eq!(outside.files, ["accounts.yaml"]);
    assert_eq!(outside.words, "accounts.yaml changed outside the app.");
    let diff = outside.diff.expect("it says why there are no lines").text;
    assert!(diff.contains("accounts.yaml: its lines"), "{diff}");
    assert!(!diff.contains("canary"), "{diff}");

    std::fs::write(&file, &with).unwrap();
    assert_eq!(editor.outside().unwrap().state, "clean", "put back");
    edited_by_hand(&env, &with.replace("anthropic", "openai"));
    assert_eq!(editor.outside().unwrap().state, "clean", "taken in");
}

/// The same card for a server on this Mac says so, with its port.
#[tokio::test]
async fn a_server_on_this_mac_that_left_the_file_keeps_its_address() {
    let env = env();
    env.cloud().await;
    let without = env.text();
    env.add(|| compatible("llama", LOOP, true), no_key(false))
        .await
        .unwrap();
    edited_by_hand(&env, &without);

    let all = cards(&env.desk()).await;
    let left = card(&all, "llama");
    assert_eq!(left.state, "not-in-file");
    assert_eq!(left.provider, "openai-compatible");
    assert!(left.on_this_mac);
    assert!(left.host.starts_with("127.0.0.1:"), "{}", left.host);
    assert!(LOOP.contains(&left.host), "{}", left.host);
}

/// An id nobody has: refused as not found, no Keychain call.
#[tokio::test]
async fn an_unknown_account_is_not_found() {
    let env = env();
    let refused = env
        .desk()
        .plan_remove(gone("nobody", false))
        .err()
        .expect("unknown");
    assert!(refused.kind == AccountRefusalKind::NotFound);
    assert!(env.calls().is_empty());
}

// --------------------------------------------------------------------- cards

fn local_servers(env: &Env, lm_studio: &str, tags: &str, ps: &str) {
    env.egress.replay("127.0.0.1:1234/api/v1/models", lm_studio);
    env.egress.replay("127.0.0.1:11434/api/tags", tags);
    env.egress.replay("127.0.0.1:11434/api/ps", ps);
}

/// LOCAL_NO_MODEL: a server that is up with no model says what to do, and
/// Check again (the read again) picks a model up. The local Accounts come
/// first, on this Mac, with no key.
#[tokio::test]
async fn a_local_server_with_no_model_says_what_to_do_then_picks_it_up() {
    let mut env = env();
    env.cloud().await;
    local_servers(
        &env,
        "lmstudio/models_none_loaded.json",
        "ollama/tags_empty.json",
        "ollama/ps_empty.json",
    );
    let all = cards(&env.desk()).await;
    let ids: Vec<&str> = all.cards.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["local-lmstudio", "local-ollama", "cloud"]);
    for (id, words) in [
        ("local-lmstudio", LMS_NO_MODEL),
        ("local-ollama", OLL_NO_MODEL),
    ] {
        let c = card(&all, id);
        assert_eq!(c.state, "no-model", "{id}");
        assert_eq!(c.words.as_deref(), Some(words));
        assert_eq!(c.action.as_deref(), Some("Check again"), "{id}");
        assert!(c.on_this_mac && c.key.is_none(), "{id}");
    }

    env.egress = FakeEgress::new();
    local_servers(
        &env,
        "lmstudio/models_loaded.json",
        "ollama/tags.json",
        "ollama/ps_loaded.json",
    );
    let all = cards(&env.desk()).await;
    for (id, model) in [
        ("local-lmstudio", "google/gemma-4-e4b"),
        ("local-ollama", "qwen3.5:4b"),
    ] {
        let c = card(&all, id);
        assert_eq!(c.state, "ready", "{id}: {:?}", c.words);
        assert!(c.models.iter().any(|m| m == model), "{id}: {:?}", c.models);
    }
}

/// Opening the page asks the two local servers and nobody else, and
/// building the desk asks no one.
#[tokio::test]
async fn opening_the_page_calls_no_cloud_provider() {
    let env = env();
    env.cloud().await;
    let root = env.project("p", &[("alpha.md", seat("Alpha", "cloud"))]);
    let open = env.open(&root);
    let desk = env.desk_in(Some(reads(&root, &open)));
    assert!(env.egress.requests().is_empty(), "only when it is opened");

    let all = cards(&desk).await;

    for r in env.egress.requests() {
        assert!(
            r.url.starts_with("http://127.0.0.1:1234/")
                || r.url.starts_with("http://127.0.0.1:11434/"),
            "{}",
            r.url
        );
        assert!(r.auth.is_none());
    }
    assert!(env.check.requests().is_empty());
    let c = card(&all, "cloud");
    assert_eq!(c.host, "api.anthropic.com");
    assert!(!c.on_this_mac);
    assert_eq!(c.state, "ready");
    assert_eq!(
        c.models,
        ["example-large"],
        "the models the open project names on it"
    );
}

/// The open project's company default model, by its Account's name, and the
/// day its prices were last checked; with no project open there is neither.
#[tokio::test]
async fn the_default_model_and_the_prices_day_show_for_the_open_project() {
    let env = env();
    let mut named = cloud();
    named.name = Some("Work".into());
    let planned = env.desk().plan_add(named).map_err(told).unwrap();
    let mut named = cloud();
    named.name = Some("Work".into());
    env.desk()
        .add(person(), named, planned.binding, unchecked(KEY))
        .await
        .map_err(told)
        .unwrap();
    let root = env.project("p", &[("alpha.md", seat("Alpha", "cloud"))]);
    let open = env.open(&root);
    let desk = env.desk_in(Some(reads(&root, &open)));
    let shown = |all: &AccountsDto| (all.default_model.clone(), all.prices_updated.clone());

    assert_eq!(shown(&cards(&desk).await), (None, None), "it has neither");

    std::fs::create_dir_all(root.join("models")).unwrap();
    std::fs::write(
        root.join("models/prices.yaml"),
        "schema_version: 2\nupdated: 2026-11-03\nmodels: []\n",
    )
    .unwrap();
    for (account, words) in [
        ("cloud", "Work › example-large"),
        ("local-ollama", "Ollama › example-large"),
        ("elsewhere", "elsewhere › example-large"),
    ] {
        std::fs::write(
            root.join("company.yaml"),
            format!("{COMPANY}default_model:\n  account: {account}\n  model: example-large\n"),
        )
        .unwrap();
        assert_eq!(
            shown(&cards(&desk).await),
            (Some(words.into()), Some("2026-11-03".into()))
        );
    }
    // The Account it names shows that model, also with no seat on it.
    std::fs::write(
        root.join("company.yaml"),
        format!("{COMPANY}default_model:\n  account: cloud\n  model: example-default\n"),
    )
    .unwrap();
    let models = card(&cards(&desk).await, "cloud").models.clone();
    assert_eq!(models, ["example-default", "example-large"]);
    // Story 12.67: a key typed as the default model is not on the page.
    std::fs::write(
        root.join("company.yaml"),
        format!("{COMPANY}default_model:\n  account: cloud\n  model: sk-Q7zcanary9\n"),
    )
    .unwrap();
    let all = cards(&desk).await;
    assert_eq!(card(&all, "cloud").models, ["[redacted]", "example-large"]);
    assert!(!serde_json::to_string(&all).unwrap().contains("Q7z"));
    assert_eq!(shown(&cards(&env.desk()).await), (None, None), "no project");
}

/// RULE-20: a user Accounts file that cannot be read is said beside the
/// local servers' cards, which need no Account and stay.
#[tokio::test]
async fn an_unreadable_accounts_file_leaves_the_local_cards() {
    let env = env();
    env.cloud().await;
    local_servers(
        &env,
        "lmstudio/models_loaded.json",
        "ollama/tags.json",
        "ollama/ps_loaded.json",
    );
    assert_eq!(cards(&env.desk()).await.problem, None);
    env.calls();

    std::fs::write(env.places.user.accounts_file(), "accounts: [").unwrap();
    let all = cards(&env.desk()).await;
    let ids: Vec<&str> = all.cards.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["local-lmstudio", "local-ollama"]);
    assert_eq!(card(&all, "local-lmstudio").state, "ready");
    let problem = all.problem.expect("the file's problem is said");
    assert!(problem.contains("accounts.yaml"), "{problem}");
    assert!(env.calls().is_empty(), "no key is read");
}

/// What a person wrote by hand before the host is not shown as the host,
/// and hidden characters in a name are.
#[tokio::test]
async fn a_hand_written_address_and_name_show_nothing_they_should_not() {
    let env = env();
    env.cloud().await;
    std::fs::write(
        env.places.user.accounts_file(),
        "schema_version: 2\naccounts:\n  - id: crawl\n    provider: firecrawl\n    name: \"Cr\\u202Eawl\"\n    base_url: https://person:hidden-word@crawl.example/v1\n",
    )
    .unwrap();
    let all = cards(&env.desk()).await;
    let text = format!("{all:?}");
    assert!(!text.contains("hidden-word"), "{text}");
    let named = all.cards.iter().find(|c| c.id == "crawl");
    assert!(named.is_none_or(|c| !c.name.contains('\u{202e}')), "{text}");
}

// ------------------------------------ a keyless server is asked (story 5.24)

/// What a server does with the question.
#[derive(Clone)]
enum Does {
    /// The connection is refused: nothing runs there.
    Refuses,
    /// The connection is taken and no answer ever comes.
    NeverAnswers,
    Answers(FakeResponse),
    /// am-net follows no redirect there, in these words.
    SentOn(String),
}

/// The servers of this Mac, by a part of the URL; the last word counts, and
/// one nobody spoke of refuses the connection. Every request is kept.
#[derive(Default)]
struct Servers {
    does: Mutex<Vec<(String, Does)>>,
    asked: Mutex<Vec<HttpRequest>>,
}

impl Servers {
    fn that(url_part: &str, does: Does) -> Arc<Servers> {
        let servers = Arc::new(Servers::default());
        servers.now(url_part, does);
        servers
    }

    fn now(&self, url_part: &str, does: Does) {
        self.does.lock().unwrap().push((url_part.into(), does));
    }

    fn asked(&self) -> Vec<HttpRequest> {
        self.asked.lock().unwrap().clone()
    }
}

impl EgressClient for Servers {
    fn send(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        self.asked.lock().unwrap().push(request.clone());
        let does = self
            .does
            .lock()
            .unwrap()
            .iter()
            .rfind(|(part, _)| request.url.contains(part))
            .map_or(Does::Refuses, |(_, does)| does.clone());
        Box::pin(async move {
            match does {
                Does::Refuses => Err(EgressError::Network("connection refused".into())),
                Does::NeverAnswers => std::future::pending().await,
                Does::SentOn(words) => Err(EgressError::Blocked(words)),
                Does::Answers(response) => {
                    let one = FakeEgress::new();
                    one.respond("", response);
                    one.send(request).await
                }
            }
        })
    }
}

/// A keyless Account of each provider: its id, its server's address and the
/// one URL it is asked at.
struct Keyless {
    id: &'static str,
    at: &'static str,
    models: &'static str,
}

const LLAMA: Keyless = Keyless {
    id: "llama",
    at: "127.0.0.1:8080",
    models: "http://127.0.0.1:8080/v1/models",
};
const OLLA: Keyless = Keyless {
    id: "olla",
    at: "127.0.0.1:11500",
    models: "http://127.0.0.1:11500/v1/models",
};
const BOTH: [Keyless; 2] = [LLAMA, OLLA];

/// An env with both keyless Accounts and `cloud`, confirmed and not asked.
async fn keyless_env() -> Env {
    let env = env();
    env.cloud().await;
    env.add(|| compatible(LLAMA.id, LOOP, true), no_key(false))
        .await
        .unwrap();
    let olla = || AddAsk {
        provider: "ollama".into(),
        ..compatible(OLLA.id, "http://127.0.0.1:11500", false)
    };
    env.add(olla, no_key(false)).await.unwrap();
    env.calls();
    env
}

async fn health(desk: &Arc<dyn AccountsDesk>, id: &str) -> AccountCardDto {
    desk.card_health(id.into()).await.map_err(told).unwrap()
}

fn a_list(body: &str) -> Does {
    Does::Answers(FakeResponse::json(200, body))
}

/// `c` is not ready, is `state` in exactly `words`, and can be asked again.
fn says(c: &AccountCardDto, state: &str, words: &str) {
    assert_eq!(c.state, state, "{}: {:?}", c.id, c.words);
    assert_eq!(c.words.as_deref(), Some(words), "{}", c.id);
    assert_eq!(c.action.as_deref(), Some("Check again"), "{}", c.id);
}

/// LIST: a confirmed keyless Account is being checked, not ready; the list
/// sends its server nothing. Only LM Studio's and Ollama's own cards are the
/// built-in ones.
#[tokio::test]
async fn the_list_says_checking_and_asks_no_keyless_server() {
    let env = keyless_env().await;
    let servers = Arc::new(Servers::default());

    let all = cards(&env.desk_asking(None, servers.clone())).await;

    for (server, can_change) in [(LLAMA, true), (OLLA, false)] {
        let c = card(&all, server.id);
        assert_eq!((c.state.as_str(), &c.words), ("checking", &None));
        assert_eq!(c.action.as_deref(), Some("Check again"), "{}", server.id);
        assert_eq!((c.on_this_mac, c.can_change), (true, can_change));
        assert_eq!(c.host, server.at);
        assert!(!c.built_in, "{}", server.id);
    }
    assert!(!card(&all, "cloud").built_in);
    for id in ["local-lmstudio", "local-ollama"] {
        assert!(card(&all, id).built_in, "{id}");
    }
    assert!(servers.asked().is_empty());
    assert!(env.checks.lock().unwrap().is_empty(), "no client is built");
    for r in env.egress.requests() {
        assert!(
            BOTH.iter().all(|server| !r.url.contains(server.at)),
            "{}",
            r.url
        );
    }
}

/// READY: a list with a model. One GET at the confirmed address, with no
/// credential and no Keychain call; nothing is recorded, and the card is the
/// list's own but for its state: the server's models are not on it.
#[tokio::test]
async fn a_server_that_lists_a_model_is_ready_after_one_get() {
    let env = keyless_env().await;
    let root = env.project("p", &[("alpha.md", seat("Alpha", LLAMA.id))]);
    let open = env.open(&root);
    for server in BOTH {
        for body in [
            r#"{"object":"list","data":[{"id":"canary-model"}]}"#,
            r#"{"data":[{"name":"no id"},{"id":"canary-model (v2)"}]}"#,
        ] {
            let servers = Servers::that(server.models, a_list(body));
            let desk = env.desk_asking(Some(reads(&root, &open)), servers.clone());
            let listed = card(&cards(&desk).await, server.id).clone();
            let before = env.state();
            env.calls();
            env.checks.lock().unwrap().clear();

            let c = health(&desk, server.id).await;

            let ready = AccountCardDto {
                state: "ready".into(),
                ..listed
            };
            assert_eq!(c, ready, "{}: {body}", server.id);
            assert_eq!(c.words, None);
            let asked = servers.asked();
            assert_eq!(asked.len(), 1, "one request");
            assert_eq!(asked[0].method, HttpMethod::Get);
            assert_eq!(asked[0].url, server.models);
            assert!(asked[0].auth.is_none(), "no credential");
            assert!(asked[0].body.is_empty());
            assert!(env.calls().is_empty(), "no Keychain call");
            assert_eq!(env.state(), before, "nothing recorded");

            // Its client knows this one Account, and no key.
            let checks = env.checks.lock().unwrap();
            assert_eq!(checks.len(), 1);
            let CheckClient { directory, secrets } = &checks[0];
            let at = directory.account_endpoint(server.id).expect("its endpoint");
            assert_eq!(format!("{}:{}", at.host, at.port), server.at);
            assert!(directory.account_endpoint("cloud").is_none());
            assert!(secrets.get(server.id).ok().flatten().is_none());
        }
    }
}

/// STOPPED: nothing runs there. The card says what to start, and the same
/// question once it runs says ready.
#[tokio::test]
async fn a_stopped_server_is_not_running_until_it_is_started() {
    let env = keyless_env().await;
    let words = [
        "The server at 127.0.0.1:8080 is not answering on this Mac. Start it, then Check again.",
        "Ollama is not answering at 127.0.0.1:11500 on this Mac. Start it there, then Check again.",
    ];
    for (server, words) in BOTH.into_iter().zip(words) {
        let servers = Arc::new(Servers::default());
        let desk = env.desk_asking(None, servers.clone());

        says(&health(&desk, server.id).await, "not-running", words);

        servers.now(server.models, a_list(r#"{"data":[{"id":"m"}]}"#));
        let c = health(&desk, server.id).await;
        assert_eq!((c.state.as_str(), &c.words), ("ready", &None));
        assert_eq!(servers.asked().len(), 2, "asked again");
    }
}

/// SILENT: no answer, or one that stops in its body, is given up after at
/// most 3 s. The list and another server's card do not wait for it.
#[tokio::test(start_paused = true)]
async fn a_silent_server_delays_its_own_card_only_and_at_most_three_seconds() {
    let env = keyless_env().await;
    let stops = FakeResponse::json(200, r#"{"data":[{"id":"m"}"#).hanging();
    for silence in [Does::NeverAnswers, Does::Answers(stops)] {
        let servers = Servers::that(LLAMA.models, silence);
        servers.now(OLLA.models, a_list(r#"{"data":[{"id":"m"}]}"#));
        let desk = env.desk_asking(None, servers.clone());
        let started = tokio::time::Instant::now();
        let soon = Duration::from_millis(500);

        let silent = async {
            let c = health(&desk, LLAMA.id).await;
            (c, started.elapsed())
        };
        let others = async {
            let all = cards(&desk).await;
            assert_eq!(card(&all, LLAMA.id).state, "checking");
            assert_eq!(health(&desk, OLLA.id).await.state, "ready");
            started.elapsed()
        };
        let ((c, silent), others) = tokio::join!(silent, others);

        says(
            &c,
            "not-running",
            "The server at 127.0.0.1:8080 is not answering on this Mac. Start it, then Check again.",
        );
        assert!(silent <= Duration::from_millis(3_100), "{silent:?}");
        assert!(others < soon, "{others:?}");
    }
}

/// NO_MODEL: a list with nothing in it, as Ollama has sent it too.
#[tokio::test]
async fn a_server_with_no_model_says_what_to_do() {
    let env = keyless_env().await;
    let words = [
        "The server at 127.0.0.1:8080 is running, but it lists no model. Load one there, then Check again.",
        "Ollama is running at 127.0.0.1:11500, but no model is pulled. Run OLLAMA_HOST=127.0.0.1:11500 ollama pull <model>, then Check again.",
    ];
    for (server, words) in BOTH.into_iter().zip(words) {
        for body in [r#"{"data":[]}"#, r#"{"object":"list","data":null}"#] {
            let servers = Servers::that(server.models, a_list(body));
            let desk = env.desk_asking(None, servers);
            says(&health(&desk, server.id).await, "no-model", words);
        }
    }
}

/// STATUS: named by its number alone. The body, which echoes a canary, is
/// not read: one that never ends is not waited for.
#[tokio::test(start_paused = true)]
async fn an_error_status_is_named_and_its_body_is_not_read() {
    let env = keyless_env().await;
    let echo = format!(r#"{{"error":{{"message":"canary body {KEY}"}}}}"#);
    for server in BOTH {
        for status in [500, 401, 403] {
            let answer = FakeResponse::json(status, &echo).hanging();
            let servers = Servers::that(server.models, Does::Answers(answer));
            let desk = env.desk_asking(None, servers);
            let before = env.state();
            let started = tokio::time::Instant::now();

            let c = health(&desk, server.id).await;

            assert!(started.elapsed() < Duration::from_secs(1), "{status}");
            let begins = format!(
                "The server at {} answered HTTP {status} instead of its model list.",
                server.at
            );
            if status == 500 {
                says(
                    &c,
                    "unknown",
                    &format!("{begins} Check it, then Check again."),
                );
            } else {
                let words = c.words.clone().unwrap_or_default();
                says(&c, "unknown", &words);
                assert!(words.starts_with(&begins), "{words}");
                assert!(words.contains("key"), "it asks for one: {words}");
                assert!(words.ends_with("then Check again."), "{words}");
            }
            let shown = format!("{c:?}");
            assert!(!shown.contains("canary body"), "{shown}");
            no_canary("the card", &shown);
            assert_eq!(env.state(), before, "nothing recorded");
        }
    }
}

/// NOT_A_LIST: something else answers there. It is not ready, and not a
/// server with no model either.
#[tokio::test]
async fn an_answer_that_is_no_model_list_is_not_known() {
    let env = keyless_env().await;
    let long = "m".repeat(1 << 20);
    let too_long = format!(r#"{{"data":[{{"id":"m"}},{{"id":"{long}"}}]}}"#);
    for server in BOTH {
        for body in [
            "<!doctype html><title>canary page</title>",
            "{}",
            "[]",
            r#"{"data":[{"name":"canary page"}]}"#,
            r#"{"data":[{"id":""},{"id":7}]}"#,
            r#"{"data":[{"id":"cut"#,
            &too_long,
        ] {
            let servers = Servers::that(server.models, a_list(body));
            let desk = env.desk_asking(None, servers);
            let c = health(&desk, server.id).await;
            says(
                &c,
                "unknown",
                &format!(
                    "Something answers at {}, but not with a model list. Check what runs there, then Check again.",
                    server.at
                ),
            );
            assert!(!format!("{c:?}").contains("canary page"));
        }
    }
}

/// REDIRECT: said, and where to is not: that address is the server's text.
#[tokio::test]
async fn a_server_that_sends_the_request_on_is_not_known() {
    let env = keyless_env().await;
    for server in BOTH {
        let blocked = format!("a redirect to https://elsewhere.example/{KEY} is not followed");
        let servers = Servers::that(server.models, Does::SentOn(blocked));
        let desk = env.desk_asking(None, servers.clone());
        let c = health(&desk, server.id).await;
        says(
            &c,
            "unknown",
            &format!(
                "The server at {} sent the request on to an address the app does not follow. Check it, then Check again.",
                server.at
            ),
        );
        let shown = format!("{c:?}");
        assert!(!shown.contains("elsewhere"), "{shown}");
        no_canary("the card", &shown);
        assert_eq!(servers.asked().len(), 1, "one request");
    }
}

/// OWN_PORT: the app itself now listens on the Account's port. It does not
/// ask itself.
#[tokio::test]
async fn a_server_whose_port_is_now_the_apps_own_is_not_asked() {
    for (server, port) in [(LLAMA, 8080), (OLLA, 11_500)] {
        let env = keyless_env().await;
        let servers = Servers::that(server.models, a_list(r#"{"data":[{"id":"m"}]}"#));
        let desk = env.desk_asking(None, servers.clone());
        am_app::runtime::record_serving(&env.places.app_data, port).unwrap();

        let c = health(&desk, server.id).await;

        am_app::runtime::clear_serving(&env.places.app_data);
        let words = c.words.clone().unwrap_or_default();
        says(&c, "unknown", &words);
        let lower = words.to_lowercase();
        assert!(
            lower.contains(&format!("own server is listening on port {port}")),
            "{words}"
        );
        assert!(lower.contains("nothing was sent"), "{words}");
        assert!(words.ends_with("then Check again."), "{words}");
        assert!(servers.asked().is_empty(), "nothing was sent");
    }
}

/// KEYED: an Account with a key is not asked, on this Mac or off it, and
/// its key is not touched.
#[tokio::test]
async fn an_account_with_a_key_is_refused_unasked() {
    let env = env();
    env.cloud().await;
    env.add(router, unchecked(EARLIER)).await.unwrap();
    let near = || compatible("near", "http://127.0.0.1:9090/v1", false);
    env.add(near, unchecked(EARLIER)).await.unwrap();
    let servers = Arc::new(Servers::default());
    let desk = env.desk_asking(None, servers.clone());
    env.calls();
    for id in ["cloud", "router", "near"] {
        let refused = desk.card_health(id.into()).await.expect_err(id);
        assert!(refused.kind == AccountRefusalKind::Invalid, "{id}");
        assert!(!refused.words.is_empty(), "{id}");
    }
    assert!(servers.asked().is_empty() && env.egress.requests().is_empty());
    assert!(env.calls().is_empty(), "no Keychain call");
}

/// OFF_THIS_MAC (owner, 2026-12-26): an Account with no key whose address is
/// not a loopback one of this Mac is refused, whoever wrote it there, and
/// nobody is contacted: no cloud provider, no other machine.
#[tokio::test]
async fn an_account_with_no_key_off_this_mac_is_refused_unasked() {
    let env = keyless_env().await;
    let mut ids = Vec::new();
    let mut entries = String::new();
    for (n, (provider, url)) in [
        ("anthropic", None),
        ("openai", None),
        ("openai-compatible", Some("https://models.example/v1")),
        ("openai-compatible", Some("http://models.example/v1")),
        ("openai-compatible", Some("http://192.168.1.20:8080/v1")),
        ("openai-compatible", Some("http://0.0.0.0:8080/v1")),
        (
            "openai-compatible",
            Some("http://127.0.0.1.example.com:8080/v1"),
        ),
        (
            "openai-compatible",
            Some("https://127.0.0.1@models.example/v1"),
        ),
        ("ollama", Some("https://ollama.example")),
        ("ollama", Some("http://10.0.0.5:11434")),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("off-{n}");
        entries += &format!("  - id: {id}\n    provider: {provider}\n");
        if let Some(url) = url {
            entries += &format!("    base_url: {url}\n");
        }
        ids.push(id);
    }
    unconfirmed(&env, &entries);
    // A confirmed one, moved off this Mac by hand.
    let moved = env.text().replace(LOOP, "https://models.example/v1");
    std::fs::write(env.places.user.accounts_file(), moved).unwrap();
    ids.push(LLAMA.id.into());
    let servers = Servers::that("", a_list(r#"{"data":[{"id":"m"}]}"#));
    let desk = env.desk_asking(None, servers.clone());
    env.calls();

    for id in ids {
        let refused = desk.card_health(id.clone()).await.expect_err(&id);
        assert!(refused.kind == AccountRefusalKind::Invalid, "{id}");
        assert!(refused.words.contains("on this Mac"), "{}", refused.words);
        assert!(refused.words.contains("nothing was sent"), "{id}");
        assert!(!refused.words.contains("example"), "{}", refused.words);
    }

    assert!(servers.asked().is_empty(), "nobody was contacted");
    assert!(env.egress.requests().is_empty());
    assert!(env.checks.lock().unwrap().is_empty(), "no client is built");
    assert!(env.calls().is_empty(), "no Keychain call");
}

/// NOT_ASKED: an Account no person has confirmed, one whose removal did not
/// finish and one whose file was edited by hand keep the list's card.
#[tokio::test]
async fn an_account_that_is_not_in_order_keeps_its_card_unasked() {
    type Make = fn(&Env);
    let cases: [(&str, &str, Make); 3] = [
        ("mine", "not-confirmed", |env| {
            unconfirmed(
                env,
                "  - id: mine\n    provider: openai-compatible\n    base_url: http://127.0.0.1:9191/v1\n",
            );
        }),
        ("llama", "unfinished", |env| {
            started_by_the_cli(env, "llama")
        }),
        ("llama", "unknown", |env| {
            let moved = env.text().replace(LOOP, "http://127.0.0.1:8181/v1");
            std::fs::write(env.places.user.accounts_file(), moved).unwrap();
        }),
    ];
    for (id, state, make) in cases {
        let env = keyless_env().await;
        make(&env);
        let servers = Servers::that("127.0.0.1", a_list(r#"{"data":[{"id":"m"}]}"#));
        let desk = env.desk_asking(None, servers.clone());
        let listed = card(&cards(&desk).await, id).clone();
        assert_eq!(listed.state, state, "{:?}", listed.words);
        env.calls();

        assert_eq!(health(&desk, id).await, listed);

        assert!(servers.asked().is_empty(), "{state}: nothing was sent");
        assert!(env.calls().is_empty(), "{state}: no Keychain call");
    }
}

/// GONE: an id nobody has, one the file has lost, and the two local servers
/// this Mac's file never holds.
#[tokio::test]
async fn an_id_the_file_does_not_hold_is_not_found_and_not_asked() {
    let env = env();
    env.cloud().await;
    let without = env.text();
    env.add(|| compatible(LLAMA.id, LOOP, true), no_key(false))
        .await
        .unwrap();
    edited_by_hand(&env, &without);
    let servers = Arc::new(Servers::default());
    let desk = env.desk_asking(None, servers.clone());
    env.calls();
    for id in ["nobody", LLAMA.id, "local-lmstudio", "local-ollama", ""] {
        let refused = desk.card_health(id.into()).await.expect_err(id);
        assert!(refused.kind == AccountRefusalKind::NotFound, "{id}");
        assert!(!refused.words.is_empty(), "{id}");
    }
    assert!(servers.asked().is_empty() && env.egress.requests().is_empty());
    assert!(env.calls().is_empty(), "no Keychain call");
}

// --------------------------------------------------------------- KEY_REVOKED

/// Journals one call of `account` as the engine does: settled with the
/// words of a refusal, or served.
fn journal_call(store: &Store, account: &str, refused_with: Option<u16>) {
    let exec = |cmd| {
        let engine = Actor::System {
            component: "engine".into(),
        };
        store.writer().exec(engine, cmd).unwrap();
    };
    let run = new_id();
    exec(WriteCommand::CreateRun {
        run_id: run.clone(),
        // One of its own per call: a workflow has one active run (AD-19).
        workflow: format!("flow-{run}"),
        origin: "manual".into(),
        steps: vec!["a".into()],
        config_hash: Some("0a".repeat(32)),
        accounts_sha256: None,
        destinations: Vec::new(),
        branches: vec![],
        hand_offs: vec![],
    });
    let step = store.reader().unwrap().steps(&run).unwrap().remove(0).id;
    exec(WriteCommand::StartAttempt {
        step_run_id: step.clone(),
        inputs: vec![],
        taint: Taint::Clean,
        prompt: vec![],
        writes: AttemptWrites {
            seat: "alpha".into(),
            table: None,
            document: None,
        },
        started_at: am_store::now(),
    });
    let call = new_id();
    exec(WriteCommand::ReserveCall {
        step_run_id: step,
        call_id: call.clone(),
        call_seq: 1,
        price: CallPrice::local(),
        rate: Rate {
            currency: "EUR".into(),
            company_micro_per_usd: None,
            snapshot: "none".into(),
            prices_updated: None,
        },
        counted_input_tokens: 10,
        max_output_tokens: 256,
        week: "2026-12-21".into(),
        team: "core".into(),
        taint: Taint::Clean,
        purpose: CallPurpose::Turn,
        prompt: vec![],
        account: account.into(),
        model: "example-large".into(),
        turn: 1,
        try_kind: TryKind::First,
        window: None,
        caps: am_store::CallCaps::none("2026-12".to_string()),
    });
    exec(WriteCommand::SettleCall {
        call_id: call,
        usage: refused_with.is_none().then_some(Usage {
            input_tokens: 10,
            output_tokens: 2,
        }),
        left: refused_with.map(|status| Left {
            reason: LeftReason::Error,
            words: format!("Cloud failed (HTTP {status}); no fallback is left."),
        }),
        reply: None,
    });
    // The journal's times have milliseconds.
    std::thread::sleep(Duration::from_millis(5));
}

/// KEY_REVOKED: the Account's latest call in the open project answered 401
/// after it was last confirmed. Read from the journal alone. A later
/// answer, another status, another Account's 401 or one from before the
/// Account was confirmed is not it; and no project means nothing to read.
#[tokio::test]
async fn a_401_in_the_journal_turns_the_card_red_without_a_call() {
    let env = env();
    let root = env.project("p", &[("alpha.md", seat("Alpha", "local-lmstudio"))]);
    let open = env.open(&root);
    journal_call(&open.store, "cloud", Some(401));
    env.cloud().await;
    std::thread::sleep(Duration::from_millis(5));
    let desk = env.desk_in(Some(reads(&root, &open)));
    let state = |all: &AccountsDto| card(all, "cloud").state.clone();

    assert_eq!(
        state(&cards(&desk).await),
        "ready",
        "before it was confirmed"
    );
    journal_call(&open.store, "other", Some(401));
    assert_eq!(state(&cards(&desk).await), "ready", "another Account's");
    for status in [403, 429, 500] {
        journal_call(&open.store, "cloud", Some(status));
        assert_eq!(state(&cards(&desk).await), "ready", "{status}");
    }

    journal_call(&open.store, "cloud", Some(401));
    let all = cards(&desk).await;
    let c = card(&all, "cloud");
    assert_eq!(c.state, "key-refused");
    assert_eq!(c.words.as_deref(), Some(REVOKED));
    assert!(
        !env.egress
            .requests()
            .iter()
            .any(|r| r.url.contains("anthropic")),
        "no call is made for it"
    );
    assert!(env.check.requests().is_empty());
    let nowhere = cards(&env.desk()).await;
    assert_eq!(state(&nowhere), "ready", "with no project open");

    journal_call(&open.store, "cloud", None);
    assert_eq!(
        state(&cards(&desk).await),
        "ready",
        "a later call was served"
    );
}

// -------------------------------------------- change or confirm (story 5.5b)

fn change_to(id: &str, provider: Option<&str>, url: Option<&str>, no_key: bool) -> ChangeAsk {
    ChangeAsk {
        id: id.into(),
        provider: provider.map(str::to_string),
        base_url: url.map(str::to_string),
        no_key,
    }
}

/// `cloud`, moved to OpenAI.
fn to_openai() -> ChangeAsk {
    change_to("cloud", Some("openai"), None, false)
}

/// Confirmed again at the destination it has (or was left moving to).
fn confirm(id: &str) -> ChangeAsk {
    change_to(id, None, None, false)
}

fn router() -> AddAsk {
    compatible("router", ROUTER, false)
}

fn router_moved() -> ChangeAsk {
    change_to("router", None, Some(MOVED), false)
}

/// Plans and commits a change, as the page does.
async fn change(
    desk: &Arc<dyn AccountsDesk>,
    ask: impl Fn() -> ChangeAsk,
    key: NewKey,
) -> Result<AccountDoneDto, String> {
    let planned = desk.plan_change(ask()).map_err(told)?;
    desk.change(person(), ask(), planned.binding, key)
        .await
        .map_err(told)
}

/// Every Keychain call but whether an entry exists.
fn touched(env: &Env) -> Vec<String> {
    let mut calls = env.calls();
    calls.retain(|c| !c.starts_with("exists:"));
    calls
}

/// `entry` put in the Accounts file by hand and taken in: listed, with no
/// confirmation. An Account must be in the file already.
fn unconfirmed(env: &Env, entry: &str) {
    edited_by_hand(env, &format!("{}{entry}", env.text()));
    env.calls();
}

const SPARE: &str = "  - id: spare\n    provider: anthropic\n    secret_ref: spare\n";

/// Address change: the old and the new side by side, what uses it and the
/// project that could not be checked (which refuses nothing); the key and
/// its state stay; `account_changed` with how it was confirmed; no Keychain
/// call and no request, before or after.
#[tokio::test]
async fn an_address_change_keeps_the_key_and_calls_nobody() {
    let env = env();
    env.add(router, unchecked(OTHER)).await.unwrap();
    let used = env.project("p", &[("alpha.md", seat("Alpha", "router"))]);
    let unreachable = away(&env, "away", false);
    let before = env.state();
    env.calls();
    let desk = env.desk();

    let planned = desk.plan_change(router_moved()).map_err(told).unwrap();

    assert!(matches!(planned.key, ChangeKey::Kept));
    assert!(planned.from.contains("openrouter.ai"), "{}", planned.from);
    assert!(planned.to.contains("models.example"), "{}", planned.to);
    assert!(
        planned.host_words.contains("models.example"),
        "{}",
        planned.host_words
    );
    let used = used.display().to_string();
    for part in [used.as_str(), "alpha.md", &unreachable, "not checked"] {
        assert!(
            planned.sentence.contains(part),
            "{part}: {}",
            planned.sentence
        );
    }
    assert_eq!(planned.binding.len(), 64);
    assert_eq!(env.state(), before, "planning writes nothing");
    assert!(env.calls().is_empty(), "and makes no Keychain call");

    let done = desk
        .change(person(), router_moved(), planned.binding, no_key(true))
        .await
        .map_err(told)
        .unwrap();

    assert_eq!(done.id, "router");
    assert!(env.calls().is_empty(), "no Keychain call");
    assert!(env.checks.lock().unwrap().is_empty(), "no check is made");
    assert!(env.check.requests().is_empty() && env.egress.requests().is_empty());
    assert_eq!(env.stored("router").as_deref(), Some(OTHER));
    assert!(env.text().contains(MOVED), "{}", env.text());
    assert!(env.text().contains("secret_ref: router"), "{}", env.text());
    assert_eq!(env.history(), before.1 + 1);
    let changed = env.notes("account_changed", "", "router");
    assert_eq!(changed.len(), 1, "{changed:?}");
    for part in [
        r#""confirmation":"typed_id_yes""#,
        r#""old_host":"openrouter.ai""#,
        r#""new_host":"models.example""#,
        r#""key":"stored""#,
    ] {
        assert!(changed[0].contains(part), "{part}: {}", changed[0]);
    }
    assert!(env.notes("account_removed", "", "router").is_empty());
    assert!(am_app::key_use::check(&env.places, "router").is_ok());
}

/// Provider change: the new key is checked at the new host alone; then the
/// old record ends, the entry is deleted and set (never read), and the file
/// and the new record commit with what the check answered.
#[tokio::test]
async fn a_provider_change_checks_the_new_key_at_the_new_host() {
    let env = env();
    env.cloud().await;
    env.check
        .respond("api.openai.com", FakeResponse::json(200, r#"{"data":[]}"#));
    let before = env.state();
    let desk = env.desk();

    let planned = desk.plan_change(to_openai()).map_err(told).unwrap();
    assert!(matches!(planned.key, ChangeKey::New));
    assert!(planned.from.contains("api.anthropic.com"));
    assert!(planned.to.contains("api.openai.com"));
    assert_eq!(env.state(), before);
    assert!(env.calls().is_empty(), "planning makes no Keychain call");
    assert!(env.check.requests().is_empty(), "and calls nobody");

    let done = desk
        .change(person(), to_openai(), planned.binding, checked(OTHER))
        .await
        .map_err(told)
        .unwrap();

    assert_eq!(done.key_check.as_deref(), Some("200"));
    no_canary("the answer", &done.words);
    let seen = env.check.requests();
    assert_eq!(seen.len(), 1, "one request");
    assert!(seen[0].method == HttpMethod::Get && seen[0].url.starts_with(OPENAI_MODELS));
    assert_eq!(touched(&env), ["delete:cloud", "set:cloud"]);
    assert_eq!(env.stored("cloud").as_deref(), Some(OTHER));
    assert_eq!(
        env.notes("account_removed", "provider_change", "cloud")
            .len(),
        1
    );
    assert_eq!(env.notes("account_key_set", "", "cloud").len(), 1);
    let added = env.notes("account_added", "", "cloud");
    assert_eq!(added.len(), 2, "{added:?}");
    for part in [
        r#""provider":"openai""#,
        r#""host":"api.openai.com""#,
        r#""confirmation":"typed_id_yes_new_key""#,
        r#""key_check":"200""#,
    ] {
        assert!(added[1].contains(part), "{part}: {}", added[1]);
    }
    no_canary("the audit", &env.audit());
    no_canary("the file", &env.text());
    let read = env.checks.lock().unwrap()[0].secrets.get("cloud").unwrap();
    assert!(read.is_some(), "the check reads the typed key from memory");
    let all = cards(&env.desk()).await;
    assert_eq!(card(&all, "cloud").host, "api.openai.com");
    assert_eq!(card(&all, "cloud").state, "ready");
}

/// Provider change refused by the new host: nothing is written, the old key
/// and record stay and still work, the echo is not shown, and the check
/// cannot be skipped afterwards.
#[tokio::test]
async fn a_new_key_the_new_provider_refuses_changes_nothing() {
    for status in [401, 403] {
        let env = env();
        env.cloud().await;
        let echo = format!(r#"{{"error":{{"message":"wrong key {OTHER}"}}}}"#);
        env.check
            .respond("api.openai.com", FakeResponse::json(status, &echo));
        let before = env.state();
        let desk = env.desk();

        let planned = desk.plan_change(to_openai()).map_err(told).unwrap();
        let refused = desk
            .change(person(), to_openai(), planned.binding, checked(OTHER))
            .await
            .expect_err("refused");
        assert!(
            refused.kind == AccountRefusalKind::KeyRefused,
            "{refused:?}"
        );
        no_canary("the refusal", &told(refused));
        let skipped = change(&desk, to_openai, unchecked(OTHER)).await;
        no_canary("the second refusal", &skipped.expect_err("not skipped now"));

        assert_eq!(env.state(), before, "{status}");
        assert!(touched(&env).is_empty(), "{status}: no Keychain call");
        assert_eq!(env.stored("cloud").as_deref(), Some(KEY));
        assert!(am_app::key_use::check(&env.places, "cloud").is_ok());
        assert_eq!(env.check.requests().len(), 1);
    }
}

/// Other check failure: 500 or no answer proves nothing, so the change is
/// saved and says so; a check skipped beforehand sends nothing.
#[tokio::test]
async fn a_check_that_proves_nothing_still_changes_the_account() {
    for (status, recorded) in [(Some(500), "500"), (None, "no_answer")] {
        let env = env();
        env.cloud().await;
        if let Some(status) = status {
            env.check.respond(
                "api.openai.com",
                FakeResponse::json(status, r#"{"error":{"message":"canary body"}}"#),
            );
        }
        let done = change(&env.desk(), to_openai, checked(OTHER))
            .await
            .unwrap();
        assert!(done.words.contains(UNPROVEN), "{}", done.words);
        assert!(!done.words.contains("canary body"), "{}", done.words);
        assert_eq!(done.key_check.as_deref(), Some(recorded));
        assert_eq!(env.stored("cloud").as_deref(), Some(OTHER));
        let added = env.notes("account_added", "", "cloud");
        assert!(added[1].contains(&format!(r#""key_check":"{recorded}""#)));
    }

    let env = env();
    env.cloud().await;
    let done = change(&env.desk(), to_openai, unchecked(OTHER))
        .await
        .unwrap();
    assert_eq!(done.key_check.as_deref(), Some("skipped"));
    assert!(env.checks.lock().unwrap().is_empty(), "no client is built");
}

/// First confirmation: the card says it is not confirmed and offers
/// Confirm…, nothing reads its key, Replace key refuses naming Confirm…,
/// and confirming takes a new key.
#[tokio::test]
async fn a_first_confirmation_is_offered_and_takes_a_new_key() {
    let env = env();
    env.add(|| compatible("llama", LOOP, true), no_key(false))
        .await
        .unwrap();
    env.hold("spare", EARLIER);
    unconfirmed(&env, SPARE);
    let before = env.state();

    let all = cards(&env.desk()).await;
    let c = card(&all, "spare");
    assert_eq!(c.state, "not-confirmed");
    assert_eq!(c.action.as_deref(), Some(CONFIRM));
    assert!(!c.can_change, "it is confirmed first");
    assert!(!touched(&env).iter().any(|c| c == "get:spare"));
    assert!(am_app::key_use::check(&env.places, "spare").is_err());
    let refused = env
        .desk()
        .plan_replace(am_server::ReplaceAsk { id: "spare".into() })
        .err()
        .expect("nothing was confirmed");
    let words = told(refused);
    assert!(words.contains(CONFIRM), "{words}");
    assert!(!words.contains("agentic accounts"), "{words}");
    assert_eq!(env.state(), before);
    env.calls();

    env.check
        .respond(ANTHROPIC_MODELS, FakeResponse::json(200, r#"{"data":[]}"#));
    let desk = env.desk();
    let planned = desk.plan_change(confirm("spare")).map_err(told).unwrap();
    assert!(matches!(planned.key, ChangeKey::New));
    assert!(planned.to.contains("api.anthropic.com"), "{}", planned.to);
    // A key is asked for: with none, nothing is confirmed.
    let refused = desk
        .change(
            person(),
            confirm("spare"),
            planned.binding.clone(),
            no_key(true),
        )
        .await;
    assert!(refused.is_err());
    assert_eq!(env.state(), before);
    desk.change(person(), confirm("spare"), planned.binding, checked(KEY))
        .await
        .map_err(told)
        .unwrap();

    assert_eq!(touched(&env), ["delete:spare", "set:spare"]);
    assert_eq!(env.stored("spare").as_deref(), Some(KEY));
    let all = cards(&env.desk()).await;
    let c = card(&all, "spare");
    assert_eq!((c.state.as_str(), c.can_change), ("ready", true));
}

/// Keyless loopback confirmation: no key is asked, no Keychain call and no
/// request is made; for an endpoint off this Mac it is refused.
#[tokio::test]
async fn a_server_on_this_mac_is_confirmed_with_no_key() {
    let env = env();
    env.cloud().await;
    unconfirmed(
        &env,
        &format!("{SPARE}  - id: mine\n    provider: openai-compatible\n    base_url: {LOOP}\n"),
    );
    let before = env.state();
    let mine = || change_to("mine", None, None, true);

    for ask in [
        change_to("spare", None, None, true),
        change_to("mine", Some("openai-compatible"), Some(MOVED), true),
        change_to("cloud", Some("openai-compatible"), Some(MOVED), true),
    ] {
        assert!(env.desk().plan_change(ask).is_err(), "not on this Mac");
    }
    assert_eq!(env.state(), before);

    let desk = env.desk();
    let planned = desk.plan_change(mine()).map_err(told).unwrap();
    assert!(matches!(planned.key, ChangeKey::None));
    desk.change(person(), mine(), planned.binding, no_key(true))
        .await
        .map_err(told)
        .unwrap();

    assert!(env.calls().is_empty(), "no Keychain call");
    assert!(env.checks.lock().unwrap().is_empty());
    assert!(env.egress.requests().is_empty(), "no request");
    let added = env.notes("account_added", "", "mine");
    assert_eq!(added.len(), 1, "{added:?}");
    assert!(added[0].contains(r#""key":"none""#), "{}", added[0]);
    assert!(am_app::key_use::check(&env.places, "mine").is_ok());
}

/// Interrupted change: cut after the old record ended and the key was
/// deleted. The card says it did not finish, no key is used, and doing it
/// again, naming no destination, finishes at the one it was going to.
#[tokio::test]
async fn an_interrupted_change_says_so_and_finishes_where_it_was_going() {
    let env = env();
    env.cloud().await;
    let desk = env.desk();
    let planned = desk.plan_change(to_openai()).map_err(told).unwrap();
    *env.secrets.die_after_delete.lock().unwrap() = true;
    let cut = tokio::spawn(desk.change(person(), to_openai(), planned.binding, unchecked(OTHER)));
    assert!(!matches!(cut.await, Ok(Ok(_))), "it was cut");
    assert_eq!(env.stored("cloud"), None);
    env.calls();

    let all = cards(&env.desk()).await;
    let c = card(&all, "cloud");
    assert_eq!(c.state, "not-confirmed");
    assert_eq!(c.action.as_deref(), Some(CONFIRM));
    let words = c.words.as_deref().unwrap_or_default().to_lowercase();
    assert!(
        words.contains("unfinished") || words.contains("did not finish"),
        "{words}"
    );
    assert!(am_app::key_use::check(&env.places, "cloud").is_err());

    let desk = env.desk();
    let planned = desk.plan_change(confirm("cloud")).map_err(told).unwrap();
    assert!(planned.to.contains("api.openai.com"), "{}", planned.to);
    assert!(matches!(planned.key, ChangeKey::New));
    desk.change(
        person(),
        confirm("cloud"),
        planned.binding,
        unchecked(OTHER),
    )
    .await
    .map_err(told)
    .unwrap();
    let calls = env.calls();
    assert!(!calls.iter().any(|c| c.starts_with("get:")), "{calls:?}");
    let all = cards(&env.desk()).await;
    let c = card(&all, "cloud");
    assert_eq!(
        (c.state.as_str(), c.host.as_str()),
        ("ready", "api.openai.com")
    );
    assert_eq!(env.stored("cloud").as_deref(), Some(OTHER));
}

/// Review round 1: another Account's write was cut before its History entry
/// was recorded. An Account whose live record names what the file holds is
/// not asked to confirm again (that always answers "already confirmed"): its
/// card says why no key is used and offers Change…, which settles the write.
/// The Account the write was about has no such record and gets Confirm….
#[tokio::test]
async fn a_cut_write_of_another_account_leaves_a_confirmed_one_its_change() {
    let elsewhere = "http://127.0.0.1:8181/v1";
    for id in ["cloud", "llama"] {
        let env = env();
        env.cloud().await;
        env.add(|| compatible("llama", LOOP, true), no_key(false))
            .await
            .unwrap();
        let olla = || AddAsk {
            provider: "ollama".into(),
            ..compatible("olla", "http://127.0.0.1:11500", false)
        };
        env.add(olla, no_key(false)).await.unwrap();
        let dir = env.places.user.dir();
        am_app::runtime::testing::fail_writer_at(dir, Some(am_config::FailPoint::AfterRename));
        let cut = env.add(router, unchecked(EARLIER)).await;
        am_app::runtime::testing::fail_writer_at(dir, None);
        assert!(cut.is_err() && env.has("router"), "cut after the file");

        let all = cards(&env.desk()).await;
        for (id, action) in [("cloud", Some("Replace key…")), ("llama", None)] {
            let c = card(&all, id);
            assert_eq!((c.state.as_str(), c.can_change), ("unknown", true), "{id}");
            assert_eq!(c.action.as_deref(), action, "{id}");
            let words = c.words.as_deref().unwrap_or_default();
            assert!(words.contains("was interrupted"), "{id}: {words}");
        }
        let c = card(&all, "olla");
        assert_eq!((c.state.as_str(), c.can_change), ("unknown", false));
        let c = card(&all, "router");
        assert_eq!(c.state, "not-confirmed");
        assert_eq!(c.action.as_deref(), Some(CONFIRM));
        assert!(env.desk().plan_change(confirm(id)).is_err(), "nothing to");

        if id == "cloud" {
            change(&env.desk(), to_openai, unchecked(OTHER)).await
        } else {
            let moved = || change_to("llama", None, Some(elsewhere), false);
            change(&env.desk(), moved, no_key(false)).await
        }
        .unwrap();

        let all = cards(&env.desk()).await;
        // Story 5.24: a keyless server is not Ready before it is asked.
        for (id, state) in [("cloud", "ready"), ("llama", "checking")] {
            let c = card(&all, id);
            assert_eq!((c.state.as_str(), &c.words), (state, &None), "{id}");
        }
    }
}

/// Changed since shown: the file, what uses the Account, its record or the
/// request differ: "start again", nothing written, no key sent or stored.
#[tokio::test]
async fn a_change_planned_on_an_older_state_is_refused() {
    for what in ["file", "uses", "record", "request", "never planned"] {
        let env = env();
        env.cloud().await;
        let mut ask = to_openai();
        let mut binding = env
            .desk()
            .plan_change(to_openai())
            .map_err(told)
            .unwrap()
            .binding;
        match what {
            "file" => {
                env.add(router, unchecked(EARLIER)).await.unwrap();
            }
            "uses" => {
                env.project("p", &[("alpha.md", seat("Alpha", "cloud"))]);
            }
            "record" => {
                let ask = || am_server::ReplaceAsk { id: "cloud".into() };
                let desk = env.desk();
                let planned = desk.plan_replace(ask()).map_err(told).unwrap();
                desk.replace_key(person(), ask(), planned.binding, unchecked(EARLIER))
                    .await
                    .map_err(told)
                    .unwrap();
            }
            "request" => {
                ask = change_to("cloud", Some("openai-compatible"), Some(MOVED), false);
            }
            _ => binding = "0".repeat(64),
        }
        let before = env.state();
        let held = env.stored("cloud");
        env.calls();

        let refused = env
            .desk()
            .change(person(), ask, binding, checked(OTHER))
            .await
            .expect_err(what);

        assert!(
            refused.kind == AccountRefusalKind::Changed,
            "{what}: {refused:?}"
        );
        let words = told(refused);
        assert!(words.contains("again"), "{what}: {words}");
        no_canary("the refusal", &words);
        assert_eq!(env.state(), before, "{what}");
        assert_eq!(env.stored("cloud"), held, "{what}");
        assert!(touched(&env).is_empty(), "{what}: no Keychain call");
        assert!(env.check.requests().is_empty(), "{what}: no key was sent");
    }
}

/// Only a person changes, confirms or migrates: no engine and no Assistant.
#[tokio::test]
async fn only_a_person_changes_or_migrates() {
    let env = env();
    env.add(router, unchecked(EARLIER)).await.unwrap();
    let root = old_project(&env, "p", OLD);
    let open = env.open(&root);
    let desk = env.desk_in(Some(reads(&root, &open)));
    let before = env.state();
    env.calls();
    for by in [
        Actor::System {
            component: "engine".into(),
        },
        Actor::Assistant {
            proposal: uuid::Uuid::now_v7(),
        },
    ] {
        let planned = desk.plan_change(router_moved()).map_err(told).unwrap();
        let refused = desk
            .change(by.clone(), router_moved(), planned.binding, no_key(true))
            .await
            .expect_err("refused");
        assert!(refused.words.starts_with("Only a person"), "{refused:?}");
        let planned = desk.plan_migrate(plain()).map_err(told).unwrap();
        let refused = desk
            .migrate(by, plain(), planned.binding)
            .expect_err("refused");
        assert!(refused.words.starts_with("Only a person"), "{refused:?}");
    }
    assert!(env.calls().is_empty(), "no Keychain call");
    assert_eq!(env.state(), before);
    assert!(root.join(LEGACY_FILE).exists());
}

/// What the page needs to offer Change…: a confirmed model Account has it,
/// with the address it holds; a local server's card never does.
#[tokio::test]
async fn the_card_says_what_can_be_changed_and_its_address() {
    let env = env();
    env.cloud().await;
    env.add(router, unchecked(EARLIER)).await.unwrap();
    let all = cards(&env.desk()).await;
    for (id, can_change, url) in [
        ("cloud", true, None),
        ("router", true, Some(ROUTER)),
        ("local-lmstudio", false, None),
        ("local-ollama", false, None),
    ] {
        let c = card(&all, id);
        assert_eq!(c.can_change, can_change, "{id}");
        if can_change {
            assert_eq!(c.base_url.as_deref(), url, "{id}");
        }
    }
    assert!(all.migrate.is_none(), "no project is open");
}

/// Neither an enabled MCP server nor a Source that renders pages, in the
/// open project or another, refuses a change on the card.
#[tokio::test]
async fn an_mcp_server_or_a_rendering_source_refuses_no_change() {
    let env = env();
    env.add(router, unchecked(EARLIER)).await.unwrap();
    let mut roots = Vec::new();
    for name in ["here", "there"] {
        let root = env.project(name, &[("alpha.md", seat("Alpha", "router"))]);
        std::fs::create_dir_all(root.join("sources")).unwrap();
        std::fs::write(
            root.join("sources/site.yaml"),
            "schema_version: 1\ntype: http-reader\nowner_seat: alpha\nrender: true\n",
        )
        .unwrap();
        std::fs::write(
            root.join("tools.yaml"),
            "schema_version: 2\nmcp_servers:\n  - id: notes\n    transport: stdio\n    command: example-notes-server\n    version: 1.0.0\n    network: none\n    tools:\n      - name: list_notes\n        class: read\n",
        )
        .unwrap();
        roots.push(root);
    }
    let root = roots[0].clone();
    let open = env.open(&root);
    let desk = env.desk_in(Some(reads(&root, &open)));
    change(&desk, router_moved, no_key(true)).await.unwrap();
    assert!(env.text().contains(MOVED));
}

// ---------------------------------- what is on this Mac (DR-400, story 5.5b)

/// Of the listed Accounts, only a confirmed one with no key at an address of
/// this Mac is on it; a file that cannot be read gives none.
#[tokio::test]
async fn only_a_confirmed_keyless_server_counts_as_on_this_mac() {
    let env = env();
    assert!(am_app::key_use::local_accounts(&env.places).is_empty());
    env.cloud().await;
    env.add(router, unchecked(EARLIER)).await.unwrap();
    env.add(|| compatible("llama", LOOP, true), no_key(false))
        .await
        .unwrap();
    let keyed = || compatible("keyed", "http://127.0.0.1:9090/v1", false);
    env.add(keyed, unchecked(EARLIER)).await.unwrap();
    unconfirmed(
        &env,
        "  - id: mine\n    provider: openai-compatible\n    base_url: http://127.0.0.1:9191/v1\n",
    );

    let on_this_mac = am_app::key_use::local_accounts(&env.places);
    assert_eq!(on_this_mac.iter().collect::<Vec<_>>(), ["llama"]);
    assert!(env.calls().is_empty(), "no Keychain call");

    // Its address edited by hand: what was confirmed is another one.
    let text = env.text();
    std::fs::write(
        env.places.user.accounts_file(),
        text.replace(LOOP, "http://127.0.0.1:8181/v1"),
    )
    .unwrap();
    assert!(am_app::key_use::local_accounts(&env.places).is_empty());
    std::fs::write(env.places.user.accounts_file(), "accounts: [").unwrap();
    assert!(am_app::key_use::local_accounts(&env.places).is_empty());
}

// ------------------------------------------- migrate, project open (5.5b)

/// An old project file with one Account, which no record confirms.
const OLD: &str = "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    name: Old one\n    secret_ref: cloud\n";
/// The same id somewhere else.
const OLD_ELSEWHERE: &str = "schema_version: 2\naccounts:\n  - id: cloud\n    provider: openai-compatible\n    base_url: https://old-host.example/v1\n    secret_ref: cloud\n";

/// A project that still holds `old` and whose seat names `cloud`.
fn old_project(env: &Env, name: &str, old: &str) -> PathBuf {
    let root = env.dir.path().join("projects").join(name);
    std::fs::create_dir_all(root.join("models")).unwrap();
    std::fs::write(root.join(LEGACY_FILE), old).unwrap();
    env.project(name, &[("alpha.md", seat("Alpha", "cloud"))])
}

fn plain() -> MigrateAsk {
    MigrateAsk {
        renames: Vec::new(),
        rollback: false,
    }
}

fn rollback() -> MigrateAsk {
    MigrateAsk {
        renames: Vec::new(),
        rollback: true,
    }
}

fn renamed(new: &str) -> MigrateAsk {
    MigrateAsk {
        renames: vec![("cloud".into(), new.into())],
        rollback: false,
    }
}

/// Plans and commits a migrate or a rollback, as the page does.
fn migrate(
    desk: &Arc<dyn AccountsDesk>,
    ask: impl Fn() -> MigrateAsk,
) -> Result<AccountDoneDto, String> {
    let planned = desk.plan_migrate(ask()).map_err(told)?;
    desk.migrate(person(), ask(), planned.binding).map_err(told)
}

/// The project's backups on this Mac, by name.
fn backups(env: &Env, open: &Opened) -> Vec<PathBuf> {
    let dir = env.places.user.accounts_migrate_backups(&open.project_id);
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
    out.sort();
    out
}

/// Migrate with the project open, then the way back: the card offers it, the
/// first call shows every entry and writes nothing, the second moves them
/// over the store serve holds, backs the file up, removes it and has the
/// project looked at again; the file comes back byte for byte. No Keychain
/// call anywhere.
#[tokio::test]
async fn the_open_projects_old_file_is_moved_and_put_back() {
    let env = env();
    env.add(router, unchecked(EARLIER)).await.unwrap();
    env.hold("cloud", KEY);
    let root = old_project(&env, "p", OLD);
    let open = env.open(&root);
    let looked = Arc::new(Mutex::new(0));
    let mut project = reads(&root, &open);
    let count = looked.clone();
    project.after_migrate = Arc::new(move || *count.lock().unwrap() += 1);
    let desk = env.desk_in(Some(project));
    let before = env.state();
    env.calls();

    let offer = cards(&desk).await.migrate.expect("it still has the file");
    assert!(!offer.rollback);
    assert!(offer.words.contains(LEGACY_FILE), "{}", offer.words);
    let planned = desk.plan_migrate(plain()).map_err(told).unwrap();
    assert_eq!(planned.typed, ["cloud"]);
    assert_eq!(planned.entries.len(), 1);
    let entry = &planned.entries[0];
    assert_eq!((entry.id.as_str(), &entry.new_id), ("cloud", &None));
    assert_eq!(entry.outcome, "unconfirmed");
    assert!(entry.destination.contains("api.anthropic.com"), "{entry:?}");
    assert!(entry.words.contains(CONFIRM), "{}", entry.words);
    assert_eq!(env.state(), before, "planning writes nothing");
    assert!(root.join(LEGACY_FILE).exists() && backups(&env, &open).is_empty());

    desk.migrate(person(), plain(), planned.binding)
        .map_err(told)
        .unwrap();

    assert!(env.has("cloud") && env.has("router"));
    assert!(!root.join(LEGACY_FILE).exists());
    assert!(backups(&env, &open).len() >= 2, "the file and its manifest");
    assert_eq!(*looked.lock().unwrap(), 1, "the hold is checked again");
    assert_eq!(env.notes("account_listed", "", "cloud").len(), 1);
    assert!(env.notes("account_added", "", "cloud").is_empty());
    assert!(am_store::lock_is_held(&open.layout), "it stays open");
    let all = cards(&desk).await;
    assert_eq!(card(&all, "cloud").state, "not-confirmed");
    assert!(all.migrate.expect("the way back").rollback);
    let again = migrate(&desk, plain).unwrap_err();
    assert!(again.to_lowercase().contains("nothing to move"), "{again}");

    let planned = desk.plan_migrate(rollback()).map_err(told).unwrap();
    assert_eq!(planned.typed, ["rollback"]);
    assert!(!root.join(LEGACY_FILE).exists(), "only planned");
    desk.migrate(person(), rollback(), planned.binding)
        .map_err(told)
        .unwrap();

    assert_eq!(
        std::fs::read_to_string(root.join(LEGACY_FILE)).unwrap(),
        OLD
    );
    assert_eq!(*looked.lock().unwrap(), 2);
    assert!(!cards(&desk).await.migrate.expect("again").rollback);
    let calls = touched(&env);
    assert!(
        !calls.iter().any(|c| c.ends_with(":cloud")),
        "no key is touched: {calls:?}"
    );
    assert_eq!(env.stored("cloud").as_deref(), Some(KEY));
    assert!(env.check.requests().is_empty());
}

/// A crash between this Mac's list and the project's write: the file is
/// still there, and a second run finds the Account present and finishes.
#[tokio::test]
async fn a_second_migrate_finishes_one_that_was_cut() {
    let env = env();
    let root = old_project(&env, "p", OLD);
    let open = env.open(&root);
    let desk = env.desk_in(Some(reads(&root, &open)));
    let point = Some(am_config::FailPoint::BeforeRename);
    am_app::runtime::testing::fail_writer_at(&root, point);
    let cut = migrate(&desk, plain);
    am_app::runtime::testing::fail_writer_at(&root, None);
    assert!(cut.is_err());
    assert!(env.has("cloud") && root.join(LEGACY_FILE).exists());

    let planned = desk.plan_migrate(plain()).map_err(told).unwrap();
    assert_eq!(planned.entries[0].outcome, "present");
    assert!(planned.typed.is_empty(), "nothing new is added");
    desk.migrate(person(), plain(), planned.binding)
        .map_err(told)
        .unwrap();
    assert!(!root.join(LEGACY_FILE).exists());
    assert_eq!(env.notes("account_listed", "", "cloud").len(), 1);
    assert!(env.calls().is_empty(), "no Keychain call");
}

/// Review round 1 (AD-16): the outside-change banner looks past the old file,
/// which only Migrate settles. Alone it is no change to take in; another
/// file's edit beside it shows with its Reload, which lets Migrate go on; an
/// error in another file still reads as one. No line of the old file is shown.
#[tokio::test]
async fn the_banner_offers_reload_beside_the_old_file() {
    let env = env();
    env.cloud().await;
    let root = env.project("p", &[("alpha.md", seat("Alpha", "cloud"))]);
    let open = env.open(&root);
    let editor = am_app::config_edit::editor_on_this_mac(&env.places, &root, &open.store);
    let desk = env.desk_in(Some(reads(&root, &open)));
    // Migrate waits for a Reload only of a file the app has written.
    let sheet = editor.seat("alpha").unwrap().expect("a sheet");
    editor
        .edit(person(), "alpha", "goal", "Mine.", &sheet.sha256)
        .unwrap_or_else(|r| panic!("{}", r.words));
    let written = std::fs::read_to_string(root.join("seats/alpha.md")).unwrap();

    // The old file, put there since the editor was made.
    std::fs::create_dir_all(root.join("models")).unwrap();
    std::fs::write(root.join(LEGACY_FILE), format!("{OLD}# canary-of-old\n")).unwrap();
    let outside = editor.outside().unwrap();
    assert_eq!(outside.state, "clean", "{}", outside.words);
    assert!(outside.files.is_empty() && outside.diff.is_none() && outside.problems.is_empty());

    let alpha = root.join("seats/alpha.md");
    let edited = format!("{written}More.\n");
    std::fs::write(&alpha, edited.replace("name: Alpha", "name: [Alpha")).unwrap();
    let outside = editor.outside().unwrap();
    assert_eq!(outside.state, "invalid");
    assert!(!outside.problems.is_empty());
    for p in &outside.problems {
        assert_eq!(p.file, "seats/alpha.md", "{}", p.message);
    }

    std::fs::write(&alpha, edited).unwrap();
    let outside = editor.outside().unwrap();
    assert_eq!(outside.state, "changed", "{}", outside.words);
    assert_eq!(outside.files, ["seats/alpha.md"]);
    let diff = outside.diff.expect("the seat's lines").text;
    assert!(diff.contains("+More."), "{diff}");
    assert!(
        !diff.contains("canary") && !diff.contains("Old one"),
        "{diff}"
    );
    let waits = told(desk.plan_migrate(plain()).err().expect("it waits"));
    assert!(waits.contains("choose Reload"), "{waits}");

    let store = Arc::new(open.store.handle());
    let reloader = am_app::grant_hold::reloader(&env.places, &root, store, &open.project_id);
    let shown = reloader.check().unwrap_or_else(|r| panic!("{}", r.words));
    reloader
        .reload(person(), &shown.files_hash, &shown.widenings, &[])
        .unwrap_or_else(|r| panic!("{}", r.words));
    assert_eq!(editor.outside().unwrap().state, "clean", "taken in");
    migrate(&desk, plain).unwrap();
    assert!(!root.join(LEGACY_FILE).exists());
    assert_eq!(editor.outside().unwrap().state, "clean", "moved");
}

/// The Accounts file edited by hand shows beside the old file too.
#[tokio::test]
async fn the_banner_names_this_macs_accounts_file_beside_the_old_file() {
    let env = env();
    env.cloud().await;
    let root = old_project(&env, "p", OLD);
    let open = env.open(&root);
    let editor = am_app::config_edit::editor_on_this_mac(&env.places, &root, &open.store);
    let text = format!("{}# by hand\n", env.text());
    std::fs::write(env.places.user.accounts_file(), text).unwrap();

    let outside = editor.outside().unwrap();

    assert_eq!(outside.state, "changed", "{}", outside.words);
    assert_eq!(outside.files, ["accounts.yaml"]);
}

/// Review round 1 (AD-15): a migrate and a rollback write with the writer the
/// process holds, so a temp file of a seat save under way stays.
#[tokio::test]
async fn a_migrate_and_a_rollback_leave_a_save_under_way_alone() {
    let env = env();
    let root = old_project(&env, "p", OLD);
    let open = env.open(&root);
    let desk = env.desk_in(Some(reads(&root, &open)));
    let under_way = root.join("seats/.alpha.md.am-tmp");
    std::fs::write(&under_way, "half").unwrap();

    migrate(&desk, plain).unwrap();
    assert!(under_way.exists(), "after the migrate");
    std::fs::write(&under_way, "half").unwrap();
    migrate(&desk, rollback).unwrap();
    assert!(under_way.exists(), "after the rollback");
}

/// Review round 1: a move or a rollback that fails after it changed the
/// project's files has the project looked at again too, or the hold's notice
/// would stay as it was.
#[tokio::test]
async fn a_migrate_that_fails_after_its_write_still_has_the_hold_checked() {
    let env = env();
    let root = old_project(&env, "p", OLD);
    let open = env.open(&root);
    for ask in [plain, rollback] {
        let looked = Arc::new(Mutex::new(0));
        let mut project = reads(&root, &open);
        let count = looked.clone();
        project.after_migrate = Arc::new(move || *count.lock().unwrap() += 1);
        let desk = env.desk_in(Some(project));
        let there = root.join(LEGACY_FILE).exists();
        let point = Some(am_config::FailPoint::AfterRename);
        am_app::runtime::testing::fail_writer_at(&root, point);
        let cut = migrate(&desk, ask);
        am_app::runtime::testing::fail_writer_at(&root, None);
        assert!(cut.is_err(), "{:?}", cut.map(|d| d.words));
        assert_ne!(root.join(LEGACY_FILE).exists(), there, "it was written");
        assert_eq!(*looked.lock().unwrap(), 1, "there before: {there}");
    }
}

/// Review round 1 (AD-15): a rollback's token binds the backup and its
/// manifest, also a line of the manifest nothing else checks.
#[tokio::test]
async fn a_rollback_planned_on_another_manifest_is_refused() {
    let env = env();
    let root = old_project(&env, "p", OLD);
    let open = env.open(&root);
    let desk = env.desk_in(Some(reads(&root, &open)));
    migrate(&desk, plain).unwrap();
    let binding = desk.plan_migrate(rollback()).map_err(told).unwrap().binding;
    let manifest = backups(&env, &open)
        .into_iter()
        .find(|p| p.to_string_lossy().ends_with(".manifest.yaml"))
        .expect("a manifest");
    let text = std::fs::read_to_string(&manifest).unwrap();
    assert!(text.contains("created_at: 2"), "{text}");
    std::fs::write(&manifest, text.replace("created_at: 2", "created_at: 3")).unwrap();
    let before = env.state();

    let refused = desk
        .migrate(person(), rollback(), binding)
        .expect_err("the manifest changed");

    assert!(refused.kind == AccountRefusalKind::Changed, "{refused:?}");
    assert!(!root.join(LEGACY_FILE).exists(), "nothing is put back");
    assert_eq!(env.state(), before);
}

/// Id clash: this Mac has the id at another host. Nothing is written, both
/// destinations are given, a bad, reserved or used new id is refused, and a
/// good one moves the Account under it and renames it in the project.
#[tokio::test]
async fn a_clash_gives_both_destinations_and_takes_a_new_id() {
    let env = env();
    env.cloud().await;
    env.add(router, unchecked(EARLIER)).await.unwrap();
    let root = old_project(&env, "p", OLD_ELSEWHERE);
    let open = env.open(&root);
    let desk = env.desk_in(Some(reads(&root, &open)));
    let before = env.state();
    env.calls();

    let refused = desk.plan_migrate(plain()).err().expect("a clash");
    assert!(refused.kind == AccountRefusalKind::Clash, "{refused:?}");
    let details = refused.details.clone().expect("both destinations");
    let clashes = details["clashes"].as_array().expect("a list");
    assert_eq!(clashes.len(), 1, "{details}");
    assert_eq!(clashes[0]["id"], "cloud");
    let ours = clashes[0]["ours"].as_str().unwrap();
    let theirs = clashes[0]["theirs"].as_str().unwrap();
    assert!(ours.contains("api.anthropic.com"), "this Mac's: {ours}");
    assert!(theirs.contains("old-host.example"), "the file's: {theirs}");

    for bad in ["", "Not An Id", "local-ollama", "cloud", "router"] {
        let refused = desk.plan_migrate(renamed(bad));
        assert!(refused.is_err(), "{bad:?} is no new id");
    }
    assert_eq!(env.state(), before);
    assert!(root.join(LEGACY_FILE).exists());

    let planned = desk
        .plan_migrate(renamed("cloud-old"))
        .map_err(told)
        .unwrap();
    assert_eq!(planned.typed, ["cloud-old"]);
    assert_eq!(planned.entries[0].id, "cloud");
    assert_eq!(planned.entries[0].new_id.as_deref(), Some("cloud-old"));
    desk.migrate(person(), renamed("cloud-old"), planned.binding)
        .map_err(told)
        .unwrap();
    assert!(env.has("cloud") && env.has("cloud-old"));
    let alpha = std::fs::read_to_string(root.join("seats/alpha.md")).unwrap();
    assert!(alpha.contains("account: cloud-old"), "{alpha}");
    assert!(!root.join(LEGACY_FILE).exists());
    assert!(env.calls().is_empty(), "no Keychain call");
}

/// Changed since shown: this Mac's list, the old file, a file the rename
/// rewrites, the request or the backup: nothing written, "start again".
#[tokio::test]
async fn a_migrate_planned_on_an_older_state_is_refused() {
    for what in ["list", "old file", "renamed file", "request", "backup"] {
        let env = env();
        // A new id is only for a clash.
        let old = if what == "renamed file" {
            env.cloud().await;
            OLD_ELSEWHERE
        } else {
            OLD
        };
        let root = old_project(&env, "p", old);
        let open = env.open(&root);
        let desk = env.desk_in(Some(reads(&root, &open)));
        let asked = || match what {
            "backup" => rollback(),
            "renamed file" => renamed("cloud-old"),
            _ => plain(),
        };
        if what == "backup" {
            migrate(&desk, plain).unwrap();
        }
        let binding = desk.plan_migrate(asked()).map_err(told).unwrap().binding;
        let mut ask = asked();
        match what {
            "list" => {
                env.add(router, unchecked(EARLIER)).await.unwrap();
            }
            "old file" => {
                std::fs::write(root.join(LEGACY_FILE), format!("{OLD}# changed\n")).unwrap();
            }
            "renamed file" => {
                let more = format!("{}More.\n", seat("Alpha", "cloud"));
                std::fs::write(root.join("seats/alpha.md"), more).unwrap();
            }
            "request" => ask = renamed("cloud-old"),
            _ => {
                for file in backups(&env, &open) {
                    if file.extension().is_some_and(|e| e == "yaml") {
                        std::fs::write(file, format!("{OLD}# changed\n")).unwrap();
                    }
                }
            }
        }
        let before = env.state();
        let there = std::fs::read(root.join(LEGACY_FILE)).ok();
        env.calls();

        let refused = desk.migrate(person(), ask, binding).expect_err(what);

        let words = told(refused);
        // A backup that no longer fits its record is no backup.
        if what != "backup" {
            assert!(words.contains("again"), "{what}: {words}");
        }
        assert_eq!(env.state(), before, "{what}");
        assert_eq!(std::fs::read(root.join(LEGACY_FILE)).ok(), there, "{what}");
        assert!(env.calls().is_empty(), "{what}: no Keychain call");
    }
}

/// Rollback with the backup gone, or none ever made; and with no project
/// open there is nothing to move either way.
#[tokio::test]
async fn there_is_no_way_back_without_the_backup_and_none_without_a_project() {
    let env = env();
    let root = old_project(&env, "p", OLD);
    let open = env.open(&root);
    let desk = env.desk_in(Some(reads(&root, &open)));
    assert!(
        desk.plan_migrate(rollback()).is_err(),
        "the file is still there"
    );
    migrate(&desk, plain).unwrap();
    for file in backups(&env, &open) {
        std::fs::remove_file(file).unwrap();
    }
    assert!(desk.plan_migrate(rollback()).is_err(), "no backup");
    assert!(cards(&desk).await.migrate.is_none(), "so none is offered");
    assert!(!root.join(LEGACY_FILE).exists());

    let before = env.state();
    for ask in [plain(), rollback()] {
        assert!(env.desk().plan_migrate(ask).is_err(), "no project is open");
    }
    assert_eq!(env.state(), before);
}
