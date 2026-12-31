//! The commands the UI calls through `invoke`. Each one locks the store,
//! does one thing and returns plain data (or an error message).

use std::sync::Arc;

use pithpad_core::{
    Note, NoteSummary, NoteUpdate, NoteVersion, RelatedNote, SearchHit, SearchMode, Store,
    TagCount, TrashedNote, VersionInfo,
};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::ai::{Ai, AiStatus};
use crate::dictation::Dictation;
use crate::downloads::{DownloadEvent, Downloads};
use crate::settings::{Settings, SettingsStore};
use crate::writer::{WriteTask, Writer, WriterStatus};
use crate::AppState;

type CmdResult<T> = Result<T, String>;

const SEARCH_LIMIT: usize = 50;
const RELATED_LIMIT: usize = 5;

fn with_store<T>(
    state: &State<'_, AppState>,
    f: impl FnOnce(&mut Store) -> pithpad_core::Result<T>,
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

/// Moves the note to the trash.
#[tauri::command]
pub fn delete_note(state: State<'_, AppState>, ai: State<'_, Arc<Ai>>, id: i64) -> CmdResult<()> {
    with_store(&state, |s| s.trash_note(id))?;
    ai.notes_changed();
    Ok(())
}

#[tauri::command]
pub fn list_trash(state: State<'_, AppState>) -> CmdResult<Vec<TrashedNote>> {
    with_store(&state, |s| s.list_trash())
}

#[tauri::command]
pub fn restore_note(
    state: State<'_, AppState>,
    ai: State<'_, Arc<Ai>>,
    id: i64,
) -> CmdResult<Note> {
    let note = with_store(&state, |s| s.restore_note(id))?;
    ai.notes_changed(); // index it again for search by meaning
    Ok(note)
}

#[tauri::command]
pub fn delete_forever(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    with_store(&state, |s| s.delete_forever(id))
}

#[tauri::command]
pub fn empty_trash(state: State<'_, AppState>) -> CmdResult<usize> {
    with_store(&state, |s| s.empty_trash())
}

#[tauri::command]
pub fn list_versions(state: State<'_, AppState>, id: i64) -> CmdResult<Vec<VersionInfo>> {
    with_store(&state, |s| s.list_versions(id))
}

#[tauri::command]
pub fn get_version(state: State<'_, AppState>, version: i64) -> CmdResult<NoteVersion> {
    with_store(&state, |s| s.get_version(version))
}

/// Keeps the note as it is now in its history: before an AI result is
/// added to it, say. `reason` is `ai` or `restore`.
#[tauri::command]
pub fn save_version(state: State<'_, AppState>, id: i64, reason: String) -> CmdResult<()> {
    let reason = if reason == "restore" { "restore" } else { "ai" };
    with_store(&state, |s| s.save_version(id, reason))
}

#[tauri::command]
pub fn restore_version(
    state: State<'_, AppState>,
    ai: State<'_, Arc<Ai>>,
    version: i64,
) -> CmdResult<Note> {
    let note = with_store(&state, |s| s.restore_version(version))?;
    ai.notes_changed();
    Ok(note)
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
        Some((e, _)) if mode != SearchMode::Words && !query.trim().is_empty() => {
            Some(e.embed_query(&query).map_err(|e| e.to_string())?)
        }
        _ => None,
    };
    let model = ai.model_id().unwrap_or_default();
    with_store(&state, |s| {
        s.hybrid_search(
            &query,
            vector.as_deref(),
            model,
            mode,
            tag.as_deref(),
            SEARCH_LIMIT,
        )
    })
}

