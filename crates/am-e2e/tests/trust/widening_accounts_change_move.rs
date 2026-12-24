//! Trust test, story 4.45 (DR-396, DR-312; AD-15 *Change*, AD-16, AD-17):
//! `agentic accounts change` moves an Account a reachable project names
//! (from this Mac to a remote endpoint, to another host, or to another
//! path), and story 4.18b's hold protects the move: the interim refusal
//! `before_story_18` is lifted behind it.
//!
//! On the `scheduled` fixture with its seat moved to a keyed loopback
//! Account `llama` (`openai-compatible` at `http://127.0.0.1:8080/v1`,
//! added through `agentic accounts add` with a canary key), opened once and
//! approved with `llama`'s destination recorded:
//! - `accounts change llama --base-url https://llm.example.net/v1` (the id
//!   and `yes`) goes through, its sentence naming the project; the user
//!   file's History entry is classified `AccountMoved` by
//!   `am_config::accounts_widening`; the project is then held (naming
//!   `llama`, both destinations and Reload), a manual start over the API
//!   and a schedule's fire are refused with zero runs, and Reload lists the
//!   moved destination; confirming it records the new one and nothing is
//!   held;
//! - a path-only move (`/v1` to `/v2` on the same host and port) never
//!   reads "same endpoint" (DR-312), and holds the project the same way;
//! - the same move by a hand edit of this Mac's Accounts file holds the
//!   project the same way (the other path that writes that file; Proposal,
//!   import, the UI and the API write project config only).
//!
//! Canary keys only (FakeSecretStore); no model, no network. Written
//! before the lift.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

use std::path::Path;
use std::sync::Arc;

#[path = "../../../am-app/tests/support/account_desk.rs"]
mod account_desk;
use account_desk::accounts;
use am_app::cli::AccountsContext;
use am_app::runtime::Places;
use am_domain::net::EgressDirectory;
use am_domain::widening::WideningKind;
use am_domain::{AuditSink, EgressClient};
use am_store::{ApprovedDestination, GrantApproval, GrantReason, Reader, Store};
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
use grant::*;

const ACCOUNT: &str = "llama";
const URL: &str = "http://127.0.0.1:8080/v1";
const REMOTE: &str = "https://llm.example.net/v1";
const OTHER_PATH: &str = "http://127.0.0.1:8080/v2";
const CANARY: &str = "sk-move-hold-canary-5e1c";
/// Review round 1 of PR 238: the sentence says each named project is held.
const HELD_WORDS: &str = "Each is held until a person confirms the new destination there (Reload).";

struct Ran {
    code: i32,
    all: String,
    shown: String,
}

/// `agentic accounts <argv>` as the owner on `places`, typing `typed`.
async fn accounts_cli(
    places: &Places,
    keychain: &Arc<FakeSecretStore>,
    argv: &[&str],
    typed: &[&str],
) -> Ran {
    let term = FakeTerminal::new();
    for line in typed {
        term.line(line);
    }
    let factory: am_app::accounts::EgressFactory = Arc::new(
        |_directory: Arc<dyn EgressDirectory>, _audit: Arc<dyn AuditSink>| {
            FakeEgress::new() as Arc<dyn EgressClient>
        },
    );
    let ctx = AccountsContext {
        places: places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term.clone()),
        secrets: keychain.clone(),
        egress: factory,
    };
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = accounts(&argv, ctx, &mut out, &mut err).await;
    let shown = term.shown();
    Ran {
        code,
        all: format!(
            "{}{}{shown}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&err)
        ),
        shown,
    }
}

fn dest(scheme: &str, host: &str, port: u16, path: &str) -> ApprovedDestination {
    ApprovedDestination {
        account_id: ACCOUNT.into(),
        provider: "openai-compatible".into(),
        scheme: scheme.into(),
        host: host.into(),
        port,
        path: path.into(),
    }
}

fn destinations(db: &Path) -> Vec<ApprovedDestination> {
    Reader::open(db).unwrap().approved_destinations().unwrap()
}

