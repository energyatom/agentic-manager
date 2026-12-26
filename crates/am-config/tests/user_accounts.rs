//! Story 2.12 (am-config side; AD-15, AD-16, AD-17): Accounts belong to this
//! Mac. am-config owns the user Accounts file, `<app data dir>/accounts.yaml`:
//!
//! - `am_config::user_accounts::load(path)` is its only reader: findings
//!   (each with the file's path and line) and the `UserAccounts` list.
//!   Entries are `id`, `provider`, `name`, `base_url` and `secret_ref`,
//!   never a key; ids are kebab-case and unique, `local-lmstudio` and
//!   `local-ollama` are refused, and `secret_ref`, when present, must equal
//!   the id through the one predicate `am_config::key_ref` every key reader
//!   uses. Story 2.3's provider and `base_url` rules apply unchanged (the
//!   tests of those rules moved here from `validate.rs` and `anatomy.rs`).
//! - `ConfigWriter::for_user_accounts(<app data dir>, history)` writes only
//!   that one file, with the same atomic write, intent, History and
//!   `ConfigCreate` as a project file.
//! - A project names Accounts by id only. `LoadOptions::user_accounts`
//!   passes the user list: `None` checks an Account reference for form only;
//!   with a list, an id the list lacks is a Warning at each line naming it
//!   with the fix "add that Account on this Mac: `agentic accounts add
//!   <id>`"; a known id of the wrong kind stays an Error; the reserved ids
//!   always resolve.
//! - An old `models/accounts.yaml` in a project is an Error at that file,
//!   line 1, with the fix Migrate… on the Account card (story 5.5b); it is
//!   not parsed as Accounts, in project and template mode alike.
//! - Fixtures carry their Accounts in `fixtures/accounts/<variant>.yaml`;
//!   `fixtures/projects/legacy-accounts/` is the one old-format project.
//!
//! Tests read fixtures and temporary folders only, never the real app data
//! dir. Written before the module exists.
#![forbid(unsafe_code)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_config::{
    ConfigCreate, ConfigWriter, EditOp, Finding, KeyState, LEGACY_ACCOUNTS_FILE, LoadOptions,
    Severity, USER_ACCOUNTS_FILE, UserAccounts, WriteError, key_ref, key_state, load_in,
    user_accounts,
};
use am_domain::capability::AccountKind;
use am_domain::{Actor, ConfigHistory, HistoryKind};
use am_testkit::InMemoryConfigHistory;
use common::{accounts_fixture, copy_of, edit, errors, findings, findings_with, fixture, write};

/// Where an Account is changed, confirmed and migrated (story 5.5b).
const CARD: &str = "the Account card in Models & Costs";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// The findings of an Accounts file holding `text`, written to a temporary
/// app data dir.
fn user_findings(text: &str) -> Vec<Finding> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    std::fs::write(&path, text).unwrap();
    user_accounts::load(&path).findings
}

/// The one finding at `line` whose message contains `message`; its file is
/// the Accounts file loaded (whatever path it was loaded from).
fn at_line<'a>(found: &'a [Finding], file: &str, line: u32, message: &str) -> &'a Finding {
    found
        .iter()
        .find(|f| f.file.ends_with(file) && f.line == line && f.message.contains(message))
        .unwrap_or_else(|| panic!("no finding {file}:{line}: {message} in {found:#?}"))
}

fn user_errors(found: &[Finding]) -> Vec<&Finding> {
    found
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect()
}

fn ids(list: &UserAccounts) -> Vec<String> {
    list.ids()
}

const VALID: &str = "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    name: Cloud account\n    secret_ref: cloud\n";

// ---------------------------------------------------------- the user file

/// Templates (Accounts side): every Accounts fixture a valid fixture or the
/// sample template needs loads with no finding, and each Account's kind
/// follows its provider (moved from `anatomy.rs`).
#[test]
fn every_accounts_fixture_loads_clean_and_kinds_follow_the_provider() {
    for (variant, expect) in [
        ("sample", vec!["anthropic", "openai"]),
        ("valid", vec!["cloud"]),
        ("anatomy", vec!["finder", "crawly"]),
        ("sources", vec!["crawly", "finder", "local"]),
    ] {
        let loaded = user_accounts::load(&accounts_fixture(variant));
        assert!(
            loaded.findings.is_empty(),
            "{variant}: {:#?}",
            loaded.findings
        );
        assert_eq!(ids(&loaded.accounts), expect, "{variant}");
    }
    let anatomy = user_accounts::load(&accounts_fixture("anatomy")).accounts;
    assert_eq!(anatomy.get("finder").unwrap().kind, AccountKind::Search);
    assert_eq!(
        anatomy.get("crawly").unwrap().kind,
        AccountKind::CrawlService
    );
    let valid = user_accounts::load(&accounts_fixture("valid")).accounts;
    assert_eq!(valid.get("cloud").unwrap().kind, AccountKind::Model);
    assert!(valid.get("nope").is_none());
    let sources = user_accounts::load(&accounts_fixture("sources")).accounts;
    assert_eq!(
        sources.get("local").unwrap().base_url.as_deref(),
        Some("http://127.0.0.1:8888"),
        "searxng-remote on this Mac is a valid search Account (moved from sources.rs)"
    );
}

/// The broken fixtures' Account findings, gathered in
/// `fixtures/accounts/broken.yaml`: a secret-looking value (never echoed),
/// an unknown key, a remote plain-http `base_url`, a `secret_ref` naming
/// another entry, a reserved id, a missing provider and a duplicate id.
#[test]
fn the_broken_accounts_fixture_reports_each_error_at_its_line() {
    let loaded = user_accounts::load(&accounts_fixture("broken"));
    let found = &loaded.findings;
    let f = at_line(found, "broken.yaml", 6, "secret-looking value");
    assert_eq!(f.severity, Severity::Error);
    assert!(f.fix.contains("Keychain"), "{}", f.fix);
    assert!(f.fix.contains("Account"), "{}", f.fix);
    assert!(
        !format!("{found:?}").contains("abcdef0123456789"),
        "a finding never echoes the value"
    );
    // An unknown key is named by its line; its text is hidden (FU6).
    let f = at_line(found, "broken.yaml", 6, "unknown key");
    assert!(!f.message.contains("api_key"), "{}", f.message);
    let f = at_line(found, "broken.yaml", 9, "'base_url' must be an https URL");
    assert_eq!(f.severity, Severity::Error);
    let f = at_line(found, "broken.yaml", 13, "secret_ref");
    assert_eq!(f.severity, Severity::Error);
    // `secret_ref` is never quoted (follow-up review F5; coordinator
    // decision 2026-11-22): a key pasted there would be printed.
    assert!(
        !f.message.contains("someone-else") && !f.fix.contains("someone-else"),
        "{f:?}"
    );
    assert!(f.fix.contains("secret_ref: other"), "{f:?}");
    at_line(found, "broken.yaml", 14, "reserved");
    at_line(found, "broken.yaml", 16, "missing 'provider'");
    at_line(found, "broken.yaml", 17, "cloud");
    assert!(user_errors(found).len() >= 7, "{found:#?}");
    // Findings come sorted by line.
    let lines: Vec<u32> = found.iter().map(|f| f.line).collect();
    let mut sorted = lines.clone();
    sorted.sort_unstable();
    assert_eq!(lines, sorted);
}

