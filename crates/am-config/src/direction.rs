//! Story 5.8 (R7, R8; AD-27, AD-35): `company.yaml`'s CEO goals and guidance
//! notes. Which seats each one reaches and when it ends, decided here once
//! for the prompt, the seat sheet and the chart.
//!
//! Reach: a goal with no team reaches every AI seat. A goal or a note on a
//! team reaches the seats of that team and of the teams under it, and every
//! seat whose reporting chain passes through one of those teams. A note on a
//! seat reaches that seat and the seats that report up to it. A Human seat
//! is passed through, never reached: a person reads no prompt.
//!
//! Days are the company's own (`timezone`): a goal's `ends` is its last day,
//! a note's `expires` the first day without it.

use std::collections::BTreeSet;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use crate::entities::{Goal, Guidance, Seat};
use crate::snapshot::ConfigSnapshot;
use crate::widening::PERSON_ROLE;

/// The periods a goal's target may be counted over.
pub const GOAL_PERIODS: &[&str] = &["week", "month", "quarter", "year"];

/// The role that leads a team: a seat with no `reports_to` reports to it.
const HEAD_ROLE: &str = "Head";

/// The day `text` names, written exactly `YYYY-MM-DD`; `None` for any other
/// form and for a day no calendar has.
pub fn parse_day(text: &str) -> Option<Date> {
    let b = text.as_bytes();
    let shaped = b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    text.parse().ok()
}

/// True for a goal's target: a plain decimal from 0 up, with at most 12
/// digits before the point and 6 after it.
pub fn is_target(text: &str) -> bool {
    let digits = |s: &str, max: usize| {
        !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit())
    };
    match text.split_once('.') {
        Some((whole, part)) => digits(whole, 12) && digits(part, 6),
        None => digits(text, 12),
    }
}

impl ConfigSnapshot {
    /// The goals still running at `now` that reach `seat`, oldest first.
    /// Empty for a Human seat and for a seat the project does not have.
    pub fn goals_for(&self, seat: &str, now: Timestamp) -> Vec<Goal> {
        if !self.reads_prompts(seat) {
            return Vec::new();
        }
        self.active_goals(now)
            .into_iter()
            .filter(|g| match &g.team {
                Some(team) => self.passes_through(seat, team),
                None => true,
            })
            .collect()
    }

    /// The notes that reach `seat`, oldest first, expired ones included: the
    /// engine drops those by its own clock as it builds each prompt.
    pub fn guidance_for(&self, seat: &str) -> Vec<Guidance> {
        if !self.reads_prompts(seat) {
            return Vec::new();
        }
        self.company()
            .guidance
            .iter()
            .filter(|n| match (&n.team, &n.seat) {
                (Some(team), _) => self.passes_through(seat, team),
                (None, Some(to)) => self.chain(seat).iter().any(|s| &s.id == to),
                (None, None) => false,
            })
            .cloned()
            .collect()
    }

    /// Every goal whose last day is not over at `now`, oldest first.
    pub fn active_goals(&self, now: Timestamp) -> Vec<Goal> {
        self.company()
            .goals
            .iter()
            .filter(|g| {
                // The end of the calendar has no day after it: never over.
                g.ends
                    .and_then(|d| d.tomorrow().ok())
                    .and_then(|d| self.start_of(d))
                    .is_none_or(|over| now < over)
            })
            .cloned()
            .collect()
    }

    /// Every note not expired at `now`, oldest first.
    pub fn active_guidance(&self, now: Timestamp) -> Vec<Guidance> {
        self.company()
            .guidance
            .iter()
            .filter(|n| self.expires_at(n).is_none_or(|over| now < over))
            .cloned()
            .collect()
    }

    /// The moment `note` stops: the start of its `expires` day in the
    /// company's time zone. `None`: it does not expire.
    pub fn expires_at(&self, note: &Guidance) -> Option<Timestamp> {
        self.start_of(note.expires?)
    }

    /// How many of the company's days `note` has left at `now`, today
    /// included. `None`: it does not expire.
    pub fn days_left(&self, note: &Guidance, now: Timestamp) -> Option<i64> {
        let left = self.today(now).until(note.expires?).ok()?;
        Some(i64::from(left.get_days()))
    }

    /// The day it is at `now` in the company's time zone.
    pub fn today(&self, now: Timestamp) -> Date {
        now.to_zoned_datetime(self.zone()).date()
    }

    /// The company's time zone; the loader accepts only a known one.
    fn zone(&self) -> TimeZone {
        TimeZone::get(&self.company().timezone).unwrap_or(TimeZone::UTC)
    }

    fn start_of(&self, day: Date) -> Option<Timestamp> {
        Some(day.to_zoned_datetime(self.zone()).ok()?.timestamp())
    }

    /// True for a seat a model answers.
    fn reads_prompts(&self, seat: &str) -> bool {
        self.seats()
            .get(seat)
            .is_some_and(|s| s.role != PERSON_ROLE)
    }

    /// `seat` and every seat above it, nearest first. A seat already met
    /// ends the walk.
    fn chain(&self, seat: &str) -> Vec<&Seat> {
        let mut met = BTreeSet::new();
        let mut out = Vec::new();
        let mut next = self.seats().get(seat);
        while let Some(s) = next.filter(|s| met.insert(s.id.as_str())) {
            out.push(s);
            next = self.reports_to(s);
        }
        out
    }

    /// The seat `s` reports to: the one it names, else its team's Head when
    /// that is another seat.
    fn reports_to(&self, s: &Seat) -> Option<&Seat> {
        match &s.reports_to {
            Some(id) => self.seats().get(id),
            None => self
                .seats()
                .values()
                .find(|h| h.team == s.team && h.role == HEAD_ROLE)
                .filter(|h| h.id != s.id),
        }
    }

    /// True when `seat` or a seat above it sits in `team` or in a team
    /// under it.
    fn passes_through(&self, seat: &str, team: &str) -> bool {
        self.chain(seat)
            .iter()
            .any(|s| self.is_under(&s.team, team))
    }

    /// True when `team` is `top` or sits under it.
    fn is_under(&self, team: &str, top: &str) -> bool {
        let teams = &self.company().teams;
        let mut met = BTreeSet::new();
        let mut at = Some(team);
        while let Some(id) = at.filter(|id| met.insert(*id)) {
            if id == top {
                return true;
            }
            at = teams
                .iter()
                .find(|t| t.id == id)
                .and_then(|t| t.parent.as_deref());
        }
        false
    }
}
