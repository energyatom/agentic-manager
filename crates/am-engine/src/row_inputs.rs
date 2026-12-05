//! The rows a step reads at its start (epic 3 story 22, "Rows reaching
//! later steps"; AD-10 as amended and restated 2026-11-24, AD-43; owner
//! Q4's reader condition).
//!
//! The one shipped file outside am-store that reads a row's content, and
//! only through the store's snapshot reader, `Reader::row_snapshot` (`cargo
//! xtask check-deps`). For each row a step's plan names, in the order
//! named, it reads the row's current after-image and gives:
//!
//! - one `row` input edge, labelled `row:<table>/<row id>@<version>`, that
//!   names the after-image it read (`from_row`, its `row_history.seq`) and
//!   carries the image's taint, the floor of the edge's (the store raises a
//!   lower one when it journals the edge with the attempt's start);
//! - one fenced [`UntrustedData`] part under the same label, holding the
//!   row's data as stored, and carrying the row's id and the version read
//!   (`RowShown`, store values only) that every adapter renders as the
//!   engine's `row_id: <id>, version: <n>` outside the fence (story 4.21's
//!   fix, owner 2026-12-04), with one pass of JSON unescaping of printable
//!   ASCII (review triage round 2, T1): a `\uXXXX` escape of a character
//!   from 0x20 to 0x7E, and `\/`, become the character, so a fence's
//!   closing tag escaped letter by letter reaches the providers' neutraliser
//!   as the literal tag. Everything else, number text included, is kept
//!   exactly as stored; the row itself is never changed.
//!
//! A row's text is untrusted data whatever the row's mark: nothing here
//! turns it into anything else, and the part taints the step that reads
//! it. A row the table does not hold, or a row named twice, is refused in
//! words naming the table and the row id (store ids), never any row's
//! data. The module is the crate's own; only the engine's driver calls
//! [`read_rows`], inside its `fn inputs_of`, and this file calls the
//! snapshot reader once, inside `fn read_rows` (`cargo xtask check-deps`).

use std::collections::BTreeSet;
use std::fmt;

use am_domain::rows::{DeclaredTable, RowInput};
use am_domain::{UntrustedContent, UntrustedData};
use am_store::{Reader, StepInput, StoreError};

/// The most row text an attempt reads (story 4.21; owner, 2026-12-04):
/// 1 MiB, the stored `data` bytes over every row the attempt reads. Over
/// it the step fails before it starts, in words naming the limit and the
/// table; no row is ever cut. There is no row-count cap.
pub const ROW_TEXT_MAX_BYTES: usize = 1 << 20;

/// The bound in the words a refusal shows.
const BOUND_WORDS: &str = "1 MiB (1,048,576 bytes)";

