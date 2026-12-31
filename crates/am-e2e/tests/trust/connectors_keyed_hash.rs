//! Story 5.55 trust test (DR-603, the owner's rule in DR-598): the audit
//! entries of a Source's load never hold a plain hash of the loaded file. A
//! list of pasted links can hold tokens, and whoever reads the log could test
//! a guess against a plain hash of it.
//!
//! - Each of the six entries that name a file's content (claimed, stored,
//!   failed, not started, cleaned up, released) holds the project's keyed
//!   hash, the one the paste's own entry has.
//! - The working tables keep the plain hash, so a file is still loaded once.
//! - A key that cannot be read stops the load before it claims anything.
//!
//! No network, no model.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

use am_app::extract::IsolatedCommand;
use am_domain::{
    Acquired, Acquisition, Actor, CleanupDone, CleanupPolicy, Connector, KeptCopy, LoadLimits,
    SourceSpec,
};
use am_engine::sources::{LoadDeps, StopMark, run_load};
use am_store::audit_key::AuditKey;
use am_testkit::FakeTerminal;
use drop_rig::{Env, Ran, sha256};
use serde_json::Value;

const KEYED: &str = "content_hmac_sha256";
const LIST: &str = "https://site-a.example/one?token=c25unit-CANARY-0123\n";
const STUBBORN: &str = "https://site-a.example/two?token=c25unit-CANARY-4567\n";
/// Every entry of a load that names a file's content.
const SIX: [&str; 6] = [
    "load.claimed",
    "load.record_stored",
    "load.claim_failed",
    "load.start_failed",
    "load.cleanup_ran",
    "load.held_released",
];

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// Pastes `list` for the seat that owns `source`, as the seat's card does.
fn paste(env: &Env, source: &str, list: &str) -> String {
    let opened = env.open();
    let store = Arc::new(opened.store.handle());
    let editor = am_app::config_edit::open_on_this_mac(&env.places, &env.root, &store);
    let desk = am_app::access_desk::desk(am_app::access_desk::AccessDeskParts {
        places: env.places.clone(),
        root: env.root.clone(),
        store,
        editor,
    });
    let done = desk
        .paste_links(owner(), "keeper", source, list)
        .unwrap_or_else(|e| panic!("{}", e.words));
    drop_rig::settle(&env.drop_dir(source).join(&done.file));
    done.file
}

/// A parser that is killed before it begins on a file.
fn never_starts(env: &Env) -> IsolatedCommand {
    IsolatedCommand::for_tests(
        "/bin/sh".into(),
        vec!["-c".into(), "kill -KILL $$".into()],
        env.helper.clone(),
    )
    .unwrap()
}

async fn load(env: &Env, args: &[&str], extract: IsolatedCommand) -> Ran {
    let args: Vec<&str> = ["load"].iter().chain(args).copied().collect();
    let term = FakeTerminal::new();
    env.sources(&args, Ok(extract), term, drop_rig::no_network())
        .await
}

/// Three loads that cannot start the parser on what waits in `source`.
async fn held(env: &Env, source: &str) {
    for _ in 0..3 {
        let ran = load(env, &[source], never_starts(env)).await;
        assert_eq!(ran.code, 1, "{}", ran.all());
    }
    assert_eq!(env.reader().held_files(source).unwrap().len(), 1);
}

fn export(env: &Env) -> Vec<u8> {
    let mut out = Vec::new();
    env.reader().export_audit_jsonl(&mut out).unwrap();
    out
}

/// The entries that name a file's content, oldest first; the chain holds.
fn entries(env: &Env) -> Vec<Value> {
    assert_eq!(env.reader().verify_audit_chain().unwrap(), None);
    let log = export(env);
    am_store::verify_jsonl(log.as_slice()).unwrap();
    String::from_utf8(log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|e| SIX.contains(&e["action"].as_str().unwrap()))
        .collect()
}

fn keyed(env: &Env, text: &str) -> String {
    let key = AuditKey::open(&env.layout).unwrap();
    key.tag_content(text.as_bytes())
}

fn sql(env: &Env, text: &str) {
    let db = rusqlite::Connection::open(env.layout.state_db()).unwrap();
    assert!(db.execute(text, []).unwrap() > 0, "{text}");
}

fn holds(place: &[u8], what: &[u8]) -> bool {
    place.windows(what.len()).any(|w| w == what)
}

