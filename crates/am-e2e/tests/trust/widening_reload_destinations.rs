//! Trust test, story 4.18b (AD-15, AD-16, AD-17; DR-093, DR-100, DR-066):
//! each project records where each Account it uses sends its calls, and a
//! change of that Account in this Mac's Accounts file holds the project
//! until a person confirms it there; the same Reload takes the user
//! Accounts file's outside change in.
//!
//! On the `scheduled` fixture with its seat moved to a keyless loopback
//! Account `llama` (`openai-compatible` at `http://127.0.0.1:8080/v1`,
//! added through `agentic accounts add`, so the user file has History):
//! - with no destination recorded the project is not held (a keyless
//!   loopback Account stays callable, as before), and Reload lists the
//!   unrecorded destination; confirming it records `llama` at
//!   `http 127.0.0.1:8080` (`Reader::approved_destinations`);
//! - a hand edit of the user Accounts file moving `llama` to port 8081:
//!   the hold says held (naming `llama`, both ports and Reload), a manual
//!   start is refused with zero runs, and Reload lists both the user file's
//!   own widening ("Moves the Account llama") and the project's moved
//!   destination; confirming it records port 8081 and writes the user
//!   file's `outside_edit` History entry; then nothing is held.
//!
//! Pins (plan, Boundaries): `am_store::{ApprovedDestination,
//! Reader::approved_destinations}`; the Reload route and `hold()` as in
//! `support/grant.rs`. No model, no network beyond 127.0.0.1. Written
//! before the record exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

use std::sync::Arc;

#[path = "../../../am-app/tests/support/account_desk.rs"]
mod account_desk;
use account_desk::accounts;
use am_app::cli::AccountsContext;
use am_domain::net::EgressDirectory;
use am_domain::{AuditSink, EgressClient, HistoryKind};
use am_store::{ApprovedDestination, GrantReason, Reader, Store};
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
use grant::*;

const ACCOUNT: &str = "llama";
const URL: &str = "http://127.0.0.1:8080/v1";
const MOVED: &str = "http://127.0.0.1:8081/v1";

/// `agentic accounts add llama --provider openai-compatible --base-url
/// <URL> --no-key` as the owner, on `places`.
async fn add_keyless(places: &am_app::runtime::Places) {
    let term = FakeTerminal::new();
    term.line(ACCOUNT);
    let factory: am_app::accounts::EgressFactory = Arc::new(
        |_directory: Arc<dyn EgressDirectory>, _audit: Arc<dyn AuditSink>| {
            FakeEgress::new() as Arc<dyn EgressClient>
        },
    );
    let ctx = AccountsContext {
        places: places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term.clone()),
        secrets: FakeSecretStore::new(),
        egress: factory,
    };
    let argv: Vec<String> = [
        "add",
        ACCOUNT,
        "--provider",
        "openai-compatible",
        "--base-url",
        URL,
        "--no-key",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = accounts(&argv, ctx, &mut out, &mut err).await;
    assert_eq!(
        code,
        0,
        "setup: {}{}{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err),
        term.shown()
    );
}

fn llama(port: u16) -> ApprovedDestination {
    ApprovedDestination {
        account_id: ACCOUNT.into(),
        provider: "openai-compatible".into(),
        scheme: "http".into(),
        host: "127.0.0.1".into(),
        port,
        path: "/v1".into(),
    }
}

