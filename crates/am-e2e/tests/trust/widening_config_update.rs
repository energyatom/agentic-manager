//! Trust test, story 5.33 (AD-7, AD-15, AD-16; DR-052): the accept of
//! config migrations over `POST /api/v1/config/update`, on a real store and
//! the config writer. Written before the route exists.
//!
//! What it pins:
//! - `GET /api/v1/config/updates` (CLI class, a read) -> `ConfigUpdateDto`;
//! - `POST /api/v1/config/update` (UI class) with `ConfigUpdateBody
//!   { shown, confirmToken? }`: call 1 -> 202 and nothing written; call 2
//!   with the token -> 200 `ConfigUpdatedDto`;
//! - a file changed since it was shown -> 409 `config-changed`, its name in
//!   `details.files`, nothing written, no token;
//! - an update that did not finish -> 409 `update-not-finished`, `details`
//!   a `ConfigUpdateUnfinishedDto`;
//! - accepting never stands in for the two-step confirmation: a host a seat
//!   gains still holds the project until it is confirmed.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use am_api::{
    ApiError, ConfigUpdateBlockedWhyDto, ConfigUpdateCauseDto, ConfigUpdateDto,
    ConfigUpdateUnfinishedDto, ConfigUpdatedDto,
};
use am_domain::{Actor, ConfigHistory, HistoryEntry, HistoryError, NewIntent, PendingIntent};
use am_store::{GrantReason, Store, StoreConfigHistory};
use grant::*;
use serde_json::json;
use server::{Resp, Session, TOKEN_HEADER, Ws};

const UPDATES: &str = "/api/v1/config/updates";
const UPDATE: &str = "/api/v1/config/update";
const WORKFLOW_FILE: &str = "workflows/hello.yaml";
const HOSTS_SENTENCE: &str = "Lets seat searcher reach docs.example.org.";
const CANARY: &str = "sk-ant-api03-canaryCANARYcanaryCANARYcanaryCANARYcanary";

fn bytes(root: &Path) -> BTreeMap<String, Vec<u8>> {
    am_config::grant_files(root)
}

/// Every config file of `root` at version 1.
fn step_back(root: &Path) {
    for file in bytes(root).keys() {
        hand_edit(root, file, "schema_version: 2\n", "schema_version: 1\n");
    }
}

