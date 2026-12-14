//! Story 4.32 (4.7b; AD-39, AD-30, AD-31, AD-10, AD-43): the Source records
//! a step reads at its attempt's start.
//!
//! A step whose plan names Sources (`StepPlan::source_inputs`) reads, at a
//! fresh attempt, every record of each Source after the step's cursor (the
//! last record a succeeded attempt of the step read; the store moves it in
//! the step's commit), and at a resumed attempt the records it journaled.
//! Each record is a `record` input labelled
//! `source:<source id>/<file name>@<sha256>` and fenced untrusted data
//! (never an `Instruction`): a text record's fence holds its file name,
//! sha256, any notice and its text. A file record the step's model reads
//! natively is the file itself as a native file part under the record's
//! label, then a fence labelled `about:<label>` with its file name, sha256,
//! media type and any notice; one it does not read is that fence alone,
//! under the record's label, ending in the worded refusal (zero bytes of
//! the file are sent). Reading any record taints the attempt.
//!
//! "Leaves this Mac" is decided from the plan's prices, which am-app sets
//! from each Account's pinned endpoint (only a loopback or reserved local
//! Account is local), never from a provider's name. Until the two-step
//! folder confirmation exists (epic 4 story 17), a step that has records
//! to read and whose model or any fallback is not local does not start:
//! its Failure names the Sources, the count and each record's sha256
//! prefix (never a file name, which is untrusted), and nothing is sent.

use am_domain::{FilePart, Part, Taint, UntrustedData, record_label};
use am_store::{Reader, SourceRecordRow, StepInput, StoreError};

use crate::run::{SourceInputs, StepPlan};

/// The largest file a step attaches from a record copy (32 MiB); a larger
/// one gets the worded refusal.
pub const RECORD_FILE_MAX: u64 = 32 * 1024 * 1024;

/// One record's parts and its `record` input.
pub(crate) struct RecordRead {
    pub(crate) input: StepInput,
    pub(crate) parts: Vec<Part>,
}

/// The records `step` reads at this attempt, or the words why it must not
/// start. `journaled`: a resumed attempt's inputs (it reads what it read).
pub(crate) fn read(
    reader: &Reader,
    workflow: &str,
    step: &StepPlan,
    sources: &SourceInputs,
    journaled: Option<&[StepInput]>,
) -> Result<Result<Vec<RecordRead>, String>, StoreError> {
    let records = match journaled {
        Some(inputs) => {
            let mut out = Vec::new();
            for input in inputs.iter().filter(|i| i.kind == "record") {
                match reader.record_named(&input.label)? {
                    Some(r) => out.push(r),
                    None => {
                        return Ok(Err(
                            "a record it read before it was interrupted is no longer in the store"
                                .into(),
                        ));
                    }
                }
            }
            out
        }
        None => {
            let mut out = Vec::new();
            for source in &sources.sources {
                let after = reader.source_cursor(workflow, &step.key, source)?;
                out.extend(reader.records_after(source, after)?);
            }
            out
        }
    };
    if records.is_empty() {
        return Ok(Ok(Vec::new()));
    }
    if let Some(why) = leaves_this_mac(step, &records) {
        return Ok(Err(why));
    }
    Ok(Ok(records
        .iter()
        .map(|r| record_parts(step, sources, r))
        .collect()))
}

/// The words of the refusal when a record could reach a model off this Mac.
fn leaves_this_mac(step: &StepPlan, records: &[SourceRecordRow]) -> Option<String> {
    let own_local = step.price.as_ref().is_some_and(|p| p.local);
    let fallbacks_local = step.fallbacks.iter().all(|f| f.price.local);
    if own_local && fallbacks_local {
        return None;
    }
    let mut sources: Vec<&str> = records.iter().map(|r| r.source_id.as_str()).collect();
    sources.sort_unstable();
    sources.dedup();
    let hashes: Vec<String> = records
        .iter()
        .map(|r| format!("{}…", &r.sha256[..12]))
        .collect();
    let named: Vec<String> = sources.iter().map(|s| format!("`{s}`")).collect();
    Some(format!(
        "it reads {} record{} of Source {} (sha256 {}), and its model or a fallback runs on a cloud Account; a dropped file reaches a cloud model only after the two-step folder confirmation, which this version does not have yet, so 0 bytes of any record were sent. Run the step on a model on this Mac",
        records.len(),
        if records.len() == 1 { "" } else { "s" },
        named.join(", "),
        hashes.join(", ")
    ))
}

