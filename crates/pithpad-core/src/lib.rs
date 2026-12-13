//! Pithpad core: local note storage and keyword search.
//!
//! Everything lives in one SQLite file. Full-text search uses SQLite's FTS5,
//! kept in sync with the `notes` table by triggers. Later milestones add
//! embeddings (semantic search) and the on-device LLM on top of this crate.
//! This crate stores and ranks vectors but never computes them: the app
//! passes in vectors from `pithpad-ai`, which keeps these tests fast.

mod error;
mod index;
mod model;
mod plain;
mod query;
mod store;
mod tags;

pub use error::{Error, Result};
pub use index::{content_hash, embedding_text, MIN_SIMILARITY};
pub use model::{
    AskSource, ChunkVector, IndexStatus, MatchKind, Note, NoteSummary, NoteUpdate,
    PendingEmbedding, RelatedNote, SearchHit, SearchMode, TagCount,
};
pub use store::Store;

/// Marks the start of a matched term inside [`SearchHit`] snippets and titles.
pub const MARK_START: char = '\u{2}';
/// Marks the end of a matched term inside [`SearchHit`] snippets and titles.
pub const MARK_END: char = '\u{3}';
