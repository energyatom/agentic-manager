//! Story 4.25 (am-config side; AD-19 *Per-call limit*, AD-31 *Call time
//! limits*, amended 2026-12-07): the user Accounts file's top-level
//! `call_timeouts` map and the Account edits that keep it true.
//!
//! The API these tests pin:
//!
//! ```text
//! am_config::LOCAL_CALL_LIMIT: Duration                      // 10 minutes
//! UserAccounts::call_limit(&self, id) -> Option<Duration>    // None: not a local Account
//! UserAccounts::call_limits(&self) -> BTreeMap<String, Duration>  // every local Account
//! ```
//!
//! Written before the map exists.
#![forbid(unsafe_code)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use am_config::{
    ConfigWriter, EditOp, Finding, KeyState, LOCAL_CALL_LIMIT, Severity, USER_ACCOUNTS_FILE,
    accounts_file, change_account_edit, remove_account_edit, user_accounts,
};
use am_domain::{Actor, ConfigHistory};
use am_testkit::InMemoryConfigHistory;

/// A cloud Account, a keyless loopback one, a keyed loopback one and a
/// keyless one on the network.
const ACCOUNTS: &str = "schema_version: 2
accounts:
  - id: cloud
    provider: anthropic
    secret_ref: cloud
  - id: desk-server
    provider: openai-compatible
    base_url: http://127.0.0.1:8080/v1
  - id: keyed-desk
    provider: openai-compatible
    base_url: http://127.0.0.1:8081/v1
    secret_ref: keyed-desk
  - id: far-server
    provider: openai-compatible
    base_url: https://models.example.org/v1
";

/// The line of the first entry of a `call_timeouts` map appended to
/// [`ACCOUNTS`].
const FIRST_ENTRY_LINE: u32 = 17;

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

fn loaded(text: &str) -> user_accounts::LoadedAccounts {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    std::fs::write(&path, text).unwrap();
    user_accounts::load(&path)
}

fn with_map(entries: &str) -> user_accounts::LoadedAccounts {
    loaded(&format!("{ACCOUNTS}call_timeouts:\n{entries}"))
}

fn errors(found: &[Finding]) -> Vec<&Finding> {
    found
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect()
}

/// The one error of a file, at the map's first entry.
fn refused(entry: &str) -> Finding {
    let got = with_map(entry);
    let found = errors(&got.findings);
    assert_eq!(found.len(), 1, "{entry:?}: {:#?}", got.findings);
    assert_eq!(found[0].line, FIRST_ENTRY_LINE, "{entry:?}: {found:#?}");
    found[0].clone()
}

#[test]
fn every_local_account_gets_ten_minutes_and_no_other_account_a_limit() {
    assert_eq!(LOCAL_CALL_LIMIT, secs(600));
    let got = loaded(ACCOUNTS);
    assert!(errors(&got.findings).is_empty(), "{:#?}", got.findings);
    for id in ["local-lmstudio", "local-ollama", "desk-server"] {
        assert_eq!(got.accounts.call_limit(id), Some(secs(600)), "{id}");
    }
    for id in ["cloud", "keyed-desk", "far-server", "nobody"] {
        assert_eq!(got.accounts.call_limit(id), None, "{id}");
    }
    assert_eq!(
        got.accounts.call_limits().keys().collect::<Vec<_>>(),
        ["desk-server", "local-lmstudio", "local-ollama"]
    );
    // No file at all: the reserved two.
    let none = am_config::UserAccounts::default();
    assert_eq!(none.call_limit("local-ollama"), Some(secs(600)));
    assert_eq!(none.call_limits().len(), 2);
}

