use std::cell::{Cell, RefCell};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::error::{Error, Result};
use crate::index::VectorCache;
use crate::model::{MatchKind, Note, NoteSummary, NoteUpdate, SearchHit, TagCount};
use crate::{query, tags, MARK_END, MARK_START};

/// Schema migrations, applied in order. `PRAGMA user_version` records how
/// many have run. Never edit a released entry: append a new one.
const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE notes (
    id          INTEGER PRIMARY KEY,
    title       TEXT    NOT NULL DEFAULT '',
    body        TEXT    NOT NULL DEFAULT '',
    pinned      INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);
CREATE INDEX notes_updated ON notes(pinned DESC, updated_at DESC);

CREATE TABLE note_tags (
    note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    tag     TEXT    NOT NULL,
    PRIMARY KEY (note_id, tag)
) WITHOUT ROWID;
CREATE INDEX note_tags_tag ON note_tags(tag);

CREATE VIRTUAL TABLE notes_fts USING fts5(
    title, body,
    content = 'notes', content_rowid = 'id',
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER notes_ai AFTER INSERT ON notes BEGIN
    INSERT INTO notes_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
END;
CREATE TRIGGER notes_ad AFTER DELETE ON notes BEGIN
    INSERT INTO notes_fts(notes_fts, rowid, title, body) VALUES ('delete', old.id, old.title, old.body);
END;
CREATE TRIGGER notes_au AFTER UPDATE OF title, body ON notes BEGIN
    INSERT INTO notes_fts(notes_fts, rowid, title, body) VALUES ('delete', old.id, old.title, old.body);
    INSERT INTO notes_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
END;
"#,
    // Milestone 2: embeddings for search by meaning. `note_index` says which
    // model indexed a note and which version of it; `note_chunks` holds one
    // unit vector (little-endian f32) per chunk, with its byte range in the
    // text that was embedded (see `index::embedding_text`).
    r#"
CREATE TABLE note_index (
    note_id           INTEGER PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE,
    model             TEXT    NOT NULL,
    content_hash      TEXT    NOT NULL,
    source_updated_at INTEGER NOT NULL
);
CREATE TABLE note_chunks (
    note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    ix      INTEGER NOT NULL,
    start   INTEGER NOT NULL,
    "end"   INTEGER NOT NULL,
    vector  BLOB    NOT NULL,
    PRIMARY KEY (note_id, ix)
) WITHOUT ROWID;
"#,
    // Trash and history. A deleted note keeps its row with `deleted_at` set
    // until it is deleted for good; `note_versions` holds earlier states of
    // a note (see `history.rs`).
    r#"
ALTER TABLE notes ADD COLUMN deleted_at INTEGER;
CREATE INDEX notes_deleted ON notes(deleted_at) WHERE deleted_at IS NOT NULL;
CREATE TABLE note_versions (
    id       INTEGER PRIMARY KEY,
    note_id  INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    title    TEXT    NOT NULL,
    body     TEXT    NOT NULL,
    tags     TEXT    NOT NULL DEFAULT '',
    saved_at INTEGER NOT NULL,
    reason   TEXT    NOT NULL DEFAULT 'edit'
);
CREATE INDEX note_versions_note ON note_versions(note_id, saved_at DESC);
"#,
];

const PREVIEW_CHARS: usize = 140;

/// The note database. One `Store` owns one SQLite connection; wrap it in a
/// `Mutex` to share it between threads.
pub struct Store {
    pub(crate) conn: Connection,
    /// All vectors of the current model, loaded on first use and dropped
    /// whenever vectors change. Brute-force search over it is fast up to
    /// tens of thousands of notes.
    pub(crate) vectors: RefCell<Option<VectorCache>>,
    /// Meaning matches below this cosine similarity are dropped. Each
    /// embedding model spreads scores differently, so the app sets it with
    /// the model; see [`Store::set_min_similarity`].
    pub(crate) min_similarity: Cell<f32>,
    /// The same for note-to-note comparisons ("close in meaning"), which
    /// score higher than question-to-note ones with some models.
    pub(crate) related_similarity: Cell<f32>,
}

