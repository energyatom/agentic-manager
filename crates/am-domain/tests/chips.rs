//! Story 2.7 ("Capability chips and Test this model"; R4, AD-31;
//! EXPERIENCE.md "Capability chip"): `am_domain::chips`, the pure chip
//! computation. Four chips in a fixed order (Tools, Structured output,
//! Context, Cost), each not known, known with its source, or tested with a
//! date. Only Tools and Structured output can read tested, and only from a
//! probe that passed both calls at the Account's current destination; the
//! caller passes the latest probe row for that exact Account and model, so
//! a later failure turns tested back to known. Context and Cost are never
//! tested (no probe checks them).
//!
//! The API pinned here (tests first, 2026-12-04):
//!
//! ```text
//! // every type below derives Debug, Clone, PartialEq (+ Eq; ChipKind and Known also Copy)
//! pub enum ChipKind { Tools, StructuredOutput, Context, Cost }
//! pub enum Known { Shipped, Project, Prices, Local }
//!     // words: "shipped model list", "models/capabilities.yaml",
//!     //        "models/prices.yaml", "local"
//! pub enum Mark { NotKnown, Known(Known), Tested { date: String } }   // date "YYYY-MM-DD"
//! pub struct Chip { pub kind: ChipKind, pub value: String, pub mark: Mark }
//! impl Chip { pub fn words(&self) -> String }
//!     // "Tools ✓ tested 2026-12-04"
//!     // "Tools ○ known (shipped model list)"
//!     // "Tools not known"
//!     // "Context 131,072 ○ known (shipped model list)"
//!     // a false bool fact reads "no": "Tools no ○ known (models/capabilities.yaml)"
//!     // "Cost Free (local)" (no mark words for Cost)
//! pub struct Fact<T> { pub value: T, pub from: Known }
//! pub struct ModelFacts {
//!     pub tools: Option<Fact<bool>>,
//!     pub structured_output: Option<Fact<bool>>,
//!     pub context_window: Option<Fact<u64>>,
//! }   // Default = all None
//! pub struct ProbeFact { pub passed: bool, pub date: String, pub destination: String }
//! pub fn chips(facts: &ModelFacts, cost: &routing::Cost, probe: Option<&ProbeFact>,
//!              destination: &str) -> Vec<Chip>
//!     // always four chips, in ChipKind order
//! ```
//!
//! Value words: a bool chip's `value` is "yes" or "no" (empty when not
//! known); Context's is the window with thousands separators; Cost's is
//! `routing::Cost::words()`. Cost's mark is `Known(Local)` for a local
//! model, `Known(Prices)` for a priced one and `NotKnown` when unpriced.
//!
//! Written before `am_domain::chips` exists: every test is red at compile
//! time.
#![forbid(unsafe_code)]

use am_domain::chips::{Chip, ChipKind, Fact, Known, Mark, ModelFacts, ProbeFact, chips};
use am_domain::routing::Cost;

const DEST: &str = "lmstudio http://127.0.0.1:1234/v1";

fn shipped() -> ModelFacts {
    ModelFacts {
        tools: Some(Fact {
            value: true,
            from: Known::Shipped,
        }),
        structured_output: Some(Fact {
            value: true,
            from: Known::Shipped,
        }),
        context_window: Some(Fact {
            value: 131_072,
            from: Known::Shipped,
        }),
    }
}

fn passed(date: &str) -> ProbeFact {
    ProbeFact {
        passed: true,
        date: date.into(),
        destination: DEST.into(),
    }
}

fn chip(all: &[Chip], kind: ChipKind) -> &Chip {
    all.iter().find(|c| c.kind == kind).expect("the chip")
}

fn tested(date: &str) -> Mark {
    Mark::Tested { date: date.into() }
}