/// The `scheduled` fixture's seat on a keyed loopback `llama`, opened once
/// and approved with `llama` recorded at `URL`; served; nothing held.
async fn served_with_llama() -> (Served, Places, Arc<FakeSecretStore>) {
    let cli = support::cli();
    let keychain = FakeSecretStore::new();
    let ran = accounts_cli(
        &cli.places,
        &keychain,
        &[
            "add",
            ACCOUNT,
            "--provider",
            "openai-compatible",
            "--base-url",
            URL,
        ],
        &[ACCOUNT, CANARY],
    )
    .await;
    assert_eq!(ran.code, 0, "setup add: {}", ran.all);
    let root = cli.copy_of("scheduled");
    hand_edit(&root, SEAT, "account: local-lmstudio", "account: llama");
    cli.open_once(&root);
    let db = cli.db(&root);
    Store::open(&db)
        .unwrap()
        .writer()
        .approve_grant_set_with_destinations(
            person(),
            GrantApproval {
                reason: GrantReason::FirstLoad,
                files: am_config::grant_files(&root),
                outside_edits: Vec::new(),
                widened: Vec::new(),
            },
            vec![dest("http", "127.0.0.1", 8080, "/v1")],
        )
        .unwrap();
    let places = cli.places.clone();
    let s = served_on(cli, root).await;
    let hold = s.hold().await;
    assert!(!hold.held, "setup: nothing held: {hold:?}");
    (s, places, keychain)
}

/// The project is held naming `words`, and no start path makes a run.
async fn held_with_no_runs(s: &Served, words: &[&str], key: &str) {
    let hold = s.hold().await;
    assert!(hold.held, "a moved Account holds the project: {hold:?}");
    for word in words.iter().chain([&ACCOUNT, &"Reload"]) {
        assert!(hold.words.contains(word), "{word}: {}", hold.words);
    }
    let r = s.start_manual(key).await;
    assert!(r.status >= 400, "a manual start is refused: {}", r.text());
    assert!(
        s.start_scheduled().await.is_err(),
        "a schedule's fire is refused"
    );
    assert_eq!(runs(&s.db), 0, "no run starts while held");
}

/// Reload lists the moved destination; confirming it records `to`, and
/// nothing is held after.
async fn reload_records(s: &Served, shown_new: &str, to: ApprovedDestination) {
    let session = s.rig.sign_in().await;
    let mut ws = s.rig.events_with_session(&session, None).await;
    let (issued, token) = s.call_one(&session, &mut ws).await;
    let shown = preview_sentences(&issued);
    assert!(
        shown
            .iter()
            .any(|t| t.contains(ACCOUNT) && t.contains(shown_new) && t.contains("this project")),
        "the project's moved destination is listed: {shown:?}"
    );
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(destinations(&s.db), vec![to]);
    let hold = s.hold().await;
    assert!(!hold.held, "{hold:?}");
}

