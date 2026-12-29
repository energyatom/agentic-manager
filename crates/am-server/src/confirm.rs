//! Raise once's confirm token (epic 4 story 3; AD-13, AD-15, AD-28;
//! RULE-11): the second step of a two-call exchange. The first call of a
//! UI session makes the server send a single-use token on that session's
//! latest live WebSocket only; the second call carries it. A token is 256
//! OS-random bits as hex, held here in memory only (never logged, never
//! in the shared event log, so never replayed), compared in constant time
//! and consumed by any presentation of its value, whatever the other
//! checks then say: the session, that socket still open, the exact
//! request (item, decision, amount) and two minutes on the server clock.
//!
//! Story 5.44 (AD-15, DR-527): a write that widens needs the person's
//! [`WideningConsent`], and in am-server only taking its token gives one
//! (`cargo xtask check-deps` allows no other file here to build it). The
//! token is issued for the widening list the person is shown, which is held
//! with it: [`Registry::take_widening`] gives the consent to that list, or
//! nothing.

use am_api::{ConfirmIssuedDto, ConfirmTokenDto, FRAME_CONFIRM_TOKEN};
use am_domain::widening::{Widening, WideningConsent};
use jiff::{SignedDuration, Timestamp};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::secret::{ct_eq, random_hex};

/// How long a token holds.
pub(crate) const TOKEN_TTL: SignedDuration = SignedDuration::from_secs(120);
/// The most tokens one session holds; the oldest goes first.
const PER_SESSION: usize = 16;

/// A session's open event socket, for its private frames.
struct Socket {
    sid: String,
    conn: u64,
    tx: UnboundedSender<String>,
}

/// One issued token and the exact request it confirms. `Debug` is not
/// derived: it holds the token.
struct Pending {
    token: String,
    sid: String,
    conn: u64,
    item_id: String,
    decision: String,
    amount: i64,
    /// The widenings shown with it; `None` for a request whose token is a
    /// plain yes and gives no consent.
    widenings: Option<Vec<Widening>>,
    issued_at: Timestamp,
}

/// The sockets and the outstanding tokens of this launch.
#[derive(Default)]
pub(crate) struct Registry {
    next_conn: u64,
    sockets: Vec<Socket>,
    pending: Vec<Pending>,
}

/// The request a token confirms.
pub(crate) struct Request<'a> {
    pub(crate) sid: &'a str,
    pub(crate) item_id: &'a str,
    pub(crate) decision: &'a str,
    pub(crate) amount: i64,
}

impl Registry {
    /// Registers a session's new socket: its id and the receiver of its
    /// private frames.
    pub(crate) fn register(&mut self, sid: &str) -> (u64, UnboundedReceiver<String>) {
        self.next_conn = self.next_conn.wrapping_add(1);
        let conn = self.next_conn;
        let (tx, rx) = unbounded_channel();
        self.sockets.push(Socket {
            sid: sid.to_string(),
            conn,
            tx,
        });
        (conn, rx)
    }

    /// The socket `conn` closed: it and every token sent on it go.
    pub(crate) fn unregister(&mut self, conn: u64) {
        self.sockets.retain(|s| s.conn != conn);
        self.pending.retain(|p| p.conn != conn);
    }

    fn live(&self, conn: u64) -> bool {
        self.sockets
            .iter()
            .any(|s| s.conn == conn && !s.tx.is_closed())
    }

    /// Issues a token for `req` on the session's latest live socket at
    /// `now`: what the first call answers, or `None` when the session has
    /// no live socket (nothing is held then). The token is a plain yes: it
    /// never gives a consent to widen.
    pub(crate) fn issue(&mut self, req: &Request<'_>, now: Timestamp) -> Option<ConfirmIssuedDto> {
        self.issue_with(req, None, now)
    }

    /// [`Registry::issue`] for a write that needs a consent to widen: the
    /// token is bound to `widenings` too, the list the person is shown (it
    /// may be empty), and only [`Registry::take_widening`] takes it.
    pub(crate) fn issue_widening(
        &mut self,
        req: &Request<'_>,
        widenings: &[Widening],
        now: Timestamp,
    ) -> Option<ConfirmIssuedDto> {
        self.issue_with(req, Some(widenings), now)
    }

    fn issue_with(
        &mut self,
        req: &Request<'_>,
        widenings: Option<&[Widening]>,
        now: Timestamp,
    ) -> Option<ConfirmIssuedDto> {
        self.pending
            .retain(|p| now.duration_since(p.issued_at) <= TOKEN_TTL);
        let expires_at = now.checked_add(TOKEN_TTL).ok()?;
        let expires_at = am_store::ts(expires_at);
        let request_id = am_store::new_id();
        loop {
            let at = self
                .sockets
                .iter()
                .rposition(|s| ct_eq(&s.sid, req.sid) && !s.tx.is_closed())?;
            let token = random_hex(32);
            let frame = serde_json::json!({
                "kind": FRAME_CONFIRM_TOKEN,
                "data": ConfirmTokenDto {
                    request_id: request_id.clone(),
                    item_id: req.item_id.to_string(),
                    token: token.clone(),
                    expires_at: expires_at.clone(),
                },
            });
            let socket = &self.sockets[at];
            if socket.tx.send(frame.to_string()).is_err() {
                let conn = socket.conn;
                self.unregister(conn);
                continue;
            }
            let conn = socket.conn;
            let mine = self.pending.iter().filter(|p| p.sid == req.sid).count();
            if mine >= PER_SESSION
                && let Some(oldest) = self.pending.iter().position(|p| p.sid == req.sid)
            {
                self.pending.remove(oldest);
            }
            self.pending.push(Pending {
                token,
                sid: req.sid.to_string(),
                conn,
                item_id: req.item_id.to_string(),
                decision: req.decision.to_string(),
                amount: req.amount,
                widenings: widenings.map(<[Widening]>::to_vec),
                issued_at: now,
            });
            return Some(ConfirmIssuedDto {
                request_id,
                expires_at,
                // Filled by the resolve route (owner answer Q3).
                words: String::new(),
                preview: None,
                // Filled by the Reload route when a Source deletes (5.20).
                source_ids_to_type: None,
            });
        }
    }

