//! Story 5.8 (R7, R8; AD-15, AD-27, AD-35): `company.yaml`'s `goals:` and
//! `guidance:`, how they load, what the loader refuses at its line, which
//! seats each one reaches, and when each ends in the company's time zone.
//! One set of functions decides it for the prompt, the seat sheet and the
//! chart. Written before the lists exist.
#![forbid(unsafe_code)]

mod common;

use std::path::Path;
use std::sync::Arc;

use am_config::{ConfigEdit, ConfigSnapshot, ConfigWriter, EditOp};
use am_testkit::InMemoryConfigHistory;
use common::{at, copy_of, errors, findings, snapshot, write};
use jiff::Timestamp;
use jiff::civil::date;
use serde_json::json;

const COMPANY: &str = "company.yaml";

/// Teams: `sub` sits under `left`, `left` under `top`; `right` and `far`
/// stand alone. Seats: `right-a` reports into `left`, `right-b` to it.
const TEAMS: &str = "schema_version: 2
name: Small Project
timezone: Asia/Kolkata
currency: EUR
teams:
  - {id: top, name: Top team}
  - {id: left, name: Left team, parent: top}
  - {id: sub, name: Sub team, parent: left}
  - {id: right, name: Right team}
  - {id: far, name: Far team}
";

const SEATS: &[(&str, &str, &str, Option<&str>)] = &[
    ("boss", "Human seat", "top", None),
    ("top-a", "Analyst", "top", None),
    ("left-head", "Head", "left", Some("boss")),
    ("left-a", "Analyst", "left", Some("left-head")),
    ("sub-a", "Analyst", "sub", None),
    ("right-a", "Analyst", "right", Some("left-a")),
    ("right-b", "Analyst", "right", Some("right-a")),
    ("far-a", "Analyst", "far", None),
];

/// The project whose `company.yaml` ends with `lists`.
fn project(lists: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), COMPANY, &format!("{TEAMS}{lists}"));
    for (id, role, team, reports_to) in SEATS {
        let reports = reports_to.map_or(String::new(), |r| format!("reports_to: {r}\n"));
        write(
            dir.path(),
            &format!("seats/{id}.md"),
            &format!(
                "---\nschema_version: 2\nname: {id}\nrole: {role}\nteam: {team}\n{reports}---\nDo the work.\n"
            ),
        );
    }
    dir
}

fn snap(lists: &str) -> ConfigSnapshot {
    snapshot(project(lists).path())
}

fn ts(t: &str) -> Timestamp {
    t.parse().unwrap()
}

const NOW: &str = "2026-12-28T06:00:00Z";

/// The seats whose goals at `now` hold `id`, in id order.
fn goal_seats(s: &ConfigSnapshot, id: &str, now: &str) -> Vec<String> {
    s.seats()
        .keys()
        .filter(|seat| s.goals_for(seat, ts(now)).iter().any(|g| g.id == id))
        .cloned()
        .collect()
}

/// The seats whose guidance holds `id`, in id order.
fn note_seats(s: &ConfigSnapshot, id: &str) -> Vec<String> {
    s.seats()
        .keys()
        .filter(|seat| s.guidance_for(seat).iter().any(|n| n.id == id))
        .cloned()
        .collect()
}

// ---- loading

#[test]
fn both_lists_load_in_file_order_with_every_field() {
    let s = snap(
        "goals:
  - {id: g1, text: Deliver the report every week., team: left, target: 40, period: quarter, ends: 2027-03-31}
  - {id: g2, text: Answer within a day.}
guidance:
  - {id: n1, text: State confidence for every finding., team: left, expires: 2027-01-27}
  - {id: n2, text: Keep it short., seat: left-a}
",
    );
    let c = s.company();
    let ids: Vec<&str> = c.goals.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(ids, ["g1", "g2"]);
    let g = &c.goals[0];
    assert_eq!(g.text, "Deliver the report every week.");
    assert_eq!(g.team.as_deref(), Some("left"));
    assert_eq!(g.target.as_deref(), Some("40"), "kept as its text");
    assert_eq!(g.period.as_deref(), Some("quarter"));
    assert_eq!(g.ends, Some(date(2027, 3, 31)));
    let g = &c.goals[1];
    assert_eq!(
        (&g.team, &g.target, &g.period, &g.ends),
        (&None, &None, &None, &None),
        "only id and text are required"
    );
    let n = &c.guidance[0];
    assert_eq!(n.id, "n1");
    assert_eq!(n.text, "State confidence for every finding.");
    assert_eq!((n.team.as_deref(), n.seat.as_deref()), (Some("left"), None));
    assert_eq!(n.expires, Some(date(2027, 1, 27)));
    let n = &c.guidance[1];
    assert_eq!(
        (n.team.as_deref(), n.seat.as_deref()),
        (None, Some("left-a"))
    );
    assert_eq!(n.expires, None);
}