/// Row "Known from shipped": no override, no probe; four chips in order,
/// Tools, Structured output and Context known from the shipped list, Cost
/// "Free (local)".
#[test]
fn known_from_the_shipped_list() {
    let all = chips(&shipped(), &Cost::Local, None, DEST);
    let kinds: Vec<ChipKind> = all.iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        vec![
            ChipKind::Tools,
            ChipKind::StructuredOutput,
            ChipKind::Context,
            ChipKind::Cost
        ]
    );
    for kind in [
        ChipKind::Tools,
        ChipKind::StructuredOutput,
        ChipKind::Context,
    ] {
        assert_eq!(
            chip(&all, kind).mark,
            Mark::Known(Known::Shipped),
            "{kind:?}"
        );
    }
    assert_eq!(
        chip(&all, ChipKind::Tools).words(),
        "Tools ○ known (shipped model list)"
    );
    assert_eq!(
        chip(&all, ChipKind::StructuredOutput).words(),
        "Structured output ○ known (shipped model list)"
    );
    assert_eq!(
        chip(&all, ChipKind::Context).words(),
        "Context 131,072 ○ known (shipped model list)"
    );
    assert_eq!(chip(&all, ChipKind::Context).value, "131,072");
    let cost = chip(&all, ChipKind::Cost);
    assert_eq!(cost.value, "Free (local)");
    assert_eq!(cost.mark, Mark::Known(Known::Local));
    assert_eq!(cost.words(), "Cost Free (local)");
}

/// Row "Override": a project field changes that chip's value and names
/// `models/capabilities.yaml`; the unset fields keep the shipped value.
#[test]
fn a_project_override_changes_value_and_source() {
    let facts = ModelFacts {
        tools: Some(Fact {
            value: false,
            from: Known::Project,
        }),
        context_window: Some(Fact {
            value: 65_536,
            from: Known::Project,
        }),
        ..shipped()
    };
    let all = chips(&facts, &Cost::Local, None, DEST);
    let tools = chip(&all, ChipKind::Tools);
    assert_eq!(tools.value, "no");
    assert_eq!(tools.mark, Mark::Known(Known::Project));
    assert_eq!(tools.words(), "Tools no ○ known (models/capabilities.yaml)");
    assert_eq!(
        chip(&all, ChipKind::Context).words(),
        "Context 65,536 ○ known (models/capabilities.yaml)"
    );
    let so = chip(&all, ChipKind::StructuredOutput);
    assert_eq!(so.value, "yes");
    assert_eq!(so.mark, Mark::Known(Known::Shipped), "unset keeps shipped");
}

/// Row "Not in any file": no fact, so Tools, Structured output and Context
/// read not known; a probe of no value never invents one for Context.
#[test]
fn a_model_in_no_file_is_not_known() {
    let all = chips(&ModelFacts::default(), &Cost::Local, None, DEST);
    for kind in [
        ChipKind::Tools,
        ChipKind::StructuredOutput,
        ChipKind::Context,
    ] {
        assert_eq!(chip(&all, kind).mark, Mark::NotKnown, "{kind:?}");
    }
    assert_eq!(chip(&all, ChipKind::Tools).words(), "Tools not known");
    assert_eq!(
        chip(&all, ChipKind::StructuredOutput).words(),
        "Structured output not known"
    );
    assert_eq!(chip(&all, ChipKind::Context).words(), "Context not known");
}

/// Row "Probe passes": Tools and Structured output read tested with the
/// date; Context and Cost never read tested.
#[test]
fn a_passing_probe_at_the_same_destination_marks_tested() {
    let all = chips(&shipped(), &Cost::Local, Some(&passed("2026-12-04")), DEST);
    assert_eq!(chip(&all, ChipKind::Tools).mark, tested("2026-12-04"));
    assert_eq!(
        chip(&all, ChipKind::StructuredOutput).mark,
        tested("2026-12-04")
    );
    assert_eq!(
        chip(&all, ChipKind::Tools).words(),
        "Tools ✓ tested 2026-12-04"
    );
    assert_eq!(
        chip(&all, ChipKind::StructuredOutput).words(),
        "Structured output ✓ tested 2026-12-04"
    );
    assert_eq!(
        chip(&all, ChipKind::Context).mark,
        Mark::Known(Known::Shipped),
        "no probe checks the window"
    );
    assert_eq!(chip(&all, ChipKind::Cost).mark, Mark::Known(Known::Local));
    for c in &all {
        if matches!(c.kind, ChipKind::Context | ChipKind::Cost) {
            assert!(!c.words().contains("tested"), "{}", c.words());
        }
    }
}

