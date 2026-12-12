//! Epic 4 story 23 at the store (AD-27 Today line, amended 2026-12-05;
//! matrix rows 2 and 4b): the journal's `today` slot and the writer's check
//! of it.
//!
//! - Migration 0028 rebuilds `prompt_parts` with `'today'` in its slot
//!   CHECK, keeping every row and id and its three append-only triggers;
//!   the schema is version 28.
//! - `PromptSlot::Today` (`"today"`) sits between `SavedLinks` and `Step`:
//!   kind instruction, never repeated, never tainted, label exactly
//!   `Today`.
//! - `WriteCommand::StartAttempt { started_at, .. }`: the writer stores the
//!   command's instant as the attempt's `started_at` (never its own clock)
//!   and accepts a `today` part only when its text is exactly the
//!   am-domain line for that instant and the zone the text names.
//! - Refused, in words and with nothing written: `Today` in another slot, a
//!   `today` part with another label or tainted, a second `today` part, one
//!   out of order, one whose text is not the line for `started_at`.
//! - An attempt with no `today` part is still accepted (spike journal,
//!   pre-migration resumes).
//!
//! Written before migration 0028, the slot or `started_at` exist (tests
//! first, 2026-12-05).
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use am_domain::today::{TODAY_LABEL, today_line};
use am_domain::{Actor, RuntimeLayout, Taint};
use am_store::{
    NewPromptPart, OpenReport, PromptKind, PromptSlot, Reader, SCHEMA_VERSION, Store, StoreError,
    WriteCommand,
};
use rusqlite::types::Value as Cell;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

const HASH: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";

/// The schema version before migration 0028.
const BEFORE_TODAY: i64 = 27;

/// The attempt's start, as the engine reads it from the run's clock
/// (milliseconds, the journal's precision).
const STARTED: &str = "2026-12-05T06:30:00.123Z";

/// The line for [`STARTED`] in Asia/Kolkata (matrix row 3).
const KOLKATA: &str = "Today is 2026-12-05 (Asia/Kolkata, UTC+05:30).";

/// The writer's own clock in these tests: far from [`STARTED`], so a
/// `started_at` stamped by the writer is caught.
const WRITER_CLOCK: &str = "2030-01-01T00:00:00Z";

fn at(text: &str) -> jiff::Timestamp {
    text.parse().unwrap()
}

fn sys() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn layout(root: &Path) -> RuntimeLayout {
    RuntimeLayout::at(root.join("rt"))
}

fn db(root: &Path) -> PathBuf {
    layout(root).state_db()
}

fn open_project(root: &Path) -> Result<(Store, OpenReport), StoreError> {
    am_store::open_runtime(&layout(root), "test-mac".into())
}

fn existing_runtime(root: &Path) {
    let dir = layout(root).dir().to_path_buf();
    std::fs::create_dir(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

fn audit_entries(reader: &Reader) -> Vec<Value> {
    let mut out = Vec::new();
    reader.export_audit_jsonl(&mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

// ------------------------------------------------------------ schema

#[test]
fn migration_0028_is_the_schema() {
    // Story 4.28 adds 0030 (untrusted words); story 4.1 adds 0031 (schedules).
    assert_eq!(SCHEMA_VERSION, 32);
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    assert_eq!(store.reader().unwrap().schema_version().unwrap(), 32);
}

#[test]
fn the_slot_is_today() {
    assert_eq!(PromptSlot::Today.as_str(), "today");
    assert_eq!(TODAY_LABEL, "Today");
}

/// A schema-27 database with one run, one attempt and three prompt parts,
/// written by hand.
fn database_at_27(root: &Path) -> PathBuf {
    existing_runtime(root);
    let path = db(root);
    am_store::testing::database_at_version(&path, BEFORE_TODAY).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash, finished_at)
               VALUES ('r1', 'wf', 'manual', 'running', '2026-12-01T10:00:00.000Z', '2026-12-01T10:00:09.000Z', '{HASH}', NULL);
             INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, taint, updated_at)
               VALUES ('r1-a', 'r1', 'a', 0, 1, 'queued', 0, '2026-12-01T10:00:01.000Z');
             UPDATE step_runs SET status = 'running', started_at = '2026-12-01T10:00:01.000Z' WHERE id = 'r1-a';
             INSERT INTO prompt_parts (id, step_run_id, call_seq, ord, slot, kind, label, taint, text, bytes, sha256, created_at)
               VALUES (7, 'r1-a', 0, 1, 'role', 'instruction', 'Role instructions', 0, 'role text', 9, NULL, '2026-12-01T10:00:01.000Z');
             INSERT INTO prompt_parts (id, step_run_id, call_seq, ord, slot, kind, label, taint, text, bytes, sha256, created_at)
               VALUES (8, 'r1-a', 0, 2, 'step', 'instruction', 'Step instruction', 0, 'step text', 9, NULL, '2026-12-01T10:00:01.000Z');
             INSERT INTO prompt_parts (id, step_run_id, call_seq, ord, slot, kind, label, taint, text, bytes, sha256, created_at)
               VALUES (9, 'r1-a', 0, 3, 'untrusted', 'untrusted', 'test:page', 1, 'page', 4, NULL, '2026-12-01T10:00:01.000Z');"
        ))
        .unwrap();
    path
}

