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
