//! Model downloads asked for in settings (or the writing panel): one at a
//! time on their own thread, with progress on the `model-download` event
//! and a Cancel that keeps the partial file so the next try resumes.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use pithpad_ai::{model_by_id, Error as AiError};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::writer::Writer;

/// One message on the `model-download` event.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum DownloadEvent {
    Queued { id: String },
    Downloading { id: String, done: u64, total: u64 },
    Done { id: String },
    Cancelled { id: String },
    Error { id: String, message: String },
}

#[derive(Default)]
struct Queue {
    waiting: VecDeque<String>,
    active: Option<(String, u64, u64)>,
}

pub struct Downloads {
    queue: Mutex<Queue>,
    wake: Condvar,
    cancel: AtomicBool,
}

impl Downloads {
    pub fn start(app: AppHandle, models_dir: PathBuf) -> Arc<Downloads> {
        let d = Arc::new(Downloads {
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            cancel: AtomicBool::new(false),
        });
        let worker = Arc::clone(&d);
        std::thread::Builder::new()
            .name("pithpad-downloads".into())
            .spawn(move || worker.run(&app, &models_dir))
            .expect("spawn downloads");
        d
    }

    /// Queues model `id` (no-op if it is queued or downloading already).
    pub fn request(&self, app: &AppHandle, id: &str) -> Result<(), String> {
        model_by_id(id).ok_or_else(|| format!("unknown model {id}"))?;
        let mut q = self.queue.lock().map_err(|_| "downloads are unavailable")?;
        let busy =
            q.active.as_ref().is_some_and(|a| a.0 == id) || q.waiting.iter().any(|w| w == id);
        if !busy {
            q.waiting.push_back(id.to_string());
            let _ = app.emit("model-download", DownloadEvent::Queued { id: id.into() });
            self.wake.notify_one();
        }
        Ok(())
    }

    /// Cancels model `id`, queued or downloading.
    pub fn cancel(&self, app: &AppHandle, id: &str) {
        if let Ok(mut q) = self.queue.lock() {
            let before = q.waiting.len();
            q.waiting.retain(|w| w != id);
            if q.waiting.len() != before {
                let _ = app.emit("model-download", DownloadEvent::Cancelled { id: id.into() });
            }
            if q.active.as_ref().is_some_and(|a| a.0 == id) {
                self.cancel.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Progress of every download in flight, for a page that opens late.
    pub fn snapshot(&self) -> Vec<DownloadEvent> {
        let Ok(q) = self.queue.lock() else {
            return Vec::new();
        };
        q.active
            .iter()
            .map(|(id, done, total)| DownloadEvent::Downloading {
                id: id.clone(),
                done: *done,
                total: *total,
            })
            .chain(
                q.waiting
                    .iter()
                    .map(|id| DownloadEvent::Queued { id: id.clone() }),
            )
            .collect()
    }

    fn run(&self, app: &AppHandle, models_dir: &std::path::Path) {
        loop {
            let id = {
                let Ok(mut q) = self.queue.lock() else { return };
                loop {
                    if let Some(id) = q.waiting.pop_front() {
                        q.active = Some((id.clone(), 0, 0));
                        break id;
                    }
                    q = match self.wake.wait(q) {
                        Ok(q) => q,
                        Err(_) => return,
                    };
                }
            };
            self.cancel.store(false, Ordering::SeqCst);
            let Some(spec) = model_by_id(&id) else {
                continue;
            };
            let mut last = Instant::now() - Duration::from_secs(1);
            let result = spec.download(models_dir, |done, total| {
                if let Ok(mut q) = self.queue.lock() {
                    q.active = Some((id.clone(), done, total));
                }
                // Four updates a second is plenty for a progress bar.
                if last.elapsed() >= Duration::from_millis(250) || done == total {
                    last = Instant::now();
                    let _ = app.emit(
                        "model-download",
                        DownloadEvent::Downloading {
                            id: id.clone(),
                            done,
                            total,
                        },
                    );
                }
                !self.cancel.load(Ordering::SeqCst)
            });
            if let Ok(mut q) = self.queue.lock() {
                q.active = None;
            }
            let event = match result {
                Ok(_) => DownloadEvent::Done { id: id.clone() },
                Err(AiError::Cancelled) => DownloadEvent::Cancelled { id: id.clone() },
                Err(e) => DownloadEvent::Error {
                    id: id.clone(),
                    message: format!("{e}. Check your internet connection and try again."),
                },
            };
            if matches!(event, DownloadEvent::Done { .. }) {
                if let Some(w) = app.try_state::<Arc<Writer>>() {
                    w.files_changed(app);
                }
            }
            let _ = app.emit("model-download", event);
        }
    }
}
