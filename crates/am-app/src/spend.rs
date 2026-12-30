//! `agentic status`'s spend (epic 3 story 7; AD-9; owner Q12, Q13, Q15).
//!
//! Read from the ledger alone (no config): each run line shows its calls'
//! settled spend, each attempt line its own with its call count, and a
//! spend section after the runs sums settled spend by week, team and seat,
//! headed by the price file's date, its rate snapshot and the rate. Open
//! reservations are listed apart, never folded into settled spend.
//!
//! Format (Q12): each amount is its ISO code and the amount in units with
//! up to six decimals, trailing zeros trimmed, `0` when zero; the company
//! currency first, then USD, joined by ` · ` with the tokens (`in/out
//! tokens`, grouped with commas). No currency symbol and no locale
//! grouping of amounts. A row from before the company currency was kept
//! shows `-` for its company amount, with a footnote; amounts in two
//! company currencies are summed per currency (`EUR … + INR …`), never
//! converted; USD sums every row. Calls on this Mac are marked `local`.
//!
//! Story 12.25: a paid service's calls are in every sum, counted apart and
//! with no tokens, and are listed by the Source that made them, with what
//! went above the reservations.

use am_store::{SourceSpend, SpendRow, SpendSum, spend_by, spend_by_source};

/// The base currency of every amount.
const USD: &str = "USD";

/// What the footnote says of a `-` company amount.
const UNKNOWN_COMPANY: &str = "recorded before company-currency settlement";

/// `EUR 0.004554 · USD 0.00495`: the company amounts, then USD.
fn money(sum: &SpendSum) -> String {
    let usd = format!("{USD} {}", amount(sum.usd));
    // A USD company's amounts are its USD amounts: said once.
    if !sum.unknown && sum.company.len() == 1 && sum.company.get(USD) == Some(&sum.usd) {
        return usd;
    }
    let mut parts: Vec<String> = sum
        .company
        .iter()
        .map(|(currency, sum)| format!("{currency} {}", amount(*sum)))
        .collect();
    if sum.unknown || parts.is_empty() {
        parts.push("-".into());
    }
    format!("{} · {usd}", parts.join(" + "))
}

/// `2,100/160 tokens`, `1 service call`, or both.
fn used(sum: &SpendSum) -> String {
    let mut parts = Vec::new();
    if sum.calls > sum.service_calls || sum.calls == 0 {
        parts.push(format!(
            "{}/{} tokens",
            grouped(sum.input),
            grouped(sum.output)
        ));
    }
    if sum.service_calls > 0 {
        parts.push(calls(sum.service_calls, "service call"));
    }
    parts.join(" · ")
}

/// `EUR 0.03`, or USD when no row had a company amount.
fn excess(source: &SourceSpend) -> String {
    if source.excess_company.is_empty() {
        return format!("{USD} {}", amount(source.excess_usd));
    }
    let parts: Vec<String> = source
        .excess_company
        .iter()
        .map(|(currency, micro)| format!("{currency} {}", amount(*micro)))
        .collect();
    parts.join(" + ")
}

/// An amount of micro-units in units: up to six decimals, trailing zeros
/// trimmed, `0` when zero; no grouping.
fn amount(micro: i128) -> String {
    let sign = if micro < 0 { "-" } else { "" };
    let micro = micro.abs();
    let (whole, frac) = (micro / 1_000_000, micro % 1_000_000);
    if frac == 0 {
        format!("{sign}{whole}")
    } else {
        let digits = format!("{frac:06}");
        format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
    }
}

/// A token count grouped by thousands with commas.
fn grouped(n: i128) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) && c.is_ascii_digit() {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn seconds(millis: i128) -> String {
    format!("{}.{:03}s", millis / 1000, millis % 1000)
}

/// `1 call`, `2 calls`.
fn calls(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// The settled spend of `rows` (a run's), after its run line: `  EUR … ·
/// USD … · in/out tokens`; empty when none of them settled.
pub(crate) fn run_suffix<'a>(rows: impl Iterator<Item = &'a SpendRow>) -> String {
    let sum = SpendSum::settled(rows);
    if sum.calls == 0 {
        return String::new();
    }
    format!("  {} · {}", money(&sum), used(&sum))
}

/// Story 3.9 (EXPERIENCE.md's "Run resumed after crash"; currency-neutral,
/// owner 2026-11-25): a resume's record in one line, `Resumed after restart
/// · lost 1 in-flight call (EUR 0.4)` or `Resumed after restart · nothing
/// lost`; the amount is the company currency's (USD when the record has
/// no currency), as `agentic status` writes spend.
pub(crate) fn resume_line(record: &am_store::ResumeRow) -> String {
    let n = record.lost.len();
    if n == 0 {
        return "Resumed after restart · nothing lost".into();
    }
    // Review round 2, R11: never 0 in the company currency for a paid loss
    // (a ledger row with no company amount): USD words then.
    let money = if record.currency.is_empty() || (record.lost_company == 0 && record.lost_usd > 0) {
        format!("{USD} {}", amount(i128::from(record.lost_usd)))
    } else {
        format!(
            "{} {}",
            record.currency,
            amount(i128::from(record.lost_company))
        )
    };
    let calls = if n == 1 {
        "1 in-flight call".to_string()
    } else {
        format!("{n} in-flight calls")
    };
    format!("Resumed after restart · lost {calls} ({money})")
}

/// An attempt's spend after its line: its settled amounts and tokens, its
/// call count, the calls not settled yet and `local`; empty with no call.
pub(crate) fn attempt_suffix<'a>(rows: impl Iterator<Item = &'a SpendRow>) -> String {
    let rows: Vec<&SpendRow> = rows.collect();
    if rows.is_empty() {
        return String::new();
    }
    let sum = SpendSum::settled(rows.iter().copied());
    let open = rows.len() - sum.calls;
    let all_local = rows.iter().all(|r| r.local == Some(true));
    let all = calls(rows.len(), "call");
    let mut out = if sum.calls > 0 {
        format!("  {} · {} · {all}", money(&sum), used(&sum))
    } else {
        format!("  {all}")
    };
    if open > 0 {
        out.push_str(&format!(" · {open} reserved, not settled"));
    }
    if all_local {
        out.push_str(" · local");
    }
    out
}

