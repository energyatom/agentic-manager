//! Story 5.8 (R7, R8; AD-15, AD-16, AD-27, AD-35): CEO goals and guidance
//! notes through the app, in process on FakeClock: the two edits (add,
//! replace, remove, Undo, History, each refusal), the clocked org read, the
//! seat sheet's "Also receives" and the prompt of a run on FakeLlm, which
//! holds each one as a labelled part until it ends. Written before any of
//! it exists. No network, no real model.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::Arc;

#[path = "support/first_load.rs"]
mod first_load;
use am_api::{
    EditedDto, GoalEditBody, GoalValueDto, GuidanceEditBody, GuidanceValueDto, OrgDto, ReceivedDto,
};
use am_app::cli::RunContext;
use am_app::config_edit::editor_at;
use am_app::org::ProjectOrg;
use am_app::runtime::{OpenRequest, Opened, Places, Prompt, open_project};
use am_config::ModelRef;
use am_domain::{Actor, LlmProvider};
use am_engine::prompt::heading;
use am_server::{ConfigEditor, EditRefusal, EditRefusalKind, OrgSource};
use am_store::{PromptPartRow, Reader};
use am_testkit::{FakeClock, FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};

const COMPANY: &str = "company.yaml";
/// 28 December 2026 in UTC and in the fixtures' zones.
const NOW: &str = "2026-12-28T09:00:00Z";
const GOAL: &str = "Deliver the report every week.";
const NOTE: &str = "State confidence for every finding.";

struct Quiet;

impl Prompt for Quiet {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

struct Env {
    _dir: tempfile::TempDir,
    places: Places,
    root: PathBuf,
}

/// A copy of `fixture`, its `company.yaml` passed through `change` before the
/// app first opens it.
fn env(fixture: &str, change: impl FnOnce(String) -> String) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    let root = dir.path().join("project");
    am_testkit::copy_tree(&am_testkit::fixture(&format!("projects/{fixture}")), &root);
    let file = root.join(COMPANY);
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, change(text)).unwrap();
    let root = root.canonicalize().unwrap();
    Env {
        _dir: dir,
        places,
        root,
    }
}

struct Open {
    root: PathBuf,
    clock: Arc<FakeClock>,
    ed: Arc<dyn ConfigEditor>,
    org: ProjectOrg,
    /// History entries before the test's own (opening writes the identity).
    base: usize,
    _opened: Opened,
}

impl Env {
    fn open_at(&self, now: &str) -> Open {
        let opened = open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &OpenRequest {
                root: self.root.clone(),
                confirm_move: false,
                take_over: false,
            },
            &mut Quiet,
        )
        .unwrap_or_else(|_| panic!("the project opens"));
        let clock = FakeClock::at(now);
        let ed = editor_at(&self.root, &opened.store, clock.clone());
        let base = ed.history().unwrap().entries.len();
        Open {
            root: self.root.clone(),
            org: ProjectOrg::with_clock(self.root.clone(), clock.clone()),
            clock,
            ed,
            base,
            _opened: opened,
        }
    }
}

