//! The search model's worker. One thread gets the embedding model chosen in
//! settings ready (downloading it the first time), then keeps the search
//! index current: it embeds every note that changed and sleeps until the
//! next change. The UI hears about progress through the `ai-status` event.
//!
//! The model itself lives in an [`IdleSlot`]: it is in memory while notes
//! are indexed or searched, and leaves after a few idle minutes (it loads
//! again in a fraction of a second). Related notes use stored vectors and
//! need no model.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, RwLock};

use pithpad_ai::{Embedder, ModelSpec};
use pithpad_core::{ChunkVector, IndexStatus};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::idle::IdleSlot;
use crate::settings::SettingsStore;
use crate::AppState;

/// Notes embedded per store lock; small, so typing never waits long.
const BATCH: usize = 4;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum AiStatus {
    Starting,
    Downloading {
        done: u64,
        total: u64,
    },
    Loading,
    Indexing {
        indexed: i64,
        total: i64,
        model: String,
    },
    Ready {
        indexed: i64,
        total: i64,
        model: String,
    },
    Error {
        message: String,
    },
}

#[derive(PartialEq)]
enum Wake {
    NotesChanged,
    Retry,
    /// The chosen search model changed.
    ModelChanged,
    /// Embed every note again.
    Reindex,
    /// Model files were deleted: let go of the model.
    Unload,
}

/// The search model in use and its files, once they are on disk.
#[derive(Clone)]
struct Active {
    spec: ModelSpec,
    files: Vec<PathBuf>,
}

pub struct Ai {
    status: Mutex<AiStatus>,
    active: RwLock<Option<Active>>,
    model: Arc<IdleSlot<Embedder>>,
    wake: Mutex<Sender<Wake>>,
}

impl Ai {
    /// Starts the worker thread. `models_dir` is where model files live.
    pub fn start(app: AppHandle, models_dir: PathBuf) -> Arc<Ai> {
        let (tx, rx) = channel();
        let settings = app.clone();
        let ai = Arc::new(Ai {
            status: Mutex::new(AiStatus::Starting),
            active: RwLock::new(None),
            model: IdleSlot::new(
                "search",
                move || crate::settings::idle_limit(&settings),
                || {},
            ),
            wake: Mutex::new(tx),
        });
        let worker = Arc::clone(&ai);
        std::thread::Builder::new()
            .name("pithpad-ai".into())
            .spawn(move || worker.run(&app, &models_dir, &rx))
            .expect("spawn AI worker");
        ai
    }

    pub fn status(&self) -> AiStatus {
        self.status
            .lock()
            .map(|s| s.clone())
            .unwrap_or(AiStatus::Starting)
    }

    /// The search model and its spec, loading it if it went idle; `None`
    /// while the model isn't ready (or can no longer be loaded).
    pub fn embedder(&self) -> Option<(Arc<Embedder>, ModelSpec)> {
        let active = self.active()?;
        match self
            .model
            .get_or_load(|| Embedder::load(&active.spec, &active.files))
        {
            Ok(e) => Some((e, active.spec)),
            Err(e) => {
                eprintln!("pithpad: couldn't load {}: {e}", active.spec.name);
                None
            }
        }
    }

