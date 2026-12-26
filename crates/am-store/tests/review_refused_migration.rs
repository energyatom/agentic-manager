//! Epic 4 story 30 (AD-7; plan matrix row 8): migration 0037 is additive. A
//! version-36 database with an open and a resolved Inbox item opens at 37
//! behind AD-7's pre-migration copy; every old column of every row reads as
//! before and the new columns are NULL. Written before the migration exists
//! (2026-12-13).
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use am_domain::RuntimeLayout;
use am_store::{Reader, SCHEMA_VERSION};
use rusqlite::{Connection, types::Value};

const BEFORE: i64 = 36;

const OLD_COLUMNS: &str = "id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at, resolved_at, resolved_by, decision, note, max_returns, choices, choice, closed, closed_at, closed_by, review_delivery, expired_at, body_untrusted";

fn layout(root: &Path) -> RuntimeLayout {
    RuntimeLayout::at(root.join("rt"))
}

fn database_at_36(root: &Path) -> PathBuf {
    let rt = layout(root).dir().to_path_buf();
    std::fs::create_dir(&rt).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = layout(root).state_db();
    am_store::testing::database_at_version(&path, BEFORE).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            r#"
INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
  VALUES ('r1', 'wf', 'manual', 'running', '2026-12-12T09:00:00.000Z', '2026-12-12T09:00:00.000Z', 'h');
INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
  VALUES ('s1', 'r1', 'a', 0, 1, 'queued', NULL, 0, '2026-12-12T09:00:00.000Z');
INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at)
  VALUES ('i1', 'failure', 'open', 'r1', 's1', 's1', 0, 'Step a failed', 'Re-run step a.', '2026-12-12T09:00:04.000Z');
INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at)
  VALUES ('i2', 'question', 'open', 'r1', 's1', 's1', 0, 'Step a asks', 'Which one?', '2026-12-12T09:00:04.000Z');
UPDATE inbox_items SET status = 'resolved', decision = 'answer', note = 'the first', resolved_by = '{"kind":"human","person":"owner","hat":"Owner"}', resolved_at = '2026-12-12T09:00:05.000Z' WHERE id = 'i2';
            "#,
        )
        .unwrap();
    path
}

fn items(path: &Path, columns: &str) -> Vec<Vec<Value>> {
    let c = Connection::open(path).unwrap();
    let mut st = c
        .prepare(&format!("SELECT {columns} FROM inbox_items ORDER BY id"))
        .unwrap();
    let n = st.column_count();
    st.query_map([], |r| (0..n).map(|i| r.get(i)).collect())
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn migration_0037_is_additive_and_keeps_every_row() {
    assert_eq!(SCHEMA_VERSION, 54);
    let dir = tempfile::tempdir().unwrap();
    let path = database_at_36(dir.path());
    let before = items(&path, OLD_COLUMNS);

    let (store, report) = am_store::open_runtime(&layout(dir.path()), "test-mac".into()).unwrap();

    let step = report
        .applied
        .iter()
        .find(|m| (m.from, m.to) == (BEFORE, BEFORE + 1))
        .unwrap_or_else(|| panic!("36 to 37 is applied: {report:?}"));
    let backup = step.backup.clone().expect("AD-7's pre-migration copy");
    assert!(backup.is_file(), "{}", backup.display());
    assert_eq!(items(&path, OLD_COLUMNS), before, "no old value changed");
    let new = items(
        &path,
        "closed_refused, closed_refused_at, closed_refused_by",
    );
    assert_eq!(new, vec![vec![Value::Null; 3]; 2]);
    let read = Reader::open(&path).unwrap().open_items().unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].closed, None);
    drop(store);
}
