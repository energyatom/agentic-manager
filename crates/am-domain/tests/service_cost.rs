//! Story 12.25 (AD-9, AD-39): what a paid service's call costs, and the
//! units read from what the service said it used, which is untrusted.

use am_domain::money::{Money, MoneyError, Rate, ServicePrice, reported_units, service_cost};

fn price(micro_usd_per_unit: i64) -> ServicePrice {
    ServicePrice {
        micro_usd_per_unit,
        local: false,
    }
}

fn eur(per_usd: i64) -> Rate {
    Rate {
        currency: "EUR".into(),
        company_micro_per_usd: Some(per_usd),
        snapshot: "a".repeat(64),
        prices_updated: None,
    }
}

#[test]
fn usd_is_exact_and_the_company_amount_is_rounded_up() {
    let cost = |micro, per_usd, units| service_cost(&price(micro), &eur(per_usd), units).unwrap();
    let money = |usd_micro, company_micro| Money {
        usd_micro,
        company_micro,
    };
    assert_eq!(cost(1_000, 920_000, 5), money(5_000, 4_600));
    // 3 x 0.92 = 2.76 micro-units.
    assert_eq!(cost(1, 920_000, 3), money(3, 3));
    assert_eq!(cost(1, 1, 1), money(1, 1));
    assert_eq!(cost(1_000, 920_000, 0), money(0, 0));
    assert_eq!(cost(0, 920_000, 9), money(0, 0));
}

#[test]
fn terms_that_cannot_price_are_refused() {
    assert!(matches!(
        service_cost(&price(-1), &eur(920_000), 1),
        Err(MoneyError::InvalidTerms { .. })
    ));
    for rate in [0, -1] {
        assert!(matches!(
            service_cost(&price(1), &eur(rate), 1),
            Err(MoneyError::InvalidTerms { .. })
        ));
    }
    assert_eq!(
        service_cost(&price(1), &Rate::none("EUR"), 1),
        Err(MoneyError::NoRate)
    );
}

#[test]
fn an_amount_that_does_not_fit_is_refused_never_wrapped() {
    for (micro, per_usd, units) in [
        (i64::MAX, 1_000_000, 2),
        (1, 1_000_000, u64::MAX),
        (i64::MAX, i64::MAX, u64::MAX),
        // The USD amount fits, the company amount does not.
        (i64::MAX, 2_000_000, 1),
    ] {
        assert_eq!(
            service_cost(&price(micro), &eur(per_usd), units),
            Err(MoneyError::Overflow),
            "{micro} {per_usd} {units}"
        );
    }
}

#[test]
fn a_service_on_this_mac_costs_nothing_whatever_its_terms() {
    let local = ServicePrice {
        micro_usd_per_unit: i64::MAX,
        local: true,
    };
    let zero = Money {
        usd_micro: 0,
        company_micro: 0,
    };
    assert_eq!(service_cost(&local, &Rate::none("EUR"), u64::MAX), Ok(zero));
}

#[test]
fn a_report_is_a_whole_number_of_units_or_nothing() {
    for (said, units) in [
        ("0", Some(0)),
        ("7", Some(7)),
        (" 7 ", Some(7)),
        ("007", Some(7)),
        ("7.0", Some(7)),
        // A part of a unit counts whole.
        ("7.0001", Some(8)),
        ("0.2", Some(1)),
        ("9223372036854775807", Some(i64::MAX as u64)),
        ("9223372036854775807.5", None),
        ("9223372036854775808", None),
        ("99999999999999999999999999999999999999999999", None),
        ("-1", None),
        ("-0.5", None),
        ("+3", None),
        ("1e3", None),
        ("", None),
        (".", None),
        (".5", None),
        ("5.", None),
        ("1.2.3", None),
        ("1,000", None),
        ("0x10", None),
        ("NaN", None),
        ("\u{0663}", None),
        ("3 credits", None),
    ] {
        assert_eq!(reported_units(said), units, "{said:?}");
    }
}
