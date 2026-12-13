//! The trash, and earlier versions of each note.
//!
//! Deleting moves a note to the trash: it keeps its row, with `deleted_at`
//! set, and disappears from lists, tags, search, related notes and Ask. Its
//! vectors are dropped at once (they are rebuilt if it is restored), and
//! after [`TRASH_DAYS`] it is deleted for good.
//!
//! The app saves as you type, so keeping every save would keep hundreds of
//! near-copies. A version is kept when an edit starts after [`VERSION_GAP_MS`]
//! without one, holding the note as it was before that edit; and always
//! before an AI result is added or an older version is restored. Each note
//! keeps its newest [`VERSION_LIMIT`] versions.

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{Error, Result};
use crate::model::{Note, NoteVersion, TrashedNote, VersionInfo};
use crate::store::{now_ms, summary_from_row, Store};

/// Days a note stays in the trash before it is deleted for good.
pub const TRASH_DAYS: i64 = 30;
/// An edit this long after the newest version keeps a new one.
pub const VERSION_GAP_MS: i64 = 10 * 60 * 1000;
/// Versions kept per note.
pub const VERSION_LIMIT: i64 = 50;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

impl Store {
    /// Moves a note to the trash.
    pub fn trash_note(&mut self, id: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE notes SET deleted_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
            params![id, now_ms()],
        )?;
        if n == 0 {
            return Err(Error::NotFound(id));
        }
        // Out of meaning search, related notes and Ask at once.
        tx.execute("DELETE FROM note_chunks WHERE note_id = ?1", [id])?;
        tx.execute("DELETE FROM note_index WHERE note_id = ?1", [id])?;
        tx.commit()?;
        self.vectors.replace(None);
        Ok(())
    }

    /// Takes a note out of the trash. It is indexed again for search by
    /// meaning by the next indexing pass.
    pub fn restore_note(&mut self, id: i64) -> Result<Note> {
        let n = self.conn.execute(
            "UPDATE notes SET deleted_at = NULL WHERE id = ?1 AND deleted_at IS NOT NULL",
            [id],
        )?;
        if n == 0 {
            return Err(Error::NotFound(id));
        }
        self.get_note(id)
    }

    /// Deletes a note in the trash for good. Live notes are refused, so a
    /// slip can't skip the trash.
    pub fn delete_forever(&mut self, id: i64) -> Result<()> {
        match self.conn.execute(
            "DELETE FROM notes WHERE id = ?1 AND deleted_at IS NOT NULL",
            [id],
        )? {
            0 => Err(Error::NotFound(id)),
            _ => Ok(()),
        }
    }

    /// Deletes every note in the trash for good; returns how many.
    pub fn empty_trash(&mut self) -> Result<usize> {
        Ok(self
            .conn
            .execute("DELETE FROM notes WHERE deleted_at IS NOT NULL", [])?)
    }

    /// Deletes for good the notes trashed more than [`TRASH_DAYS`] before
    /// `now` (Unix ms); returns how many.
    pub fn purge_trash(&mut self, now: i64) -> Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM notes WHERE deleted_at IS NOT NULL AND deleted_at <= ?1",
            [now - TRASH_DAYS * DAY_MS],
        )?)
    }

    /// The trash, most recently deleted first.
    pub fn list_trash(&self) -> Result<Vec<TrashedNote>> {
        let mut stmt = self.conn.prepare(
            "SELECT n.id, n.title, substr(n.body, 1, 600), n.pinned, n.updated_at,
                    (SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = n.id),
                    n.deleted_at
             FROM notes n WHERE n.deleted_at IS NOT NULL
             ORDER BY n.deleted_at DESC, n.id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let deleted_at: i64 = r.get(6)?;
            Ok(TrashedNote {
                note: summary_from_row(r)?,
                deleted_at,
                purge_at: deleted_at + TRASH_DAYS * DAY_MS,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many notes are in the trash.
    pub fn count_trash(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM notes WHERE deleted_at IS NOT NULL",
            [],
            |r| r.get(0),
        )?)
    }

    /// Keeps the note as it is now as a version, whatever the time since
    /// the last one. `reason` is `ai` or `restore`; see [`VersionInfo`].
    pub fn save_version(&mut self, id: i64, reason: &str) -> Result<()> {
        let note = self.get_note(id)?;
        if note.deleted_at.is_some() {
            return Err(Error::InTrash(id));
        }
        keep_version(&self.conn, &note, reason, true)
    }

    /// The note's versions, newest first.
    pub fn list_versions(&self, id: i64) -> Result<Vec<VersionInfo>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, saved_at, reason, body FROM note_versions
             WHERE note_id = ?1 ORDER BY saved_at DESC, id DESC",
        )?;
        let rows = stmt.query_map([id], |r| {
            let body: String = r.get(3)?;
            Ok(VersionInfo {
                id: r.get(0)?,
                saved_at: r.get(1)?,
                reason: r.get(2)?,
                words: body.split_whitespace().count() as i64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_version(&self, version: i64) -> Result<NoteVersion> {
        self.conn
            .query_row(
                "SELECT id, note_id, title, body, tags, saved_at, reason
                 FROM note_versions WHERE id = ?1",
                [version],
                |r| {
                    let tags: String = r.get(4)?;
                    Ok(NoteVersion {
                        id: r.get(0)?,
                        note_id: r.get(1)?,
                        title: r.get(2)?,
                        body: r.get(3)?,
                        tags: split_tags(&tags),
                        saved_at: r.get(5)?,
                        reason: r.get(6)?,
                    })
                },
            )
            .optional()?
            .ok_or(Error::VersionNotFound(version))
    }

    /// Puts an earlier version back. The note as it was is kept as a
    /// version first, so a restore can itself be undone.
    pub fn restore_version(&mut self, version: i64) -> Result<Note> {
        let v = self.get_version(version)?;
        self.save_version(v.note_id, "restore")?;
        self.update_note(
            v.note_id,
            crate::NoteUpdate {
                title: Some(v.title),
                body: Some(v.body),
                tags: Some(v.tags),
                pinned: None,
            },
        )
    }
}

/// Keeps `note` (as it is before an edit) as a version. Unless `always`, only
/// when the newest version is older than [`VERSION_GAP_MS`]. Never keeps a
/// copy of the newest version, nor an empty note.
pub(crate) fn keep_version(
    conn: &Connection,
    note: &Note,
    reason: &str,
    always: bool,
) -> Result<()> {
    if note.title.trim().is_empty() && note.body.trim().is_empty() {
        return Ok(());
    }
    let now = now_ms();
    let tags = note.tags.join(" ");
    let newest: Option<(i64, String, String, String)> = conn
        .query_row(
            "SELECT saved_at, title, body, tags FROM note_versions
             WHERE note_id = ?1 ORDER BY saved_at DESC, id DESC LIMIT 1",
            [note.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    if let Some((at, title, body, t)) = &newest {
        if *title == note.title && *body == note.body && *t == tags {
            return Ok(());
        }
        // Times compare against the note's own clock too, so edits made in
        // quick succession share one version.
        if !always && now - at < VERSION_GAP_MS {
            return Ok(());
        }
    }
    conn.execute(
        "INSERT INTO note_versions (note_id, title, body, tags, saved_at, reason)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![note.id, note.title, note.body, tags, now, reason],
    )?;
    conn.execute(
        "DELETE FROM note_versions WHERE note_id = ?1 AND id NOT IN
           (SELECT id FROM note_versions WHERE note_id = ?1
            ORDER BY saved_at DESC, id DESC LIMIT ?2)",
        params![note.id, VERSION_LIMIT],
    )?;
    Ok(())
}

fn split_tags(tags: &str) -> Vec<String> {
    tags.split(' ')
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}
