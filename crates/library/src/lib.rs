//! The local media library.
//!
//! Files stay where they are. The library stores metadata, a content
//! [`Fingerprint`] for relinking, and paths to cached thumbnails and proxies
//! in a SQLite [`Catalogue`].

#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod cache;
pub mod catalogue;
pub mod error;
pub mod fingerprint;
pub mod import;
pub mod library;
pub mod organise;
pub mod query;
pub mod record;
mod schema;
mod sharpness;

pub use cache::ThumbCache;
pub use catalogue::{Added, Catalogue};
pub use error::LibraryError;
pub use fingerprint::Fingerprint;
pub use import::{Candidate, enumerate};
pub use library::{Library, LibraryEvent, ThumbRequest, now_ms};
pub use organise::{DeletedFolder, WatchedRoot};
pub use query::{FolderScope, Query, Sort};
pub use record::{
    CloudState, Folder, FolderId, MediaRecord, NewMedia, Organise, ProbeState, TAG_COLORS, Tag,
    TagId, ThumbLevel, ThumbRecord,
};