/// `valid` (alpha in `core`, beta in `support` under it, reporting to
/// alpha) with a team of its own for `gamma` and a person's seat `boss`.
fn valid() -> Env {
    let env = env("valid", |text| {
        text.replace("hats:\n", "  - id: other\n    name: Other team\nhats:\n")
    });
    for (id, role, team) in [
        ("gamma", "Analyst", "other"),
        ("boss", "Human seat", "core"),
    ] {
        std::fs::write(
            env.root.join(format!("seats/{id}.md")),
            format!(
                "---\nschema_version: 2\nname: {id}\nrole: {role}\nteam: {team}\n---\nDo the work.\n"
            ),
        )
        .unwrap();
    }
    env
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn goal(text: &str) -> GoalValueDto {
    GoalValueDto {
        text: text.into(),
        team: None,
        target: None,
        period: None,
        ends: None,
    }
}

fn team_note(text: &str, team: &str) -> GuidanceValueDto {
    GuidanceValueDto {
        text: text.into(),
        team: Some(team.into()),
        seat: None,
        expires_in_days: None,
    }
}

impl Open {
    fn org(&self) -> OrgDto {
        self.org.org().unwrap()
    }
    fn text(&self) -> String {
        std::fs::read_to_string(self.root.join(COMPANY)).unwrap()
    }
    fn written(&self) -> usize {
        self.ed.history().unwrap().entries.len() - self.base
    }
    /// The edit as the page makes it: on the hash the org read gave it.
    fn goal(&self, id: Option<&str>, goal: Option<GoalValueDto>) -> Result<EditedDto, EditRefusal> {
        self.goal_on(id, goal, &self.org().company_sha256)
    }
    fn goal_on(
        &self,
        id: Option<&str>,
        goal: Option<GoalValueDto>,
        sha: &str,
    ) -> Result<EditedDto, EditRefusal> {
        self.ed.set_goal(
            owner(),
            GoalEditBody {
                id: id.map(Into::into),
                goal,
                before_sha256: sha.into(),
            },
        )
    }
    fn note(
        &self,
        id: Option<&str>,
        note: Option<GuidanceValueDto>,
    ) -> Result<EditedDto, EditRefusal> {
        self.note_on(id, note, &self.org().company_sha256)
    }
    fn note_on(
        &self,
        id: Option<&str>,
        note: Option<GuidanceValueDto>,
        sha: &str,
    ) -> Result<EditedDto, EditRefusal> {
        self.ed.set_guidance(
            owner(),
            GuidanceEditBody {
                id: id.map(Into::into),
                note,
                before_sha256: sha.into(),
            },
        )
    }
    fn received(&self, seat: &str) -> Vec<ReceivedDto> {
        self.ed.seat(seat).unwrap().unwrap().also_receives
    }
    fn received_labels(&self, seat: &str) -> Vec<String> {
        self.received(seat).into_iter().map(|r| r.label).collect()
    }

    /// `ask` is refused as `kind` in words, and wrote nothing.
    #[track_caller]
    fn refused(
        &self,
        kind: EditRefusalKind,
        ask: impl FnOnce(&Open) -> Result<EditedDto, EditRefusal>,
    ) {
        let (before, entries) = (self.text(), self.written());
        let refusal = ask(self).unwrap_err();
        assert_eq!(refusal.kind, kind, "{}", refusal.words);
        assert!(
            refusal.words.to_lowercase().contains("nothing was written"),
            "{}",
            refusal.words
        );
        assert_eq!(self.text(), before);
        assert_eq!(self.written(), entries);
    }
}

// ---- the org read

#[test]
fn the_org_names_the_hats_and_the_hash_of_the_company_file() {
    let env = valid();
    let o = env.open_at(NOW);
    let org = o.org();
    let hats: Vec<(&str, &str, Option<&str>)> = org
        .hats
        .iter()
        .map(|h| (h.id.as_str(), h.name.as_str(), h.seat.as_deref()))
        .collect();
    assert_eq!(
        hats,
        [
            ("owner", "Owner", Some("owner")),
            ("reviewer", "Reviewer", Some("owner"))
        ],
        "each with the seat that wears it"
    );
    assert!(org.goals.is_empty() && org.guidance.is_empty());
    assert_eq!(
        org.company_sha256,
        am_config::sha256_hex(o.text().as_bytes())
    );
}

#[test]
fn a_project_that_declares_no_hats_lists_none() {
    let env = env("prompt-parts", |text| text);
    assert!(env.open_at(NOW).org().hats.is_empty());
}

// ---- adding, replacing and removing

#[test]
fn a_goal_with_every_field_is_written_and_read_back() {
    let env = valid();
    let o = env.open_at(NOW);
    let done = o
        .goal(
            None,
            Some(GoalValueDto {
                text: GOAL.into(),
                team: Some("core".into()),
                target: Some("40".into()),
                period: Some("quarter".into()),
                ends: Some("2027-03-31".into()),
            }),
        )
        .unwrap();
    assert_eq!(done.label, "Goal G1");
    assert_eq!(done.entry.who, "You");
    assert_eq!(done.entry.kind, "edit");
    assert_eq!(done.entry.file, COMPANY);
    assert!(done.entry.diff.text.contains(GOAL));
    assert_eq!(done.sha256, am_config::sha256_hex(o.text().as_bytes()));
    assert_eq!(o.written(), 1);
    let org = o.org();
    assert_eq!(org.company_sha256, done.sha256);
    let [g] = &org.goals[..] else {
        panic!("one goal: {:?}", org.goals)
    };
    assert_eq!((g.id.as_str(), g.label.as_str()), ("g1", "Goal G1"));
    assert_eq!(g.text, GOAL);
    assert_eq!(g.team.as_deref(), Some("core"));
    assert_eq!(g.target.as_deref(), Some("40"));
    assert_eq!(g.period.as_deref(), Some("quarter"));
    assert_eq!(g.ends.as_deref(), Some("2027-03-31"));
}

#[test]
fn a_30_day_note_expires_30_days_after_the_companys_today() {
    // 20:00 UTC on the 28th is already the 29th in the company's zone.
    for (zone, now, expires) in [
        ("UTC", "2026-12-28T20:00:00Z", "2027-01-27"),
        ("Asia/Kolkata", "2026-12-28T20:00:00Z", "2027-01-28"),
    ] {
        let env = env("valid", |text| {
            text.replace("timezone: UTC", &format!("timezone: {zone}"))
        });
        let o = env.open_at(now);
        let done = o
            .note(
                None,
                Some(GuidanceValueDto {
                    expires_in_days: Some(30),
                    ..team_note(NOTE, "core")
                }),
            )
            .unwrap();
        assert_eq!(done.label, "Note N1");
        let loaded = am_config::load(&o.root).unwrap().snapshot.unwrap();
        let expected: jiff::civil::Date = expires.parse().unwrap();
        assert_eq!(loaded.company().guidance[0].expires, Some(expected));
        assert!(o.text().contains(expires), "{zone}: {}", o.text());
        let org = o.org();
        let [n] = &org.guidance[..] else {
            panic!("one note: {:?}", org.guidance)
        };
        assert_eq!((n.id.as_str(), n.label.as_str()), ("n1", "Note N1"));
        assert_eq!(n.text, NOTE);
        assert_eq!((n.team.as_deref(), n.seat.as_deref()), (Some("core"), None));
        assert_eq!(n.days_left, Some(30), "{zone}");
    }
}

#[test]
fn a_note_without_days_never_ends() {
    let env = valid();
    let o = env.open_at(NOW);
    o.note(None, Some(team_note(NOTE, "core"))).unwrap();
    assert_eq!(o.org().guidance[0].days_left, None);
    o.clock.set("2036-12-28T09:00:00Z");
    assert_eq!(o.org().guidance.len(), 1);
}

#[test]
fn an_id_replaces_and_a_null_value_removes_each_as_one_entry_by_you() {
    let env = valid();
    let o = env.open_at(NOW);
    o.goal(None, Some(goal(GOAL))).unwrap();
    o.note(None, Some(team_note(NOTE, "core"))).unwrap();
    assert_eq!(o.written(), 2);

    let done = o
        .goal(Some("g1"), Some(goal("Answer within a day.")))
        .unwrap();
    assert_eq!(
        (done.label.as_str(), done.entry.who.as_str()),
        ("Goal G1", "You")
    );
    let done = o
        .note(
            Some("n1"),
            Some(GuidanceValueDto {
                text: "Keep it short.".into(),
                team: None,
                seat: Some("alpha".into()),
                expires_in_days: None,
            }),
        )
        .unwrap();
    assert_eq!(done.label, "Note N1");
    assert_eq!(o.written(), 4);
    let org = o.org();
    assert_eq!(org.goals.len(), 1);
    assert_eq!(org.goals[0].text, "Answer within a day.");
    assert_eq!(org.guidance.len(), 1);
    assert_eq!(org.guidance[0].text, "Keep it short.");
    assert_eq!(
        (
            org.guidance[0].team.as_deref(),
            org.guidance[0].seat.as_deref()
        ),
        (None, Some("alpha"))
    );

    let done = o.goal(Some("g1"), None).unwrap();
    assert_eq!(
        (done.label.as_str(), done.entry.who.as_str()),
        ("Goal G1", "You")
    );
    let done = o.note(Some("n1"), None).unwrap();
    assert_eq!(done.label, "Note N1");
    assert_eq!(o.written(), 6);
    let org = o.org();
    assert!(org.goals.is_empty() && org.guidance.is_empty());
}

#[test]
fn undo_gives_the_old_bytes_back_after_an_add_a_replace_and_a_remove() {
    let env = valid();
    let o = env.open_at(NOW);
    let steps: [&dyn Fn() -> EditedDto; 6] = [
        &|| o.goal(None, Some(goal(GOAL))).unwrap(),
        &|| o.goal(Some("g1"), Some(goal("Other words."))).unwrap(),
        &|| o.goal(Some("g1"), None).unwrap(),
        &|| o.note(None, Some(team_note(NOTE, "core"))).unwrap(),
        &|| {
            o.note(Some("n1"), Some(team_note("Other words.", "support")))
                .unwrap()
        },
        &|| o.note(Some("n1"), None).unwrap(),
    ];
    for step in steps {
        let before = o.text();
        let done = step();
        let after = o.text();
        assert_ne!(before, after);
        let undone = o.ed.undo(owner(), None).unwrap();
        assert_eq!(o.text(), before, "{}: the old bytes are back", done.label);
        assert_eq!(undone.label, done.label);
        assert_eq!(
            undone.entry.ref_entry.as_deref(),
            Some(done.entry.id.as_str())
        );
        // Put back, so the next step has what it changes.
        o.ed.redo(owner()).unwrap();
        assert_eq!(o.text(), after);
    }
}

#[test]
fn a_new_id_is_one_past_the_highest_in_use_an_ended_one_included() {
    let env = env("valid", |text| {
        format!(
            "{text}goals:\n  - {{id: g7, text: Over., ends: 2026-01-31}}\nguidance:\n  - {{id: n4, text: Over., team: core, expires: 2026-01-31}}\n"
        )
    });
    let o = env.open_at(NOW);
    assert!(o.org().goals.is_empty() && o.org().guidance.is_empty());
    assert_eq!(o.goal(None, Some(goal(GOAL))).unwrap().label, "Goal G8");
    assert_eq!(
        o.note(None, Some(team_note(NOTE, "core"))).unwrap().label,
        "Note N5"
    );
    let org = o.org();
    assert_eq!(org.goals[0].id, "g8");
    assert_eq!(org.guidance[0].id, "n5");
    // The newest is the last of its list; the ended ones stay in the file.
    let loaded = am_config::load(&o.root).unwrap().snapshot.unwrap();
    let ids: Vec<&str> = loaded
        .company()
        .goals
        .iter()
        .map(|g| g.id.as_str())
        .collect();
    assert_eq!(ids, ["g7", "g8"]);
}

// ---- refusals

#[test]
fn an_unknown_id_is_not_found_and_writes_nothing() {
    use EditRefusalKind::NotFound;
    let env = valid();
    let o = env.open_at(NOW);
    o.goal(None, Some(goal(GOAL))).unwrap();
    o.note(None, Some(team_note(NOTE, "core"))).unwrap();
    o.refused(NotFound, |o| o.goal(Some("g9"), Some(goal("Words."))));
    o.refused(NotFound, |o| o.goal(Some("g9"), None));
    o.refused(NotFound, |o| {
        o.note(Some("n9"), Some(team_note("Words.", "core")))
    });
    o.refused(NotFound, |o| o.note(Some("n9"), None));
    // One list's id is not the other's.
    o.refused(NotFound, |o| o.goal(Some("n1"), None));
}

#[test]
fn an_empty_or_blank_text_is_invalid_and_writes_nothing() {
    use EditRefusalKind::Invalid;
    let env = valid();
    let o = env.open_at(NOW);
    for text in ["", "   ", " \n\t "] {
        o.refused(Invalid, |o| o.goal(None, Some(goal(text))));
        o.refused(Invalid, |o| o.note(None, Some(team_note(text, "core"))));
    }
    o.goal(None, Some(goal(GOAL))).unwrap();
    o.refused(Invalid, |o| o.goal(Some("g1"), Some(goal(""))));
}

#[test]
fn days_outside_1_to_3650_are_invalid_and_write_nothing() {
    use EditRefusalKind::Invalid;
    let env = valid();
    let o = env.open_at(NOW);
    o.refused(Invalid, |o| {
        o.note(
            None,
            Some(GuidanceValueDto {
                expires_in_days: Some(0),
                ..team_note(NOTE, "core")
            }),
        )
    });
    o.refused(Invalid, |o| {
        o.note(
            None,
            Some(GuidanceValueDto {
                expires_in_days: Some(3651),
                ..team_note(NOTE, "core")
            }),
        )
    });
    // Both ends of the range are taken.
    o.note(
        None,
        Some(GuidanceValueDto {
            expires_in_days: Some(1),
            ..team_note(NOTE, "core")
        }),
    )
    .unwrap();
    o.note(
        None,
        Some(GuidanceValueDto {
            expires_in_days: Some(3650),
            ..team_note(NOTE, "core")
        }),
    )
    .unwrap();
    let left: Vec<_> = o.org().guidance.iter().map(|n| n.days_left).collect();
    assert_eq!(left, [Some(1), Some(3650)]);
}

#[test]
fn a_value_the_loader_would_refuse_is_invalid_and_writes_nothing() {
    use EditRefusalKind::Invalid;
    let env = valid();
    let o = env.open_at(NOW);
    let with = |change: fn(&mut GoalValueDto)| {
        let mut g = goal(GOAL);
        change(&mut g);
        g
    };
    for bad in [
        with(|g| g.team = Some("nowhere".into())),
        with(|g| g.target = Some("-1".into())),
        with(|g| g.target = Some("forty".into())),
        with(|g| g.period = Some("decade".into())),
        with(|g| g.ends = Some("2027-02-30".into())),
    ] {
        o.refused(Invalid, |o| o.goal(None, Some(bad)));
    }
    let scope = |team: Option<&str>, seat: Option<&str>| GuidanceValueDto {
        text: NOTE.into(),
        team: team.map(Into::into),
        seat: seat.map(Into::into),
        expires_in_days: None,
    };
    for bad in [
        scope(None, None),
        scope(Some("core"), Some("alpha")),
        scope(Some("nowhere"), None),
        scope(None, Some("nobody")),
    ] {
        o.refused(Invalid, |o| o.note(None, Some(bad)));
    }
}

#[test]
fn an_edit_on_an_old_hash_or_over_an_outside_change_is_refused_as_changed() {
    use EditRefusalKind::Changed;
    let env = valid();
    let o = env.open_at(NOW);
    let old = o.org().company_sha256;
    o.goal(None, Some(goal(GOAL))).unwrap();
    o.refused(Changed, |o| o.goal_on(None, Some(goal("Words.")), &old));
    o.refused(Changed, |o| {
        o.note_on(None, Some(team_note(NOTE, "core")), &old)
    });
    // Edited by hand: it waits for Reload, even on the new bytes' hash.
    let theirs = o.text().replace(GOAL, "Theirs, from an editor.");
    std::fs::write(o.root.join(COMPANY), &theirs).unwrap();
    let now = am_config::sha256_hex(theirs.as_bytes());
    o.refused(Changed, |o| o.goal_on(Some("g1"), None, &now));
    o.refused(Changed, |o| {
        o.note_on(None, Some(team_note(NOTE, "core")), &now)
    });
}

#[test]
fn an_agent_cannot_set_a_goal_or_a_note() {
    let env = valid();
    let o = env.open_at(NOW);
    let seat = || Actor::Seat {
        seat: "alpha".into(),
        step: "s1".into(),
        run: uuid::Uuid::nil(),
    };
    o.refused(EditRefusalKind::Refused, |o| {
        o.ed.set_goal(
            seat(),
            GoalEditBody {
                id: None,
                goal: Some(goal(GOAL)),
                before_sha256: o.org().company_sha256,
            },
        )
    });
    o.refused(EditRefusalKind::Refused, |o| {
        o.ed.set_guidance(
            seat(),
            GuidanceEditBody {
                id: None,
                note: Some(team_note(NOTE, "core")),
                before_sha256: o.org().company_sha256,
            },
        )
    });
}

// ---- Also receives

#[test]
fn also_receives_lists_what_reaches_the_seat_after_its_own_goal_and_backstory() {
    let env = valid();
    let o = env.open_at("2026-12-28T09:00:00Z");
    let sha = o.ed.seat("alpha").unwrap().unwrap().sha256;
    let sha =
        o.ed.edit(owner(), "alpha", "goal", "Keep the list current.", &sha)
            .unwrap()
            .sha256;
    o.ed.edit(owner(), "alpha", "backstory", "Reads twice.", &sha)
        .unwrap();
    o.goal(None, Some(goal(GOAL))).unwrap();
    o.note(
        None,
        Some(GuidanceValueDto {
            expires_in_days: Some(20),
            ..team_note(NOTE, "core")
        }),
    )
    .unwrap();
    o.note(
        None,
        Some(GuidanceValueDto {
            text: "Keep it short.".into(),
            team: None,
            seat: Some("beta".into()),
            expires_in_days: None,
        }),
    )
    .unwrap();

    let got = o.received("alpha");
    let kinds: Vec<(&str, &str)> = got
        .iter()
        .map(|r| (r.kind.as_str(), r.label.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("goal", "Goal"),
            ("backstory", "Backstory"),
            ("ceo-goal", "CEO goal G1"),
            ("guidance", "Guidance N1 (20 days left)"),
        ]
    );
    assert!(got[2].text.contains(GOAL) && got[3].text.contains(NOTE));
    assert_eq!(
        o.received_labels("beta"),
        ["CEO goal G1", "Guidance N1 (20 days left)", "Guidance N2"]
    );
    assert_eq!(o.received_labels("gamma"), ["CEO goal G1"]);
    assert!(o.received_labels("boss").is_empty(), "never a human seat");
}

#[test]
fn an_ended_goal_or_note_leaves_the_org_read_and_also_receives_but_not_the_file() {
    // The company's zone is ahead of UTC: its days start at 18:30 UTC.
    let env = env("valid", |text| {
        text.replace("timezone: UTC", "timezone: Asia/Kolkata")
    });
    let o = env.open_at(NOW);
    o.goal(
        None,
        Some(GoalValueDto {
            ends: Some("2027-01-10".into()),
            ..goal(GOAL)
        }),
    )
    .unwrap();
    o.note(
        None,
        Some(GuidanceValueDto {
            expires_in_days: Some(30),
            ..team_note(NOTE, "core")
        }),
    )
    .unwrap();
    let file = o.text();

    o.clock.set("2027-01-10T18:29:59Z");
    assert_eq!(o.org().goals.len(), 1, "the ends day is the goal's last");
    o.clock.set("2027-01-10T18:30:00Z");
    assert!(o.org().goals.is_empty());
    assert_eq!(o.received_labels("alpha"), ["Guidance N1 (16 days left)"]);

    o.clock.set("2027-01-26T18:29:59Z");
    assert_eq!(o.org().guidance[0].days_left, Some(1));
    o.clock.set("2027-01-26T18:30:00Z");
    assert!(o.org().guidance.is_empty());
    assert!(o.received("alpha").is_empty());

    assert_eq!(o.text(), file, "the file still holds both");
    let history = o.ed.history().unwrap();
    for text in [GOAL, NOTE] {
        assert!(
            history.entries.iter().any(|e| e.diff.text.contains(text)),
            "History still shows {text}"
        );
    }
}

// ---- the prompt

/// `agentic run hello` on `env` with the clock at `now`; the prompt parts of
/// the run it made.
async fn run_at(env: &Env, now: &str) -> Vec<PromptPartRow> {
    let id = am_config::read_company(&env.root)
        .unwrap()
        .project_id
        .unwrap();
    let db = env.places.base.project(&id).state_db();
    let known: Vec<String> = Reader::open(&db)
        .unwrap()
        .runs()
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();

    let model = Arc::new(FakeLlm::new(vec![ScriptedTurn::text(
        r#"{"line":"hello"}"#,
    )]));
    let served = model.clone();
    let providers: am_app::cli::Providers =
        Arc::new(move |_model: &ModelRef| Ok(served.clone() as Arc<dyn LlmProvider>));
    let ctx = RunContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(providers),
        clock: FakeClock::at(now),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let argv = [
        "hello".to_string(),
        "--project".to_string(),
        env.root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = first_load::run(&argv, ctx, &mut out, &mut err).await;
    assert_eq!(
        code,
        0,
        "{}\n{}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );

    let reader = Reader::open(&db).unwrap();
    let run = reader
        .runs()
        .unwrap()
        .into_iter()
        .find(|r| !known.contains(&r.id))
        .expect("a new run");
    let step = reader.steps(&run.id).unwrap().remove(0);
    let parts = reader.prompt_parts(&step.id).unwrap();
    // What the journal holds is what the model was sent.
    let sent: Vec<String> = model.requests()[0]
        .system
        .iter()
        .map(|i| i.text().to_string())
        .collect();
    let journaled: Vec<String> = parts
        .iter()
        .take(sent.len())
        .map(|p| p.text.clone().unwrap_or_default())
        .collect();
    assert_eq!(journaled, sent);
    parts
}

fn labels(parts: &[PromptPartRow]) -> Vec<&str> {
    parts.iter().map(|p| p.label.as_str()).collect()
}

fn text_of<'a>(parts: &'a [PromptPartRow], label: &str) -> &'a str {
    parts
        .iter()
        .find(|p| p.label == label)
        .and_then(|p| p.text.as_deref())
        .unwrap_or_else(|| panic!("no `{label}` in {:?}", labels(parts)))
}

#[tokio::test]
async fn a_runs_prompt_holds_the_goal_and_the_note_until_each_ends() {
    let env = env("prompt-parts", |text| text);
    {
        let o = env.open_at("2026-12-28T09:00:00Z");
        o.goal(
            None,
            Some(GoalValueDto {
                text: GOAL.into(),
                team: Some("core".into()),
                target: Some("40".into()),
                period: Some("quarter".into()),
                ends: Some("2027-03-31".into()),
            }),
        )
        .unwrap();
        o.note(
            None,
            Some(GuidanceValueDto {
                expires_in_days: Some(30),
                ..team_note(NOTE, "core")
            }),
        )
        .unwrap();
    }

    let parts = run_at(&env, "2026-12-28T10:00:00Z").await;
    assert_eq!(
        labels(&parts),
        [
            "Role instructions",
            "Goal",
            "Backstory",
            "skill:brief",
            "CEO goal:g1",
            "Guidance:n1",
            "Reference files",
            "Saved links",
            "Today",
            "Step instruction",
            "Fence line"
        ]
    );
    let goal = text_of(&parts, "CEO goal:g1");
    assert!(goal.starts_with(&heading("CEO goal:g1")), "{goal}");
    let place = |words: &str| {
        goal.find(words)
            .unwrap_or_else(|| panic!("{words}: {goal}"))
    };
    assert!(place(GOAL) < place("Target: 40 this quarter."));
    assert!(place("Target: 40 this quarter.") < place("Ends: 2027-03-31."));
    let note = text_of(&parts, "Guidance:n1");
    assert!(note.starts_with(&heading("Guidance:n1")), "{note}");
    assert!(note.contains(NOTE), "{note}");

    // The last second of the note's last day, then the first of its expiry.
    let parts = run_at(&env, "2027-01-26T23:59:59Z").await;
    assert!(labels(&parts).contains(&"Guidance:n1"));
    let parts = run_at(&env, "2027-01-27T00:00:00Z").await;
    assert!(!labels(&parts).contains(&"Guidance:n1"));
    assert!(labels(&parts).contains(&"CEO goal:g1"));

    // The goal's ends day is its last.
    let parts = run_at(&env, "2027-03-31T23:59:59Z").await;
    assert!(labels(&parts).contains(&"CEO goal:g1"));
    let parts = run_at(&env, "2027-04-01T00:00:00Z").await;
    assert!(!labels(&parts).contains(&"CEO goal:g1"));

    // The page's reads say the same; History still shows both.
    let o = env.open_at("2027-04-01T00:00:00Z");
    assert!(o.org().goals.is_empty() && o.org().guidance.is_empty());
    let history = o.ed.history().unwrap();
    for text in [GOAL, NOTE] {
        assert!(history.entries.iter().any(|e| e.diff.text.contains(text)));
    }
}

#[tokio::test]
async fn a_goal_with_only_a_text_adds_no_target_and_no_end_to_the_prompt() {
    let env = env("prompt-parts", |text| text);
    env.open_at(NOW).goal(None, Some(goal(GOAL))).unwrap();
    let parts = run_at(&env, NOW).await;
    let text = text_of(&parts, "CEO goal:g1");
    assert_eq!(text.trim_end(), format!("{}{GOAL}", heading("CEO goal:g1")));
}

/// Plan decision 10: a target with no period names none.
#[tokio::test]
async fn a_target_with_no_period_is_said_on_its_own() {
    let env = env("prompt-parts", |text| text);
    let value = GoalValueDto {
        target: Some("40".into()),
        ..goal(GOAL)
    };
    let o = env.open_at(NOW);
    o.goal(None, Some(value)).unwrap();
    let sheet = o.received("alpha").pop().unwrap();
    drop(o);
    let parts = run_at(&env, NOW).await;
    let text = text_of(&parts, "CEO goal:g1");
    assert!(text.trim_end().ends_with("Target: 40."), "{text}");
    assert_eq!(text, format!("{}{}", heading("CEO goal:g1"), sheet.text));
}

/// Plan decision 3: a run that waits at its gate past the goal's last day
/// goes on with the goal it was planned with, while a note is dropped by the
/// clock of the step that starts.
#[tokio::test]
async fn a_run_going_on_keeps_its_goal_and_drops_an_expired_note() {
    let env = env("hand-offs", |text| {
        format!(
            "{text}goals:\n  - {{id: g1, text: {GOAL}, ends: 2026-12-31}}\nguidance:\n  - {{id: n1, text: {NOTE}, team: core, expires: 2027-01-01}}\n"
        )
    });
    let model = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("a draft")]));
    let served = model.clone();
    let providers: am_app::cli::Providers =
        Arc::new(move |_model: &ModelRef| Ok(served.clone() as Arc<dyn LlmProvider>));
    let project = env.root.to_string_lossy().into_owned();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let ctx = RunContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(providers.clone()),
        clock: FakeClock::at("2026-12-31T12:00:00Z"),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let argv = ["gated", "--project", &project].map(String::from);
    let code = first_load::run(&argv, ctx, &mut out, &mut err).await;
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));

    let term = FakeTerminal::new();
    term.line("a");
    let ctx = am_app::cli::GateContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term),
        providers: am_app::cli::fixed(providers),
        clock: FakeClock::at("2027-01-01T12:00:00Z"),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let argv = ["--project", &project].map(String::from);
    let code = am_app::cli::gate(&argv, ctx, &mut out, &mut err).await;
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));

    let id = am_config::read_company(&env.root)
        .unwrap()
        .project_id
        .unwrap();
    let reader = Reader::open(&env.places.base.project(&id).state_db()).unwrap();
    let run = reader.runs().unwrap().remove(0);
    let parts_of = |key: &str| {
        let steps = reader.steps(&run.id).unwrap();
        let step = steps.iter().find(|s| s.step_key == key).unwrap();
        reader.prompt_parts(&step.id).unwrap()
    };
    let (before, after) = (parts_of("draft"), parts_of("publish"));
    assert!(labels(&before).contains(&"CEO goal:g1"));
    assert!(labels(&before).contains(&"Guidance:n1"));
    assert!(
        labels(&after).contains(&"CEO goal:g1"),
        "{:?}",
        labels(&after)
    );
    assert!(!labels(&after).contains(&"Guidance:n1"));
}

