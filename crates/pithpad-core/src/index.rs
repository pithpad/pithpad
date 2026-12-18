//! Search by meaning: storing note embeddings, finding the nearest notes, and
//! fusing that ranking with keyword search.
//!
//! Vectors come from outside (the app runs the model); here they are only
//! stored, compared and ranked. All vectors are unit length, so the dot
//! product is the cosine similarity.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, OptionalExtension};

use crate::error::Result;
use crate::images::strip_images;
use crate::model::{
    AskSource, ChunkVector, IndexStatus, MatchKind, NoteSummary, PendingEmbedding, RelatedNote,
    SearchHit, SearchMode,
};
use crate::store::{preview, summary_from_row, Store};
use crate::tags;

/// Below this cosine similarity a note is not shown as a match by meaning.
/// Measured with all-MiniLM-L6-v2: related notes score about 0.35-0.40,
/// unrelated ones under 0.16.
pub const MIN_SIMILARITY: f32 = 0.25;

/// Reciprocal-rank-fusion constant: the usual 60 keeps one list's top hit
/// from drowning out agreement between both lists.
const RRF_K: f64 = 60.0;
/// How many candidates each ranking contributes before fusion.
const CANDIDATES: usize = 50;
const SNIPPET_CHARS: usize = 180;

/// The exact text embedded for a note. Chunk byte ranges refer to it.
/// Images are left out: the AI never sees them.
pub fn embedding_text(title: &str, body: &str) -> String {
    let body = &strip_images(body);
    match (title.trim().is_empty(), body.trim().is_empty()) {
        (true, _) => body.to_string(),
        (false, true) => title.to_string(),
        (false, false) => format!("{title}\n\n{body}"),
    }
}