    /// Id of the search model in use, which is the one vectors are stored
    /// under (`None` while it gets ready). Doesn't load the model.
    pub fn model_id(&self) -> Option<&'static str> {
        self.active().map(|a| a.spec.id)
    }

    fn active(&self) -> Option<Active> {
        self.active.read().ok().and_then(|a| a.clone())
    }

    pub fn notes_changed(&self) {
        self.send(Wake::NotesChanged);
    }

    pub fn retry(&self) {
        self.send(Wake::Retry);
    }

    pub fn model_changed(&self) {
        self.send(Wake::ModelChanged);
    }

    pub fn reindex(&self) {
        self.send(Wake::Reindex);
    }

    pub fn unload(&self) {
        self.set_active(None);
        self.send(Wake::Unload);
    }

    fn send(&self, w: Wake) {
        if let Ok(tx) = self.wake.lock() {
            let _ = tx.send(w);
        }
    }

    fn set_status(&self, app: &AppHandle, status: AiStatus) {
        if let Ok(mut s) = self.status.lock() {
            if *s == status {
                return;
            }
            *s = status.clone();
        }
        let _ = app.emit("ai-status", status);
    }

    /// Switches the model in use; the old one leaves memory.
    fn set_active(&self, active: Option<Active>) {
        if let Ok(mut a) = self.active.write() {
            *a = active;
        }
        self.model.clear();
    }

    fn run(&self, app: &AppHandle, models_dir: &Path, rx: &Receiver<Wake>) {
        'load: loop {
            let spec = app.state::<SettingsStore>().get().search_spec();
            let loaded = self.prepare(app, models_dir, &spec).and_then(|files| {
                self.set_active(Some(Active { spec, files }));
                // Load once now, so a broken file shows up as an error here.
                self.embedder()
                    .map(|_| ())
                    .ok_or_else(|| format!("Couldn't load {}.", spec.name))
            });
            match loaded {
                Ok(()) => {}
                Err(message) => {
                    self.set_active(None);
                    self.set_status(app, AiStatus::Error { message });
                    // Wait for Retry or another model; ignore edits meanwhile.
                    loop {
                        match rx.recv() {
                            Ok(Wake::Retry | Wake::ModelChanged) => continue 'load,
                            Ok(_) => continue,
                            Err(_) => return, // app is closing
                        }
                    }
                }
            };
            let (search, related) = spec.embed_spec().map_or(
                (pithpad_core::MIN_SIMILARITY, pithpad_core::MIN_SIMILARITY),
                |e| (e.min_similarity, e.related_similarity),
            );
            if let Ok(store) = app.state::<AppState>().store.lock() {
                store.set_min_similarity(search, related);
            }

            loop {
                if let Err(message) = self.index_pass(app, &spec) {
                    self.set_status(app, AiStatus::Error { message });
                }
                // Sleep until something changes; a burst of saves is one pass.
                let Ok(first) = rx.recv() else { return };
                let mut wakes = vec![first];
                wakes.extend(rx.try_iter());
                if wakes.contains(&Wake::Unload) {
                    self.set_active(None);
                    self.set_status(
                        app,
                        AiStatus::Error {
                            message: "Models were deleted. Retry downloads the search model again."
                                .into(),
                        },
                    );
                    loop {
                        match rx.recv() {
                            Ok(Wake::Retry | Wake::ModelChanged) => continue 'load,
                            Ok(_) => continue,
                            Err(_) => return,
                        }
                    }
                }
                if wakes.contains(&Wake::ModelChanged) {
                    self.set_active(None);
                    self.set_status(app, AiStatus::Loading);
                    continue 'load;
                }
                if wakes.contains(&Wake::Reindex) {
                    if let Ok(mut store) = app.state::<AppState>().store.lock() {
                        if let Err(e) = store.clear_index() {
                            eprintln!("pithpad: couldn't clear the index: {e}");
                        }
                    }
                }
            }
        }
    }

    /// The model's files, downloading them the first time.
    fn prepare(
        &self,
        app: &AppHandle,
        models_dir: &Path,
        spec: &ModelSpec,
    ) -> Result<Vec<PathBuf>, String> {
        let files = match spec.local_files(models_dir) {
            Some(files) => files,
            None => {
                let mut last_pct = u64::MAX;
                spec.download(models_dir, |done, total| {
                    let pct = done * 100 / total.max(1);
                    if pct != last_pct {
                        last_pct = pct;
                        self.set_status(app, AiStatus::Downloading { done, total });
                    }
                    true
                })
                .map_err(|e| format!("{e}. Check your internet connection and retry."))?
            }
        };
        self.set_status(app, AiStatus::Loading);
        Ok(files)
    }

    /// Embeds every note that needs it, a few at a time. The model is only
    /// loaded when there is something to embed.
    fn index_pass(&self, app: &AppHandle, spec: &ModelSpec) -> Result<(), String> {
        let state = app.state::<AppState>();
        let model = spec.id;
        let status = |s: IndexStatus, done: bool| {
            let (indexed, total, model) = (s.indexed, s.total, spec.name.to_string());
            if done {
                AiStatus::Ready {
                    indexed,
                    total,
                    model,
                }
            } else {
                AiStatus::Indexing {
                    indexed,
                    total,
                    model,
                }
            }
        };
        loop {
            let (jobs, progress) = {
                let mut store = state
                    .store
                    .lock()
                    .map_err(|_| "note store is unavailable")?;
                let jobs = store
                    .next_to_embed(model, BATCH)
                    .map_err(|e| e.to_string())?;
                (jobs, store.index_status(model).map_err(|e| e.to_string())?)
            };
            if jobs.is_empty() {
                self.set_status(app, status(progress, true));
                return Ok(());
            }
            self.set_status(app, status(progress, false));
            let (embedder, _) = self
                .embedder()
                .ok_or_else(|| format!("Couldn't load {}.", spec.name))?;
            for job in jobs {
                // Embed without holding the store, so the UI stays responsive.
                let chunks: Vec<ChunkVector> = match embedder.embed_document(&job.text) {
                    Ok(chunks) => chunks
                        .into_iter()
                        .map(|c| ChunkVector {
                            start: c.start,
                            end: c.end,
                            vector: c.vector,
                        })
                        .collect(),
                    // Index it as empty rather than retrying the same note forever.
                    Err(e) => {
                        eprintln!("pithpad: couldn't embed note {}: {e}", job.id);
                        Vec::new()
                    }
                };
                let mut store = state
                    .store
                    .lock()
                    .map_err(|_| "note store is unavailable")?;
                store
                    .save_embedding(model, &job, &chunks)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
}