#[test]
fn a_project_with_neither_list_has_none() {
    let s = snap("");
    assert!(s.company().goals.is_empty());
    assert!(s.company().guidance.is_empty());
    assert!(s.goals_for("left-a", ts(NOW)).is_empty());
    assert!(s.guidance_for("left-a").is_empty());
    assert!(s.active_goals(ts(NOW)).is_empty());
    assert!(s.active_guidance(ts(NOW)).is_empty());
}

#[test]
fn a_target_keeps_every_digit_it_was_written_with() {
    for target in ["0", "40.25", "0.000001", "123456789012.123456"] {
        let s = snap(&format!(
            "goals:\n  - {{id: g1, text: Words., target: {target}}}\n"
        ));
        assert_eq!(s.company().goals[0].target.as_deref(), Some(target));
    }
}

/// The project with one bad `item` under `list:` has an error at that
/// item's line, with a fix, and gives no snapshot.
#[track_caller]
fn refused(list: &str, item: &str, message: &str) {
    let p = project(&format!("{list}:\n  - {item}\n"));
    let line = u32::try_from(TEAMS.lines().count()).unwrap() + 2;
    let found = findings(p.path());
    let f = at(&found, COMPANY, line, message);
    assert!(errors(&found).contains(&f), "{item}: an error: {f:?}");
    assert!(!f.fix.is_empty(), "{item}: a fix");
    assert!(
        am_config::load(p.path()).unwrap().snapshot.is_none(),
        "{item}: not loaded"
    );
}

#[test]
fn an_unknown_team_or_seat_is_an_error_at_its_line() {
    refused(
        "goals",
        "{id: g1, text: Words., team: nowhere}",
        "unknown team 'nowhere'",
    );
    refused(
        "guidance",
        "{id: n1, text: Words., team: nowhere}",
        "unknown team 'nowhere'",
    );
    refused(
        "guidance",
        "{id: n1, text: Words., seat: nobody}",
        "unknown seat 'nobody'",
    );
}

#[test]
fn a_note_names_exactly_one_of_team_and_seat() {
    for item in [
        "{id: n1, text: Words.}",
        "{id: n1, text: Words., team: left, seat: left-a}",
    ] {
        refused("guidance", item, "");
        let p = project(&format!("guidance:\n  - {item}\n"));
        let found = findings(p.path());
        let errs = errors(&found);
        assert_eq!(errs.len(), 1, "{item}: {errs:#?}");
        for word in ["team", "seat"] {
            assert!(errs[0].fix.contains(word), "{item}: {}", errs[0].fix);
        }
    }
}

#[test]
fn a_date_that_is_not_a_real_day_is_an_error() {
    for day in ["2027-02-30", "2027-13-01", "2027-2-3", "soon", "20270131"] {
        refused(
            "goals",
            &format!("{{id: g1, text: Words., ends: {day}}}"),
            "ends",
        );
        refused(
            "guidance",
            &format!("{{id: n1, text: Words., team: left, expires: {day}}}"),
            "expires",
        );
    }
}

#[test]
fn a_target_that_is_not_a_plain_decimal_and_an_unknown_period_are_errors() {
    for target in ["-1", "1.1234567", "1234567890123", "1e3", "forty", ".inf"] {
        refused(
            "goals",
            &format!("{{id: g1, text: Words., target: {target}}}"),
            "target",
        );
    }
    refused("goals", "{id: g1, text: Words., period: decade}", "period");
}

// ---- who each one reaches

#[test]
fn a_company_goal_reaches_every_ai_seat_and_never_a_human_seat() {
    let s = snap("goals:\n  - {id: g1, text: Words.}\n");
    assert_eq!(
        goal_seats(&s, "g1", NOW),
        [
            "far-a",
            "left-a",
            "left-head",
            "right-a",
            "right-b",
            "sub-a",
            "top-a"
        ]
    );
}

