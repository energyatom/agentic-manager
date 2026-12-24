//! RULE-9 trust test (story 2.6; DR-086, owner 2026-11-22: "The blocking
//! database work in the async send path: deferral to 2.6 accepted"; owner
//! Q5(a), 2026-11-30; AD-7, AD-12, AD-15 *Key use*): the Key-use check in
//! `NetEgress::send`.
//!
//! - **Off the worker (row 41).** While another writer holds `user.lock`
//!   and the user Accounts file differs from its latest History entry (a
//!   write in flight), the check waits for the lock, up to `LOCK_WAIT`
//!   (10 s). That wait never blocks the async runtime: on a current-thread
//!   runtime, a ticker task keeps advancing while `send` waits, and when
//!   the lock is released `send` checks again and answers as before.
//! - **Same answers (row 43).** Over the real directory
//!   (`am_app::egress::ProjectDirectory`) and a real user store, every
//!   request `send` lets through is one whose Account passes
//!   `am_app::key_use::check`, to its confirmed endpoint, and every refusal
//!   carries the check's own words: for a keyless Account, a keyed one, an
//!   Account not in the file and a file changed outside the app; on the
//!   indexed store (v3) and on a v2 store read by story 12's scan alike.
//! - **The way back (owner Q5).** The user store's pre-migration copy,
//!   taken at the next `agentic accounts` write that migrates v2 → v3,
//!   opens with every Account: restored beside the Accounts file as it was
//!   before that write, each Account gets the Key-use answer it had.
//!
//! The commands run in process through `am_app::cli::accounts` (FakeTerminal,
//! FakeSecretStore with canary values, FakeProjectIdentity) in a temporary
//! HOME; requests go through `am_net::NetEgress::with_seams` on am-e2e's
//! scripted resolver and transport. No network, no Keychain, no socket.
//! Written before the change.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/egress.rs"]
mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

#[path = "../../../am-app/tests/support/account_desk.rs"]
mod account_desk;
#[path = "support/first_load.rs"]
mod first_load;
use account_desk::accounts;
use am_app::cli::AccountsContext;
use am_app::egress::ProjectDirectory;
use am_app::runtime::Places;
use am_domain::net::EgressDirectory;
use am_domain::{
    Actor, AuditSink, AuthScheme, ConfigHistory, EgressClient, EgressError, HistoryKind,
    HttpResponse, NewIntent, SecretStore,
};
use am_net::{NetEgress, Seams};
use am_store::user::UserStore;
use am_testkit::{CollectAudit, FakeProjectIdentity, FakeSecretStore, FakeTerminal};
use rusqlite::Connection;
use support::{ScriptedResolver, ScriptedTransport, account, keyed, post, roomy};

/// The keyed Account's key: a canary, never a key.
const CLOUD_CANARY: &str = "canary-key-use-cloud-6e1d-CLDK";
const LAB_URL: &str = "http://127.0.0.1:8080/v1";
const LAB_COMPLETIONS: &str = "http://127.0.0.1:8080/v1/chat/completions";
const CLOUD_MESSAGES: &str = "https://api.anthropic.com/v1/messages";

fn places_in(dir: &Path) -> Places {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    Places::under(&home.join("Library/Application Support"), &home)
}

/// `agentic accounts <args>` with `typed` ready at the terminal; asserts
/// exit 0.
async fn ok(places: &Places, keychain: &Arc<FakeSecretStore>, typed: &[&str], args: &[&str]) {
    let term = FakeTerminal::new();
    for line in typed {
        term.line(line);
    }
    let ctx = AccountsContext {
        places: places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term.clone()),
        secrets: keychain.clone(),
        egress: Arc::new(
            |_directory: Arc<dyn EgressDirectory>, _audit: Arc<dyn AuditSink>| {
                am_testkit::FakeEgress::new() as Arc<dyn EgressClient>
            },
        ),
    };
    let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = accounts(&argv, ctx, &mut out, &mut err).await;
    assert_eq!(
        code,
        0,
        "setup: accounts {args:?}: {}\n{}\n{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err),
        term.shown()
    );
}

async fn add_keyless(places: &Places, keychain: &Arc<FakeSecretStore>, id: &str, url: &str) {
    ok(
        places,
        keychain,
        &[id],
        &[
            "add",
            id,
            "--provider",
            "openai-compatible",
            "--base-url",
            url,
            "--no-key",
        ],
    )
    .await;
}

