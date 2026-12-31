//! Notices not tied to a run (epic 4 story 1, Q8 addendum; owner
//! 2026-12-12; AD-10, AD-28): something the app did that no run or step
//! owns, told to a person. For now one kind: schedules paused because the
//! project's config does not load. The app raises a notice (a System actor
//! only); only a person dismisses one, once. Its detail (the config
//! loader's finding) is untrusted data at rest, handed out as
//! [`am_domain::UntrustedData`] labelled `notice:<id>`, read for a person
//! only through [`crate::person_words`], never an instruction.

use am_domain::{Actor, MissedFires, UntrustedContent, UntrustedData};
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

/// Story 4.5 (owner, 2026-12-13): schedule fires that were not run;
/// raised by the store in the transaction that skips them.
pub const NOTICE_FIRE_SKIPPED: &str = "fire_skipped";

/// Story 4.18c (ticket 18; AD-16): the project is held, so nothing starts
/// until a person confirms the Reload; the hold's words are its detail.
pub const NOTICE_CONFIG_HELD: &str = "config_held";

/// Story 12.26: why a Source's fire past its daily limit starts no load.
pub(crate) const DAILY_LIMIT_WORDS: &str = "the Source has started as many loads in the last 24 hours as `max_loads_per_day` in its file allows";

/// The notice of a schedule fire skipped on time (workflow busy, Stop
/// everything, refused start, a Source's daily limit): one per workflow and
/// reason while it is open, so a frequent schedule does not fill the list.
pub(crate) fn fire_skipped(
    tx: &Transaction,
    workflow: &str,
    scheduled_for: &str,
    reason: &str,
    blocking_run: Option<&str>,
    now: &str,
) -> Result<Option<Entry>, StoreError> {
    let source = am_domain::source_of_workflow(workflow).is_some();
    let (cause, why) = match (reason, blocking_run) {
        ("unfinished_run", Some(run)) if source => (
            "loading already",
            format!("a load of the Source was running already (run {run})"),
        ),
        ("unfinished_run", Some(run)) => (
            "workflow busy",
            format!("the workflow had the unfinished run {run}"),
        ),
        ("stopped", _) => ("Stop everything", "Stop everything holds".to_string()),
        ("not_started", _) => (
            "not started",
            format!(
                "the {} could not be started; `agentic serve`'s log says why",
                if source { "load" } else { "run" }
            ),
        ),
        ("daily_limit", _) => ("daily limit", DAILY_LIMIT_WORDS.to_string()),
        _ => return Ok(None),
    };
    let title = format!(
        "A scheduled fire was skipped ({cause}): {}",
        crate::scheduled_words(workflow)
    );
    let open: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM notices WHERE kind = ?1 AND status = 'open' AND title = ?2)",
        params![NOTICE_FIRE_SKIPPED, title],
        |r| r.get(0),
    )?;
    if open {
        return Ok(None);
    }
    let id = crate::new_id();
    let notice = NewNotice {
        detail: UntrustedData::text(
            format!("notice:{id}"),
            format!("first skipped fire: {scheduled_for}"),
        ),
        id,
        kind: NOTICE_FIRE_SKIPPED.into(),
        title,
        body: format!(
            "The fire of {scheduled_for} was skipped: {why}. It is not run later. Further fires skipped for the same reason raise no new notice while this one is open. `agentic schedules list` shows the schedule."
        ),
    };
    let app = Actor::System {
        component: "scheduler".into(),
    };
    raise(tx, &app, &notice, now).map(Some)
}

/// Story 4.15 (owner answer (b) to PR 159, 2026-12-13): an event an event
/// trigger heard that started no run of its own: `folded` into the run of
/// its workflow already queued by a trigger, or dropped while Stop
/// everything held (`stopped`; `stopped_unsaved` when only a stop that could
/// not be saved did) or the trigger was paused (`paused`). One
/// open notice per workflow and reason (as [`fire_skipped`]): its body
/// says later ones are folded into it while it is open; the audit log
/// keeps each event. `on` (config words) goes only into the untrusted
/// detail.
pub(crate) fn event_skipped(
    tx: &Transaction,
    workflow: &str,
    on: &str,
    reason: &str,
    now: &str,
) -> Result<Option<Entry>, StoreError> {
    let (title, body) = match reason {
        "folded" => (
            format!("Workflow-trigger events were folded into a queued run: workflow `{workflow}`"),
            format!(
                "An event that starts `{workflow}` found a run of it already queued by a trigger, so it started no run of its own: the queued run reads the latest state when it starts, and at most one such run waits per workflow. Further events folded into that queued run while this notice is open raise no new notice; each is in the audit log (`trigger.coalesced`). `agentic schedules list` shows the trigger."
            ),
        ),
        "stopped" | "stopped_unsaved" => (
            format!(
                "A workflow-trigger event started no run (Stop everything): workflow `{workflow}`"
            ),
            format!(
                "An event that starts `{workflow}` came while Stop everything held, so it started and queued nothing, and it does not run later.{} Further events dropped for the same reason while this notice is open raise no new notice; each is in the audit log (`trigger.event_dropped`).",
                if reason == "stopped_unsaved" {
                    " The stop is in force now, but it could not be saved, so it will not hold after a restart of `agentic serve`; this event starts nothing then either."
                } else {
                    ""
                }
            ),
        ),
        "paused" => (
            format!(
                "A workflow-trigger event started no run (trigger paused): workflow `{workflow}`"
            ),
            format!(
                "An event that starts `{workflow}` came while its trigger was paused, so it started and queued nothing, and it does not run later. Further events dropped for the same reason while this notice is open raise no new notice; each is in the audit log (`trigger.event_dropped`). `agentic schedules list` shows how to resume the trigger."
            ),
        ),
        _ => return Ok(None),
    };
    let open: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM notices WHERE kind = ?1 AND status = 'open' AND title = ?2)",
        params![NOTICE_FIRE_SKIPPED, title],
        |r| r.get(0),
    )?;
    if open {
        return Ok(None);
    }
    let id = crate::new_id();
    let notice = NewNotice {
        detail: UntrustedData::text(
            format!("notice:{id}"),
            format!("first event: {on} at {now}"),
        ),
        id,
        kind: NOTICE_FIRE_SKIPPED.into(),
        title,
        body,
    };
    let app = Actor::System {
        component: "scheduler".into(),
    };
    raise(tx, &app, &notice, now).map(Some)
}

