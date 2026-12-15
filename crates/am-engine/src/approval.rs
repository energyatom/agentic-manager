//! External-effect calls wait for your approval (epic 4 story 8; AD-8,
//! AD-10, AD-11, AD-15, AD-20; RULE-10). The drive holds every
//! external-effect call ToolGate admits (`run.rs`: one Approval item with
//! the exact payload; nothing runs). After a person's Approve once, the
//! caller that recorded it (the server, after the app's WebSocket-bound
//! confirmation) runs the stored arguments once with [`run_approved`]; a
//! Deny never runs it. A call approved or begun when its process ended is
//! returned to the person by the next resume (`resume.rs`), never run
//! again. No engine path approves a call (AD-24, AD-28).

pub use crate::run::{ApprovalTools, check_runnable, run_approved};
