//! Story 4.17 (AD-15 *Record*, *Change*; DR-189, DR-312; part a), T6: the
//! user Accounts file's writer classifies every write. An Account added,
//! its provider or `base_url` changed (a path-only change included), and
//! its key state flipped either way are widening; the typed id stands in
//! for the confirm token only for that one Account. Written first.
//!
//! Story 5.5b (DR-400): the classifier is given the Accounts whose calls stay
//! on this Mac, before and after (`Patch::with_local_accounts`); it knows no
//! destination of its own. A linked folder on a seat of such an Account sends
//! no file off this Mac; without that word, or with a cloud model, it does.
#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use am_config::{
    ConfigCreate, ConfigWriter, KeyState, Patch, USER_ACCOUNTS_FILE, WriteError, accounts_file,
    add_account_edit, change_account_edit, grant_files, held_widenings, held_widenings_with,
    new_accounts_file,
};
use am_domain::Actor;
use am_domain::widening::{Widening, WideningConsent};
use am_testkit::InMemoryConfigHistory;
use common::{copy_of, edit, snapshot};

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn typed(id: &str) -> WideningConsent {
    WideningConsent::typed_account_ids([id.to_string()])
}

/// A user writer whose file holds the keyed Account `cloud`.
fn with_cloud() -> (tempfile::TempDir, ConfigWriter) {
    let dir = tempfile::tempdir().unwrap();
    let w = ConfigWriter::for_user_accounts(dir.path(), Arc::new(InMemoryConfigHistory::default()))
        .unwrap();
    let bytes = new_accounts_file("cloud", "anthropic", None, None, KeyState::Stored).unwrap();
    let create = ConfigCreate {
        file: USER_ACCOUNTS_FILE.into(),
        bytes,
        audit: Vec::new(),
    };
    // The first add is a widening too.
    let found = w.classify_create(&create).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind.as_str(), "account_added");
    assert_eq!(found[0].subject, "cloud");
    assert!(matches!(
        w.create(owner(), create.clone()).unwrap_err(),
        WriteError::Widening { .. }
    ));
    w.create_confirmed(owner(), create, &typed("cloud"))
        .unwrap();
    (dir, w)
}

#[test]
fn an_account_added_needs_its_own_typed_id() {
    let (dir, w) = with_cloud();
    let now = accounts_file(dir.path());
    let add = add_account_edit(&now, "oa", "openai", None, None, KeyState::Stored);
    let built_on = now.sha256.clone().unwrap();
    let err = w
        .apply_with_audit(owner(), add.clone(), &built_on, Vec::new())
        .unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
    let err = w
        .apply_with_audit_confirmed(owner(), add.clone(), &built_on, Vec::new(), &typed("cloud"))
        .unwrap_err();
    assert!(
        matches!(err, WriteError::Widening { .. }),
        "another Account's id: {err}"
    );
    w.apply_with_audit_confirmed(owner(), add, &built_on, Vec::new(), &typed("oa"))
        .unwrap();
}

#[test]
fn a_base_url_path_change_is_a_new_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let w = ConfigWriter::for_user_accounts(dir.path(), Arc::new(InMemoryConfigHistory::default()))
        .unwrap();
    let bytes = new_accounts_file(
        "compat",
        "openai-compatible",
        None,
        Some("https://models.example.org/v1"),
        KeyState::Stored,
    )
    .unwrap();
    w.create_confirmed(
        owner(),
        ConfigCreate {
            file: USER_ACCOUNTS_FILE.into(),
            bytes,
            audit: Vec::new(),
        },
        &typed("compat"),
    )
    .unwrap();
    let now = accounts_file(dir.path());
    let change = change_account_edit(
        &now,
        "compat",
        "openai-compatible",
        Some("https://models.example.org/other/v1"),
        KeyState::Stored,
    )
    .unwrap();
    let found = w.classify_edit(&change).unwrap();
    assert!(
        found
            .iter()
            .any(|f| f.kind.as_str() == "account_moved" && f.subject == "compat"),
        "{found:?}"
    );
}

#[test]
fn a_key_state_flip_is_widening_both_ways() {
    let (dir, w) = with_cloud();
    let path = dir.path().join(USER_ACCOUNTS_FILE);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("secret_ref"), "{text}");
    // Keyed to keyless: the `secret_ref` line removed.
    let edit = am_config::ConfigEdit {
        file: USER_ACCOUNTS_FILE.into(),
        ops: vec![am_config::EditOp::Remove {
            path: vec!["accounts".into(), "0".into(), "secret_ref".into()],
        }],
        body: None,
    };
    let found = w.classify_edit(&edit).unwrap();
    assert!(
        found
            .iter()
            .any(|f| f.kind.as_str() == "account_key_state" && f.subject == "cloud"),
        "{found:?}"
    );
}

// -------------------------------------------- on this Mac, or not (DR-400)

