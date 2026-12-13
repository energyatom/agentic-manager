//! Story 4.31 (AD-9, RULE-11; DR-324): the call and step caps of one run
//! are counts, not money, and are always on. Local models cost 0, so no
//! money cap stops a run that keeps calling; these do. A workflow's
//! `caps:` may set its own within the ranges; nothing switches them off.
//! The defaults are the plan's proposal for the owner to confirm.

/// Model calls one run may make (every turn, try, fallback, repair and
/// review call, branches included) when its workflow sets none.
pub const DEFAULT_MAX_CALLS_PER_RUN: u32 = 200;

/// Step attempts one run may start (steps, branches, loop-backs, retries)
/// when its workflow sets none. Checked at an attempt's model calls: an
/// attempt past it makes none (one that calls no model is not stopped).
pub const DEFAULT_MAX_STEPS_PER_RUN: u32 = 100;

/// The values a workflow's `caps.max_calls_per_run` may take.
pub const MAX_CALLS_PER_RUN_RANGE: (u32, u32) = (1, 10_000);

/// The values a workflow's `caps.max_steps_per_run` may take.
pub const MAX_STEPS_PER_RUN_RANGE: (u32, u32) = (1, 1_000);
