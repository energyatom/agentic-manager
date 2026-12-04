//! The file probe's fixtures (story 2.9; AD-30, AD-31): the app's own
//! synthetic files in `templates/probe-files/`, each showing one known word.
//! They are compiled in, sent as they are (never converted) and only by
//! `agentic accounts probe`, as untrusted file parts labelled
//! `probe:<file name>`. No user file is ever a fixture.

use am_domain::chips::FileChip;
use am_domain::{FilePart, UntrustedData};

/// One fixture.
pub(crate) struct ProbeFile {
    pub(crate) chip: FileChip,
    pub(crate) name: &'static str,
    pub(crate) media_type: &'static str,
    pub(crate) word: &'static str,
    pub(crate) bytes: &'static [u8],
}

impl ProbeFile {
    /// The fixture as the call carries it.
    pub(crate) fn data(&self) -> UntrustedData {
        UntrustedData::file(
            format!("probe:{}", self.name),
            FilePart {
                name: self.name.to_string(),
                media_type: self.media_type.to_string(),
                bytes: self.bytes.to_vec(),
            },
        )
    }
}

/// The fixtures, in probe order. Audio has none yet (DR-281).
pub(crate) const PROBE_FILES: [ProbeFile; 3] = [
    ProbeFile {
        chip: FileChip::Pdf,
        name: "word.pdf",
        media_type: "application/pdf",
        word: "MARIGOLD",
        bytes: include_bytes!("../../../../templates/probe-files/word.pdf"),
    },
    ProbeFile {
        chip: FileChip::Images,
        name: "word.png",
        media_type: "image/png",
        word: "LANTERN",
        bytes: include_bytes!("../../../../templates/probe-files/word.png"),
    },
    ProbeFile {
        chip: FileChip::Office,
        name: "word.xlsx",
        media_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        word: "HARBOUR",
        bytes: include_bytes!("../../../../templates/probe-files/word.xlsx"),
    },
];
