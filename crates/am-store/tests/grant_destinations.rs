//! Story 4.18b (AD-15, AD-16, AD-17; DR-093, DR-100, DR-066): each version
//! of the approved grant set carries where the listed Accounts the project
//! uses send their calls (provider, scheme, host, port), as a person
//! approved them. Written before the record exists.
//!
//! The API these tests pin (plan, Boundaries):
//!
//! ```text
//! am_store::ApprovedDestination { account_id, provider, scheme, host, port: u16,
//!     path }   // review round 1 of PR 217: the base URL's path, no trailing `/`
//!     (Debug, Clone, PartialEq, Eq, PartialOrd, Ord)
//! Writer::approve_grant_set_with_destinations(by: Actor, GrantApproval,
//!     Vec<ApprovedDestination>) -> Result<u32, StoreError>     // only Actor::Human
//! Writer::approve_grant_set(by, GrantApproval)                 // carries the latest ones forward
//! Reader::approved_destinations() -> Result<Vec<ApprovedDestination>, StoreError>
//!     // the latest version's, sorted by id; refused when they do not match its hash
//! Reader::approved_destination_record() -> Result<Option<Vec<ApprovedDestination>>, StoreError>
//!     // review round 1 of PR 217: None for a version written before the record
//!     // (destinations_sha256 NULL); carried forward as none, never as an empty list
//! Reader::approved_grant_set_at(version: u32) -> Result<Option<ApprovedGrantSet>, StoreError>
//! ```
//!
//! An app write's follow-on (`apply`) carries the destinations forward; the
//! `create` baseline has none. Rows are append-only and checked by a hash.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use am_domain::{Actor, ConfigHistory, HistoryKind, HumanActor, NewIntent};
use am_store::{
    ApprovedDestination, GrantApproval, GrantReason, Store, StoreConfigHistory, StoreError,
};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};

const COMPANY: &[u8] = b"schema_version: 2\nname: Example\n";
const SEAT: &[u8] = b"---\nschema_version: 2\nname: S1\n---\nAnswer.\n";
const SEAT2: &[u8] = b"---\nschema_version: 2\nname: S1\n---\nAnswer briefly.\n";

fn person() -> Actor {
    HumanActor::new("owner", "Owner").into()
}

fn sys() -> Actor {
    Actor::System {
        component: "config-writer".into(),
    }
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn open() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    (dir, store)
}

fn files() -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        ("company.yaml".to_string(), COMPANY.to_vec()),
        ("seats/s1.md".to_string(), SEAT.to_vec()),
    ])
}

fn approval(reason: GrantReason) -> GrantApproval {
    GrantApproval {
        reason,
        files: files(),
        outside_edits: Vec::new(),
        widened: Vec::new(),
    }
}

fn dest(id: &str, host: &str, port: u16) -> ApprovedDestination {
    ApprovedDestination {
        account_id: id.into(),
        provider: "openai-compatible".into(),
        scheme: "https".into(),
        host: host.into(),
        port,
        path: "/v1".into(),
    }
}

fn two() -> Vec<ApprovedDestination> {
    vec![
        dest("zeta", "api.example.net", 443),
        dest("alpha", "api.example.com", 8443),
    ]
}

fn destinations(store: &Store) -> Vec<ApprovedDestination> {
    store.reader().unwrap().approved_destinations().unwrap()
}

#[test]
fn a_persons_approval_records_the_destinations_sorted_by_account() {
    let (_d, store) = open();
    let v = store
        .writer()
        .approve_grant_set_with_destinations(person(), approval(GrantReason::FirstLoad), two())
        .expect("the owner approves");
    assert_eq!(v, 1);
    let got = destinations(&store);
    let mut want = two();
    want.sort();
    assert_eq!(got, want);
    let set = store
        .reader()
        .unwrap()
        .approved_grant_set_at(1)
        .unwrap()
        .expect("version 1");
    assert_eq!(set.files, files());
    assert!(
        store
            .reader()
            .unwrap()
            .approved_grant_set_at(2)
            .unwrap()
            .is_none()
    );
}

