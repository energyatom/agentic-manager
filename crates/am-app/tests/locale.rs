//! Story 5.16 (AD-47): what the wizard fills in from this Mac. The currency
//! comes from the region of the system's locale identifier, never from the
//! language alone and never from a default: an unknown region gives none, so
//! the owner chooses. Matrix row LOCALE.
//!
//! The API pinned here (tester, 2026-12-26):
//!
//! ```text
//! am_app::locale::SystemLocale { identifier: Option<String>, timezone: Option<String> }
//! am_app::locale::system() -> SystemLocale
//! am_app::locale::currency_of(identifier: &str) -> Option<&'static str>
//! ```
//!
//! Written before the module exists.
#![forbid(unsafe_code)]

use am_app::locale::{SystemLocale, currency_of, system};

#[test]
fn the_region_gives_the_currency() {
    for (identifier, currency) in [
        ("de_DE", "EUR"),
        ("en_US", "USD"),
        ("en_IN", "INR"),
        ("en_GB", "GBP"),
        ("fr_CH", "CHF"),
        ("ja_JP", "JPY"),
        ("pt_BR", "BRL"),
        // The same region in another language is the same currency.
        ("en_DE", "EUR"),
    ] {
        assert_eq!(currency_of(identifier), Some(currency), "{identifier}");
    }
}

#[test]
fn a_script_a_hyphen_and_keywords_do_not_hide_the_region() {
    for (identifier, currency) in [
        ("de-DE", "EUR"),
        ("zh_Hans_CN", "CNY"),
        ("zh-Hant-TW", "TWD"),
        ("en_US@calendar=gregorian", "USD"),
        ("de_DE@rg=atzzzz;calendar=gregorian", "EUR"),
    ] {
        assert_eq!(currency_of(identifier), Some(currency), "{identifier}");
    }
}

/// The region chosen in System Settings (`rg`) wins over the tag's own, and
/// a chosen currency over both. A malformed one is as if it were not there;
/// one that names no known region gives none.
#[test]
fn a_chosen_region_wins_over_the_tags_own() {
    for (identifier, currency) in [
        ("en_US@rg=inzzzz", Some("INR")),
        ("en-US@calendar=gregorian;rg=INZZZZ", Some("INR")),
        ("en@rg=inzzzz", Some("INR")),
        ("en_US@rg=inzzzz;currency=EUR", Some("EUR")),
        ("en_US@currency=EUR;rg=inzzzz", Some("EUR")),
        ("en_US@rg=", Some("USD")),
        ("en_US@rg=in", Some("USD")),
        ("en_US@rg=1nzzzz", Some("USD")),
        ("en_US@rg=inzzzzz", Some("USD")),
        ("en_US@rg=in-zzz", Some("USD")),
        ("en_US@rg=éézz", Some("USD")),
        ("en_US@rg=zzzzzz", None),
    ] {
        assert_eq!(currency_of(identifier), currency, "{identifier}");
    }
}

/// The owner's own currency choice in System Settings wins over the region.
#[test]
fn a_chosen_currency_wins_over_the_region() {
    for identifier in [
        "en_DE@currency=USD",
        "en_DE@calendar=gregorian;currency=USD",
    ] {
        assert_eq!(currency_of(identifier), Some("USD"), "{identifier}");
    }
}

/// No region, or one that has no known currency, gives none: nothing is
/// guessed and nothing is a default.
#[test]
fn an_unknown_region_gives_no_currency() {
    for identifier in ["", "en", "en_ZZ", "en_001", "de_", "_", "C", "POSIX", "??"] {
        assert_eq!(currency_of(identifier), None, "{identifier:?}");
    }
}

/// This machine's own answer comes in time, its timezone is one that
/// company.yaml takes, and an identifier is macOS's alone.
#[test]
fn the_system_answers_in_time_with_a_known_timezone() {
    let started = std::time::Instant::now();
    let SystemLocale {
        identifier,
        timezone,
    } = system();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(15),
        "the tool's 10 s limit holds"
    );
    if let Some(zone) = &timezone {
        assert!(jiff::tz::TimeZone::get(zone).is_ok(), "{zone}");
    }
    if let Some(id) = &identifier {
        assert!(!id.trim().is_empty());
        assert_eq!(id.trim(), id, "no line end is kept");
    }
    if !cfg!(target_os = "macos") {
        assert_eq!(identifier, None);
    }
}