#[test]
fn a_team_goal_or_note_reaches_the_team_the_teams_under_it_and_who_reports_through_it() {
    let s = snap(
        "goals:
  - {id: g1, text: Words., team: left}
  - {id: g2, text: Words., team: top}
  - {id: g3, text: Words., team: sub}
guidance:
  - {id: n1, text: Words., team: left}
  - {id: n2, text: Words., team: top}
  - {id: n3, text: Words., team: sub}
",
    );
    let left = ["left-a", "left-head", "right-a", "right-b", "sub-a"];
    assert_eq!(goal_seats(&s, "g1", NOW), left);
    assert_eq!(note_seats(&s, "n1"), left);
    // `boss` is a person, so `top` never reaches that seat, only through it.
    let top = [
        "left-a",
        "left-head",
        "right-a",
        "right-b",
        "sub-a",
        "top-a",
    ];
    assert_eq!(goal_seats(&s, "g2", NOW), top);
    assert_eq!(note_seats(&s, "n2"), top);
    assert_eq!(goal_seats(&s, "g3", NOW), ["sub-a"]);
    assert_eq!(note_seats(&s, "n3"), ["sub-a"]);
}

#[test]
fn a_seat_note_reaches_the_seat_and_the_seats_that_report_up_to_it() {
    let s = snap(
        "guidance:
  - {id: n1, text: Words., seat: left-a}
  - {id: n2, text: Words., seat: far-a}
",
    );
    assert_eq!(note_seats(&s, "n1"), ["left-a", "right-a", "right-b"]);
    assert_eq!(note_seats(&s, "n2"), ["far-a"]);
}

/// Writes one more seat into `p`.
fn add_seat(p: &tempfile::TempDir, id: &str, role: &str, team: &str, reports_to: &str) {
    let reports = match reports_to {
        "" => String::new(),
        r => format!("reports_to: {r}\n"),
    };
    write(
        p.path(),
        &format!("seats/{id}.md"),
        &format!(
            "---\nschema_version: 2\nname: {id}\nrole: {role}\nteam: {team}\n{reports}---\nDo the work.\n"
        ),
    );
}

/// Plan decision 7: a seat with no `reports_to` reports to its team's Head.
#[test]
fn a_seat_that_names_nobody_reports_to_its_teams_head() {
    let p = project("guidance:\n  - {id: n1, text: Words., seat: left-head}\n");
    add_seat(&p, "left-free", "Analyst", "left", "");
    let s = snapshot(p.path());
    assert_eq!(
        note_seats(&s, "n1"),
        ["left-a", "left-free", "left-head", "right-a", "right-b"]
    );
}

/// Plan decision 7: a Head that names a seat of its own team which names
/// nobody goes round in a circle; the walk stops at a seat already met.
#[test]
fn a_reporting_chain_that_goes_round_stops_at_a_seat_already_met() {
    let p = project(
        "goals:\n  - {id: g1, text: Words., team: top}\nguidance:\n  - {id: n1, text: Words., seat: far-head}\n",
    );
    add_seat(&p, "far-head", "Head", "far", "far-a");
    let s = snapshot(p.path());
    assert_eq!(note_seats(&s, "n1"), ["far-a", "far-head"]);
    assert!(
        !goal_seats(&s, "g1", NOW)
            .iter()
            .any(|x| x.starts_with("far")),
        "ends, and reaches neither"
    );
}

/// Plan decision 9: as two hats with one id are.
#[test]
fn two_goals_or_two_notes_with_one_id_are_an_error() {
    for (list, item) in [
        ("goals", "{id: x1, text: Words.}"),
        ("guidance", "{id: x1, text: Words., team: left}"),
    ] {
        let p = project(&format!("{list}:\n  - {item}\n  - {item}\n"));
        let found = findings(p.path());
        let errs = errors(&found);
        assert_eq!(errs.len(), 1, "{list}: {errs:#?}");
        assert!(errs[0].message.contains("x1"), "{:?}", errs[0]);
        assert!(!errs[0].fix.is_empty());
        assert!(am_config::load(p.path()).unwrap().snapshot.is_none());
    }
    // A goal and a note are two lists: each may have its own `x1`.
    snap("goals:\n  - {id: x1, text: Words.}\nguidance:\n  - {id: x1, text: Words., team: left}\n");
}

#[test]
fn what_reaches_a_seat_keeps_the_files_order() {
    let s = snap(
        "goals:
  - {id: g2, text: Older., team: left}
  - {id: g1, text: Newer.}
guidance:
  - {id: n5, text: Older., seat: left-a}
  - {id: n2, text: Newer., team: left}
",
    );
    let goals: Vec<String> = s
        .goals_for("left-a", ts(NOW))
        .into_iter()
        .map(|g| g.id)
        .collect();
    assert_eq!(goals, ["g2", "g1"]);
    let notes: Vec<String> = s.guidance_for("left-a").into_iter().map(|n| n.id).collect();
    assert_eq!(notes, ["n5", "n2"]);
}