#[test]
fn anyone_but_a_person_is_refused_and_nothing_is_written() {
    let (_d, store) = open();
    let err = store
        .writer()
        .approve_grant_set_with_destinations(sys(), approval(GrantReason::Reload), two())
        .unwrap_err();
    assert!(err.to_string().contains("only a person"), "{err}");
    assert!(
        store
            .reader()
            .unwrap()
            .approved_grant_set()
            .unwrap()
            .is_none()
    );
    assert!(destinations(&store).is_empty());
}

#[test]
fn a_plain_approval_carries_the_latest_destinations_forward() {
    let (_d, store) = open();
    store
        .writer()
        .approve_grant_set_with_destinations(person(), approval(GrantReason::FirstLoad), two())
        .unwrap();
    let v = store
        .writer()
        .approve_grant_set(person(), approval(GrantReason::Reload))
        .unwrap();
    assert_eq!(v, 2);
    let mut want = two();
    want.sort();
    assert_eq!(destinations(&store), want);
    // A later approval with its own list replaces them.
    store
        .writer()
        .approve_grant_set_with_destinations(
            person(),
            approval(GrantReason::Reload),
            vec![dest("alpha", "api.example.com", 9443)],
        )
        .unwrap();
    assert_eq!(
        destinations(&store),
        vec![dest("alpha", "api.example.com", 9443)]
    );
}

#[test]
fn a_store_with_no_set_has_no_destinations() {
    let (_d, store) = open();
    assert!(destinations(&store).is_empty());
}

#[test]
fn an_app_write_that_follows_carries_the_destinations_forward() {
    let (_d, store) = open();
    store
        .writer()
        .approve_grant_set_with_destinations(person(), approval(GrantReason::FirstLoad), two())
        .unwrap();
    let set = store
        .reader()
        .unwrap()
        .approved_grant_set()
        .unwrap()
        .unwrap();
    let history = StoreConfigHistory::new(&store).unwrap();
    let intent = NewIntent {
        file: "seats/s1.md".into(),
        kind: HistoryKind::Edit,
        ref_entry: None,
        before_sha256: sha(SEAT),
        after_sha256: sha(SEAT2),
        before: SEAT.to_vec(),
        after: SEAT2.to_vec(),
        diff: "-Answer.\n+Answer briefly.\n".into(),
        audit: Vec::new(),
        tracked_before_sha256: Some(set.hash.clone()),
    };
    let id = history.begin_intent(person(), intent).unwrap();
    history.commit_entry(person(), id).unwrap();
    let now = store
        .reader()
        .unwrap()
        .approved_grant_set()
        .unwrap()
        .unwrap();
    assert_eq!(now.version, 2, "the app write followed");
    assert_eq!(now.reason, GrantReason::Apply);
    let mut want = two();
    want.sort();
    assert_eq!(destinations(&store), want);
}

#[test]
fn a_destination_row_changed_outside_the_app_is_not_trusted() {
    let (dir, store) = open();
    store
        .writer()
        .approve_grant_set_with_destinations(person(), approval(GrantReason::FirstLoad), two())
        .unwrap();
    let c = Connection::open(dir.path().join("state.db")).unwrap();
    // Rows are append-only.
    assert!(
        c.execute(
            "UPDATE approved_destinations SET port = 1 WHERE account_id = 'alpha'",
            []
        )
        .is_err()
    );
    assert!(c.execute("DELETE FROM approved_destinations", []).is_err());
    // A row added to the version is caught by its hash.
    c.execute(
        "INSERT INTO approved_destinations (version, account_id, provider, scheme, host, port, path) VALUES (1, 'mallory', 'openai-compatible', 'https', 'evil.example', 443, '')",
        params![],
    )
    .unwrap();
    let err = store.reader().unwrap().approved_destinations().unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)), "{err}");
    assert!(err.to_string().contains("hash"), "{err}");
}

#[test]
fn the_audit_entry_counts_the_destinations() {
    let (_d, store) = open();
    store
        .writer()
        .approve_grant_set_with_destinations(person(), approval(GrantReason::FirstLoad), two())
        .unwrap();
    let mut out = Vec::new();
    store
        .reader()
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    let text = String::from_utf8(out).unwrap();
    let line = text
        .lines()
        .find(|l| l.contains("config.grants_approved"))
        .expect("the approval's entry");
    assert!(line.contains("\"destinations\":\"2\""), "{line}");
}

