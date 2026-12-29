//! robots.txt as the Fetcher reads it (story 12.1, AD-39): the agent name,
//! and the four things texting_robots does that a caller must handle
//! (docs/crate-notes/texting_robots.md). Written before `robots.rs`.
#![forbid(unsafe_code)]

use std::time::Duration;

use am_connectors::robots::{MAX_BYTES, Robots};

const PAGE: &str = "https://docs.example.org/private/page";
const OTHER: &str = "https://docs.example.org/open";

#[test]
fn the_group_that_names_the_product_wins_over_the_star() {
    let robots = Robots::read(
        b"User-agent: *\nDisallow: /open\n\nUser-agent: AgenticManager\nDisallow: /private\n",
    );
    assert!(!robots.allowed(PAGE));
    assert!(robots.allowed(OTHER));
    let star = Robots::read(b"User-agent: *\nDisallow: /private\n");
    assert!(!star.allowed(PAGE));
    assert!(star.allowed(OTHER));
    let nobody = Robots::read(b"User-agent: SomeoneElse\nDisallow: /\n");
    assert!(nobody.allowed(PAGE));
    assert!(Robots::read(b"").allowed(PAGE));
}

/// The crate drops such a rule without a word, which would allow the page.
#[test]
fn a_rule_that_is_not_utf_8_disallows_the_host() {
    let robots = Robots::read(b"User-agent: *\nDisallow: /priv\xE9\n");
    assert!(!robots.allowed(PAGE));
    assert!(!robots.allowed(OTHER));
    assert!(robots.refusal().unwrap().contains("UTF-8"));
    // A comment changes nothing.
    let comment = Robots::read(b"# caf\xE9\nUser-agent: *\nDisallow: /private # d\xE9j\xE0\n");
    assert!(!comment.allowed(PAGE));
    assert!(comment.allowed(OTHER));
}

/// The crate reads a NUL as a line end, so the checks before it do too.
#[test]
fn a_nul_ends_a_line_in_the_checks_as_in_the_crate() {
    let hidden = Robots::read(b"User-agent: *\n# note\0Disallow: /priv\xE9\n");
    assert!(hidden.refusal().unwrap().contains("UTF-8"));
    let mut many = b"User-agent: *".to_vec();
    many.extend(b"\0Disallow: /*a$".repeat(1_001));
    assert!(Robots::read(&many).refusal().unwrap().contains("1000"));
}

#[test]
fn too_many_patterns_disallow_the_host() {
    let with = |n: usize| {
        let mut text = b"User-agent: *\n".to_vec();
        text.extend(b"Disallow: /x$\n".repeat(n));
        Robots::read(&text)
    };
    assert!(with(1_000).refusal().is_none());
    assert!(with(1_001).refusal().unwrap().contains("1000"));
}

/// A `$` rule is compiled, and each `*` in one costs far more than a letter.
#[test]
fn costly_patterns_disallow_the_host() {
    let mut text = b"User-agent: *\n".to_vec();
    text.extend(
        format!("Disallow: /{}$\n", "*a".repeat(60))
            .repeat(500)
            .bytes(),
    );
    assert!(text.len() < MAX_BYTES);
    assert!(Robots::read(&text).refusal().unwrap().contains("`$`"));
    let usual = "Disallow: /*.pdf$\n".repeat(500);
    let usual = Robots::read(format!("User-agent: *\n{usual}").as_bytes());
    assert!(!usual.allowed("https://docs.example.org/a/b.pdf"));
}

/// A rule and an address say the same character in different spellings: the
/// address parser encodes some, and a rule writes a real `*` or `$` encoded
/// (RFC 9309, 2.2.3).
#[test]
fn every_spelling_of_an_address_meets_its_rule() {
    for (rule, address) in [
        ("/{internal}/", "/{internal}/x"),
        ("/{internal}/", "/%7binternal%7d/x"),
        ("/a^b", "/a^b"),
        ("/a|b", "/a%7Cb"),
        ("/a`b", "/a`b"),
        ("/s?q='x'", "/s?q='x'"),
        ("/s?q=\"x\"", "/s?q=%22x%22"),
        ("/file-%2A.html", "/file-*.html"),
        ("/cost-%24", "/cost-$"),
        ("/cost$list", "/cost$list"),
        ("/caf\u{e9}", "/caf%c3%a9"),
        ("/a b", "/a b"),
    ] {
        let robots = Robots::read(format!("User-agent: *\nDisallow: {rule}\n").as_bytes());
        let url = url::Url::parse(&format!("https://docs.example.org{address}")).unwrap();
        assert!(!robots.allowed(url.as_str()), "{rule} and {address}");
        assert!(robots.allowed(OTHER), "{rule}");
    }
    let ends = Robots::read(b"User-agent: *\nDisallow: /*.pdf$ # files\n");
    assert!(!ends.allowed("https://docs.example.org/x.pdf"));
    assert!(ends.allowed("https://docs.example.org/x.pdf.html"));
}

/// What is checked is what is asked for: no dot is made and then resolved.
#[test]
fn a_twice_encoded_dot_stays_where_it_is() {
    let robots = Robots::read(b"User-agent: *\nDisallow: /private/\n");
    assert!(!robots.allowed("https://docs.example.org/private/%2%65%2%65/open"));
}