#[test]
fn the_map_sets_a_local_accounts_limit_from_thirty_seconds_to_sixty_minutes() {
    let got = with_map("  local-ollama: 20m\n  local-lmstudio: 30s\n  desk-server: 60m\n");
    assert!(got.findings.is_empty(), "{:#?}", got.findings);
    assert_eq!(got.accounts.call_limit("local-ollama"), Some(secs(1200)));
    assert_eq!(got.accounts.call_limit("local-lmstudio"), Some(secs(30)));
    assert_eq!(got.accounts.call_limit("desk-server"), Some(secs(3600)));
    assert_eq!(
        got.accounts.call_limits().get("local-ollama"),
        Some(&secs(1200))
    );
    let hour = with_map("  local-ollama: 1h\n");
    assert!(hour.findings.is_empty(), "{:#?}", hour.findings);
    assert_eq!(hour.accounts.call_limit("local-ollama"), Some(secs(3600)));
}

#[test]
fn any_other_value_is_refused_naming_the_range_and_sets_nothing() {
    for value in ["29s", "61m", "2h", "0", "600", "forever", "0s", "[20m]"] {
        let entry = format!("  local-ollama: {value}\n");
        let finding = refused(&entry);
        assert!(
            finding.message.contains("30 seconds to 60 minutes"),
            "{value}: {finding:?}"
        );
        assert!(
            finding.message.contains("local-ollama"),
            "{value}: {finding:?}"
        );
        assert_eq!(
            with_map(&entry).accounts.call_limit("local-ollama"),
            Some(secs(600)),
            "{value} sets nothing"
        );
    }
}

#[test]
fn a_key_that_is_not_a_local_account_is_refused_at_its_line() {
    for id in ["cloud", "keyed-desk", "far-server"] {
        let finding = refused(&format!("  {id}: 20m\n"));
        assert!(
            finding.message.contains(&format!("'{id}'"))
                && finding.message.contains("not a local Account")
                && finding.message.contains("call_timeouts"),
            "{finding:?}"
        );
        assert_eq!(
            with_map(&format!("  {id}: 20m\n")).accounts.call_limit(id),
            None
        );
    }
}

#[test]
fn an_unlisted_id_is_refused_and_never_echoed() {
    for key in ["no-such-server", "sk-ant-pasted-canary-9931"] {
        let finding = refused(&format!("  {key}: 20m\n"));
        assert!(finding.message.contains("call_timeouts"), "{finding:?}");
        assert!(
            !finding.message.contains(key) && !finding.fix.contains(key),
            "never echoed: {finding:?}"
        );
        assert!(
            !finding.message.contains("<value hidden>"),
            "the words do not try to quote it: {finding:?}"
        );
    }
}

#[test]
fn a_map_that_is_not_pairs_is_refused() {
    let got = loaded(&format!("{ACCOUNTS}call_timeouts: 20m\n"));
    let found = errors(&got.findings);
    assert_eq!(found.len(), 1, "{:#?}", got.findings);
    assert!(found[0].message.contains("call_timeouts"), "{found:#?}");
}

#[test]
fn a_reserved_id_is_still_refused_as_an_account_entry() {
    let got = loaded(
        "schema_version: 2\naccounts:\n  - id: local-ollama\n    provider: openai-compatible\n    base_url: http://127.0.0.1:11434/v1\ncall_timeouts:\n  local-ollama: 20m\n",
    );
    assert!(
        errors(&got.findings)
            .iter()
            .any(|f| f.line == 3 && f.message.contains("reserved local Account")),
        "{:#?}",
        got.findings
    );
}

// ------------------------------------------------------------ the writer

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

struct AppData {
    dir: tempfile::TempDir,
    history: Arc<InMemoryConfigHistory>,
    writer: ConfigWriter,
}

fn app_data(entries: &str) -> AppData {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(USER_ACCOUNTS_FILE),
        format!("{ACCOUNTS}call_timeouts:\n{entries}"),
    )
    .unwrap();
    let history = Arc::new(InMemoryConfigHistory::default());
    let writer = ConfigWriter::for_user_accounts(dir.path(), history.clone()).unwrap();
    AppData {
        dir,
        history,
        writer,
    }
}