const SEAT: &str = "seats/alpha.md";
const LOCAL_MODEL: &str = "model:\n  account: local-lmstudio\n  model: example-local\n";
const FOLDER: &str = "folders:\n  - id: work\n    path: files/in\n    access: read\n";
/// The keyless Account of a server on this Mac.
const BENCH: &str = "bench";

fn bench(model: &str) -> String {
    format!("model:\n  account: {BENCH}\n  model: {model}\n")
}

/// The `scheduled` fixture, its one seat with these front matter lines in
/// place of its model's.
fn seat_with(lines: &str) -> tempfile::TempDir {
    let p = copy_of("scheduled");
    std::fs::create_dir_all(p.path().join("files/in")).unwrap();
    edit(p.path(), SEAT, LOCAL_MODEL, lines);
    p
}

fn on_this_mac(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

/// What holds the project at `root`, approved as `approved`, with these
/// Accounts on this Mac before and after.
fn held(
    root: &Path,
    approved: &std::collections::BTreeMap<String, Vec<u8>>,
    before: &[&str],
    after: &[&str],
) -> Vec<Widening> {
    let patch = Patch::plain().with_local_accounts(on_this_mac(before), on_this_mac(after));
    held_widenings_with(root, Some(approved), &snapshot(root), &patch)
}

fn files_leave(found: &[Widening]) -> bool {
    found.iter().any(|w| w.kind.as_str() == "folder_to_cloud")
}

/// A folder linked to a seat on `bench`: its files stay here when `bench` is
/// confirmed on this Mac, and only then. It is still a linked folder.
#[test]
fn a_folder_on_a_confirmed_server_of_this_mac_sends_nothing_away() {
    let p = seat_with(&bench("example-local"));
    let root = p.path();
    let approved = grant_files(root);
    edit(root, SEAT, "model:\n", &format!("{FOLDER}model:\n"));

    let here = held(root, &approved, &[BENCH], &[BENCH]);
    assert!(!files_leave(&here), "{here:#?}");
    assert!(
        here.iter().any(|w| w.kind.as_str() == "folder_linked"),
        "{here:#?}"
    );
    for after in [&[][..], &["another"]] {
        let away = held(root, &approved, after, after);
        assert!(files_leave(&away), "not confirmed ({after:?}): {away:#?}");
    }
    // With no word on it, as every other caller: off this Mac.
    let plain = held_widenings(root, Some(&approved), &snapshot(root));
    assert!(files_leave(&plain), "{plain:#?}");
}

/// A cloud model behind a server on this Mac is off this Mac all the same.
#[test]
fn a_cloud_tag_on_a_confirmed_server_of_this_mac_is_off_it() {
    for model in ["big:cloud", "big-cloud"] {
        let p = seat_with(&format!("{FOLDER}{LOCAL_MODEL}"));
        let root = p.path();
        let approved = grant_files(root);
        edit(root, SEAT, LOCAL_MODEL, &bench(model));
        let found = held(root, &approved, &[BENCH], &[BENCH]);
        assert!(files_leave(&found), "{model}: {found:#?}");
    }
}

/// A seat with a folder moved between this Mac's servers, as its model or as
/// its fallback: nothing leaves when `bench` is confirmed, all of it when not.
#[test]
fn a_seat_moved_to_a_confirmed_server_of_this_mac_keeps_its_files_here() {
    let fallback =
        format!("{LOCAL_MODEL}fallback:\n  - account: {BENCH}\n    model: example-local\n");
    for (place, to) in [("model", bench("example-local")), ("fallback", fallback)] {
        let p = seat_with(&format!("{FOLDER}{LOCAL_MODEL}"));
        let root = p.path();
        let approved = grant_files(root);
        edit(root, SEAT, LOCAL_MODEL, &to);
        let here = held(root, &approved, &[], &[BENCH]);
        assert!(!files_leave(&here), "{place}: {here:#?}");
        let away = held(root, &approved, &[], &[]);
        assert!(files_leave(&away), "{place}: {away:#?}");
    }
}

/// The Account moves, not the project: its files are as they were approved,
/// and what is read from the folder now leaves this Mac.
#[test]
fn an_account_that_moves_off_this_mac_takes_the_folder_with_it() {
    let p = seat_with(&format!("{FOLDER}{}", bench("example-local")));
    let root = p.path();
    let approved = grant_files(root);

    let moved = held(root, &approved, &[BENCH], &[]);
    let w = moved
        .iter()
        .find(|w| w.kind.as_str() == "folder_to_cloud")
        .unwrap_or_else(|| panic!("no folder_to_cloud: {moved:#?}"));
    assert_eq!((w.subject.as_str(), w.value.as_str()), ("alpha", "work"));
    assert!(w.sentence.contains("leave this Mac"), "{}", w.sentence);

    for (before, after) in [(&[BENCH][..], &[BENCH][..]), (&[], &[]), (&[], &[BENCH])] {
        let same = held(root, &approved, before, after);
        assert_eq!(same, vec![], "{before:?} to {after:?}");
    }
}
