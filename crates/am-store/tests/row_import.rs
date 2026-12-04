//! Epic 4 story 21 (AD-10, AD-21 *the later Import write path*, AD-25,
//! AD-36; matrix row 13): the store's import row command and the
//! data-free listing of a table's rows.
//!
//! - `Writer::apply_row_import(actor, RowImport)` takes only an
//!   `Actor::Import { .. }`; it inserts only (a row id new in the table);
//!   the data is a JSON object within `ROW_MAX_BYTES` and
//!   `ROW_MAX_COLUMNS`. A good import writes version 1, taint 1, its
//!   after-image with the Import actor and no run provenance (op `insert`),
//!   and one `row.written` audit entry (actor Import, op insert, no data).
//!   Anything else is refused in words holding no row data, with nothing
//!   written.
//! - `Reader::table_row_refs(table)` lists the table's current rows in
//!   creation order as `RowRef { row_id, bytes }`: ids and the stored data's
//!   byte length, never the data.
//! - `RowImport`'s `Debug` prints sizes only.
//!
//! Written before the command or the listing exists.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use am_domain::{Actor, Taint};
use am_store::audit::sha256_hex;
use am_store::{ROW_MAX_BYTES, ROW_MAX_COLUMNS, Reader, RowImport, RowRef, Store};
use serde_json::{Value, json};
use uuid::Uuid;

const TABLE: &str = "entries";
const OTHER_TABLE: &str = "others";
const SOURCE: &str = "golden-local test rows";
/// A value no refusal, audit entry or `Debug` may hold.
const CANARY: &str = "canary-import-data-41c7";

struct Rig {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Store::open(&db).unwrap();
    Rig {
        _dir: dir,
        db,
        store,
    }
}

fn import_actor() -> Actor {
    Actor::Import {
        source: SOURCE.into(),
    }
}

fn import(table: &str, row_id: Uuid, data: &str) -> RowImport {
    RowImport {
        table_id: table.into(),
        row_id,
        data_json: data.into(),
    }
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not JSON ({e}): {text}"))
}

/// What a refused import must leave as it was.
#[derive(Debug, PartialEq)]
struct State {
    rows: usize,
    images: usize,
    audit: usize,
}

impl Rig {
    fn reader(&self) -> Reader {
        Reader::open(&self.db).unwrap()
    }

    fn audit(&self) -> Vec<Value> {
        let mut out = Vec::new();
        self.reader().export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn state(&self, ids: &[Uuid]) -> State {
        let r = self.reader();
        let images = ids
            .iter()
            .map(|id| r.row_history_of(TABLE, &id.to_string()).unwrap().len())
            .sum();
        State {
            rows: r.table_rows_of(TABLE).unwrap().len(),
            images,
            audit: self.audit().len(),
        }
    }

    fn import(&self, actor: Actor, x: RowImport) -> Result<(), am_store::StoreError> {
        self.store.writer().apply_row_import(actor, x)
    }
}

/// Matrix row 13: a good import writes the row at version 1 with taint 1,
/// its one after-image with the Import actor, no run, step run, seat, call
/// sequence or tool call, op `insert`, and the data as written.
#[test]
fn an_import_writes_version_one_tainted_with_no_run_provenance() {
    let r = rig();
    let id = Uuid::now_v7();
    let data = json!({ "ref": "seed-1", "title": CANARY, "count": 3 });

    r.import(import_actor(), import(TABLE, id, &data.to_string()))
        .unwrap();

    let reader = r.reader();
    let rows = reader.table_rows_of(TABLE).unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.row_id, id.to_string());
    assert_eq!(row.version, 1);
    assert_eq!(
        row.taint,
        Taint::Tainted,
        "an imported row is tainted at rest"
    );
    assert_eq!(json_of(&row.data), data);
    let images = reader.row_history_of(TABLE, &id.to_string()).unwrap();
    assert_eq!(images.len(), 1);
    let image = &images[0];
    assert_eq!(image.version, 1);
    assert_eq!(image.taint, Taint::Tainted);
    assert_eq!(image.actor, import_actor());
    assert_eq!(image.op, "insert");
    assert_eq!(
        (
            image.run_id.as_deref(),
            image.step_run_id.as_deref(),
            image.seat.as_deref(),
            image.call_seq,
            image.tool_call_id.as_deref(),
        ),
        (None, None, None, None, None),
        "no run provenance"
    );
    assert_eq!(json_of(&image.data), data);
    assert!(reader.table_rows_of(OTHER_TABLE).unwrap().is_empty());
}

