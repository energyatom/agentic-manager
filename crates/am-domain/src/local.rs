//! What local discovery found on a reserved local Account's server (story
//! 2.4, R2, AD-31): LM Studio at `127.0.0.1:1234` and Ollama at
//! `127.0.0.1:11434`. Plain values, no trait and no IO: `am_providers::local`
//! builds them, `agentic accounts list` and `test` show them, and nothing
//! stores them. Every id and window here was read from whatever answers on
//! the port (untrusted text): an id is kept only when it is printable and
//! short, and a window only in range (`am_providers::local`'s limits).

/// What a server's model is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalModelKind {
    /// A chat model: LM Studio's `llm`, and every model Ollama has pulled
    /// but an embedding one.
    Chat,
    /// LM Studio's `embedding`, or an Ollama model whose `capabilities`
    /// hold `embedding` and not `completion`: not used for chat.
    Embedding,
    /// Any other type, or none (LM Studio's `decision`, say): not used for
    /// chat.
    Other,
}

/// One model a local server lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalModel {
    pub id: String,
    pub kind: LocalModelKind,
    /// One entry for each loaded instance: its context window, or `None`
    /// when the server reports none in range. Empty: not loaded.
    pub loaded_contexts: Vec<Option<u32>>,
    /// The largest window the model allows, when the server says (LM
    /// Studio's `max_context_length`; Ollama gives none).
    pub max_context: Option<u32>,
    /// The id of its first loaded instance, when the server gives one that
    /// is a valid id (LM Studio's `loaded_instances[0].id`; Ollama gives
    /// none): what a call to the loaded model names. `id` is what is shown.
    pub instance_id: Option<String>,
    /// Whether the model calls tools, when the server says (Ollama's
    /// `capabilities` holding `tools`; LM Studio's
    /// `capabilities.trained_for_tool_use`). `None`: the server said nothing.
    pub tools: Option<bool>,
    /// Whether the model thinks before it answers (Ollama's `thinking`; LM
    /// Studio's `capabilities.reasoning`).
    pub thinks: Option<bool>,
    /// Whether the model reads images (Ollama's `vision`; LM Studio's
    /// `capabilities.vision`).
    pub vision: Option<bool>,
}

impl LocalModel {
    /// True when at least one instance is loaded.
    pub fn is_loaded(&self) -> bool {
        !self.loaded_contexts.is_empty()
    }

    /// The model id a call names: its loaded instance's, or its own.
    pub fn call_id(&self) -> &str {
        self.instance_id.as_deref().unwrap_or(&self.id)
    }
}

/// A reserved local Account's server as discovery found it, now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalHealth {
    /// The server answered with its model list.
    Healthy {
        /// The models kept, in the server's order, at most the limit.
        models: Vec<LocalModel>,
        /// Models past the limit, counted and not kept.
        more: usize,
        /// Entries whose id was not printable, empty, missing or too long:
        /// dropped and counted.
        dropped: usize,
    },
    /// Nothing answered, or not as the server, in words. Never a body.
    Unhealthy { why: String },
}

/// The window assumed when nothing better is known, and the most any
/// window not reported as loaded may be (epic 3 story 10; owner, second
/// round, 2026-12-01: "never a larger guess").
pub const DEFAULT_CONTEXT_WINDOW: u32 = 4_096;

/// Where a local model's context window came from (story 3.10, plan D12):
/// the owner's chain, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowSource {
    /// The server reports the model loaded, at this window.
    Loaded,
    /// The model was not loaded; the server was asked to load it, then
    /// reported this window.
    LoadedOnDemand,
    /// The load was impossible. LM Studio: its per-model maximum, capped at
    /// [`DEFAULT_CONTEXT_WINDOW`]. Ollama (story 4.20): the window it was to
    /// be loaded at (its default window, at most its maximum), which its
    /// call sends as `num_ctx`.
    Provider,
    /// No provider maximum: `models/capabilities.yaml` `context_window`,
    /// capped at [`DEFAULT_CONTEXT_WINDOW`].
    Capabilities,
    /// Nothing known: [`DEFAULT_CONTEXT_WINDOW`] (Ollama, story 4.20: also a
    /// model with no maximum, loaded at it).
    Default,
}

impl WindowSource {
    pub const ALL: [WindowSource; 5] = [
        WindowSource::Loaded,
        WindowSource::LoadedOnDemand,
        WindowSource::Provider,
        WindowSource::Capabilities,
        WindowSource::Default,
    ];

    /// The source as the journal spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            WindowSource::Loaded => "loaded",
            WindowSource::LoadedOnDemand => "loaded_on_demand",
            WindowSource::Provider => "provider",
            WindowSource::Capabilities => "capabilities",
            WindowSource::Default => "default",
        }
    }

    /// The source spelled exactly `s`, if it is one.
    pub fn parse(s: &str) -> Option<WindowSource> {
        WindowSource::ALL.into_iter().find(|w| w.as_str() == s)
    }

    /// How a Question names where its window came from (plan D15).
    pub fn words(self) -> &'static str {
        match self {
            WindowSource::Loaded => "its loaded window",
            WindowSource::LoadedOnDemand => "its window once loaded for this step",
            WindowSource::Provider => {
                "a capped window as it could not be loaded (on LM Studio its maximum, 4,096 at most; on Ollama its default window, at most its maximum)"
            }
            WindowSource::Capabilities => {
                "your models/capabilities.yaml, capped at 4,096, as it could not be loaded"
            }
            WindowSource::Default => "the default of 4,096 tokens, as its real window is not known",
        }
    }
}

/// A window a call is checked against: its size, where it came from and,
/// for any source but a loaded one that agrees with the declared window, a
/// one-line warning in the engine's words (never a response body).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownWindow {
    pub tokens: u32,
    pub source: WindowSource,
    pub warning: Option<String>,
    /// Story 3.13 (AD-31, owner 2026-12-04): the server's own listing, read
    /// with this window, says the model thinks ([`LocalModel::thinks`] is
    /// `Some(true)`). Unknown, unlisted or not answering: `false`.
    pub thinks: bool,
}

/// What reading a link's window gave (story 3.10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowRead {
    /// Not a reserved local Account: nothing is checked (AD-31).
    NotChecked,
    /// The window the call is checked against.
    Known(KnownWindow),
    /// The server does not answer and nothing is declared (owner Q4): no
    /// call; the words say why.
    Refused(String),
}

/// The context-window port (story 3.10): the engine asks it before each try
/// on a link. am-app implements it over `am_providers::local::context_window`.
pub trait ContextWindows: Send + Sync {
    /// The window of `model` on `account`, read now.
    fn window(&self, account: String, model: String) -> crate::BoxFuture<WindowRead>;
}

/// A count as the words show it: `4,096`, `262,144`.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_grouped_and_sources_round_trip() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(4096), "4,096");
        assert_eq!(thousands(262_144), "262,144");
        assert_eq!(thousands(1_000_000), "1,000,000");
        for s in WindowSource::ALL {
            assert_eq!(WindowSource::parse(s.as_str()), Some(s));
        }
    }
}