/// `secret_ref` ≠ id: a validate error at the line, and `key_ref` (the one
/// predicate every key reader uses) gives no Keychain entry for it; with
/// `secret_ref` equal to the id it names the id's own entry.
#[test]
fn a_secret_ref_must_equal_the_id() {
    let found = user_findings(
        "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    secret_ref: other\n",
    );
    let f = at_line(&found, USER_ACCOUNTS_FILE, 5, "secret_ref");
    assert_eq!(f.severity, Severity::Error);
    assert!(f.fix.contains("secret_ref: cloud"), "{f:?}");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    std::fs::write(
        &path,
        "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    secret_ref: other\n  - id: fine\n    provider: anthropic\n    secret_ref: fine\n",
    )
    .unwrap();
    let list = user_accounts::load(&path).accounts;
    let bad = list.get("cloud").expect("still listed, with its error");
    assert_eq!(key_ref(bad), None, "never another entry's key");
    assert_eq!(key_ref(list.get("fine").unwrap()), Some("fine"));
}

/// Story 2.10 (AD-15 *Keyless loopback Account*, AD-17): `key_ref` names
/// the Keychain entry only when `secret_ref` names the Account's own id. An
/// entry with no `secret_ref` is keyless (from this story on, absence no
/// longer means the id's own entry), and one naming another entry has
/// none, as before. `key_state` reads the line's presence: `Stored` when
/// the entry has a `secret_ref`, `None` when it has none. Written before
/// the change.
#[test]
fn key_ref_names_the_id_only_when_secret_ref_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    std::fs::write(
        &path,
        "schema_version: 2\naccounts:\n  - id: keyed\n    provider: anthropic\n    secret_ref: keyed\n  - id: local\n    provider: openai-compatible\n    base_url: http://127.0.0.1:8080/v1\n  - id: elsewhere\n    provider: anthropic\n    secret_ref: other\n",
    )
    .unwrap();
    let list = user_accounts::load(&path).accounts;
    let (keyed, local, elsewhere) = (
        list.get("keyed").unwrap(),
        list.get("local").unwrap(),
        list.get("elsewhere").expect("listed, with its error"),
    );
    assert_eq!(key_ref(keyed), Some("keyed"));
    assert_eq!(key_ref(local), None, "no secret_ref: keyless, no entry");
    assert_eq!(key_ref(elsewhere), None, "never another entry's key");
    assert_eq!(key_state(keyed), KeyState::Stored);
    assert_eq!(key_state(local), KeyState::None);
    assert_eq!(
        key_state(elsewhere),
        KeyState::Stored,
        "the line is there; the loader refuses what it names"
    );
}

/// Story 2.10 (matrix row 25): a `secret_ref` naming another entry on a
/// keyed Account is a validate error whose fix is to write `secret_ref:
/// <id>`. It no longer offers "or remove the line": without the line the
/// Account would be keyless.
#[test]
fn the_secret_ref_fix_never_tells_a_keyed_account_to_drop_the_line() {
    let found = user_findings(
        "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    secret_ref: other\n",
    );
    let f = at_line(&found, USER_ACCOUNTS_FILE, 5, "secret_ref");
    assert_eq!(f.severity, Severity::Error);
    assert!(f.fix.contains("secret_ref: cloud"), "{f:?}");
    // DR-196: a keyless Account's way back is the card, not that line.
    assert!(
        f.fix.contains("keyless") && f.fix.contains(CARD) && f.fix.contains("cloud"),
        "{f:?}"
    );
    assert!(
        !f.fix.to_lowercase().contains("remove"),
        "the fix never says to remove the line: {f:?}"
    );
}

/// A missing file is an empty list with no finding: the first add on a Mac.
#[test]
fn a_missing_accounts_file_is_an_empty_list() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = user_accounts::load(&dir.path().join(USER_ACCOUNTS_FILE));
    assert!(loaded.findings.is_empty(), "{:#?}", loaded.findings);
    assert!(ids(&loaded.accounts).is_empty());
    assert_eq!(UserAccounts::default().ids(), Vec::<String>::new());
}

/// A file newer than this binary is refused in plain words (AD-7), and ids
/// are kebab-case.
#[test]
fn a_newer_file_and_a_bad_id_are_errors() {
    let found = user_findings("schema_version: 99\naccounts: []\n");
    let f = at_line(&found, USER_ACCOUNTS_FILE, 1, "99");
    assert_eq!(f.severity, Severity::Error);
    let found = user_findings(
        "schema_version: 2\naccounts:\n  - id: Bad_Id\n    provider: anthropic\n    secret_ref: Bad_Id\n",
    );
    // The id is named by its line and field, its value hidden (FU6: a value
    // in the user file is never repeated unless it is a valid id).
    let f = at_line(&found, USER_ACCOUNTS_FILE, 3, "'id'");
    assert_eq!(f.severity, Severity::Error);
    assert!(!format!("{f:?}").contains("Bad_Id"), "{f:?}");
}

/// Moved from `validate.rs`: an empty required value is reported like a
/// missing one.
#[test]
fn an_empty_provider_is_reported_like_a_missing_one() {
    let found = user_findings(&VALID.replace("provider: anthropic", "provider:"));
    at_line(&found, USER_ACCOUNTS_FILE, 3, "missing 'provider'");
}

/// Moved from `validate.rs`: the general `base_url` rule (every provider
/// but `openai-compatible`): https, or plain http only to this Mac, never
/// with a user name or password.
#[test]
fn plain_http_is_only_for_this_mac_and_never_with_userinfo() {
    let found = user_findings(&format!(
        "{VALID}  - id: tricky\n    provider: firecrawl\n    base_url: http://127.0.0.1:80@remote.example/\n\
         \x20 - id: lan\n    provider: firecrawl\n    base_url: http://192.168.1.5:8080/v1\n\
         \x20 - id: creds\n    provider: firecrawl\n    base_url: https://user:pw@example.org/v1\n\
         \x20 - id: box\n    provider: firecrawl\n    base_url: http://localhost:1234/v1\n\
         \x20 - id: loop\n    provider: firecrawl\n    base_url: http://127.0.0.1:1234/v1\n"
    ));
    for line in [9, 12, 15] {
        let f = at_line(&found, USER_ACCOUNTS_FILE, line, "https URL");
        assert!(
            f.message.contains("localhost") && f.fix.contains("localhost"),
            "{f:?}"
        );
    }
    assert_eq!(user_errors(&found).len(), 3, "{found:#?}");
}

