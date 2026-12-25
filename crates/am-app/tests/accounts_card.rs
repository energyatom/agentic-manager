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
    Actor, AuditNote, AuditSink, EgressClient, SecretError, SecretStore, SecretString, Taint, Usage,
};
use am_server::{
    AccountRefusal, AccountRefusalKind, AccountsDesk, AddAsk, AddPlanned, KeyStep, NewKey,
    RemoveAsk, RemovePlanned,
};
use am_store::user::{UserReader, UserStore};
use am_store::{
    AttemptWrites, CallPurpose, Left, LeftReason, Store, TryKind, WriteCommand, new_id,
};
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeResponse, FakeSecretStore};

const KEY: &str = "sk-ant-api03-c55aCard-0123456789abcdef-KEYA";
const EARLIER: &str = "sk-ant-api03-c55aEarlier-9876543210fedc-KEYB";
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
        let (egress, check, checks) =
            (self.egress.clone(), self.check.clone(), self.checks.clone());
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
                    check.clone() as Arc<dyn EgressClient>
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
    for key in [KEY, EARLIER] {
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
    let desk = env.desk_in(Some(ProjectReads {
        root,
        layout: open.layout.clone(),
    }));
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
    let desk = env.desk_in(Some(ProjectReads {
        root: root.clone(),
        layout: open.layout.clone(),
    }));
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
    let desk = env.desk_in(Some(ProjectReads {
        root,
        layout: open.layout.clone(),
    }));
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