/// This Mac with `lab` (keyless, 127.0.0.1:8080) and `cloud` (Anthropic,
/// its key a canary in the fake Keychain), both confirmed by the owner.
async fn this_mac(dir: &Path) -> (Places, Arc<FakeSecretStore>) {
    let places = places_in(dir);
    let keychain = FakeSecretStore::new();
    add_keyless(&places, &keychain, "lab", LAB_URL).await;
    ok(
        &places,
        &keychain,
        // `yes` at the warning: the canary has no key's prefix.
        &["cloud", CLOUD_CANARY, "yes"],
        &["add", "cloud", "--provider", "anthropic"],
    )
    .await;
    (places, keychain)
}

/// The client under test: the real directory of this Mac's Accounts, the
/// fake Keychain, the scripted resolver and transport.
fn client(
    places: &Places,
    keychain: &Arc<FakeSecretStore>,
) -> (NetEgress, Arc<ScriptedTransport>, Arc<CollectAudit>) {
    let resolver = ScriptedResolver::standard();
    let transport = ScriptedTransport::new();
    let audit = CollectAudit::new();
    let egress = NetEgress::with_seams(
        Arc::new(ProjectDirectory::for_accounts(places)),
        keychain.clone() as Arc<dyn SecretStore>,
        audit.clone(),
        Seams {
            resolver,
            transport: transport.clone(),
            limits: roomy(),
        },
    );
    (egress, transport, audit)
}

/// `user.db` stepped back to version 2: 0003 only adds two indexes, so
/// dropping them and the version is exactly a v2 store (a no-op on the
/// indexes before the build, when neither exists).
fn downgrade_to_v2(places: &Places) {
    let conn = Connection::open(places.user.user_db()).unwrap();
    conn.execute_batch(
        "DROP INDEX IF EXISTS audit_log_by_target_action;
         DROP INDEX IF EXISTS audit_log_by_action;
         PRAGMA user_version = 2;",
    )
    .unwrap();
}

