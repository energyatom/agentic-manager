//! Epic 3 story 20, matrix row 32 (AD-46 as amended 2026-12-01, owner Q3
//! as changed): the capability table gains **Write documents**
//! (`write_documents`), whose one row grants `write_document`; off by
//! default; Built-in only. The legacy `documents` key still means folder
//! access only; `draft_message` and `propose_change` stay of no capability.
//!
//! The plan puts these in `capability.rs`'s unit tests; the tester changes
//! no `src/` line, so they stand here and the implementer moves the nine→ten
//! counts in the unit tests (`nine_capabilities_with_unique_ids`, the
//! `capability_of_tool("write_document") == None` line). Written through
//! `Capability::parse` so this file compiles before the variant exists.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;

use am_domain::capability::{Capability, LEGACY_FOLDER_ACCESS_KEY, capability_of_tool, expand};

fn write_documents() -> Capability {
    Capability::parse("write_documents").expect("the Write documents capability exists")
}

/// Ten capabilities with unique ids, each parsed back from its id.
#[test]
fn ten_capabilities_with_unique_ids() {
    let ids: BTreeSet<&str> = Capability::all().iter().map(|c| c.id()).collect();
    assert_eq!(ids.len(), 10, "{ids:?}");
    assert_eq!(Capability::all().len(), 10);
    for c in Capability::all() {
        assert_eq!(Capability::parse(c.id()), Some(c));
    }
}

/// Write documents: off by default, Built-in only, grants exactly
/// `write_document`, which maps back to it; it sits after Tables in AD-46's
/// order.
#[test]
fn write_documents_grants_write_document_off_by_default_builtin_only() {
    let c = write_documents();
    assert!(!c.default_on(), "off by default");
    assert_eq!(c.provider_kind(), None, "Built-in only");
    assert_eq!(c.grants(), vec!["write_document".to_string()]);
    assert_eq!(capability_of_tool("write_document"), Some(c));
    assert_eq!(
        expand(&[c], false),
        ["write_document".to_string()].into_iter().collect()
    );
    let all = Capability::all();
    let tables = all.iter().position(|x| *x == Capability::Tables).unwrap();
    assert_eq!(
        all.get(tables + 1),
        Some(&c),
        "AD-46 order: Write documents follows Tables"
    );
}

/// The legacy `documents` key is not Write documents (the loader maps it
/// to folder access); `draft_message` and `propose_change` stay of no
/// capability; only folder access is on by default.
#[test]
fn the_legacy_key_and_the_capability_less_tools_are_unchanged() {
    assert_eq!(Capability::parse(LEGACY_FOLDER_ACCESS_KEY), None);
    assert_eq!(capability_of_tool("draft_message"), None);
    assert_eq!(capability_of_tool("propose_change"), None);
    let on: Vec<Capability> = Capability::all()
        .into_iter()
        .filter(|c| c.default_on())
        .collect();
    assert_eq!(on, [Capability::FolderAccess]);
}
