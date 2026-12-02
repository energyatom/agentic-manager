//! What a workflow step writes (epic 3 story 6, the ToolGate slice; AD-21,
//! AD-40). Story 3.14 (D11) allows `table:` on a fan-out step, each branch
//! writing it as its own seat, so 3.6's fan-out warning and `agentic run`'s
//! refusal are gone.

/// The built-in tool that writes a table row (AD-11, AD-46).
pub(crate) const TABLE_WRITE: &str = "table_write";