/// Two pasted lists go through a load that stores one and cleans up after
/// it, loads whose parser never starts, and a release: every one of the six
/// entries is written, and none has a plain hash.
#[tokio::test]
async fn a_loaded_list_leaves_no_plain_hash_in_the_log() {
    let env = Env::confirmed();
    let logger = am_app::logging::Logger::new(Box::new(std::io::sink()));
    logger.open_file(&env.layout).unwrap();
    let _default = tracing::subscriber::set_default(logger.clone());
    tracing::info!("the log is open");

    let mut said = String::new();
    paste(&env, "drops", LIST);
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    said.push_str(&ran.all());
    paste(&env, "drops", STUBBORN);
    held(&env, "drops").await;
    let parser = drop_rig::isolated(&env.helper);
    let ran = load(&env, &["drops", "--retry-held"], parser).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    said.push_str(&ran.all());
    assert_eq!(env.records("drops").len(), 2);

    let (list, stubborn) = (keyed(&env, LIST), keyed(&env, STUBBORN));
    let found = entries(&env);
    let written: BTreeSet<&str> = found
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert_eq!(written, BTreeSet::from(SIX), "each is written");
    for e in &found {
        assert!(e["args"].get("sha256").is_none(), "{e}");
        let tag = e["args"][KEYED].as_str().unwrap_or_else(|| panic!("{e}"));
        assert!(tag == list || tag == stubborn, "{e}");
    }
    let of = |action: &str, tag: &str| {
        let one = |e: &&Value| e["action"] == action && e["args"][KEYED] == tag;
        found.iter().filter(one).count()
    };
    assert_eq!(of("load.claimed", &list), 1);
    assert_eq!(of("load.claimed", &stubborn), 4);
    assert_eq!(of("load.claim_failed", &stubborn), 3);
    assert_eq!(of("load.start_failed", &stubborn), 3);
    assert_eq!(of("load.held_released", &stubborn), 1);
    for tag in [&list, &stubborn] {
        assert_eq!(of("load.record_stored", tag), 1);
        assert_eq!(of("load.cleanup_ran", tag), 1);
    }

    let log = export(&env);
    let app_log = std::fs::read_dir(env.layout.dir())
        .unwrap()
        .chain(std::fs::read_dir(env.layout.logs()).into_iter().flatten())
        .map(|e| e.unwrap().path())
        .find(|p| p.ends_with(am_app::logging::LOG_FILE))
        .expect("the app's log");
    let app_log = std::fs::read(app_log).unwrap();
    assert!(holds(&app_log, b"the log is open"));
    for text in [LIST, STUBBORN] {
        // The paste's own entry has the same hash: one content, one name.
        assert!(holds(&log, keyed(&env, text).as_bytes()));
        let plain = sha256(text.as_bytes());
        assert!(!holds(&log, plain.as_bytes()), "a plain hash in the export");
        assert!(!holds(&app_log, plain.as_bytes()), "and in the app's log");
        assert!(!said.contains(&plain), "{said}");
    }
    let key = std::fs::read(env.layout.audit_target_key()).unwrap();
    let key_hex = hex::encode(&key);
    let db = std::fs::read(env.layout.state_db()).unwrap();
    for place in [&log, &app_log, &db, &said.clone().into_bytes()] {
        assert!(!holds(place, &key) && !holds(place, key_hex.as_bytes()));
    }

    // The working tables keep the plain hash: the same list is not loaded
    // again.
    let claims = env.reader().processed_files("drops").unwrap();
    let plain: BTreeSet<String> = claims.into_iter().map(|c| c.sha256).collect();
    let both = [LIST, STUBBORN].map(|text| sha256(text.as_bytes()));
    assert_eq!(plain, BTreeSet::from(both));
    env.put("drops", "again.txt", LIST.as_bytes());
    let again = env.load("drops").await;
    assert!(again.out.contains("loaded already"), "{}", again.all());
    assert_eq!(env.records("drops").len(), 2);
    assert_eq!(entries(&env).len(), found.len());
}