/// The latest History entry of this Mac's Accounts file is classified as
/// moving `llama` (AD-15).
fn last_entry_moves_llama(places: &Places) {
    let user = am_app::user::reader(places).unwrap();
    let last = user
        .latest_config_entry("accounts.yaml")
        .unwrap()
        .expect("the user file's entry");
    let parse = |b: &[u8]| am_config::user_accounts::load_bytes("accounts.yaml", b);
    let (before, after) = (parse(&last.before), parse(&last.after));
    let w = am_config::accounts_widening(
        before.accounts.accounts(),
        after.accounts.accounts(),
        "accounts.yaml",
    );
    assert!(
        w.iter()
            .any(|w| w.kind == WideningKind::AccountMoved && w.subject == ACCOUNT),
        "classified AccountMoved: {w:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accounts_change_moves_a_named_account_to_a_remote_host_and_the_project_holds() {
    let (s, places, keychain) = served_with_llama().await;

    let ran = accounts_cli(
        &places,
        &keychain,
        &["change", ACCOUNT, "--base-url", REMOTE],
        &[ACCOUNT, "yes"],
    )
    .await;
    assert_eq!(ran.code, 0, "the move goes through: {}", ran.all);
    assert!(
        ran.shown.contains(&s.root.display().to_string()),
        "the sentence names the project: {}",
        ran.shown
    );
    assert!(ran.shown.contains("new endpoint"), "{}", ran.shown);
    assert!(!ran.shown.contains("same endpoint"), "{}", ran.shown);
    assert!(ran.shown.contains(HELD_WORDS), "{}", ran.shown);
    last_entry_moves_llama(&places);

    held_with_no_runs(&s, &["127.0.0.1:8080", "llm.example.net"], "moved-remote").await;
    reload_records(
        &s,
        "llm.example.net",
        dest("https", "llm.example.net", 443, "/v1"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_path_only_move_is_a_new_endpoint_and_the_project_holds() {
    let (s, places, keychain) = served_with_llama().await;

    let ran = accounts_cli(
        &places,
        &keychain,
        &["change", ACCOUNT, "--base-url", OTHER_PATH],
        &[ACCOUNT, "yes"],
    )
    .await;
    assert_eq!(ran.code, 0, "{}", ran.all);
    assert!(
        !ran.shown.contains("same endpoint"),
        "a path-only move is not the same endpoint (DR-312): {}",
        ran.shown
    );
    assert!(ran.shown.contains("new endpoint"), "{}", ran.shown);
    assert!(ran.shown.contains(HELD_WORDS), "{}", ran.shown);
    last_entry_moves_llama(&places);

    held_with_no_runs(
        &s,
        &["127.0.0.1:8080/v1", "127.0.0.1:8080/v2"],
        "moved-path",
    )
    .await;
    reload_records(
        &s,
        "127.0.0.1:8080/v2",
        dest("http", "127.0.0.1", 8080, "/v2"),
    )
    .await;
}

/// Verify-only low on PR 238: a "same endpoint" change (a trailing `/`)
/// of an Account a project names leaves the recorded destination as it is,
/// so nothing is held and the sentence does not say it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_same_endpoint_change_naming_the_project_holds_nothing_and_says_so() {
    let (s, places, keychain) = served_with_llama().await;

    let ran = accounts_cli(
        &places,
        &keychain,
        &["change", ACCOUNT, "--base-url", "http://127.0.0.1:8080/v1/"],
        &[ACCOUNT, "yes"],
    )
    .await;
    assert_eq!(ran.code, 0, "{}", ran.all);
    assert!(
        ran.shown.contains(&s.root.display().to_string()),
        "{}",
        ran.shown
    );
    assert!(ran.shown.contains("same endpoint"), "{}", ran.shown);
    assert!(
        !ran.shown.contains(HELD_WORDS),
        "nothing is held, so the sentence never says so: {}",
        ran.shown
    );
    let hold = s.hold().await;
    assert!(!hold.held, "{hold:?}");
}

/// Story 4.48 (AD-15 *Key replacement*): replacing the key of an Account a
/// project names moves nothing, so the project is not held, its files and
/// recorded destination stay, and the user file's entry widens nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replacing_a_key_holds_no_project() {
    let (s, places, keychain) = served_with_llama().await;
    let files = am_config::grant_files(&s.root);
    let recorded = destinations(&s.db);

    let ran = accounts_cli(
        &places,
        &keychain,
        &["change", ACCOUNT, "--new-key"],
        &[ACCOUNT, "yes", "sk-move-rotated-canary-9d4b"],
    )
    .await;
    assert_eq!(ran.code, 0, "{}", ran.all);
    assert!(
        ran.shown.contains(&s.root.display().to_string()),
        "the sentence names the project: {}",
        ran.shown
    );
    assert!(!ran.shown.contains(HELD_WORDS), "{}", ran.shown);

    let hold = s.hold().await;
    assert!(!hold.held, "{hold:?}");
    assert_eq!(destinations(&s.db), recorded);
    assert!(am_config::grant_files(&s.root) == files);
    let user = am_app::user::reader(&places).unwrap();
    let last = user.latest_config_entry("accounts.yaml").unwrap().unwrap();
    assert_eq!(last.before, last.after, "the file is unchanged");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_move_by_hand_holds_the_project_the_same_way() {
    let (s, places, _keychain) = served_with_llama().await;

    let file = places.user.accounts_file();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(URL), "{text}");
    std::fs::write(&file, text.replace(URL, REMOTE)).unwrap();

    held_with_no_runs(&s, &["127.0.0.1:8080", "llm.example.net"], "moved-hand").await;
    reload_records(
        &s,
        "llm.example.net",
        dest("https", "llm.example.net", 443, "/v1"),
    )
    .await;
}