/// Moved from `validate.rs`: one rule for an `openai-compatible` Account's
/// `base_url`, the one `agentic accounts add` applies.
#[test]
fn a_compatible_base_url_takes_only_the_two_accepted_forms() {
    let refused = [
        "http://localhost:1234/v1",
        "https://10.0.0.5/v1",
        "https://relay.example:8443/v1",
        "http://127.0.0.1/v1",
        "https://127.0.0.1:8080/v1",
        "http://192.168.1.5:8080/v1",
        "https://someone:hunter2canary@example.org/v1",
        "https://relay.example/v1?tier=a",
        "http://example.org/v1",
        "https://2130706433/v1",
    ];
    let accepted = ["https://relay.example/api/v1", "http://127.0.0.1:1234/v1"];
    let mut text = VALID.to_string();
    let first = text.lines().count() as u32 + 3;
    for (n, url) in refused.iter().chain(&accepted).enumerate() {
        text.push_str(&format!(
            "  - id: box{n}\n    provider: openai-compatible\n    base_url: {url}\n"
        ));
    }
    let found = user_findings(&text);
    for (n, url) in refused.iter().enumerate() {
        let f = at_line(&found, USER_ACCOUNTS_FILE, first + 3 * n as u32, "base_url");
        assert_eq!(f.severity, Severity::Error, "{url}: {f:?}");
        assert!(
            f.fix.contains("https://<host>") && f.fix.contains("http://127.0.0.1:<port>"),
            "{url}: the fix gives the two forms: {f:?}"
        );
        assert!(!f.fix.contains("localhost"), "{url}: {f:?}");
        assert!(
            !format!("{f:?}").contains("hunter2canary"),
            "{url}: a password is never repeated: {f:?}"
        );
    }
    assert_eq!(
        user_errors(&found).len(),
        refused.len(),
        "the two accepted forms are no error: {found:#?}"
    );
}

/// Review round 2 of PR 217 (L1, L4): a base URL's path is recorded and
/// shown, so only a plain path is accepted. A segment that looks like a key
/// or token (over 24 characters, or 16 or more mixing letters and digits),
/// a `.` or `..` segment, and any `%` escape or other character outside
/// letters, digits, `-`, `_` and `.` are refused, at the file's line, in
/// words that never repeat the path.
#[test]
fn a_compatible_base_url_path_that_could_hold_a_token_is_refused_unrepeated() {
    const CANARY: &str = "gwtok9f3a7c21b8e4d6058aa17";
    let refused = [
        format!("https://gw.example/{CANARY}/v1"),
        "https://gw.example/abcdefghijklmnopqrstuvwxyz/v1".to_string(),
        "https://gw.example/k7q2m9x4p8w1z5r3/v1".to_string(),
        "https://gw.example/tenantA/../tenantB/v1".to_string(),
        "https://gw.example/./v1".to_string(),
        "https://gw.example/tenantA/%2e%2e/v1".to_string(),
        "https://gw.example/tenantA/%2E%2E/v1".to_string(),
        "https://gw.example/tenantA%2ftenantB/v1".to_string(),
        "https://gw.example/tenant;A/v1".to_string(),
        "http://127.0.0.1:8080/../v1".to_string(),
    ];
    for url in &refused {
        let why = am_config::compatible_base_url(url).expect_err(url);
        assert!(!why.contains(CANARY), "{url}: never repeated: {why}");
        assert!(!why.contains("tenantB"), "{url}: never repeated: {why}");
        assert!(why.contains("path"), "{url}: names the path: {why}");
    }
    for url in [
        "https://gw.example/v1",
        "https://gw.example/openai/v1/",
        "https://gw.example/tenant_A/api-v2/chat.v1",
        "https://gw.example/chat-completions",
        "http://127.0.0.1:1234/v1",
        "https://gw.example",
    ] {
        am_config::compatible_base_url(url).unwrap_or_else(|e| panic!("{url}: {e}"));
    }

    let mut text = VALID.to_string();
    let first = text.lines().count() as u32 + 3;
    text.push_str(&format!(
        "  - id: gateway\n    provider: openai-compatible\n    base_url: https://gw.example/{CANARY}/v1\n    secret_ref: gateway\n"
    ));
    let found = user_findings(&text);
    let f = at_line(&found, USER_ACCOUNTS_FILE, first, "base_url");
    assert_eq!(f.severity, Severity::Error, "{f:?}");
    assert!(!format!("{f:?}").contains(CANARY), "{f:?}");
}

/// Story 4.43, review round 1 (L1): an `ollama` Account's `base_url` takes
/// only the form `agentic accounts add` accepts for it,
/// `http://127.0.0.1:<port>` with no path and neither reserved port; a
/// hand-written https, LAN, `localhost`, path or reserved-port entry is an
/// error whose fix gives that one form and never the https form.
#[test]
fn an_ollama_base_url_takes_only_a_port_on_this_mac_with_no_path() {
    let refused = [
        "https://ollama.example",
        "https://ollama.example/api",
        "http://192.168.1.20:11434",
        "http://localhost:11500",
        "http://127.0.0.1:11500/v1",
        "http://127.0.0.1:11434",
        "http://127.0.0.1:1234",
        "http://127.0.0.1",
        "http://127.0.0.1:11502//",
        "http://127.0.0.1:11503///",
    ];
    let accepted = ["http://127.0.0.1:11500", "http://127.0.0.1:11501/"];
    let mut text = VALID.to_string();
    let first = text.lines().count() as u32 + 3;
    for (n, url) in refused.iter().chain(&accepted).enumerate() {
        text.push_str(&format!(
            "  - id: olla{n}\n    provider: ollama\n    base_url: {url}\n"
        ));
    }
    let found = user_findings(&text);
    for (n, url) in refused.iter().enumerate() {
        let f = at_line(&found, USER_ACCOUNTS_FILE, first + 3 * n as u32, "base_url");
        assert_eq!(f.severity, Severity::Error, "{url}: {f:?}");
        assert!(f.message.contains("ollama"), "{url}: {f:?}");
        assert!(
            f.fix.contains("http://127.0.0.1:<port>") && f.fix.contains("no path"),
            "{url}: the fix gives the one form: {f:?}"
        );
        assert!(
            !f.fix.contains("https://"),
            "{url}: never the https form: {f:?}"
        );
    }
    assert_eq!(
        user_errors(&found).len(),
        refused.len(),
        "the accepted form is no error: {found:#?}"
    );

    // With none, the fix gives the same one form.
    let line = VALID.lines().count() as u32 + 1;
    let found = user_findings(&format!("{VALID}  - id: olla\n    provider: ollama\n"));
    let f = at_line(&found, USER_ACCOUNTS_FILE, line, "needs 'base_url'");
    assert!(f.fix.contains("http://127.0.0.1:<port>"), "{f:?}");
    assert!(!f.fix.contains("https://"), "{f:?}");
}