/// One content has one hash in a project, whatever its name, its Source and
/// its kind of record, and another one in another project.
#[tokio::test]
async fn one_content_has_one_hash_in_a_project_and_another_elsewhere() {
    let hashes = async || {
        let env = Env::confirmed();
        env.put("drops", "a.txt", LIST.as_bytes());
        env.put("kept", "b.png", LIST.as_bytes());
        for source in ["drops", "kept"] {
            let ran = env.load(source).await;
            assert_eq!(ran.code, 0, "{}", ran.all());
        }
        let found = entries(&env);
        assert_eq!(found.len(), 6);
        let tags: BTreeSet<String> = found
            .iter()
            .map(|e| e["args"][KEYED].as_str().unwrap_or("none").to_string())
            .collect();
        assert_eq!(tags, BTreeSet::from([keyed(&env, LIST)]));
        tags
    };
    assert_ne!(hashes().await, hashes().await);
}

/// The two entries a load writes for what an earlier one left: a cleanup that
/// was owed, and a claim interrupted twice.
#[tokio::test]
async fn what_a_broken_off_load_left_is_named_by_the_keyed_hash() {
    let env = Env::confirmed();
    env.put("kept", "a.txt", LIST.as_bytes());
    assert_eq!(env.load("kept").await.code, 0);
    sql(&env, "UPDATE pending_cleanups SET ran = NULL");
    let before = entries(&env).len();
    let ran = env.load("kept").await;
    assert!(ran.out.contains("cleanup runs now"), "{}", ran.all());

    env.put("kept", "b.txt", STUBBORN.as_bytes());
    let ran = load(&env, &["kept"], never_starts(&env)).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    sql(
        &env,
        "UPDATE processed_files SET state = 'claimed', claims = 2, retry = 0, reason = NULL WHERE state = 'failed'",
    );
    let ran = env.load("kept").await;
    assert!(ran.out.contains("interrupted twice"), "{}", ran.all());

    let after = entries(&env).split_off(before);
    let (first, last) = (&after[0], &after[after.len() - 1]);
    assert_eq!(first["action"], "load.cleanup_ran");
    assert_eq!(first["args"][KEYED], keyed(&env, LIST), "{first}");
    assert_eq!(last["action"], "load.claim_failed");
    assert_eq!(last["args"][KEYED], keyed(&env, STUBBORN), "{last}");
    assert!(after.iter().all(|e| e["args"].get("sha256").is_none()));
}

/// A drop folder whose files are written to right after they are listed.
struct Changing {
    inner: am_connectors::LocalRepository,
    file: PathBuf,
}

impl Connector for Changing {
    fn kind(&self) -> &'static str {
        self.inner.kind()
    }
    fn acquire(&self) -> Result<Acquisition, String> {
        let found = self.inner.acquire()?;
        std::fs::write(&self.file, "written to since\n").unwrap();
        Ok(found)
    }
    fn read(&self, item: &Acquired, max: u64) -> Result<Vec<u8>, String> {
        self.inner.read(item, max)
    }
    fn read_into(&self, item: &Acquired, out: &mut dyn std::io::Write) -> Result<(), String> {
        self.inner.read_into(item, out)
    }
    fn keep_copy(&self, item: &Acquired) -> Result<KeptCopy, String> {
        self.inner.keep_copy(item)
    }
    fn forget_copy(&self, copy: &KeptCopy) -> Result<(), String> {
        self.inner.forget_copy(copy)
    }
    fn cleanup(&self, item: &Acquired, policy: CleanupPolicy) -> Result<CleanupDone, String> {
        self.inner.cleanup(item, policy)
    }
}

/// A file that no longer has the listed content gets no hash: it is not
/// claimed, and a cleanup owed on it stays owed. The load says so.
#[tokio::test]
async fn a_file_that_changed_since_it_was_listed_is_not_claimed() {
    let env = Env::confirmed();
    let file = env.put("kept", "a.txt", LIST.as_bytes());
    let load = async || {
        let opened = env.open();
        let deps = LoadDeps {
            connector: Arc::new(Changing {
                inner: am_connectors::LocalRepository::new(&env.layout, "kept"),
                file: file.clone(),
            }),
            extract: am_app::extract::file_extract(
                &drop_rig::isolated(&env.helper),
                &env.drop_dir("kept"),
            ),
            key: AuditKey::open(&env.layout).unwrap(),
        };
        let spec = SourceSpec {
            id: "kept".into(),
            connector: "local-repository".into(),
            owner_seat: "keeper".into(),
            cleanup: CleanupPolicy::Keep,
            table_output: false,
            limits: LoadLimits::default(),
        };
        let mark = StopMark::now(&opened.store).unwrap();
        run_load(&opened.store, owner(), &spec, &deps, mark)
            .await
            .unwrap()
    };
    let ended = load().await;
    assert_eq!((ended.status.as_str(), ended.failed), ("failed", 1));
    assert!(ended.lines[0].contains("it changed"), "{:?}", ended.lines);
    assert!(env.reader().processed_files("kept").unwrap().is_empty());
    assert_eq!(entries(&env), Vec::<Value>::new());

    drop_rig::settle(&file);
    assert_eq!(env.load("kept").await.code, 0);
    sql(&env, "UPDATE pending_cleanups SET ran = NULL");
    let before = entries(&env).len();
    let ended = load().await;
    assert_eq!((ended.status.as_str(), ended.failed), ("succeeded", 0));
    assert!(
        ended.lines[0].contains("its cleanup waits"),
        "{:?}",
        ended.lines
    );
    assert_eq!(entries(&env).len(), before);
}

