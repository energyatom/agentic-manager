//! Trust test, story 4.18d (PR 219 question 1 (d); AD-15, AD-16, AD-17;
//! DR-093, DR-100): the destination record also covers an Account a
//! Source names (`account:`). A Source's Account whose recorded
//! destination moves holds the project, as a seat's model Account does
//! (4.18b), even though no seat runs on it.
//!
//! On the `scheduled` fixture (its seat on `local-lmstudio`) with an `api`
//! Source naming the keyless loopback Account `llama`
//! (`openai-compatible` at `http://127.0.0.1:8080/v1`, added through
//! `agentic accounts add`); the owner approves the files with `llama`
//! recorded at port 8080; a hand edit of the user Accounts file moves it
//! to 8081: held, naming `llama` and both ports. No model, no network.
//! Written before the change.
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
use am_domain::{AuditSink, EgressClient};
use am_store::{ApprovedDestination, GrantApproval, GrantReason, Store};
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
use grant::person;

const ACCOUNT: &str = "llama";
const URL: &str = "http://127.0.0.1:8080/v1";
const MOVED: &str = "http://127.0.0.1:8081/v1";
const SOURCE: &str = "schema_version: 2\ntype: api\nowner_seat: alpha\naccount: llama\nscope:\n  url: http://127.0.0.1:8080/feed\noutput:\n  knowledge: seat\n";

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sources_account_that_moved_holds_the_project() {
    moved_holds(|root| {
        std::fs::create_dir_all(root.join("sources")).unwrap();
        std::fs::write(root.join("sources/feed.yaml"), SOURCE).unwrap();
    })
    .await;
}

/// Review round 1 (low 6): a seat capability's Account provider is in the
/// record too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_capability_providers_account_that_moved_holds_the_project() {
    moved_holds(|root| {
        let seat = root.join("seats/alpha.md");
        let text = std::fs::read_to_string(&seat).unwrap();
        assert!(text.contains("team: core\n"), "setup: the seat's team line");
        std::fs::write(
            &seat,
            text.replacen(
                "team: core\n",
                "team: core\ncapabilities:\n  web_search:\n    on: true\n    provider: llama\n",
                1,
            ),
        )
        .unwrap();
    })
    .await;
}

/// Review round 1 (low 6): `tools.yaml`'s search provider is in the record
/// too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_search_providers_account_that_moved_holds_the_project() {
    moved_holds(|root| {
        std::fs::write(
            root.join("tools.yaml"),
            "schema_version: 2\nsearch:\n  provider: llama\n",
        )
        .unwrap();
    })
    .await;
}

/// The `scheduled` copy, changed by `setup` to name `llama`, approved with
/// `llama` recorded at 8080; then `llama` moves to 8081: held.
async fn moved_holds(setup: impl FnOnce(&std::path::Path)) {
    let cli = support::cli();
    add_keyless(&cli.places).await;
    let root = cli.copy_of("scheduled");
    setup(&root);
    let loaded = am_config::load(&root).unwrap();
    assert!(
        loaded.snapshot.is_some(),
        "setup: the copy loads: {:?}",
        loaded.findings
    );
    cli.open_once(&root);
    let db = cli.db(&root);
    let store = Arc::new(Store::open(&db).unwrap());
    store
        .writer()
        .approve_grant_set_with_destinations(
            person(),
            GrantApproval {
                reason: GrantReason::FirstLoad,
                files: am_config::grant_files(&root),
                outside_edits: Vec::new(),
                widened: Vec::new(),
            },
            vec![llama(8080)],
        )
        .expect("the owner approves");
    let project_id = am_config::read_company(&root)
        .unwrap()
        .project_id
        .expect("an id");
    let reloader = am_app::grant_hold::reloader(&cli.places, &root, store.clone(), &project_id);
    assert!(!reloader.hold().unwrap().held, "setup: nothing held");

    let file = cli.places.user.accounts_file();
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace(URL, MOVED)).unwrap();

    let hold = reloader.hold().unwrap();
    assert!(hold.held, "the Source's Account moved: {hold:?}");
    for word in [ACCOUNT, "127.0.0.1:8080", "127.0.0.1:8081"] {
        assert!(hold.words.contains(word), "{word}: {}", hold.words);
    }
}
