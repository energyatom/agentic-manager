//! Epic 3 story 16 (AD-8, AD-9, AD-10, AD-24, AD-28, AD-42; owner answers
//! Q1 to Q5, conditions C1 to C4): the review gate's driver.
//!
//! The store holds a reviewed hand-off at its producer's success (the
//! producer `waiting_review`, its delivery held); the drive then reviews it:
//!
//! - a person reviewer: one Review item on the producer, resolved only by a
//!   person through 3.4's resolve and applied by [`crate::gate`]; past its
//!   pinned timeout it is expired lazily, when a drive reaches it, or by
//!   [`expire_overdue`] (Q3);
//! - an AI reviewer: one review step run (`<step>.review`) as the reviewer's
//!   seat, whose prompt is its instruction slots, the fixed review
//!   instruction and exactly one payload part, read from the held delivery
//!   by the one hand-off input assembly (D4, D5). No tool is offered (D6).
//!   Its calls reserve and settle on the run like any step's (AD-9); its
//!   reply is read by [`crate::verdict::read`] alone; an unclear reply is
//!   repaired once, then counts as a return with no note (Q1 (a)); a
//!   provider failure, a context overflow or the timeout fails the gate.
//!   The verdict commits with the attempt's final settle (`CommitReview`);
//!   a resume rebuilds a settled reply and never sends it again.
//!
//! Nothing here resolves, answers or applies an Inbox item (C1), and the
//! verdict's actor is the store's: the attempt's journaled seat (AD-24).

use std::time::Duration;

use am_domain::{InboxKind, Instruction, Message, Part, Role, Taint};
use am_store::{
    AttemptWrites, CallPurpose, CallSettlement, DeliveryRow, JOURNAL_ENTRY_LIMIT, NewInboxItem,
    NewPromptPart, PromptKind, PromptSlot, Reader, ReviewOutcome, StepRow, Store, StoreError,
    TryKind, TurnReply, WriteCommand, new_id,
};

use crate::prompt::{self, Slots};
use crate::review_inputs::{self, Shown};
use crate::run::{
    Progress, ReviewPlan, Run, StepEnd, StepPlan, Tried, Turn, duration_words, engine,
    tool_calls_json,
};
use crate::verdict::{self, Reading, ReviewReply, Verdict};

/// Whether `row` is a review step run (D3: a `.` is in no config id).
pub(crate) fn is_review(row: &StepRow) -> bool {
    row.step_key.ends_with(".review")
}

fn invalid(why: String) -> StoreError {
    StoreError::Invalid(why)
}

/// Whether the attempt `step_run_id` of `run_id` holds a delivery for its
/// review.
pub(crate) fn holds(reader: &Reader, run_id: &str, step_run_id: &str) -> Result<bool, StoreError> {
    Ok(reader
        .deliveries_of_run(run_id)?
        .iter()
        .any(|d| d.from_step_run == step_run_id && d.review.as_deref() == Some("held")))
}

/// A person's decision on a held hand-off's Review item the engine has not
/// applied yet (`agentic gate`, `agentic resume`).
pub(crate) fn unapplied_item(reader: &Reader, run_id: &str) -> Result<Option<String>, StoreError> {
    for item in reader.inbox_items(run_id)? {
        if item.kind == InboxKind::Review
            && item.status == "resolved"
            && holds(reader, run_id, item.step_run()?)?
        {
            return Ok(Some(item.id));
        }
    }
    Ok(None)
}

/// The Failure item of a person's review past its due time (Q3): engine
/// words and config ids only.
fn expired_item(step: &str, seat: &str, item: &str) -> NewInboxItem {
    NewInboxItem {
        id: new_id(),
        kind: InboxKind::Failure,
        payload: None,
        taint: Taint::Clean,
        title: format!("The review of step {step} timed out"),
        body: format!(
            "Seat `{seat}` did not review the hand-off of step `{step}` in time (Review item {item} expired), so the hand-off was not delivered and the run failed."
        ),
        max_returns: None,
    }
}

/// Q3: expires every person's hand-off Review item past its due time at
/// `now` (RFC 3339), each failing its gate with a Failure item, as
/// `System(engine)`: the ids of the items expired.
pub fn expire_overdue(store: &Store, now: &str) -> Result<Vec<String>, StoreError> {
    let mut expired = Vec::new();
    for o in store.reader()?.overdue_reviews(now)? {
        let expire = WriteCommand::ExpireReview {
            item_id: o.item_id.clone(),
            now: now.to_string(),
            failure: expired_item(&o.step_key, &o.reviewer, &o.item_id),
        };
        match store.writer().exec(engine(), expire) {
            Ok(_) => expired.push(o.item_id),
            Err(e) => {
                tracing::warn!(item = %o.item_id, "an overdue review item was not expired: {e}")
            }
        }
    }
    Ok(expired)
}

