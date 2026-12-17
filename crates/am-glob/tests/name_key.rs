//! Story 4.11 review round 2 (M1): `am_glob::name_key` gives two names one
//! key whenever a macOS (APFS) folder holds them as one file: full Unicode
//! case folding, not only lower-casing, and normalisation.
#![forbid(unsafe_code)]

use am_glob::name_key;

#[test]
fn names_one_file_on_macos_share_a_key() {
    for (a, b) in [
        ("s.md", "\u{17F}.md"),        // LATIN SMALL LETTER LONG S
        ("ss.md", "\u{DF}.md"),        // SHARP S
        ("ss.md", "\u{1E9E}.md"),      // CAPITAL SHARP S
        ("\u{3C3}.md", "\u{3C2}.md"),  // sigma, final sigma
        ("fi.md", "\u{FB01}.md"),      // fi ligature
        ("\u{3BC}.md", "\u{B5}.md"),   // mu, micro sign
        ("\u{3B2}.md", "\u{3D0}.md"),  // beta, curled beta
        ("\u{3B9}.md", "\u{1FBE}.md"), // iota, prosgegrammeni
        ("k.md", "\u{212A}.md"),       // KELVIN SIGN
        ("Notes.md", "notes.md"),
        ("caf\u{E9}.md", "cafe\u{301}.md"),
    ] {
        assert_eq!(name_key(a), name_key(b), "{a:?} and {b:?}");
    }
}

#[test]
fn distinct_names_keep_distinct_keys() {
    assert_ne!(name_key("s.md"), name_key("t.md"));
    assert_ne!(name_key("notes.md"), name_key("note.md"));
}
