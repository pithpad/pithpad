//! The background AI worker. One thread downloads the embedding model (once),
//! loads it, then keeps the search index current: it embeds every note that
//! changed and sleeps until the next change. The UI hears about progress
//! through the `ai-status` event.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, RwLock};

use noteai_ai::{Embedder, ModelSpec, MINILM};
use noteai_core::{ChunkVector, IndexStatus};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;

/// The embedding model the app ships with.
pub const EMBED_MODEL: ModelSpec = MINILM;
/// Notes embedded per store lock; small, so typing never waits long.
const BATCH: usize = 4;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum AiStatus {
    Starting,
    Downloading { done: u64, total: u64 },
    Loading,
    Indexing { indexed: i64, total: i64 },
    Ready { indexed: i64, total: i64 },
    Error { message: String },
}

enum Wake {
    NotesChanged,
    Retry,
}

pub struct Ai {
    status: Mutex<AiStatus>,
    embedder: RwLock<Option<Arc<Embedder>>>,
    wake: Mutex<Sender<Wake>>,
}

impl Ai {
    /// Starts the worker thread. `models_dir` is where model files live.
    pub fn start(app: AppHandle, models_dir: PathBuf) -> Arc<Ai> {
        let (tx, rx) = channel();
        let ai = Arc::new(Ai {
            status: Mutex::new(AiStatus::Starting),
            embedder: RwLock::new(None),
            wake: Mutex::new(tx),
        });
        let worker = Arc::clone(&ai);
        std::thread::Builder::new()
            .name("noteai-ai".into())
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

    /// The loaded embedder, or `None` while downloading or loading.
    pub fn embedder(&self) -> Option<Arc<Embedder>> {
        self.embedder.read().ok().and_then(|e| e.clone())
    }

    /// Tells the worker that notes changed and the index may be stale.
    pub fn notes_changed(&self) {
        self.send(Wake::NotesChanged);
    }

    /// Asks the worker to try again after an error (say, no network).
    pub fn retry(&self) {
        self.send(Wake::Retry);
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

    fn run(&self, app: &AppHandle, models_dir: &std::path::Path, rx: &Receiver<Wake>) {
        let embedder = loop {
            match self.load(app, models_dir) {
                Ok(e) => break Arc::new(e),
                Err(message) => {
                    self.set_status(app, AiStatus::Error { message });
                    // Wait for the person to press Retry; ignore edits meanwhile.
                    loop {
                        match rx.recv() {
                            Ok(Wake::Retry) => break,
                            Ok(Wake::NotesChanged) => continue,
                            Err(_) => return, // app is closing
                        }
                    }
                }
            }
        };
        if let Ok(mut slot) = self.embedder.write() {
            *slot = Some(Arc::clone(&embedder));
        }
        loop {
            if let Err(message) = self.index_pass(app, &embedder) {
                self.set_status(app, AiStatus::Error { message });
            }
            // Sleep until something changes; collapse a burst of saves into one pass.
            if rx.recv().is_err() {
                return;
            }
            while rx.try_recv().is_ok() {}
        }
    }

    fn load(&self, app: &AppHandle, models_dir: &std::path::Path) -> Result<Embedder, String> {
        let files = match EMBED_MODEL.local_files(models_dir) {
            Some(files) => files,
            None => {
                let mut last_pct = u64::MAX;
                EMBED_MODEL
                    .download(models_dir, |done, total| {
                        let pct = done * 100 / total.max(1);
                        if pct != last_pct {
                            last_pct = pct;
                            self.set_status(app, AiStatus::Downloading { done, total });
                        }
                    })
                    .map_err(|e| format!("{e}. Check your internet connection and retry."))?
            }
        };
        self.set_status(app, AiStatus::Loading);
        Embedder::load(&files).map_err(|e| e.to_string())
    }

    /// Embeds every note that needs it, a few at a time.
    fn index_pass(&self, app: &AppHandle, embedder: &Embedder) -> Result<(), String> {
        let state = app.state::<AppState>();
        let model = EMBED_MODEL.id;
        let status = |s: IndexStatus, done: bool| {
            let (indexed, total) = (s.indexed, s.total);
            if done {
                AiStatus::Ready { indexed, total }
            } else {
                AiStatus::Indexing { indexed, total }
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
                        eprintln!("noteai: couldn't embed note {}: {e}", job.id);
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
