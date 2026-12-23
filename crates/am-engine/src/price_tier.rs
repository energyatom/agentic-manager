//! The prompt length a model's one shipped price holds for (story 4.50;
//! owner, 2026-12-23, register DR-183). The price file has one price per
//! model, and these two models cost more for the whole request past a prompt
//! length, so a longer call would be reserved and settled below what it
//! costs. The engine refuses it before anything is reserved or sent, until
//! the price file holds tiers (register DR-428).

use am_domain::ChatRequest;
use am_domain::local::thousands;

/// Model and the most prompt tokens its base price covers, from the
/// providers' price pages (`templates/prices.yaml` names them).
const BASE_PRICE_LIMITS: [(&str, u64); 2] =
    [("claude-haiku-5-5", 100_000), ("gpt-6.1-terra", 272_000)];

/// Why `request` is past its model's base price, as the words after the
/// model's display name; `None` when it is not. It is counted as the window
/// check counts (`count::window_tokens`, with its margin), so an uncertain
/// count refuses rather than under-states the cost. A file part counts by
/// its bytes, as its reservation does (DR-180).
pub(crate) fn refusal(request: &ChatRequest) -> Option<String> {
    let (_, limit) = BASE_PRICE_LIMITS
        .into_iter()
        .find(|(model, _)| *model == request.model)?;
    let counted = crate::count::window_tokens(request);
    (counted > limit).then(|| {
        format!(
            "was not called: its prompt counts as about {} tokens, over its limit of {} prompt tokens (a longer one costs more than the price file says); nothing was sent",
            thousands(counted),
            thousands(limit)
        )
    })
}
