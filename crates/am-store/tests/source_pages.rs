//! Epic 12 story 1 at the store (AD-39, AD-10, AD-21; migration 0057): the
//! rows a Source's page gives, their provenance and the ingest report.
//!
//! - Only the import of the page's own Source, in its running load, stores
//!   rows; every row it writes is tainted and names where it came from.
//! - A row is found by its key however the key is spelled; an update keeps
//!   the columns the Source does not map and clears a mapped one the page
//!   no longer has.
//! - A row over the size cap is counted and named without its value; the
//!   page's other rows are stored.
//! - Provenance and the report never change.
#![forbid(unsafe_code)]

use am_domain::{Actor, MappedRow, RuntimeLayout, Taint};
use am_store::{LoadCommand, LoadPageRow, NewLoadPage, Store, StoreError, WriteCommand};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

const TABLE: &str = "things";
const SOURCE: &str = "pages";

struct Rig {
    _dir: tempfile::TempDir,
    store: Store,
    db: std::path::PathBuf,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let layout = RuntimeLayout::at(dir.path().join("rt"));
    let (store, _) = am_store::open_runtime(&layout, "test-mac".into()).unwrap();
    Rig {
        _dir: dir,
        store,
        db: layout.state_db(),
    }
}

fn person() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn import(source: &str) -> Actor {
    Actor::Import {
        source: format!("source:{source}"),
    }
}

fn hash(text: &str) -> String {
    hex::encode(Sha256::digest(text))
}

fn row(key_json: &str, data_json: String) -> MappedRow {
    MappedRow {
        key_json: key_json.into(),
        sha256: hash(&data_json),
        data_json,
    }
}

fn page(run: &str, url: &str, rows: Vec<MappedRow>) -> NewLoadPage {
    NewLoadPage {
        run_id: run.into(),
        source_id: SOURCE.into(),
        connector: "http-reader".into(),
        table_id: TABLE.into(),
        key: "name".into(),
        columns: vec!["name".into(), "note".into()],
        url: url.into(),
        from_url: format!("{url}?answered"),
        fetched_at: "2026-12-28T08:00:00.000Z".into(),
        sha256: hash(url),
        rows,
        rejected: vec![],
    }
}

impl Rig {
    fn exec(&self, by: Actor, command: LoadCommand) -> Result<(), StoreError> {
        self.store
            .writer()
            .exec(by, WriteCommand::Load(command))
            .map(|_| ())
    }

    /// Starts a load of [`SOURCE`], ending the one before.
    fn begin(&self) -> String {
        let engine = Actor::System {
            component: "engine".into(),
        };
        let loads = self.store.reader().unwrap().load_runs(SOURCE).unwrap();
        if loads.iter().any(|l| l.status == "running") {
            self.exec(engine, LoadCommand::EndInterrupted).unwrap();
        }
        let run_id = am_store::new_id();
        self.exec(
            person(),
            LoadCommand::Begin {
                run_id: run_id.clone(),
                step_run_id: am_store::new_id(),
                source_id: SOURCE.into(),
                origin: "manual".into(),
            },
        )
        .unwrap();
        run_id
    }

    fn commit(&self, by: Actor, page: NewLoadPage) -> Result<(), StoreError> {
        self.exec(
            by,
            LoadCommand::CommitPage {
                page: Box::new(page),
            },
        )
    }

    fn report(&self, run: &str) -> Vec<LoadPageRow> {
        self.store.reader().unwrap().load_pages(run).unwrap()
    }

    fn rows(&self) -> Vec<am_store::RowRecord> {
        self.store.reader().unwrap().table_rows_of(TABLE).unwrap()
    }
}

const PAGE: &str = "https://docs.example.org/list";

#[test]
fn a_pages_rows_are_tainted_and_say_where_they_came_from() {
    let r = rig();
    let run = r.begin();
    let one = row("\"a\"", r#"{"name":"a","note":"x"}"#.into());
    r.commit(import(SOURCE), page(&run, PAGE, vec![one]))
        .unwrap();
    let rows = r.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].taint, Taint::Tainted);
    let reader = r.store.reader().unwrap();
    let history = reader.row_history_of(TABLE, &rows[0].row_id).unwrap();
    let from = reader.row_provenance(history[0].seq).unwrap().unwrap();
    assert_eq!(from.source_id, SOURCE);
    assert_eq!(from.connector, "http-reader");
    assert_eq!(from.url, format!("{PAGE}?answered"));
    assert_eq!(from.sha256, hash(PAGE));
    assert_eq!(from.load_run_id, run);
    assert_eq!(r.report(&run)[0].new, 1);
}