fn user_version(path: &Path) -> i64 {
    let conn =
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

// ------------------------------------------------------------- row 41

/// Ticks the writer waits for, after the wait under test began, before it
/// releases `user.lock`; the tests ask for at least ten.
const HOLD_TICKS: usize = 12;
/// The writer's absolute ceiling on holding the lock. Below the check's own
/// `LOCK_WAIT` (10 s): a check that stalls the worker gets the lock after
/// this hold, answers, and the test then fails on its ticks.
const HOLD_CEILING: Duration = Duration::from_secs(5);

/// The writer's hold: a rendezvous with the runtime, not a wall-clock
/// guess. It returns once the ticker has advanced `HOLD_TICKS` times since
/// the instant in `began` (set on the runtime just before the wait under
/// test starts), or at `HOLD_CEILING`. A ticker the wait stalls never
/// advances, so only the ceiling ends the hold and the tick count fails;
/// a loaded machine only makes the hold longer.
fn hold_until_ticked(ticks: &Mutex<Vec<Instant>>, began: &Mutex<Option<Instant>>) {
    let deadline = Instant::now() + HOLD_CEILING;
    while Instant::now() < deadline {
        let from = *began.lock().unwrap();
        if let Some(from) = from {
            let after = ticks.lock().unwrap().iter().filter(|t| **t >= from).count();
            if after >= HOLD_TICKS {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Row 41 (DR-086, ticket verify): a writer holds `user.lock` and the
/// Accounts file holds bytes its History does not (a write in flight), so
/// the check for the keyless `lab` waits for the lock. On a current-thread
/// runtime, a ticker task on the same runtime keeps ticking (at least ten
/// 10 ms ticks, never a gap of 100 ms) while `send` waits; when the writer
/// puts the file back and releases the lock (once the ticker has advanced
/// twelve times since `send` began, or at a 5 s ceiling), `send` checks
/// again and lets the request through to 127.0.0.1:8080 with no
/// credential, as today. A wait that `thread::sleep`s on the worker stalls
/// the ticker, so the writer holds to the ceiling and the ticks fail.
#[test]
fn key_use_does_not_block_the_runtime_while_the_lock_is_held() {
    let tmp = tempfile::tempdir().unwrap();
    let setup = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (places, keychain) = setup.block_on(this_mac(tmp.path()));
    drop(setup);
    let file = places.user.accounts_file();
    let original = std::fs::read(&file).unwrap();

    // The writer: takes the lock, writes the file, holds until the ticker
    // has advanced since `send` began (or the ceiling), puts it back and
    // releases the lock.
    let ticks = Arc::new(Mutex::new(Vec::<Instant>::new()));
    let began: Arc<Mutex<Option<Instant>>> = Arc::default();
    let released: Arc<Mutex<Option<Instant>>> = Arc::default();
    let barrier = Arc::new(Barrier::new(2));
    let writer = {
        let (barrier, layout, file, original, ticks, began, released) = (
            barrier.clone(),
            places.user.clone(),
            file.clone(),
            original.clone(),
            ticks.clone(),
            began.clone(),
            released.clone(),
        );
        std::thread::spawn(move || {
            let guard = UserStore::locked(&layout, Duration::from_secs(10)).unwrap();
            let mut in_flight = original.clone();
            in_flight.extend_from_slice(b"# a write in flight\n");
            std::fs::write(&file, &in_flight).unwrap();
            barrier.wait();
            hold_until_ticked(&ticks, &began);
            std::fs::write(&file, &original).unwrap();
            *released.lock().unwrap() = Some(Instant::now());
            drop(guard);
        })
    };
    barrier.wait();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (egress, transport, audit) = client(&places, &keychain);
    let (result, ticks, started, ended) = rt.block_on(async {
        let ticker = {
            let ticks = ticks.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    ticks.lock().unwrap().push(Instant::now());
                }
            })
        };
        // Let the ticker start before the send.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let started = Instant::now();
        *began.lock().unwrap() = Some(started);
        let result = tokio::time::timeout(
            Duration::from_secs(15),
            egress.send(post(account("lab"), LAB_COMPLETIONS)),
        )
        .await
        .expect("send answers once the lock is released");
        let ended = Instant::now();
        ticker.abort();
        let ticks = ticks.lock().unwrap().clone();
        (result, ticks, started, ended)
    });
    writer.join().unwrap();
    let released = released
        .lock()
        .unwrap()
        .expect("the writer released the lock");

    let waited = ended - started;
    assert!(
        ended >= released,
        "send waited for the lock: it answered {:?} before the writer released it",
        released.saturating_duration_since(ended)
    );
    let during: Vec<Instant> = ticks
        .iter()
        .copied()
        .filter(|t| *t >= started && *t <= ended)
        .collect();
    let mut gaps = vec![during.first().map_or(waited, |t| *t - started)];
    gaps.extend(during.windows(2).map(|w| w[1] - w[0]));
    gaps.push(during.last().map_or(waited, |t| ended - *t));
    let longest = gaps.iter().max().copied().unwrap();
    assert!(
        during.len() >= 10,
        "the ticker advanced {} times in the {waited:?} send waited",
        during.len()
    );
    assert!(
        longest < Duration::from_millis(100),
        "the runtime stalled for {longest:?} while send waited"
    );

    // And the answer is today's.
    let resp: HttpResponse = support::allowed(result, "lab after the lock is released");
    assert_eq!(resp.status, 200);
    let hops = transport.hops();
    assert_eq!(hops.len(), 1, "one hop");
    assert_eq!(hops[0].url, LAB_COMPLETIONS);
    assert_eq!(hops[0].addr.to_string(), "127.0.0.1:8080");
    assert!(!hops[0].carries_a_credential(), "a keyless call");
    assert!(audit.events().is_empty(), "nothing blocked");
}

/// A FIFO with owner-only mode put where `file` is: a read of it ends only
/// when the test closes its write end.
fn fifo_at(file: &Path) {
    let fifo = file.with_extension("dr357-fifo");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo");
    std::fs::set_permissions(&fifo, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::rename(&fifo, file).unwrap();
}

/// `bytes` put where `file` is as an owner-only regular file, by rename (a
/// reader that has the FIFO open keeps reading it).
fn regular_at(file: &Path, bytes: &[u8]) {
    let back = file.with_extension("dr357-back");
    std::fs::write(&back, bytes).unwrap();
    std::fs::set_permissions(&back, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::rename(&back, file).unwrap();
}

/// The FIFO at `file` opened for writing: returns once the check has opened
/// it to read (bounded: a check that never reads it fails here).
fn reader_opened(file: &Path) -> std::fs::File {
    let (tx, rx) = std::sync::mpsc::channel();
    let file = file.to_path_buf();
    std::thread::spawn(move || {
        let _ = tx.send(std::fs::OpenOptions::new().write(true).open(&file));
    });
    rx.recv_timeout(Duration::from_secs(20))
        .expect("the check opens the Accounts file")
        .unwrap()
}

/// `lab`'s send on its own thread and runtime. Bounded without hanging: a
/// check still blocked on the FIFO when the send times out is left behind
/// (`shutdown_timeout`), and the answer is awaited with a timeout.
fn send_lab(egress: NetEgress) -> std::sync::mpsc::Receiver<Result<HttpResponse, EgressError>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let answer = rt.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(30),
                egress.send(post(account("lab"), LAB_COMPLETIONS)),
            )
            .await
        });
        rt.shutdown_timeout(Duration::from_secs(1));
        if let Ok(answer) = answer {
            let _ = tx.send(answer);
        }
    });
    rx
}