/// Story 4.21 (AD-36, *Declared-table rows*): the rows of the step's
/// declared `table` it reads at this attempt's start, after the rows
/// `named` by its plan (a row named there is not read twice).
///
/// - A fresh attempt (`journaled` is `None`) lists the table's current
///   rows, in creation order, as ids and byte sizes only; before any row's
///   content is loaded, the bytes of the listed rows it will read (those
///   not in `named`) are summed, and over [`ROW_TEXT_MAX_BYTES`] the answer
///   is `Ok(Err)` in words naming the limit and the table, holding no row
///   data. `named` (the slot's rows, a hand-off's delivered rows) only
///   excludes duplicates; [`within_bound`] checks the total after reading.
/// - A resumed attempt reads exactly the rows it journaled (story 3.9, R5):
///   the rows of its `row` edges labelled `row:<table>/…`, in journal
///   order, never a fresh listing.
///
/// The caller decides whether the table is within the seat's team grant.
pub fn declared_rows(
    reader: &Reader,
    table: &DeclaredTable,
    named: &[RowInput],
    journaled: Option<&[StepInput]>,
) -> Result<Result<Vec<RowInput>, String>, StoreError> {
    let is_named = |id: &uuid::Uuid| {
        named
            .iter()
            .any(|n| n.table_id == table.id && n.row_id == *id)
    };
    let mut rows = Vec::new();
    if let Some(inputs) = journaled {
        let prefix = format!("row:{}/", table.id);
        for input in inputs.iter().filter(|i| i.kind == "row") {
            let Some(rest) = input.label.strip_prefix(&prefix) else {
                continue;
            };
            let id = rest.split('@').next().unwrap_or_default();
            let Ok(row_id) = uuid::Uuid::parse_str(id) else {
                return Ok(Err(format!(
                    "it read a row of table `{}` at its start, and the journal's edge `{}` names no row id",
                    table.id, input.label
                )));
            };
            if !is_named(&row_id) && !rows.iter().any(|r: &RowInput| r.row_id == row_id) {
                rows.push(RowInput {
                    table_id: table.id.clone(),
                    row_id,
                });
            }
        }
        return Ok(Ok(rows));
    }
    let mut bytes: i64 = 0;
    let listed = reader.table_row_refs(&table.id)?;
    for r in &listed {
        let Ok(row_id) = uuid::Uuid::parse_str(&r.row_id) else {
            return Ok(Err(format!(
                "table `{}` holds a row whose id `{}` is not a row id",
                table.id, r.row_id
            )));
        };
        if is_named(&row_id) {
            continue;
        }
        bytes += r.bytes;
        rows.push(RowInput {
            table_id: table.id.clone(),
            row_id,
        });
    }
    if usize::try_from(bytes).map_or(true, |b| b > ROW_TEXT_MAX_BYTES) {
        return Ok(Err(over_bound(&table.id, bytes)));
    }
    Ok(Ok(rows))
}

/// Story 4.21: the rows `inputs` already read (`row` edges, such as a
/// hand-off's delivered rows), by table and row id, so the declared table's
/// read does not read one twice. Ids only, from the edges' labels.
pub fn rows_already_read(inputs: &[StepInput]) -> Vec<RowInput> {
    inputs
        .iter()
        .filter(|i| i.kind == "row")
        .filter_map(|i| {
            let named = i.label.strip_prefix("row:")?;
            let (at, _) = named.rsplit_once('@')?;
            let (table, id) = at.rsplit_once('/')?;
            let row_id = uuid::Uuid::parse_str(id).ok()?;
            Some(RowInput {
                table_id: table.to_string(),
                row_id,
            })
        })
        .collect()
}

/// Story 4.21: `Err(words)` when the text of `reads` passes
/// [`ROW_TEXT_MAX_BYTES`] in all (it covers rows named by the plan in any
/// table, after they are read); the words name the limit and the tables
/// read, never any row's data.
pub fn within_bound(reads: &[RowRead]) -> Result<(), String> {
    let mut bytes: usize = 0;
    let mut tables: Vec<&str> = Vec::new();
    for read in reads {
        if let UntrustedContent::Text(text) = read.part.content() {
            bytes = bytes.saturating_add(text.len());
        }
        let table = read
            .part
            .label()
            .strip_prefix("row:")
            .and_then(|rest| rest.split('/').next())
            .unwrap_or_default();
        if !tables.contains(&table) {
            tables.push(table);
        }
    }
    if bytes <= ROW_TEXT_MAX_BYTES {
        return Ok(());
    }
    let named = tables
        .iter()
        .map(|t| format!("`{t}`"))
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "it reads {bytes} bytes of row text from table {named}, over the limit of {BOUND_WORDS} of row text an attempt reads; no row is cut, so the step does not start (read fewer rows, or move rows out of the table)"
    ))
}

/// The words of a declared table's rows past the bound: the limit and the
/// table, with the listed size only.
fn over_bound(table: &str, bytes: i64) -> String {
    format!(
        "it reads {bytes} bytes of row text from table `{table}`, over the limit of {BOUND_WORDS} of row text an attempt reads; no row is cut, so the step does not start (read fewer rows, or move rows out of the table)"
    )
}

