//! A schedule read back in words (epic 4 story 1; R1, AD-18): every cron
//! shape the list covers, hand-written, with its catch-up phrase. The words
//! read the cron's own fields, which are in the trigger's time zone, so a
//! zone moves the next fire and never the words. Any other shape is its raw
//! cron text, never a guess.

use crate::scheduler::CatchUp;

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The catch-up phrase of `policy`.
pub fn catch_up_phrase(policy: CatchUp) -> &'static str {
    match policy {
        CatchUp::Once => "if the Mac was asleep, run once on wake",
        CatchUp::Skip => "if the Mac was asleep, skip what was missed",
        CatchUp::All => "if the Mac was asleep, run the newest 10 missed times on wake",
    }
}

/// `cron` in words with its catch-up phrase, or the raw cron text.
pub fn describe(cron: &str, policy: CatchUp) -> String {
    match words(cron) {
        Some(w) => format!("{w} · {}", catch_up_phrase(policy)),
        None => cron.to_string(),
    }
}

/// A plain number in `lo..=hi`.
fn number(field: &str, lo: u32, hi: u32) -> Option<u32> {
    if field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()) || field.len() > 2 {
        return None;
    }
    let n: u32 = field.parse().ok()?;
    (lo..=hi).contains(&n).then_some(n)
}

/// A day of the week 0 to 7 (0 and 7 are Sunday).
fn day(field: &str) -> Option<&'static str> {
    number(field, 0, 7).map(|d| DAYS[(d % 7) as usize])
}

/// `a, b and c`.
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The days of a weekday field: one day, a range `a-b` or a list. A field
/// that names a day twice (7 is Sunday, as 0 is) or a range that is not
/// from one day to a later different one has no words.
fn weekdays(field: &str) -> Option<String> {
    if let Some((a, b)) = field.split_once('-') {
        let (from, to) = (number(a, 0, 7)?, number(b, 0, 7)?);
        if from >= to || from % 7 == to % 7 {
            return None;
        }
        return Some(format!("{} to {}", day(a)?, day(b)?));
    }
    let numbers: Vec<u32> = field
        .split(',')
        .map(|d| number(d, 0, 7).map(|n| n % 7))
        .collect::<Option<_>>()?;
    let mut seen = numbers.clone();
    seen.sort_unstable();
    seen.dedup();
    if seen.len() != numbers.len() {
        return None;
    }
    let days: Vec<&str> = numbers.iter().map(|n| DAYS[*n as usize]).collect();
    Some(listed(&days))
}

fn words(cron: &str) -> Option<String> {
    let f: Vec<&str> = cron.split_whitespace().collect();
    let [minute, hour, dom, month, dow] = f.as_slice() else {
        return None;
    };
    let any = |s: &str| s == "*";
    if any(minute) && any(hour) && any(dom) && any(month) && any(dow) {
        return Some("Every minute".into());
    }
    if let Some(n) = minute.strip_prefix("*/")
        && any(hour)
        && any(dom)
        && any(month)
        && any(dow)
    {
        // A step that does not divide the hour restarts at :00 each hour:
        // not "every n minutes", so it has no words.
        return match number(n, 1, 59)? {
            1 => Some("Every minute".into()),
            n if 60 % n == 0 => Some(format!("Every {n} minutes")),
            _ => None,
        };
    }
    let m = number(minute, 0, 59)?;
    if any(hour) {
        return (any(dom) && any(month) && any(dow)).then(|| format!("Every hour at :{m:02}"));
    }
    let h = number(hour, 0, 23)?;
    let at = format!("{h:02}:{m:02}");
    match (any(dom), any(month), any(dow)) {
        (true, true, true) => Some(format!("Every day at {at}")),
        (true, true, false) => Some(format!("Every {} at {at}", weekdays(dow)?)),
        (false, true, true) => Some(format!(
            "Every month on day {} at {at}",
            number(dom, 1, 31)?
        )),
        (false, false, true) => {
            let d = number(dom, 1, 31)?;
            let mo = number(month, 1, 12)?;
            // A day that month never has (29 February is allowed).
            const LAST: [u32; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            if d > LAST[(mo - 1) as usize] {
                return None;
            }
            Some(format!(
                "Every year on {d} {} at {at}",
                MONTHS[(mo - 1) as usize]
            ))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_two_day_list_and_sunday_as_seven() {
        assert_eq!(
            words("0 9 * * 1,3").as_deref(),
            Some("Every Monday and Wednesday at 09:00")
        );
        assert_eq!(words("0 9 * * 7").as_deref(), Some("Every Sunday at 09:00"));
        assert_eq!(words("0 9 * * 5-1"), None);
        assert_eq!(words("0 9 * * 1,1"), None);
        assert_eq!(words("0 9 * * 1,3,1"), None);
        assert_eq!(words("0 9 * * 0,7"), None);
        assert_eq!(words("0 9 * * 0-7"), None);
        assert_eq!(
            words("0 9 * * 1-7").as_deref(),
            Some("Every Monday to Sunday at 09:00")
        );
        assert_eq!(words("0 9 31 2 *"), None);
        assert_eq!(words("0 9 30 2 *"), None);
        assert_eq!(words("0 9 31 4 *"), None);
        assert_eq!(
            words("0 9 29 2 *").as_deref(),
            Some("Every year on 29 February at 09:00")
        );
        assert_eq!(words("*/7 * * * *"), None);
        assert_eq!(words("*/45 * * * *"), None);
        assert_eq!(words("*/20 * * * *").as_deref(), Some("Every 20 minutes"));
    }
}
