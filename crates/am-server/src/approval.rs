//! Story 4.8 (AD-20; RULE-10): the approved external-effect calls running
//! now in this server, which Stop everything cancels. An Approval item's
//! decisions are taken by the Inbox's UI-class resolve route
//! (`POST /api/v1/inbox/{id}/resolve`, `crate::inbox`):
//!
//! - `{"decision":"deny"}` (200): the held call is never run; the model
//!   gets a tool error when the run goes on (`agentic resume`).
//! - `{"decision":"approve_once"}`: a two-call exchange, as story 4.3's
//!   Raise once. Without `confirmToken` the item is checked and a
//!   single-use token goes to the asking session's latest live event socket
//!   only (202, nothing written; no live socket: 409 `websocket-required`).
//!   With it, the token is taken (403 `confirm-token-invalid` unless it
//!   confirms exactly this request: this session, its socket still open,
//!   this item, under 2 minutes), the person's Approve once recorded, and
//!   the stored arguments run once (`am_engine::approval::run_approved`).
//!   The run goes on only with `agentic resume` (AD-8).
//!
//! The CLI token never reaches here (the route is UI class: the guard's
//! `ui-class-only`). While Stop everything holds, Approve once is refused
//! (409 `stop-holds`) at either call; an approved call running when Stop
//! everything is set is cancelled ([`cancel_all`]). Story 12.40: a stop that
//! could not be saved holds both the same way until the server restarts, and
//! an approved call that had not begun is given back unrun.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use am_domain::{BoxFuture, CancelSignal};

use crate::state::AppState;

/// One approved call running now: Stop everything cancels it.
#[derive(Default)]
pub(crate) struct Running {
    cancelled: AtomicBool,
    notify: tokio::sync::Notify,
}

impl Running {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }
}

/// The cancel signal of one running approved call.
pub(crate) struct Signal(pub(crate) Arc<Running>);

impl CancelSignal for Signal {
    fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    fn cancelled(&self) -> BoxFuture<()> {
        let running = self.0.clone();
        Box::pin(async move {
            loop {
                let notified = running.notify.notified();
                if running.cancelled.load(Ordering::SeqCst) {
                    return;
                }
                notified.await;
            }
        })
    }
}

/// Story 4.8 (AD-20): Stop everything cancels every approved call running
/// now; their tools see the cancel.
pub(crate) fn cancel_all(state: &AppState) -> usize {
    let running = std::mem::take(&mut *state.approvals_running());
    for r in &running {
        r.cancel();
    }
    running.len()
}