fn prompt_rows(path: &Path) -> Vec<Vec<Cell>> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut st = conn
        .prepare(
            "SELECT id, step_run_id, call_seq, ord, slot, kind, label, taint, text, bytes, sha256, created_at
             FROM prompt_parts ORDER BY id",
        )
        .unwrap();
    st.query_map([], |r| {
        (0..12)
            .map(|i| r.get::<_, Cell>(i))
            .collect::<rusqlite::Result<Vec<Cell>>>()
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// The three triggers on `prompt_parts`, by name, with their SQL.
fn triggers(path: &Path) -> Vec<(String, String)> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut st = conn
        .prepare(
            "SELECT name, sql FROM sqlite_master
             WHERE type = 'trigger' AND tbl_name = 'prompt_parts' ORDER BY name",
        )
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

const TODAY_ROW: &str = "INSERT INTO prompt_parts (step_run_id, call_seq, ord, slot, kind, label, taint, text, bytes, sha256, created_at)
   VALUES ('r1-a', 0, 4, 'today', 'instruction', 'Today', 0, 'x', 1, NULL, '2026-12-01T10:00:01.000Z')";

/// Migration 0028: every `prompt_parts` row is kept with its id, the three
/// append-only triggers are made again as they were, the 27 to 28 step is
/// reported, and the slot CHECK now takes `today` (it did not before).
#[test]
fn migration_0028_keeps_every_part_and_its_triggers() {
    let dir = tempfile::tempdir().unwrap();
    let path = database_at_27(dir.path());
    let rows_before = prompt_rows(&path);
    let triggers_before = triggers(&path);
    assert_eq!(rows_before.len(), 3);
    assert_eq!(
        triggers_before
            .iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>(),
        [
            "prompt_parts_never_replaced",
            "prompt_parts_no_delete",
            "prompt_parts_no_update"
        ]
    );
    assert!(
        Connection::open(&path)
            .unwrap()
            .execute(TODAY_ROW, [])
            .is_err(),
        "version 27 has no `today` slot"
    );

    let (store, report) = open_project(dir.path()).unwrap();

    assert_eq!(report.version, SCHEMA_VERSION);
    let step = report
        .applied
        .iter()
        .find(|m| m.from == BEFORE_TODAY)
        .expect("the 27 to 28 step is reported");
    assert_eq!(step.to, BEFORE_TODAY + 1);
    assert!(step.backup.is_some(), "a pre-migration copy (AD-7)");
    assert_eq!(prompt_rows(&path), rows_before, "every part, id for id");
    assert_eq!(
        triggers(&path),
        triggers_before,
        "the three triggers, as they were"
    );

    let c = Connection::open(&path).unwrap();
    c.execute(TODAY_ROW, []).expect("version 28 takes `today`");
    assert!(
        c.execute("UPDATE prompt_parts SET label = 'x' WHERE id = 7", [])
            .is_err(),
        "still append-only"
    );
    assert!(
        c.execute("DELETE FROM prompt_parts WHERE id = 7", [])
            .is_err(),
        "still append-only"
    );
    drop(c);
    let parts = store.reader().unwrap().prompt_parts("r1-a").unwrap();
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[3].slot, PromptSlot::Today);
}

// ------------------------------------------------------------ the writer

fn part(
    slot: PromptSlot,
    kind: PromptKind,
    label: &str,
    taint: Taint,
    text: Option<&str>,
) -> NewPromptPart {
    NewPromptPart {
        slot,
        kind,
        label: label.into(),
        taint,
        text: text.map(str::to_string),
    }
}

fn instruction(slot: PromptSlot, label: &str, text: &str) -> NewPromptPart {
    part(
        slot,
        PromptKind::Instruction,
        label,
        Taint::Clean,
        Some(text),
    )
}

fn role() -> NewPromptPart {
    instruction(PromptSlot::Role, "Role instructions", "role text")
}

fn step_part() -> NewPromptPart {
    instruction(PromptSlot::Step, "Step instruction", "step text")
}

fn today(text: &str) -> NewPromptPart {
    instruction(PromptSlot::Today, "Today", text)
}

struct Rig {
    _dir: tempfile::TempDir,
    store: Store,
    b: String,
}

fn rig() -> Rig {
    am_store::testing::set_writer_clock(Some(Box::new(|| at(WRITER_CLOCK))));
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = open_project(dir.path()).unwrap();
    store
        .writer()
        .exec(
            owner(),
            WriteCommand::CreateRun {
                run_id: "run-1".into(),
                workflow: "wf".into(),
                origin: "manual".into(),
                steps: vec!["b".into()],
                config_hash: Some(HASH.into()),
                accounts_sha256: None,
                destinations: Vec::new(),
                branches: vec![],
                hand_offs: vec![],
            },
        )
        .unwrap();
    let b = store.reader().unwrap().steps("run-1").unwrap()[0]
        .id
        .clone();
    Rig {
        _dir: dir,
        store,
        b,
    }
}

impl Rig {
    fn reader(&self) -> Reader {
        self.store.reader().unwrap()
    }

    fn start(&self, started_at: &str, prompt: Vec<NewPromptPart>) -> Result<(), StoreError> {
        self.store.writer().exec(
            sys(),
            WriteCommand::StartAttempt {
                step_run_id: self.b.clone(),
                inputs: vec![],
                taint: Taint::Clean,
                prompt,
                writes: am_store::AttemptWrites {
                    seat: "seat-b".into(),
                    table: None,
                    document: None,
                },
                started_at: at(started_at),
            },
        )
    }

    fn b_row(&self) -> am_store::StepRow {
        self.reader().steps("run-1").unwrap().remove(0)
    }

    fn state(&self) -> (Vec<am_store::StepRow>, usize, usize) {
        let r = self.reader();
        (
            r.steps("run-1").unwrap(),
            audit_entries(&r).len(),
            r.prompt_parts(&self.b).unwrap().len(),
        )
    }
}

/// Rows 1 and 2: a `today` part as the last system part, before the step
/// instruction, is journaled as slot `today`, kind instruction, label
/// `Today`, taint 0, with the line as its text; the attempt's `started_at`
/// is the command's instant (not the writer's clock) and the attempt stays
/// clean.
#[test]
fn a_today_part_is_journaled_and_started_at_is_the_commands_instant() {
    let r = rig();
    let prompt = vec![
        role(),
        instruction(PromptSlot::Goal, "Goal", "goal text"),
        instruction(
            PromptSlot::SavedLinks,
            "Saved links",
            "Home — https://example.org/",
        ),
        today(KOLKATA),
        step_part(),
    ];

    r.start(STARTED, prompt.clone()).expect("accepted");

    let rows = r.reader().prompt_parts(&r.b).unwrap();
    assert_eq!(rows.len(), 5);
    let t = &rows[3];
    assert_eq!(
        (t.call_seq, t.ord, t.slot, t.kind, t.label.as_str(), t.taint),
        (
            0,
            4,
            PromptSlot::Today,
            PromptKind::Instruction,
            "Today",
            Taint::Clean
        )
    );
    assert_eq!(t.text.as_deref(), Some(KOLKATA));
    let row = r.b_row();
    assert_eq!(row.status, "running");
    assert_eq!(row.taint, Taint::Clean, "the Today part never taints");
    assert_eq!(
        row.started_at.as_deref(),
        Some(STARTED),
        "started_at is the command's instant, not the writer's clock"
    );
}

/// The writer's check uses the am-domain constructor: the line it builds
/// for the instant and zone is the one it accepts, also in a zone behind
/// UTC (the day before) and in UTC itself.
#[test]
fn the_constructors_line_is_accepted_in_any_named_zone() {
    for (instant, zone) in [
        ("2026-12-05T03:00:00.000Z", "America/New_York"),
        ("2026-12-05T20:00:00.000Z", "Asia/Kolkata"),
        ("2026-12-05T06:30:00.000Z", "UTC"),
    ] {
        let r = rig();
        let line = today_line(at(instant), &jiff::tz::TimeZone::get(zone).unwrap()).unwrap();
        r.start(instant, vec![role(), today(line.text()), step_part()])
            .unwrap_or_else(|e| panic!("{zone}: {e}"));
        assert_eq!(r.b_row().started_at.as_deref(), Some(instant));
    }
}

/// Row 6b: an attempt with no `today` part is still accepted, and its
/// `started_at` is still the command's instant.
#[test]
fn an_attempt_with_no_today_part_is_accepted() {
    let r = rig();
    r.start(STARTED, vec![role(), step_part()])
        .expect("no Today part is still a valid start");
    assert_eq!(r.b_row().status, "running");
    assert_eq!(r.b_row().started_at.as_deref(), Some(STARTED));
    assert!(
        r.reader()
            .prompt_parts(&r.b)
            .unwrap()
            .iter()
            .all(|p| p.slot != PromptSlot::Today)
    );

    // An empty prompt too (the spike journal).
    let empty = rig();
    empty.start(STARTED, vec![]).expect("empty prompt");
    assert_eq!(empty.b_row().started_at.as_deref(), Some(STARTED));
}

/// Rows 2 and 4b: the writer refuses, in words that start `refused` and
/// name the Today part, and with nothing written.
#[test]
fn the_writer_refuses_a_forged_or_misplaced_today_part() {
    let cases: Vec<(&str, Vec<NewPromptPart>)> = vec![
        (
            "the label `Today` in another slot",
            vec![
                role(),
                instruction(PromptSlot::Goal, "Today", KOLKATA),
                step_part(),
            ],
        ),
        (
            "the label `Today` on a trusted input",
            vec![
                role(),
                step_part(),
                part(
                    PromptSlot::Untrusted,
                    PromptKind::Untrusted,
                    "Today",
                    Taint::Tainted,
                    Some(KOLKATA),
                ),
            ],
        ),
        (
            "a today part with another label",
            vec![
                role(),
                instruction(PromptSlot::Today, "Date", KOLKATA),
                step_part(),
            ],
        ),
        (
            "a tainted today part",
            vec![
                role(),
                part(
                    PromptSlot::Today,
                    PromptKind::Instruction,
                    "Today",
                    Taint::Tainted,
                    Some(KOLKATA),
                ),
                step_part(),
            ],
        ),
        (
            "a today part of another kind",
            vec![
                role(),
                part(
                    PromptSlot::Today,
                    PromptKind::Untrusted,
                    "Today",
                    Taint::Tainted,
                    Some(KOLKATA),
                ),
                step_part(),
            ],
        ),
        (
            "a second today part",
            vec![role(), today(KOLKATA), today(KOLKATA), step_part()],
        ),
        (
            "a today part before saved links",
            vec![
                role(),
                today(KOLKATA),
                instruction(PromptSlot::SavedLinks, "Saved links", "Home"),
                step_part(),
            ],
        ),
        (
            "a today part after the step instruction",
            vec![role(), step_part(), today(KOLKATA)],
        ),
        (
            "a date other than started_at's",
            vec![
                role(),
                today("Today is 2026-12-06 (Asia/Kolkata, UTC+05:30)."),
                step_part(),
            ],
        ),
        (
            "a forged old date",
            vec![
                role(),
                today("Today is 1999-01-01 (UTC, UTC+00:00)."),
                step_part(),
            ],
        ),
        (
            "an offset the zone does not have at started_at",
            vec![
                role(),
                today("Today is 2026-12-05 (Asia/Kolkata, UTC+00:00)."),
                step_part(),
            ],
        ),
        (
            "a zone that does not exist",
            vec![
                role(),
                today("Today is 2026-12-05 (Mars/Olympus, UTC+05:30)."),
                step_part(),
            ],
        ),
        (
            "free text",
            vec![
                role(),
                today("Today is whatever the model says."),
                step_part(),
            ],
        ),
        (
            "the line with a heading",
            vec![
                role(),
                today(&format!("## Today\n\n{KOLKATA}")),
                step_part(),
            ],
        ),
        ("no text", {
            let mut t = today(KOLKATA);
            t.text = None;
            vec![role(), t, step_part()]
        }),
    ];
    for (what, prompt) in cases {
        let r = rig();
        let before = r.state();
        let refused = r.start(STARTED, prompt).expect_err(what).to_string();
        assert!(refused.contains("refused"), "{what}: {refused}");
        assert!(
            refused.to_lowercase().contains("today"),
            "{what}: names the Today part: {refused}"
        );
        assert_eq!(r.state(), before, "{what}: nothing was written");
        assert_eq!(r.b_row().status, "queued", "{what}");
        assert_eq!(r.b_row().started_at, None, "{what}");
    }
}

/// Row 4b again: the right line for another instant is refused; the same
/// line for its own instant is accepted (the check is tied to
/// `started_at`, not to the writer's clock or today's wall date).
#[test]
fn the_line_must_be_the_one_for_started_at() {
    let r = rig();
    let refused = r
        .start(
            "2026-12-05T20:00:00.000Z",
            vec![role(), today(KOLKATA), step_part()],
        )
        .expect_err("20:00Z is already 2026-12-06 in Kolkata");
    assert!(refused.to_string().contains("refused"), "{refused}");
    r.start(STARTED, vec![role(), today(KOLKATA), step_part()])
        .expect("the line for STARTED");
}