/// The send's answer, at most 40 s away.
fn answer_of(
    rx: std::sync::mpsc::Receiver<Result<HttpResponse, EgressError>>,
) -> Result<HttpResponse, EgressError> {
    rx.recv_timeout(Duration::from_secs(40))
        .expect("send answers within its 30 s bound")
}

/// DR-357 (Linux CI of PR 184): a write that finishes between the check's
/// read of the Accounts file and its probe of `user.lock` is a write in
/// flight, never a change made outside the app, and the Account is never
/// "not known". Deterministic: the Accounts file is a FIFO, so the check's
/// read ends only when the writer closes it, and the writer has by then put
/// the file back and released the lock. The check must see that the store
/// moved, wait, check again and let the request through as today.
#[test]
fn a_write_that_finishes_while_the_file_is_read_is_not_an_outside_change() {
    let tmp = tempfile::tempdir().unwrap();
    let setup = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (places, keychain) = setup.block_on(this_mac(tmp.path()));
    drop(setup);
    let file = places.user.accounts_file();
    let original = std::fs::read(&file).unwrap();
    let mut in_flight = original.clone();
    in_flight.extend_from_slice(b"# a write in flight\n");

    // The writer takes the lock and puts a FIFO where the file is.
    let guard = UserStore::locked(&places.user, Duration::from_secs(10)).unwrap();
    fifo_at(&file);

    let (egress, transport, audit) = client(&places, &keychain);
    let answer = send_lab(egress);
    let mut pipe = reader_opened(&file);
    // The check reads the in-flight bytes ...
    std::io::Write::write_all(&mut pipe, &in_flight).unwrap();
    // ... and before its read ends the write finishes: the file is back as
    // its History entry wrote it and the lock is released.
    regular_at(&file, &original);
    drop(guard);
    drop(pipe);

    let resp: HttpResponse =
        support::allowed(answer_of(answer), "lab after a write that raced its read");
    assert_eq!(resp.status, 200);
    let hops = transport.hops();
    assert_eq!(hops.len(), 1, "one hop");
    assert_eq!(hops[0].addr.to_string(), "127.0.0.1:8080");
    assert!(!hops[0].carries_a_credential(), "a keyless call");
    assert!(audit.events().is_empty(), "nothing blocked");
}

