//! A new project's `company.yaml` (story 5.16; AD-15, AD-16, AD-32): the
//! first-run wizard's three answers and the project's id, in canonical
//! form, and nothing that grants anything: no team, no default model, no
//! budget. The app makes these bytes nowhere else, and they reach the
//! project only through [`crate::ConfigWriter::create`].

use am_domain::ProjectId;
use serde_json::json;

use crate::canon::{self, FileKind};

/// What a new company file holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCompany {
    pub project_id: ProjectId,
    pub name: String,
    /// An IANA time zone name.
    pub timezone: String,
    /// A three-letter ISO 4217 code, in capitals.
    pub currency: String,
}

/// A character that would break the name's line.
fn breaks_the_line(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// `company`'s file, in canonical form; the name loses the white space
/// around it. The error says, in words for the owner, which answer cannot
/// be used.
pub fn new_company(company: &NewCompany) -> Result<Vec<u8>, String> {
    let name = company.name.trim();
    if name.is_empty() {
        return Err("Give the company a name.".into());
    }
    if name.contains(breaks_the_line) {
        return Err(
            "The company name must be one line of text, without control characters.".into(),
        );
    }
    if jiff::tz::TimeZone::get(&company.timezone).is_err() {
        return Err(format!(
            "'{}' is not a known timezone. Use a name such as Europe/Berlin or UTC.",
            company.timezone
        ));
    }
    let currency = &company.currency;
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(format!(
            "'{currency}' is not a currency code. Use the three capital letters, such as EUR or USD."
        ));
    }
    let tree = canon::node_of(&json!({
        "schema_version": crate::checks::SCHEMA_VERSION,
        "project_id": company.project_id.to_string(),
        "name": name,
        "timezone": company.timezone,
        "currency": currency,
    }))?;
    let text = canon::emit(&canon::Doc {
        kind: FileKind::Company,
        tree,
        body: None,
    })
    .map_err(|why| format!("That company name cannot be saved: {why}."))?;
    // As the writer will write it, so the file is byte for byte this.
    crate::canonical_bytes("company.yaml", text.as_bytes())
        .map_err(|why| format!("That company name cannot be saved: {why}."))
}