/// Review round 1 of PR 217 (item 1; DR-100): the path of the base URL is
/// part of the destination and of its hash, so two tenants on one host are
/// two destinations.
#[test]
fn the_path_is_part_of_the_destination_and_its_hash() {
    let (_d, store) = open();
    let mut a = dest("tenant", "models.example.test", 443);
    a.path = "/tenantA/v1".into();
    let mut b = a.clone();
    b.path = "/tenantB/v1".into();
    assert_ne!(
        am_store::hash_destinations(std::slice::from_ref(&a)),
        am_store::hash_destinations(std::slice::from_ref(&b)),
        "the hash covers the path"
    );
    store
        .writer()
        .approve_grant_set_with_destinations(
            person(),
            approval(GrantReason::FirstLoad),
            vec![a.clone()],
        )
        .unwrap();
    assert_eq!(destinations(&store), vec![a.clone()]);
    // A path that is not empty and does not start with `/` is refused.
    let mut bad = a.clone();
    bad.path = "tenantA".into();
    let err = store
        .writer()
        .approve_grant_set_with_destinations(person(), approval(GrantReason::Reload), vec![bad])
        .unwrap_err();
    assert!(err.to_string().contains("path"), "{err}");
    assert_eq!(destinations(&store), vec![a]);
}

/// Review round 1 of PR 217 (item 9): a version written before the record
/// (its `destinations_sha256` NULL, no rows) reads as no record, not as an
/// empty one, and a plain approval or an app write that follows carries
/// "no record" forward; a person's approval with a list records one.
#[test]
fn a_version_from_before_the_record_reads_as_none_and_keeps_none() {
    let (dir, store) = open();
    store
        .writer()
        .approve_grant_set_with_destinations(person(), approval(GrantReason::FirstLoad), Vec::new())
        .unwrap();
    assert_eq!(
        store
            .reader()
            .unwrap()
            .approved_destination_record()
            .unwrap(),
        Some(Vec::new()),
        "an approval with an empty list records an empty list"
    );
    // A version as an older app wrote it: the files, no destination hash.
    let c = Connection::open(dir.path().join("state.db")).unwrap();
    c.execute(
        "INSERT INTO approved_grant_sets (version, approved_at, actor, reason, hash, destinations_sha256) SELECT 2, approved_at, actor, reason, hash, NULL FROM approved_grant_sets WHERE version = 1",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO approved_grant_files (version, path, bytes) SELECT 2, path, bytes FROM approved_grant_files WHERE version = 1",
        [],
    )
    .unwrap();
    drop(c);
    let record = |store: &Store| {
        store
            .reader()
            .unwrap()
            .approved_destination_record()
            .unwrap()
    };
    assert_eq!(record(&store), None, "no record");
    assert!(destinations(&store).is_empty());

    // A plain approval carries "no record" forward.
    let v = store
        .writer()
        .approve_grant_set(person(), approval(GrantReason::Reload))
        .unwrap();
    assert_eq!(v, 3);
    assert_eq!(record(&store), None, "a plain approval keeps no record");

    // An app write that follows carries it forward too.
    let set = store
        .reader()
        .unwrap()
        .approved_grant_set()
        .unwrap()
        .unwrap();
    let history = StoreConfigHistory::new(&store).unwrap();
    let intent = NewIntent {
        file: "seats/s1.md".into(),
        kind: HistoryKind::Edit,
        ref_entry: None,
        before_sha256: sha(SEAT),
        after_sha256: sha(SEAT2),
        before: SEAT.to_vec(),
        after: SEAT2.to_vec(),
        diff: "-Answer.\n+Answer briefly.\n".into(),
        audit: Vec::new(),
        tracked_before_sha256: Some(set.hash.clone()),
    };
    let id = history.begin_intent(person(), intent).unwrap();
    history.commit_entry(person(), id).unwrap();
    let after = store
        .reader()
        .unwrap()
        .approved_grant_set()
        .unwrap()
        .unwrap();
    assert_eq!(after.version, 4, "the app write followed");
    assert_eq!(record(&store), None, "an app write keeps no record");

    // A person's approval with a list records it.
    store
        .writer()
        .approve_grant_set_with_destinations(person(), approval(GrantReason::Reload), two())
        .unwrap();
    let mut want = two();
    want.sort();
    assert_eq!(record(&store), Some(want));
}
