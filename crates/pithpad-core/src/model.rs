use serde::{Deserialize, Serialize};

/// A full note, as shown in the editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub pinned: bool,
    /// Unix time in milliseconds.
    pub created_at: i64,
    /// Unix time in milliseconds.
    pub updated_at: i64,
    /// When it was moved to the trash (Unix ms); `None` for a live note.
    #[serde(default)]
    pub deleted_at: Option<i64>,
}

/// A note in the trash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashedNote {
    pub note: NoteSummary,
    /// Unix time in milliseconds.
    pub deleted_at: i64,
    /// When it will be deleted for good (Unix ms).
    pub purge_at: i64,
}

/// One earlier state of a note, as listed in its history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionInfo {
    pub id: i64,
    /// Unix time in milliseconds.
    pub saved_at: i64,
    /// Why it was kept: `edit`, `ai` (before an AI result was added) or
    /// `restore` (before an older version was restored).
    pub reason: String,
    /// Words in the text, counted like the editor's footer.
    pub words: i64,
}

/// An earlier state of a note, in full.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteVersion {
    pub id: i64,
    pub note_id: i64,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub saved_at: i64,
    pub reason: String,
}

/// A note as shown in lists: no full body, just a one-line preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteSummary {
    pub id: i64,
    pub title: String,
    pub preview: String,
    pub tags: Vec<String>,
    pub pinned: bool,
    pub updated_at: i64,
}

/// A partial update. Fields left as `None` are not changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteUpdate {
    pub title: Option<String>,
    pub body: Option<String>,
    pub tags: Option<Vec<String>>,
    pub pinned: Option<bool>,
}

/// One keyword search result.
///
/// `title_marked` and `snippet` contain the raw note text with matched terms
/// wrapped in [`crate::MARK_START`] and [`crate::MARK_END`]. The UI escapes the
/// text first and then turns the markers into highlights.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub note: NoteSummary,
    pub title_marked: String,
    pub snippet: String,
    /// Higher is better. Negated bm25 for word search; a fused rank score
    /// for combined search. Only comparable within one result list.
    pub score: f64,
    pub matched_by: MatchKind,
    /// Cosine similarity of the best-matching chunk, when meaning was used.
    pub similarity: Option<f32>,
}

/// Why a note is in the results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchKind {
    Words,
    Meaning,
    Both,
}

/// Which rankings a search uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchMode {
    /// Keyword and meaning rankings fused (falls back to words alone
    /// while no embedding model is loaded).
    #[default]
    Hybrid,
    Meaning,
    Words,
}

/// A note that needs (re-)embedding, with the exact text to embed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingEmbedding {
    pub id: i64,
    pub text: String,
    /// The note version this text comes from; a save checks it is current.
    pub source_updated_at: i64,
}

/// One embedded chunk of a note, as produced by the embedding model.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkVector {
    /// Byte range in the embedded text.
    pub start: usize,
    pub end: usize,
    /// Unit-length vector.
    pub vector: Vec<f32>,
}

/// A note similar in meaning to another one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelatedNote {
    pub note: NoteSummary,
    pub similarity: f32,
}

/// A note handed to the writing model to answer a question, with the
/// passages of it that matched.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AskSource {
    pub note: NoteSummary,
    /// The note's best-matching sentences, in reading order, joined by " … ";
    /// the whole note when it is short.
    pub excerpt: String,
    /// Best chunk similarity, when found by meaning.
    pub similarity: Option<f32>,
}

/// How much of the vault is indexed for search by meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexStatus {
    pub indexed: i64,
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagCount {
    pub tag: String,
    pub count: i64,
}
