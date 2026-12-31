//! Pithpad core: local note storage and keyword search.
//!
//! Everything lives in one SQLite file. Full-text search uses SQLite's FTS5,
//! kept in sync with the `notes` table by triggers. Later milestones add
//! embeddings (semantic search) and the on-device LLM on top of this crate.
//! This crate stores and ranks vectors but never computes them: the app
//! passes in vectors from `pithpad-ai`, which keeps these tests fast.

mod capture;
mod error;
mod history;
mod images;
mod index;
mod model;
mod plain;
mod query;
mod store;
mod tags;

pub use capture::{split_capture, Capture};
pub use error::{Error, Result};
pub use history::{TRASH_DAYS, VERSION_GAP_MS, VERSION_LIMIT};
pub use images::{image_names, is_image_name, strip_images, IMAGE_DIR, IMAGE_EXTENSIONS};
pub use index::{content_hash, embedding_text, MIN_SIMILARITY};
pub use model::{
    AskSource, ChunkVector, IndexStatus, MatchKind, Note, NoteSummary, NoteUpdate, NoteVersion,
    PendingEmbedding, RelatedNote, SearchHit, SearchMode, TagCount, TrashedNote, VersionInfo,
};
pub use store::Store;

/// Marks the start of a matched term inside [`SearchHit`] snippets and titles.
pub const MARK_START: char = '\u{2}';
/// Marks the end of a matched term inside [`SearchHit`] snippets and titles.
pub const MARK_END: char = '\u{3}';