/// Notes closest in meaning to note `id`. Empty until the note is indexed.
#[tauri::command]
pub fn related_notes(
    state: State<'_, AppState>,
    ai: State<'_, Arc<Ai>>,
    id: i64,
) -> CmdResult<Vec<RelatedNote>> {
    let Some(model) = ai.model_id() else {
        return Ok(Vec::new());
    };
    with_store(&state, |s| s.related_notes(model, id, RELATED_LIMIT))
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

/// Answers a question from the notes. Returns the job id that its
/// `writer-output` events (sources, text, done) carry.
#[tauri::command]
pub fn ask_notes(writer: State<'_, Arc<Writer>>, question: String) -> u64 {
    writer.ask(question)
}

/// Starts a summary, title or tag job on a saved note. Returns the job id
/// that its `writer-output` events carry.
#[tauri::command]
pub fn writer_run(writer: State<'_, Arc<Writer>>, id: i64, task: WriteTask) -> u64 {
    writer.run_task(id, task)
}

/// Rewrites `text`, selected in note `id`: `task` is `grammar` or `list`.
#[tauri::command]
pub fn writer_rewrite(
    writer: State<'_, Arc<Writer>>,
    id: i64,
    task: WriteTask,
    text: String,
) -> u64 {
    writer.rewrite(id, task, text)
}

#[tauri::command]
pub fn writer_stop(writer: State<'_, Arc<Writer>>, job: u64) {
    writer.stop(job);
}

/// Saves the image sent as the request's raw bytes; returns the path the
/// note uses for it (`images/<name>`).
#[tauri::command]
pub fn save_image(app: AppHandle, request: tauri::ipc::Request<'_>) -> CmdResult<String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected the image's bytes".into());
    };
    crate::images::save(&data_dir(&app)?, bytes)
}

/// Saves a quick capture as a new note and returns it. The first line
/// becomes the title and `#tags` become tags.
#[tauri::command]
pub fn capture_save(
    app: AppHandle,
    state: State<'_, AppState>,
    ai: State<'_, Arc<Ai>>,
    text: String,
) -> CmdResult<Note> {
    let c = pithpad_core::split_capture(&text);
    if c.title.is_empty() && c.body.is_empty() {
        return Err("Nothing to save yet.".into());
    }
    let note = with_store(&state, |s| s.create_note(&c.title, &c.body, &c.tags))?;
    ai.notes_changed();
    crate::capture::announce(&app, note.id);
    Ok(note)
}

#[tauri::command]
pub fn capture_close(app: AppHandle) {
    crate::capture::close(&app);
}

/// Opens a captured note in the main window and hides the capture window.
#[tauri::command]
pub fn capture_open_note(app: AppHandle, id: i64) {
    crate::capture::open_note(&app, id);
    if let Some(w) = app.get_webview_window(crate::capture::WINDOW) {
        let _ = w.hide();
    }
}

/// What the settings page shows about quick capture.
#[derive(Serialize)]
pub struct CaptureInfo {
    wayland: bool,
    command: String,
    tray: bool,
    mac: bool,
}

#[tauri::command]
pub fn capture_info() -> CaptureInfo {
    CaptureInfo {
        wayland: crate::capture::is_wayland(),
        command: crate::capture::command_line(),
        tray: crate::capture::hide_on_close(),
        mac: cfg!(target_os = "macos"),
    }
}

#[tauri::command]
pub fn list_tags(state: State<'_, AppState>) -> CmdResult<Vec<TagCount>> {
    with_store(&state, |s| s.list_tags())
}

// ---------- models & settings ----------

/// One model as the settings page lists it.
#[derive(Serialize)]
pub struct ModelRow {
    id: &'static str,
    name: &'static str,
    about: &'static str,
    bytes: u64,
    downloaded: bool,
    /// Bytes on disk, including a paused partial download.
    on_disk: u64,
}

#[derive(Serialize)]
pub struct Overview {
    settings: Settings,
    writing_models: Vec<ModelRow>,
    search_models: Vec<ModelRow>,
    speech_models: Vec<ModelRow>,
    /// Threads in use now (settings apply at the next start).
    threads: usize,
    cpus: usize,
    default_threads: usize,
    /// Memory the system can still give, when known.
    memory_available: Option<u64>,
    models_dir: String,
    notes_file: String,
    models_bytes: u64,
    notes_bytes: u64,
    downloads: Vec<DownloadEvent>,
}

fn rows(models: &[pithpad_ai::ModelSpec], dir: &Path) -> Vec<ModelRow> {
    models
        .iter()
        .map(|m| ModelRow {
            id: m.id,
            name: m.name,
            about: m.about,
            bytes: m.approx_bytes,
            downloaded: m.local_files(dir).is_some(),
            on_disk: m.size_on_disk(dir),
        })
        .collect()
}

