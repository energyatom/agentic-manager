//! Story 4.18a, review round 1 of PR 213 (finding 1): the config writer
//! records `tracked_before_sha256` with `am_config::hash_grant_files`, and
//! the store compares it with the approved set's hash from
//! `am_store::hash_files`; am-config does not depend on am-store, so the
//! formula lives in both. They must agree, or no app write would ever
//! follow (or the wrong one would).
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

#[test]
fn the_writers_and_the_stores_grant_hash_agree() {
    let cases: Vec<BTreeMap<String, Vec<u8>>> = vec![
        BTreeMap::new(),
        BTreeMap::from([("company.yaml".to_string(), b"schema_version: 2\n".to_vec())]),
        BTreeMap::from([
            ("company.yaml".to_string(), b"schema_version: 2\n".to_vec()),
            ("seats/a.md".to_string(), Vec::new()),
            ("workflows/w.yaml".to_string(), vec![0u8, 255, 10]),
        ]),
    ];
    for files in cases {
        assert_eq!(
            am_config::hash_grant_files(&files),
            am_store::hash_files(&files),
            "{:?}",
            files.keys()
        );
    }
}
