//! The prompt-token count a reservation is priced from (story 3.7, AD-9;
//! owner Q2): UTF-8 bytes / 3, rounded up, over every system part, every
//! message part (call ids included, review M7) and each offered tool's
//! definition.
//!
//! The Stack has no tokenizer, so "counted" is this fixed rule. It
//! over-counts English (about four characters a token) and is close for
//! Devanagari and CJK, so it seldom under-reserves; a wrong guess moves
//! only the reservation, never the settled spend (settled from the
//! provider's usage). A file part counts by its bytes until epic 12's
//! per-type estimate (AD-31).

use am_domain::{ChatRequest, Instruction, Part, UntrustedContent, UntrustedData};

/// Bytes per counted token.
const BYTES_PER_TOKEN: u64 = 3;

/// The counted prompt tokens of `request`.
pub fn prompt_tokens(request: &ChatRequest) -> u64 {
    let messages = request.messages.iter().flat_map(|m| m.parts.iter());
    let text = text_bytes(&request.system, messages);
    let tools: usize = request
        .tools
        .iter()
        .map(|t| t.name.len() + t.description.len() + t.input_schema_json.len())
        .sum();
    ((text + tools) as u64).div_ceil(BYTES_PER_TOKEN)
}

/// Epic org-seats-ui story 7: [`prompt_tokens`] of a prompt no request is
/// built from (an estimate), with no tools.
pub(crate) fn parts_tokens(system: &[Instruction], user: &[Part]) -> u64 {
    (text_bytes(system, user.iter()) as u64).div_ceil(BYTES_PER_TOKEN)
}

fn text_bytes<'a>(system: &[Instruction], parts: impl Iterator<Item = &'a Part>) -> usize {
    let system: usize = system.iter().map(|i| i.text().len()).sum();
    system + parts.map(part_bytes).sum::<usize>()
}

/// Story 3.10, review round 1, S1: what a model's server may render around
/// each part (a fence and its words, a trusted block's heading, a tool
/// result's wrapper), in bytes, and the chat template's cost per message
/// and for the system part, in tokens.
const PART_OVERHEAD_BYTES: u64 = 120;
const MESSAGE_OVERHEAD_TOKENS: u64 = 8;

/// The count a request is checked against a local window with (story 3.10,
/// review round 1, S1): [`prompt_tokens`], plus the render overhead (fences,
/// labels, the chat template), plus a fixed 25% safety margin, rounded up,
/// since a tokenizer may read dense text at up to one token a byte. The
/// reservation keeps [`prompt_tokens`]; only the window check uses this.
pub fn window_tokens(request: &ChatRequest) -> u64 {
    // Story 4.44, review round 1 (DR-408): a file part renders its marked
    // file label as a part of its own before its content (and a text file a
    // marked fence around it too): about 300 bytes with both marked tags
    // pairs and the label's fields, so it counts as three parts.
    let file_parts = request
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter(
            |p| matches!(p, Part::Untrusted(d) if matches!(d.content(), UntrustedContent::File(_))),
        )
        .count() as u64;
    let parts = request
        .messages
        .iter()
        .map(|m| m.parts.len() as u64)
        .sum::<u64>()
        + request.system.len() as u64
        + 2 * file_parts;
    let overhead = (parts * PART_OVERHEAD_BYTES).div_ceil(BYTES_PER_TOKEN)
        + (request.messages.len() as u64 + 1) * MESSAGE_OVERHEAD_TOKENS;
    let counted = prompt_tokens(request).saturating_add(overhead);
    counted.saturating_add(counted.div_ceil(4))
}

fn part_bytes(part: &Part) -> usize {
    match part {
        Part::Instruction(i) => i.text().len(),
        Part::Trusted(t) => t.label().len() + t.text().len(),
        Part::Untrusted(d) => data_bytes(d),
        Part::AssistantText(text) => text.len(),
        // Review M7: the call ids are sent too, so they count.
        Part::ToolCall(call) => call.id.len() + call.name.len() + call.arguments_json.len(),
        Part::ToolResult { call_id, content } => call_id.len() + data_bytes(content),
        Part::EngineResult { call_id, result } => {
            call_id.len() + result.label().len() + result.text().len()
        }
    }
}

fn data_bytes(data: &UntrustedData) -> usize {
    data.label().len()
        + match data.content() {
            UntrustedContent::Text(text) => text.len(),
            UntrustedContent::File(file) => file.name.len() + file.bytes.len(),
        }
}