/// Matrix row 13 (AD-25): the import is audited as one `row.written` entry
/// by the Import actor, op `insert`, version 1, taint 1, naming the row,
/// with no data and no hash of it; the chain verifies.
#[test]
fn an_import_is_audited_by_its_actor_without_data() {
    let r = rig();
    let id = Uuid::now_v7();
    let data = json!({ "ref": "seed-1", "title": CANARY });

    r.import(import_actor(), import(TABLE, id, &data.to_string()))
        .unwrap();

    let written: Vec<Value> = r
        .audit()
        .into_iter()
        .filter(|e| e["action"] == "row.written")
        .collect();
    assert_eq!(written.len(), 1, "{written:#?}");
    let e = &written[0];
    assert_eq!(e["actor"]["kind"], "import", "{e}");
    assert_eq!(e["target"], format!("row:{TABLE}/{id}"));
    assert_eq!(e["args"]["op"], "insert");
    assert_eq!(e["args"]["version"], 1);
    assert!(
        e["args"]["taint"] == json!(1) || e["args"]["taint"] == json!(true),
        "{e}"
    );
    let export = serde_json::to_string(&r.audit()).unwrap();
    for secret in [
        CANARY.to_string(),
        sha256_hex(CANARY),
        sha256_hex(&data.to_string()),
    ] {
        assert!(!export.contains(&secret), "{secret} in {export}");
    }
    assert_eq!(r.reader().verify_audit_chain().unwrap(), None);
}

/// Matrix row 13: only an `Actor::Import` may import. A Seat, a Human, the
/// Assistant and the System are refused in words holding no row data, and
/// nothing is written.
#[test]
fn only_an_import_actor_may_import() {
    let r = rig();
    let id = Uuid::now_v7();
    let data = json!({ "ref": "seed-1", "title": CANARY }).to_string();
    let before = r.state(&[id]);

    for actor in [
        Actor::Seat {
            seat: "seat-writer".into(),
            run: Uuid::now_v7(),
            step: "collect".into(),
        },
        Actor::Human {
            person: "owner".into(),
            hat: "Owner".into(),
        },
        Actor::Assistant {
            proposal: Uuid::now_v7(),
        },
        Actor::System {
            component: "engine".into(),
        },
    ] {
        let refused = r
            .import(actor.clone(), import(TABLE, id, &data))
            .expect_err("only an Import imports");
        let words = refused.to_string();
        assert!(!words.is_empty(), "{actor:?}");
        assert!(!words.contains(CANARY), "{actor:?}: no row data: {words}");
        assert_eq!(r.state(&[id]), before, "{actor:?}: nothing written");
    }
}

/// Matrix row 13: an import inserts only: a row id the table already holds
/// is refused in words, and the row and its history stay as they were.
#[test]
fn an_existing_row_id_is_refused() {
    let r = rig();
    let id = Uuid::now_v7();
    r.import(
        import_actor(),
        import(TABLE, id, &json!({ "ref": "seed-1" }).to_string()),
    )
    .unwrap();
    let row = r.reader().table_rows_of(TABLE).unwrap();
    let before = r.state(&[id]);

    let refused = r
        .import(
            import_actor(),
            import(
                TABLE,
                id,
                &json!({ "ref": "seed-2", "title": CANARY }).to_string(),
            ),
        )
        .expect_err("an import never overwrites");

    assert!(!refused.to_string().contains(CANARY), "{refused}");
    assert_eq!(r.state(&[id]), before);
    assert_eq!(r.reader().table_rows_of(TABLE).unwrap(), row);
}