fn limit(root: &Path, id: &str) -> Option<Duration> {
    let got = user_accounts::load(&root.join(USER_ACCOUNTS_FILE));
    assert!(errors(&got.findings).is_empty(), "{:#?}", got.findings);
    got.accounts.call_limit(id)
}

fn text(root: &Path) -> String {
    std::fs::read_to_string(root.join(USER_ACCOUNTS_FILE)).unwrap()
}

impl AppData {
    fn apply(&self, edit: am_config::ConfigEdit) {
        let sha = accounts_file(self.dir.path()).sha256.unwrap();
        common::confirmed::apply_with_audit(&self.writer, owner(), edit, &sha, Vec::new()).unwrap();
    }

    fn entries(&self) -> usize {
        self.history.entries(None).unwrap().len()
    }
}

#[test]
fn removing_an_account_drops_its_entry_in_the_same_history_entry() {
    let data = app_data("  desk-server: 20m\n  local-ollama: 15m\n");
    let root = data.dir.path();
    data.apply(remove_account_edit(&accounts_file(root), "desk-server").unwrap());
    assert_eq!(data.entries(), 1, "one write, one History entry");
    assert!(!text(root).contains("desk-server"), "{}", text(root));
    assert_eq!(limit(root, "local-ollama"), Some(secs(900)), "others stay");
}

#[test]
fn removing_the_last_entry_s_account_leaves_a_file_with_no_error() {
    let data = app_data("  desk-server: 20m\n");
    let root = data.dir.path();
    data.apply(remove_account_edit(&accounts_file(root), "desk-server").unwrap());
    assert!(!text(root).contains("desk-server"), "{}", text(root));
    assert_eq!(limit(root, "local-ollama"), Some(secs(600)));
}

#[test]
fn giving_a_key_or_moving_off_this_mac_drops_the_entry() {
    for (provider, url, key) in [
        (
            "openai-compatible",
            "http://127.0.0.1:8080/v1",
            KeyState::Stored,
        ),
        (
            "openai-compatible",
            "https://models.example.org/v1",
            KeyState::None,
        ),
    ] {
        let data = app_data("  desk-server: 20m\n");
        let root = data.dir.path();
        let edit = change_account_edit(
            &accounts_file(root),
            "desk-server",
            provider,
            Some(url),
            key,
        )
        .unwrap();
        data.apply(edit);
        assert_eq!(data.entries(), 1, "one write, one History entry");
        assert!(
            !text(root).contains("desk-server: 20m"),
            "{url}: {}",
            text(root)
        );
        assert_eq!(limit(root, "desk-server"), None);
    }
}

#[test]
fn a_change_that_stays_local_keeps_the_entry() {
    let data = app_data("  desk-server: 20m\n");
    let root = data.dir.path();
    let edit = change_account_edit(
        &accounts_file(root),
        "desk-server",
        "openai-compatible",
        Some("http://127.0.0.1:9090/v1"),
        KeyState::None,
    )
    .unwrap();
    data.apply(edit);
    assert_eq!(limit(root, "desk-server"), Some(secs(1200)));
}

/// Not widening (AD-31): a change of the map, either way, is written and
/// undone with no confirmation and no refusal.
#[test]
fn a_call_timeouts_change_is_written_and_undone_with_no_confirmation() {
    for value in ["60m", "30s"] {
        let data = app_data("  local-ollama: 20m\n");
        let root = data.dir.path();
        data.apply(am_config::ConfigEdit {
            file: USER_ACCOUNTS_FILE.into(),
            ops: vec![EditOp::Set {
                path: vec!["call_timeouts".into(), "local-ollama".into()],
                value: serde_json::json!(value),
            }],
            body: None,
        });
        let entry = data.history.entries(None).unwrap().pop().unwrap();
        common::confirmed::undo(&data.writer, owner(), &entry.id).unwrap();
        assert_eq!(limit(root, "local-ollama"), Some(secs(1200)), "{value}");
    }
}
