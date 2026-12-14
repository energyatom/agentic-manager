//! Connector adapters (AD-39). Story 4.7: the `local-repository`
//! connector, a Source's drop folder.
#![forbid(unsafe_code)]

pub mod local_repository;

pub use local_repository::{LocalRepository, RecordCopies};
