//! A host's robots.txt (story 12.1, AD-39) over `texting_robots`, whose
//! gaps are closed here (docs/crate-notes/texting_robots.md): whatever
//! cannot be read for certain disallows the host, never allows it.

use std::time::Duration;

use texting_robots::Robot;

/// The name a robots.txt group is matched by.
pub const AGENT: &str = "AgenticManager";
/// How much of a robots.txt is read (RFC 9309, 2.5).
pub const MAX_BYTES: usize = 500 * 1024;
/// How much the rules that end in `$` may cost: each is compiled to a
/// regular expression and kept. One costs 1, and 1 more for each `*` and
/// each 64 bytes.
const MAX_PATTERNS: usize = 1_000;
/// A delay longer than this is this.
const LONGEST_DELAY: Duration = Duration::from_secs(24 * 3600);

/// What a host's robots.txt allows this product.
pub struct Robots {
    rules: Rules,
    delay: Duration,
}

enum Rules {
    AllowAll,
    DisallowAll(String),
    File(Robot),
}

impl Robots {
    /// No robots.txt (a 4xx answer): everything is allowed.
    pub fn allow_all() -> Robots {
        Robots {
            rules: Rules::AllowAll,
            delay: Duration::ZERO,
        }
    }

    /// Nothing is allowed; `why` completes "robots.txt ...".
    pub fn disallow_all(why: impl Into<String>) -> Robots {
        Robots {
            rules: Rules::DisallowAll(why.into()),
            delay: Duration::ZERO,
        }
    }

    /// Reads a robots.txt body.
    pub fn read(body: &[u8]) -> Robots {
        // What the crate ends a line at; it reads a NUL as a line feed.
        let ends_line = |b: &u8| matches!(*b, b'\n' | b'\r' | 0);
        let body = if body.len() > MAX_BYTES {
            // The cut is at a line end: part of a rule is another rule.
            match body[..MAX_BYTES].iter().rposition(ends_line) {
                Some(end) => &body[..=end],
                None => return Robots::disallow_all("is one line longer than 500 KiB"),
            }
        } else {
            body
        };
        let body = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
        let mut file = String::with_capacity(body.len());
        let mut patterns = 0;
        for line in body.split(ends_line) {
            let line = line.split(|b| *b == b'#').next().unwrap_or_default();
            // The crate drops such a rule without a word.
            let Ok(line) = std::str::from_utf8(line) else {
                return Robots::disallow_all("has a rule that is not UTF-8 text");
            };
            let line = plain_line(line);
            if line.ends_with('$') {
                patterns += 1 + line.matches('*').count() + line.len() / 64;
            }
            file.push_str(&line);
            file.push('\n');
        }
        if patterns > MAX_PATTERNS {
            return Robots::disallow_all(format!(
                "has more rules with a `$` than are read ({MAX_PATTERNS}, less when they are long or hold a `*`)"
            ));
        }
        match Robot::new(AGENT, file.as_bytes()) {
            Ok(robot) => Robots {
                delay: clamped(robot.delay),
                rules: Rules::File(robot),
            },
            Err(_) => Robots::disallow_all("has a rule that cannot be read"),
        }
    }

    pub fn allowed(&self, url: &str) -> bool {
        match &self.rules {
            Rules::AllowAll => true,
            Rules::DisallowAll(_) => false,
            // The path and query alone: the crate would parse a whole
            // address again, and find dots in it that were not there.
            Rules::File(robot) => url::Url::parse(url).is_ok_and(|url| {
                let path = &url[url::Position::BeforePath..url::Position::AfterQuery];
                robot.allowed(&spelled_once(path, true))
            }),
        }
    }

    /// Its `Crawl-delay` (zero without one), at most a day.
    pub fn delay(&self) -> Duration {
        self.delay
    }

    /// Why the whole host is disallowed, when it is for a cause other than
    /// its rules; it completes "robots.txt ...".
    pub fn refusal(&self) -> Option<&str> {
        match &self.rules {
            Rules::DisallowAll(why) => Some(why),
            _ => None,
        }
    }
}

/// What follows one of `names` and its `:` or space, as the crate reads a
/// line; any other line is no directive to it.
fn value_of<'l>(line: &'l str, names: &[&str]) -> Option<&'l str> {
    let space = [' ', '\t'];
    names.iter().find_map(|name| {
        let (start, rest) = line.split_at_checked(name.len())?;
        let value = rest.trim_start_matches(space).strip_prefix(':');
        (start.eq_ignore_ascii_case(name) && (value.is_some() || rest.starts_with(space)))
            .then(|| value.unwrap_or(rest).trim())
    })
}

/// A line, without its comment, as the crate must be given it.
fn plain_line(line: &str) -> String {
    let line = line.trim_start_matches([' ', '\t']);
    if let Some(agent) = value_of(line, &["user-agent", "user agent", "useragent"]) {
        // Only the name counts, not a version after it (RFC 9309, 2.2.1).
        let other = |c: char| !(c.is_ascii_alphabetic() || c == '-' || c == '_');
        let name = agent.split(other).next().unwrap_or_default();
        let name = if name.is_empty() { agent } else { name };
        return format!("User-agent: {name}");
    }
    // As the crate spells it.
    let disallow = [
        "disallow",
        "dissallow",
        "dissalow",
        "disalow",
        "diasllow",
        "disallaw",
    ];
    match (value_of(line, &disallow), value_of(line, &["allow"])) {
        // The crate reads it as `Allow: /`, which wins over `Disallow: /`;
        // this loses to every rule.
        (Some(""), _) => "Allow:".into(),
        (Some(rule), _) => format!("Disallow: {}", spelled_once(rule, false)),
        (_, Some(rule)) => format!("Allow: {}", spelled_once(rule, false)),
        _ => line.into(),
    }
}

/// The one spelling that rules and addresses are compared in (RFC 9309,
/// 2.2.2): `%70` is `p`, `%2f` is `%2F`, and a character that only one of
/// the two address parsers encodes is encoded. A `%` that encodes nothing
/// stays. In an address `*` and `$` are themselves, `%2A` and `%24` in a
/// rule; so is a `$` before the end of a rule.
fn spelled_once(text: &str, address: bool) -> String {
    let bytes = text.as_bytes();
    let hex = |at: usize| {
        let digit = char::from(*bytes.get(at)?).to_digit(16)?;
        u8::try_from(digit).ok()
    };
    let mut out = String::with_capacity(text.len());
    let mut skip = 0;
    for (at, c) in text.char_indices() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        let encoded = match (c, hex(at + 1), hex(at + 2)) {
            ('%', Some(high), Some(low)) => {
                skip = 2;
                let byte = high * 16 + low;
                if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                    out.push(char::from(byte));
                    continue;
                }
                byte
            }
            ('{' | '}' | '|' | '\\' | '^' | '`' | '\'' | '"' | '<' | '>', ..) => c as u8,
            ('*', ..) if address => b'*',
            ('$', ..) if address || at + 1 < text.len() => b'$',
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push_str(&format!("%{encoded:02X}"));
    }
    out
}

/// `inf` and huge numbers parse as a delay, and `Duration::from_secs_f32`
/// panics on them.
fn clamped(delay: Option<f32>) -> Duration {
    match delay {
        Some(d) if d >= LONGEST_DELAY.as_secs_f32() => LONGEST_DELAY,
        Some(d) if d > 0.0 => Duration::from_secs_f32(d),
        _ => Duration::ZERO,
    }
}