/// A stable 64-bit FNV-1a hash of the text, as hex. Used to skip
/// re-embedding when only tags or pinning changed.
pub fn content_hash(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// id, title, body, updated_at, indexed model, indexed content hash.
type PendingRow = (i64, String, String, i64, Option<String>, Option<String>);

/// Every chunk vector of one model, in one flat array for fast scanning.
pub(crate) struct VectorCache {
    model: String,
    dims: usize,
    chunks: Vec<ChunkRef>,
    data: Vec<f32>,
}

struct ChunkRef {
    note_id: i64,
    start: usize,
    end: usize,
}

/// The best-matching chunk of one note.
#[derive(Debug, Clone, Copy)]
struct Nearest {
    note_id: i64,
    similarity: f32,
    start: usize,
    end: usize,
}

impl Store {
    /// The next notes whose embedding is missing or out of date, newest
    /// edits first. Notes whose text did not change since they were embedded
    /// (a tag edit, say) are marked current here and not returned.
    pub fn next_to_embed(&mut self, model: &str, limit: usize) -> Result<Vec<PendingEmbedding>> {
        loop {
            let rows: Vec<PendingRow> = {
                let mut stmt = self.conn.prepare(
                    "SELECT n.id, n.title, n.body, n.updated_at, i.model, i.content_hash
                     FROM notes n LEFT JOIN note_index i ON i.note_id = n.id
                     WHERE n.deleted_at IS NULL
                       AND (i.note_id IS NULL OR i.model != ?1 OR i.source_updated_at != n.updated_at)
                     ORDER BY n.updated_at DESC, n.id DESC
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![model, (limit * 4) as i64], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            if rows.is_empty() {
                return Ok(Vec::new());
            }
            let mut pending = Vec::new();
            for (id, title, body, updated_at, old_model, old_hash) in rows {
                let text = embedding_text(&title, &body);
                let unchanged = old_model.as_deref() == Some(model)
                    && old_hash.as_deref() == Some(content_hash(&text).as_str());
                if unchanged {
                    self.conn.execute(
                        "UPDATE note_index SET source_updated_at = ?2 WHERE note_id = ?1",
                        params![id, updated_at],
                    )?;
                } else if pending.len() < limit {
                    pending.push(PendingEmbedding {
                        id,
                        text,
                        source_updated_at: updated_at,
                    });
                }
            }
            if !pending.is_empty() {
                return Ok(pending);
            }
            // Everything in that batch only needed marking; look again.
        }
    }

    /// Stores a note's chunk vectors. Returns `false` (and stores nothing)
    /// when the note was edited or deleted while it was being embedded; it
    /// will come back from [`Store::next_to_embed`].
    pub fn save_embedding(
        &mut self,
        model: &str,
        job: &PendingEmbedding,
        chunks: &[ChunkVector],
    ) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let current: Option<i64> = tx
            .query_row(
                "SELECT updated_at FROM notes WHERE id = ?1",
                [job.id],
                |r| r.get(0),
            )
            .optional()?;
        if current != Some(job.source_updated_at) {
            return Ok(false);
        }
        tx.execute("DELETE FROM note_chunks WHERE note_id = ?1", [job.id])?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO note_chunks (note_id, ix, start, \"end\", vector) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (ix, c) in chunks.iter().enumerate() {
                insert.execute(params![
                    job.id,
                    ix as i64,
                    c.start as i64,
                    c.end as i64,
                    to_blob(&c.vector)
                ])?;
            }
        }
        tx.execute(
            "INSERT INTO note_index (note_id, model, content_hash, source_updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(note_id) DO UPDATE SET
                model = excluded.model, content_hash = excluded.content_hash,
                source_updated_at = excluded.source_updated_at",
            params![
                job.id,
                model,
                content_hash(&job.text),
                job.source_updated_at
            ],
        )?;
        tx.commit()?;
        self.vectors.replace(None);
        Ok(true)
    }

    /// How many notes are indexed with `model` and up to date.
    pub fn index_status(&self, model: &str) -> Result<IndexStatus> {
        Ok(self.conn.query_row(
            "SELECT (SELECT count(*) FROM notes n JOIN note_index i ON i.note_id = n.id
                     WHERE i.model = ?1 AND i.source_updated_at = n.updated_at
                       AND n.deleted_at IS NULL),
                    (SELECT count(*) FROM notes WHERE deleted_at IS NULL)",
            [model],
            |r| {
                Ok(IndexStatus {
                    indexed: r.get(0)?,
                    total: r.get(1)?,
                })
            },
        )?)
    }

    /// Forgets every stored vector, so every note is embedded again.
    pub fn clear_index(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM note_chunks", [])?;
        tx.execute("DELETE FROM note_index", [])?;
        tx.commit()?;
        self.vectors.replace(None);
        Ok(())
    }

    /// Sets the meaning cut-offs for search and for related notes (both
    /// default to [`MIN_SIMILARITY`], tuned for MiniLM).
    pub fn set_min_similarity(&self, search: f32, related: f32) {
        self.min_similarity.set(search);
        self.related_similarity.set(related);
    }

    /// Sources for answering `input`: the `limit` best notes by hybrid
    /// search, each with its best-matching sentences (at most
    /// `chars_per_note` characters). A note shorter than that goes in whole.
    pub fn ask_sources(
        &self,
        input: &str,
        query_vector: Option<&[f32]>,
        model: &str,
        limit: usize,
        chars_per_note: usize,
    ) -> Result<Vec<AskSource>> {
        let hits =
            self.hybrid_search(input, query_vector, model, SearchMode::Hybrid, None, limit)?;
        let mut out = Vec::with_capacity(hits.len());
        for hit in hits {
            let id = hit.note.id;
            let (title, body): (String, String) =
                self.conn
                    .query_row("SELECT title, body FROM notes WHERE id = ?1", [id], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })?;
            let body = strip_images(&body);
            let text = embedding_text(&title, &body);
            let excerpt = if text.chars().count() <= chars_per_note {
                // Whole: the body (the title travels with the source).
                if body.trim().is_empty() {
                    title.trim()
                } else {
                    body.trim()
                }
                .to_string()
            } else {
                let ranges = match query_vector {
                    Some(q) => self.best_ranges(model, id, q, &text, chars_per_note)?,
                    None => Vec::new(),
                };
                if ranges.is_empty() {
                    // Found by words only: the start of the note.
                    let cut: String = text.chars().take(chars_per_note).collect();
                    format!("{}…", cut.trim_end())
                } else {
                    // Each piece keeps its own lines: joined into one, a
                    // checklist item ran into the quote after it, and the
                    // writing model missed the fact in it.
                    ranges
                        .iter()
                        .filter_map(|&(a, b)| text.get(a..b))
                        .map(keep_lines)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n…\n")
                }
            };
            out.push(AskSource {
                note: hit.note,
                excerpt,
                similarity: hit.similarity,
            });
        }
        Ok(out)
    }

    /// Byte ranges of the chunks of note `id` most similar to `query`,
    /// skipping the whole-note chunk: the best one, then others above the
    /// cut-off, up to `budget` characters; merged
    /// where they overlap and sorted into reading order.
    fn best_ranges(
        &self,
        model: &str,
        id: i64,
        query: &[f32],
        text: &str,
        budget: usize,
    ) -> Result<Vec<(usize, usize)>> {
        self.ensure_vectors(model)?;
        let cache = self.vectors.borrow();
        let Some(cache) = cache.as_ref().filter(|c| c.dims == query.len()) else {
            return Ok(Vec::new());
        };
        let mut scored: Vec<(f32, usize, usize)> = cache
            .chunks
            .iter()
            .enumerate()
            .filter(|(_, c)| c.note_id == id)
            .skip(1) // the first chunk is the whole note
            .map(|(i, c)| {
                (
                    dot(query, &cache.data[i * cache.dims..(i + 1) * cache.dims]),
                    c.start,
                    c.end,
                )
            })
            .filter(|&(_, a, b)| {
                b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b)
            })
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut picked: Vec<(usize, usize)> = Vec::new();
        let mut used = 0;
        let cut = self.min_similarity.get();
        for (sim, a, b) in scored {
            let len = text[a..b].chars().count();
            // Always the best sentence; others only if they match too.
            if !picked.is_empty() && (sim < cut || used + len > budget) {
                continue;
            }
            used += len;
            picked.push((a, b));
        }
        picked.sort();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (a, b) in picked {
            match merged.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        Ok(merged)
    }

    /// Notes closest in meaning to `query` (a unit vector from the same
    /// model), best first, at or above the cut-off.
    pub fn search_by_meaning(
        &self,
        model: &str,
        query: &[f32],
        tag: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let allowed = self.tag_filter(tag)?;
        let cut = self.min_similarity.get();
        let nearest = self.nearest(model, query, None, allowed.as_ref(), limit, cut)?;
        nearest
            .into_iter()
            .map(|n| {
                let (note, snippet) = self.summary_with_passage(n)?;
                Ok(SearchHit {
                    title_marked: note.title.clone(),
                    note,
                    snippet,
                    score: f64::from(n.similarity),
                    matched_by: MatchKind::Meaning,
                    similarity: Some(n.similarity),
                })
            })
            .collect()
    }

    /// One search box, three behaviours. `query_vector` is the embedded
    /// query, or `None` while the model is not ready: then every mode but
    /// `Meaning` falls back to keyword search, and `Meaning` finds nothing.
    pub fn hybrid_search(
        &self,
        input: &str,
        query_vector: Option<&[f32]>,
        model: &str,
        mode: SearchMode,
        tag: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let meaning = |n| match query_vector {
            Some(q) if !input.trim().is_empty() => self.search_by_meaning(model, q, tag, n),
            _ => Ok(Vec::new()),
        };
        match mode {
            SearchMode::Words => self.search(input, tag, limit),
            SearchMode::Meaning => meaning(limit),
            SearchMode::Hybrid => Ok(fuse(
                self.search(input, tag, CANDIDATES)?,
                meaning(CANDIDATES)?,
                limit,
            )),
        }
    }

    /// Notes closest in meaning to note `id` (its chunks averaged), best first.
    pub fn related_notes(&self, model: &str, id: i64, limit: usize) -> Result<Vec<RelatedNote>> {
        self.ensure_vectors(model)?;
        let centroid = {
            let cache = self.vectors.borrow();
            let Some(cache) = cache.as_ref() else {
                return Ok(Vec::new());
            };
            let mut sum = vec![0f32; cache.dims];
            for (i, c) in cache.chunks.iter().enumerate() {
                if c.note_id == id {
                    let v = &cache.data[i * cache.dims..(i + 1) * cache.dims];
                    sum.iter_mut().zip(v).for_each(|(s, x)| *s += x);
                }
            }
            let norm = sum.iter().map(|x| x * x).sum::<f32>().sqrt();
            if norm == 0.0 {
                return Ok(Vec::new()); // not indexed yet, or empty
            }
            sum.iter_mut().for_each(|x| *x /= norm);
            sum
        };
        let cut = self.related_similarity.get();
        self.nearest(model, &centroid, Some(id), None, limit, cut)?
            .into_iter()
            .map(|n| {
                Ok(RelatedNote {
                    note: self.summary_with_passage(n)?.0,
                    similarity: n.similarity,
                })
            })
            .collect()
    }

    /// Best chunk per note, best notes first.
    fn nearest(
        &self,
        model: &str,
        query: &[f32],
        exclude: Option<i64>,
        allowed: Option<&HashSet<i64>>,
        limit: usize,
        cut: f32,
    ) -> Result<Vec<Nearest>> {
        self.ensure_vectors(model)?;
        let cache = self.vectors.borrow();
        let Some(cache) = cache.as_ref().filter(|c| c.dims == query.len()) else {
            return Ok(Vec::new());
        };
        let mut best: HashMap<i64, Nearest> = HashMap::new();
        for (i, c) in cache.chunks.iter().enumerate() {
            if Some(c.note_id) == exclude || allowed.is_some_and(|a| !a.contains(&c.note_id)) {
                continue;
            }
            let similarity = dot(query, &cache.data[i * cache.dims..(i + 1) * cache.dims]);
            if similarity < cut {
                continue;
            }
            let entry = best.entry(c.note_id).or_insert(Nearest {
                note_id: c.note_id,
                similarity: f32::MIN,
                start: 0,
                end: 0,
            });
            if similarity > entry.similarity {
                *entry = Nearest {
                    note_id: c.note_id,
                    similarity,
                    start: c.start,
                    end: c.end,
                };
            }
        }
        let mut out: Vec<Nearest> = best.into_values().collect();
        out.sort_by(|a, b| {
            b.similarity
                .total_cmp(&a.similarity)
                .then(a.note_id.cmp(&b.note_id))
        });
        out.truncate(limit);
        Ok(out)
    }

    fn ensure_vectors(&self, model: &str) -> Result<()> {
        if self
            .vectors
            .borrow()
            .as_ref()
            .is_some_and(|c| c.model == model)
        {
            return Ok(());
        }
        let mut stmt = self.conn.prepare(
            "SELECT c.note_id, c.start, c.\"end\", c.vector
             FROM note_chunks c JOIN note_index i ON i.note_id = c.note_id
             WHERE i.model = ?1 ORDER BY c.note_id, c.ix",
        )?;
        let mut cache = VectorCache {
            model: model.to_string(),
            dims: 0,
            chunks: Vec::new(),
            data: Vec::new(),
        };
        let mut rows = stmt.query([model])?;
        while let Some(r) = rows.next()? {
            let blob: Vec<u8> = r.get(3)?;
            let v = from_blob(&blob);
            if cache.dims == 0 {
                cache.dims = v.len();
            }
            if v.len() != cache.dims || v.is_empty() {
                continue; // a damaged row should not break search
            }
            cache.chunks.push(ChunkRef {
                note_id: r.get(0)?,
                start: r.get::<_, i64>(1)? as usize,
                end: r.get::<_, i64>(2)? as usize,
            });
            cache.data.extend(v);
        }
        self.vectors.replace(Some(cache));
        Ok(())
    }

    fn tag_filter(&self, tag: Option<&str>) -> Result<Option<HashSet<i64>>> {
        let Some(tag) = tag.and_then(tags::normalize) else {
            return Ok(None);
        };
        let mut stmt = self
            .conn
            .prepare("SELECT note_id FROM note_tags WHERE tag = ?1")?;
        let ids = stmt.query_map([tag], |r| r.get(0))?;
        Ok(Some(ids.collect::<rusqlite::Result<_>>()?))
    }

    /// The note's summary, plus the passage that matched as a snippet.
    fn summary_with_passage(&self, n: Nearest) -> Result<(NoteSummary, String)> {
        let (summary, title, body) = self.conn.query_row(
            "SELECT n.id, n.title, substr(n.body, 1, 600), n.pinned, n.updated_at,
                    (SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = n.id),
                    n.title, n.body
             FROM notes n WHERE n.id = ?1",
            [n.note_id],
            |r| {
                Ok((
                    summary_from_row(r)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                ))
            },
        )?;
        let snippet =
            passage(&title, &body, n.start, n.end).unwrap_or_else(|| summary.preview.clone());
        Ok((summary, snippet))
    }
}