#[test]
fn only_the_import_of_the_running_loads_own_source_stores_rows() {
    let r = rig();
    let run = r.begin();
    let rows = || vec![row("\"a\"", r#"{"name":"a"}"#.into())];
    for by in [
        person(),
        import("other"),
        Actor::System {
            component: "engine".into(),
        },
    ] {
        assert!(r.commit(by, page(&run, PAGE, rows())).is_err());
    }
    // Another Source's import cannot use this load either.
    let other = NewLoadPage {
        source_id: "other".into(),
        ..page(&run, PAGE, rows())
    };
    assert!(r.commit(import("other"), other).is_err());
    // Nor its own once the load has ended.
    r.begin();
    assert!(
        r.commit(import(SOURCE), page(&run, PAGE, rows())).is_err(),
        "the load ended"
    );
    assert!(r.rows().is_empty());
    assert!(r.report(&run).is_empty());
}

#[test]
fn an_update_keeps_unmapped_columns_and_clears_a_mapped_one() {
    let r = rig();
    let run = r.begin();
    let first = row("\"\u{e9}\"", "{\"name\":\"\u{e9}\",\"note\":\"x\"}".into());
    r.commit(import(SOURCE), page(&run, PAGE, vec![first]))
        .unwrap();
    // A column the Source does not map, as a seat would have written it.
    let c = Connection::open(&r.db).unwrap();
    let id = r.rows()[0].row_id.clone();
    let data = "{\"name\":\"\u{e9}\",\"note\":\"x\",\"own\":\"kept\"}";
    c.execute(
        "INSERT INTO row_history (table_id, row_id, version, data, taint, actor, op, created_at) SELECT table_id, row_id, 2, ?1, 1, actor, 'update', created_at FROM row_history",
        [data],
    )
    .unwrap();
    c.execute("UPDATE table_rows SET data = ?1, version = 2", [data])
        .unwrap();

    let run = r.begin();
    let changed = row("\"\\u00e9\"", "{\"name\":\"\u{e9}\"}".into());
    r.commit(import(SOURCE), page(&run, PAGE, vec![changed]))
        .unwrap();
    let rows = r.rows();
    assert_eq!(rows.len(), 1, "one key, two spellings");
    assert_eq!(rows[0].row_id, id);
    let now: serde_json::Value = serde_json::from_str(&rows[0].data).unwrap();
    assert_eq!(now["own"], "kept");
    assert!(now.get("note").is_none_or(serde_json::Value::is_null));
    let report = &r.report(&run)[0];
    assert_eq!((report.new, report.changed), (0, 1));
}

#[test]
fn a_row_over_the_cap_is_left_out_without_its_value() {
    let r = rig();
    let run = r.begin();
    let long = "canary".repeat(20_000);
    let big = row("\"big\"", format!(r#"{{"name":"big","note":"{long}"}}"#));
    let good = row("\"good\"", r#"{"name":"good"}"#.into());
    r.commit(import(SOURCE), page(&run, PAGE, vec![big, good]))
        .unwrap();
    assert_eq!(r.rows().len(), 1);
    let report = &r.report(&run)[0];
    assert_eq!((report.new, report.rejected), (1, 1));
    assert_eq!(report.reasons.len(), 1);
    assert!(!report.reasons[0].contains("canary"));
}

#[test]
fn a_key_met_twice_in_one_load_is_written_once() {
    let r = rig();
    let run = r.begin();
    let a = |note: &str| row("\"a\"", format!(r#"{{"name":"a","note":"{note}"}}"#));
    r.commit(import(SOURCE), page(&run, PAGE, vec![a("1"), a("2")]))
        .unwrap();
    let second = "https://docs.example.org/more";
    r.commit(import(SOURCE), page(&run, second, vec![a("3")]))
        .unwrap();
    assert!(r.rows()[0].data.contains("\"1\""));
    let report = r.report(&run);
    assert_eq!((report[0].new, report[0].duplicate), (1, 1));
    assert_eq!((report[1].changed, report[1].duplicate), (0, 1));
}

/// Story 12.2: each page's newest line, of this Source alone.
#[test]
fn the_pages_last_asked_for_are_known_in_order() {
    let r = rig();
    let more = "https://docs.example.org/more";
    let asked = || r.store.reader().unwrap().pages_last_asked(SOURCE).unwrap();
    assert!(asked().is_empty());
    for pages in [&[PAGE, more][..], &[PAGE]] {
        let run = r.begin();
        for url in pages {
            r.commit(import(SOURCE), page(&run, url, vec![])).unwrap();
        }
    }
    let last = asked();
    assert_eq!(last.len(), 2);
    assert!(last[more] < last[PAGE], "{last:?}");
    let other = r.store.reader().unwrap().pages_last_asked("other").unwrap();
    assert!(other.is_empty());
}

/// Story 12.2 (DR-531): one load is ended by its id; an id of no running
/// load is refused, and only the app's own runner may.
#[test]
fn one_left_load_is_ended_by_its_id() {
    let r = rig();
    let run = r.begin();
    let end = |by: Actor, run_id: &str| {
        let run_id = run_id.to_string();
        r.exec(by, LoadCommand::EndLeft { run_id })
    };
    let engine = || Actor::System {
        component: "engine".into(),
    };
    let running = || r.store.reader().unwrap().running_load_of(SOURCE).unwrap();
    assert!(end(engine(), "another").is_err());
    assert_eq!(running().as_ref(), Some(&run));
    assert!(end(person(), &run).is_err());
    end(engine(), &run).unwrap();
    assert_eq!(running(), None);
    let ended = || r.store.reader().unwrap().load_runs(SOURCE).unwrap();
    assert_eq!(ended()[0].status, "failed");
    let before = ended()[0].finished_at.clone();
    assert!(end(engine(), &run).is_err());
    assert_eq!(ended()[0].finished_at, before);
}

#[test]
fn provenance_and_the_report_never_change() {
    let r = rig();
    let run = r.begin();
    let one = row("\"a\"", r#"{"name":"a"}"#.into());
    r.commit(import(SOURCE), page(&run, PAGE, vec![one]))
        .unwrap();
    let c = Connection::open(&r.db).unwrap();
    for sql in [
        "UPDATE row_provenance SET url = 'x'",
        "DELETE FROM row_provenance",
        "UPDATE load_pages SET new_rows = 9",
        "DELETE FROM load_pages",
    ] {
        assert!(c.execute(sql, []).is_err(), "{sql}");
    }
}