/// One row read: the edge to journal with the attempt's start, and the
/// fenced part that carries the row's data.
#[derive(Clone, PartialEq, Eq)]
pub struct RowRead {
    pub input: StepInput,
    pub part: UntrustedData,
}

/// The row's data is never printed (the store slice's review T6): the edge
/// and the part's label only.
impl fmt::Debug for RowRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RowRead")
            .field("input", &self.input)
            .field("part_label", &self.part.label())
            .finish()
    }
}

/// Reads each of `rows` at an attempt's start, in the order named, from
/// the committed after-images: one [`RowRead`] each. `Ok(Err(words))` when
/// a row is named twice (review triage round 1, R4), or a table does not
/// hold the row named (an unknown id, or a row of another table): the
/// words name the table asked and the row id, never any row's data, and
/// the attempt must not start. Reading writes nothing.
///
/// Story 3.9, review round 2, R5: for a resumed attempt, `journaled` holds
/// the `row` inputs it journaled when it started; each row is then read as
/// the after-image that input names (`from_row`), never as it is now.
pub fn read_rows(
    reader: &Reader,
    rows: &[RowInput],
    journaled: Option<&[StepInput]>,
) -> Result<Result<Vec<RowRead>, String>, StoreError> {
    let mut named = BTreeSet::new();
    for row in rows {
        if !named.insert((row.table_id.as_str(), row.row_id)) {
            return Ok(Err(format!(
                "it reads row {} of table `{}` twice, and a step reads each row once",
                row.row_id, row.table_id
            )));
        }
    }
    let mut reads = Vec::with_capacity(rows.len());
    for row in rows {
        let id = row.row_id.to_string();
        let at = match journaled {
            None => None,
            Some(inputs) => {
                let prefix = format!("row:{}/{id}@", row.table_id);
                match inputs
                    .iter()
                    .find(|i| i.kind == "row" && i.label.starts_with(&prefix))
                    .and_then(|i| i.from_row)
                {
                    Some(seq) => Some(seq),
                    None => {
                        return Ok(Err(format!(
                            "it read row {id} of table `{}` at its start, and the journal holds no after-image of that read",
                            row.table_id
                        )));
                    }
                }
            }
        };
        let Some(image) = reader.row_snapshot(&row.table_id, &id, at)? else {
            return Ok(Err(format!(
                "it reads row {id} of table `{}`, which the table does not hold",
                row.table_id
            )));
        };
        let label = format!("row:{}/{id}@{}", row.table_id, image.version);
        reads.push(RowRead {
            input: StepInput {
                kind: "row".into(),
                from_step_run: None,
                from_item: None,
                from_row: Some(image.seq),
                label: label.clone(),
                taint: image.taint,
            },
            // The row's content is fenced; its id and version, the store's
            // values (never read from its data), go beside the fence as the
            // engine's words (owner, 2026-12-04).
            part: UntrustedData::row_text(
                label,
                row.row_id,
                image.version,
                printable_unescaped(&image.data),
            ),
        });
    }
    Ok(Ok(reads))
}

/// `text` with one pass of JSON unescaping (review triage round 2, T1;
/// the manager's D3: one pass, never to a fixpoint): `\uXXXX` (four hex
/// digits, either case) standing for a printable ASCII character (0x20 to
/// 0x7E) and `\/` become that character. Every other escape (`\\`, `\"`,
/// `\n`, a `\uXXXX` of a control or non-ASCII character) is kept as
/// written, two characters at a time, so an escaped backslash never starts
/// another escape; all other text is kept exactly.
fn printable_unescaped(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '\\' || i + 1 == chars.len() {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        match chars[i + 1] {
            '/' => {
                out.push('/');
                i += 2;
            }
            'u' if i + 6 <= chars.len() => {
                let printable = chars[i + 2..i + 6]
                    .iter()
                    .try_fold(0u32, |n, c| c.to_digit(16).map(|d| n * 16 + d))
                    .and_then(char::from_u32)
                    .filter(|c| (' '..='~').contains(c));
                match printable {
                    Some(c) => out.push(c),
                    None => out.extend(&chars[i..i + 6]),
                }
                i += 6;
            }
            other => {
                out.push('\\');
                out.push(other);
                i += 2;
            }
        }
    }
    out
}