fn data_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    app.path().app_data_dir().map_err(|e| e.to_string())
}

/// Total size of the files under `dir`, following no links twice.
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

#[cfg(target_os = "linux")]
fn memory_available() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find(|l| l.starts_with("MemAvailable:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

#[cfg(not(target_os = "linux"))]
fn memory_available() -> Option<u64> {
    None
}

#[tauri::command]
pub fn settings_overview(
    app: AppHandle,
    settings: State<'_, SettingsStore>,
    downloads: State<'_, Arc<Downloads>>,
) -> CmdResult<Overview> {
    let dir = data_dir(&app)?;
    let models = dir.join("models");
    let notes = dir.join("notes.db");
    Ok(Overview {
        settings: settings.get(),
        writing_models: rows(pithpad_ai::WRITING_MODELS, &models),
        search_models: rows(pithpad_ai::SEARCH_MODELS, &models),
        speech_models: rows(pithpad_ai::SPEECH_MODELS, &models),
        threads: std::env::var("RAYON_NUM_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(pithpad_ai::default_threads),
        cpus: pithpad_ai::cpu_count(),
        default_threads: pithpad_ai::default_threads(),
        memory_available: memory_available(),
        models_dir: models.display().to_string(),
        notes_file: notes.display().to_string(),
        models_bytes: dir_size(&models),
        notes_bytes: ["", "-wal"]
            .iter()
            .filter_map(|suffix| std::fs::metadata(format!("{}{suffix}", notes.display())).ok())
            .map(|m| m.len())
            .sum(),
        downloads: downloads.snapshot(),
    })
}

/// Changes some settings. Fields left out stay as they are.
#[derive(Deserialize)]
pub struct SettingsPatch {
    writing_model: Option<String>,
    search_model: Option<String>,
    /// `0` means "automatic".
    threads: Option<usize>,
    load_on_first_use: Option<bool>,
    free_when_idle: Option<bool>,
    /// An empty string turns the shortcut off.
    capture_shortcut: Option<String>,
    keep_running: Option<bool>,
}

#[tauri::command]
pub fn settings_update(
    app: AppHandle,
    settings: State<'_, SettingsStore>,
    writer: State<'_, Arc<Writer>>,
    ai: State<'_, Arc<Ai>>,
    patch: SettingsPatch,
) -> CmdResult<Settings> {
    let models = data_dir(&app)?.join("models");
    let check = |id: &str, search: bool| -> CmdResult<()> {
        let spec = pithpad_ai::model_by_id(id).ok_or_else(|| format!("unknown model {id}"))?;
        let fits = if search {
            spec.embed_spec().is_some()
        } else {
            spec.is_writer()
        };
        if !fits {
            return Err(format!("{} can't be used for that", spec.name));
        }
        if search && spec.local_files(&models).is_none() {
            return Err(format!("Download {} first.", spec.name));
        }
        Ok(())
    };
    if let Some(id) = &patch.writing_model {
        check(id, false)?;
    }
    if let Some(id) = &patch.search_model {
        check(id, true)?;
    }
    // Registered first: a shortcut that can't be used is never saved.
    if let Some(keys) = &patch.capture_shortcut {
        crate::capture::set_shortcut(&app, keys.trim())?;
    }
    let before = settings.get();
    let after = settings.update(|s| {
        if let Some(v) = patch.writing_model {
            s.writing_model = v;
        }
        if let Some(v) = patch.search_model {
            s.search_model = v;
        }
        if let Some(v) = patch.threads {
            s.threads = (v > 0).then_some(v.min(pithpad_ai::cpu_count()));
        }
        if let Some(v) = patch.load_on_first_use {
            s.load_on_first_use = v;
        }
        if let Some(v) = patch.free_when_idle {
            s.free_when_idle = v;
        }
        if let Some(v) = &patch.capture_shortcut {
            s.capture_shortcut = v.trim().to_string();
        }
        if let Some(v) = patch.keep_running {
            s.keep_running = v;
        }
    })?;
    if before.keep_running != after.keep_running {
        crate::capture::set_tray(&app, after.keep_running);
    }
    if before.writing_model != after.writing_model
        || before.load_on_first_use != after.load_on_first_use
    {
        writer.files_changed(&app);
    }
    if before.search_model != after.search_model {
        ai.model_changed();
    }
    Ok(after)
}

/// Whether voice typing can start, and what to download if not.
#[derive(Serialize)]
pub struct DictationStatus {
    id: &'static str,
    bytes: u64,
    downloaded: bool,
}

#[tauri::command]
pub fn dictation_status(dictation: State<'_, Arc<Dictation>>) -> DictationStatus {
    DictationStatus {
        id: crate::dictation::MODEL.id,
        bytes: crate::dictation::MODEL.approx_bytes,
        downloaded: dictation.is_downloaded(),
    }
}

/// Turns the microphone on. Words follow on the `dictation` event, marked
/// with `job`, a name the window picks.
#[tauri::command]
pub fn dictation_start(
    app: AppHandle,
    dictation: State<'_, Arc<Dictation>>,
    job: String,
) -> CmdResult<()> {
    dictation.start(&app, job)
}

#[tauri::command]
pub fn dictation_stop(dictation: State<'_, Arc<Dictation>>, job: String) {
    dictation.stop(Some(&job));
}

#[tauri::command]
pub fn model_download(
    app: AppHandle,
    downloads: State<'_, Arc<Downloads>>,
    id: String,
) -> CmdResult<()> {
    downloads.request(&app, &id)
}

#[tauri::command]
pub fn model_cancel(app: AppHandle, downloads: State<'_, Arc<Downloads>>, id: String) {
    downloads.cancel(&app, &id);
}

/// Embeds every note again with the current search model.
#[tauri::command]
pub fn reindex_notes(ai: State<'_, Arc<Ai>>) {
    ai.reindex();
}

/// Deletes every downloaded model. Notes are not touched.
#[tauri::command]
pub fn delete_models(
    app: AppHandle,
    writer: State<'_, Arc<Writer>>,
    ai: State<'_, Arc<Ai>>,
    dictation: State<'_, Arc<Dictation>>,
    downloads: State<'_, Arc<Downloads>>,
) -> CmdResult<()> {
    for m in pithpad_ai::all_models() {
        downloads.cancel(&app, m.id);
    }
    writer.unload();
    ai.unload();
    dictation.unload();
    let dir = data_dir(&app)?.join("models");
    let mut failed = Vec::new();
    for m in pithpad_ai::all_models() {
        if let Err(e) = m.delete(&dir) {
            failed.push(format!("{}: {e}", m.name));
        }
    }
    writer.files_changed(&app);
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Some files couldn't be deleted ({}).",
            failed.join("; ")
        ))
    }
}