/// The spend section: its head (the price files' dates, snapshots and
/// rates), the settled sums by week, team and seat, the open reservations
/// apart and the footnote of a `-` amount. Empty with no call.
pub(crate) fn section(rows: &[SpendRow]) -> Vec<String> {
    if rows.is_empty() {
        return Vec::new();
    }
    let mut out = vec![head(rows)];
    let line = |label: String, sum: &SpendSum| {
        format!(
            "  {label}  {} · {} · {}{}",
            money(sum),
            used(sum),
            sum.millis.map_or_else(|| "-".into(), seconds),
            if sum.local() { " · local" } else { "" }
        )
    };
    for (week, sum) in &spend_by(rows, |r| r.week.clone()) {
        out.push(line(week_label(week), sum));
    }
    for (team, sum) in &spend_by(rows, |r| r.team.clone()) {
        out.push(line(format!("team {team}"), sum));
    }
    for (seat, sum) in &spend_by(rows, |r| r.seat.clone()) {
        out.push(line(format!("seat {seat}"), sum));
    }
    for s in &spend_by_source(rows) {
        let mut words = format!(
            "  source {}  {} · {} {} of `{}`",
            s.source,
            money(&s.spend),
            grouped(s.units),
            crate::accounts::one_line(&s.unit),
            s.service
        );
        if s.excess_usd > 0 || !s.excess_company.is_empty() {
            words.push_str(&format!(" · {} above what was reserved", excess(s)));
        }
        out.push(words);
    }
    let open = SpendSum::reserved(rows);
    if open.calls > 0 {
        out.push(format!(
            "  reserved, not settled: {} ({})",
            money(&open),
            calls(open.calls, "call")
        ));
    }
    if rows.iter().any(|r| r.currency.is_none()) {
        out.push(format!(
            "  -: {UNKNOWN_COMPANY}, so its amount in the company currency is not known"
        ));
    }
    out
}

/// `week 2026-W48 (from 2026-11-23)` for a week from a Monday, `week from
/// <date>` otherwise, `week -` when the row holds none.
fn week_label(key: &str) -> String {
    let Ok(start) = key.parse::<jiff::civil::Date>() else {
        return format!("week {key}");
    };
    match (am_domain::week::BudgetWeek { start }).iso_label() {
        Some(iso) => format!("week {iso} (from {key})"),
        None => format!("week from {key}"),
    }
}

/// `spend, settled (prices updated <date>, rate snapshot <12 hex>: 1 USD =
/// 0.92 EUR; …)`: one description per price file the rows were priced
/// with, in the order first seen.
fn head(rows: &[SpendRow]) -> String {
    let mut seen: Vec<String> = Vec::new();
    for row in rows {
        let Some(currency) = &row.currency else {
            continue;
        };
        let words = if row.rate_snapshot == am_domain::money::NO_SNAPSHOT {
            "no price file: local calls only".to_string()
        } else {
            let date = match &row.prices_updated {
                Some(date) => format!("prices updated {date}"),
                None => "prices date not given".to_string(),
            };
            let short: String = row.rate_snapshot.chars().take(12).collect();
            let rate = match row.company_micro_per_usd {
                Some(per_usd) if currency != USD => {
                    format!(": 1 {USD} = {} {currency}", amount(i128::from(per_usd)))
                }
                _ => String::new(),
            };
            format!("{date}, rate snapshot {short}{rate}")
        };
        if !seen.contains(&words) {
            seen.push(words);
        }
    }
    if seen.is_empty() {
        "spend, settled".into()
    } else {
        format!("spend, settled ({})", seen.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_and_tokens_are_written_plainly() {
        assert_eq!(amount(0), "0");
        assert_eq!(amount(4_950), "0.00495");
        assert_eq!(amount(4_554), "0.004554");
        assert_eq!(amount(360_000), "0.36");
        assert_eq!(amount(1_234_500_000), "1234.5");
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(900), "900");
        assert_eq!(grouped(2_100), "2,100");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(week_label("2026-11-23"), "week 2026-W48 (from 2026-11-23)");
        assert_eq!(week_label("2026-11-22"), "week from 2026-11-22");
        assert_eq!(week_label("-"), "week -");
    }
}
