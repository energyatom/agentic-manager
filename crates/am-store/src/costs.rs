//! The one place that sums [`SpendRow`]s (epic 3 story 7; epic
//! org-seats-ui story 6; AD-9): `agentic status` and `GET /api/v1/costs`
//! both read their amounts from here, so they cannot disagree.

use std::collections::BTreeMap;

use crate::SpendRow;

/// The sums of a group of calls. An amount in two company currencies is
/// kept per currency, never converted; USD sums every row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendSum {
    pub usd: i128,
    pub company: BTreeMap<String, i128>,
    /// A row with no company amount (from before migration 0013).
    pub unknown: bool,
    pub input: i128,
    pub output: i128,
    /// The calls' time, from the rows that hold both stamps.
    pub millis: Option<i128>,
    pub calls: usize,
    all_local: bool,
}

impl Default for SpendSum {
    fn default() -> Self {
        SpendSum {
            usd: 0,
            company: BTreeMap::new(),
            unknown: false,
            input: 0,
            output: 0,
            millis: None,
            calls: 0,
            all_local: true,
        }
    }
}

impl SpendSum {
    /// The settled rows of `rows`: amounts, tokens and time.
    pub fn settled<'a>(rows: impl IntoIterator<Item = &'a SpendRow>) -> SpendSum {
        let mut sum = SpendSum::default();
        for row in rows.into_iter().filter(|r| r.state == "settled") {
            sum.add_settled(row);
        }
        sum
    }

    /// The open rows of `rows`, at their reservations.
    pub fn reserved<'a>(rows: impl IntoIterator<Item = &'a SpendRow>) -> SpendSum {
        let mut sum = SpendSum::default();
        for row in rows.into_iter().filter(|r| r.state != "settled") {
            sum.add(row, row.reserved_micro_usd, row.reserved_micro_company);
        }
        sum
    }

    /// Whether every call of the group (one at least) ran on this Mac.
    pub fn local(&self) -> bool {
        self.calls > 0 && self.all_local
    }

    fn add_settled(&mut self, row: &SpendRow) {
        self.add(
            row,
            row.settled_micro_usd.unwrap_or(0),
            row.settled_micro_company,
        );
        self.input += i128::from(row.input_tokens.unwrap_or(0));
        self.output += i128::from(row.output_tokens.unwrap_or(0));
        if let Some(took) = row
            .settled_at
            .as_deref()
            .and_then(|to| millis_between(&row.created_at, to))
        {
            self.millis = Some(self.millis.unwrap_or(0) + took);
        }
    }

    fn add(&mut self, row: &SpendRow, usd: i64, company: Option<i64>) {
        self.usd += i128::from(usd);
        match (&row.currency, company) {
            (Some(currency), Some(amount)) => {
                *self.company.entry(currency.clone()).or_insert(0) += i128::from(amount);
            }
            _ => self.unknown = true,
        }
        self.calls += 1;
        self.all_local &= row.local == Some(true);
    }
}

/// The settled rows of `rows` summed by `key`: the known keys in order,
/// then the rows with none, as `-`.
pub fn spend_by<'a>(
    rows: impl IntoIterator<Item = &'a SpendRow>,
    key: impl Fn(&SpendRow) -> Option<String>,
) -> Vec<(String, SpendSum)> {
    let mut groups: BTreeMap<(bool, String), SpendSum> = BTreeMap::new();
    for row in rows.into_iter().filter(|r| r.state == "settled") {
        let key = key(row);
        groups
            .entry((key.is_none(), key.unwrap_or_else(|| "-".into())))
            .or_default()
            .add_settled(row);
    }
    groups.into_iter().map(|((_, k), sum)| (k, sum)).collect()
}

fn millis_between(from: &str, to: &str) -> Option<i128> {
    let from: jiff::Timestamp = from.parse().ok()?;
    let to: jiff::Timestamp = to.parse().ok()?;
    Some(i128::from(
        (to.as_millisecond() - from.as_millisecond()).max(0),
    ))
}