/// The fenced parts of one record, and its `record` input.
fn record_parts(step: &StepPlan, sources: &SourceInputs, r: &SourceRecordRow) -> RecordRead {
    let label = record_label(&r.source_id, &r.file_name, &r.sha256);
    let mut head = format!(
        "Source: {}\nfile: {}\nsha256: {}\nmedia type: {}\nsize: {} bytes\n",
        r.source_id, r.file_name, r.sha256, r.media_type, r.size
    );
    if let Some(n) = &r.notice {
        head.push_str(&format!("notice: {n}\n"));
    }
    let mut parts = Vec::new();
    match r.kind.as_str() {
        "text" => {
            let text = r
                .text
                .as_ref()
                .and_then(|t| match t.content() {
                    am_domain::UntrustedContent::Text(t) => Some(t.clone()),
                    am_domain::UntrustedContent::File(_) => None,
                })
                .unwrap_or_default();
            head.push('\n');
            head.push_str(&text);
            parts.push(Part::Untrusted(UntrustedData::text(label.clone(), head)));
        }
        _ => match attach(step, sources, r, &label) {
            Ok(file) => {
                // The file part carries the record's label; its description
                // its own (`about:`), as a slot holds one part per label.
                head.push_str("The file itself follows as a file part.");
                parts.push(Part::Untrusted(file));
                parts.push(Part::Untrusted(UntrustedData::text(
                    format!("{}{label}", am_store::ABOUT_PREFIX),
                    head,
                )));
            }
            Err(why) => {
                head.push_str(&format!(
                    "The file was not sent: {why}; 0 bytes of it were sent."
                ));
                parts.push(Part::Untrusted(UntrustedData::text(label.clone(), head)));
            }
        },
    }
    RecordRead {
        input: StepInput {
            kind: "record".into(),
            from_step_run: None,
            from_item: None,
            from_row: None,
            label,
            taint: Taint::Tainted,
        },
        parts,
    }
}

/// The record's copy as a native file part, when the step's model reads
/// its type (the provider's own check, as for any file part); otherwise
/// the words why not.
fn attach(
    step: &StepPlan,
    sources: &SourceInputs,
    r: &SourceRecordRow,
    label: &str,
) -> Result<UntrustedData, String> {
    if r.size > RECORD_FILE_MAX {
        return Err(format!(
            "it is {} bytes, over the {RECORD_FILE_MAX}-byte limit a step attaches",
            r.size
        ));
    }
    // The model's own check, on the part's type alone (no bytes read yet).
    let probe = |bytes: Vec<u8>| {
        UntrustedData::file(
            label.to_string(),
            FilePart {
                name: r.file_name.clone(),
                media_type: r.media_type.clone(),
                bytes,
            },
        )
    };
    let request = |data: UntrustedData| crate::run::file_probe(&step.model, data);
    let unread = |_| {
        format!(
            "the step's model does not read {} files natively",
            r.media_type
        )
    };
    step.provider
        .check_file_parts(&request(probe(Vec::new())))
        .map_err(unread)?;
    let bytes = sources
        .files
        .read_copy(&r.source_id, &r.sha256, RECORD_FILE_MAX)
        .map_err(|e| format!("its copy could not be read ({e})"))?;
    let data = probe(bytes);
    step.provider
        .check_file_parts(&request(data.clone()))
        .map_err(|_| "the step's model does not take a file of this size".to_string())?;
    Ok(data)
}
