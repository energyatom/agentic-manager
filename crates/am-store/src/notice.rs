//! Notices not tied to a run (epic 4 story 1, Q8 addendum; owner
//! 2026-12-12; AD-10, AD-28): something the app did that no run or step
//! owns, told to a person. For now one kind: schedules paused because the
//! project's config does not load. The app raises a notice (a System actor
//! only); only a person dismisses one, once. Its detail (the config
//! loader's finding) is untrusted data at rest, handed out as
//! [`am_domain::UntrustedData`] labelled `notice:<id>`, read for a person
//! only through [`crate::person_words`], never an instruction.

use am_domain::{Actor, UntrustedContent, UntrustedData};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde_json::json;

use crate::{Entry, Reader, StoreError};

/// The kind of a notice raised when a config that does not load paused
/// schedules.
pub const NOTICE_CONFIG_INVALID: &str = "config_invalid";
/// Owner answer (2), PR 138: one schedule paused because its timing cannot
/// be worked out, in a config that otherwise loads.
pub const NOTICE_SCHEDULE_INVALID: &str = "schedule_invalid";
/// Story 4.3 (AD-9): a reservation crossed 80% of a cap; raised by the
/// store in the transaction that records its `budget_alerts` row.
pub const NOTICE_BUDGET_ALERT: &str = "budget_alert";

/// A notice the app raises: its id (UUIDv7), kind, the app's own title
/// and body, and its untrusted detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNotice {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub detail: UntrustedData,
}

/// A notice as the store hands it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeRow {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    /// The untrusted detail, labelled `notice:<id>`.
    pub detail: UntrustedData,
    pub created_at: String,
    /// `open` or `dismissed`.
    pub status: String,
    /// The person who dismissed it, as the Actor's JSON.
    pub dismissed_by: Option<String>,
    pub dismissed_at: Option<String>,
}

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

/// [`crate::WriteCommand::RaiseNotice`]: the app's notice, its detail
/// stored marked untrusted.
pub(crate) fn raise(
    tx: &Transaction,
    actor: &Actor,
    notice: &NewNotice,
    now: &str,
) -> Result<Entry, StoreError> {
    if !matches!(actor, Actor::System { .. }) {
        return Err(refused(format!(
            "only the app raises a notice (AD-28); {} cannot",
            actor.describe()
        )));
    }
    if ![
        NOTICE_CONFIG_INVALID,
        NOTICE_SCHEDULE_INVALID,
        NOTICE_BUDGET_ALERT,
    ]
    .contains(&notice.kind.as_str())
    {
        return Err(refused(format!("`{}` is not a notice kind", notice.kind)));
    }
    let UntrustedContent::Text(detail) = notice.detail.content() else {
        return Err(refused("a notice's detail is words, not a file".into()));
    };
    tx.execute(
        "INSERT INTO notices (id, kind, title, body, detail, detail_untrusted, created_at, status) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, 'open')",
        params![
            notice.id,
            notice.kind,
            notice.title,
            notice.body,
            detail,
            now
        ],
    )?;
    Ok((
        "notice.raised".into(),
        notice.id.clone(),
        Some(json!({"kind": notice.kind})),
    ))
}

/// [`crate::WriteCommand::DismissNotice`]: a person dismisses an open
/// notice; never twice.
pub(crate) fn dismiss(
    tx: &Transaction,
    actor: &Actor,
    notice_id: &str,
    now: &str,
) -> Result<Entry, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person dismisses a notice; {} cannot",
            actor.describe()
        )));
    }
    let status: Option<String> = tx
        .query_row(
            "SELECT status FROM notices WHERE id = ?1",
            params![notice_id],
            |r| r.get(0),
        )
        .optional()?;
    match status.as_deref() {
        None => return Err(refused(format!("there is no notice {notice_id}"))),
        Some("open") => {}
        Some(_) => {
            return Err(refused(format!(
                "the notice {notice_id} was dismissed already"
            )));
        }
    }
    let by = serde_json::to_string(actor)
        .map_err(|e| StoreError::Invalid(format!("the actor cannot be recorded: {e}")))?;
    tx.execute(
        "UPDATE notices SET status = 'dismissed', dismissed_by = ?2, dismissed_at = ?3 WHERE id = ?1 AND status = 'open'",
        params![notice_id, by, now],
    )?;
    Ok(("notice.dismissed".into(), notice_id.to_string(), None))
}

const NOTICE_COLUMNS: &str =
    "id, kind, title, body, detail, created_at, status, dismissed_by, dismissed_at";

fn notice_of(r: &Row) -> rusqlite::Result<NoticeRow> {
    let id: String = r.get(0)?;
    let detail: String = r.get(4)?;
    Ok(NoticeRow {
        detail: UntrustedData::text(format!("notice:{id}"), detail),
        id,
        kind: r.get(1)?,
        title: r.get(2)?,
        body: r.get(3)?,
        created_at: r.get(5)?,
        status: r.get(6)?,
        dismissed_by: r.get(7)?,
        dismissed_at: r.get(8)?,
    })
}

impl Reader {
    /// Every open notice, newest first.
    pub fn open_notices(&self) -> Result<Vec<NoticeRow>, StoreError> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {NOTICE_COLUMNS} FROM notices WHERE status = 'open' ORDER BY created_at DESC, id DESC"
        ))?;
        let rows = st.query_map([], notice_of)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The notice `id`, open or dismissed.
    pub fn notice(&self, id: &str) -> Result<Option<NoticeRow>, StoreError> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {NOTICE_COLUMNS} FROM notices WHERE id = ?1"),
                params![id],
                notice_of,
            )
            .optional()?)
    }
}