/// Moved from `validate.rs`: a compatible Account with no `base_url` is
/// told the two forms.
#[test]
fn a_compatible_account_without_a_base_url_is_told_the_two_forms() {
    let line = VALID.lines().count() as u32 + 1;
    let found = user_findings(&format!(
        "{VALID}  - id: box\n    provider: openai-compatible\n"
    ));
    let f = at_line(&found, USER_ACCOUNTS_FILE, line, "needs 'base_url'");
    assert!(
        f.fix.contains("https://<host>") && f.fix.contains("http://127.0.0.1:<port>"),
        "{f:?}"
    );
    assert!(!f.fix.contains("localhost"), "{f:?}");
    assert_eq!(user_errors(&found).len(), 1, "{found:#?}");
}

/// Moved from `anatomy.rs`: firecrawl and searxng-remote need a `base_url`.
#[test]
fn firecrawl_and_searxng_remote_need_a_base_url() {
    let text = std::fs::read_to_string(accounts_fixture("anatomy"))
        .unwrap()
        .replacen("    base_url: https://crawl.example.org\n", "", 1)
        .replacen("provider: tavily", "provider: searxng-remote", 1);
    let found = user_findings(&text);
    at_line(&found, USER_ACCOUNTS_FILE, 3, "base_url");
    at_line(&found, USER_ACCOUNTS_FILE, 7, "base_url");
}

// ---------------------------------------------------------------- writer