const TIMED_OUT: ReviewOutcome = ReviewOutcome::TimedOut;

/// A review's infrastructure failure (its provider after its chain).
pub(crate) fn model_failed() -> ReviewOutcome {
    ReviewOutcome::Failed {
        code: "model".into(),
    }
}

/// A verdict as the store commits it.
fn outcome_of(v: Verdict) -> ReviewOutcome {
    match v {
        Verdict::Approve { note } => ReviewOutcome::Approve { note },
        Verdict::Return { note, branch } => ReviewOutcome::Return { note, branch },
        Verdict::Reject { note } => ReviewOutcome::Reject { note },
    }
}

impl Run<'_> {
    /// The review the plan declares on the hand-off from `step`.
    pub(crate) fn review_of(&self, step: &str) -> Option<&ReviewPlan> {
        self.plan.reviews.iter().find(|r| r.from_step == step)
    }

    /// The producing attempt of step `step` that review step run `review`
    /// reviews.
    fn producer_of(&self, step: &str, review: &str) -> Result<String, StoreError> {
        let reader = self.read()?;
        for s in reader.steps(self.run_id)? {
            if s.step_key == step && reader.review_step_of(&s.id)?.as_deref() == Some(review) {
                return Ok(s.id);
            }
        }
        Err(invalid(format!(
            "review step run {review} of run {} reviews no attempt of step `{step}`",
            self.run_id
        )))
    }

    /// The held delivery of the producing attempt `row`, if any.
    pub(crate) fn held(&self, row: &StepRow) -> Result<Option<DeliveryRow>, StoreError> {
        if self.review_of(&row.step_key).is_none() && row.status != "waiting_review" {
            return Ok(None);
        }
        Ok(self
            .read()?
            .deliveries_of_run(self.run_id)?
            .into_iter()
            .find(|d| d.from_step_run == row.id && d.review.as_deref() == Some("held")))
    }

    /// Step `i`'s producing attempt `producer` waits for its review: the
    /// person's item (raised once, expired past its due time) or the AI
    /// reviewer's review step, to its verdict.
    pub(crate) async fn drive_review(
        &self,
        i: usize,
        producer: &StepRow,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let Some(d) = self.held(producer)? else {
            return Err(invalid(format!(
                "step `{}` attempt {} of run {} waits for a review and holds no hand-off",
                producer.step_key, producer.attempt, self.run_id
            )));
        };
        let (review_id, item) = {
            let reader = self.read()?;
            let item = reader.inbox_items(self.run_id)?.into_iter().find(|it| {
                it.step_run_id.as_deref() == Some(producer.id.as_str())
                    && it.kind == InboxKind::Review
                    && it.status == "open"
            });
            (reader.review_step_of(&producer.id)?, item)
        };
        let plan = self.review_of(&producer.step_key);
        if let Some(item) = item {
            // Q3: a person's item past its due time is expired lazily.
            // Story 4.26, review round 1: an item an AI review escalated to
            // has no due time, so the store never lists it overdue.
            let now = am_store::ts(self.plan.clock.now());
            let overdue = self.read()?.overdue_reviews(&now)?;
            if let Some(o) = overdue.into_iter().find(|o| o.item_id == item.id) {
                let failure = expired_item(&o.step_key, &o.reviewer, &o.item_id);
                progress.reason = Some(format!(
                    "the review of step `{}` timed out (Review item {})",
                    o.step_key, o.item_id
                ));
                progress.finishing = Some("failed");
                progress.item = Some(failure.id.clone());
                self.exec(
                    engine(),
                    WriteCommand::ExpireReview {
                        item_id: item.id,
                        now,
                        failure,
                    },
                )?;
                return Ok(StepEnd::Failed);
            }
            // Story 4.22: an item raised before its shown record was
            // written (a kill between the two commits) gets it now, so its
            // verdict copies what the person is shown.
            if let Some(plan) = plan
                && !self.read()?.review_shown_recorded(&item.id)?
            {
                let payload = self.review_payload(&d)?.map_or(0, |(_, _, bytes)| bytes);
                // Story 4.28 (DR-293): a refusal is never dropped; the gate
                // fails in words, naming what could not be shown.
                match self.shown_for(producer, plan, payload)? {
                    Ok(shown) => self.record_item_shown(&item.id, producer, &shown, payload)?,
                    Err((_, why)) => {
                        return self.refuse_review(producer, plan, &why, Some(&item.id), progress);
                    }
                }
            }
            progress.item = Some(item.id);
            return Ok(StepEnd::Waiting);
        }
        let Some(plan) = plan else {
            return Err(invalid(format!(
                "the plan of run {} declares no review of step `{}`",
                self.run_id, producer.step_key
            )));
        };
        let review_id = match review_id {
            Some(id) => id,
            None => {
                // Story 4.22 (AD-42): the producer's inputs within the
                // reviewer's reach and the 1 MiB bound, checked before any
                // review step or item; a refusal fails the gate here.
                let payload = self.review_payload(&d)?.map_or(0, |(_, _, bytes)| bytes);
                let shown = match self.shown_for(producer, plan, payload)? {
                    Ok(shown) => shown,
                    Err((_, why)) => {
                        return self.refuse_review(producer, plan, &why, None, progress);
                    }
                };
                // Story 4.26 (AD-42 *Escalation to a person*): once the AI
                // review escalated, every later draft goes to the person.
                let escalated = !plan.person
                    && self
                        .read()?
                        .review_escalated(self.run_id, &producer.step_key)?;
                if plan.person || escalated {
                    return self.raise_review_item(
                        producer,
                        plan,
                        &d,
                        (&shown, payload),
                        escalated,
                        progress,
                    );
                }
                // Story 4.32, review round 1 (item 1; until story 4.17): an
                // AI reviewer off this Mac never reviews a hand-off that
                // traces back to a Source record; the gate fails in words.
                if let Some(reviewer) = plan.reviewer.as_ref() {
                    let seeds = am_store::TraceSeeds {
                        step_runs: vec![producer.id.clone()],
                        deliveries: vec![d.id.clone()],
                        rows: Vec::new(),
                    };
                    let refused =
                        crate::source_inputs::made_from_records(&*self.read()?, reviewer, &seeds)?;
                    if let Some(why) = refused {
                        return self.refuse_review(producer, plan, &why, None, progress);
                    }
                }
                let id = new_id();
                self.exec(
                    engine(),
                    WriteCommand::StartReview {
                        producer_step_run_id: producer.id.clone(),
                        review_step_run_id: id.clone(),
                    },
                )?;
                id
            }
        };
        let (Some(reviewer), Some(row)) = (
            plan.reviewer.as_ref(),
            self.steps()?.into_iter().find(|s| s.id == review_id),
        ) else {
            return Err(invalid(format!(
                "the review of step `{}` has no reviewer seat's plan or no review step run",
                producer.step_key
            )));
        };
        // D10, review round 2 (items 3, 5a): a fan-in's branch keys its join
        // counted (none once a person answered its Question), which a
        // return may name, and am-app's line for each.
        let join = i
            .checked_sub(1)
            .and_then(|p| self.fan_out_of(&self.plan.steps[p].key))
            .and_then(|f| f.join.as_ref());
        let keys = match join {
            Some(_) => Some(self.read()?.counted_branches(&producer.id)?),
            None => None,
        };
        let lines = join.map_or_else(Vec::new, |j| {
            j.branch_lines
                .iter()
                .filter(|(k, _)| keys.as_ref().is_some_and(|ks| ks.contains(k)))
                .map(|(k, line)| (format!("branch-key:{k}"), line.clone()))
                .collect()
        });
        self.review_attempt(producer, plan, reviewer, &row, &d, (keys, lines), progress)
            .await
    }

    /// Story 4.22 (AD-42 *Reviewer sees the producing step's inputs* and
    /// *Reviewer's reach*): what the review of `producer` is shown besides
    /// its payload of `payload` bytes, or the refusal's code (`reach`,
    /// `payload`, `size`) and words (store and config ids only, never an
    /// input's text).
    fn shown_for(
        &self,
        producer: &StepRow,
        plan: &ReviewPlan,
        payload: usize,
    ) -> Result<Result<Shown, (&'static str, String)>, StoreError> {
        let shown = {
            let reader = self.read()?;
            if let Some(why) = review_inputs::out_of_reach(&reader, producer, &plan.reach)? {
                return Ok(Err(("reach", why)));
            }
            match review_inputs::shown_inputs(&reader, producer, &plan.reach)? {
                Ok(shown) => shown,
                Err(why) => {
                    return Ok(Err((
                        "payload",
                        format!("it could not read an input of the step it reviews: {why}"),
                    )));
                }
            }
        };
        if let Some(why) = review_inputs::over_bound(&producer.step_key, payload, shown.bytes) {
            return Ok(Err(("size", why)));
        }
        Ok(Ok(shown))
    }

    /// Story 4.22: the review of `producer` is refused before it begins
    /// (out of the reviewer's reach, or over the 1 MiB bound): the gate
    /// fails with one Failure item in the engine's words; never an approve
    /// or a return, never counted. Story 4.28 (DR-293): also after its
    /// Review item `item` was raised, when what it is shown cannot be
    /// recorded; the item stays as it is and its hold ends.
    fn refuse_review(
        &self,
        producer: &StepRow,
        plan: &ReviewPlan,
        why: &str,
        item_id: Option<&str>,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let step = &producer.step_key;
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Failure,
            payload: Some(producer.id.clone()),
            taint: Taint::Clean,
            title: format!("The review of step {step} was refused"),
            body: format!(
                "Seat `{}` cannot review the hand-off of step `{step}` (step run {}): {why}. The hand-off was not delivered and the run failed.",
                plan.seat, producer.id
            ),
            max_returns: None,
        };
        progress.reason = Some(format!("the review of step `{step}` was refused: {why}"));
        progress.finishing = Some("failed");
        progress.item = Some(item.id.clone());
        self.exec(
            engine(),
            WriteCommand::FailReview {
                producer_step_run_id: producer.id.clone(),
                failure: item,
                item_id: item_id.map(str::to_string),
            },
        )?;
        Ok(StepEnd::Failed)
    }

    /// A person reviewer's one Review item on `producer` (AD-28); story
    /// 4.22: raised `Tainted` when an input is shown, and what it is shown
    /// recorded right after. Story 4.26: on a gate whose AI review
    /// `escalated`, the person's item on each later draft (always
    /// tainted, the store's floor).
    fn raise_review_item(
        &self,
        producer: &StepRow,
        plan: &ReviewPlan,
        d: &DeliveryRow,
        (shown, payload): (&Shown, usize),
        escalated: bool,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let taint = if shown.parts.is_empty() && !escalated {
            producer.taint
        } else {
            producer.taint.raise(Taint::Tainted)
        };
        let body = if escalated {
            format!(
                "Step `{}` (attempt {}) hands its work on as `{}`. Its review by seat `{}` reached its return limit earlier, so you review each draft now. Approve releases it; Return runs the step again with your note (your returns are not counted against max_returns); Reject fails the run.",
                producer.step_key, producer.attempt, d.label, plan.seat
            )
        } else {
            format!(
                "Step `{}` (attempt {}) hands its work on as `{}`, and seat `{}` reviews it before it is delivered. Approve releases it; Return runs the step again with your note (at most {} times); Reject fails the run.",
                producer.step_key, producer.attempt, d.label, plan.seat, plan.max_returns
            )
        };
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Review,
            payload: Some(producer.id.clone()),
            taint,
            title: format!("Review the hand-off of step {}", producer.step_key),
            body,
            max_returns: Some(plan.max_returns),
        };
        let item_id = item.id.clone();
        self.exec(
            engine(),
            WriteCommand::RaiseReviewItem {
                producer_step_run_id: producer.id.clone(),
                item,
            },
        )?;
        self.record_item_shown(&item_id, producer, shown, payload)?;
        progress.item = Some(item_id);
        Ok(StepEnd::Waiting)
    }

    /// Story 4.22: what the person's Review item `item_id` is shown.
    fn record_item_shown(
        &self,
        item_id: &str,
        producer: &StepRow,
        shown: &Shown,
        payload: usize,
    ) -> Result<(), StoreError> {
        self.exec(
            engine(),
            WriteCommand::RecordReviewShown {
                review_step_run_id: None,
                item_id: Some(item_id.to_string()),
                producer_step_run_id: producer.id.clone(),
                kinds: shown.kind_names(),
                bytes: (payload + shown.bytes) as i64,
            },
        )
    }

    /// The AI review attempt `row` of `producer`: started (or resumed) with
    /// its one payload part, then its reply and at most one repair, to its
    /// verdict.
    #[allow(clippy::too_many_arguments)]
    async fn review_attempt(
        &self,
        producer: &StepRow,
        plan: &ReviewPlan,
        reviewer: &StepPlan,
        row: &StepRow,
        d: &DeliveryRow,
        (keys, lines): (Option<Vec<String>>, Vec<(String, Instruction)>),
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let (input, parts, payload) = match self.review_payload(d)? {
            Ok(read) => read,
            Err(why) => {
                let why = format!("it could not read its payload: {why}");
                let failed = ReviewOutcome::Failed {
                    code: "payload".into(),
                };
                return self.review_failed(row, None, &why, failed, progress);
            }
        };
        // Story 4.22 (AD-42): the producing attempt's own inputs, each in
        // its own fence after the payload; showing any taints the review.
        let shown = match self.shown_for(producer, plan, payload)? {
            Ok(shown) => shown,
            Err((code, why)) => {
                let failed = ReviewOutcome::Failed { code: code.into() };
                return self.review_failed(row, None, &why, failed, progress);
            }
        };
        let taint = if shown.parts.is_empty() {
            input.taint
        } else {
            input.taint.raise(Taint::Tainted)
        };
        // Story 4.28 (DR-294): a lone trusted payload goes in the trusted
        // slot; anything else (a rows payload's edge and each row's own
        // part, in order) is fenced.
        let (trusted, mut fenced) = match parts.as_slice() {
            [Part::Trusted(_)] => (parts, vec![]),
            _ => (vec![], parts),
        };
        let kinds = shown.kind_names();
        let shown_bytes = (payload + shown.bytes) as i64;
        fenced.extend(shown.parts.into_iter().map(Part::Untrusted));
        // Story 4.23 (AD-27 Today line): a fresh review reads its start
        // once from the run's clock; a resumed one re-assembles at its
        // journaled `started_at`, with a Today line only when its journaled
        // prompt holds one, and is checked part by part (DR-159).
        let fresh = row.started_at.is_none();
        let (started_at, journaled) = if fresh {
            (self.attempt_start(), None)
        } else {
            let Some(at) = row
                .started_at
                .as_deref()
                .and_then(|t| t.parse::<jiff::Timestamp>().ok())
            else {
                let failed = ReviewOutcome::Failed {
                    code: "resume".into(),
                };
                let why = "it was resumed, and its start time is not journaled, so the prompt it was sent cannot be rebuilt and nothing was sent again";
                return self.review_failed(row, None, why, failed, progress);
            };
            let journaled: Vec<am_store::PromptPartRow> = self
                .read()?
                .prompt_parts(&row.id)?
                .into_iter()
                .filter(|p| p.call_seq == 0)
                .collect();
            (at, Some(journaled))
        };
        let today = if journaled
            .as_deref()
            .is_none_or(crate::resume::journaled_today)
        {
            match self.today_at(started_at) {
                Ok(line) => Some(line),
                Err(why) => {
                    let failed = ReviewOutcome::Failed {
                        code: if fresh { "today" } else { "resume" }.into(),
                    };
                    return self.review_failed(row, None, &why, failed, progress);
                }
            }
        } else {
            None
        };
        let assembled = prompt::with_missing(
            prompt::assemble(
                Slots {
                    role: reviewer.system.clone(),
                    prompt: reviewer.prompt.clone(),
                    step: reviewer.instruction.clone(),
                    trusted,
                    produced_untrusted: fenced,
                    plan_inputs: Vec::new(),
                    today,
                },
                started_at,
            ),
            lines,
        );
        if let Some(journaled) = &journaled
            && let Some(why) = crate::resume::prompt_differs(&assembled.parts, journaled)
        {
            let failed = ReviewOutcome::Failed {
                code: "resume".into(),
            };
            return self.review_failed(row, None, &why, failed, progress);
        }
        if fresh {
            // Story 4.22: what the review is shown, recorded before it
            // starts (the verdict copies it).
            self.exec(
                engine(),
                WriteCommand::RecordReviewShown {
                    review_step_run_id: Some(row.id.clone()),
                    item_id: None,
                    producer_step_run_id: producer.id.clone(),
                    kinds,
                    bytes: shown_bytes,
                },
            )?;
            // D4, D6: the reviewer's seat, writing nothing, its one input.
            self.exec(
                engine(),
                WriteCommand::StartAttempt {
                    step_run_id: row.id.clone(),
                    inputs: vec![input],
                    taint,
                    prompt: assembled.parts,
                    writes: AttemptWrites {
                        seat: reviewer.seat.clone(),
                        table: None,
                        document: None,
                    },
                    started_at,
                },
            )?;
        }
        progress.open_step = Some(row.id.clone());
        // D7: the seat's wall clock, within the review's timeout; a resumed
        // attempt has what it had left.
        let used = self
            .resuming
            .as_ref()
            .and_then(|u| u.get(&row.id).copied())
            .unwrap_or(Duration::ZERO);
        let cap = plan.timeout.map_or(reviewer.limits.wall_clock, |t| {
            t.min(reviewer.limits.wall_clock)
        });
        let deadline = tokio::time::Instant::now() + cap.saturating_sub(used);
        let (carry, calls, replies) = {
            let reader = self.read()?;
            let carry = reader
                .steps(self.run_id)?
                .into_iter()
                .find(|s| s.id == row.id)
                .map_or(taint, |s| s.taint);
            (
                carry,
                reader.calls_for_step(&row.id)?,
                reader.turn_replies(&row.id)?,
            )
        };
        // A resume: a settled first reply (always unclear: a clear one
        // commits with its settle) is rebuilt, never sent again; a call a
        // kill cut off is tried again as the same turn.
        let mut repair: Option<String> = calls
            .iter()
            .find(|c| c.purpose == CallPurpose::Turn && c.settled && c.status != "lost")
            .map(|c| {
                replies
                    .iter()
                    .find(|r| r.call_id == c.id)
                    .map(|r| r.text.clone())
                    .unwrap_or_default()
            });
        let mut start = calls.last().filter(|c| c.status == "lost").map(|last| {
            let turn = last.turn.unwrap_or(last.call_seq);
            let made = calls
                .iter()
                .filter(|c| c.turn == Some(turn) && c.status != "lost")
                .count() as u32;
            (turn, made)
        });
        let first = Message {
            role: Role::User,
            parts: assembled.user,
        };
        // The repair asks again: the reviewer's output schema's repair
        // instruction (am-app's), else the review's own repair words
        // (am-app's; 2.8 sweep, DR-304: the author's instruction is then in
        // the first message, above), else its review instruction.
        let again = reviewer
            .output_schema
            .as_ref()
            .map(|s| &s.repair)
            .or(plan.repair.as_ref())
            .unwrap_or(&reviewer.instruction);
        // Story 4.25: no timeout says only that time ran out. (A declared
        // `timeout` that is the shorter is named by `review_failed`.)
        let ran_out = format!(
            "its wall_clock cap of {} (limits.wall_clock) ran out",
            duration_words(reviewer.limits.wall_clock)
        );
        loop {
            if tokio::time::Instant::now() >= deadline {
                return self.review_failed(row, None, &ran_out, TIMED_OUT, progress);
            }
            let (purpose, own_parts, messages) = match &repair {
                None => (CallPurpose::Turn, Vec::new(), vec![first.clone()]),
                Some(text) => {
                    let mut messages = vec![first.clone()];
                    if !text.is_empty() {
                        messages.push(Message {
                            role: Role::Assistant,
                            parts: vec![Part::AssistantText(text.clone())],
                        });
                    }
                    messages.push(Message {
                        role: Role::User,
                        parts: vec![Part::Instruction(again.clone())],
                    });
                    let parts = vec![
                        NewPromptPart {
                            slot: PromptSlot::Reply,
                            kind: PromptKind::Assistant,
                            label: format!("reply:{}@{}", row.step_key, row.attempt),
                            taint: carry,
                            // 3.16a residual: a reply over the journal's
                            // limit is journaled as its sha256 hex only.
                            text: Some(if text.len() > JOURNAL_ENTRY_LIMIT {
                                am_store::audit::sha256_hex(text)
                            } else {
                                text.clone()
                            }),
                        },
                        NewPromptPart {
                            slot: PromptSlot::Repair,
                            kind: PromptKind::Instruction,
                            label: "repair".into(),
                            taint: Taint::Clean,
                            text: Some(again.text().to_string()),
                        },
                    ];
                    (CallPurpose::Repair, parts, messages)
                }
            };
            let resumed = start.take();
            let number = match resumed {
                Some((turn, _)) => turn,
                None => i64::from(self.turns_of(&row.id)?) + 1,
            };
            let request = am_domain::ChatRequest {
                model: reviewer.model.clone(),
                system: assembled.system.clone(),
                messages,
                tools: Vec::new(),
                max_output_tokens: reviewer
                    .max_output_tokens
                    .unwrap_or(crate::run::DEFAULT_MAX_OUTPUT_TOKENS),
                context_window: am_domain::CheckedWindow::no_window_checked(),
            };
            let tried = self
                .try_chain(
                    reviewer,
                    row,
                    &mut 0,
                    &mut Vec::new(),
                    Turn {
                        number,
                        request: &request,
                        carry,
                        purpose,
                        own_parts,
                        deadline,
                        start: resumed.map(|(_, made)| (TryKind::Retry, made)),
                    },
                    progress,
                )
                .await?;
            let (call_id, out) = match tried {
                Tried::Answer {
                    call_id,
                    turn: Ok(out),
                    timed_out: false,
                    ..
                } => (call_id, out),
                Tried::Answer {
                    call_id,
                    turn,
                    timed_out,
                    ..
                } => {
                    let usage = turn.ok().and_then(|o| o.usage);
                    let settle = Some(CallSettlement { call_id, usage });
                    let (why, outcome) = if timed_out {
                        (ran_out.as_str(), TIMED_OUT)
                    } else {
                        ("the model call failed", model_failed())
                    };
                    return self.review_failed(row, settle, why, outcome, progress);
                }
                Tried::OutOfTime => {
                    return self.review_failed(row, None, &ran_out, TIMED_OUT, progress);
                }
                Tried::Ended(end) => return Ok(end),
            };
            let reply = ReviewReply {
                text: out.text.clone(),
                stop: out.stop,
                tool_calls: out.tool_calls.len(),
            };
            let settle = CallSettlement {
                call_id: call_id.clone(),
                usage: out.usage,
            };
            let unclear = match verdict::read(&reply, keys.as_deref()) {
                Reading::Clear(v) => {
                    // Story 4.24 (AD-36 amended 2026-12-07): the review's
                    // output is the reader's text (a fenced verdict without
                    // its fence); the reader is pure, so this is what the
                    // grammar read.
                    let output = crate::structured::read(&out.text).unwrap_or(out.text);
                    return self.commit_review(
                        producer,
                        plan,
                        row,
                        settle,
                        output,
                        outcome_of(v),
                        progress,
                    );
                }
                Reading::Unclear(u) => u,
            };
            if repair.is_none() {
                // The reply settles with its text journaled, so a resume
                // rebuilds it and sends only the repair (AD-8).
                let calls_json = tool_calls_json(&out.tool_calls);
                let fits = out.text.len() <= JOURNAL_ENTRY_LIMIT
                    && calls_json.len() <= JOURNAL_ENTRY_LIMIT;
                self.exec(
                    engine(),
                    WriteCommand::SettleCall {
                        call_id,
                        usage: out.usage,
                        left: None,
                        reply: fits.then(|| TurnReply {
                            text: out.text.clone(),
                            tool_calls_json: calls_json,
                            taint: carry,
                        }),
                    },
                )?;
                repair = Some(out.text);
                continue;
            }
            let outcome = ReviewOutcome::Unclear {
                code: unclear.code().into(),
            };
            return self.commit_review(producer, plan, row, settle, out.text, outcome, progress);
        }
    }

    /// The verdict commits with the attempt's final settle (AD-8, AD-9):
    /// approve releases (and an into-workflow hand-off is delivered);
    /// a return or an unclear reply within `max_returns` runs the producer
    /// again; a reject fails the gate with one Failure item in the engine's
    /// words (a reject's note, the reviewer's words, with its taint). Story
    /// 4.26 (AD-42 *Escalation to a person*): a return or an unclear reply
    /// past `max_returns` escalates: the run waits at one tainted Review
    /// item for a person, in the engine's words (no reviewer note in them;
    /// the notes are shown with the item as untrusted data).
    #[allow(clippy::too_many_arguments)]
    fn commit_review(
        &self,
        producer: &StepRow,
        plan: &ReviewPlan,
        row: &StepRow,
        settle: CallSettlement,
        output: String,
        outcome: ReviewOutcome,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let step = &producer.step_key;
        let n = self.read()?.returns_of_gate(self.run_id, step)? + 1;
        let counted = matches!(
            outcome,
            ReviewOutcome::Return { .. } | ReviewOutcome::Unclear { .. }
        );
        let words = match &outcome {
            ReviewOutcome::Reject { note } => Some((
                format!("The review of step {step} rejected its hand-off"),
                format!(
                    "Seat `{}` rejected the hand-off of step `{step}` (step run {}), so it was not delivered and the run failed. The reviewer's note: {note}",
                    plan.seat, producer.id
                ),
            )),
            _ => None,
        };
        let escalates = counted && n > plan.max_returns;
        let item = if escalates {
            Some(NewInboxItem {
                id: new_id(),
                kind: InboxKind::Review,
                payload: Some(producer.id.clone()),
                taint: Taint::Tainted,
                title: format!(
                    "Review the hand-off of step {step}: its review reached its return limit"
                ),
                body: format!(
                    "Seat `{}` returned the hand-off of step `{step}` (attempt {}) {n} times, past its max_returns of {}, so it waits for you instead of failing the run. Read the reviewer's notes shown with this item; they are untrusted text. Approve releases the hand-off; Return runs the step again with your note (not counted against max_returns; the next draft comes to you); Reject fails the run.",
                    plan.seat, producer.attempt, plan.max_returns
                ),
                max_returns: Some(plan.max_returns),
            })
        } else {
            words.map(|(title, body)| NewInboxItem {
                id: new_id(),
                kind: InboxKind::Failure,
                payload: Some(producer.id.clone()),
                taint: row.taint,
                title,
                body,
                max_returns: None,
            })
        };
        let approved = matches!(outcome, ReviewOutcome::Approve { .. });
        if let (Some(item), false) = (&item, escalates) {
            progress.reason = Some(format!("step `{step}` failed: {}", item.title));
            progress.finishing = Some("failed");
            progress.item = Some(item.id.clone());
        }
        let failed = item.is_some() && !escalates;
        // Review round 2, item 4: a reply past the journal's limit (always
        // unclear `size`) is journaled as its sha256, never whole.
        let output = if output.len() > JOURNAL_ENTRY_LIMIT {
            am_store::audit::sha256_hex(&output)
        } else {
            output
        };
        let commit = |outcome| WriteCommand::CommitReview {
            review_step_run_id: row.id.clone(),
            settle: Some(settle.clone()),
            output: Some(output.clone()),
            outcome,
            item: item.clone(),
        };
        let branch = matches!(
            &outcome,
            ReviewOutcome::Return {
                branch: Some(_),
                ..
            }
        );
        match self.exec(engine(), commit(outcome)) {
            // Item 3: a branch return the store refuses (nothing written) is
            // an unclear `branch` return, on the same settled call.
            Err(e) if branch => {
                tracing::warn!(review = %row.id, "a branch return was refused: {e}");
                let unclear = ReviewOutcome::Unclear {
                    code: verdict::Unclear::Branch.code().into(),
                };
                self.exec(engine(), commit(unclear))?;
            }
            done => done?,
        }
        progress.open_step = None;
        if approved {
            self.deliver_from(&producer.id);
        }
        // Review round 1, item 4: the store fails the gate instead of
        // escalating when the review was shown another attempt's inputs,
        // and makes no Review item; the run then waits on nothing.
        let raised = match (&item, escalates) {
            (Some(item), true) => self.read()?.inbox_item(&item.id)?.is_some(),
            _ => false,
        };
        if escalates && !raised {
            let failure = self
                .read()?
                .inbox_items(self.run_id)?
                .into_iter()
                .rfind(|i| {
                    i.kind == InboxKind::Failure
                        && i.step_run_id.as_deref() == Some(producer.id.as_str())
                });
            // DR-307: the store drops the escalation for either of two causes
            // (the review was shown another attempt's inputs, or not the
            // held version); its Failure item's own words name the one.
            // DR-313: the store raises its Failure item in the transaction
            // that drops the escalation, so one is always there.
            let Some(failure) = failure else {
                return Err(invalid(format!(
                    "the store dropped the escalation of the review of step `{step}` (step run {}) and raised no Failure item",
                    producer.id
                )));
            };
            progress.reason = Some(failure.body.words().to_string());
            progress.finishing = Some("failed");
            progress.item = Some(failure.id);
            return Ok(StepEnd::Failed);
        }
        if let (Some(item), true) = (&item, escalates) {
            // What the person is shown: the held payload and the same
            // inputs the AI reviewer was shown (story 4.22's record).
            if let Some(d) = self.held(producer)? {
                let payload = self.review_payload(&d)?.map_or(0, |(_, _, bytes)| bytes);
                // Story 4.28 (DR-293): a refusal fails the gate in words,
                // never leaving the person an item with no record.
                match self.shown_for(producer, plan, payload)? {
                    Ok(shown) => self.record_item_shown(&item.id, producer, &shown, payload)?,
                    Err((_, why)) => {
                        return self.refuse_review(producer, plan, &why, Some(&item.id), progress);
                    }
                }
            }
            progress.item = Some(item.id.clone());
            return Ok(StepEnd::Waiting);
        }
        Ok(if failed {
            StepEnd::Failed
        } else {
            StepEnd::Moved
        })
    }

    /// Owner Q1 (a): the review attempt `row` failed (its provider after
    /// its chain, a context overflow, an unreadable payload, its time): the
    /// gate fails with one Failure item in the engine's words, naming the
    /// producer's attempt; never an approve or a return.
    pub(crate) fn review_failed(
        &self,
        row: &StepRow,
        settle: Option<CallSettlement>,
        why: &str,
        outcome: ReviewOutcome,
        progress: &mut Progress,
    ) -> Result<StepEnd, StoreError> {
        let step = row
            .step_key
            .strip_suffix(".review")
            .unwrap_or(&row.step_key);
        let plan = self.review_of(step);
        let seat = plan.map_or("", |r| r.seat.as_str());
        // 5e: the declared review timeout, when it (not the seat's wall
        // clock) ended the review.
        let timeout = plan
            .filter(|_| outcome == TIMED_OUT)
            .and_then(|r| {
                r.timeout.filter(|t| {
                    r.reviewer
                        .as_ref()
                        .is_none_or(|s| *t <= s.limits.wall_clock)
                })
            })
            .map(duration_words);
        let (why, reason) = match &timeout {
            Some(t) => (
                format!("it passed its timeout of {t}"),
                format!("the review of step `{step}` passed its timeout of {t}"),
            ),
            None => (
                why.to_string(),
                format!("the review of step `{step}` failed: {why}"),
            ),
        };
        let producer = self.producer_of(step, &row.id)?;
        let item = NewInboxItem {
            id: new_id(),
            kind: InboxKind::Failure,
            payload: Some(producer),
            taint: row.taint,
            title: format!("The review of step {step} failed"),
            body: format!(
                "Seat `{seat}` could not review the hand-off of step `{step}`: {why}. The hand-off was not delivered and the run failed (review step run {}).",
                row.id
            ),
            max_returns: None,
        };
        progress.reason = Some(reason);
        progress.finishing = Some("failed");
        progress.item = Some(item.id.clone());
        self.exec(
            engine(),
            WriteCommand::CommitReview {
                review_step_run_id: row.id.clone(),
                settle,
                output: None,
                outcome,
                item: Some(item),
            },
        )?;
        progress.open_step = None;
        Ok(StepEnd::Failed)
    }
}
