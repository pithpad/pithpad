//! The writing model's worker: Qwen2.5-0.5B on its own thread. It runs one
//! job at a time (summary, title or tags for a note) and streams the answer
//! to the UI through the `writer-output` event.
//!
//! The model is about 490 MB, so it is only downloaded when the person asks
//! for it, loaded on first use, and dropped again after ten idle minutes so
//! it does not sit in memory all day.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use noteai_ai::tasks::{self, NoteInput, Task};
use noteai_ai::{Generator, ModelSpec, QWEN25_05B};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;

pub const WRITE_MODEL: ModelSpec = QWEN25_05B;
/// Free the model's memory after this long without a job.
const IDLE_UNLOAD: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum WriterStatus {
    /// Not downloaded; `bytes` is the download size.
    Missing {
        bytes: u64,
    },
    Downloading {
        done: u64,
        total: u64,
    },
    /// Downloaded, not in memory; the next job loads it (about a second).
    Idle,
    Loading,
    /// In memory, waiting for a job.
    Ready,
    /// Working on job `job`.
    Busy {
        job: u64,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WriteTask {
    Summary,
    Title,
    Tags,
}

impl From<WriteTask> for Task {
    fn from(t: WriteTask) -> Self {
        match t {
            WriteTask::Summary => Task::Summary,
            WriteTask::Title => Task::Title,
            WriteTask::Tags => Task::Tags,
        }
    }
}

/// One message on the `writer-output` event.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WriterOutput {
    /// More text of a streaming answer (summaries only).
    Text {
        job: u64,
        text: String,
    },
    Done {
        job: u64,
        note_id: i64,
        task: WriteTask,
        text: String,
        tags: Vec<String>,
        /// Only the start of a long note was read.
        truncated: bool,
        stopped: bool,
        tokens: usize,
        seconds: f64,
    },
    Error {
        job: u64,
        message: String,
    },
}

enum Msg {
    Download,
    Run {
        job: u64,
        note_id: i64,
        task: WriteTask,
    },
}

pub struct Writer {
    status: Mutex<WriterStatus>,
    tx: Mutex<Sender<Msg>>,
    next_job: AtomicU64,
    /// Jobs with an id at or below this are stopped.
    stop_upto: AtomicU64,
}

impl Writer {
    pub fn start(app: AppHandle, models_dir: PathBuf) -> Arc<Writer> {
        let (tx, rx) = channel();
        let status = if WRITE_MODEL.local_files(&models_dir).is_some() {
            WriterStatus::Idle
        } else {
            WriterStatus::Missing {
                bytes: WRITE_MODEL.approx_bytes,
            }
        };
        let writer = Arc::new(Writer {
            status: Mutex::new(status),
            tx: Mutex::new(tx),
            next_job: AtomicU64::new(1),
            stop_upto: AtomicU64::new(0),
        });
        let worker = Arc::clone(&writer);
        std::thread::Builder::new()
            .name("noteai-writer".into())
            .spawn(move || worker.run(&app, &models_dir, &rx))
            .expect("spawn writer");
        writer
    }

    pub fn status(&self) -> WriterStatus {
        self.status
            .lock()
            .map(|s| s.clone())
            .unwrap_or(WriterStatus::Idle)
    }

    pub fn download(&self) {
        self.send(Msg::Download);
    }

    /// Queues a job and returns its id. A new job stops any earlier one.
    pub fn run_task(&self, note_id: i64, task: WriteTask) -> u64 {
        let job = self.next_job.fetch_add(1, Ordering::SeqCst);
        self.stop_upto.store(job - 1, Ordering::SeqCst);
        self.send(Msg::Run { job, note_id, task });
        job
    }

    /// Stops job `job` (and anything queued before it).
    pub fn stop(&self, job: u64) {
        self.stop_upto.fetch_max(job, Ordering::SeqCst);
    }

    fn stopped(&self, job: u64) -> bool {
        job <= self.stop_upto.load(Ordering::SeqCst)
    }

    fn send(&self, m: Msg) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(m);
        }
    }

    fn set_status(&self, app: &AppHandle, status: WriterStatus) {
        if let Ok(mut s) = self.status.lock() {
            if *s == status {
                return;
            }
            *s = status.clone();
        }
        let _ = app.emit("writer-status", status);
    }

    fn run(&self, app: &AppHandle, models_dir: &Path, rx: &Receiver<Msg>) {
        let mut model: Option<Generator> = None;
        loop {
            let msg = match rx.recv_timeout(IDLE_UNLOAD) {
                Ok(m) => m,
                Err(RecvTimeoutError::Timeout) => {
                    if model.take().is_some() {
                        self.set_status(app, WriterStatus::Idle);
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            match msg {
                Msg::Download => {
                    if let Err(message) = self.files(app, models_dir) {
                        self.set_status(app, WriterStatus::Error { message });
                    } else if model.is_none() {
                        self.set_status(app, WriterStatus::Idle);
                    }
                }
                Msg::Run { job, note_id, task } => {
                    if self.stopped(job) {
                        continue;
                    }
                    let out = self.job(app, models_dir, &mut model, job, note_id, task);
                    let out = out.unwrap_or_else(|message| WriterOutput::Error { job, message });
                    let _ = app.emit("writer-output", out);
                    let after = match (&model, self.status()) {
                        (_, WriterStatus::Error { .. }) => None,
                        (Some(_), _) => Some(WriterStatus::Ready),
                        (None, _) => Some(WriterStatus::Idle),
                    };
                    if let Some(s) = after {
                        self.set_status(app, s);
                    }
                }
            }
        }
    }

    /// Paths of the model files, downloading them if needed.
    fn files(&self, app: &AppHandle, models_dir: &Path) -> Result<Vec<PathBuf>, String> {
        if let Some(files) = WRITE_MODEL.local_files(models_dir) {
            return Ok(files);
        }
        let mut last_pct = u64::MAX;
        WRITE_MODEL
            .download(models_dir, |done, total| {
                let pct = done * 100 / total.max(1);
                if pct != last_pct {
                    last_pct = pct;
                    self.set_status(app, WriterStatus::Downloading { done, total });
                }
            })
            .map_err(|e| format!("{e}. Check your internet connection and try again."))
    }

    fn job(
        &self,
        app: &AppHandle,
        models_dir: &Path,
        model: &mut Option<Generator>,
        job: u64,
        note_id: i64,
        task: WriteTask,
    ) -> Result<WriterOutput, String> {
        if model.is_none() {
            let files = self.files(app, models_dir).inspect_err(|message| {
                self.set_status(
                    app,
                    WriterStatus::Error {
                        message: message.clone(),
                    },
                );
            })?;
            self.set_status(app, WriterStatus::Loading);
            let g = Generator::load(&files).map_err(|e| {
                let message = format!("Couldn't load {}: {e}", WRITE_MODEL.name);
                self.set_status(
                    app,
                    WriterStatus::Error {
                        message: message.clone(),
                    },
                );
                message
            })?;
            *model = Some(g);
        }
        let generator = model.as_mut().expect("loaded above");
        self.set_status(app, WriterStatus::Busy { job });

        // Read the note, then let go of the store while the model works.
        let (note, vault_tags) = {
            let state = app.state::<AppState>();
            let store = state
                .store
                .lock()
                .map_err(|_| "note store is unavailable")?;
            let note = store.get_note(note_id).map_err(|e| e.to_string())?;
            let tags = store.list_tags().map_err(|e| e.to_string())?;
            (note, tags.into_iter().map(|t| t.tag).collect::<Vec<_>>())
        };
        if note.title.trim().is_empty() && note.body.trim().is_empty() {
            return Err("This note is empty. Write something first.".into());
        }
        let input = NoteInput {
            title: &note.title,
            body: &note.body,
            tags: &note.tags,
            vault_tags: &vault_tags,
        };
        let started = Instant::now();
        let out = tasks::run(generator, task.into(), &input, |piece| {
            let _ = app.emit(
                "writer-output",
                WriterOutput::Text {
                    job,
                    text: piece.to_string(),
                },
            );
            !self.stopped(job)
        })
        .map_err(|e| e.to_string())?;
        Ok(WriterOutput::Done {
            job,
            note_id,
            task,
            text: out.text,
            tags: out.tags,
            truncated: out.truncated,
            stopped: out.generated.stopped,
            tokens: out.generated.tokens,
            seconds: started.elapsed().as_secs_f64(),
        })
    }
}