/// A held file that is gone has no bytes to hash: its release says so, and
/// has no plain hash in its place.
#[tokio::test]
async fn the_release_of_a_file_that_is_gone_has_no_hash() {
    let env = Env::confirmed();
    let path = env.put("drops", "gone.txt", STUBBORN.as_bytes());
    held(&env, "drops").await;
    std::fs::remove_file(path).unwrap();
    let parser = drop_rig::isolated(&env.helper);
    let ran = load(&env, &["drops", "--retry-held"], parser).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let found = entries(&env);
    let released = found.last().unwrap();
    assert_eq!(released["action"], "load.held_released");
    assert_eq!(released["args"].get(KEYED), Some(&Value::Null));
    assert!(released["args"].get("sha256").is_none(), "{released}");
    assert!(!holds(
        &export(&env),
        sha256(STUBBORN.as_bytes()).as_bytes()
    ));
}

/// With a key that others can read, or that is not whole, nothing is claimed,
/// released or written; the words name the file and nothing of the key.
#[tokio::test]
async fn a_key_that_cannot_be_read_stops_the_load() {
    let env = Env::confirmed();
    let path = env.put("drops", "list.txt", STUBBORN.as_bytes());
    held(&env, "drops").await;
    AuditKey::open(&env.layout).unwrap();
    let key = env.layout.audit_target_key();
    let whole = std::fs::read(&key).unwrap();
    let before = export(&env);
    let mode = |mode| std::fs::set_permissions(&key, std::fs::Permissions::from_mode(mode));
    for (case, bytes, bits) in [
        ("open to others", &whole[..], 0o644),
        ("cut", &whole[..7], 0o600),
    ] {
        std::fs::write(&key, bytes).unwrap();
        mode(bits).unwrap();
        for args in [&["drops"][..], &["drops", "--retry-held"]] {
            let ran = load(&env, args, drop_rig::isolated(&env.helper)).await;
            assert_eq!(ran.code, 1, "{case}: {}", ran.all());
            assert!(
                ran.err.contains("audit-target.key"),
                "{case}: {}",
                ran.all()
            );
            assert!(
                ran.err.contains("Nothing was loaded"),
                "{case}: {}",
                ran.all()
            );
            assert!(!ran.all().contains(&hex::encode(&whole)), "{case}");
        }
        assert_eq!(std::fs::read(&key).unwrap(), bytes, "{case}: left as it is");
    }
    assert_eq!(export(&env), before, "nothing was written");
    assert!(path.exists());
    std::fs::write(&key, &whole).unwrap();
    mode(0o600).unwrap();
    let parser = drop_rig::isolated(&env.helper);
    let ran = load(&env, &["drops", "--retry-held"], parser).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.records("drops").len(), 1);
}

/// An entry of an older version, with a plain hash, stays as it is and
/// verifies beside the new ones.
#[tokio::test]
async fn an_entry_of_an_older_version_still_verifies() {
    let env = Env::confirmed();
    let plain = sha256(b"loaded before\n");
    {
        let opened = env.open();
        let old = am_store::WriteCommand::Audit {
            action: "load.claimed".into(),
            target: "an-older-run".into(),
            outcome: "ok".into(),
            hash: Some(plain.clone()),
            args: Default::default(),
        };
        opened.store.writer().exec(owner(), old).unwrap();
    }
    env.put("drops", "list.txt", LIST.as_bytes());
    assert_eq!(env.load("drops").await.code, 0);
    let found = entries(&env);
    assert_eq!(found.len(), 4);
    assert_eq!(found[0]["args"]["sha256"], plain.as_str());
    assert_eq!(found[1]["args"][KEYED], keyed(&env, LIST));
}