/// Story 3.15 (AD-10, AD-41, owner Q2): the rows a `rows` hand-off carries,
/// each read as the after-image the delivery pinned at the sending commit
/// (never as the row is now), through this module's one read site: a `row`
/// edge and a fenced part each, as [`read_rows`] gives them. `Ok(Err)` in
/// words naming store ids only when an image is gone.
pub fn read_delivered(
    reader: &Reader,
    table_id: &str,
    rows: &[am_store::DeliveredRow],
) -> Result<Result<Vec<RowRead>, String>, StoreError> {
    // Read through [`read_rows`], the one read site, with each row pinned
    // to its delivered after-image as a resumed read pins it.
    let mut named = Vec::with_capacity(rows.len());
    let mut pinned = Vec::with_capacity(rows.len());
    for row in rows {
        let Ok(row_id) = uuid::Uuid::parse_str(&row.row_id) else {
            return Ok(Err(format!(
                "it reads row {} of table `{table_id}` as a hand-off carried it, and that is not a row id",
                row.row_id
            )));
        };
        named.push(RowInput {
            table_id: table_id.to_string(),
            row_id,
        });
        pinned.push(StepInput {
            kind: "row".into(),
            from_step_run: None,
            from_item: None,
            from_row: Some(row.seq),
            label: format!("row:{table_id}/{row_id}@"),
            taint: am_domain::Taint::Tainted,
        });
    }
    read_rows(reader, &named, Some(&pinned))
}

/// The read site's tests (story 3.22; AD-10 as amended and restated
/// 2026-11-24, AD-43; plan matrix rows 38 and 47). Review triage round 2,
/// T2: they moved here from
/// `tests/row_inputs.rs`. They name none of the store's other row readers,
/// its row command or its row records (`cargo xtask check-deps` reads this
/// file whole): the rows are made, and the store read back, by raw SQL on
/// the store's own database (rusqlite is a dev-dependency). On a real
/// store in a temporary folder; no network, no model.
#[cfg(test)]
mod tests {

