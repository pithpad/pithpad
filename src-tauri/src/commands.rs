//! The commands the UI calls through `invoke`. Each one locks the store,
//! does one thing and returns plain data (or an error message).

use std::sync::Arc;

use noteai_core::{
    Note, NoteSummary, NoteUpdate, RelatedNote, SearchHit, SearchMode, Store, TagCount,
};
use tauri::{Manager, State};

use crate::ai::{Ai, AiStatus, EMBED_MODEL};
use crate::writer::{WriteTask, Writer, WriterStatus};
use crate::AppState;

type CmdResult<T> = Result<T, String>;

const SEARCH_LIMIT: usize = 50;
const RELATED_LIMIT: usize = 5;

fn with_store<T>(
    state: &State<'_, AppState>,
    f: impl FnOnce(&mut Store) -> noteai_core::Result<T>,
) -> CmdResult<T> {
    let mut store = state
        .store
        .lock()
        .map_err(|_| "note store is unavailable".to_string())?;
    f(&mut store).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_notes(state: State<'_, AppState>, tag: Option<String>) -> CmdResult<Vec<NoteSummary>> {
    with_store(&state, |s| s.list_notes(tag.as_deref()))
}

#[tauri::command]
pub fn get_note(state: State<'_, AppState>, id: i64) -> CmdResult<Note> {
    with_store(&state, |s| s.get_note(id))
}

#[tauri::command]
pub fn create_note(
    state: State<'_, AppState>,
    ai: State<'_, Arc<Ai>>,
    tags: Option<Vec<String>>,
) -> CmdResult<Note> {
    let note = with_store(&state, |s| s.create_note("", "", &tags.unwrap_or_default()))?;
    ai.notes_changed();
    Ok(note)
}

#[tauri::command]
pub fn update_note(
    state: State<'_, AppState>,
    ai: State<'_, Arc<Ai>>,
    id: i64,
    update: NoteUpdate,
) -> CmdResult<Note> {
    let note = with_store(&state, |s| s.update_note(id, update))?;
    ai.notes_changed();
    Ok(note)
}

#[tauri::command]
pub fn delete_note(state: State<'_, AppState>, ai: State<'_, Arc<Ai>>, id: i64) -> CmdResult<()> {
    with_store(&state, |s| s.delete_note(id))?;
    ai.notes_changed();
    Ok(())
}

/// One search box: `mode` is `hybrid` (default), `meaning` or `words`.
/// While the model is still downloading, hybrid quietly uses words alone.
#[tauri::command]
pub fn search_notes(
    state: State<'_, AppState>,
    ai: State<'_, Arc<Ai>>,
    query: String,
    tag: Option<String>,
    mode: Option<SearchMode>,
) -> CmdResult<Vec<SearchHit>> {
    let mode = mode.unwrap_or_default();
    // Embed the query before taking the store lock (~10 ms on a laptop CPU).
    let vector = match ai.embedder() {
        Some(e) if mode != SearchMode::Words && !query.trim().is_empty() => {
            Some(e.embed_query(&query).map_err(|e| e.to_string())?)
        }
        _ => None,
    };
    with_store(&state, |s| {
        s.hybrid_search(
            &query,
            vector.as_deref(),
            EMBED_MODEL.id,
            mode,
            tag.as_deref(),
            SEARCH_LIMIT,
        )
    })
}

/// Notes closest in meaning to note `id`. Empty until the note is indexed.
#[tauri::command]
pub fn related_notes(state: State<'_, AppState>, id: i64) -> CmdResult<Vec<RelatedNote>> {
    with_store(&state, |s| {
        s.related_notes(EMBED_MODEL.id, id, RELATED_LIMIT)
    })
}

#[tauri::command]
pub fn ai_status(ai: State<'_, Arc<Ai>>) -> AiStatus {
    ai.status()
}

#[tauri::command]
pub fn ai_retry(ai: State<'_, Arc<Ai>>) {
    ai.retry();
}

#[tauri::command]
pub fn writer_status(writer: State<'_, Arc<Writer>>) -> WriterStatus {
    writer.status()
}

/// Downloads the writing model (about 490 MB). Only on request.
#[tauri::command]
pub fn writer_download(writer: State<'_, Arc<Writer>>) {
    writer.download();
}

/// Starts a summary, title or tag job on a saved note. Returns the job id
/// that its `writer-output` events carry.
#[tauri::command]
pub fn writer_run(writer: State<'_, Arc<Writer>>, id: i64, task: WriteTask) -> u64 {
    writer.run_task(id, task)
}

#[tauri::command]
pub fn writer_stop(writer: State<'_, Arc<Writer>>, job: u64) {
    writer.stop(job);
}

#[tauri::command]
pub fn list_tags(state: State<'_, AppState>) -> CmdResult<Vec<TagCount>> {
    with_store(&state, |s| s.list_tags())
}

/// Where the notes file lives, for the status line.
#[tauri::command]
pub fn data_location(app: tauri::AppHandle) -> CmdResult<String> {
    app.path()
        .app_data_dir()
        .map(|d| d.join("notes.db").display().to_string())
        .map_err(|e| e.to_string())
}
