//! What this Mac says about its owner's region (story 5.16; AD-47), for the
//! first-run wizard to fill in: the locale identifier and the time zone.
//!
//! - **macOS**: the identifier is `AppleLocale`, read with `/usr/bin/defaults
//!   read -g AppleLocale` by absolute path, waiting at most 10 s.
//! - Anywhere else there is no identifier (not supported on this platform
//!   yet).
//! - The time zone is the system's IANA name.
//!
//! [`currency_of`] gives a currency from the identifier's region, never from
//! the language and never from a default: what is not known stays unknown,
//! and the owner chooses.

/// This Mac's settings; `None` is one it does not say.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SystemLocale {
    /// Such as `de_DE` or `en_DE@currency=USD`.
    pub identifier: Option<String>,
    /// An IANA time zone name.
    pub timezone: Option<String>,
}

/// This Mac's settings now.
pub fn system() -> SystemLocale {
    SystemLocale {
        identifier: identifier(),
        timezone: timezone(),
    }
}

#[cfg(target_os = "macos")]
fn identifier() -> Option<String> {
    let out = crate::identity::run_tool(
        std::path::Path::new("/usr/bin/defaults"),
        &["read", "-g", "AppleLocale"],
        crate::identity::TOOL_LIMIT,
    )
    .ok()?;
    let id = out.trim();
    (!id.is_empty()).then(|| id.to_string())
}

#[cfg(not(target_os = "macos"))]
fn identifier() -> Option<String> {
    None
}

/// The system's zone when it has a name company.yaml takes.
fn timezone() -> Option<String> {
    let zone = jiff::tz::TimeZone::try_system().ok()?;
    let name = zone.iana_name()?;
    jiff::tz::TimeZone::get(name).ok()?;
    Some(name.to_string())
}

/// The codes of every currency a company can have here, in order.
pub fn currencies() -> impl Iterator<Item = &'static str> {
    CURRENCIES.iter().map(|(currency, _)| *currency)
}

/// Whether `code` is one of [`currencies`], written as they are.
pub fn is_known_currency(code: &str) -> bool {
    currencies().any(|c| c == code)
}

/// The region an `rg` keyword's value names, such as `in` in `inzzzz`: two
/// letters, then a subdivision of one to four letters or digits. `None` when
/// it is malformed.
fn chosen_region(value: &str) -> Option<&str> {
    let (region, subdivision) = value.split_at_checked(2)?;
    let well_formed = region.bytes().all(|b| b.is_ascii_alphabetic())
        && (1..=4).contains(&subdivision.len())
        && subdivision.bytes().all(|b| b.is_ascii_alphanumeric());
    well_formed.then_some(region)
}

/// The currency of the locale `identifier`: the one its owner chose
/// (`@currency=`), else that of the region they chose (`@rg=`), else that of
/// the tag's own region. `None` when it is not known.
pub fn currency_of(identifier: &str) -> Option<&'static str> {
    let (tag, keywords) = identifier.split_once('@').unwrap_or((identifier, ""));
    let keyword = |name: &str| {
        keywords
            .split(';')
            .filter_map(|k| k.split_once('='))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim())
    };
    if let Some(code) = keyword("currency") {
        return currencies().find(|c| c.eq_ignore_ascii_case(code));
    }
    // Language, an optional four-letter script, then the region.
    let mut parts = tag.split(['_', '-']).skip(1).peekable();
    let _ = parts.next_if(|p| p.len() == 4 && p.chars().all(|c| c.is_ascii_alphabetic()));
    let region = keyword("rg")
        .and_then(chosen_region)
        .or_else(|| parts.next())?
        .to_ascii_uppercase();
    CURRENCIES
        .iter()
        .find(|(_, regions)| regions.split(' ').any(|r| r == region))
        .map(|(currency, _)| *currency)
}