/// A temporary app data dir for the writer.
fn app_data() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// First add on a Mac (am-config side): the writer for the user file
/// creates it by `ConfigCreate` (a `create` History entry for
/// `accounts.yaml`); a later add is an `edit` of it; the file never holds a
/// key and loads clean.
#[test]
fn the_user_writer_creates_then_edits_the_accounts_file() {
    let dir = app_data();
    let history = Arc::new(InMemoryConfigHistory::default());
    let w = ConfigWriter::for_user_accounts(dir.path(), history.clone()).unwrap();

    let bytes =
        am_config::new_accounts_file("cloud", "anthropic", None, None, KeyState::Stored).unwrap();
    let created = common::confirmed::create(
        &w,
        owner(),
        ConfigCreate {
            file: USER_ACCOUNTS_FILE.into(),
            bytes: bytes.clone(),
            audit: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(created.kind, HistoryKind::Create);
    assert_eq!(created.file, USER_ACCOUNTS_FILE);
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);

    let now = am_config::accounts_file(dir.path());
    let edited = common::confirmed::apply_with_audit(
        &w,
        owner(),
        am_config::add_account_edit(&now, "oa", "openai", None, None, KeyState::Stored),
        now.sha256.as_deref().unwrap(),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(edited.kind, HistoryKind::Edit);
    let loaded = user_accounts::load(&path);
    assert!(loaded.findings.is_empty(), "{:#?}", loaded.findings);
    assert_eq!(ids(&loaded.accounts), ["cloud", "oa"]);
    assert_eq!(history.entries(None).unwrap().len(), 2);
    assert!(w.is_own_write(USER_ACCOUNTS_FILE, &edited.after_sha256));
}

/// The user writer writes only that one file: any other name (a project
/// file, the legacy file, a path outside) is refused and nothing is written
/// or recorded.
#[test]
fn the_user_writer_writes_only_the_accounts_file() {
    let dir = app_data();
    let history = Arc::new(InMemoryConfigHistory::default());
    let w = ConfigWriter::for_user_accounts(dir.path(), history.clone()).unwrap();
    for file in [
        "company.yaml",
        LEGACY_ACCOUNTS_FILE,
        "user.db",
        "../accounts.yaml",
        "/tmp/accounts.yaml",
        "sub/accounts.yaml",
    ] {
        let err = common::confirmed::create(
            &w,
            owner(),
            ConfigCreate {
                file: file.into(),
                bytes: VALID.as_bytes().to_vec(),
                audit: Vec::new(),
            },
        )
        .unwrap_err();
        assert!(matches!(err, WriteError::BadPath { .. }), "{file}: {err:?}");
    }
    let err = common::confirmed::apply(
        &w,
        owner(),
        am_config::ConfigEdit {
            file: "company.yaml".into(),
            ops: vec![EditOp::Set {
                path: vec!["name".into()],
                value: serde_json::json!("x"),
            }],
            body: None,
        },
    )
    .unwrap_err();
    assert!(matches!(err, WriteError::BadPath { .. }), "{err:?}");
    assert!(history.entries(None).unwrap().is_empty());
    assert!(history.pending_intents().unwrap().is_empty());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// The user writer refuses a result with an error (a `secret_ref` naming
/// another entry, a reserved id) and a secret-looking value, writing
/// nothing.
#[test]
fn the_user_writer_refuses_an_accounts_file_with_an_error() {
    let dir = app_data();
    let history = Arc::new(InMemoryConfigHistory::default());
    let w = ConfigWriter::for_user_accounts(dir.path(), history.clone()).unwrap();
    for (text, words) in [
        (
            "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    secret_ref: other\n",
            "secret_ref",
        ),
        (
            "schema_version: 2\naccounts:\n  - id: local-ollama\n    provider: anthropic\n",
            "reserved",
        ),
        (
            "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    description: sk-ant-canary0canary0canary\n",
            "secret-looking",
        ),
    ] {
        let err = common::confirmed::create(
            &w,
            owner(),
            ConfigCreate {
                file: USER_ACCOUNTS_FILE.into(),
                bytes: text.as_bytes().to_vec(),
                audit: Vec::new(),
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains(words), "{words}: {err}");
        assert!(!err.to_string().contains("sk-ant-canary"), "{err}");
    }
    assert!(!dir.path().join(USER_ACCOUNTS_FILE).exists());
    assert!(history.entries(None).unwrap().is_empty());
}

/// Outside change (am-config side): `outside_changes` over the user file
/// names it when its bytes differ from its latest History entry's.
#[test]
fn outside_changes_names_the_hand_edited_accounts_file() {
    let dir = app_data();
    let history = Arc::new(InMemoryConfigHistory::default());
    let w = ConfigWriter::for_user_accounts(dir.path(), history.clone()).unwrap();
    common::confirmed::create(
        &w,
        owner(),
        ConfigCreate {
            file: USER_ACCOUNTS_FILE.into(),
            bytes: VALID.as_bytes().to_vec(),
            audit: Vec::new(),
        },
    )
    .unwrap();
    assert!(
        am_config::outside_changes(dir.path(), history.as_ref())
            .unwrap()
            .is_empty()
    );
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("Cloud account", "Cloud")).unwrap();
    assert_eq!(
        am_config::outside_changes(dir.path(), history.as_ref()).unwrap(),
        [USER_ACCOUNTS_FILE.to_string()]
    );
}

// ------------------------------------------------------ project references

fn seat(model: &str, fallback: &str) -> String {
    format!(
        "---\nschema_version: 2\nname: Writer\nrole: Writer\nteam: core\nmodel:\n  account: {model}\n  model: example-large\nfallback:\n  - account: {fallback}\n    model: example-large\n---\nWrite.\n"
    )
}

fn with_list(list: Option<UserAccounts>) -> LoadOptions {
    LoadOptions {
        user_accounts: list,
        ..LoadOptions::default()
    }
}

fn found_in(root: &Path, list: Option<UserAccounts>) -> Vec<Finding> {
    load_in(root, with_list(list)).unwrap().findings
}

/// Missing id: a seat names `anthropic` and the user list lacks it, so the
/// seat line gets a Warning with the add fix; the reserved ids resolve; an
/// id the list holds gives nothing; with no list (`None`, as `validate
/// --template` and the library tests pass) the reference is checked for
/// form only and gives no finding.
#[test]
fn an_id_missing_on_this_mac_is_a_warning_at_each_line_naming_it() {
    let dir = common::project_with(&[("seats/writer.md", &seat("local-lmstudio", "anthropic"))]);
    let root = dir.path();

    let found = found_in(root, Some(UserAccounts::default()));
    let f = common::at(&found, "seats/writer.md", 10, "anthropic");
    assert_eq!(f.severity, Severity::Warning, "{f:?}");
    assert!(f.fix.contains("add that Account on this Mac"), "{f:?}");
    assert!(
        f.fix.contains("the Account card in Models & Costs"),
        "{f:?}"
    );
    assert!(errors(&found).is_empty(), "{found:#?}");
    assert!(
        load_in(root, with_list(Some(UserAccounts::default())))
            .unwrap()
            .snapshot
            .is_some(),
        "a warning keeps the snapshot"
    );

    let found = found_in(root, Some(common::user_accounts("sample")));
    assert!(found.is_empty(), "{found:#?}");

    let found = found_in(root, None);
    assert!(found.is_empty(), "form only: {found:#?}");

    // Both lines naming the id are warned.
    write(root, "seats/writer.md", &seat("anthropic", "anthropic"));
    let found = found_in(root, Some(UserAccounts::default()));
    for line in [7, 10] {
        let f = common::at(&found, "seats/writer.md", line, "anthropic");
        assert_eq!(f.severity, Severity::Warning);
    }
}

/// A known id of the wrong kind stays an Error (moved from `anatomy.rs`,
/// now with the user list passed): a crawl-service Account as a
/// `web_search` provider.
#[test]
fn a_provider_account_of_the_wrong_kind_is_an_error() {
    let found = findings_with(&fixture("broken-anatomy"), "anatomy");
    let f = common::at(&found, "seats/searcher.md", 9, "crawly");
    assert_eq!(f.severity, Severity::Error);
    assert!(f.message.contains("crawl-service"), "{}", f.message);
    assert!(f.fix.contains("search"), "{}", f.fix);
}

/// A Source and a capability provider naming an id the list lacks are
/// warned too.
#[test]
fn a_source_and_a_capability_naming_a_missing_id_are_warned() {
    let found = findings_with(&fixture("sources-ok"), "valid");
    for f in found.iter().filter(|f| f.message.contains("crawly")) {
        assert_eq!(f.severity, Severity::Warning, "{f:?}");
        assert!(
            f.fix.contains("the Account card in Models & Costs"),
            "{f:?}"
        );
    }
    assert!(
        found
            .iter()
            .any(|f| f.file.starts_with("sources/") && f.message.contains("crawly")),
        "{found:#?}"
    );
    assert!(errors(&found).is_empty(), "{found:#?}");
}

// ----------------------------------------------------- old project files

fn legacy() -> PathBuf {
    fixture("legacy-accounts")
}

/// Old project file: a project still holding `models/accounts.yaml` gets an
/// Error at that file, line 1, with the migrate fix; in project and
/// template mode alike.
#[test]
fn an_old_project_accounts_file_is_an_error_with_the_migrate_fix() {
    for (mode, opts) in [
        ("project", LoadOptions::default()),
        ("template", LoadOptions::template(&legacy())),
        (
            "project with a list",
            with_list(Some(common::user_accounts("valid"))),
        ),
    ] {
        let loaded = load_in(&legacy(), opts).unwrap();
        let f = common::at(&loaded.findings, LEGACY_ACCOUNTS_FILE, 1, "");
        assert_eq!(f.severity, Severity::Error, "{mode}: {f:?}");
        assert!(
            f.fix.contains("Migrate") && f.fix.contains(CARD),
            "{mode}: {f:?}"
        );
        assert!(!f.fix.contains("accounts migrate"), "{mode}: {f:?}");
        assert!(
            loaded.snapshot.is_none(),
            "{mode}: an error gives no snapshot"
        );
        assert_eq!(
            errors(&loaded.findings).len(),
            1,
            "{mode}: the one error: {:#?}",
            loaded.findings
        );
    }
}

/// The old file is not parsed as Accounts: whatever it holds, the project
/// gets only the one error at line 1, and nothing in it declares an Account
/// for the project (its id is still missing on this Mac).
#[test]
fn an_old_project_accounts_file_is_never_parsed_as_accounts() {
    let copy = copy_of("legacy-accounts");
    write(
        copy.path(),
        LEGACY_ACCOUNTS_FILE,
        "schema_version: 2\naccounts: 5\nsurprise: [\n",
    );
    let found = findings(copy.path());
    let errs = errors(&found);
    assert_eq!(errs.len(), 1, "{found:#?}");
    assert_eq!(
        (errs[0].file.as_str(), errs[0].line),
        (LEGACY_ACCOUNTS_FILE, 1)
    );

    // The id the old file declares is not declared for the project: with an
    // empty user list the seat naming it is warned.
    let found = found_in(&legacy(), Some(UserAccounts::default()));
    let f = common::at(&found, "seats/alpha.md", 11, "cloud");
    assert_eq!(f.severity, Severity::Warning);
}

/// Templates: the sample template validates with its Accounts fixture, and
/// so does each valid fixture with its own variant; the legacy fixture
/// fails as above.
#[test]
fn templates_and_fixtures_validate_with_their_accounts_variant() {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/samples");
    let sample = std::fs::read_dir(&sample)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.is_dir())
        .expect("the sample company");
    for (root, variant) in [
        (sample, "sample"),
        (fixture("valid"), "valid"),
        (fixture("anatomy"), "anatomy"),
        (fixture("sources-ok"), "sources"),
    ] {
        let opts = LoadOptions {
            user_accounts: Some(common::user_accounts(variant)),
            ..LoadOptions::template(&root)
        };
        let loaded = load_in(&root, opts).unwrap();
        assert!(
            errors(&loaded.findings).is_empty(),
            "{}: {:#?}",
            root.display(),
            loaded.findings
        );
        assert!(
            !loaded
                .findings
                .iter()
                .any(|f| f.fix.contains("add that Account on this Mac")),
            "{}: every id it names is in its variant: {:#?}",
            root.display(),
            loaded.findings
        );
        assert!(
            !root.join(LEGACY_ACCOUNTS_FILE).exists(),
            "{}: no old-format file",
            root.display()
        );
    }
}

/// Only `fixtures/projects/legacy-accounts/` holds an old-format file among
/// the fixture projects and templates.
#[test]
fn only_the_legacy_fixture_holds_an_old_accounts_file() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    for group in [
        "fixtures/projects",
        "templates/departments",
        "templates/roles",
        "templates/samples",
    ] {
        for e in std::fs::read_dir(repo.join(group)).unwrap() {
            let dir = e.unwrap().path();
            if dir.join(LEGACY_ACCOUNTS_FILE).exists() {
                found.push(dir.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    assert_eq!(found, ["legacy-accounts"]);
}

/// The valid fixture's seat naming `cloud` loads (form only) after its old
/// file left, and with its variant passed the project has no finding.
#[test]
fn the_valid_fixture_names_its_account_by_id_only() {
    assert!(findings(&fixture("valid")).is_empty());
    assert!(findings_with(&fixture("valid"), "valid").is_empty());
    let copy = copy_of("valid");
    edit(
        copy.path(),
        "seats/beta.md",
        "account: cloud",
        "account: missing",
    );
    let found = findings_with(copy.path(), "valid");
    let f = common::at(&found, "seats/beta.md", 11, "missing");
    assert_eq!(f.severity, Severity::Warning);
}

// ======================================================================
// Review fixes (2026-11-22 review pass; plan `## Review Triage Log`),
// written first, before any `src/` change.
// ======================================================================

/// Quick 8: a secret-looking value, in a project file or in the user
/// Accounts file, gets a fix that sends the owner to this Mac's Accounts
/// (`agentic accounts add`), never to a project's old
/// `models/accounts.yaml`.
#[test]
fn the_secret_value_fix_names_this_macs_accounts_not_the_old_project_file() {
    const KEY: &str = "sk-ant-api03-fixcanary-9d9d9d9d9d9d-FIXX";
    let dir = common::project_with(&[(
        "seats/writer.md",
        &format!(
            "{}Use the key {KEY} for every call.\n",
            seat("local-lmstudio", "local-ollama")
        ),
    )]);
    let project = found_in(dir.path(), None);
    let user = user_findings(&format!(
        "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    name: {KEY}\n    secret_ref: cloud\n"
    ));
    for (what, found) in [("a project file", project), ("the user file", user)] {
        let f = found
            .iter()
            .find(|f| f.message.contains("secret-looking"))
            .unwrap_or_else(|| panic!("{what}: no secret finding in {found:#?}"));
        assert!(
            !f.fix.contains(LEGACY_ACCOUNTS_FILE),
            "{what}: the fix names the old project file: {f:?}"
        );
        assert!(
            f.fix.contains("the Account card in Models & Costs"),
            "{what}: the fix names how to add an Account on this Mac: {f:?}"
        );
        assert!(
            !f.message.contains(KEY) && !f.fix.contains(KEY),
            "{what}: {f:?}"
        );
    }
}

// ------------------------------------------------------------ story 2.14

/// Story 2.14 (AD-15 *Change*, *Every path*): in user mode the writer
/// refuses an Undo or a Restore of a user-file entry that would change any
/// Account's provider or endpoint, naming the Account card, and
/// writes and records nothing; an Undo or Restore that changes only a name
/// still applies. A project writer is untouched by this rule.
#[test]
fn undo_or_restore_that_moves_an_account_is_refused_naming_change() {
    let dir = app_data();
    let history = Arc::new(InMemoryConfigHistory::default());
    let w = ConfigWriter::for_user_accounts(dir.path(), history.clone()).unwrap();
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    let created = common::confirmed::create(
        &w,
        owner(),
        ConfigCreate {
            file: USER_ACCOUNTS_FILE.into(),
            bytes: am_config::new_accounts_file(
                "router",
                "openai-compatible",
                Some("Router"),
                Some("https://openrouter.example/api/v1"),
                KeyState::Stored,
            )
            .unwrap(),
            audit: Vec::new(),
        },
    )
    .unwrap();
    let set = |path: &[&str], value: &str| am_config::ConfigEdit {
        file: USER_ACCOUNTS_FILE.into(),
        ops: vec![EditOp::Set {
            path: path.iter().map(|s| s.to_string()).collect(),
            value: serde_json::json!(value),
        }],
        body: None,
    };

    // An address change, then a provider change (each as an app write).
    let moved = common::confirmed::apply(
        &w,
        owner(),
        set(
            &["accounts", "0", "base_url"],
            "https://router2.example/api/v1",
        ),
    )
    .unwrap();
    // Undo of the address change, while it is the latest entry.
    let at_move = std::fs::read(&path).unwrap();
    let err = common::confirmed::undo(&w, owner(), &moved.id).unwrap_err();
    assert!(err.to_string().contains(CARD), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), at_move, "nothing written");
    assert_eq!(history.entries(None).unwrap().len(), 2);

    let reprovided = common::confirmed::apply(
        &w,
        owner(),
        am_config::ConfigEdit {
            file: USER_ACCOUNTS_FILE.into(),
            ops: vec![
                EditOp::Set {
                    path: vec!["accounts".into(), "0".into(), "provider".into()],
                    value: serde_json::json!("openai"),
                },
                EditOp::Remove {
                    path: vec!["accounts".into(), "0".into(), "base_url".into()],
                },
            ],
            body: None,
        },
    )
    .unwrap();
    let entries = history.entries(None).unwrap().len();
    let bytes = std::fs::read(&path).unwrap();

    // Undo of the provider change.
    let err = common::confirmed::undo(&w, owner(), &reprovided.id).unwrap_err();
    assert!(err.to_string().contains(CARD), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "nothing written");
    assert_eq!(history.entries(None).unwrap().len(), entries);
    assert!(history.pending_intents().unwrap().is_empty());

    // Restore of the create (its after-bytes name the first endpoint).
    let err = common::confirmed::restore(&w, owner(), &created.id).unwrap_err();
    assert!(err.to_string().contains(CARD), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(history.entries(None).unwrap().len(), entries);

    // A name edit: its Undo, then a Restore of it, apply.
    let named =
        common::confirmed::apply(&w, owner(), set(&["accounts", "0", "name"], "Renamed")).unwrap();
    let undone = common::confirmed::undo(&w, owner(), &named.id).unwrap();
    assert_eq!(undone.kind, HistoryKind::Undo);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let restored = common::confirmed::restore(&w, owner(), &named.id).unwrap();
    assert_eq!(restored.kind, HistoryKind::Restore);
    assert!(
        std::fs::read_to_string(&path).unwrap().contains("Renamed"),
        "the name is back"
    );
}

/// Review fix Adversarial 3 (2026-11-23; AD-15: "Undo of a user-file change
/// goes through the same confirming handler", "Undoing a remove re-adds an
/// Account, which is widening"): in user mode an Undo or a Restore that
/// would add, remove or move any Account is refused, writing nothing. Two
/// Restores that would drop an Account and then re-add it elsewhere are
/// both refused; an Undo of a remove is refused naming `agentic accounts
/// add`; an Undo of a name-only edit still applies.
#[test]
fn undo_or_restore_that_adds_or_drops_an_account_is_refused() {
    let dir = app_data();
    let history = Arc::new(InMemoryConfigHistory::default());
    let w = ConfigWriter::for_user_accounts(dir.path(), history.clone()).unwrap();
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    // E1: cloud; E2: router added at elsewhere.example.
    common::confirmed::create(
        &w,
        owner(),
        ConfigCreate {
            file: USER_ACCOUNTS_FILE.into(),
            bytes: am_config::new_accounts_file("cloud", "anthropic", None, None, KeyState::Stored)
                .unwrap(),
            audit: Vec::new(),
        },
    )
    .unwrap();
    let now = am_config::accounts_file(dir.path());
    let e2 = common::confirmed::apply_with_audit(
        &w,
        owner(),
        am_config::add_account_edit(
            &now,
            "router",
            "openai-compatible",
            None,
            Some("https://elsewhere.example/v1"),
            KeyState::Stored,
        ),
        now.sha256.as_deref().unwrap(),
        Vec::new(),
    )
    .unwrap();
    // E3: router dropped; E4: router added again at openrouter.example.
    let now = am_config::accounts_file(dir.path());
    let e3 = common::confirmed::apply_with_audit(
        &w,
        owner(),
        am_config::remove_account_edit(&now, "router").unwrap(),
        now.sha256.as_deref().unwrap(),
        Vec::new(),
    )
    .unwrap();
    let now = am_config::accounts_file(dir.path());
    common::confirmed::apply_with_audit(
        &w,
        owner(),
        am_config::add_account_edit(
            &now,
            "router",
            "openai-compatible",
            None,
            Some("https://openrouter.example/api/v1"),
            KeyState::Stored,
        ),
        now.sha256.as_deref().unwrap(),
        Vec::new(),
    )
    .unwrap();
    let refused = |result: Result<am_domain::HistoryEntry, WriteError>, what: &str| {
        let bytes = std::fs::read(&path).unwrap();
        let entries = history.entries(None).unwrap().len();
        let err = result.expect_err(what);
        assert_eq!(
            std::fs::read(&path).unwrap(),
            bytes,
            "{what}: nothing written"
        );
        assert_eq!(history.entries(None).unwrap().len(), entries, "{what}");
        err
    };

    // Restore of E3 would drop router.
    refused(
        common::confirmed::restore(&w, owner(), &e3.id),
        "a Restore that drops router",
    );
    // With router dropped by an app edit, Restore of E2 would re-add it at
    // elsewhere.example (the second half of the two-Restore move).
    let now = am_config::accounts_file(dir.path());
    let dropped = common::confirmed::apply_with_audit(
        &w,
        owner(),
        am_config::remove_account_edit(&now, "router").unwrap(),
        now.sha256.as_deref().unwrap(),
        Vec::new(),
    )
    .unwrap();
    refused(
        common::confirmed::restore(&w, owner(), &e2.id),
        "a Restore that re-adds router elsewhere",
    );
    // Undo of the remove would re-add router: refused naming the card.
    let err = refused(
        common::confirmed::undo(&w, owner(), &dropped.id),
        "an Undo of a remove",
    );
    assert!(
        err.to_string()
            .contains("the Account card in Models & Costs"),
        "{err}"
    );

    // A name-only edit: its Undo applies.
    let named = common::confirmed::apply(
        &w,
        owner(),
        am_config::ConfigEdit {
            file: USER_ACCOUNTS_FILE.into(),
            ops: vec![EditOp::Set {
                path: vec!["accounts".into(), "0".into(), "name".into()],
                value: serde_json::json!("Renamed"),
            }],
            body: None,
        },
    )
    .unwrap();
    let undone = common::confirmed::undo(&w, owner(), &named.id).unwrap();
    assert_eq!(undone.kind, HistoryKind::Undo);
}

/// Review fix Quick 5 (2026-11-23): the user-mode refusal leaves a project
/// writer untouched: the Undo and the Restore of a seat edit that moves the
/// seat to another Account still apply.
#[test]
fn a_project_writers_undo_of_a_seat_edit_is_unaffected() {
    let dir = copy_of("valid");
    let root = dir.path();
    let history = Arc::new(InMemoryConfigHistory::default());
    let w = ConfigWriter::open(root, history.clone()).unwrap();
    let seat = "seats/alpha.md";
    let before = std::fs::read(root.join(seat)).unwrap();
    let edited = common::confirmed::apply(
        &w,
        owner(),
        am_config::ConfigEdit {
            file: seat.into(),
            ops: vec![EditOp::Set {
                path: vec!["model".into(), "account".into()],
                value: serde_json::json!("local-ollama"),
            }],
            body: None,
        },
    )
    .unwrap();
    let undone = common::confirmed::undo(&w, owner(), &edited.id).unwrap();
    assert_eq!(undone.kind, HistoryKind::Undo);
    assert_eq!(std::fs::read(root.join(seat)).unwrap(), before);
    let restored = common::confirmed::restore(&w, owner(), &edited.id).unwrap();
    assert_eq!(restored.kind, HistoryKind::Restore);
    assert_eq!(std::fs::read(root.join(seat)).unwrap(), edited.after);
}

/// Follow-up review fix (2026-11-23, low): a user-mode Restore whose target
/// removes an Account whose id is key-shaped (an entry put in the file by
/// hand, kebab-case so the loader reads it as an Account, with an error:
/// its `secret_ref` names another entry) is refused with the secret refusal, writing
/// nothing, and the id is never echoed: the secret check runs before the
/// Account comparison names any id.
#[test]
fn a_restore_that_drops_a_key_shaped_id_never_echoes_it() {
    const KEY_ID: &str = "sk-ant-api03-idcanary-0a0a0a0a0a0a0a0a0a0a";
    let dir = app_data();
    let history = Arc::new(InMemoryConfigHistory::default());
    let w = ConfigWriter::for_user_accounts(dir.path(), history.clone()).unwrap();
    let created = common::confirmed::create(
        &w,
        owner(),
        ConfigCreate {
            file: USER_ACCOUNTS_FILE.into(),
            bytes: VALID.as_bytes().to_vec(),
            audit: Vec::new(),
        },
    )
    .unwrap();
    let named = common::confirmed::apply(
        &w,
        owner(),
        am_config::ConfigEdit {
            file: USER_ACCOUNTS_FILE.into(),
            ops: vec![EditOp::Set {
                path: vec!["accounts".into(), "0".into(), "name".into()],
                value: serde_json::json!("Renamed"),
            }],
            body: None,
        },
    )
    .unwrap();
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        format!("{text}  - id: {KEY_ID}\n    provider: anthropic\n    secret_ref: other\n"),
    )
    .unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let entries = history.entries(None).unwrap().len();

    for target in [&created.id, &named.id] {
        let err = common::confirmed::restore(&w, owner(), target).unwrap_err();
        let words = err.to_string();
        assert!(
            words.contains("secret-looking"),
            "{}",
            words.replace(KEY_ID, "<id>")
        );
        assert!(
            !words.contains(KEY_ID),
            "the id is echoed: {}",
            words.replace(KEY_ID, "<id>")
        );
        assert!(!format!("{err:?}").contains(KEY_ID), "nor in Debug");
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "nothing written");
        assert_eq!(history.entries(None).unwrap().len(), entries);
    }
}

// ------------------------------------------------------------------ local_windows (story 4.20)

/// The loaded Accounts of a file holding `text`.
fn user_loaded(text: &str) -> user_accounts::LoadedAccounts {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    std::fs::write(&path, text).unwrap();
    user_accounts::load(&path)
}

/// Story 4.20 (AD-31 as amended 2026-12-04, owner): the top-level
/// `local_windows` map sets the window a built-in local Account's model that
/// is not loaded is loaded at. Review round 2 (owner, 2026-12-04): its only
/// key is `local-ollama`, with a whole number of tokens; it is not an
/// Account entry, so AD-17's refusal of a reserved id as an entry is
/// unchanged.
#[test]
fn local_windows_takes_the_built_in_local_ids_and_a_number() {
    let loaded = user_loaded(
        "schema_version: 2\naccounts:\n  - id: anthropic\n    provider: anthropic\n    secret_ref: anthropic\nlocal_windows:\n  local-ollama: 65536\n",
    );
    assert!(loaded.findings.is_empty(), "{:#?}", loaded.findings);
    assert_eq!(ids(&loaded.accounts), vec!["anthropic".to_string()]);
    assert_eq!(loaded.accounts.local_window("local-ollama"), Some(65536));
    assert_eq!(loaded.accounts.local_window("local-lmstudio"), None);
    assert_eq!(loaded.accounts.local_window("anthropic"), None);

    // No map: nothing set (the 32,768 default applies at the read).
    let loaded = user_loaded("schema_version: 2\naccounts: []\n");
    assert!(loaded.findings.is_empty(), "{:#?}", loaded.findings);
    assert_eq!(loaded.accounts.local_window("local-ollama"), None);
    assert_eq!(UserAccounts::default().local_window("local-ollama"), None);

    // A file with only the map is fine too.
    let loaded = user_loaded("schema_version: 2\nlocal_windows:\n  local-ollama: 16384\n");
    assert!(
        user_errors(&loaded.findings).is_empty(),
        "{:#?}",
        loaded.findings
    );
    assert_eq!(loaded.accounts.local_window("local-ollama"), Some(16384));
}

/// Any other key is refused at its line (an owner's Account id included:
/// the map is for the built-in local Accounts only), and so is any value
/// that is not a whole number of tokens from 1 to 16,777,216; a refused
/// entry sets nothing.
#[test]
fn local_windows_refuses_any_other_key_and_any_value_not_a_number() {
    for (text, line, words) in [
        ("local_windows:\n  anthropic: 65536\n", 3, "anthropic"),
        ("local_windows:\n  my-ollama: 65536\n", 3, "built-in local"),
        ("local_windows:\n  local-ollama: big\n", 3, "local-ollama"),
        (
            "local_windows:\n  local-ollama: 65536.5\n",
            3,
            "local-ollama",
        ),
        ("local_windows:\n  local-ollama: 0\n", 3, "local-ollama"),
        ("local_windows:\n  local-ollama: -1\n", 3, "local-ollama"),
        (
            "local_windows:\n  local-ollama: 16777217\n",
            3,
            "local-ollama",
        ),
        ("local_windows:\n  local-ollama: [1]\n", 3, "local-ollama"),
        ("local_windows: 65536\n", 2, "local_windows"),
    ] {
        let loaded = user_loaded(&format!("schema_version: 2\n{text}"));
        let errors = user_errors(&loaded.findings);
        assert_eq!(errors.len(), 1, "{text}: {:#?}", loaded.findings);
        assert_eq!(errors[0].line, line, "{text}: {:#?}", errors[0]);
        assert!(
            format!("{}{}", errors[0].message, errors[0].fix).contains(words),
            "{text}: {:#?}",
            errors[0]
        );
        assert_eq!(loaded.accounts.local_window("local-ollama"), None, "{text}");
    }
    // A reserved id is still refused as an Account entry (AD-17 unchanged).
    let found = user_findings(
        "schema_version: 2\naccounts:\n  - id: local-ollama\n    provider: openai-compatible\n    base_url: http://127.0.0.1:11434/v1\n",
    );
    at_line(&found, USER_ACCOUNTS_FILE, 3, "reserved local Account");
}

/// Review round 2 (owner, 2026-12-04: "local_windows accepts only
/// local-ollama; validate refuses local-lmstudio with a message that its
/// window is set in LM Studio itself"): a `local-lmstudio` key is an Error
/// at its line saying so, with a fix, and sets nothing; `local-ollama`
/// beside it still loads.
#[test]
fn local_windows_refuses_local_lmstudio_whose_window_is_set_in_lm_studio() {
    let loaded = user_loaded(
        "schema_version: 2\nlocal_windows:\n  local-ollama: 65536\n  local-lmstudio: 8192\n",
    );
    let errors = user_errors(&loaded.findings);
    assert_eq!(errors.len(), 1, "{:#?}", loaded.findings);
    let f = errors[0];
    assert!(f.file.ends_with(USER_ACCOUNTS_FILE), "{f:?}");
    assert_eq!(f.line, 4, "{f:?}");
    assert!(f.message.contains("local-lmstudio"), "{f:?}");
    assert!(f.message.contains("set in LM Studio itself"), "{f:?}");
    assert!(f.fix.contains("remove"), "{f:?}");
    assert_eq!(loaded.accounts.local_window("local-lmstudio"), None);
    assert_eq!(loaded.accounts.local_window("local-ollama"), Some(65536));
}
