//! Story 4.46 (AD-15, AD-31; DR-300): changing the user Accounts file's
//! `call_timeouts` map is not widening. It sets how long this Mac waits for
//! its own model server and adds no host, tool, spend ceiling or file
//! access. Until now only a doc comment on `user_accounts` said so; this
//! pins it through the writer's classifier. A change of an Account's
//! `base_url` or `secret_ref` in the same edit is still widening.
#![forbid(unsafe_code)]

use std::sync::Arc;

use am_config::{ConfigEdit, ConfigWriter, EditOp, USER_ACCOUNTS_FILE, accounts_file};
use am_domain::Actor;
use am_testkit::InMemoryConfigHistory;

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// A keyed cloud Account and two keyless loopback ones, with
/// `call_timeouts` entries for a reserved Account and one of them.
const ACCOUNTS: &str = "schema_version: 2
accounts:
  - id: cloud
    provider: anthropic
    secret_ref: cloud
  - id: desk-server
    provider: openai-compatible
    base_url: http://127.0.0.1:8080/v1
  - id: second-desk
    provider: openai-compatible
    base_url: http://127.0.0.1:8090/v1
call_timeouts:
  local-ollama: 20m
  desk-server: 15m
";

fn writer() -> (tempfile::TempDir, ConfigWriter) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(USER_ACCOUNTS_FILE), ACCOUNTS).unwrap();
    let w = ConfigWriter::for_user_accounts(dir.path(), Arc::new(InMemoryConfigHistory::default()))
        .unwrap();
    (dir, w)
}

fn set(path: &[&str], value: &str) -> EditOp {
    EditOp::Set {
        path: path.iter().map(|s| s.to_string()).collect(),
        value: serde_json::json!(value),
    }
}

fn edit(ops: Vec<EditOp>) -> ConfigEdit {
    ConfigEdit {
        file: USER_ACCOUNTS_FILE.into(),
        ops,
        body: None,
    }
}

#[test]
fn adding_raising_or_lowering_an_entry_is_not_widening() {
    let cases: [(&str, Vec<EditOp>); 5] = [
        (
            "add one for a reserved local Account",
            vec![set(&["call_timeouts", "local-lmstudio"], "30m")],
        ),
        (
            "add one for a listed Account",
            vec![set(&["call_timeouts", "second-desk"], "5m")],
        ),
        (
            "raise a reserved local Account's",
            vec![set(&["call_timeouts", "local-ollama"], "60m")],
        ),
        (
            "lower a reserved local Account's",
            vec![set(&["call_timeouts", "local-ollama"], "30s")],
        ),
        (
            "raise and lower two at once",
            vec![
                set(&["call_timeouts", "local-ollama"], "45m"),
                set(&["call_timeouts", "desk-server"], "1m"),
            ],
        ),
    ];
    for (what, ops) in cases {
        let (dir, w) = writer();
        let e = edit(ops);
        let found = w.classify_edit(&e).unwrap();
        assert!(found.is_empty(), "{what}: {found:?}");
        // Written with no confirmation at all.
        let sha = accounts_file(dir.path()).sha256.unwrap();
        w.apply_with_audit(owner(), e, &sha, Vec::new())
            .unwrap_or_else(|err| panic!("{what}: {err}"));
    }
}

#[test]
fn a_base_url_or_key_change_beside_a_timeout_change_is_still_widening() {
    let (_dir, w) = writer();
    // `second-desk` has no entry, so the edit stays valid either way.
    let moved = edit(vec![
        set(&["call_timeouts", "local-ollama"], "1m"),
        set(
            &["accounts", "2", "base_url"],
            "https://models.example.org/v1",
        ),
    ]);
    let found = w.classify_edit(&moved).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind.as_str(), "account_moved");
    assert_eq!(found[0].subject, "second-desk");

    let keyed = edit(vec![
        set(&["call_timeouts", "local-ollama"], "1m"),
        set(&["accounts", "2", "secret_ref"], "second-desk"),
    ]);
    let found = w.classify_edit(&keyed).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind.as_str(), "account_key_state");
    assert_eq!(found[0].subject, "second-desk");
}