/// Opens the models folder or the notes folder in the file manager.
#[tauri::command]
pub fn open_folder(app: AppHandle, which: String) -> CmdResult<()> {
    let dir = data_dir(&app)?;
    let dir = if which == "models" {
        dir.join("models")
    } else {
        dir
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    open_with_system(dir.as_os_str()).map_err(|e| format!("couldn't open {}: {e}", dir.display()))
}

/// Zooms the whole window (50% to 200%) and remembers the level.
#[tauri::command]
pub fn set_zoom(
    window: tauri::WebviewWindow,
    settings: State<'_, SettingsStore>,
    level: f64,
) -> CmdResult<f64> {
    let level = crate::settings::clamp_zoom(level);
    window.set_zoom(level).map_err(|e| e.to_string())?;
    settings.update(|s| s.zoom = level)?;
    Ok(level)
}

/// The saved zoom level.
#[tauri::command]
pub fn zoom_level(settings: State<'_, SettingsStore>) -> f64 {
    settings.get().zoom
}

/// Opens a link from a note in the default browser or mail app. Only web and
/// mail links: a note can't make the app open files or other programs.
#[tauri::command]
pub fn open_link(url: String) -> CmdResult<()> {
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:"))
    {
        return Err("only web and mail links can be opened".into());
    }
    open_with_system(std::ffi::OsStr::new(url.trim()))
        .map_err(|e| format!("couldn't open the link: {e}"))
}

/// Hands a path or URL to the system's opener (no shell involved).
fn open_with_system(target: &std::ffi::OsStr) -> std::io::Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener)
        .arg(target)
        .spawn()
        .map(|_| ())
}