/// Matrix row 13: data past `ROW_MAX_BYTES` or `ROW_MAX_COLUMNS`, and data
/// that is not a JSON object (an array, a string, a number, not JSON at
/// all), are refused in words holding no row data; nothing is written.
#[test]
fn data_past_the_caps_or_not_an_object_is_refused() {
    let r = rig();
    let too_big =
        json!({ "ref": "seed-1", "title": format!("{CANARY}{}", "x".repeat(ROW_MAX_BYTES)) })
            .to_string();
    let mut wide = serde_json::Map::new();
    wide.insert("ref".into(), json!(CANARY));
    for n in 0..ROW_MAX_COLUMNS {
        wide.insert(format!("c{n}"), json!(n));
    }
    let too_wide = Value::Object(wide).to_string();
    let ids: Vec<Uuid> = (0..6).map(|_| Uuid::now_v7()).collect();
    let before = r.state(&ids);

    for ((what, data), id) in [
        ("past ROW_MAX_BYTES", too_big),
        ("past ROW_MAX_COLUMNS", too_wide),
        ("an array", json!([CANARY]).to_string()),
        ("a string", json!(CANARY).to_string()),
        ("a number", "42".to_string()),
        ("not JSON", format!("{{\"ref\": \"{CANARY}\"")),
    ]
    .into_iter()
    .zip(ids.iter())
    {
        let refused = r
            .import(import_actor(), import(TABLE, *id, &data))
            .expect_err(what);
        let words = refused.to_string();
        assert!(!words.is_empty(), "{what}");
        assert!(!words.contains(CANARY), "{what}: no row data: {words}");
        assert_eq!(r.state(&ids), before, "{what}: nothing written");
    }
}

/// `Reader::table_row_refs`: the table's current rows in creation order,
/// each its id and its stored data's byte length; another table's rows are
/// not listed; an unknown table lists none; `RowRef` carries no data.
#[test]
fn table_row_refs_lists_ids_and_sizes_in_creation_order() {
    let r = rig();
    let ids: Vec<Uuid> = (0..3).map(|_| Uuid::now_v7()).collect();
    for (n, id) in ids.iter().enumerate() {
        let data = json!({ "ref": format!("seed-{n}"), "title": "y".repeat(100 * (n + 1)) });
        r.import(import_actor(), import(TABLE, *id, &data.to_string()))
            .unwrap();
    }
    r.import(
        import_actor(),
        import(
            OTHER_TABLE,
            Uuid::now_v7(),
            &json!({ "ref": "other" }).to_string(),
        ),
    )
    .unwrap();

    let reader = r.reader();
    let refs: Vec<RowRef> = reader.table_row_refs(TABLE).unwrap();
    let rows = reader.table_rows_of(TABLE).unwrap();
    assert_eq!(
        refs.iter().map(|x| x.row_id.clone()).collect::<Vec<_>>(),
        ids.iter().map(Uuid::to_string).collect::<Vec<_>>(),
        "creation order"
    );
    for (x, row) in refs.iter().zip(&rows) {
        assert_eq!(x.row_id, row.row_id);
        assert_eq!(x.bytes, row.data.len() as i64, "the stored data's bytes");
    }
    assert!(reader.table_row_refs("no-such-table").unwrap().is_empty());
    let listed = format!("{refs:?}");
    assert!(!listed.contains("yyyy"), "a RowRef holds no data: {listed}");
}

/// `RowImport`'s `Debug` prints sizes, never the data.
#[test]
fn a_row_imports_debug_prints_no_data() {
    let x = import(
        TABLE,
        Uuid::now_v7(),
        &json!({ "ref": "seed-1", "title": CANARY }).to_string(),
    );
    let shown = format!("{x:?}");
    assert!(!shown.contains(CANARY), "{shown}");
}