/// DR-357 (security review of PR 189): the History half of "moved". The
/// check reads the bytes of an app write whose History entry is not
/// committed yet, with the lock free; the writer then takes the lock,
/// commits that entry through the user store and releases it, after the
/// check's lock probe and before its second read of the file. That read
/// gives the same bytes, so only the latest entry's sequence moved: still a
/// write in flight, and the check run once more lets the request through.
/// The check's second open, of a second FIFO, is the rendezvous: it comes
/// after its first History read and its lock probe.
#[test]
fn a_history_entry_committed_after_the_read_is_a_write_in_flight() {
    let tmp = tempfile::tempdir().unwrap();
    let setup = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (places, keychain) = setup.block_on(this_mac(tmp.path()));
    drop(setup);
    let file = places.user.accounts_file();
    let before = std::fs::read(&file).unwrap();
    let mut after = before.clone();
    after.extend_from_slice(b"# an app write\n");

    fifo_at(&file);
    let (egress, transport, audit) = client(&places, &keychain);
    let answer = send_lab(egress);

    // First read: the new bytes, whose History entry is not there yet. A
    // second FIFO takes the path before the first one's write end closes: the
    // check may still hold the first one open when this thread runs on, and
    // opening that one for writing would return at once.
    let mut pipe = reader_opened(&file);
    std::io::Write::write_all(&mut pipe, &after).unwrap();
    fifo_at(&file);
    drop(pipe);

    // The check opens the file again: its History read and lock probe are
    // done. The app write commits its entry now, under the lock.
    let mut pipe = reader_opened(&file);
    {
        let store = UserStore::locked(&places.user, Duration::from_secs(10)).unwrap();
        let actor = Actor::Human {
            person: "owner".into(),
            hat: "Owner".into(),
        };
        let intent = store
            .begin_intent(
                actor.clone(),
                NewIntent {
                    file: am_config::USER_ACCOUNTS_FILE.into(),
                    kind: HistoryKind::Edit,
                    ref_entry: None,
                    before_sha256: am_config::sha256_hex(&before),
                    after_sha256: am_config::sha256_hex(&after),
                    before: before.clone(),
                    after: after.clone(),
                    diff: String::new(),
                    audit: Vec::new(),
                    tracked_before_sha256: None,
                },
            )
            .unwrap();
        store.commit_entry(actor, intent).unwrap();
    }
    // The same bytes again; the file stays as the entry wrote it.
    regular_at(&file, &after);
    std::io::Write::write_all(&mut pipe, &after).unwrap();
    drop(pipe);

    let resp: HttpResponse = support::allowed(
        answer_of(answer),
        "lab after a History entry committed during its check",
    );
    assert_eq!(resp.status, 200);
    let hops = transport.hops();
    assert_eq!(hops.len(), 1, "one hop");
    assert_eq!(hops[0].addr.to_string(), "127.0.0.1:8080");
    assert!(!hops[0].carries_a_credential(), "a keyless call");
    assert!(audit.events().is_empty(), "nothing blocked");
}

/// DR-357: a file that really was changed outside the app is still refused
/// when nothing writes it, with the check's words (tamper detection is not
/// weakened by waiting for a write in flight).
#[test]
fn a_file_changed_outside_the_app_is_still_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let setup = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (places, keychain) = setup.block_on(this_mac(tmp.path()));
    let file = places.user.accounts_file();
    let mut edited = std::fs::read(&file).unwrap();
    edited.extend_from_slice(b"# a hand edit\n");
    std::fs::write(&file, &edited).unwrap();
    let (egress, transport, audit) = client(&places, &keychain);
    let result = setup.block_on(egress.send(post(account("lab"), LAB_COMPLETIONS)));
    let words = match result {
        Err(EgressError::Blocked(words)) => words,
        Err(e) => panic!("a file changed outside the app is refused, got {e:?}"),
        Ok(resp) => panic!("a file changed outside the app was sent ({})", resp.status),
    };
    assert!(
        words.contains("changed on disk outside the app"),
        "the check's words: {words}"
    );
    assert!(transport.hops().is_empty(), "nothing sent");
    assert_eq!(audit.events().len(), 1, "the refusal is audited");
}

// ------------------------------------------------------------- row 43

/// One request's outcome in words: `allowed <host:port>` or `blocked`.
async fn outcome(
    egress: &NetEgress,
    transport: &ScriptedTransport,
    id: &str,
    url: &str,
    scheme: Option<AuthScheme>,
) -> Result<String, String> {
    let before = transport.hops().len();
    let mut request = post(account(id), url);
    if let Some(scheme) = scheme {
        request = keyed(request, scheme, id);
    }
    let result: Result<HttpResponse, EgressError> = egress.send(request).await;
    match result {
        Ok(resp) => {
            let hops = transport.hops();
            assert_eq!(hops.len(), before + 1, "{id}: one hop");
            Ok(format!(
                "{} {} {}",
                resp.status,
                hops[before].addr,
                hops[before].carries_a_credential()
            ))
        }
        Err(EgressError::Blocked(words)) => {
            assert_eq!(transport.hops().len(), before, "{id}: no hop");
            Err(words)
        }
        Err(other) => panic!("{id}: expected an answer or a block, got {other:?}"),
    }
}