    /// Story 3.15, review round 1, item 3: a delivered row whose image
    /// cannot be read is words for the step, never a store error.
    #[test]
    fn a_delivered_row_that_cannot_be_read_is_words() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.db");
        drop(am_store::Store::open(&db).unwrap());
        let reader = am_store::Reader::open(&db).unwrap();
        let got = super::read_delivered(
            &reader,
            "entries",
            &[am_store::DeliveredRow {
                row_id: uuid::Uuid::now_v7().to_string(),
                seq: 999,
            }],
        )
        .expect("no store error");
        assert!(got.is_err(), "words");
    }
    use std::path::PathBuf;

    use am_domain::rows::RowInput;
    use am_domain::{Taint, UntrustedData};
    use am_store::{StepInput, Store};
    use rusqlite::{Connection, params};
    use serde_json::json;
    use uuid::Uuid;

    use super::{RowRead, read_rows};

    const TABLE: &str = "entries";
    const OTHER_TABLE: &str = "others";

    /// In the tainted row's data and the clean row's.
    const DIRTY_CANARY: &str = "canary-engine-row-dirty-7a1";
    const CLEAN_CANARY: &str = "canary-engine-row-clean-7a2";

    /// A person's actor, as `row_history.actor` holds one with no seat
    /// provenance.
    const PERSON: &str = r#"{"kind":"human","person":"owner","hat":"Reviewer"}"#;

    /// A store holding two rows of `entries`, each at version 1: `dirty`
    /// (taint 1) and `fine` (taint 0).
    struct Rig {
        _dir: tempfile::TempDir,
        db: PathBuf,
        store: Store,
        dirty: String,
        fine: String,
    }

    fn rig() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.db");
        let store = Store::open(&db).unwrap();
        let r = Rig {
            _dir: dir,
            db,
            store,
            dirty: Uuid::now_v7().to_string(),
            fine: Uuid::now_v7().to_string(),
        };
        r.put(
            &r.dirty,
            &json!({ "ref": "collect", "title": DIRTY_CANARY }).to_string(),
            1,
        );
        r.put(
            &r.fine,
            &json!({ "ref": "check", "title": CLEAN_CANARY }).to_string(),
            0,
        );
        r
    }

    impl Rig {
        /// Writes `row` of `entries` at version 1, its data text exactly
        /// `data`, by hand: its after-image first, then the row.
        fn put(&self, row: &str, data: &str, taint: i64) {
            self.put_in(TABLE, row, data, taint);
        }

        /// As [`Rig::put`], into `table`.
        fn put_in(&self, table: &str, row: &str, data: &str, taint: i64) {
            let at = "2026-11-25T10:00:00.000Z";
            let c = Connection::open(&self.db).unwrap();
            c.execute(
                "INSERT INTO row_history (table_id, row_id, version, data, taint, actor, op, created_at) VALUES (?1, ?2, 1, ?3, ?4, ?5, 'insert', ?6)",
                params![table, row, data, taint, PERSON, at],
            )
            .unwrap();
            c.execute(
                "INSERT INTO table_rows (table_id, row_id, data, version, taint, created_at, updated_at) VALUES (?1, ?2, ?3, 1, ?4, ?5, ?5)",
                params![table, row, data, taint, at],
            )
            .unwrap();
        }

        /// `row`'s newest after-image, read back by hand: its `seq`,
        /// version, data and taint.
        fn image(&self, row: &str) -> (i64, i64, String, Taint) {
            Connection::open(&self.db)
                .unwrap()
                .query_row(
                    "SELECT seq, version, data, taint FROM row_history WHERE table_id = ?1 AND row_id = ?2 ORDER BY version DESC LIMIT 1",
                    params![TABLE, row],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            Taint::of_flag(r.get::<_, i64>(3)? == 1),
                        ))
                    },
                )
                .unwrap()
        }

        /// Every row and after-image, raw, in rowid order.
        fn dump(&self) -> Vec<String> {
            let c = Connection::open(&self.db).unwrap();
            let mut out = Vec::new();
            for sql in [
                "SELECT table_id || '|' || row_id || '|' || data || '|' || version || '|' || taint FROM table_rows ORDER BY rowid",
                "SELECT seq || '|' || row_id || '|' || data || '|' || version || '|' || taint FROM row_history ORDER BY seq",
            ] {
                let mut st = c.prepare(sql).unwrap();
                let rows: Vec<String> = st
                    .query_map([], |r| r.get(0))
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap();
                out.extend(rows);
            }
            out
        }
    }

    /// Story 4.21 (review): a resumed attempt's declared-table rows are
    /// exactly the rows of its journaled `row` edges of that table, in
    /// journal order, never a row added since nor a row of another table,
    /// and never a row already named; a fresh attempt lists the table now.
    #[test]
    fn a_resumed_attempt_reads_its_journaled_declared_rows_only() {
        let r = rig();
        let later = Uuid::now_v7().to_string();
        r.put(&later, &json!({ "ref": "later" }).to_string(), 0);
        let table = am_domain::rows::DeclaredTable {
            id: TABLE.into(),
            team: "core".into(),
            columns: vec![],
        };
        let edge = |t: &str, row: &str| StepInput {
            kind: "row".into(),
            from_step_run: None,
            from_item: None,
            from_row: Some(1),
            label: format!("row:{t}/{row}@1"),
            taint: Taint::Tainted,
        };
        let journaled = vec![
            edge(TABLE, &r.fine),
            edge(OTHER_TABLE, &Uuid::now_v7().to_string()),
            edge(TABLE, &r.dirty),
        ];
        let named = vec![input(TABLE, &r.dirty)];
        let reader = r.store.reader().unwrap();

        let resumed = super::declared_rows(&reader, &table, &named, Some(&journaled))
            .unwrap()
            .unwrap();
        assert_eq!(resumed, vec![input(TABLE, &r.fine)]);

        let fresh = super::declared_rows(&reader, &table, &named, None)
            .unwrap()
            .unwrap();
        assert_eq!(fresh, vec![input(TABLE, &r.fine), input(TABLE, &later)]);
    }

    /// Story 4.21 (review round 1): before any row is loaded, only the
    /// declared-table rows the attempt will read count towards the 1 MiB
    /// bound; rows it reads otherwise (named by the plan, a hand-off's
    /// delivered rows) only exclude duplicates and are counted after the
    /// read. Past the bound, the words name the limit and the table, never
    /// a row's data.
    #[test]
    fn only_the_declared_rows_it_reads_count_before_the_read() {
        let r = rig();
        let half = "x".repeat(super::ROW_TEXT_MAX_BYTES / 2 + 1);
        let other = Uuid::now_v7().to_string();
        r.put_in(OTHER_TABLE, &other, &json!({ "t": half }).to_string(), 0);
        let big = Uuid::now_v7().to_string();
        r.put(&big, &json!({ "t": half }).to_string(), 0);
        let table = am_domain::rows::DeclaredTable {
            id: TABLE.into(),
            team: "core".into(),
            columns: vec![],
        };
        let reader = r.store.reader().unwrap();

        let named = vec![input(OTHER_TABLE, &other)];
        let got = super::declared_rows(&reader, &table, &named, None)
            .unwrap()
            .expect("the named row of another table is not counted here");
        assert_eq!(
            got,
            vec![
                input(TABLE, &r.dirty),
                input(TABLE, &r.fine),
                input(TABLE, &big)
            ]
        );

        r.put(
            &Uuid::now_v7().to_string(),
            &json!({ "t": half }).to_string(),
            0,
        );
        let words = super::declared_rows(&reader, &table, &[], None)
            .unwrap()
            .expect_err("the declared rows alone pass the bound");
        assert!(words.contains("1,048,576 bytes"), "{words}");
        assert!(words.contains("`entries`"), "{words}");
        assert!(!words.contains("xxxx"), "no row data");
    }

    fn input(table: &str, row: &str) -> RowInput {
        RowInput {
            table_id: table.into(),
            row_id: Uuid::parse_str(row).unwrap(),
        }
    }

    /// Rows 38 and 47: each row input becomes one `row` edge and one fenced
    /// part, in the order named. The edge names the current after-image
    /// (`from_row` = its `seq`) under `row:entries/<id>@1` and carries its
    /// taint: 1 for the tainted row, 0 for the clean one (lineage tells
    /// them apart). The part is `UntrustedData` under the same label
    /// holding the row's data as stored, the clean row's too (no conversion
    /// to a trusted input exists). Reading writes nothing.
    #[test]
    fn a_row_input_becomes_one_fenced_part_and_one_edge() {
        let r = rig();
        let reader = r.store.reader().unwrap();
        let before = r.dump();

        let reads: Vec<RowRead> = read_rows(
            &reader,
            &[input(TABLE, &r.dirty), input(TABLE, &r.fine)],
            None,
        )
        .unwrap()
        .expect("both rows are held");

        let label = |row: &str| format!("row:{TABLE}/{row}@1");
        assert_eq!(reads.len(), 2, "one read per row input");
        for (read, row) in reads.iter().zip([&r.dirty, &r.fine]) {
            let (seq, version, data, taint) = r.image(row);
            assert_eq!(version, 1);
            assert_eq!(
                read.input,
                StepInput {
                    kind: "row".into(),
                    from_step_run: None,
                    from_item: None,
                    from_row: Some(seq),
                    label: label(row),
                    taint,
                },
                "the edge names the after-image it read (AD-43)"
            );
            assert_eq!(
                read.part,
                UntrustedData::row_text(label(row), Uuid::parse_str(row).unwrap(), 1, data),
                "the row's data, fenced under the edge's label, with the store's id and version"
            );
        }
        assert_eq!(
            reads[0].input.taint,
            Taint::Tainted,
            "the tainted row's mark"
        );
        assert_eq!(reads[1].input.taint, Taint::Clean, "the clean row's mark");
        assert_eq!(r.dump(), before, "reading writes nothing");
    }

    /// Row 47 (Design Notes: a row missing at the start fails the start in
    /// words): an id `entries` does not hold, and a row of `entries` asked
    /// under `others`, are each refused in words that name the table asked
    /// and the row id (store ids), never any row's data.
    #[test]
    fn a_row_the_table_does_not_hold_is_refused_in_store_words() {
        let r = rig();
        let reader = r.store.reader().unwrap();
        let unknown = Uuid::now_v7().to_string();

        for (what, table, row) in [
            ("an unknown id", TABLE, unknown.as_str()),
            ("a row of another table", OTHER_TABLE, r.dirty.as_str()),
        ] {
            let words = read_rows(&reader, &[input(TABLE, &r.fine), input(table, row)], None)
                .unwrap()
                .expect_err(what);
            assert!(words.contains(table), "{what}: names the table: {words}");
            assert!(words.contains(row), "{what}: names the row id: {words}");
            for canary in [DIRTY_CANARY, CLEAN_CANARY] {
                assert!(!words.contains(canary), "{what}: no row data: {words}");
            }
        }
    }

    /// Review triage round 1, R4 (C3): a row named twice is refused in
    /// words (`Ok(Err(words))`), whichever rows stand between: the words
    /// name the table and the row id, never any row's data.
    #[test]
    fn a_row_named_twice_is_refused_in_store_words() {
        let r = rig();
        let reader = r.store.reader().unwrap();

        let words = read_rows(
            &reader,
            &[
                input(TABLE, &r.fine),
                input(TABLE, &r.dirty),
                input(TABLE, &r.fine),
            ],
            None,
        )
        .unwrap()
        .expect_err("the same row twice");

        assert!(words.contains(TABLE), "names the table: {words}");
        assert!(words.contains(&r.fine), "names the row id: {words}");
        for canary in [DIRTY_CANARY, CLEAN_CANARY] {
            assert!(!words.contains(canary), "no row data: {words}");
        }
    }

    /// Review triage round 2, T1: the part's text is the row's data
    /// with one pass of JSON unescaping: a `\uXXXX` escape of a printable
    /// ASCII character (0x20 to 0x7E, either hex case) and `\/` become the
    /// character. Every other escape (an escaped backslash, which also
    /// keeps the `u0041` after it as text; an escaped quote; a `\uXXXX` of
    /// a control or non-ASCII character) and all other text, number text
    /// included, are kept exactly as stored. The edge and its label are as
    /// for any row; the row itself is not changed.
    #[test]
    fn printable_escapes_are_decoded_once_and_the_rest_is_kept() {
        let r = rig();
        let row = Uuid::now_v7().to_string();
        let stored = r#"{"title":"a\u0041b\u004ac\u004Ad<\/e\u00e9f\u001fg\\u0041h\"i","n":12345678901234567890123,"x":1e2}"#;
        r.put(&row, stored, 0);
        let before = r.dump();

        let reads = read_rows(&r.store.reader().unwrap(), &[input(TABLE, &row)], None)
            .unwrap()
            .expect("the row is held");

        let label = format!("row:{TABLE}/{row}@1");
        assert_eq!(
            reads[0].part,
            UntrustedData::row_text(
                label.clone(),
                Uuid::parse_str(&row).unwrap(),
                1,
                r#"{"title":"aAbJcJd</e\u00e9f\u001fg\\u0041h\"i","n":12345678901234567890123,"x":1e2}"#
            )
        );
        assert_eq!(reads[0].input.label, label);
        assert_eq!(r.image(&row).2, stored, "the row keeps its text");
        assert_eq!(r.dump(), before, "reading writes nothing");
    }
}