/// The prompt and the seat sheet are filled by the same rule: a goal and a
/// note for another part of the company are in neither.
#[tokio::test]
async fn what_does_not_reach_the_seat_is_in_neither_its_prompt_nor_its_sheet() {
    let env = env("prompt-parts", |text| {
        format!("{text}  - id: other\n    name: Other team\n")
    });
    {
        let o = env.open_at(NOW);
        o.goal(
            None,
            Some(GoalValueDto {
                team: Some("other".into()),
                ..goal(GOAL)
            }),
        )
        .unwrap();
        o.note(None, Some(team_note(NOTE, "other"))).unwrap();
        assert_eq!(o.received_labels("alpha"), ["Goal", "Backstory"]);
    }
    let parts = run_at(&env, NOW).await;
    assert!(
        labels(&parts)
            .iter()
            .all(|l| !l.starts_with("CEO goal") && !l.starts_with("Guidance")),
        "{:?}",
        labels(&parts)
    );
}

// ---- Story 5.36 (DR-492): a project whose older files wait for an update

/// `valid` with every config file written for version 1, a goal and a note in force.
fn older() -> Env {
    let env = env("valid", |text| {
        format!(
            "{}goals:\n  - {{id: g1, text: {GOAL}, ends: 2026-12-31}}\nguidance:\n  - {{id: n1, text: {NOTE}, team: core, expires: 2027-01-01}}\n",
            text.replace("schema_version: 2\n", "schema_version: 1\n")
        )
    });
    for file in am_config::grant_files(&env.root).into_keys() {
        let path = env.root.join(&file);
        let old = std::fs::read_to_string(&path)
            .unwrap()
            .replace("schema_version: 2\n", "schema_version: 1\n");
        std::fs::write(path, old).unwrap();
    }
    env
}