/// Each Account's answer from `send`, checked against the Key-use check's
/// own answer: let through exactly when the check passes, and a refusal
/// carrying the check's words.
async fn answers(places: &Places, keychain: &Arc<FakeSecretStore>) -> Vec<String> {
    let (egress, transport, _audit) = client(places, keychain);
    let cases: [(&str, &str, Option<AuthScheme>); 3] = [
        ("lab", LAB_COMPLETIONS, None),
        ("cloud", CLOUD_MESSAGES, Some(AuthScheme::XApiKey)),
        ("ghost", LAB_COMPLETIONS, None),
    ];
    let mut out = Vec::new();
    for (id, url, scheme) in cases {
        let check = am_app::key_use::check(places, id);
        let sent = outcome(&egress, &transport, id, url, scheme).await;
        match (&check, &sent) {
            (Ok(_), Ok(line)) => out.push(format!("{id}: {line}")),
            (Err(refused), Err(words)) => {
                let expected = refused.words(id);
                assert!(
                    words.contains(&expected),
                    "{id}: the refusal carries the check's words\n  sent: {words}\n  check: {expected}"
                );
                out.push(format!("{id}: refused: {expected}"));
            }
            (Ok(_), Err(words)) => panic!("{id}: the check passes, send refused: {words}"),
            (Err(refused), Ok(line)) => panic!(
                "{id}: the check refuses ({}), send let it through: {line}",
                refused.words(id)
            ),
        }
    }
    out
}

/// Row 43 (DR-086: "its answers unchanged"): over the real directory and
/// user store, `send`'s answer for each Account is the Key-use check's
/// answer: `lab` (keyless) through with no credential, `cloud` (keyed)
/// through with its key, `ghost` (not in the file) refused in the check's
/// words, and every Account refused in the check's words while the file
/// holds bytes the app did not write. The answers on the indexed (v3)
/// store and on the same store at v2, read by story 12's scan, are the
/// same.
#[tokio::test(flavor = "multi_thread")]
async fn key_use_answers_are_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let (places, keychain) = this_mac(tmp.path()).await;

    let current = answers(&places, &keychain).await;
    assert!(
        current[0].starts_with("lab: 200 127.0.0.1:8080 false"),
        "{current:?}"
    );
    assert!(current[1].starts_with("cloud: 200 "), "{current:?}");
    assert!(
        current[1].ends_with(" true"),
        "the key is sent: {current:?}"
    );
    assert!(current[2].starts_with("ghost: refused: "), "{current:?}");

    downgrade_to_v2(&places);
    assert_eq!(
        answers(&places, &keychain).await,
        current,
        "a v2 store, read by the scan, answers alike"
    );

    // A file changed outside the app (no write in flight): every Account
    // is refused, in the check's words, on either store.
    let file = places.user.accounts_file();
    let original = std::fs::read(&file).unwrap();
    let mut edited = original.clone();
    edited.extend_from_slice(b"# edited by hand\n");
    std::fs::write(&file, &edited).unwrap();
    let outside = answers(&places, &keychain).await;
    assert!(
        outside[..2].iter().all(|a| a.contains("refused")),
        "{outside:?}"
    );
    std::fs::write(&file, &original).unwrap();
    assert_eq!(answers(&places, &keychain).await, current);
}

// ------------------------------------------------------------- owner Q5

/// The user store's pre-migration copies (`user-<UTC>-v2.db`).
fn backups(places: &Places) -> Vec<PathBuf> {
    let dir = places.user.backups_pre_migration();
    if !dir.exists() {
        return Vec::new();
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            name.starts_with("user-") && name.ends_with("-v2.db")
        })
        .collect();
    found.sort();
    found
}

/// Each Account's Key-use answer: its endpoint and key state, or the
/// refusal's words.
fn checks(places: &Places, ids: &[&str]) -> Vec<Result<String, String>> {
    ids.iter()
        .map(|id| {
            am_app::key_use::check(places, id)
                .map(|c| format!("{:?} {:?}", c.endpoint(), c.key))
                .map_err(|r| r.words(id))
        })
        .collect()
}

