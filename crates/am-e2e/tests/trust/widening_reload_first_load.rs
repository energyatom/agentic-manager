//! Trust test, story 4.18a (R18; AD-15, AD-16 "a runtime folder with no
//! approved grant set holds its first load"; Sofia REPLAN 2026-11-21): a
//! project opened on this Mac with no approved set is held until a person
//! confirms it, except a project the app itself made, whose `ConfigCreate`
//! of `company.yaml` is the baseline.
//!
//! - The sample company (its folder and report flow named in
//!   `fixtures/templates/sample.json`, never here) copied into an empty
//!   runtime folder: `agentic run` is refused naming every grant (each
//!   sentence `held_widenings` gives against the empty grant set), zero
//!   runs; once the owner confirms the first load, the start is not held.
//! - The drop-folder fixture opened with no set: `agentic sources load`
//!   is held and loads nothing; after the confirmation it loads.
//! - A `ConfigCreate` of `company.yaml` in a blank folder writes version 1
//!   (`create`, that file alone); a later confirmed seat create follows as
//!   version 2 (`apply`); the project is not held.
//!
//! The API pinned is in `support/grant.rs`. No model, no network. Written
//! before the record and the hold exist.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_config::{ConfigCreate, ConfigWriter, held_widenings};
use am_domain::widening::WideningConsent;
use am_store::{GrantReason, Store, StoreConfigHistory};
use grant::*;

fn repo(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

/// The sample's folder and its report flow, read from the fixture that
/// keeps the sample's ids out of `crates/`.
fn sample() -> (PathBuf, String) {
    let text = std::fs::read_to_string(repo("fixtures/templates/sample.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let folder = repo(&format!(
        "templates/samples/{}",
        v["sample"].as_str().unwrap()
    ));
    let flow = v["report_flow"]["workflow"].as_str().unwrap().to_string();
    (folder, flow)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sample_company_is_held_on_its_first_load_until_the_owner_confirms() {
    let (folder, flow) = sample();
    let cli = support::cli();
    let root = cli.copy_from(&folder);
    cli.open_once(&root);
    let db = cli.db(&root);
    assert!(approved(&db).is_none(), "no set: the first load");

    let grants = held_widenings(&root, None, &snapshot_now(&root));
    assert!(!grants.is_empty(), "the sample grants something");
    let ran = cli.run(&root, &flow, refusing()).await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    let all = ran.all();
    assert!(held(&all), "{all}");
    for w in &grants {
        assert!(
            all.contains(&w.sentence),
            "the refusal names `{}`:\n{all}",
            w.sentence
        );
    }
    assert_eq!(runs(&db), 0, "zero runs");
    assert!(approved(&db).is_none(), "a start writes no set");

    assert_eq!(confirm_first_load(&cli, &root), 1);
    assert_eq!(approved(&db).unwrap().reason, GrantReason::FirstLoad);
    let ran = cli.run(&root, &flow, refusing()).await;
    assert!(!held(&ran.all()), "not held once confirmed:\n{}", ran.all());
}

#[tokio::test]
async fn a_drop_folder_load_is_held_on_the_first_load() {
    const SOURCE: &str = "drops";
    let env = drop_rig::Env::new();
    env.put(SOURCE, "one.txt", b"first dropped words\n");
    let ran = env.load(SOURCE).await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    assert!(held(&ran.all()), "{}", ran.all());
    assert!(env.records(SOURCE).is_empty(), "nothing loaded");
    assert_eq!(
        env.names(&env.drop_dir(SOURCE)),
        vec!["one.txt".to_string()]
    );

    let store = Store::open(&env.layout.state_db()).unwrap();
    approve(&store, &env.root, GrantReason::FirstLoad);
    drop(store);
    let ran = env.load(SOURCE).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.records(SOURCE).len(), 1);
}

/// What the scheduled fixture holds, as files a person creates one by one.
fn fixture_file(rel: &str) -> Vec<u8> {
    std::fs::read(am_testkit::fixture("projects/scheduled").join(rel)).unwrap()
}

/// A create through the writer, confirmed with exactly what it widens.
fn create_confirmed(w: &ConfigWriter, file: &str) {
    let create = ConfigCreate {
        file: file.into(),
        bytes: fixture_file(file),
        audit: Vec::new(),
    };
    let found = w.classify_create(&create).unwrap();
    if found.is_empty() {
        w.create(support::owner(), create).unwrap();
    } else {
        w.create_confirmed(support::owner(), create, &WideningConsent::listed(&found))
            .unwrap();
    }
}

#[test]
fn a_config_create_of_company_yaml_is_the_baseline_and_is_not_held() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("blank");
    std::fs::create_dir(&root).unwrap();
    let rt = dir.path().join("rt");
    server::private_dir(&rt);
    let db = rt.join("state.db");
    let store = Store::open(&db).unwrap();
    let history = Arc::new(StoreConfigHistory::new(&store).unwrap());
    let w = ConfigWriter::open(&root, history).unwrap();

    create_confirmed(&w, "company.yaml");
    let set = approved(&db).expect("the create's baseline");
    assert_eq!((set.version, set.reason), (1, GrantReason::Create));
    assert_eq!(
        set.files.keys().cloned().collect::<Vec<_>>(),
        vec!["company.yaml".to_string()]
    );

    create_confirmed(&w, SEAT);
    create_confirmed(&w, "workflows/hello.yaml");
    let set = approved(&db).unwrap();
    assert_eq!((set.version, set.reason), (3, GrantReason::Apply));
    assert_eq!(set.files, files_now(&root));

    let snap = snapshot_now(&root);
    assert_eq!(held_widenings(&root, Some(&set.files), &snap), vec![]);
    am_app::grant_hold::check(&store, &root, &snap, "Nothing was started.")
        .expect("a project the app made is not held");
}
