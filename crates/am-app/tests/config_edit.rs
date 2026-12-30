//! Story 5.3 (R4, AD-15, AD-16): the seat sheet's editor behind
//! `POST /api/v1/config/edit` and its undo, redo, restore and History
//! reads, and the outside-change state behind the banner. Run in process
//! over a copy of `fixtures/projects/valid` opened as the app opens it.
//! Written first (AD-15: every write is the config writer's, by the owner).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_app::config_edit::editor;
use am_app::runtime::{OpenRequest, Opened, Places, Prompt, open_project};
use am_domain::Actor;
use am_server::{ConfigEditor, EditRefusalKind};
use am_testkit::{FakeProjectIdentity, copy_tree};

struct Quiet;

impl Prompt for Quiet {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

fn repo(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

struct Rig {
    _dir: tempfile::TempDir,
    root: PathBuf,
    opened: Opened,
    ed: Arc<dyn ConfigEditor>,
    /// How many History entries opening the project wrote (it records the
    /// project's identity), so each test counts only its own.
    base: usize,
}

fn rig(fixture: &str) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    let root = dir.path().join("project");
    copy_tree(&repo(&format!("fixtures/projects/{fixture}")), &root);
    let root = root.canonicalize().unwrap();
    let opened = open_project(
        &places,
        &FakeProjectIdentity::new("Test Mac"),
        &OpenRequest {
            root: root.clone(),
            confirm_move: false,
            take_over: false,
        },
        &mut Quiet,
    )
    .unwrap_or_else(|_| panic!("the fixture opens"));
    let ed = editor(&root, &opened.store);
    let base = ed.history().unwrap().entries.len();
    Rig {
        _dir: dir,
        root,
        opened,
        ed,
        base,
    }
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn read(root: &Path, file: &str) -> String {
    std::fs::read_to_string(root.join(file)).unwrap()
}

const ALPHA: &str = "seats/alpha.md";

#[test]
fn the_sheet_names_the_seat_and_its_file_hash() {
    let r = rig("valid");
    let sheet = r.ed.seat("alpha").unwrap().expect("a sheet");
    assert_eq!(sheet.name, "Alpha");
    assert_eq!(sheet.role, "Analyst");
    assert_eq!(sheet.team, "core");
    assert_eq!(sheet.team_name, "Core team");
    assert_eq!(sheet.file, ALPHA);
    assert!(sheet.instructions.starts_with("Read the items added"));
    assert_eq!(
        sheet.sha256,
        am_config::sha256_hex(&std::fs::read(r.root.join(ALPHA)).unwrap())
    );
    // Beta reports to Alpha.
    let beta = r.ed.seat("beta").unwrap().unwrap();
    assert_eq!(beta.reports_to.as_deref(), Some("alpha"));
    assert!(r.ed.seat("nobody").unwrap().is_none());
}

#[test]
fn also_receives_lists_the_goal_and_backstory_the_seat_has() {
    let r = rig("valid");
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    assert!(sheet.also_receives.is_empty(), "alpha has neither");
    let done =
        r.ed.edit(
            owner(),
            "alpha",
            "goal",
            "Keep the list current.",
            &sheet.sha256,
        )
        .unwrap();
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    assert_eq!(sheet.sha256, done.sha256);
    let kinds: Vec<(&str, &str)> = sheet
        .also_receives
        .iter()
        .map(|a| (a.kind.as_str(), a.text.as_str()))
        .collect();
    assert_eq!(kinds, vec![("goal", "Keep the list current.")]);
}

#[test]
fn a_drop_folder_source_the_seat_owns_is_listed_with_its_policy() {
    let r = rig("drop-folder");
    // Three Local Repository Sources name the seat `keeper`; one says `keep`.
    let sheet = r.ed.seat("keeper").unwrap().unwrap();
    let mut got: Vec<(String, String)> = sheet
        .drop_sources
        .iter()
        .map(|s| (s.id.clone(), s.cleanup.clone()))
        .collect();
    got.sort();
    assert_eq!(
        got,
        vec![
            ("drops".to_string(), "archive".to_string()),
            ("kept".to_string(), "keep".to_string()),
            ("tabled".to_string(), "archive".to_string()),
        ]
    );
}

#[test]
fn editing_the_instructions_writes_the_body_and_one_history_entry_by_you() {
    let r = rig("valid");
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    let before = read(&r.root, ALPHA);
    let done =
        r.ed.edit(
            owner(),
            "alpha",
            "instructions",
            "List the new items.",
            &sheet.sha256,
        )
        .unwrap();
    let after = read(&r.root, ALPHA);
    assert!(after.ends_with("---\nList the new items.\n"), "{after}");
    // Only the body changed: the frontmatter holds the same lines (the
    // writer emits a file canonically, so a map's keys may change order).
    let head = |t: &str| {
        let mut lines: Vec<String> = t
            .split("\n---\n")
            .next()
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        lines.sort();
        lines
    };
    assert_eq!(head(&before), head(&after));
    assert_eq!(done.label, "Instructions");
    assert_eq!(done.entry.who, "You");
    assert_eq!(done.entry.kind, "edit");
    assert_eq!(done.entry.file, ALPHA);
    assert!(done.entry.diff.untrusted);
    assert!(done.entry.diff.text.contains("+List the new items."));
    assert_eq!(done.sha256, am_config::sha256_hex(after.as_bytes()));
    let history = r.ed.history().unwrap();
    assert_eq!(history.entries.len(), r.base + 1);
    assert_eq!(history.entries[0].id, done.entry.id);
}

#[test]
fn name_goal_backstory_and_description_are_the_other_editable_fields() {
    let r = rig("valid");
    let mut sha = r.ed.seat("alpha").unwrap().unwrap().sha256;
    for (field, value) in [
        ("name", "Alpha Two"),
        ("goal", "Keep the list current."),
        ("backstory", "Has read every item twice."),
        ("description", "Gathers the items."),
    ] {
        sha =
            r.ed.edit(owner(), "alpha", field, value, &sha)
                .unwrap()
                .sha256;
    }
    let text = read(&r.root, ALPHA);
    for line in [
        "name: Alpha Two",
        "goal: Keep the list current.",
        "backstory: Has read every item twice.",
        "description: Gathers the items.",
    ] {
        assert!(text.contains(line), "{line} in {text}");
    }
    // An empty optional value removes the key.
    r.ed.edit(owner(), "alpha", "goal", "", &sha).unwrap();
    assert!(!read(&r.root, ALPHA).contains("goal:"));
}

/// Story 5.17: the role and the tint of the Agent card are one entry each,
/// and Undo puts them back. A person's seat stays one, and no seat becomes
/// one here: that would take its model away, or give it one.
#[test]
fn the_role_and_the_tint_are_edited_too() {
    let r = rig("valid");
    let before = read(&r.root, ALPHA);
    let mut sha = am_config::sha256_hex(before.as_bytes());
    for (field, value, line, label) in [
        ("role", "Writer", "role: Writer", "Role"),
        ("tint", "plum", "tint: plum", "Tint"),
    ] {
        let done = r.ed.edit(owner(), "alpha", field, value, &sha).unwrap();
        assert_eq!(done.label, label);
        assert!(read(&r.root, ALPHA).contains(line));
        sha = done.sha256;
    }
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    assert_eq!(
        (sheet.role.as_str(), sheet.tint.as_deref()),
        ("Writer", Some("plum"))
    );
    assert_eq!(r.ed.history().unwrap().entries.len(), r.base + 2);
    let now = read(&r.root, ALPHA);
    for (field, value) in [
        ("role", ""),
        ("role", "Human seat"),
        ("role", " human seat "),
        ("tint", "purple"),
    ] {
        let e = r.ed.edit(owner(), "alpha", field, value, &sha).unwrap_err();
        assert_eq!(e.kind, EditRefusalKind::Invalid, "{field} {value:?}");
        assert_eq!(read(&r.root, ALPHA), now);
    }
    // No tint: the key goes with it.
    r.ed.edit(owner(), "alpha", "tint", "", &sha).unwrap();
    assert!(!read(&r.root, ALPHA).contains("avatar"));
    for _ in 0..3 {
        r.ed.undo(owner(), None).unwrap();
    }
    assert_eq!(read(&r.root, ALPHA), before);
}

#[test]
fn a_field_that_is_not_editable_here_is_refused_and_nothing_is_written() {
    let r = rig("valid");
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    let before = read(&r.root, ALPHA);
    for field in [
        "tools",
        "model",
        "budget",
        "allowed_hosts",
        "team",
        "../company",
    ] {
        let refusal =
            r.ed.edit(owner(), "alpha", field, "x", &sheet.sha256)
                .unwrap_err();
        assert_eq!(refusal.kind, EditRefusalKind::NotEditable, "{field}");
    }
    let refusal =
        r.ed.edit(owner(), "nobody", "goal", "x", &sheet.sha256)
            .unwrap_err();
    assert_eq!(refusal.kind, EditRefusalKind::NotFound);
    assert_eq!(read(&r.root, ALPHA), before);
    assert_eq!(r.ed.history().unwrap().entries.len(), r.base);
}

#[test]
fn an_agent_cannot_edit() {
    let r = rig("valid");
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    let seat = Actor::Seat {
        seat: "alpha".into(),
        step: "s1".into(),
        run: uuid::Uuid::nil(),
    };
    let refusal =
        r.ed.edit(seat, "alpha", "goal", "x", &sheet.sha256)
            .unwrap_err();
    assert_eq!(refusal.kind, EditRefusalKind::Refused);
    assert!(!read(&r.root, ALPHA).contains("goal:"));
}

#[test]
fn a_value_the_validator_refuses_is_worded_and_writes_nothing() {
    let r = rig("valid");
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    let before = read(&r.root, ALPHA);
    let refusal =
        r.ed.edit(owner(), "alpha", "goal", &"x".repeat(501), &sheet.sha256)
            .unwrap_err();
    assert_eq!(refusal.kind, EditRefusalKind::Invalid);
    assert!(refusal.words.contains("goal"), "{}", refusal.words);
    assert_eq!(read(&r.root, ALPHA), before);
}

#[test]
fn an_edit_built_on_old_bytes_is_refused_as_changed_and_nothing_is_written() {
    let r = rig("valid");
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    r.ed.edit(owner(), "alpha", "goal", "First.", &sheet.sha256)
        .unwrap();
    let after_first = read(&r.root, ALPHA);
    // The sheet still holds the first read's hash.
    let refusal =
        r.ed.edit(owner(), "alpha", "backstory", "Second.", &sheet.sha256)
            .unwrap_err();
    assert_eq!(refusal.kind, EditRefusalKind::Changed);
    assert_eq!(read(&r.root, ALPHA), after_first);
}

#[test]
fn undo_and_redo_walk_the_last_edit_and_write_new_entries() {
    let r = rig("valid");
    let original = read(&r.root, ALPHA);
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    let edited =
        r.ed.edit(owner(), "alpha", "instructions", "Changed.", &sheet.sha256)
            .unwrap();
    let changed = read(&r.root, ALPHA);
    let undone = r.ed.undo(owner(), None).unwrap();
    assert_eq!(read(&r.root, ALPHA), original, "the old bytes are back");
    assert_eq!(undone.entry.kind, "undo");
    assert_eq!(
        undone.entry.ref_entry.as_deref(),
        Some(edited.entry.id.as_str())
    );
    assert_eq!(undone.label, "Instructions");
    let redone = r.ed.redo(owner()).unwrap();
    assert_eq!(read(&r.root, ALPHA), changed);
    assert_eq!(redone.entry.kind, "undo");
    // Three entries, none rewritten.
    assert_eq!(r.ed.history().unwrap().entries.len(), r.base + 3);
    // Nothing left to redo; undo again works, then nothing to undo.
    assert_eq!(
        r.ed.redo(owner()).unwrap_err().kind,
        EditRefusalKind::NothingToRedo
    );
    r.ed.undo(owner(), None).unwrap();
    assert_eq!(
        r.ed.undo(owner(), None).unwrap_err().kind,
        EditRefusalKind::NothingToUndo
    );
}

#[test]
fn a_new_edit_clears_what_could_be_redone() {
    let r = rig("valid");
    let sha = r.ed.seat("alpha").unwrap().unwrap().sha256;
    r.ed.edit(owner(), "alpha", "goal", "One.", &sha).unwrap();
    r.ed.undo(owner(), None).unwrap();
    let sha = am_config::sha256_hex(&std::fs::read(r.root.join(ALPHA)).unwrap());
    r.ed.edit(owner(), "alpha", "goal", "Two.", &sha).unwrap();
    assert_eq!(
        r.ed.redo(owner()).unwrap_err().kind,
        EditRefusalKind::NothingToRedo
    );
}

#[test]
fn undo_after_an_outside_change_is_refused_in_words_and_writes_nothing() {
    let r = rig("valid");
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    r.ed.edit(owner(), "alpha", "goal", "Mine.", &sheet.sha256)
        .unwrap();
    let outside = read(&r.root, ALPHA).replace("Mine.", "Theirs.");
    std::fs::write(r.root.join(ALPHA), &outside).unwrap();
    let refusal = r.ed.undo(owner(), None).unwrap_err();
    assert!(
        matches!(
            refusal.kind,
            EditRefusalKind::Changed | EditRefusalKind::Refused
        ),
        "{:?}",
        refusal.kind
    );
    assert!(!refusal.words.is_empty());
    assert_eq!(read(&r.root, ALPHA), outside);
}

#[test]
fn history_is_newest_first_with_undo_on_a_files_latest_and_restore_on_older() {
    let r = rig("valid");
    let mut sha = r.ed.seat("alpha").unwrap().unwrap().sha256;
    let first = r.ed.edit(owner(), "alpha", "goal", "One.", &sha).unwrap();
    sha = first.sha256.clone();
    let second = r.ed.edit(owner(), "alpha", "goal", "Two.", &sha).unwrap();
    let history = r.ed.history().unwrap();
    let ids: Vec<&str> = history.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids[..2],
        [second.entry.id.as_str(), first.entry.id.as_str()]
    );
    assert_eq!(ids.len(), r.base + 2);
    assert!(history.entries[0].can_undo && !history.entries[0].can_restore);
    assert!(!history.entries[1].can_undo && history.entries[1].can_restore);
    // Restore the older one: a new entry, the goal reads One. again.
    let restored = r.ed.restore(owner(), &first.entry.id).unwrap();
    assert_eq!(restored.entry.kind, "restore");
    assert!(read(&r.root, ALPHA).contains("goal: One."));
    assert_eq!(r.ed.history().unwrap().entries.len(), r.base + 3);
    // An unknown entry is refused in words.
    assert_eq!(
        r.ed.restore(owner(), "no-such-entry").unwrap_err().kind,
        EditRefusalKind::NotFound
    );
}

#[test]
fn explicit_undo_of_the_latest_entry_works_like_the_toast() {
    let r = rig("valid");
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    let edited =
        r.ed.edit(owner(), "alpha", "goal", "One.", &sheet.sha256)
            .unwrap();
    r.ed.undo(owner(), Some(&edited.entry.id)).unwrap();
    assert!(!read(&r.root, ALPHA).contains("goal:"));
}

#[test]
fn outside_says_clean_changed_or_invalid() {
    let r = rig("valid");
    assert_eq!(r.ed.outside().unwrap().state, "clean");
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    r.ed.edit(owner(), "alpha", "goal", "Mine.", &sheet.sha256)
        .unwrap();
    assert_eq!(
        r.ed.outside().unwrap().state,
        "clean",
        "the app's own write"
    );

    let theirs = read(&r.root, ALPHA).replace("Mine.", "Theirs.");
    std::fs::write(r.root.join(ALPHA), &theirs).unwrap();
    let out = r.ed.outside().unwrap();
    assert_eq!(out.state, "changed");
    assert_eq!(out.files, vec![ALPHA.to_string()]);
    let diff = out.diff.expect("a diff");
    assert!(diff.untrusted);
    assert!(diff.text.contains("-goal: Mine.") && diff.text.contains("+goal: Theirs."));

    // An edit by the app waits for Reload: refused, nothing written.
    let refusal =
        r.ed.edit(
            owner(),
            "alpha",
            "backstory",
            "x",
            &am_config::sha256_hex(theirs.as_bytes()),
        )
        .unwrap_err();
    assert_eq!(refusal.kind, EditRefusalKind::Changed);
    assert_eq!(read(&r.root, ALPHA), theirs);

    // Broken by hand: the file, its line and a fix.
    let broken = theirs.replace("name: Alpha", "name: [Alpha");
    std::fs::write(r.root.join(ALPHA), &broken).unwrap();
    let out = r.ed.outside().unwrap();
    assert_eq!(out.state, "invalid");
    let problem = out.problems.first().expect("a problem");
    assert_eq!(problem.file, ALPHA);
    assert!(problem.line >= 1);
    assert!(!problem.message.is_empty() && !problem.fix.is_empty());
    let _keep = &r.opened;
}

// ---- Round 1 review of PR 262 (2026-12-24)

const COMPANY: &str = "company.yaml";

fn writer_of(r: &Rig) -> am_config::ConfigWriter {
    let history = am_store::StoreConfigHistory::new(&r.opened.store).unwrap();
    am_config::ConfigWriter::open(&r.root, Arc::new(history)).unwrap()
}

#[test]
fn the_identity_entry_is_never_undone_restored_or_offered_for_undo() {
    let r = rig("valid");
    assert!(read(&r.root, COMPANY).contains("project_id:"));
    let history = r.ed.history().unwrap();
    let mint = history
        .entries
        .iter()
        .find(|e| e.file == COMPANY)
        .expect("opening wrote the identity entry");
    assert!(!mint.can_undo, "no Undo button for the identity entry");
    assert!(!mint.can_restore);
    let before = read(&r.root, COMPANY);
    let refusal = r.ed.undo(owner(), Some(&mint.id)).unwrap_err();
    assert_eq!(refusal.kind, EditRefusalKind::Refused);
    assert!(refusal.words.contains("project_id"), "{}", refusal.words);
    assert_eq!(read(&r.root, COMPANY), before, "nothing was written");
    // Redo is an undo of the undo entry, so it is covered by the same check; a later
    // edit of company.yaml by the writer leaves the line, and the entry still has no Undo.
    assert!(read(&r.root, COMPANY).contains("project_id:"));
}

#[test]
fn a_redo_that_would_change_the_identity_is_refused() {
    let r = rig("valid");
    let mint =
        r.ed.history()
            .unwrap()
            .entries
            .into_iter()
            .find(|e| e.file == COMPANY)
            .expect("opening wrote the identity entry");
    // An older build's writer undid the mint: the line is gone, and an Undo entry records it.
    let w = writer_of(&r);
    let undone = w.undo(owner(), &mint.id).unwrap();
    assert!(!read(&r.root, COMPANY).contains("project_id:"));
    let after_undo = read(&r.root, COMPANY);
    // Redoing it (an undo of that entry) would add the id back: the editor refuses, writes nothing.
    let history = r.ed.history().unwrap();
    let entry = history.entries.iter().find(|e| e.id == undone.id).unwrap();
    assert!(
        !entry.can_undo,
        "no Undo for a step that changes the identity"
    );
    let refusal = r.ed.undo(owner(), Some(&undone.id)).unwrap_err();
    assert_eq!(refusal.kind, EditRefusalKind::Refused);
    assert!(refusal.words.contains("project_id"), "{}", refusal.words);
    assert_eq!(read(&r.root, COMPANY), after_undo);
}

/// Story 5.33, review round 2: an update that did not finish leaves entries
/// whose Undo or Restore would update one file without the others.
#[test]
fn an_entry_that_would_update_one_file_alone_offers_no_undo_or_restore() {
    use std::os::unix::fs::PermissionsExt;
    let r = rig("valid");
    for file in am_config::grant_files(&r.root).into_keys() {
        let old = read(&r.root, &file).replace("schema_version: 2\n", "schema_version: 1\n");
        std::fs::write(r.root.join(&file), old).unwrap();
    }
    let offers = am_config::migration_offers(&r.root).unwrap();
    let folder = r.root.join("workflows");
    let mode = |m| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let stopped = am_config::accept_migrations(&writer_of(&r), owner(), offers);
    mode(0o755);
    stopped.unwrap_err();

    let entries = r.ed.history().unwrap().entries;
    let of = |kind: &'static str| entries.iter().filter(move |e| e.kind == kind);
    assert!(of("undo").count() > 0 && of("migration").count() > 0);
    for e in of("undo").chain(of("migration")) {
        assert!(!e.can_undo && !e.can_restore, "{} {}", e.kind, e.file);
    }
    let before = am_config::grant_files(&r.root);
    let back = of("undo").next().unwrap();
    let refusal = r.ed.undo(owner(), Some(&back.id)).unwrap_err();
    assert!(
        refusal.words.contains("its version alone"),
        "{}",
        refusal.words
    );
    assert_eq!(am_config::grant_files(&r.root), before);
}

#[test]
fn a_restore_over_an_outside_change_is_refused_as_changed() {
    let r = rig("valid");
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    let first =
        r.ed.edit(owner(), "alpha", "goal", "Mine.", &sheet.sha256)
            .unwrap();
    let theirs = read(&r.root, ALPHA).replace("Mine.", "Theirs.");
    std::fs::write(r.root.join(ALPHA), &theirs).unwrap();
    let refusal = r.ed.restore(owner(), &first.entry.id).unwrap_err();
    assert_eq!(refusal.kind, EditRefusalKind::Changed);
    assert_eq!(
        read(&r.root, ALPHA),
        theirs,
        "the outside edit is untouched"
    );
}

/// Story 5.10: an Undo that would delete dropped files again asks for no
/// confirmation, because only a Reload with the Source's id typed takes that
/// in: it is refused, and says so.
#[test]
fn an_undo_that_would_delete_dropped_files_leads_to_reload() {
    let r = rig("drop-folder");
    let file = "sources/kept.yaml";
    let deletes = read(&r.root, file).replace("cleanup: keep", "cleanup: delete");
    std::fs::write(r.root.join(file), deletes).unwrap();
    let kept = writer_of(&r)
        .apply(
            owner(),
            am_config::ConfigEdit {
                file: file.into(),
                ops: vec![am_config::EditOp::Set {
                    path: vec!["cleanup".into()],
                    value: "keep".into(),
                }],
                body: None,
            },
        )
        .unwrap();
    let e = r.ed.plan_undo(Some(&kept.id), false).unwrap_err();
    assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
    assert!(e.words.contains("Reload"), "{}", e.words);
    assert!(read(&r.root, file).contains("cleanup: keep"));
}

#[test]
fn an_undo_or_restore_that_would_widen_is_refused_and_writes_nothing() {
    let r = rig("valid");
    let sheet = r.ed.seat("alpha").unwrap().unwrap();
    // E1 by the editor (the file still names example.org), then E2 narrows it by the writer.
    let e1 =
        r.ed.edit(owner(), "alpha", "goal", "Keep.", &sheet.sha256)
            .unwrap();
    let w = writer_of(&r);
    let e2 = w
        .apply(
            owner(),
            am_config::ConfigEdit {
                file: ALPHA.into(),
                ops: vec![am_config::EditOp::Remove {
                    path: vec!["allowed_hosts".into()],
                }],
                body: None,
            },
        )
        .unwrap();
    let narrowed = read(&r.root, ALPHA);
    assert!(!narrowed.contains("example.org"));
    // Undoing E2 would give the seat its host back.
    let refusal = r.ed.undo(owner(), Some(&e2.id)).unwrap_err();
    assert_eq!(refusal.kind, EditRefusalKind::Refused, "{}", refusal.words);
    assert_eq!(read(&r.root, ALPHA), narrowed);
    // Restoring E1 would too.
    let refusal = r.ed.restore(owner(), &e1.entry.id).unwrap_err();
    assert_eq!(refusal.kind, EditRefusalKind::Refused, "{}", refusal.words);
    assert_eq!(read(&r.root, ALPHA), narrowed);
    // And no field of the sheet writes a host.
    let sha = am_config::sha256_hex(narrowed.as_bytes());
    assert_eq!(
        r.ed.edit(owner(), "alpha", "allowed_hosts", "evil.example", &sha)
            .unwrap_err()
            .kind,
        EditRefusalKind::NotEditable
    );
}
