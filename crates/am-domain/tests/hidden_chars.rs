//! Story 4.11 review round 2 (L2): format characters that can hide or
//! forge text, and the blank-looking braille pattern, are hidden.
#![forbid(unsafe_code)]

use am_domain::text::is_hidden;

#[test]
fn format_characters_that_hide_text_are_hidden() {
    let hidden: Vec<u32> = [
        0xFFF9, 0xFFFA, 0xFFFB, 0x0600, 0x0605, 0x06DD, 0x070F, 0x08E2,
    ]
    .into_iter()
    .chain([0x110BD, 0x110CD, 0x13430, 0x1343F, 0x2800])
    .collect();
    for n in hidden {
        let c = char::from_u32(n).unwrap();
        assert!(is_hidden(c), "U+{n:04X} should be hidden");
    }
    for c in ['a', '/', ' ', '\n', '\t', '\u{E9}'] {
        assert!(!is_hidden(c), "{c:?} is shown as itself");
    }
}