/// Owner Q5 (2026-11-30: "a test proves the backup opens with every
/// Account"): `lab` (keyless) and `cloud` (keyed) are confirmed on a v2
/// user store. The next write, `agentic accounts add` of a third Account,
/// migrates the store to v3 after AD-7's copy, and both still pass the
/// check. The copy, put back as `user.db` in a fresh app data dir beside
/// the Accounts file as it was before that write, opens at version 2, and
/// the check gives each Account the very answer it gave before; the
/// Account added after the copy is not in it. Today nothing migrates, so
/// no copy is taken.
#[tokio::test(flavor = "multi_thread")]
async fn the_pre_migration_backup_opens_with_every_account_on_this_mac() {
    let tmp = tempfile::tempdir().unwrap();
    let (places, keychain) = this_mac(&tmp.path().join("mac")).await;
    let ids = ["lab", "cloud"];
    let before = checks(&places, &ids);
    assert!(
        before.iter().all(Result::is_ok),
        "setup: both confirmed: {before:?}"
    );
    let file_before = std::fs::read(places.user.accounts_file()).unwrap();
    downgrade_to_v2(&places);

    add_keyless(&places, &keychain, "lab2", "http://127.0.0.1:9090/v1").await;
    assert_eq!(
        user_version(&places.user.user_db()),
        3,
        "the next accounts write migrates the user store to v3"
    );
    assert_eq!(
        checks(&places, &ids),
        before,
        "the migrated store answers alike"
    );
    let copies = backups(&places);
    assert_eq!(copies.len(), 1, "AD-7's pre-migration copy: {copies:?}");

    let fresh = places_in(&tmp.path().join("restored"));
    std::fs::create_dir_all(fresh.user.dir()).unwrap();
    std::fs::set_permissions(fresh.user.dir(), std::fs::Permissions::from_mode(0o700)).unwrap();
    // A stream copy (story 1.13: never `std::fs::copy`).
    am_testkit::stream_copy_file(&copies[0], &fresh.user.user_db());
    std::fs::write(fresh.user.accounts_file(), &file_before).unwrap();
    for path in [fresh.user.user_db(), fresh.user.accounts_file()] {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(user_version(&fresh.user.user_db()), 2);
    assert_eq!(
        checks(&fresh, &ids),
        before,
        "the copy opens with every Account"
    );
    assert!(
        am_app::key_use::check(&fresh, "lab2").is_err(),
        "the Account added after the copy is not in it"
    );
    assert_eq!(
        user_version(&fresh.user.user_db()),
        2,
        "the check reads the copy and never migrates it"
    );
}

// ------------------------------------------------- review round 1, W4

/// Review round 1, W4 (S4, C5; DR-086): the Key-use check `agentic run`
/// makes while it plans (`plan_of`, for each keyless Account a step runs
/// on) waits for a held `user.lock` off the async worker too. A writer
/// holds the lock with a write in flight; `agentic run` on a step on the
/// keyless `lab` runs on a current-thread runtime beside a ticker task,
/// which keeps ticking (at least ten 10 ms ticks after the run began) while
/// the lock is held. The writer releases once the ticker has advanced
/// twelve times since the run began, or at a 5 s ceiling: everything the
/// run does before the check is synchronous on the worker, so those ticks
/// fall while the check waits. A `plan_of` that calls the check on the
/// worker, which `thread::sleep`s, stalls the ticker until the release.
///
/// How the run ends is not this test's point: when the writer puts the
/// file back, the run either succeeds or is refused because the Accounts
/// file changed while it was planned; either is accepted.
#[test]
fn plan_of_key_use_does_not_block_the_runtime_while_the_lock_is_held() {
    let tmp = tempfile::tempdir().unwrap();
    let setup = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (places, _keychain) = setup.block_on(this_mac(tmp.path()));
    drop(setup);

    // A project with one step on the keyless `lab`.
    let root = tmp.path().join("project");
    for (rel, text) in [
        (
            "company.yaml",
            "schema_version: 2\nname: Lab\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n",
        ),
        (
            "seats/alpha.md",
            "---\nschema_version: 2\nname: Alpha\nrole: Writer\nteam: core\nmodel:\n  account: lab\n  model: qwen3.5:4b\n---\nAnswer briefly.\n",
        ),
        (
            "workflows/hello.yaml",
            "schema_version: 2\nname: Hello\nteam: core\nsteps:\n  - id: only\n    seat: alpha\n    instruction: Count to three.\n",
        ),
    ] {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let fake = am_testkit::FakeEgress::new();
    fake.replay(LAB_COMPLETIONS, "ollama/chat_thinking.sse");
    let run_once = |places: &Places, fake: &Arc<am_testkit::FakeEgress>| {
        let fake = fake.clone();
        let egress: am_app::cli::RunEgress = Arc::new(
            move |_d: Arc<dyn EgressDirectory>,
                  _s: Arc<dyn SecretStore>,
                  _a: Arc<dyn AuditSink>| { fake.clone() as Arc<dyn EgressClient> },
        );
        let ctx = am_app::cli::RunContext {
            places: places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: am_app::cli::wired_providers(egress),
            clock: am_testkit::FakeClock::at("2026-11-30T09:00:00Z"),
            limits: am_engine::limits::ExecLimits::new(),
            raw_stream: None,
        };
        let argv = vec![
            "hello".to_string(),
            "--project".to_string(),
            root.to_string_lossy().into_owned(),
        ];
        async move {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = first_load::run(&argv, ctx, &mut out, &mut err).await;
            (
                code,
                format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out),
                    String::from_utf8_lossy(&err)
                ),
            )
        }
    };

    // Setup: one run first, so the project's store exists and the run
    // under test opens it quickly.
    let setup = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (code, said) = setup.block_on(run_once(&places, &fake));
    assert_eq!(code, 0, "setup: the first run: {said}");
    drop(setup);

    let file = places.user.accounts_file();
    let original = std::fs::read(&file).unwrap();
    let held: Arc<Mutex<Option<(Instant, Instant)>>> = Arc::default();
    let ticks = Arc::new(Mutex::new(Vec::<Instant>::new()));
    let began: Arc<Mutex<Option<Instant>>> = Arc::default();
    let barrier = Arc::new(Barrier::new(2));
    let writer = {
        let (barrier, layout, file, original, held, ticks, began) = (
            barrier.clone(),
            places.user.clone(),
            file.clone(),
            original.clone(),
            held.clone(),
            ticks.clone(),
            began.clone(),
        );
        std::thread::spawn(move || {
            let guard = UserStore::locked(&layout, Duration::from_secs(10)).unwrap();
            let mut in_flight = original.clone();
            in_flight.extend_from_slice(b"# a write in flight\n");
            std::fs::write(&file, &in_flight).unwrap();
            let from = Instant::now();
            barrier.wait();
            hold_until_ticked(&ticks, &began);
            std::fs::write(&file, &original).unwrap();
            let until = Instant::now();
            drop(guard);
            *held.lock().unwrap() = Some((from, until));
        })
    };
    barrier.wait();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (code, said, ticks, run_began) = rt.block_on(async {
        let ticker = {
            let ticks = ticks.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    ticks.lock().unwrap().push(Instant::now());
                }
            })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        let run_began = Instant::now();
        *began.lock().unwrap() = Some(run_began);
        let (code, said) = tokio::time::timeout(Duration::from_secs(15), run_once(&places, &fake))
            .await
            .expect("the run ends once the lock is released");
        ticker.abort();
        let ticks = ticks.lock().unwrap().clone();
        (code, said, ticks, run_began)
    });
    writer.join().unwrap();
    let (from, until) = held.lock().unwrap().expect("the writer held the lock");
    assert!(run_began >= from, "the run began while the lock was held");

    // The run's planning waited for the lock (it did not finish first).
    assert!(
        code == 0 || said.contains("this Mac's Accounts file changed while the run was planned"),
        "the run ends as today: exit {code}: {said}"
    );
    // While the lock was held after the run began, the runtime kept
    // ticking.
    let window_start = run_began;
    let during = ticks
        .iter()
        .filter(|t| **t >= window_start && **t <= until)
        .count();
    assert!(
        during >= 10,
        "the ticker advanced {during} times in the {:?} the lock was held while `agentic run` planned: {said}",
        until - window_start
    );
}
