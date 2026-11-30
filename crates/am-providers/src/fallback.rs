//! The fallback wrapper (story 2.6, R3, AD-19; owner Q1(a), 2026-11-30): a
//! seat's ordered Account › Model links behind one `LlmProvider`. Built and
//! tested here; `agentic run` calls only the seat's own model until epic 3
//! story 8 wires the chain into the engine (each attempt its own
//! reservation, DR-179).
//!
//! The switch rules:
//! - switch on a provider error, on the wrapper's own per-call time limit
//!   when one is set, and on a model refusal (`StopReason::Refusal`);
//! - never on `Unsupported` (no byte was sent, and a switch would send the
//!   file to a model the owner did not pick for it, AD-30, AD-31), never on
//!   a cancel and never on a reply cut at `max_tokens`;
//! - each switch records one `model.fallback_used` entry: target the seat,
//!   args `from_account`, `from_model`, `to_account`, `to_model`, `reason`
//!   and `words` (redacted, one line, at most 300 characters, never a
//!   response body); never the prompt, the reply or the reasoning (AD-25).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use am_domain::{
    Actor, AuditEvent, AuditSink, BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EventSink,
    LlmProvider, ModelCapabilities, ProviderError, StopReason,
};

/// The audit action of a switch.
pub const FALLBACK_USED: &str = "model.fallback_used";

/// The most characters an entry's `words` hold.
const MAX_WORDS: usize = 300;

/// One Account › Model and the provider that serves it.
#[derive(Clone)]
pub struct FallbackLink {
    pub account: String,
    pub model: String,
    pub provider: Arc<dyn LlmProvider>,
}

/// A seat's links, tried in order under the switch rules.
pub struct FallbackProvider {
    links: Vec<FallbackLink>,
    audit: Arc<dyn AuditSink>,
    actor: Actor,
    seat: String,
    per_call_limit: Option<Duration>,
}

impl FallbackProvider {
    pub fn new(
        links: Vec<FallbackLink>,
        audit: Arc<dyn AuditSink>,
        actor: Actor,
        seat: &str,
    ) -> FallbackProvider {
        FallbackProvider {
            links,
            audit,
            actor,
            seat: seat.to_string(),
            per_call_limit: None,
        }
    }

    /// Drop a link that has not answered within `limit` and switch (off
    /// unless set; 3.8 sets it from the step's limits).
    pub fn with_per_call_limit(mut self, limit: Duration) -> FallbackProvider {
        self.per_call_limit = Some(limit);
        self
    }
}

/// Why a link was left.
enum Switch {
    Error(ProviderError),
    Timeout(Duration),
    Refusal(ChatOutcome),
}

impl Switch {
    fn reason(&self) -> &'static str {
        match self {
            Switch::Error(_) => "error",
            Switch::Timeout(_) => "timeout",
            Switch::Refusal(_) => "refusal",
        }
    }

    /// The failure in words: never a response body (AD-25), redacted, one
    /// line, at most 300 characters.
    fn words(&self) -> String {
        let raw = match self {
            Switch::Error(ProviderError::Http { status, .. }) => {
                format!("the provider answered HTTP {status}")
            }
            Switch::Error(ProviderError::Egress(m)) => format!("network refused or failed: {m}"),
            // Review round 1, W2: a stream error's message is the server's
            // text; it never reaches the audit.
            Switch::Error(ProviderError::Protocol(_)) => {
                "the provider's stream reported an error".to_string()
            }
            // Never switched on; kept for completeness.
            Switch::Error(ProviderError::Unsupported { model, .. }) => {
                format!("the model {model} cannot read a file part")
            }
            Switch::Timeout(limit) => {
                format!("no answer within {} ms", limit.as_millis())
            }
            Switch::Refusal(_) => "the model refused".into(),
        };
        crate::common::audit_words(&raw, MAX_WORDS)
    }

    /// What the caller gets when this was the last link.
    fn into_result(self) -> Result<ChatOutcome, ProviderError> {
        match self {
            Switch::Error(e) => Err(e),
            Switch::Timeout(limit) => Err(ProviderError::Egress(format!(
                "no answer within {} ms",
                limit.as_millis()
            ))),
            Switch::Refusal(outcome) => Ok(outcome),
        }
    }
}

async fn attempt(
    link: &FallbackLink,
    request: ChatRequest,
    cancel: Arc<dyn CancelSignal>,
    sink: Arc<dyn EventSink>,
    limit: Option<Duration>,
) -> Result<Result<ChatOutcome, ProviderError>, Switch> {
    let call = link.provider.stream(request, cancel, sink);
    let result = match limit {
        // Dropping the future at the limit aborts its body.
        Some(limit) => match tokio::time::timeout(limit, call).await {
            Ok(r) => r,
            Err(_) => return Err(Switch::Timeout(limit)),
        },
        None => call.await,
    };
    match result {
        Ok(o) if o.stop == StopReason::Refusal => Err(Switch::Refusal(o)),
        Ok(o) => Ok(Ok(o)),
        Err(e @ ProviderError::Unsupported { .. }) => Ok(Err(e)),
        Err(e) => Err(Switch::Error(e)),
    }
}

impl LlmProvider for FallbackProvider {
    fn account_id(&self) -> String {
        self.links
            .first()
            .map(|l| l.account.clone())
            .unwrap_or_default()
    }

    fn capabilities(&self, model: &str) -> ModelCapabilities {
        self.links
            .first()
            .map(|l| l.provider.capabilities(model))
            .unwrap_or_default()
    }

    fn check_file_parts(&self, request: &ChatRequest) -> Result<(), ProviderError> {
        match self.links.first() {
            Some(l) => l.provider.check_file_parts(&ChatRequest {
                model: l.model.clone(),
                ..request.clone()
            }),
            None => Ok(()),
        }
    }

    fn stream(
        &self,
        request: ChatRequest,
        cancel: Arc<dyn CancelSignal>,
        sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        let links = self.links.clone();
        let audit = self.audit.clone();
        let actor = self.actor.clone();
        let seat = self.seat.clone();
        let limit = self.per_call_limit;
        Box::pin(async move {
            let mut last: Option<Switch> = None;
            for (i, link) in links.iter().enumerate() {
                if let Some(why) = last.take() {
                    let from = &links[i - 1];
                    audit.record(AuditEvent {
                        actor: actor.clone(),
                        action: FALLBACK_USED.into(),
                        target: seat.clone(),
                        outcome: "switched".into(),
                        hash: None,
                        args: BTreeMap::from([
                            ("from_account".into(), from.account.clone()),
                            ("from_model".into(), from.model.clone()),
                            ("to_account".into(), link.account.clone()),
                            ("to_model".into(), link.model.clone()),
                            ("reason".into(), why.reason().into()),
                            ("words".into(), why.words()),
                        ]),
                    });
                }
                let req = ChatRequest {
                    model: link.model.clone(),
                    ..request.clone()
                };
                match attempt(link, req, cancel.clone(), sink.clone(), limit).await {
                    Ok(done) => return done,
                    Err(why) => last = Some(why),
                }
            }
            match last {
                Some(why) => why.into_result(),
                None => Err(ProviderError::Protocol(
                    "the seat has no model to call".into(),
                )),
            }
        })
    }
}
