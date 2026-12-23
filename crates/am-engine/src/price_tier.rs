//! The prompt length a model's one shipped price holds for (story 4.50;
//! owner, 2026-12-23, register DR-183). The price file has one price per
//! model, and these two models cost more for the whole request past a prompt
//! length, so a longer call would be reserved and settled below what it
//! costs. The engine refuses it before anything is reserved or sent, until
//! the price file holds tiers (register DR-428).

use am_domain::local::thousands;
use am_domain::{ChatRequest, FileKind};

/// Model and the most prompt tokens its base price covers, from the
/// providers' price pages (`templates/prices.yaml` names them).
const BASE_PRICE_LIMITS: [(&str, u64); 2] =
    [("claude-haiku-5-5", 100_000), ("gpt-6.1-terra", 272_000)];

/// Why `request` is, or may be, past its model's base price, as the words
/// after the model's display name; `None` when it is not.
///
/// Text (a text file too) is counted as the window check counts it
/// (`count::window_tokens`: 2.4 bytes a token, margin included). That is an
/// estimate: ordinary text counts high, but denser text could pass a little
/// over the limit. Any other file is billed by its pages or pixels, which
/// its bytes do not tell and the engine never reads (AD-13, AD-30), so a
/// request holding one is refused rather than guessed low (DR-428).
pub(crate) fn refusal(request: &ChatRequest) -> Option<String> {
    let (_, limit) = BASE_PRICE_LIMITS
        .into_iter()
        .find(|(model, _)| *model == request.model)?;
    if request
        .file_parts()
        .iter()
        .any(|(_, media_type)| FileKind::of(media_type) != FileKind::Text)
    {
        return Some(format!(
            "was not called: its prompt holds a file whose tokens the app cannot count, so it may be over its limit of {} prompt tokens (a longer one costs more than the price file says); nothing was sent",
            thousands(limit)
        ));
    }
    let counted = crate::count::window_tokens(request);
    (counted > limit).then(|| {
        format!(
            "was not called: its prompt counts as about {} tokens, over its limit of {} prompt tokens (a longer one costs more than the price file says); nothing was sent",
            thousands(counted),
            thousands(limit)
        )
    })
}
