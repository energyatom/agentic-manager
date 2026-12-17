//! Characters a terminal or a model's prompt would not show as themselves
//! (story 3.4, review rounds 1 and 2: R7, S4): one hand-written table, used
//! by the store's note check and by `agentic gate`'s display of model text.
//!
//! A character is *hidden* when it is in Unicode's Cc (a control character)
//! other than newline and tab, Zl or Zp (the line and paragraph
//! separators), or has the Default_Ignorable_Code_Point property (bidi
//! controls, zero-width characters, the byte-order mark, the variation
//! selectors, the Hangul fillers, the tag block, ...). Such a character can
//! reorder, hide or forge what a person reads, so text shown to the owner
//! escapes it, and a person's note may not hold it.

/// Default_Ignorable_Code_Point, as inclusive ranges, copied by hand from
/// the Unicode Character Database, `DerivedCoreProperties.txt`, Unicode
/// 16.0.0 (its "Derived Property: Default_Ignorable_Code_Point" section;
/// adjacent ranges merged). No crate: a table this small is read, not
/// fetched.
const DEFAULT_IGNORABLE: &[(u32, u32)] = &[
    (0x00AD, 0x00AD),   // SOFT HYPHEN
    (0x034F, 0x034F),   // COMBINING GRAPHEME JOINER
    (0x061C, 0x061C),   // ARABIC LETTER MARK
    (0x115F, 0x1160),   // HANGUL CHOSEONG FILLER..HANGUL JUNGSEONG FILLER
    (0x17B4, 0x17B5),   // KHMER VOWEL INHERENT AQ..AA
    (0x180B, 0x180F),   // MONGOLIAN FREE VARIATION SELECTORS, VOWEL SEPARATOR
    (0x200B, 0x200F),   // ZERO WIDTH SPACE..RIGHT-TO-LEFT MARK
    (0x202A, 0x202E),   // LEFT-TO-RIGHT EMBEDDING..RIGHT-TO-LEFT OVERRIDE
    (0x2060, 0x206F),   // WORD JOINER..NOMINAL DIGIT SHAPES (2065 reserved)
    (0x3164, 0x3164),   // HANGUL FILLER
    (0xFE00, 0xFE0F),   // VARIATION SELECTOR-1..16
    (0xFEFF, 0xFEFF),   // ZERO WIDTH NO-BREAK SPACE
    (0xFFA0, 0xFFA0),   // HALFWIDTH HANGUL FILLER
    (0xFFF0, 0xFFF8),   // reserved
    (0x1BCA0, 0x1BCA3), // SHORTHAND FORMAT LETTER OVERLAP..UP STEP
    (0x1D173, 0x1D17A), // MUSICAL SYMBOL BEGIN BEAM..END PHRASE
    (0xE0000, 0xE0FFF), // the tag block, VARIATION SELECTOR-17..256, reserved
];

/// Format characters (Cf) outside Default_Ignorable_Code_Point that can
/// still hide or forge text (story 4.11, review round 2), and the blank
/// braille pattern, which looks like a space.
const FORMAT_HIDING: &[(u32, u32)] = &[
    (0x0600, 0x0605),   // ARABIC NUMBER SIGN..ARABIC NUMBER MARK ABOVE
    (0x06DD, 0x06DD),   // ARABIC END OF AYAH
    (0x070F, 0x070F),   // SYRIAC ABBREVIATION MARK
    (0x08E2, 0x08E2),   // ARABIC DISPUTED END OF AYAH
    (0x2800, 0x2800),   // BRAILLE PATTERN BLANK
    (0xFFF9, 0xFFFB),   // INTERLINEAR ANNOTATION ANCHOR..TERMINATOR
    (0x110BD, 0x110BD), // KAITHI NUMBER SIGN
    (0x110CD, 0x110CD), // KAITHI NUMBER SIGN ABOVE
    (0x13430, 0x1343F), // EGYPTIAN HIEROGLYPH FORMAT CONTROLS
];

