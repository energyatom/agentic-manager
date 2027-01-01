//! Story 12.49 (DR-635, DR-653): how many of the models' names a project
//! already stored are shaped as a key. Such a name is refused from now on,
//! and what was stored before stays (no row is rewritten or deleted), so the
//! start and `agentic status` say the number and what to do about the key.
//! Nothing here names a model, and it only reads.

use std::collections::{BTreeMap, BTreeSet};

use am_store::{Reader, Store, StoreError};

/// The line to say, or none when no stored name is shaped as a key. A name
/// counts once, however many rows and approved copies hold it.
pub(crate) fn line(reader: &Reader) -> Result<Option<String>, StoreError> {
    let mut found: BTreeSet<String> = reader.key_shaped_models()?;
    for (path, bytes) in reader.approved_file_copies()? {
        let copy = BTreeMap::from([(path, bytes)]);
        found.extend(am_config::key_models(&copy).into_iter().map(|k| k.sha256));
    }
    let (names, each) = match found.len() {
        0 => return Ok(None),
        1 => ("model name looks".to_string(), "it is"),
        _ => ("model names look".to_string(), "one is"),
    };
    Ok(Some(format!(
        "agentic: {} stored {names} like a key. If {each} a key, replace the key at its provider: what this project stored before is kept as it is",
        found.len()
    )))
}

/// Says the [`line`] at a start. A count that cannot be read is said too and
/// never keeps the app from starting.
pub fn announce(store: &Store, say: &mut dyn FnMut(&str)) {
    match store.reader().and_then(|reader| line(&reader)) {
        Ok(Some(line)) => say(&line),
        Ok(None) => {}
        Err(e) => say(&format!(
            "agentic: the stored model names could not be checked for keys: {e}"
        )),
    }
}