fn destinations(db: &std::path::Path) -> Vec<ApprovedDestination> {
    Reader::open(db).unwrap().approved_destinations().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moved_account_destination_holds_the_project_until_a_reload_confirms_it() {
    let cli = support::cli();
    add_keyless(&cli.places).await;
    let root = cli.copy_of("scheduled");
    hand_edit(&root, SEAT, "account: local-lmstudio", "account: llama");
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    assert!(
        destinations(&db).is_empty(),
        "a plain approval records none"
    );

    let places = cli.places.clone();
    let s = served_on(cli, root.clone()).await;
    let hold = s.hold().await;
    assert!(
        !hold.held,
        "an unrecorded keyless loopback Account holds nothing: {hold:?}"
    );

    // Reload lists the unrecorded destination; confirming records it.
    let rig = &s.rig;
    let session = rig.sign_in().await;
    let mut ws = rig.events_with_session(&session, None).await;
    let (issued, token) = s.call_one(&session, &mut ws).await;
    let shown = preview_sentences(&issued);
    assert!(
        shown
            .iter()
            .any(|t| t.contains(ACCOUNT) && t.contains("127.0.0.1:8080")),
        "the unrecorded destination is listed: {shown:?}"
    );
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(destinations(&db), vec![llama(8080)]);
    assert!(!s.hold().await.held);

    // The Account moves in this Mac's Accounts file, by hand.
    let file = places.user.accounts_file();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(URL), "{text}");
    std::fs::write(&file, text.replace(URL, MOVED)).unwrap();

    let hold = s.hold().await;
    assert!(hold.held, "a moved destination holds: {hold:?}");
    for word in [ACCOUNT, "127.0.0.1:8080", "127.0.0.1:8081", "Reload"] {
        assert!(hold.words.contains(word), "{word}: {}", hold.words);
    }
    let r = s.start_manual("moved-1").await;
    assert!(r.status >= 400, "a start is refused: {}", r.text());
    assert_eq!(runs(&s.db), 0, "no run starts while held");

    let (issued, token) = s.call_one(&session, &mut ws).await;
    let shown = preview_sentences(&issued);
    assert!(
        any_holds(&shown, "Moves the Account llama"),
        "the user file's own widening is listed: {shown:?}"
    );
    assert!(
        shown
            .iter()
            .any(|t| t.contains("127.0.0.1:8081") && t.contains("this project")),
        "the project's moved destination is listed: {shown:?}"
    );
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(destinations(&db), vec![llama(8081)]);

    let user = am_app::user::reader(&places).unwrap();
    let last = user
        .latest_config_entry("accounts.yaml")
        .unwrap()
        .expect("the user file's entry");
    assert_eq!(last.kind, HistoryKind::OutsideEdit, "{last:?}");
    assert_eq!(last.after, std::fs::read(&file).unwrap());
    let hold = s.hold().await;
    assert!(!hold.held, "{hold:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_destination_record_changed_outside_the_app_holds_every_start() {
    let cli = support::cli();
    add_keyless(&cli.places).await;
    let root = cli.copy_of("scheduled");
    hand_edit(&root, SEAT, "account: local-lmstudio", "account: llama");
    cli.open_once(&root);
    let db = cli.db(&root);
    Store::open(&db)
        .unwrap()
        .writer()
        .approve_grant_set_with_destinations(
            person(),
            am_store::GrantApproval {
                reason: GrantReason::FirstLoad,
                files: am_config::grant_files(&root),
                outside_edits: Vec::new(),
                widened: Vec::new(),
            },
            vec![llama(8080)],
        )
        .unwrap();
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute(
        "INSERT INTO approved_destinations (version, account_id, provider, scheme, host, port, path) VALUES (1, 'extra', 'openai-compatible', 'https', 'api.example.net', 443, '')",
        [],
    )
    .unwrap();
    let s = served_on(cli, root).await;
    let hold = s.hold().await;
    assert!(hold.held, "an untrusted record holds: {hold:?}");
    let r = s.start_manual("tampered-1").await;
    assert!(r.status >= 400, "{}", r.text());
    assert_eq!(runs(&s.db), 0);
}

/// Review round 1 of PR 217 (item 7): when this Mac's Accounts records
/// cannot be read (here the app data folder is open to other users, which
/// the user store refuses), Reload is refused in words and nothing is
/// written; it never reads the failure as "no change to the user file".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reload_is_refused_while_this_macs_accounts_records_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let cli = support::cli();
    add_keyless(&cli.places).await;
    let root = cli.copy_of("scheduled");
    hand_edit(&root, SEAT, "account: local-lmstudio", "account: llama");
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    let before = approved(&db).expect("version 1").version;
    let places = cli.places.clone();
    let s = served_on(cli, root.clone()).await;
    let session = s.rig.sign_in().await;

    let dir = places.user.dir().to_path_buf();
    let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = s.reload(&session, "{}").await;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();

    assert!(r.status >= 400, "refused: {} {}", r.status, r.text());
    let body = r.text();
    assert!(
        body.contains("this Mac's Accounts records cannot be read"),
        "{body}"
    );
    assert!(body.contains("Nothing was written"), "{body}");
    assert_eq!(approved(&db).expect("still there").version, before);
}

