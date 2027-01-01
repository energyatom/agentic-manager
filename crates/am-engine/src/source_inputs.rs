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
//!
//! Review round 1: so does any attempt, and any AI review, whose inputs
//! trace back through the journal to a `record` edge ([`made_from_records`],
//! `Reader::records_upstream`, computed on read); until story 4.9 such an
//! attempt keeps only the tools that keep a record on this Mac and in the
//! journal ([`tool_withheld`] words a refused call). A later attempt of the
//! step in the same run (a loop-back's, a person's Return's) reads the
//! records its first started attempt read.

use std::sync::Arc;

use am_domain::money::CallPrice;
use am_domain::{FilePart, LlmProvider, Part, Taint, UntrustedData, record_label};
use am_store::{Reader, SourceRecordRow, StepInput, StoreError, TraceSeeds};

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
    at: (&str, &str),
    step: &StepPlan,
    sources: &SourceInputs,
    journaled: Option<&[StepInput]>,
) -> Result<Result<Vec<RecordRead>, String>, StoreError> {
    let (workflow, run_id) = at;
    // Review round 1, item 2: a later attempt of the step in this run (a
    // loop-back's, a person's Return's) reads what its first started
    // attempt read, never newer records.
    let named = match journaled {
        Some(inputs) => Some(
            inputs
                .iter()
                .filter(|i| i.kind == "record")
                .map(|i| i.label.clone())
                .collect::<Vec<_>>(),
        ),
        None => reader.records_of_first_attempt(run_id, &step.key)?,
    };
    let records = match named {
        Some(labels) => {
            let mut out = Vec::new();
            for label in &labels {
                match reader.record_named(label)? {
                    Some(r) => out.push(r),
                    None => {
                        return Ok(Err(
                            "a record an earlier attempt of the step read is no longer in the store"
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
            // Story 5.9 (DR-361): the oldest of them over every Source, so
            // a busy Source never starves another; the cursors stop at the
            // last one read, and the next run goes on from there.
            if let Some(max) = sources.max_records.map(|m| m as usize)
                && out.len() > max
            {
                let mut seqs: Vec<i64> = out.iter().map(|r| r.seq).collect();
                seqs.sort_unstable();
                seqs.truncate(max);
                out.retain(|r| seqs.binary_search(&r.seq).is_ok());
            }
            out
        }
    };
    if records.is_empty() {
        return Ok(Ok(Vec::new()));
    }
    if !on_this_mac(step) {
        let held: Vec<(String, String)> = records
            .iter()
            .map(|r| (r.source_id.clone(), r.sha256.clone()))
            .collect();
        return Ok(Err(cloud_refusal(&held, false)));
    }
    Ok(Ok(records
        .iter()
        .map(|r| record_parts(step, sources, r))
        .collect()))
}

/// Whether the step's model and every fallback run on this Mac (decided
/// from the plan's prices, which am-app sets from each Account's pinned
/// endpoint). Review round 2 (finding 6): a local server's cloud model
/// (`am_domain::net::forwards_off_this_mac`) does not, whatever its price;
/// nor does a model its provider reports as running elsewhere (DR-359 (4):
/// Ollama's `/api/show`, or a report that could not be read), nor a keyless
/// loopback Account's server, which am-app reports off this Mac (PR 211
/// review round 1, item 2).
pub(crate) fn on_this_mac(step: &StepPlan) -> bool {
    step.price
        .as_ref()
        .is_some_and(|p| runs_here(p, &step.model, &step.provider))
        && step
            .fallbacks
            .iter()
            .all(|f| runs_here(&f.price, &f.model, &f.provider))
}

/// One model's part of [`on_this_mac`]; story 12.38 (AD-9): also what a call
/// needs to go on above a cap.
pub(crate) fn runs_here(price: &CallPrice, model: &str, provider: &Arc<dyn LlmProvider>) -> bool {
    price.local
        && !am_domain::net::forwards_off_this_mac(model)
        && !provider.reports_off_this_mac(model)
}

/// Review round 1, item 1 (until story 4.17): the words why `step` must
/// not start, when it runs off this Mac and anything in `seeds` comes from
/// a record; `None` otherwise.
pub(crate) fn made_from_records(
    reader: &Reader,
    step: &StepPlan,
    seeds: &TraceSeeds,
) -> Result<Option<String>, StoreError> {
    if on_this_mac(step) {
        return Ok(None);
    }
    let records = reader.records_upstream(seeds)?;
    Ok((!records.is_empty()).then(|| cloud_refusal(&records, true)))
}

/// Review round 1, item 5 (until story 4.9): the words of the refusal of
/// a call to `tool` (a config id the step's seat is granted) in an attempt
/// that holds or derives from a record.
pub(crate) fn tool_withheld(tool: &str) -> String {
    format!(
        "it asked for the tool `{tool}`, which is not given to a step that reads a dropped file or what was made from one until story 4.9: it could carry the file off this Mac or out of the journal"
    )
}

/// The most record hashes a refusal names.
const NAMED_MAX: usize = 5;

/// The words of the refusal when `records` (Source id, sha256), or what was
/// made from them (`made`), could reach a model off this Mac: the Sources,
/// the count and each record's sha256 prefix, never a file name.
fn cloud_refusal(records: &[(String, String)], made: bool) -> String {
    let mut sources: Vec<&str> = records.iter().map(|r| r.0.as_str()).collect();
    sources.sort_unstable();
    sources.dedup();
    let mut hashes: Vec<String> = records
        .iter()
        .take(NAMED_MAX)
        .map(|r| format!("{}…", &r.1[..12]))
        .collect();
    if records.len() > NAMED_MAX {
        hashes.push(format!("and {} more", records.len() - NAMED_MAX));
    }
    let named: Vec<String> = sources.iter().map(|s| format!("`{s}`")).collect();
    let (what, which) = if made {
        (
            "what was made from",
            "a dropped file, or anything made from one,",
        )
    } else {
        ("", "a dropped file")
    };
    format!(
        "it reads {what}{}{} record{} of Source {} (sha256 {}), and its model or a fallback runs off this Mac (a cloud Account, a local server's cloud model, a model Ollama reports as running elsewhere or whose model information could not be read, or a server on this Mac whose model the app cannot check); {which} reaches a cloud model only after the two-step folder confirmation, which this version does not have yet, so 0 bytes of any record were sent. Run the step on a model on this Mac",
        if made { " " } else { "" },
        records.len(),
        if records.len() == 1 { "" } else { "s" },
        named.join(", "),
        hashes.join(", ")
    )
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