/// True when `c` is hidden (see the module docs): Cc but newline and tab,
/// Zl, Zp, Default_Ignorable_Code_Point, or one of [`FORMAT_HIDING`].
pub fn is_hidden(c: char) -> bool {
    if c == '\n' || c == '\t' {
        return false;
    }
    let n = u32::from(c);
    c.is_control()
        || n == 0x2028
        || n == 0x2029
        || DEFAULT_IGNORABLE
            .iter()
            .chain(FORMAT_HIDING)
            .any(|(lo, hi)| (*lo..=*hi).contains(&n))
}

/// `text` with every hidden character written as `\u{XXXX}` (uppercase
/// hex, at least four digits), and how many there were.
pub fn escape_hidden(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut hidden = 0;
    for c in text.chars() {
        if is_hidden(c) {
            hidden += 1;
            out.push_str(&format!("\\u{{{:04X}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    (out, hidden)
}

/// `text` on one line for a person (owner, 2026-12-08: a server's words
/// shown in a step's reason): ANSI escape sequences (CSI, OSC and
/// two-character ones, also the one-byte CSI) removed, every whitespace
/// character a space and runs of them one, every other control or hidden
/// character ([`is_hidden`]) removed, and `"` shown as `'`.
pub fn shown_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut space = false;
    while let Some(c) = chars.next() {
        let csi = match c {
            '\u{1b}' => match chars.next() {
                Some('[') => true,
                Some(']') => {
                    // OSC: to BEL or ESC \.
                    while let Some(o) = chars.next() {
                        if o == '\u{7}' || (o == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                    continue;
                }
                _ => continue,
            },
            '\u{9b}' => true,
            _ => false,
        };
        if csi {
            // Parameters and intermediates, then one final byte.
            for p in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&p) {
                    break;
                }
            }
            continue;
        }
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if c.is_control() || is_hidden(c) {
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push(if c == '"' { '\'' } else { c });
    }
    out
}

/// `text` cut to `max` characters (on a char boundary), with `…` added
/// when it was cut; the trimmed text otherwise.
pub fn cut_chars(text: &str, max: usize) -> String {
    let text = text.trim();
    let mut out: String = text.chars().take(max).collect();
    if text.chars().nth(max).is_some() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Owner, 2026-12-08: every escape form a terminal acts on is removed
    /// whole, not left as `[31m` or `]0;title` text.
    #[test]
    fn a_shown_line_holds_no_escape_sequence() {
        let text =
            "a\u{1b}[1;31mb\u{1b}]0;title\u{7}c\u{1b}]8;;x\u{1b}\\d\u{9b}2Je\u{1b}Mf \t\n g\"h";
        assert_eq!(shown_line(text), "abcdef g'h");
    }

    #[test]
    fn the_table_holds_what_a_terminal_would_not_show() {
        for c in [
            '\0',
            '\r',
            '\u{1b}',
            '\u{7f}',
            '\u{9b}',
            '\u{AD}',
            '\u{200B}',
            '\u{200E}',
            '\u{202E}',
            '\u{2028}',
            '\u{2029}',
            '\u{2066}',
            '\u{FEFF}',
            '\u{E0041}',
            '\u{E007F}',
        ] {
            assert!(is_hidden(c), "{:04X}", u32::from(c));
        }
        for c in ['\n', '\t', ' ', 'a', 'é', '中', '\u{2014}', '\u{1F600}'] {
            assert!(!is_hidden(c), "{:04X}", u32::from(c));
        }
    }

    #[test]
    fn hidden_characters_are_written_as_escapes() {
        assert_eq!(
            escape_hidden("a\u{202E}b\u{E0041}c\n\td"),
            ("a\\u{202E}b\\u{E0041}c\n\td".to_string(), 2)
        );
        assert_eq!(escape_hidden("\u{7}"), ("\\u{0007}".to_string(), 1));
    }
}