/// `scheduled`, opened once, all at version 1 and approved as it is: the
/// update gives it nothing new.
async fn plain() -> Served {
    let (cli, root, db) = opened("scheduled");
    step_back(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    served_on(cli, root).await
}

/// `hosts-v1`, opened once and approved: the update gives two seats a host.
async fn hosts() -> Served {
    let (cli, root, db) = opened("hosts-v1");
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    served_on(cli, root).await
}

async fn waiting(s: &Served) -> ConfigUpdateDto {
    let r = s.rig.get(UPDATES, &[(TOKEN_HEADER, s.rig.token())]).await;
    assert_eq!(r.status, 200, "{}", r.text());
    serde_json::from_str(&r.body).unwrap()
}

async fn post(s: &Served, session: &Session, body: &serde_json::Value) -> Resp {
    let mut h = session.auth();
    h.push(("Origin", s.rig.origin()));
    s.rig.send("POST", UPDATE, &h, &body.to_string()).await
}

/// Call 1 for what `GET` shows now: the body and its token.
async fn asked(s: &Served, session: &Session, ws: &mut Ws) -> serde_json::Value {
    let shown = waiting(s).await.shown;
    let r = post(s, session, &json!({ "shown": shown })).await;
    assert_eq!(r.status, 202, "{}", r.text());
    let frame = confirm_frame(ws, Duration::from_secs(5)).await.unwrap();
    json!({ "shown": shown, "confirmToken": frame["data"]["token"] })
}

async fn signed_in(s: &Served) -> (Session, Ws) {
    let session = s.rig.sign_in().await;
    let ws = s.rig.events_with_session(&session, None).await;
    (session, ws)
}

fn details<T: serde::de::DeserializeOwned>(r: &Resp, expected: &str) -> T {
    let e: ApiError = serde_json::from_str(&r.body).unwrap();
    assert_eq!((r.status, e.code.as_str()), (409, expected), "{}", r.body);
    serde_json::from_value(e.details.expect("details")).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_accept_that_grants_nothing_new_lifts_the_hold_and_a_run_starts() {
    let s = plain().await;
    assert!(s.hold().await.held);
    let refused = s.start_manual("held").await;
    assert!(refused.status >= 400, "{}", refused.text());
    assert_eq!(runs(&s.db), 0);
    let before = bytes(&s.root);
    let update = waiting(&s).await;
    assert_eq!(update.to, 2);
    assert!(!update.partial);
    assert_eq!(update.files.len(), before.len());
    assert!(
        update
            .files
            .iter()
            .all(|f| f.from == 1 && f.diff.untrusted && f.diff.text.contains("+schema_version: 2"))
    );

    let (session, mut ws) = signed_in(&s).await;
    let body = asked(&s, &session, &mut ws).await;
    assert_eq!(bytes(&s.root), before, "call 1 writes nothing");
    let r = post(&s, &session, &body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done: ConfigUpdatedDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(done.files.len(), before.len());

    for file in before.keys() {
        let migrations = history_of(&s.db, file)
            .into_iter()
            .filter(|(kind, _)| kind == "migration")
            .count();
        assert_eq!(migrations, 1, "{file}");
    }
    let hold = s.hold().await;
    assert!(!hold.held, "{hold:?}");
    assert!(waiting(&s).await.files.is_empty());
    let started = s.start_manual("after").await;
    assert!(started.status < 300, "{}", started.text());
    assert_eq!(runs(&s.db), 1);
    // The answer is used up, even for the very files it was given for.
    for (file, old) in &before {
        std::fs::write(s.root.join(file), old).unwrap();
    }
    assert_eq!(waiting(&s).await.shown.len(), before.len());
    let again = post(&s, &session, &body).await;
    assert_eq!(code(&again), "confirm-token-invalid", "{}", again.text());
    assert_eq!(bytes(&s.root), before);
}

/// Review round 2: a yes belongs to the window that was asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_session_cannot_use_the_yes_and_reading_records_nothing() {
    let s = plain().await;
    let before = bytes(&s.root);
    let entries = || -> usize { before.keys().map(|f| history_of(&s.db, f).len()).sum() };
    let recorded = entries();
    waiting(&s).await;
    let (session, mut ws) = signed_in(&s).await;
    let body = asked(&s, &session, &mut ws).await;
    let (other, _other_ws) = signed_in(&s).await;

    let r = post(&s, &other, &body).await;

    assert_eq!(code(&r), "confirm-token-invalid", "{}", r.text());
    assert_eq!(bytes(&s.root), before);
    assert_eq!(entries(), recorded);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_a_seat_gains_stays_held_until_the_two_step_confirmation() {
    let s = hosts().await;
    let sets = set_rows(&s.db);
    let (session, mut ws) = signed_in(&s).await;
    let body = asked(&s, &session, &mut ws).await;
    let r = post(&s, &session, &body).await;
    assert_eq!(r.status, 200, "{}", r.text());

    assert_eq!(set_rows(&s.db), sets, "the accept approves nothing");
    let hold = s.hold().await;
    assert!(hold.held, "{hold:?}");
    assert!(
        hold.widenings.iter().any(|w| w.text == HOSTS_SENTENCE),
        "{hold:?}"
    );
    let (_, token) = s.call_one(&session, &mut ws).await;
    let confirmed = s.reload(&session, &with_token(&token)).await;
    assert_eq!(confirmed.status, 200, "{}", confirmed.text());
    assert!(!s.hold().await.held);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_saved_after_it_was_shown_is_refused_by_name_on_either_call() {
    let s = plain().await;
    let (session, mut ws) = signed_in(&s).await;
    let body = asked(&s, &session, &mut ws).await;
    hand_edit(&s.root, SEAT, "name: Alpha", "name: Alpha two");
    let now = bytes(&s.root);

    let first = post(&s, &session, &json!({ "shown": body["shown"] })).await;
    let named: am_api::ConfigUpdateChangedDto = details(&first, "config-changed");
    assert_eq!(named.files, [SEAT]);
    let second = post(&s, &session, &body).await;
    let named: am_api::ConfigUpdateChangedDto = details(&second, "config-changed");
    assert_eq!(named.files, [SEAT]);
    assert_eq!(bytes(&s.root), now, "nothing written");

    // The old yes is spent, even for the files as they are now.
    let fresh = waiting(&s).await.shown;
    let again = post(
        &s,
        &session,
        &json!({ "shown": fresh, "confirmToken": body["confirmToken"] }),
    )
    .await;
    assert_eq!(code(&again), "confirm-token-invalid", "{}", again.text());
    assert_eq!(bytes(&s.root), now);
    assert!(s.hold().await.held);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_token_a_made_up_one_the_cli_and_no_window_write_nothing() {
    let s = plain().await;
    let before = bytes(&s.root);
    let shown = waiting(&s).await.shown;
    let made_up = json!({ "shown": shown, "confirmToken": "ab".repeat(32) });

    let cli = s
        .rig
        .send(
            "POST",
            UPDATE,
            &[(TOKEN_HEADER, s.rig.token())],
            &made_up.to_string(),
        )
        .await;
    assert_eq!((cli.status, code(&cli)), (403, "ui-class-only".into()));

    let session = s.rig.sign_in().await;
    let windowless = post(&s, &session, &json!({ "shown": shown })).await;
    assert_eq!(code(&windowless), "websocket-required");
    let forged = post(&s, &session, &made_up).await;
    assert_eq!(
        (forged.status, code(&forged)),
        (403, "confirm-token-invalid".into())
    );
    assert_eq!(bytes(&s.root), before);
    assert!(audit_of(&s.db, "config.migrated").is_empty());
}

/// Review round 1: a file the update only reads (a Source says which seat is
/// given the hosts) counts like a listed one, changed, added or removed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_of_a_file_the_update_only_reads_is_refused_by_name() {
    const SOURCE: &str = "sources/notes.yaml";
    const ADDED: &str = "sources/more.yaml";
    for change in ["edited", "added", "removed"] {
        let (cli, root, db) = opened("hosts-v1");
        hand_edit(&root, SOURCE, "schema_version: 1\n", "schema_version: 2\n");
        approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
        let s = served_on(cli, root).await;
        let (session, mut ws) = signed_in(&s).await;
        assert!(waiting(&s).await.files.iter().all(|f| f.file != SOURCE));
        let body = asked(&s, &session, &mut ws).await;
        let source = s.root.join(SOURCE);
        let file = match change {
            "edited" => {
                hand_edit(&s.root, SOURCE, "owner_seat: owner", "owner_seat: quiet");
                SOURCE
            }
            "added" => {
                std::fs::write(s.root.join(ADDED), std::fs::read(&source).unwrap()).unwrap();
                ADDED
            }
            _ => {
                std::fs::remove_file(&source).unwrap();
                SOURCE
            }
        };
        let now = bytes(&s.root);

        for body in [json!({ "shown": body["shown"] }), body] {
            let r = post(&s, &session, &body).await;
            let named: am_api::ConfigUpdateChangedDto = details(&r, "config-changed");
            assert_eq!(named.files, [file], "{change}");
        }
        assert_eq!(bytes(&s.root), now, "{change}: nothing written");
    }
}

/// Review round 1: files already updated are said also when all that is left
/// waits for a fix.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_blocked_file_left_by_a_cut_update_does_not_hide_the_updated_ones() {
    let (cli, root, db) = opened("scheduled");
    step_back(&root);
    let store = Store::open(&db).unwrap();
    approve(&store, &root, GrantReason::FirstLoad);
    let offers = am_config::migration_offers(&root).unwrap();
    let last = offers.last().unwrap().file.clone();
    let history = Dies {
        inner: StoreConfigHistory::new(&store).unwrap(),
        at: offers[offers.len() - 2].file.clone(),
    };
    let writer = am_config::ConfigWriter::open(&root, Arc::new(history)).unwrap();
    catch_unwind(AssertUnwindSafe(|| {
        am_config::accept_migrations(&writer, person(), offers)
    }))
    .unwrap_err();
    drop(writer);
    let text = std::fs::read_to_string(root.join(&last)).unwrap();
    std::fs::write(root.join(&last), format!("{text}# {CANARY}\n")).unwrap();

    cli.open_once(&root);
    let update = waiting(&served_on(cli, root).await).await;

    assert!(update.files.is_empty(), "{update:?}");
    assert_eq!(update.blocked[0].file, last);
    assert!(update.partial, "{update:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_blocked_file_is_named_without_its_value_and_nothing_can_be_accepted() {
    let s = plain().await;
    hand_edit(
        &s.root,
        SEAT,
        "Answer in",
        &format!("Use {CANARY}. Answer in"),
    );
    let r = s.rig.get(UPDATES, &[(TOKEN_HEADER, s.rig.token())]).await;
    assert!(!r.text().contains(CANARY), "the value is never shown");
    assert!(!r.text().contains(&CANARY[..20]));
    let update: ConfigUpdateDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(update.blocked.len(), 1);
    assert_eq!(update.blocked[0].file, SEAT);
    assert_eq!(update.blocked[0].why, ConfigUpdateBlockedWhyDto::Secret);
    assert!(update.shown.is_empty(), "there is nothing to accept yet");
    let before = bytes(&s.root);

    let session = s.rig.sign_in().await;
    let _ws = s.rig.events_with_session(&session, None).await;
    let refused = post(&s, &session, &json!({ "shown": [] })).await;
    assert!(refused.status >= 400, "{}", refused.text());
    assert!(!refused.text().contains(CANARY));
    assert_eq!(bytes(&s.root), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_write_the_disk_refuses_puts_every_file_back_and_says_why() {
    let s = plain().await;
    let before = bytes(&s.root);
    let folder = s.root.join("workflows");
    let mode = |m| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(m)).unwrap();
    let (session, mut ws) = signed_in(&s).await;
    let body = asked(&s, &session, &mut ws).await;
    mode(0o555);
    let r = post(&s, &session, &body).await;
    mode(0o755);

    let why: ConfigUpdateUnfinishedDto = details(&r, "update-not-finished");
    assert_eq!(why.file, WORKFLOW_FILE);
    assert_eq!(why.cause, ConfigUpdateCauseDto::NoPermission);
    assert!(why.left.is_empty());
    assert_eq!(bytes(&s.root), before);
    let kinds: Vec<String> = history_of(&s.db, SEAT)
        .into_iter()
        .map(|(kind, _)| kind)
        .collect();
    assert!(
        kinds.ends_with(&["migration".into(), "undo".into()]),
        "{kinds:?}"
    );
    assert!(s.hold().await.held);
    // The person tries again, and it goes through as if nothing happened.
    let body = asked(&s, &session, &mut ws).await;
    let r = post(&s, &session, &body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let hold = s.hold().await;
    assert!(!hold.held, "{hold:?}");
}

/// The project's History, whose app dies once `at` is written.
struct Dies {
    inner: StoreConfigHistory,
    at: String,
}

impl ConfigHistory for Dies {
    fn begin_intent(&self, actor: Actor, intent: NewIntent) -> Result<String, HistoryError> {
        self.inner.begin_intent(actor, intent)
    }
    fn commit_entry(&self, actor: Actor, id: String) -> Result<HistoryEntry, HistoryError> {
        let pending = self.inner.pending_intents()?;
        assert!(
            pending
                .iter()
                .all(|p| p.id != id || p.intent.file != self.at),
            "the app is killed here"
        );
        self.inner.commit_entry(actor, id)
    }
    fn drop_intent(&self, actor: Actor, id: String) -> Result<(), HistoryError> {
        self.inner.drop_intent(actor, id)
    }
    fn reconcile_intent(&self, actor: Actor, id: String) -> Result<HistoryEntry, HistoryError> {
        self.inner.reconcile_intent(actor, id)
    }
    fn pending_intents(&self) -> Result<Vec<PendingIntent>, HistoryError> {
        self.inner.pending_intents()
    }
    fn entries(&self, file: Option<String>) -> Result<Vec<HistoryEntry>, HistoryError> {
        self.inner.entries(file)
    }
    fn entry(&self, id: String) -> Result<Option<HistoryEntry>, HistoryError> {
        self.inner.entry(id)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_killed_part_way_opens_held_and_the_rest_is_accepted() {
    let files: Vec<String> = {
        let (_cli, root, _) = opened("scheduled");
        bytes(&root).into_keys().collect()
    };
    for at in &files[..files.len() - 1] {
        let (cli, root, db) = opened("scheduled");
        step_back(&root);
        let store = Store::open(&db).unwrap();
        approve(&store, &root, GrantReason::FirstLoad);
        let history = Dies {
            inner: StoreConfigHistory::new(&store).unwrap(),
            at: at.clone(),
        };
        let writer = am_config::ConfigWriter::open(&root, Arc::new(history)).unwrap();
        let offers = am_config::migration_offers(&root).unwrap();
        let whole: BTreeMap<String, Vec<u8>> = offers
            .iter()
            .map(|o| (o.file.clone(), o.after.clone()))
            .collect();
        assert_eq!(whole.len(), files.len());
        catch_unwind(AssertUnwindSafe(|| {
            am_config::accept_migrations(&writer, person(), offers)
        }))
        .unwrap_err();
        drop(writer);

        cli.open_once(&root);
        let s = served_on(cli, root).await;
        assert!(s.hold().await.held, "killed at {at}");
        assert!(s.start_manual("held").await.status >= 400);
        assert_eq!(runs(&s.db), 0);
        let update = waiting(&s).await;
        assert!(update.partial, "killed at {at}: {update:?}");
        assert!(update.files.iter().all(|f| f.file != *at));
        let (session, mut ws) = signed_in(&s).await;
        let body = asked(&s, &session, &mut ws).await;
        let r = post(&s, &session, &body).await;
        assert_eq!(r.status, 200, "{}", r.text());
        assert_eq!(bytes(&s.root), whole, "killed at {at}");
        let hold = s.hold().await;
        assert!(!hold.held, "killed at {at}: {hold:?}");
    }
}
