//! Text decoding (AD-30): a byte-order mark decides; otherwise valid UTF-8
//! stays UTF-8; anything else is read as Windows-1252, the web's default for
//! legacy text (encoding_rs never fails: undecodable bytes become U+FFFD).
//! Text holding NUL after decoding is refused as not text.

use crate::{ExtractCaps, Refusal};

pub(crate) fn decode(input: &[u8], caps: &ExtractCaps) -> Result<(String, String), Refusal> {
    let (text, encoding) = if let Some((enc, bom)) = encoding_rs::Encoding::for_bom(input) {
        let (cow, _) = enc.decode_without_bom_handling(&input[bom..]);
        (cow.into_owned(), enc.name())
    } else if let Ok(s) = std::str::from_utf8(input) {
        (s.to_string(), encoding_rs::UTF_8.name())
    } else {
        let (cow, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(input);
        (cow.into_owned(), encoding_rs::WINDOWS_1252.name())
    };
    if text.contains('\0') {
        return Err(Refusal::NotText);
    }
    // Windows-1252 can grow up to three times in UTF-8: the output is held
    // to the same limit as an archive's expansion.
    if text.len() as u64 > caps.max_expanded_bytes {
        return Err(Refusal::ExpandedTooLarge {
            cap: caps.max_expanded_bytes,
        });
    }
    Ok((text, encoding.to_ascii_lowercase()))
}