/// `s` with spaces tidied inside each line and blank lines dropped.
fn keep_lines(s: &str) -> String {
    s.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The matched chunk as a one-line excerpt from the body. `None` when the
/// stored range no longer fits the text (the note changed since indexing).
fn passage(title: &str, body: &str, start: usize, end: usize) -> Option<String> {
    let body = &strip_images(body);
    let text = embedding_text(title, body);
    let body_start = text.len() - body.len();
    let from = start.max(body_start);
    let slice = text.get(from..end.min(text.len()))?;
    let flat = preview(slice);
    let flat = flat.trim_end_matches('…');
    if flat.is_empty() {
        return None;
    }
    let mut out = String::new();
    if from > body_start {
        out.push('…');
    }
    out.extend(flat.chars().take(SNIPPET_CHARS));
    if flat.chars().count() > SNIPPET_CHARS || end < text.len() {
        out.push('…');
    }
    Some(out)
}

/// Reciprocal rank fusion: a note's score is the sum of 1 / (K + rank) over
/// the lists it appears in, so agreement between both rankings wins.
/// Keyword hits keep their highlighted title and snippet.
fn fuse(words: Vec<SearchHit>, meaning: Vec<SearchHit>, limit: usize) -> Vec<SearchHit> {
    let mut by_id: HashMap<i64, SearchHit> = HashMap::new();
    for (rank, mut hit) in words.into_iter().enumerate() {
        hit.score = 1.0 / (RRF_K + rank as f64 + 1.0);
        by_id.insert(hit.note.id, hit);
    }
    for (rank, hit) in meaning.into_iter().enumerate() {
        let add = 1.0 / (RRF_K + rank as f64 + 1.0);
        by_id
            .entry(hit.note.id)
            .and_modify(|h| {
                h.score += add;
                h.matched_by = MatchKind::Both;
                h.similarity = hit.similarity;
            })
            .or_insert(SearchHit { score: add, ..hit });
    }
    let mut out: Vec<SearchHit> = by_id.into_values().collect();
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(b.note.updated_at.cmp(&a.note.updated_at))
    });
    out.truncate(limit);
    out
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn from_blob(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpt_pieces_keep_their_lines() {
        assert_eq!(
            keep_lines("- [ ] Imran benchmarks  speed before Friday\n\n> Typing must   never wait"),
            "- [ ] Imran benchmarks speed before Friday\n> Typing must never wait"
        );
        assert_eq!(keep_lines(" \n \n"), "");
    }

    #[test]
    fn blob_roundtrip() {
        let v = vec![0.5, -1.25, 3.0e-7, f32::MAX];
        assert_eq!(from_blob(&to_blob(&v)), v);
    }

    #[test]
    fn embedding_text_joins_title_and_body() {
        assert_eq!(embedding_text("T", "B"), "T\n\nB");
        assert_eq!(embedding_text("  ", "B"), "B");
        assert_eq!(embedding_text("T", " "), "T");
    }

    #[test]
    fn hash_is_stable_and_sensitive() {
        assert_eq!(content_hash(""), "cbf29ce484222325");
        assert_eq!(content_hash("a"), "af63dc4c8601ec8c");
        assert_ne!(content_hash("note"), content_hash("note "));
    }

    #[test]
    fn passage_skips_title_and_marks_cuts() {
        let body = "first line\nsecond line about sync";
        let text = embedding_text("Title", body);
        let start = text.find("second").unwrap();
        assert_eq!(
            passage("Title", body, start, text.len()).unwrap(),
            "…second line about sync"
        );
        assert_eq!(passage("Title", body, 0, 12).unwrap(), "first…");
        assert_eq!(passage("Title", body, 500, 600), None);
    }
}
