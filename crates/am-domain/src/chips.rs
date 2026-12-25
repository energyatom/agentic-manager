//! Capability chips (story 2.7; R4, AD-31; EXPERIENCE.md "Capability
//! chip"): the four chips a model shows, Tools, Structured output, Context
//! and Cost, in that order. Each chip is not known, known with the file
//! that says so, or tested on a date.
//!
//! Only Tools and Structured output can read tested, and only from a probe
//! that passed both of its calls at the Account's current destination: the
//! caller passes the latest probe row for that exact Account and model, so
//! a later failure, or an Account whose address moved since, reads known
//! again. Context and Cost are never tested, because no probe checks them.
//!
//! Pure: no I/O, no clock.

use crate::routing::Cost;

/// Which chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipKind {
    Tools,
    StructuredOutput,
    Context,
    Cost,
    /// A file chip (story 2.9).
    File(FileChip),
}

/// The four file chips (story 2.9, AD-31), in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileChip {
    Pdf,
    Images,
    Office,
    Audio,
}

impl FileChip {
    /// Every file chip, in chip order.
    pub const ALL: [FileChip; 4] = [
        FileChip::Pdf,
        FileChip::Images,
        FileChip::Office,
        FileChip::Audio,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FileChip::Pdf => "Reads PDF",
            FileChip::Images => "Reads images",
            FileChip::Office => "Reads office files",
            FileChip::Audio => "Reads audio",
        }
    }

    /// The stored name (`capability_file_probes.chip`).
    pub fn as_str(self) -> &'static str {
        match self {
            FileChip::Pdf => "pdf",
            FileChip::Images => "images",
            FileChip::Office => "office",
            FileChip::Audio => "audio",
        }
    }

    pub fn parse(text: &str) -> Option<FileChip> {
        FileChip::ALL.into_iter().find(|c| c.as_str() == text)
    }
}

impl ChipKind {
    /// The chip's label.
    pub fn label(self) -> &'static str {
        match self {
            ChipKind::Tools => "Tools",
            ChipKind::StructuredOutput => "Structured output",
            ChipKind::Context => "Context",
            ChipKind::Cost => "Cost",
            ChipKind::File(c) => c.label(),
        }
    }
}

/// Where a known fact comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    /// The shipped `templates/capabilities.yaml`.
    Shipped,
    /// The project's `models/capabilities.yaml`.
    Project,
    /// The project's `models/prices.yaml`.
    Prices,
    /// A model on this Mac, free.
    Local,
    /// What a local server's own model list says (story 5.4).
    LocalList,
}

impl Known {
    pub fn words(self) -> &'static str {
        match self {
            Known::Shipped => "shipped model list",
            Known::Project => "models/capabilities.yaml",
            Known::Prices => "models/prices.yaml",
            Known::Local => "local",
            Known::LocalList => "local server's own list",
        }
    }
}

/// A chip's mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    NotKnown,
    Known(Known),
    /// A passing probe on `date` (`YYYY-MM-DD`).
    Tested {
        date: String,
    },
}

/// One chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub kind: ChipKind,
    /// "yes" or "no" for a bool chip (empty when not known), the window with
    /// thousands separators for Context, `Cost::words()` for Cost.
    pub value: String,
    pub mark: Mark,
}

impl Chip {
    /// The chip in words, as the CLI prints it.
    pub fn words(&self) -> String {
        let label = self.kind.label();
        if self.kind == ChipKind::Cost {
            return format!("{label} {}", self.value);
        }
        // A bool fact that holds reads by its mark alone; one that does not
        // says "no".
        let value = match self.kind {
            ChipKind::Tools | ChipKind::StructuredOutput | ChipKind::File(_)
                if self.value != "no" =>
            {
                ""
            }
            _ => self.value.as_str(),
        };
        let mark = match &self.mark {
            Mark::NotKnown => "not known".to_string(),
            Mark::Known(from) => format!("○ known ({})", from.words()),
            Mark::Tested { date } => format!("✓ tested {date}"),
        };
        if value.is_empty() {
            format!("{label} {mark}")
        } else {
            format!("{label} {value} {mark}")
        }
    }
}

/// A known fact and where it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fact<T> {
    pub value: T,
    pub from: Known,
}

