//! DR-058 (story 5.19; AD-30): the open project's first load and Reload
//! check, and the seat sheet's edits, know the other projects this Mac has
//! opened, so a seat that links a folder of one of them is refused there as
//! `agentic validate` refuses it. Written before either is told.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_app::runtime::{OpenRequest, Opened, Places, Prompt, open_project};
use am_testkit::FakeProjectIdentity;

const COMPANY: &str = "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n";

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn a_reload_that_links_another_opened_projects_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let tmp: PathBuf = dir.path().canonicalize().unwrap();
    let home = tmp.join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    let fake = FakeProjectIdentity::new("Test Mac");
    let open = |root: &Path| -> Opened {
        let req = OpenRequest {
            root: root.to_path_buf(),
            confirm_move: false,
            take_over: false,
        };
        open_project(&places, &fake, &req, &mut NoPrompt).unwrap_or_else(|e| panic!("{e}"))
    };
    let (mine, other) = (tmp.join("mine"), tmp.join("other"));
    write(&other, "company.yaml", COMPANY);
    write(&other, "files/in/notes.txt", "notes\n");
    drop(open(&other));
    write(&mine, "company.yaml", COMPANY);
    let opened = open(&mine);
    let store = Arc::new(opened.store.handle());
    let reloader = am_app::grant_hold::reloader(&places, &mine, store, &opened.project_id);
    reloader.check().unwrap_or_else(|e| panic!("{e:?}"));
    write(
        &mine,
        "seats/keeper.md",
        "---\nschema_version: 2\nname: Keeper\nrole: Writer\nteam: core\nfolders:\n  - id: work\n    path: \"../other/files/in\"\n    access: read\n---\nKeep notes.\n",
    );
    match reloader.check() {
        Ok(_) => panic!("the Reload would take the folder in"),
        Err(e) => assert!(e.words.contains("recent project"), "{}", e.words),
    }
}
