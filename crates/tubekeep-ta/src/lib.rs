//! Moving from TubeArchivist (docs/MIGRATION.md).
//!
//! 1. [`export`] copies TA's Elasticsearch index into a dump folder: read-only, TA keeps running.
//! 2. [`import()`] turns the dump plus TA's media and cache folders into tubekeep's library: every video in
//!    tubekeep's layout (hard links by default, so the bytes are not copied and TA's own files stay where they
//!    are), its subtitles, thumbnail, comments, SponsorBlock segments and votes, watched state, the
//!    subscriptions, the queue and ignore list, and the settings that have an equivalent.
//!
//! Running it again imports only what is not in the library yet.

pub mod convert;
pub mod dump;
mod import;

pub use dump::{Dump, Es, INDICES, export};
pub use import::{How, Options, Report, Source, import};

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum TaError {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("Elasticsearch: {0}")]
    Es(String),
    #[error("dump: {0}")]
    Dump(String),
    #[error(transparent)]
    Store(#[from] tubekeep_store::StoreError),
    #[error(transparent)]
    Files(#[from] tubekeep_files::FilesError),
    /// Hard links need TA's media folder and the library on one filesystem.
    #[error(
        "{0} and the library are on different filesystems, so the video cannot be hard-linked; put the library on \
         the same filesystem, or pass --copy (which needs as much free space again)"
    )]
    CrossDevice(PathBuf),
}

#[cfg(test)]
mod tests;