// ---- when each one ends (the company zone is UTC+05:30)

#[test]
fn a_note_ends_at_the_start_of_its_expires_day_in_the_company_zone() {
    let s = snap(
        "guidance:
  - {id: n1, text: Words., team: left, expires: 2027-01-27}
  - {id: n2, text: Words., team: left}
",
    );
    let [n1, n2] = &s.company().guidance[..] else {
        panic!("two notes")
    };
    assert_eq!(s.expires_at(n1), Some(ts("2027-01-26T18:30:00Z")));
    assert_eq!(s.expires_at(n2), None);
    let active = |now: &str| -> Vec<String> {
        s.active_guidance(ts(now))
            .into_iter()
            .map(|n| n.id)
            .collect()
    };
    assert_eq!(active("2027-01-26T18:29:59Z"), ["n1", "n2"]);
    assert_eq!(active("2027-01-26T18:30:00Z"), ["n2"]);
    // The engine drops an expired note by its own clock, so this one stays.
    assert_eq!(s.guidance_for("left-a").len(), 2);
}

#[test]
fn the_days_left_are_counted_in_the_companys_days() {
    let s = snap(
        "guidance:
  - {id: n1, text: Words., team: left, expires: 2027-01-27}
  - {id: n2, text: Words., team: left}
",
    );
    let [n1, n2] = &s.company().guidance[..] else {
        panic!("two notes")
    };
    // 28 December in the company's zone, both at its start and at its end.
    assert_eq!(s.days_left(n1, ts("2026-12-27T18:30:00Z")), Some(30));
    assert_eq!(s.days_left(n1, ts("2026-12-28T18:29:59Z")), Some(30));
    assert_eq!(s.days_left(n1, ts("2026-12-28T18:30:00Z")), Some(29));
    assert_eq!(s.days_left(n1, ts("2027-01-26T18:29:59Z")), Some(1));
    assert_eq!(s.days_left(n2, ts(NOW)), None);
}

#[test]
fn a_goal_lasts_to_the_end_of_its_ends_day_in_the_company_zone() {
    let s = snap(
        "goals:
  - {id: g1, text: Words., ends: 2027-03-31}
  - {id: g2, text: Words.}
",
    );
    let last = "2027-03-31T18:29:59Z";
    let after = "2027-03-31T18:30:00Z";
    let active =
        |now: &str| -> Vec<String> { s.active_goals(ts(now)).into_iter().map(|g| g.id).collect() };
    assert_eq!(active(last), ["g1", "g2"]);
    assert_eq!(active(after), ["g2"]);
    assert_eq!(goal_seats(&s, "g1", last).len(), 7);
    assert!(goal_seats(&s, "g1", after).is_empty());
    assert_eq!(goal_seats(&s, "g2", after).len(), 7);
}

// ---- a hat names its seat (owner, 2026-12-28)

const HATS: &str = "hats:
  - {id: ceo, name: CEO, seat: boss}
  - {id: chair, name: Chair, seat: deputy}
  - {id: scribe, name: Scribe}
";

/// [`project`] with a second person's seat, `deputy`.
fn two_people(lists: &str) -> tempfile::TempDir {
    let p = project(lists);
    write(
        p.path(),
        "seats/deputy.md",
        "---\nschema_version: 2\nname: deputy\nrole: Human seat\nteam: far\n---\nDo the work.\n",
    );
    p
}

/// Each hat and the seat that wears it.
fn worn(s: &ConfigSnapshot) -> Vec<(String, Option<String>)> {
    s.company()
        .hats
        .iter()
        .map(|h| (h.id.clone(), s.hat_seat(h)))
        .collect()
}

fn pairs(want: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
    want.iter()
        .map(|(hat, seat)| (hat.to_string(), seat.map(Into::into)))
        .collect()
}

#[test]
fn a_hat_is_worn_by_the_seat_it_names_and_with_several_people_else_by_nobody() {
    let s = snapshot(two_people(HATS).path());
    assert_eq!(s.company().hats[0].seat.as_deref(), Some("boss"));
    assert_eq!(s.company().hats[2].seat, None);
    assert_eq!(
        worn(&s),
        pairs(&[
            ("ceo", Some("boss")),
            ("chair", Some("deputy")),
            ("scribe", None)
        ])
    );
}