/// Review round 2 of PR 217 (L3): while this Mac's Accounts records cannot
/// be read, the hold line answers (200) and says held, naming the error,
/// as it does for a migration listing that fails; it is never an error
/// page.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hold_says_held_while_this_macs_accounts_records_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let cli = support::cli();
    add_keyless(&cli.places).await;
    let root = cli.copy_of("scheduled");
    hand_edit(&root, SEAT, "account: local-lmstudio", "account: llama");
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    let places = cli.places.clone();
    let s = served_on(cli, root.clone()).await;
    assert!(!s.hold().await.held, "setup: nothing held");

    let dir = places.user.dir().to_path_buf();
    let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = s
        .rig
        .get(HOLD, &[(server::TOKEN_HEADER, s.rig.token())])
        .await;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();

    assert_eq!(r.status, 200, "{}", r.text());
    let hold: am_api::ConfigHoldDto = serde_json::from_str(&r.body).unwrap();
    assert!(hold.held, "{hold:?}");
    assert!(
        hold.words
            .contains("this Mac's Accounts records cannot be read"),
        "{}",
        hold.words
    );
}

fn held_notices(store: &Store) -> Vec<am_store::NoticeRow> {
    store
        .reader()
        .unwrap()
        .open_notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == am_store::NOTICE_CONFIG_HELD)
        .collect()
}

/// Verify of PR 219's round-1 commit (MEDIUM, way a): the project's
/// approval is written, then this Mac's Accounts file's take-in fails
/// (`user.lock` held past its wait). The Reload is refused (`Failed`) and
/// the notice then follows a fresh hold, not the approval.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reload_whose_take_in_fails_settles_the_notice_by_a_fresh_hold() {
    let cli = support::cli();
    add_keyless(&cli.places).await;
    let root = cli.copy_of("scheduled");
    hand_edit(&root, SEAT, "account: local-lmstudio", "account: llama");
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    let places = cli.places.clone();
    let s = served_on(cli, root.clone()).await;
    let project_id = am_config::read_company(&root)
        .unwrap()
        .project_id
        .expect("an id")
        .to_string();
    let reloader = am_app::grant_hold::reloader(&places, &root, s.store.clone(), &project_id);
    let preview = reloader.check().unwrap_or_else(|r| panic!("{}", r.words));
    reloader
        .reload(person(), &preview.files_hash, &preview.widenings, &[])
        .unwrap_or_else(|r| panic!("setup: {}", r.words));
    assert_eq!(destinations(&db), vec![llama(8080)]);

    let file = places.user.accounts_file();
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace(URL, MOVED)).unwrap();
    let mut said = Vec::new();
    am_app::grant_hold::announce_hold(reloader.as_ref(), &s.store, &mut |l: &str| {
        said.push(l.to_string())
    });
    let open = held_notices(&s.store);
    assert_eq!(open.len(), 1, "{said:?} {open:?}");
    let version = approved(&db).expect("approved").version;

    let preview = reloader.check().unwrap_or_else(|r| panic!("{}", r.words));
    let guard =
        am_store::user::UserStore::locked(&places.user, std::time::Duration::from_secs(5)).unwrap();
    let r = reloader.reload(person(), &preview.files_hash, &preview.widenings, &[]);
    drop(guard);

    let Err(refusal) = r else {
        panic!("the take-in went through with user.lock held");
    };
    assert_eq!(
        refusal.kind,
        am_server::ReloadRefusalKind::Failed,
        "{}",
        refusal.words
    );
    assert_eq!(
        approved(&db).expect("approved").version,
        version + 1,
        "the project's approval was written"
    );
    // The project's record now holds the moved destination, so the project
    // is not held; Key use refuses the key while the user file is not
    // taken in (story 4.18b). The notice follows that fresh hold: closed.
    let hold = reloader.hold().unwrap();
    assert!(!hold.held, "{hold:?}");
    assert!(
        held_notices(&s.store).is_empty(),
        "the notice follows the hold"
    );
    let closed = s
        .store
        .reader()
        .unwrap()
        .notice(&open[0].id)
        .unwrap()
        .unwrap();
    assert!(
        closed
            .dismissed_by
            .as_deref()
            .unwrap_or("")
            .contains("owner"),
        "{closed:?}"
    );
}
