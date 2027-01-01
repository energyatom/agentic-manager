//! Pure domain for Agentic Manager: value types, `Actor`, content parts and the
//! port traits the application core drives (architecture AD-4, AD-5).
//!
//! This crate depends only on std, serde, thiserror, jiff and uuid. It has no IO
//! and no async runtime: ports return [`BoxFuture`] built from std types so that
//! adapters choose their own runtime.
//!
//! Story 3.6 (AD-4, AD-5, AD-21): the row-writer port's types in
//! `am_domain::rows` are owned (std, `uuid`, am-domain types), so no store,
//! SQLite or JSON-library type crosses the port; row data crosses as JSON
//! text.
//!
//! ```
//! use am_domain::Taint;
//! use am_domain::rows::{RowOp, RowWrite};
//! let row_id = uuid::Uuid::now_v7();
//! let insert = RowWrite {
//!     tool_call_id: String::from("tool-call-1"),
//!     step_run_id: String::from("step-run-1"),
//!     call_seq: 1,
//!     table_id: String::from("entries"),
//!     op: RowOp::Insert { row_id, data_json: String::from(r#"{"ref":"r-1"}"#) },
//!     taint: Taint::Clean,
//! };
//! let update = RowWrite {
//!     call_seq: 2,
//!     op: RowOp::Update { row_id, expected_version: 1_i64, patch_json: String::from("{}") },
//!     taint: Taint::Tainted,
//!     ..insert.clone()
//! };
//! assert_ne!(insert, update);
//! fn owned<T: Send + Sync + 'static>(_: &T) {}
//! owned(&insert);
//! ```
#![forbid(unsafe_code)]

pub mod actor;
pub mod audit;
pub mod capability;
pub mod chips;
pub mod clock;
pub mod config_history;
pub mod config_names;
pub mod content;
pub mod documents;
pub mod fence;
pub mod host;
pub mod inbox;
pub mod llm;
pub mod local;
pub mod mcp;
pub mod model_keys;
pub mod money;
pub mod net;
pub mod proposal;
pub mod redaction;
pub mod routing;
pub mod rows;
pub mod run_caps;
pub mod run_driver;
pub mod runtime;
pub mod secrets;
pub mod shell;
pub mod sources;
pub mod terminal;
pub mod text;
pub mod today;
pub mod tool_manifest;
pub mod week;
pub mod widening;
pub mod workspace;

use std::future::Future;
use std::pin::Pin;

/// A boxed, sendable, owned future: the return type of every async port method.
pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// A cancellation signal handed to adapters. The engine implements it over its
/// cancellation tree (AD-20); adapters only observe it.
pub trait CancelSignal: Send + Sync {
    /// True once cancellation was requested.
    fn is_cancelled(&self) -> bool;
    /// Resolves when cancellation is requested (immediately if it already was).
    fn cancelled(&self) -> BoxFuture<()>;
}

pub use actor::{Actor, HumanActor, REVIEWER_HAT};
pub use audit::{AuditEvent, AuditSink};
pub use clock::Clock;
pub use config_history::{
    AuditNote, ConfigHistory, HistoryEntry, HistoryError, HistoryKind, NewIntent, PendingIntent,
};
pub use config_names::{CONFIG_NAMES, config_name_in, config_name_of, is_config_bearing};
pub use content::{
    EngineResult, FileKind, FilePart, Instruction, RowShown, Taint, TrustedInput, UntrustedContent,
    UntrustedData,
};
pub use fence::FenceMarker;
pub use host::{HostPattern, HostPatternError};
pub use inbox::{Decision, InboxKind, QuestionChoice, StepStatus};
pub use llm::{
    ChatOutcome, ChatRequest, CheckedWindow, ErrorClass, EventSink, FileEstimate, FileInputs,
    FileLimits, FileMeasure, LlmProvider, Message, ModelCapabilities, OLLAMA_WORDS_MAX,
    OutputLimitField, Part, ProviderError, RawStreamSink, Role, StopReason, StreamEvent, ToolCall,
    ToolSpec, Usage, check_files,
};
pub use local::{
    ContextWindows, DEFAULT_CONTEXT_WINDOW, KnownWindow, LocalHealth, LocalModel, LocalModelKind,
    WindowRead, WindowSource,
};
pub use mcp::{McpClient, McpError, McpToolInfo};
pub use net::{
    AuthRef, AuthScheme, BodyChunks, Caller, EgressClient, EgressDirectory, EgressError, Endpoint,
    HttpMethod, HttpRequest, HttpResponse, reserved_local_account,
};
pub use run_driver::{
    DRIVER_STOPPED, DroppedFires, Fire, MissedFires, RunDriver, RunDriverError, RunStartRequest,
    RunStarted, StartSkipped, source_of_workflow, source_workflow,
};
pub use runtime::{
    IdentityError, MacId, ProjectId, ProjectIdentity, RootIdentity, RuntimeBase, RuntimeLayout,
    VolumeState,
};
pub use secrets::{SecretError, SecretStore, SecretString, check_account, check_value};
pub use sources::{
    Acquired, Acquisition, ClaimState, CleanupDone, CleanupPolicy, Connector, ExtractAs,
    ExtractRefused, Extracted, FetchRefused, FetchedPage, Fetcher, FileExtract, FileStamp,
    KeptCopy, LoadLimits, LoadedCleanup, MappedRow, PageCell, PageConnector, PageContent,
    PageExtract, PageLink, PageRead, PageRequest, PageRows, PageTable, Passed, RecordFiles,
    SourceSpec, SourceState, parse_record_label, record_label,
};
pub use terminal::{Terminal, TerminalError};
pub use tool_manifest::ToolRunner;
pub use workspace::{Access, GrantRoot, PathError, WorkspacePath};
