//! Story 5.10 (R3, R23; AD-15, AD-16, AD-46; DR-545): the org chart's desk,
//! `am_app::org_desk`, called as am-server's routes call it: seats and teams
//! are added, moved and removed, each as one config edit with Undo.
//!
//! In process, over a synthetic project opened as the app opens it. No
//! network, no Keychain. Written before the desk exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::Arc;

use am_api::{ModelRefDto, OrgChangeDto, OrgChangedDto};
use am_app::config_edit::{self, Editor};
use am_app::org_desk::{OrgDeskParts, desk};
use am_app::runtime::{OpenRequest, Opened, Prompt, open_project};
use am_domain::Actor;
use am_domain::widening::WideningConsent;
use am_server::{ConfigEditor, EditRefusal, EditRefusalKind, OrgDesk, OrgPlan};
use am_store::Store;
use am_testkit::FakeProjectIdentity;

#[path = "../../am-e2e/tests/trust/support/local_servers.rs"]
mod local_servers;

use local_servers::{Home, home};

struct Quiet;

impl Prompt for Quiet {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

struct Rig {
    _home: Home,
    root: PathBuf,
    _opened: Opened,
    editor: Arc<Editor>,
    desk: Arc<dyn OrgDesk>,
}

const DEFAULT: &str = "default_model:\n  account: local-ollama\n  model: qwen3.5:4b\n";
/// A seat that says nothing of folder access has it, so a copy or an undone
/// removal of it would widen.
const NOTHING: &str = "capabilities:\n  folder_access:\n    on: false\n";
const FLOW: &str = "schema_version: 2\nname: Weekly\nteam: core\nsteps:\n  - id: gather\n    seat: scout\n    instruction: List the items.\n";

fn company(default: &str) -> String {
    format!(
        "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\n{default}teams:\n  - id: core\n    name: Core team\n  - id: side\n    name: Side team\n"
    )
}

fn seat(name: &str, role: &str, team: &str, more: &str) -> String {
    format!(
        "---\nschema_version: 2\nname: {name}\nrole: {role}\nteam: {team}\n{more}---\nDo the work.\n"
    )
}

/// Lead heads Core with Scout (in a workflow), Plain and Deep (who reports
/// to Plain); Chief heads Side.
fn rig(default: &str) -> Rig {
    let home = home();
    let root = home.dir.path().join("project");
    for (file, text) in [
        ("company.yaml", company(default)),
        ("seats/lead.md", seat("Lead", "Head", "core", "")),
        ("seats/chief.md", seat("Chief", "Head", "side", "")),
        (
            "seats/scout.md",
            seat("Scout", "Analyst", "core", "reports_to: lead\n"),
        ),
        (
            "seats/plain.md",
            seat(
                "Plain",
                "Analyst",
                "core",
                &format!("reports_to: lead\n{NOTHING}"),
            ),
        ),
        (
            "seats/deep.md",
            seat(
                "Deep",
                "Writer",
                "core",
                &format!("reports_to: plain\n{NOTHING}"),
            ),
        ),
        ("workflows/weekly.yaml", FLOW.to_string()),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let root = root.canonicalize().unwrap();
    let opened = open_project(
        &home.places,
        &FakeProjectIdentity::new("Test Mac"),
        &OpenRequest {
            root: root.clone(),
            confirm_move: false,
            take_over: false,
        },
        &mut Quiet,
    )
    .unwrap_or_else(|_| panic!("the project opens"));
    let store: Arc<Store> = Arc::new(opened.store.handle());
    let editor = config_edit::open_on_this_mac(&home.places, &root, &store);
    let desk = desk(OrgDeskParts {
        root: root.clone(),
        editor: editor.clone(),
    });
    Rig {
        _home: home,
        root,
        _opened: opened,
        editor,
        desk,
    }
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn create(name: &str, role: &str, model: Option<(&str, &str)>) -> OrgChangeDto {
    OrgChangeDto::CreateSeat {
        name: name.into(),
        role: role.into(),
        team: "core".into(),
        reports_to: Some("lead".into()),
        model: model.map(|(account, model)| ModelRefDto {
            account: account.into(),
            model: model.into(),
        }),
    }
}

fn under(seat: &str, boss: &str) -> OrgChangeDto {
    OrgChangeDto::MoveSeat {
        seat: seat.into(),
        under: Some(boss.into()),
        team: None,
    }
}

fn into_team(seat: &str, team: &str) -> OrgChangeDto {
    OrgChangeDto::MoveSeat {
        seat: seat.into(),
        under: None,
        team: Some(team.into()),
    }
}

impl Rig {
    fn text(&self, file: &str) -> String {
        std::fs::read_to_string(self.root.join(file)).unwrap()
    }

    fn has(&self, file: &str) -> bool {
        self.root.join(file).exists()
    }

    fn plan(&self, change: &OrgChangeDto) -> OrgPlan {
        let plan = self.desk.plan(change);
        plan.unwrap_or_else(|e| panic!("{}", e.words))
    }

    /// One call: nothing is asked.
    fn once(&self, change: OrgChangeDto) -> OrgChangedDto {
        let plan = self.plan(&change);
        assert!(!plan.confirm && plan.widenings.is_empty(), "{plan:?}");
        let done = self.desk.apply(owner(), change, None);
        done.unwrap_or_else(|e| panic!("{}", e.words))
    }

    /// The confirmed second call.
    fn confirmed(&self, change: OrgChangeDto) -> OrgChangedDto {
        let plan = self.plan(&change);
        assert!(plan.confirm && !plan.effects.is_empty(), "{plan:?}");
        let e = self.desk.apply(owner(), change.clone(), None).unwrap_err();
        assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
        let consent = WideningConsent::listed(&plan.widenings);
        let done = self.desk.apply(owner(), change, Some(consent));
        done.unwrap_or_else(|e| panic!("{}", e.words))
    }

    fn refused(&self, change: &OrgChangeDto) -> EditRefusal {
        let e = self.desk.plan(change).unwrap_err();
        let by_apply = self.desk.apply(owner(), change.clone(), None).unwrap_err();
        assert_eq!(e, by_apply, "the write refuses what the plan refuses");
        assert!(e.words.contains("Nothing was written"), "{}", e.words);
        e
    }

    fn remove(&self, seat: &str) -> OrgChangeDto {
        let dto = self.desk.removal(seat).unwrap().unwrap();
        OrgChangeDto::RemoveSeat {
            seat: seat.into(),
            before_sha256: dto.before_sha256,
        }
    }

    fn undo(&self) {
        let done = self.editor.undo(owner(), None);
        done.unwrap_or_else(|e| panic!("{}", e.words));
    }

    fn loads(&self) {
        let loaded = am_config::load(&self.root).unwrap();
        assert!(loaded.snapshot.is_some(), "{:?}", loaded.findings);
    }
}

// ------------------------------------------------------------- create

/// Matrix 1: a role's seat on the default model is one call; the file holds
/// all the role brings, names no model, and Undo deletes it.
#[test]
fn a_role_seat_on_the_default_model_is_one_call() {
    let r = rig(DEFAULT);
    let done = r.once(create("Site Finder", "researcher", None));
    assert_eq!(done.node.as_deref(), Some("seat:site-finder"));
    let text = r.text("seats/site-finder.md");
    for part in [
        "name: Site Finder",
        "role: Researcher",
        "team: core",
        "reports_to: lead",
        "goal: ",
        "backstory: ",
        "browse:",
        "- web_search",
        "per_run: 30",
        "You research the questions",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("model:"), "the company default: {text}");
    r.loads();
    r.undo();
    assert!(!r.has("seats/site-finder.md"));
}

/// With no company default the seat keeps the template's own local model.
#[test]
fn with_no_company_default_the_templates_local_model_stays() {
    let r = rig("");
    let roles = r.desk.roles().unwrap().roles;
    let names: Vec<&str> = roles.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Head",
            "Coordinator",
            "Analyst",
            "Researcher",
            "Reviewer",
            "Writer",
            "Specialist",
            "Human seat"
        ]
    );
    let writer = &roles[5];
    assert_eq!(writer.model.as_deref(), Some("gpt-oss-20b"));
    assert_eq!(writer.model_from.as_deref(), Some("Recommended for Writer"));
    assert!(
        writer.capabilities.contains(&"Write documents".to_string()),
        "{:?}",
        writer.capabilities
    );
    assert!(roles[7].human && roles[7].model.is_none());
    r.once(create("Wren", "writer", None));
    assert!(r.text("seats/wren.md").contains("model: gpt-oss-20b"));

    let roles = rig(DEFAULT).desk.roles().unwrap().roles;
    assert_eq!(roles[5].model.as_deref(), Some("qwen3.5:4b"));
    assert_eq!(roles[5].model_from.as_deref(), Some("company default"));
}

/// Story 12.67 (4): a company default that is shaped as a key is shown as the
/// marker in the new-seat dialog and on the org page, and a new seat cannot
/// take the marker as its model.
#[test]
fn a_key_shaped_default_is_not_shown_and_the_marker_is_not_picked() {
    let r = rig(DEFAULT);
    // A project that holds such a default does not open: edited afterwards.
    let held = company(&DEFAULT.replace("qwen3.5:4b", "sk-Q7zcanary9"));
    std::fs::write(r.root.join("company.yaml"), held).unwrap();
    let roles = r.desk.roles().unwrap();
    let json = serde_json::to_string(&roles).unwrap();
    assert!(!json.contains("Q7z"), "{json}");
    assert_eq!(roles.roles[5].model.as_deref(), Some("[redacted]"));

    let r = rig(DEFAULT);
    let pick = create("Wren", "writer", Some(("local-ollama", "[redacted]")));
    let e = r.refused(&pick);
    assert_eq!(e.kind, EditRefusalKind::Invalid, "{}", e.words);
    assert!(e.words.contains("looks like a key"), "{}", e.words);
    assert!(!r.has("seats/wren.md"));
}

/// Matrix 2: a picked local model asks nothing; a cloud Account asks.
#[test]
fn a_picked_cloud_account_needs_the_confirmation() {
    let r = rig(DEFAULT);
    r.once(create(
        "Near",
        "writer",
        Some(("local-lmstudio", "example-small")),
    ));
    let text = r.text("seats/near.md");
    assert!(text.contains("model: example-small") && !text.contains("fallback:"));
    let far = create("Far", "writer", Some(("cloud", "example-large")));
    assert!(r.plan(&far).effects[0].contains("cloud"));
    r.confirmed(far);
    assert!(r.text("seats/far.md").contains("account: cloud"));
}

/// Matrix 3: an id never replaces a file; a name with no letter still gets
/// one; an empty name and an unknown role are refused.
#[test]
fn a_new_seat_never_takes_another_ones_file() {
    let r = rig(DEFAULT);
    let before = r.text("seats/scout.md");
    assert_eq!(
        r.once(create("Scout", "writer", None)).node.as_deref(),
        Some("seat:scout-2")
    );
    assert_eq!(
        r.once(create("SCOUT!", "writer", None)).node.as_deref(),
        Some("seat:scout-3")
    );
    assert_eq!(r.text("seats/scout.md"), before);
    assert_eq!(
        r.once(create("研究", "writer", None)).node.as_deref(),
        Some("seat:seat")
    );
    r.refused(&create("  ", "writer", None));
    r.refused(&create("Ok", "manager", None));
}

// ---------------------------------------------------------- duplicate

/// Matrix 4: a copy is always confirmed, also when it widens nothing, and
/// is the same seat under another name.
#[test]
fn a_copy_is_always_confirmed() {
    let r = rig(DEFAULT);
    let copy = OrgChangeDto::DuplicateSeat {
        seat: "plain".into(),
    };
    assert!(r.plan(&copy).widenings.is_empty());
    let done = r.confirmed(copy);
    assert_eq!(done.node.as_deref(), Some("seat:plain-copy"));
    assert_eq!(
        r.text("seats/plain-copy.md"),
        r.text("seats/plain.md")
            .replace("name: Plain", "name: Plain copy")
    );
    r.undo();
    assert!(!r.has("seats/plain-copy.md"));
}

// --------------------------------------------------------------- move

/// Matrix 5: inside the team a move is one call and changes one line.
#[test]
fn a_move_inside_the_team_is_one_call() {
    let r = rig(DEFAULT);
    let before = r.text("seats/scout.md");
    r.once(under("scout", "plain"));
    assert_eq!(
        r.text("seats/scout.md"),
        before.replace("reports_to: lead", "reports_to: plain")
    );
    r.undo();
    assert_eq!(r.text("seats/scout.md"), before);
    // To the team's own top.
    r.once(into_team("scout", "core"));
    assert!(!r.text("seats/scout.md").contains("reports_to"));
}

/// Another team is confirmed; under a seat of it, or into it.
#[test]
fn a_move_to_another_team_is_confirmed() {
    let r = rig(DEFAULT);
    r.confirmed(under("plain", "chief"));
    let text = r.text("seats/plain.md");
    assert!(text.contains("team: side") && text.contains("reports_to: chief"));
    r.confirmed(into_team("plain", "core"));
    let text = r.text("seats/plain.md");
    assert!(text.contains("team: core") && !text.contains("reports_to"));
}

/// A Head under another Head still heads its own team.
#[test]
fn a_head_keeps_its_team() {
    let r = rig(DEFAULT);
    r.once(under("chief", "lead"));
    let text = r.text("seats/chief.md");
    assert!(text.contains("team: side") && text.contains("reports_to: lead"));
}

#[test]
fn a_seat_never_reports_to_itself_or_to_who_reports_to_it() {
    let r = rig(DEFAULT);
    for boss in ["plain", "deep"] {
        let e = r.refused(&under("plain", boss));
        assert_eq!(e.kind, EditRefusalKind::Invalid);
        assert!(e.words.contains("Plain"), "{}", e.words);
    }
    assert_eq!(
        r.refused(&under("plain", "nobody")).kind,
        EditRefusalKind::NotFound
    );
    assert_eq!(
        r.refused(&into_team("nobody", "core")).kind,
        EditRefusalKind::NotFound
    );
    // Where it is already.
    assert_eq!(
        r.refused(&under("plain", "lead")).kind,
        EditRefusalKind::NoChange
    );
}

// ------------------------------------------------------------- remove

/// Matrix 6: an unused seat goes; History keeps its text; Undo brings it
/// back.
#[test]
fn an_unused_seat_is_removed_and_undone() {
    let r = rig(DEFAULT);
    let before = r.text("seats/deep.md");
    let removal = r.desk.removal("deep").unwrap().unwrap();
    assert_eq!(removal.name, "Deep");
    assert!(removal.uses.is_empty(), "{:?}", removal.uses);
    r.once(r.remove("deep"));
    assert!(!r.has("seats/deep.md"));
    let history = r.editor.history().unwrap().entries;
    assert_eq!(history[0].kind, "removal");
    assert!(history[0].can_undo && !history[0].can_restore);
    assert!(history[0].diff.text.contains("-name: Deep"));
    r.undo();
    assert_eq!(r.text("seats/deep.md"), before);
}

/// Matrix 8: every use is named, and the seat stays until there is none.
#[test]
fn a_used_seat_names_its_uses_and_stays() {
    let r = rig(DEFAULT);
    let uses = r.desk.removal("scout").unwrap().unwrap().uses;
    assert_eq!(uses, ["Weekly, step gather"]);
    assert_eq!(
        r.desk.removal("plain").unwrap().unwrap().uses,
        ["Deep reports to it"]
    );
    let e = r.refused(&r.remove("scout"));
    assert_eq!(e.kind, EditRefusalKind::Invalid);
    assert!(e.words.contains("Weekly, step gather"), "{}", e.words);
    assert!(r.has("seats/scout.md"));
    assert!(r.desk.removal("nobody").unwrap().is_none());
    assert!(r.desk.removal("../company").unwrap().is_none());
}

/// Matrix 7: a seat edited since the dialog opened, and one changed outside
/// the app, stay.
#[test]
fn a_seat_changed_since_is_not_removed() {
    let r = rig(DEFAULT);
    let remove = r.remove("deep");
    let sheet = r.editor.seat("deep").unwrap().unwrap();
    r.editor
        .edit(owner(), "deep", "goal", "New.", &sheet.sha256)
        .unwrap();
    assert_eq!(r.refused(&remove).kind, EditRefusalKind::Changed);
    let theirs = r.text("seats/deep.md") + "More.\n";
    std::fs::write(r.root.join("seats/deep.md"), &theirs).unwrap();
    assert_eq!(r.refused(&r.remove("deep")).kind, EditRefusalKind::Changed);
    assert_eq!(r.text("seats/deep.md"), theirs);
}

#[test]
fn only_a_person_changes_the_chart() {
    let r = rig(DEFAULT);
    let agent = Actor::Seat {
        seat: "scout".into(),
        step: "s1".into(),
        run: uuid::Uuid::nil(),
    };
    for change in [
        create("New", "writer", None),
        under("scout", "plain"),
        r.remove("deep"),
        OrgChangeDto::RemoveTeam {
            team: "side".into(),
        },
    ] {
        let e = r.desk.apply(agent.clone(), change, None).unwrap_err();
        assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
    }
    assert!(!r.has("seats/new.md") && r.has("seats/deep.md"));
}

/// Q2 (matrix 9): an Undo that gives access back is planned with its
/// sentences, refused without the consent and written with it; the plan
/// writes nothing and the change stays the next to undo.
#[test]
fn an_undo_that_widens_waits_for_the_confirmation() {
    let r = rig(DEFAULT);
    r.confirmed(create("Far", "writer", Some(("cloud", "example-large"))));
    let before = r.text("seats/far.md");
    r.once(r.remove("far"));
    let plan = r.editor.plan_undo(None, false).unwrap();
    assert!(
        plan.widenings
            .iter()
            .any(|w| w.sentence.contains("Account cloud"))
    );
    assert!(plan.diff.contains("+name: Far"), "{}", plan.diff);
    let e = r.editor.undo(owner(), None).unwrap_err();
    assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
    assert!(!r.has("seats/far.md"));
    let consent = WideningConsent::listed(&plan.widenings);
    r.editor
        .undo_confirmed(owner(), &plan.entry, false, &consent)
        .unwrap_or_else(|e| panic!("{}", e.words));
    assert_eq!(r.text("seats/far.md"), before);
    // And Redo takes it away again, which asks nothing.
    r.editor.redo(owner()).unwrap();
    assert!(!r.has("seats/far.md"));
}

/// Q1: only the Undo of a seat added here deletes its file. One an import
/// brought, also a `create` entry, has no Undo; Remove takes it away.
#[test]
fn a_seat_an_import_brought_has_no_undo() {
    let r = rig(DEFAULT);
    let store = Arc::new(r._opened.store.handle());
    let writer = am_app::accounts::card::project_writer(&r.root, &store).unwrap();
    let after = seat("Brought", "Writer", "core", NOTHING).into_bytes();
    let write = am_config::department::ImportWrite {
        path: "seats/brought.md".into(),
        before: None,
        after,
    };
    let entries = writer
        .apply_import(owner(), &[write], &WideningConsent::listed(&[]))
        .unwrap();
    let id = entries[0].id.as_str();
    assert!(!r.editor.history().unwrap().entries[0].can_undo);
    for e in [
        r.editor.plan_undo(Some(id), false).unwrap_err(),
        r.editor.undo(owner(), Some(id)).unwrap_err(),
    ] {
        assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
        assert!(e.words.contains("Remove it on the org chart"));
    }
    assert!(r.has("seats/brought.md"));
    r.once(r.remove("brought"));
    r.undo();
    assert!(r.has("seats/brought.md"));

    // After a restart the Undo that put it back is not undone either: that
    // too would delete the file.
    let again = config_edit::open_on_this_mac(&r._home.places, &r.root, &store);
    let last = again.history().unwrap().entries.remove(0);
    assert!(!last.can_undo, "{last:?}");
    let id = last.id.as_str();
    for e in [
        again.plan_undo(Some(id), false).unwrap_err(),
        again.undo(owner(), Some(id)).unwrap_err(),
    ] {
        assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
    }
    assert!(r.has("seats/brought.md"));
}

/// A seat id is a plain name: a path reaches no file, in the project or out.
#[test]
fn a_move_of_a_path_is_refused() {
    let r = rig(DEFAULT);
    let outside = r.root.parent().unwrap().join("outside.md");
    std::fs::write(&outside, seat("Out", "Writer", "core", NOTHING)).unwrap();
    let absolute = outside.with_extension("");
    for id in [
        "../../outside",
        "../seats/scout",
        absolute.to_str().unwrap(),
    ] {
        let e = r.refused(&under(id, "plain"));
        assert_eq!(e.kind, EditRefusalKind::NotFound, "{}", e.words);
    }
}

// -------------------------------------------------------------- teams

/// A removed team's id is not given to a new one: what was kept under it
/// stays its own.
#[test]
fn a_removed_teams_id_is_not_used_again() {
    let r = rig(DEFAULT);
    let add = || OrgChangeDto::AddTeam {
        name: "Annex".into(),
        parent: None,
    };
    assert_eq!(r.once(add()).node.as_deref(), Some("team:annex"));
    r.once(OrgChangeDto::RemoveTeam {
        team: "annex".into(),
    });
    assert_eq!(r.once(add()).node.as_deref(), Some("team:annex-2"));
}

/// Matrix 12: a team is one edit of company.yaml; only an empty one goes.
#[test]
fn a_team_is_added_and_removed_only_when_empty() {
    let r = rig(DEFAULT);
    let before = r.text("company.yaml");
    let done = r.once(OrgChangeDto::AddTeam {
        name: "Core Team".into(),
        parent: Some("core".into()),
    });
    assert_eq!(done.node.as_deref(), Some("team:core-team"));
    assert!(r.text("company.yaml").contains("parent: core"));
    r.undo();
    assert_eq!(r.text("company.yaml"), before);

    r.once(OrgChangeDto::AddTeam {
        name: "Side team".into(),
        parent: None,
    });
    r.once(OrgChangeDto::RemoveTeam {
        team: "side-team".into(),
    });
    assert_eq!(r.text("company.yaml"), before);
    let e = r.refused(&OrgChangeDto::RemoveTeam {
        team: "core".into(),
    });
    assert_eq!(e.kind, EditRefusalKind::Invalid);
    assert!(
        e.words
            .contains("Core team has 4 seats; move or remove them first."),
        "{}",
        e.words
    );
    r.refused(&OrgChangeDto::AddTeam {
        name: " ".into(),
        parent: None,
    });
}