/// The crate reads `Disallow:` as `Allow: /`, which would win over a rule.
#[test]
fn an_empty_disallow_allows_nothing_that_a_rule_closes() {
    for text in [
        "User-agent: *\nDisallow:\nDisallow: /\n",
        "User-agent: *\nDissallow : # none\nDisallow: /\n",
    ] {
        assert!(!Robots::read(text.as_bytes()).allowed(PAGE), "{text}");
    }
    // It still ends the list of agents before it.
    let robots = Robots::read(b"User-agent: *\nDisallow:\nUser-agent: Other\nDisallow: /\n");
    assert!(robots.allowed(PAGE));
}

/// A line the crate passes over stays one: made a directive, it could end
/// the group or allow what a rule closes.
#[test]
fn a_line_that_is_no_directive_does_not_become_one() {
    for line in [
        "User-agent",
        "%55ser-agent: x",
        "%44isallow:",
        "%41llow: /",
        "\u{a0}Allow: /",
        "Allow\u{a0}: /",
    ] {
        let text = format!("User-agent: *\nDisallow: /a\n{line}\nDisallow: /private\n");
        assert!(!Robots::read(text.as_bytes()).allowed(PAGE), "{line}");
        let text = format!("User-agent: *\n{line}\nDisallow: /\n");
        assert!(!Robots::read(text.as_bytes()).allowed(PAGE), "{line}");
    }
}

/// A site may name the product with the version it sends.
#[test]
fn a_group_may_name_the_product_with_its_version() {
    for name in ["AgenticManager/0.1", "agenticmanager/*", "AgenticManager 1"] {
        let robots = Robots::read(format!("User-agent: {name}\nDisallow: /\n").as_bytes());
        assert!(!robots.allowed(PAGE), "{name}");
    }
    let other = Robots::read(b"User-agent: AgenticManager-Extra\nDisallow: /\n");
    assert!(other.allowed(PAGE));
}

/// The mark counts towards the limit, or a cut file would look whole.
#[test]
fn a_cut_file_with_a_byte_order_mark_loses_its_last_line() {
    let mut text = b"\xEF\xBB\xBFUser-agent: *\nDisallow: /private\n".to_vec();
    let tail = b"\nDisallow: /o";
    text.resize(MAX_BYTES + 2 - tail.len(), b'#');
    text.extend_from_slice(tail);
    let robots = Robots::read(&text);
    assert!(!robots.allowed(PAGE));
    assert!(robots.allowed(OTHER), "part of a rule is not a rule");
}

/// `%70` is `p` (RFC 9309, 2.2.2).
#[test]
fn an_encoded_letter_does_not_pass_a_rule() {
    let robots = Robots::read(b"User-agent: *\nDisallow: /private\n");
    assert!(!robots.allowed("https://docs.example.org/%70rivate/page"));
    assert!(robots.allowed("https://docs.example.org/%6Fpen"));
    let encoded = Robots::read(b"User-agent: *\nDisallow: /a%2Fb\n");
    assert!(!encoded.allowed("https://docs.example.org/a%2Fb"));
    assert!(encoded.allowed("https://docs.example.org/a/b"));
}

/// A UTF-8 byte-order mark is not part of the first line.
#[test]
fn a_byte_order_mark_is_passed_over() {
    let robots = Robots::read(b"\xEF\xBB\xBFUser-agent: *\nDisallow: /private\n");
    assert!(!robots.allowed(PAGE));
    assert!(robots.allowed(OTHER));
}

#[test]
fn a_file_the_parser_fails_on_disallows_the_host() {
    let mut text = b"User-agent: *\nDisallow: /".to_vec();
    text.extend(std::iter::repeat_n(b'a', 200_000));
    text.extend_from_slice(b"*b$\n");
    let robots = Robots::read(&text);
    assert!(!robots.allowed(OTHER));
    assert!(robots.refusal().is_some());
}

#[test]
fn a_file_past_the_limit_is_cut_at_a_line_end() {
    let mut text = b"User-agent: *\nDisallow: /private\n".to_vec();
    while text.len() < MAX_BYTES - 40 {
        text.extend_from_slice(b"# padding padding padding\n");
    }
    // This rule stands across the limit: a part of it must not become a
    // shorter, wider rule.
    text.extend_from_slice(b"Disallow: /open/only/this/deep/folder/is/closed/to/us\n");
    assert!(text.len() > MAX_BYTES);
    let robots = Robots::read(&text);
    assert!(!robots.allowed(PAGE), "the rules before the cut apply");
    assert!(robots.allowed("https://docs.example.org/open/other"));

    let one_line = vec![b'a'; MAX_BYTES + 10];
    assert!(!Robots::read(&one_line).allowed(OTHER));
}

#[test]
fn a_crawl_delay_is_clamped() {
    let delay =
        |d: &str| Robots::read(format!("User-agent: *\nCrawl-delay: {d}\n").as_bytes()).delay();
    assert_eq!(delay("2.5"), Duration::from_millis(2500));
    assert_eq!(delay("0"), Duration::ZERO);
    for wild in ["inf", "1e30", "99999999999999999999"] {
        assert_eq!(delay(wild), Duration::from_secs(24 * 3600), "{wild}");
    }
    for nonsense in ["NaN", "-5", "soon"] {
        assert_eq!(delay(nonsense), Duration::ZERO, "{nonsense}");
    }
}
