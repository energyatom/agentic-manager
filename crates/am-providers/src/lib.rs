//! Own thin `LlmProvider` adapters (AD-5): Anthropic Messages and
//! OpenAI-chat-compatible (LM Studio, any compatible endpoint), both
//! streaming SSE over `am-net`'s `EgressClient`; Ollama's native chat API
//! for `local-ollama` ([`ollama_native`], story 4.20: NDJSON, `num_ctx`); and local discovery
//! ([`local`], story 2.4): the models LM Studio and Ollama on this Mac
//! serve, with each loaded context window. Since story 3.8 the engine
//! drives a seat's fallback links itself (story 2.6's wrapper is retired).
//!
//! File parts (AD-31): each adapter maps a `FilePart` to its provider's native
//! input or refuses it with `ProviderError::Unsupported` before any byte is
//! sent. No adapter converts a file.
#![forbid(unsafe_code)]

pub mod anthropic;
mod common;
pub mod error_words;
pub mod local;
pub mod ollama_native;
pub mod openai_compat;
pub mod openai_responses;
pub mod sse;

pub use anthropic::AnthropicProvider;
pub use common::render_untrusted_text;
pub use ollama_native::OllamaNativeProvider;
pub use openai_compat::OpenAiCompatProvider;
