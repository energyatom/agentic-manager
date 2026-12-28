//! DR-058 (story 5.19; AD-30): a writer that knows the other projects this
//! Mac has opened refuses an edit that links a folder of one of them, as
//! `agentic validate` does. Written before `with_recent_roots` exists.
#![forbid(unsafe_code)]

mod common;

use std::sync::Arc;

use am_config::{ConfigEdit, ConfigWriter, EditOp, WriteError};
use am_domain::Actor;
use am_testkit::InMemoryConfigHistory;
use common::{COMPANY_V2, write};

#[test]
fn an_edit_that_links_another_opened_projects_folder_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (mine, other) = (base.join("mine"), base.join("other"));
    write(&mine, "company.yaml", COMPANY_V2);
    let seat = "---\nschema_version: 2\nname: Keeper\nrole: Writer\nteam: core\n---\nKeep notes.\n";
    write(&mine, "seats/keeper.md", seat);
    write(&other, "company.yaml", COMPANY_V2);
    write(&other, "files/in/notes.txt", "notes\n");

    let edit = ConfigEdit {
        file: "seats/keeper.md".into(),
        ops: vec![EditOp::Set {
            path: vec!["folders".into()],
            value: serde_json::json!([
                { "id": "work", "path": "../other/files/in", "access": "read" }
            ]),
        }],
        body: None,
    };
    let owner = Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    };
    let history = Arc::new(InMemoryConfigHistory::default());
    let writer = ConfigWriter::open(&mine, history)
        .unwrap()
        .with_recent_roots(vec![other]);
    let refused = writer.apply(owner, edit).unwrap_err();
    assert!(matches!(refused, WriteError::Invalid { .. }), "{refused:?}");
    assert!(refused.to_string().contains("recent project"), "{refused}");
    let now = std::fs::read_to_string(mine.join("seats/keeper.md")).unwrap();
    assert_eq!(now, seat);
}