/// A passing probe marks a model with no file fact tested too (the probe
/// is the evidence); Context stays not known.
#[test]
fn a_passing_probe_marks_an_unlisted_model_tested() {
    let all = chips(
        &ModelFacts::default(),
        &Cost::Local,
        Some(&passed("2026-12-04")),
        DEST,
    );
    assert_eq!(chip(&all, ChipKind::Tools).mark, tested("2026-12-04"));
    assert_eq!(
        chip(&all, ChipKind::StructuredOutput).mark,
        tested("2026-12-04")
    );
    assert_eq!(chip(&all, ChipKind::Context).mark, Mark::NotKnown);
}

/// Rows "Prose answer" / "Schema miss" / "Later failure": the latest row
/// failed, so the chips stay (or go back to) known with their source.
#[test]
fn a_failed_probe_leaves_the_chips_known() {
    let failed = ProbeFact {
        passed: false,
        date: "2026-12-04".into(),
        destination: DEST.into(),
    };
    let all = chips(&shipped(), &Cost::Local, Some(&failed), DEST);
    assert_eq!(
        chip(&all, ChipKind::Tools).mark,
        Mark::Known(Known::Shipped)
    );
    assert_eq!(
        chip(&all, ChipKind::StructuredOutput).mark,
        Mark::Known(Known::Shipped)
    );
    let none = chips(&ModelFacts::default(), &Cost::Local, Some(&failed), DEST);
    assert_eq!(chip(&none, ChipKind::Tools).mark, Mark::NotKnown);
}

/// Row "Account changed": a passing probe recorded at another destination
/// (the Account's address moved since) leaves the chips known.
#[test]
fn a_pass_at_another_destination_is_not_tested() {
    let moved = ProbeFact {
        passed: true,
        date: "2026-12-04".into(),
        destination: "lmstudio http://127.0.0.1:1235/v1".into(),
    };
    let all = chips(&shipped(), &Cost::Local, Some(&moved), DEST);
    assert_eq!(
        chip(&all, ChipKind::Tools).mark,
        Mark::Known(Known::Shipped)
    );
    assert_eq!(
        chip(&all, ChipKind::StructuredOutput).mark,
        Mark::Known(Known::Shipped)
    );
    for c in &all {
        assert!(!c.words().contains("tested"), "{}", c.words());
    }
}

/// The Cost chip: priced from the price file, unpriced not known, and never
/// tested even after a pass.
#[test]
fn the_cost_chip_is_never_tested() {
    let priced = Cost::Priced {
        input_micro_usd_per_mtok: 3_000_000,
        output_micro_usd_per_mtok: 15_000_000,
    };
    let all = chips(&shipped(), &priced, Some(&passed("2026-12-04")), DEST);
    let cost = chip(&all, ChipKind::Cost);
    assert_eq!(cost.mark, Mark::Known(Known::Prices));
    assert_eq!(cost.value, priced.words());
    assert!(cost.words().starts_with("Cost "), "{}", cost.words());
    assert!(!cost.words().contains("tested"));

    let all = chips(&shipped(), &Cost::Unpriced, None, DEST);
    let cost = chip(&all, ChipKind::Cost);
    assert_eq!(cost.mark, Mark::NotKnown);
    assert_eq!(cost.value, "No price known");
}