/// Each ISO 4217 currency with the ISO 3166 regions that use it.
const CURRENCIES: &[(&str, &str)] = &[
    ("AED", "AE"),
    ("AFN", "AF"),
    ("ALL", "AL"),
    ("AMD", "AM"),
    ("AOA", "AO"),
    ("ARS", "AR"),
    ("AUD", "AU CC CX HM KI NF NR TV"),
    ("AWG", "AW"),
    ("AZN", "AZ"),
    ("BAM", "BA"),
    ("BBD", "BB"),
    ("BDT", "BD"),
    ("BHD", "BH"),
    ("BIF", "BI"),
    ("BMD", "BM"),
    ("BND", "BN"),
    ("BOB", "BO"),
    ("BRL", "BR"),
    ("BSD", "BS"),
    ("BTN", "BT"),
    ("BWP", "BW"),
    ("BYN", "BY"),
    ("BZD", "BZ"),
    ("CAD", "CA"),
    ("CDF", "CD"),
    ("CHF", "CH LI"),
    ("CLP", "CL"),
    ("CNY", "CN"),
    ("COP", "CO"),
    ("CRC", "CR"),
    ("CUP", "CU"),
    ("CVE", "CV"),
    ("CZK", "CZ"),
    ("DJF", "DJ"),
    ("DKK", "DK FO GL"),
    ("DOP", "DO"),
    ("DZD", "DZ"),
    ("EGP", "EG"),
    ("ERN", "ER"),
    ("ETB", "ET"),
    (
        "EUR",
        "AD AT AX BE BG BL CY DE EE ES FI FR GF GP GR HR IE IT LT LU LV MC ME MF MQ MT NL PM PT RE SI SK SM TF VA XK YT",
    ),
    ("FJD", "FJ"),
    ("FKP", "FK"),
    ("GBP", "GB GG GS IM JE"),
    ("GEL", "GE"),
    ("GHS", "GH"),
    ("GIP", "GI"),
    ("GMD", "GM"),
    ("GNF", "GN"),
    ("GTQ", "GT"),
    ("GYD", "GY"),
    ("HKD", "HK"),
    ("HNL", "HN"),
    ("HTG", "HT"),
    ("HUF", "HU"),
    ("IDR", "ID"),
    ("ILS", "IL PS"),
    ("INR", "IN"),
    ("IQD", "IQ"),
    ("IRR", "IR"),
    ("ISK", "IS"),
    ("JMD", "JM"),
    ("JOD", "JO"),
    ("JPY", "JP"),
    ("KES", "KE"),
    ("KGS", "KG"),
    ("KHR", "KH"),
    ("KMF", "KM"),
    ("KPW", "KP"),
    ("KRW", "KR"),
    ("KWD", "KW"),
    ("KYD", "KY"),
    ("KZT", "KZ"),
    ("LAK", "LA"),
    ("LBP", "LB"),
    ("LKR", "LK"),
    ("LRD", "LR"),
    ("LSL", "LS"),
    ("LYD", "LY"),
    ("MAD", "EH MA"),
    ("MDL", "MD"),
    ("MGA", "MG"),
    ("MKD", "MK"),
    ("MMK", "MM"),
    ("MNT", "MN"),
    ("MOP", "MO"),
    ("MRU", "MR"),
    ("MUR", "MU"),
    ("MVR", "MV"),
    ("MWK", "MW"),
    ("MXN", "MX"),
    ("MYR", "MY"),
    ("MZN", "MZ"),
    ("NAD", "NA"),
    ("NGN", "NG"),
    ("NIO", "NI"),
    ("NOK", "BV NO SJ"),
    ("NPR", "NP"),
    ("NZD", "CK NU NZ PN TK"),
    ("OMR", "OM"),
    ("PAB", "PA"),
    ("PEN", "PE"),
    ("PGK", "PG"),
    ("PHP", "PH"),
    ("PKR", "PK"),
    ("PLN", "PL"),
    ("PYG", "PY"),
    ("QAR", "QA"),
    ("RON", "RO"),
    ("RSD", "RS"),
    ("RUB", "RU"),
    ("RWF", "RW"),
    ("SAR", "SA"),
    ("SBD", "SB"),
    ("SCR", "SC"),
    ("SDG", "SD"),
    ("SEK", "SE"),
    ("SGD", "SG"),
    ("SHP", "AC SH TA"),
    ("SLE", "SL"),
    ("SOS", "SO"),
    ("SRD", "SR"),
    ("SSP", "SS"),
    ("STN", "ST"),
    ("SYP", "SY"),
    ("SZL", "SZ"),
    ("THB", "TH"),
    ("TJS", "TJ"),
    ("TMT", "TM"),
    ("TND", "TN"),
    ("TOP", "TO"),
    ("TRY", "TR"),
    ("TTD", "TT"),
    ("TWD", "TW"),
    ("TZS", "TZ"),
    ("UAH", "UA"),
    ("UGX", "UG"),
    ("USD", "AS BQ EC FM GU IO MH MP PR PW SV TC TL UM US VG VI"),
    ("UYU", "UY"),
    ("UZS", "UZ"),
    ("VES", "VE"),
    ("VND", "VN"),
    ("VUV", "VU"),
    ("WST", "WS"),
    ("XAF", "CF CG CM GA GQ TD"),
    ("XCD", "AG AI DM GD KN LC MS VC"),
    ("XCG", "CW SX"),
    ("XOF", "BF BJ CI GW ML NE SN TG"),
    ("XPF", "NC PF WF"),
    ("YER", "YE"),
    ("ZAR", "ZA"),
    ("ZMW", "ZM"),
    ("ZWG", "ZW"),
];
