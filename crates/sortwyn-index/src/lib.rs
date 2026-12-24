//! Sortwyn file index: every file and folder of one or more volumes, kept as compact columns,
//! searchable in milliseconds.
//!
//! Sources: raw NTFS `$MFT` (fast, needs admin) or a plain folder walk (any file system, no admin).
//! The index only reads: nothing in this crate changes a file.

pub mod index;
pub mod ntfs;
pub mod query;
pub mod snapshot;
pub mod time;
pub mod usn;
pub mod walk;

pub use index::{Change, Entry, Index, IndexBuilder, VolumeInfo, FLAG_DELETED, FLAG_DIR, FLAG_HIDDEN, FLAG_SYSTEM};
pub use query::{Query, QueryError, SearchOptions, SortBy};