#[test]
fn a_hat_that_names_no_seat_is_the_only_persons_and_nobodys_where_there_is_none() {
    let hats = "hats:\n  - {id: ceo, name: CEO}\n";
    let p = project(hats);
    assert_eq!(worn(&snapshot(p.path())), pairs(&[("ceo", Some("boss"))]));
    assert!(findings(p.path()).iter().all(|f| f.file != COMPANY));

    write(
        p.path(),
        "seats/boss.md",
        "---\nschema_version: 2\nname: boss\nrole: Analyst\nteam: top\n---\nDo the work.\n",
    );
    assert_eq!(worn(&snapshot(p.path())), pairs(&[("ceo", None)]));
}

#[test]
fn with_several_people_a_hat_that_names_no_seat_is_a_warning_at_its_line() {
    let p = two_people(HATS);
    let found = findings(p.path());
    let line = u32::try_from(TEAMS.lines().count()).unwrap() + 4;
    let f = at(&found, COMPANY, line, "hat 'scribe'");
    assert!(common::warnings(&found).contains(&f), "{f:?}");
    assert!(f.message.contains("no card"), "nobody: {}", f.message);
    assert!(
        f.fix.contains("seat:") && f.fix.contains("deputy"),
        "{}",
        f.fix
    );
    let mine = found.iter().filter(|f| f.file == COMPANY).count();
    assert_eq!(mine, 1, "the hats that name a seat are fine: {found:#?}");
}

#[test]
fn a_hat_on_an_unknown_seat_or_on_an_ai_seat_is_an_error_at_its_line() {
    refused(
        "hats",
        "{id: ceo, name: CEO, seat: nobody}",
        "unknown seat 'nobody'",
    );
    refused(
        "hats",
        "{id: ceo, name: CEO, seat: left-a}",
        "seat 'left-a' is not a Human seat",
    );
}

#[test]
fn adding_changing_or_removing_a_hats_seat_is_not_widening() {
    let set = |hat: &str| EditOp::Set {
        path: vec!["hats".into(), hat.into(), "seat".into()],
        value: json!("deputy"),
    };
    let remove = EditOp::Remove {
        path: vec!["hats".into(), "0".into(), "seat".into()],
    };
    for (what, op) in [("add", set("2")), ("change", set("0")), ("remove", remove)] {
        let p = two_people(HATS);
        let found = ConfigWriter::open(p.path(), Arc::new(InMemoryConfigHistory::default()))
            .unwrap()
            .classify_edit(&ConfigEdit {
                file: COMPANY.into(),
                ops: vec![op],
                body: None,
            })
            .unwrap();
        assert!(found.is_empty(), "{what}: {found:?}");
    }
}

#[test]
fn every_hat_of_the_valid_fixture_names_its_seat() {
    let s = snapshot(&common::fixture("valid"));
    let hats = &s.company().hats;
    assert_eq!(hats.len(), 2);
    for h in hats {
        assert_eq!(h.seat.as_deref(), Some("owner"), "{}", h.id);
    }
}

// ---- words that grant nothing (AD-15)

#[test]
fn adding_changing_or_removing_a_goal_or_a_note_is_not_widening() {
    fn widens(root: &Path, ops: Vec<EditOp>) -> usize {
        ConfigWriter::open(root, Arc::new(InMemoryConfigHistory::default()))
            .unwrap()
            .classify_edit(&ConfigEdit {
                file: COMPANY.into(),
                ops,
                body: None,
            })
            .unwrap()
            .len()
    }
    let set = |key: &str, value: serde_json::Value| EditOp::Set {
        path: vec![key.into()],
        value,
    };
    let p = copy_of("valid");
    assert_eq!(
        widens(
            p.path(),
            vec![
                set(
                    "goals",
                    json!([{ "id": "g1", "text": "Words.", "team": "core" }])
                ),
                set(
                    "guidance",
                    json!([{ "id": "n1", "text": "Words.", "seat": "alpha" }])
                ),
            ]
        ),
        0
    );
    let p = project(
        "goals:\n  - {id: g1, text: Words., team: left}\nguidance:\n  - {id: n1, text: Words., team: left, expires: 2027-01-27}\n",
    );
    assert_eq!(
        widens(
            p.path(),
            vec![
                set("goals", json!([{ "id": "g1", "text": "Other words." }])),
                EditOp::Remove {
                    path: vec!["guidance".into()]
                },
            ]
        ),
        0
    );
}
