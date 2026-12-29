//! Connector adapters (AD-39). Story 4.7: the `local-repository`
//! connector, a Source's drop folder. Story 12.1: the `http-reader`
//! connector, a Source's web pages, over the one [`HttpFetcher`].
#![forbid(unsafe_code)]

pub mod fetcher;
pub mod http_reader;
pub mod local_repository;
pub mod mapping;
pub mod robots;

pub use fetcher::{HostPace, HostTurn, Hosts, HttpFetcher};
pub use http_reader::{HttpReader, HttpSource};
pub use local_repository::{LocalRepository, RecordCopies};