    /// Takes the token `presented` for `req` at `now`: consumed when its
    /// value matches one held, then `true` only when it was issued to this
    /// session, on a socket still open, for this exact request, within two
    /// minutes, by [`Registry::issue`].
    pub(crate) fn take(&mut self, presented: &str, req: &Request<'_>, now: Timestamp) -> bool {
        self.consume(presented, req, now)
            .is_some_and(|p| p.widenings.is_none())
    }

    /// Takes the token `presented` as [`Registry::take`] does, for a request
    /// that now widens `widenings`. The person's consent, to the list the
    /// token was issued for, or `None` when any check fails, that list is
    /// not `widenings` (order included), or the token is a plain yes. The one
    /// place am-server makes a consent (check-deps).
    pub(crate) fn take_widening(
        &mut self,
        presented: &str,
        req: &Request<'_>,
        widenings: &[Widening],
        now: Timestamp,
    ) -> Option<WideningConsent> {
        let shown = self.consume(presented, req, now)?.widenings?;
        (shown == widenings).then(|| WideningConsent::listed(&shown))
    }

    /// Removes the token `presented`, if one is held, then gives it back only
    /// when it was issued to this session, on a socket still open, for this
    /// exact request, within two minutes.
    fn consume(&mut self, presented: &str, req: &Request<'_>, now: Timestamp) -> Option<Pending> {
        let at = self
            .pending
            .iter()
            .position(|p| ct_eq(&p.token, presented))?;
        let p = self.pending.remove(at);
        let age = now.duration_since(p.issued_at);
        let good = ct_eq(&p.sid, req.sid)
            && self.live(p.conn)
            && p.item_id == req.item_id
            && p.decision == req.decision
            && p.amount == req.amount
            && age >= SignedDuration::ZERO
            && age <= TOKEN_TTL;
        good.then_some(p)
    }

    /// Consumes the token `presented`, if one is held (a token sent where
    /// none belongs is used up all the same).
    pub(crate) fn burn(&mut self, presented: &str) {
        self.pending.retain(|p| !ct_eq(&p.token, presented));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + s).unwrap()
    }

    fn req<'a>(sid: &'a str, item: &'a str, amount: i64) -> Request<'a> {
        Request {
            sid,
            item_id: item,
            decision: "raise_once",
            amount,
        }
    }

    #[tokio::test]
    async fn a_token_goes_to_the_sessions_socket_and_is_taken_once() {
        let mut r = Registry::default();
        assert!(r.issue(&req("s", "i", 5), at(0)).is_none(), "no socket");
        let (_other, mut other_rx) = r.register("t");
        let (_conn, mut rx) = r.register("s");
        let issued = r.issue(&req("s", "i", 5), at(0)).expect("issued");
        let frame: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(frame["kind"], "confirm.token");
        assert_eq!(frame["data"]["requestId"], issued.request_id.as_str());
        assert!(other_rx.try_recv().is_err());
        let token = frame["data"]["token"].as_str().unwrap().to_string();
        assert_eq!(token.len(), 64);
        assert!(!r.take(&token, &req("s", "i", 6), at(1)), "another amount");
        assert!(!r.take(&token, &req("s", "i", 5), at(1)), "consumed");
    }

    #[tokio::test]
    async fn expiry_session_and_socket_are_checked() {
        let mut r = Registry::default();
        let (conn, mut rx) = r.register("s");
        let take_token = |rx: &mut UnboundedReceiver<String>| -> String {
            let v: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
            v["data"]["token"].as_str().unwrap().to_string()
        };
        r.issue(&req("s", "i", 5), at(0)).unwrap();
        let t = take_token(&mut rx);
        assert!(!r.take(&t, &req("s", "i", 5), at(121)), "expired");
        r.issue(&req("s", "i", 5), at(0)).unwrap();
        let t = take_token(&mut rx);
        assert!(!r.take(&t, &req("x", "i", 5), at(1)), "another session");
        r.issue(&req("s", "i", 5), at(0)).unwrap();
        let t = take_token(&mut rx);
        assert!(r.take(&t, &req("s", "i", 5), at(120)), "at two minutes");
        r.issue(&req("s", "i", 5), at(0)).unwrap();
        let t = take_token(&mut rx);
        r.unregister(conn);
        let _ = r.register("s");
        assert!(!r.take(&t, &req("s", "i", 5), at(1)), "its socket closed");
    }
}