/// A model's known facts, merged from the shipped and the project file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModelFacts {
    pub tools: Option<Fact<bool>>,
    pub structured_output: Option<Fact<bool>>,
    pub context_window: Option<Fact<u64>>,
}

/// The latest probe of one Account and model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeFact {
    /// Both calls passed.
    pub passed: bool,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The Account's destination when it was probed (`<provider> <base_url>`).
    pub destination: String,
}

/// A model's known file facts (story 2.9), merged from the shipped and the
/// project file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileFacts {
    pub reads_pdf: Option<Fact<bool>>,
    pub reads_images: Option<Fact<bool>>,
    pub reads_office: Option<Fact<bool>>,
    pub reads_audio: Option<Fact<bool>>,
}

impl FileFacts {
    /// The fact behind one chip.
    pub fn of(&self, chip: FileChip) -> Option<Fact<bool>> {
        match chip {
            FileChip::Pdf => self.reads_pdf,
            FileChip::Images => self.reads_images,
            FileChip::Office => self.reads_office,
            FileChip::Audio => self.reads_audio,
        }
    }
}

/// The latest file probe of one chip of one Account and model (story 2.9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileProbeFact {
    pub chip: FileChip,
    pub passed: bool,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The Account's destination when it was probed.
    pub destination: String,
}

/// The four file chips of a model, in [`FileChip`] order (story 2.9).
/// `probes` holds the latest probe per chip of that exact Account and
/// model; a chip reads tested only from a passed probe of that chip at
/// `destination`, else known from its fact, else not known.
pub fn file_chips(facts: &FileFacts, probes: &[FileProbeFact], destination: &str) -> Vec<Chip> {
    FileChip::ALL
        .into_iter()
        .map(|chip| {
            let kind = ChipKind::File(chip);
            let tested = probes
                .iter()
                .find(|p| p.chip == chip && p.passed && p.destination == destination)
                // Review round 2: never while the facts say the model does not
                // read the type, since the adapter then refuses it.
                .filter(|_| !facts.of(chip).is_some_and(|f| !f.value));
            match (tested, facts.of(chip)) {
                (Some(p), _) => Chip {
                    kind,
                    value: "yes".into(),
                    mark: Mark::Tested {
                        date: p.date.clone(),
                    },
                },
                (None, Some(f)) => Chip {
                    kind,
                    value: if f.value { "yes" } else { "no" }.into(),
                    mark: Mark::Known(f.from),
                },
                (None, None) => Chip {
                    kind,
                    value: String::new(),
                    mark: Mark::NotKnown,
                },
            }
        })
        .collect()
}

/// The four chips of a model, in [`ChipKind`] order. `probe` is the latest
/// probe of that exact Account and model; `destination` is the Account's
/// destination now.
pub fn chips(
    facts: &ModelFacts,
    cost: &Cost,
    probe: Option<&ProbeFact>,
    destination: &str,
) -> Vec<Chip> {
    let tested = probe
        .filter(|p| p.passed && p.destination == destination)
        .map(|p| p.date.clone());
    let bool_chip = |kind: ChipKind, fact: &Option<Fact<bool>>| match (&tested, fact) {
        (Some(date), _) => Chip {
            kind,
            value: "yes".into(),
            mark: Mark::Tested { date: date.clone() },
        },
        (None, Some(f)) => Chip {
            kind,
            value: if f.value { "yes" } else { "no" }.into(),
            mark: Mark::Known(f.from),
        },
        (None, None) => Chip {
            kind,
            value: String::new(),
            mark: Mark::NotKnown,
        },
    };
    let context = match &facts.context_window {
        Some(f) => Chip {
            kind: ChipKind::Context,
            value: thousands(f.value),
            mark: Mark::Known(f.from),
        },
        None => Chip {
            kind: ChipKind::Context,
            value: String::new(),
            mark: Mark::NotKnown,
        },
    };
    let cost_mark = match cost {
        Cost::Local => Mark::Known(Known::Local),
        Cost::Priced { .. } => Mark::Known(Known::Prices),
        Cost::Unpriced => Mark::NotKnown,
    };
    vec![
        bool_chip(ChipKind::Tools, &facts.tools),
        bool_chip(ChipKind::StructuredOutput, &facts.structured_output),
        context,
        Chip {
            kind: ChipKind::Cost,
            value: cost.words(),
            mark: cost_mark,
        },
    ]
}

/// `131072` as `131,072`.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