/// The one notice of a schedule's missed fires: "N missed; ran the newest
/// K; skipped M" and `why`. `ran` of them have a run; nothing is raised
/// when that is all of them. `newest` says the ones that ran are the
/// newest. `error` (a refused start's words) goes only into the untrusted
/// detail.
#[allow(clippy::too_many_arguments)]
pub(crate) fn catch_up_skipped(
    tx: &Transaction,
    workflow: &str,
    missed: &MissedFires,
    ran: u32,
    newest: bool,
    why: &str,
    error: Option<&str>,
    now: &str,
) -> Result<Option<Entry>, StoreError> {
    let skipped = missed.count.saturating_sub(ran);
    if skipped == 0 && !missed.at_least {
        return Ok(None);
    }
    let (lead, bound) = if missed.at_least {
        ("At least ", "at least ")
    } else {
        ("", "")
    };
    let ran = match ran {
        0 => "none".to_string(),
        n if newest => format!("the newest {n}"),
        n => n.to_string(),
    };
    let id = crate::new_id();
    let mut detail = format!(
        "first missed: {}\nlast missed: {}",
        missed.first, missed.last
    );
    if let Some(e) = error {
        detail.push_str(&format!("\nthe start was refused: {e}"));
    }
    let notice = NewNotice {
        detail: UntrustedData::text(format!("notice:{id}"), detail),
        id,
        kind: NOTICE_FIRE_SKIPPED.into(),
        title: format!(
            "Missed schedule fires were skipped: {}",
            crate::scheduled_words(workflow)
        ),
        body: format!(
            "{lead}{} missed; ran {ran}; skipped {bound}{skipped}. {why} The skipped fires are not run later. `agentic schedules list` shows the schedule.",
            missed.count
        ),
    };
    let app = Actor::System {
        component: "scheduler".into(),
    };
    raise(tx, &app, &notice, now).map(Some)
}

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
        NOTICE_FIRE_SKIPPED,
        NOTICE_CONFIG_HELD,
        crate::sources::NOTICE_LOAD_CLEANUP_FAILED,
        crate::sources::NOTICE_LOAD_PARSER_NOT_STARTED,
        crate::sources::NOTICE_LOAD_DUPLICATE_LEFT,
    ]
    .contains(&notice.kind.as_str())
    {
        return Err(refused(format!("`{}` is not a notice kind", notice.kind)));
    }
    let UntrustedContent::Text(detail) = notice.detail.content() else {
        return Err(refused("a notice's detail is words, not a file".into()));
    };
    // Story 4.18c (review round 1 of PR 219): one open hold notice, checked
    // and written in this transaction; another hold while it is open
    // refreshes its detail.
    if notice.kind == NOTICE_CONFIG_HELD {
        let open: Option<String> = tx
            .query_row(
                "SELECT id FROM notices WHERE kind = ?1 AND status = 'open' ORDER BY created_at LIMIT 1",
                params![NOTICE_CONFIG_HELD],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = open {
            tx.execute(
                "UPDATE notices SET title = ?2, body = ?3, detail = ?4 WHERE id = ?1",
                params![id, notice.title, notice.body, detail],
            )?;
            return Ok((
                "notice.refreshed".into(),
                id,
                Some(json!({"kind": notice.kind})),
            ));
        }
    }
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

/// [`crate::WriteCommand::CloseHeldNotice`] (story 4.18c, verify of PR
/// 219's round-1 commit): closes every open hold notice, as dismissed by
/// the person whose confirmed Reload ended with a fresh hold saying not
/// held. A person only; an approval alone never closes it.
pub(crate) fn close_held(
    tx: &Transaction,
    actor: &Actor,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person's confirmed Reload closes the hold notice; {} cannot",
            actor.describe()
        )));
    }
    let ids: Vec<String> = {
        let mut st =
            tx.prepare("SELECT id FROM notices WHERE kind = ?1 AND status = 'open' ORDER BY id")?;
        let rows = st.query_map(params![NOTICE_CONFIG_HELD], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let by = serde_json::to_string(actor)
        .map_err(|e| StoreError::Invalid(format!("the actor cannot be recorded: {e}")))?;
    let mut out = Vec::new();
    for id in ids {
        tx.execute(
            "UPDATE notices SET status = 'dismissed', dismissed_by = ?2, dismissed_at = ?3 WHERE id = ?1 AND status = 'open'",
            params![id, by, now],
        )?;
        out.push(("notice.dismissed".into(), id, None));
    }
    Ok(out)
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