#[test]
fn the_org_of_a_project_with_older_files_has_its_hats_goals_and_hash() {
    let env = older();
    let o = env.open_at(NOW);
    let org = o.org();
    assert_eq!(org.company, "Example Project");
    assert_eq!(
        org.hats.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        ["owner", "reviewer"]
    );
    assert_eq!(org.goals.len(), 1, "{:?}", org.goals);
    assert_eq!(org.goals[0].text, GOAL);
    assert_eq!(org.guidance.len(), 1, "{:?}", org.guidance);
    assert_eq!(org.guidance[0].text, NOTE);
    // The hash is of the file as it stands, the old bytes an edit is built on.
    assert_eq!(
        org.company_sha256,
        am_config::sha256_hex(o.text().as_bytes())
    );
}

#[test]
fn a_goal_or_note_on_a_project_with_older_files_is_refused_naming_the_update() {
    let env = older();
    let o = env.open_at(NOW);
    let before = o.text();
    let words = |r: Result<EditedDto, EditRefusal>| r.unwrap_err().words;
    for said in [
        words(o.goal(None, Some(goal("New goal.")))),
        words(o.note(None, Some(team_note("New note.", "core")))),
    ] {
        assert!(said.contains("update"), "{said}");
        assert!(said.contains("Nothing was written"), "{said}");
        assert!(!said.contains("does not load"), "{said}");
    }
    assert_eq!(o.text(), before);
}
