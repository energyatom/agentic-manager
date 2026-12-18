//! RULE-15 trust test (story 4.27, DR-329; AD-13, AD-15): the log line
//! for a request refused on its Host or Origin is rate-limited, so a web
//! page that repeats such a request cannot flood the log. Every request is
//! still refused; at most 10 such lines are written a minute (the server's
//! clock), and the first line after a quiet window says how many refused
//! requests were not logged. A process-wide subscriber counts the lines;
//! this file is its own test binary, with one test. Written first.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod support;

use std::sync::{Arc, Mutex};

use support::*;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

/// The most refusal lines a minute (story 4.27's plan).
const PER_MINUTE: usize = 10;
/// The words of a refusal line and of the summary line.
const REFUSED: &str = "refused before authentication";
const NOT_LOGGED: &str = "not logged";

/// One event: its message and its unsigned number fields.
#[derive(Debug, Clone, Default)]
struct Line {
    message: String,
    numbers: Vec<(String, u64)>,
}

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        }
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        }
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.numbers.push((field.name().to_string(), value));
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        if let Ok(v) = u64::try_from(value) {
            self.numbers.push((field.name().to_string(), v));
        }
    }
}

/// Counts every event, on every thread.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<Line>>>);

impl Lines {
    fn refusals(&self) -> Vec<Line> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.message.contains(REFUSED))
            .cloned()
            .collect()
    }
}

impl Subscriber for Lines {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut line = Line::default();
        event.record(&mut line);
        self.0.lock().unwrap().push(line);
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// DR-329: 100 state-changing requests with a foreign Host or Origin are
/// each refused, and write at most 10 refusal lines in that minute; after
/// a minute, the next refusal writes a line that says how many were not
/// logged (90), and its own line; a further burst is bounded again.
#[tokio::test]
async fn many_refused_requests_write_a_bounded_number_of_log_lines() {
    let lines = Lines::default();
    tracing::subscriber::set_global_default(lines.clone()).unwrap();
    let rig = Rig::start().await;
    let evil_host = format!("evil.example:{}", rig.port);

    for n in 0..100 {
        let headers = if n % 2 == 0 {
            vec![("Host", evil_host.clone()), ("Origin", rig.origin())]
        } else {
            vec![("Host", rig.host()), ("Origin", EVIL.to_string())]
        };
        let code = if n % 2 == 0 {
            "host-not-allowed"
        } else {
            "origin-not-allowed"
        };
        envelope(&rig.send("POST", FIXTURE, &headers, "{}").await, 403, code);
    }
    assert_eq!(rig.fixture.count(), 0, "every request was refused");
    let first = lines.refusals();
    assert!(!first.is_empty(), "a refusal is still logged");
    assert!(
        first.len() <= PER_MINUTE,
        "at most {PER_MINUTE} lines a minute, got {}",
        first.len()
    );

    rig.clock.advance(secs(61));
    let headers = vec![("Host", evil_host.clone()), ("Origin", rig.origin())];
    envelope(
        &rig.send("POST", FIXTURE, &headers, "{}").await,
        403,
        "host-not-allowed",
    );
    let after = lines.refusals();
    let new: Vec<&Line> = after[first.len()..].iter().collect();
    let summary = new
        .iter()
        .find(|l| l.message.contains(NOT_LOGGED))
        .unwrap_or_else(|| panic!("a line says how many were not logged: {new:?}"));
    let missed = 100 - first.len() as u64;
    assert!(
        summary.numbers.iter().any(|(_, v)| *v == missed),
        "the summary counts the {missed} refusals not logged: {summary:?}"
    );
    assert!(
        new.iter().any(|l| !l.message.contains(NOT_LOGGED)),
        "the new refusal is logged: {new:?}"
    );

    for _ in 0..50 {
        envelope(
            &rig.send("POST", FIXTURE, &headers, "{}").await,
            403,
            "host-not-allowed",
        );
    }
    let total = lines.refusals().len();
    assert!(
        total - first.len() <= PER_MINUTE + 1,
        "the second minute is bounded too: {} lines",
        total - first.len()
    );
    assert_eq!(rig.fixture.count(), 0, "still nothing changed");
}