impl Store {
    /// Opens (or creates) the database file and brings its schema up to date.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(conn)
    }

    /// An in-memory database, for tests and previews.
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        migrate(&mut conn)?;
        Ok(Self {
            conn,
            vectors: RefCell::new(None),
            min_similarity: Cell::new(crate::MIN_SIMILARITY),
            related_similarity: Cell::new(crate::MIN_SIMILARITY),
        })
    }

    pub fn create_note(&mut self, title: &str, body: &str, tags: &[String]) -> Result<Note> {
        let now = now_ms();
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO notes (title, body, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![title, body, now],
        )?;
        let id = tx.last_insert_rowid();
        set_tags(&tx, id, &tags::normalize_all(tags))?;
        tx.commit()?;
        self.get_note(id)
    }

    pub fn get_note(&self, id: i64) -> Result<Note> {
        let note = self
            .conn
            .query_row(
                "SELECT id, title, body, pinned, created_at, updated_at, deleted_at
                 FROM notes WHERE id = ?1",
                [id],
                |r| {
                    Ok(Note {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        body: r.get(2)?,
                        tags: Vec::new(),
                        pinned: r.get(3)?,
                        created_at: r.get(4)?,
                        updated_at: r.get(5)?,
                        deleted_at: r.get(6)?,
                    })
                },
            )
            .optional()?
            .ok_or(Error::NotFound(id))?;
        Ok(Note {
            tags: self.tags_of(id)?,
            ..note
        })
    }

    /// Applies the fields that are set. `updated_at` only moves when
    /// something actually changed, so a no-op autosave keeps the list order.
    pub fn update_note(&mut self, id: i64, update: NoteUpdate) -> Result<Note> {
        let current = self.get_note(id)?;
        if current.deleted_at.is_some() {
            return Err(Error::InTrash(id));
        }
        let title = update.title.unwrap_or_else(|| current.title.clone());
        let body = update.body.unwrap_or_else(|| current.body.clone());
        let pinned = update.pinned.unwrap_or(current.pinned);
        let new_tags = update.tags.map(|t| {
            let mut t = tags::normalize_all(t);
            t.sort(); // stored tags come back sorted; compare like with like
            t
        });

        let content_changed = title != current.title || body != current.body;
        let tags_changed = new_tags.as_ref().is_some_and(|t| *t != current.tags);
        if !content_changed && !tags_changed && pinned == current.pinned {
            return Ok(current);
        }

        let tx = self.conn.transaction()?;
        if content_changed || tags_changed {
            crate::history::keep_version(&tx, &current, "edit", false)?;
            tx.execute(
                "UPDATE notes SET title = ?2, body = ?3, pinned = ?4, updated_at = ?5 WHERE id = ?1",
                params![id, title, body, pinned, now_ms().max(current.updated_at + 1)],
            )?;
        } else {
            // Pinning is not an edit: keep the note's place in time.
            tx.execute(
                "UPDATE notes SET pinned = ?2 WHERE id = ?1",
                params![id, pinned],
            )?;
        }
        if let Some(t) = new_tags.filter(|_| tags_changed) {
            set_tags(&tx, id, &t)?;
        }
        tx.commit()?;
        self.get_note(id)
    }

    /// Deletes the note for good, with its tags, vectors and history. The
    /// app moves notes to the trash first ([`Store::trash_note`]).
    pub fn delete_note(&mut self, id: i64) -> Result<()> {
        match self.conn.execute("DELETE FROM notes WHERE id = ?1", [id])? {
            0 => Err(Error::NotFound(id)),
            _ => {
                self.vectors.replace(None); // its chunks went with it
                Ok(())
            }
        }
    }

    /// Notes for the list, pinned first, then most recently edited.
    /// With `tag`, only notes carrying that tag.
    pub fn list_notes(&self, tag: Option<&str>) -> Result<Vec<NoteSummary>> {
        let tag = tag.and_then(tags::normalize);
        let mut stmt = self.conn.prepare(
            "SELECT n.id, n.title, substr(n.body, 1, 600), n.pinned, n.updated_at,
                    (SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = n.id)
             FROM notes n
             WHERE n.deleted_at IS NULL
               AND (?1 IS NULL OR EXISTS
                    (SELECT 1 FROM note_tags t WHERE t.note_id = n.id AND t.tag = ?1))
             ORDER BY n.pinned DESC, n.updated_at DESC, n.id DESC",
        )?;
        let rows = stmt.query_map([tag], summary_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keyword search over titles and bodies, best match first.
    /// Title matches weigh five times as much as body matches.
    pub fn search(&self, input: &str, tag: Option<&str>, limit: usize) -> Result<Vec<SearchHit>> {
        let Some(fts) = query::to_fts_query(input) else {
            return Ok(Vec::new());
        };
        let tag = tag.and_then(tags::normalize);
        let (s, e) = (MARK_START.to_string(), MARK_END.to_string());
        let mut stmt = self.conn.prepare(
            "SELECT n.id, n.title, substr(n.body, 1, 600), n.pinned, n.updated_at,
                    (SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = n.id),
                    highlight(notes_fts, 0, ?3, ?4),
                    snippet(notes_fts, 1, ?3, ?4, '…', 24),
                    -bm25(notes_fts, 5.0, 1.0)
             FROM notes_fts JOIN notes n ON n.id = notes_fts.rowid
             WHERE notes_fts MATCH ?1 AND n.deleted_at IS NULL
               AND (?5 IS NULL OR EXISTS
                    (SELECT 1 FROM note_tags t WHERE t.note_id = n.id AND t.tag = ?5))
             ORDER BY bm25(notes_fts, 5.0, 1.0)
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![fts, limit as i64, s, e, tag], |r| {
            Ok(SearchHit {
                note: summary_from_row(r)?,
                title_marked: r.get(6)?,
                snippet: crate::plain::plain(&r.get::<_, String>(7)?),
                score: r.get(8)?,
                matched_by: MatchKind::Words,
                similarity: None,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every tag in use, with how many notes carry it, most used first.
    pub fn list_tags(&self) -> Result<Vec<TagCount>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.tag, count(*) AS c FROM note_tags t JOIN notes n ON n.id = t.note_id
             WHERE n.deleted_at IS NULL GROUP BY t.tag ORDER BY c DESC, t.tag",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(TagCount {
                tag: r.get(0)?,
                count: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn count_notes(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM notes WHERE deleted_at IS NULL",
            [],
            |r| r.get(0),
        )?)
    }

    /// Names of the image files any note, trashed note or saved version
    /// refers to. Files not named here can be deleted.
    pub fn referenced_images(&self) -> Result<std::collections::HashSet<String>> {
        crate::images::referenced_images(&self.conn)
    }

    fn tags_of(&self, id: i64) -> Result<Vec<String>> {
        // Alphabetical, matching the order `list_notes` shows.
        let mut stmt = self
            .conn
            .prepare("SELECT tag FROM note_tags WHERE note_id = ?1 ORDER BY tag")?;
        let rows = stmt.query_map([id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let known = MIGRATIONS.len() as i64;
    let found: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if found > known {
        return Err(Error::SchemaTooNew { found, known });
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

fn set_tags(conn: &Connection, id: i64, tags: &[String]) -> Result<()> {
    conn.execute("DELETE FROM note_tags WHERE note_id = ?1", [id])?;
    let mut stmt = conn.prepare("INSERT INTO note_tags (note_id, tag) VALUES (?1, ?2)")?;
    for tag in tags {
        stmt.execute(params![id, tag])?;
    }
    Ok(())
}

pub(crate) fn summary_from_row(r: &Row<'_>) -> rusqlite::Result<NoteSummary> {
    let body: String = r.get(2)?;
    let tags: Option<String> = r.get(5)?;
    let mut tags: Vec<String> = tags
        .map(|t| t.split(' ').map(str::to_owned).collect())
        .unwrap_or_default();
    tags.sort();
    Ok(NoteSummary {
        id: r.get(0)?,
        title: r.get(1)?,
        preview: preview(&body),
        tags,
        pinned: r.get(3)?,
        updated_at: r.get(4)?,
    })
}

/// First words of the body on one line, as plain text (no Markdown marks).
pub(crate) fn preview(body: &str) -> String {
    let flat = crate::plain::plain(body);
    let mut out: String = flat.chars().take(PREVIEW_CHARS).collect();
    if flat.chars().count() > PREVIEW_CHARS {
        out.push('…');
    }
    out
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}
