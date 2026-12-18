//! The writing model's worker, on its own thread. It runs one job at a time
//! (a summary, title or tags for a note, or an answer to a question) and
//! streams text to the UI through the `writer-output` event.
//!
//! The model is chosen in settings and only downloaded on request. It loads
//! on first use (or at startup, if the person prefers) and, unless they
//! turned it off, leaves memory again after a few idle minutes (see
//! [`IdleSlot`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use pithpad_ai::ask::{self, Source};
use pithpad_ai::tasks::{self, NoteInput, Rewrite, Task};
use pithpad_ai::{Generator, ModelSpec};
use pithpad_core::AskSource;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::ai::Ai;
use crate::idle::IdleSlot;
use crate::settings::{SettingsStore, Speed};
use crate::AppState;

/// Notes read to answer a question, and characters quoted from each.
const ASK_NOTES: usize = 4;
const ASK_CHARS_PER_NOTE: usize = 600;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum WriterStatus {
    /// The chosen model is not downloaded; `bytes` is its size.
    Missing {
        model: String,
        id: String,
        bytes: u64,
    },
    /// Downloaded, not in memory; the next job loads it (a second or two).
    Idle {
        model: String,
    },
    Loading {
        model: String,
    },
    /// In memory, waiting for a job.
    Ready {
        model: String,
    },
    /// Working on job `job`.
    Busy {
        model: String,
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
    /// Rewrites of a selected passage.
    Grammar,
    List,
}

impl WriteTask {
    /// The job on a whole note, if this is one.
    fn note_task(self) -> Option<Task> {
        match self {
            WriteTask::Summary => Some(Task::Summary),
            WriteTask::Title => Some(Task::Title),
            WriteTask::Tags => Some(Task::Tags),
            WriteTask::Grammar | WriteTask::List => None,
        }
    }

    /// The rewrite of a selection, if this is one.
    fn rewrite(self) -> Option<Rewrite> {
        match self {
            WriteTask::Grammar => Some(Rewrite::Grammar),
            WriteTask::List => Some(Rewrite::List),
            _ => None,
        }
    }
}

/// A citation as the UI needs it: which answer text rests on which quote.
#[derive(Debug, Clone, Serialize)]
pub struct CitationOut {
    /// Byte range in the answer.
    pub start: usize,
    pub end: usize,
    /// Index into the sources (0-based).
    pub source: usize,
    /// Byte range in that source's excerpt.
    pub quote_start: usize,
    pub quote_end: usize,
}

/// One message on the `writer-output` event.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WriterOutput {
    /// More text of a streaming answer.
    Text {
        job: u64,
        text: String,
    },
    /// The notes an answer will be drawn from, sent before the answer.
    Sources {
        job: u64,
        sources: Vec<AskSource>,
        total_notes: i64,
    },
    Done {
        job: u64,
        /// The note worked on (none for questions).
        note_id: Option<i64>,
        task: Option<WriteTask>,
        text: String,
        tags: Vec<String>,
        citations: Vec<CitationOut>,
        /// Only the start of a long note was read.
        truncated: bool,
        stopped: bool,
        tokens: usize,
        seconds: f64,
        model: String,
    },
    Error {
        job: u64,
        message: String,
    },
}

enum Msg {
    Run {
        job: u64,
        note_id: i64,
        task: WriteTask,
    },
    Ask {
        job: u64,
        question: String,
    },
    Rewrite {
        job: u64,
        note_id: i64,
        task: WriteTask,
        text: String,
    },
    /// The chosen model or its files changed: recheck, maybe reload.
    Refresh,
    /// Drop the model from memory now.
    Unload,
    /// The model left memory for being idle: update the status.
    Unloaded,
}

/// The model in memory, with the spec it was loaded from.
struct Loaded {
    spec: ModelSpec,
    generator: Generator,
}

pub struct Writer {
    status: Mutex<WriterStatus>,
    model: Arc<IdleSlot<Mutex<Loaded>>>,
    tx: Mutex<Sender<Msg>>,
    next_job: AtomicU64,
    /// Jobs with an id at or below this are stopped.
    stop_upto: AtomicU64,
}

impl Writer {
    pub fn start(app: AppHandle, models_dir: PathBuf) -> Arc<Writer> {
        let (tx, rx) = channel();
        let (settings, unloaded) = (app.clone(), Mutex::new(tx.clone()));
        let writer = Arc::new(Writer {
            status: Mutex::new(WriterStatus::Error {
                message: "starting".into(),
            }),
            model: IdleSlot::new(
                "writer",
                move || crate::settings::idle_limit(&settings),
                move || {
                    if let Ok(tx) = unloaded.lock() {
                        let _ = tx.send(Msg::Unloaded);
                    }
                },
            ),
            tx: Mutex::new(tx),
            next_job: AtomicU64::new(1),
            stop_upto: AtomicU64::new(0),
        });
        writer.set_status(&app, resting_status(&app, &models_dir, None));
        let worker = Arc::clone(&writer);
        std::thread::Builder::new()
            .name("pithpad-writer".into())
            .spawn(move || worker.run(&app, &models_dir, &rx))
            .expect("spawn writer");
        writer
    }

    pub fn status(&self) -> WriterStatus {
        self.status
            .lock()
            .map(|s| s.clone())
            .unwrap_or(WriterStatus::Error {
                message: "unavailable".into(),
            })
    }

    /// Queues a note job and returns its id. A new job stops earlier ones.
    pub fn run_task(&self, note_id: i64, task: WriteTask) -> u64 {
        let job = self.new_job();
        self.send(Msg::Run { job, note_id, task });
        job
    }

    /// Queues a rewrite of `text`, selected in note `note_id`.
    pub fn rewrite(&self, note_id: i64, task: WriteTask, text: String) -> u64 {
        let job = self.new_job();
        self.send(Msg::Rewrite {
            job,
            note_id,
            task,
            text,
        });
        job
    }

    /// Queues a question and returns its job id.
    pub fn ask(&self, question: String) -> u64 {
        let job = self.new_job();
        self.send(Msg::Ask { job, question });
        job
    }

    /// Stops job `job` (and anything queued before it).
    pub fn stop(&self, job: u64) {
        self.stop_upto.fetch_max(job, Ordering::SeqCst);
    }

    /// Model files appeared or the choice changed.
    pub fn files_changed(&self, _app: &AppHandle) {
        self.send(Msg::Refresh);
    }

    pub fn unload(&self) {
        self.send(Msg::Unload);
    }

    fn new_job(&self) -> u64 {
        let job = self.next_job.fetch_add(1, Ordering::SeqCst);
        self.stop_upto.store(job - 1, Ordering::SeqCst);
        job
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
        let settings = app.state::<SettingsStore>();
        if !settings.get().load_on_first_use {
            let _ = self.ensure_loaded(app, models_dir);
            self.rest(app, models_dir);
        }
        while let Ok(msg) = rx.recv() {
            match msg {
                Msg::Unload => self.model.clear(),
                Msg::Unloaded => {}
                Msg::Refresh => {
                    // A different model was chosen: let the old one go.
                    if self
                        .loaded_spec()
                        .is_some_and(|s| s.id != settings.get().writing_model)
                    {
                        self.model.clear();
                    }
                    if !self.model.is_loaded() && !settings.get().load_on_first_use {
                        let _ = self.ensure_loaded(app, models_dir);
                    }
                }
                Msg::Run { job, note_id, task } => {
                    if self.stopped(job) {
                        continue;
                    }
                    let (out, speed) = self
                        .note_job(app, models_dir, job, note_id, task)
                        .unwrap_or_else(|message| (WriterOutput::Error { job, message }, None));
                    self.finish(app, out, speed);
                }
                Msg::Rewrite {
                    job,
                    note_id,
                    task,
                    text,
                } => {
                    if self.stopped(job) {
                        continue;
                    }
                    let (out, speed) = self
                        .rewrite_job(app, models_dir, job, note_id, task, &text)
                        .unwrap_or_else(|message| (WriterOutput::Error { job, message }, None));
                    self.finish(app, out, speed);
                }
                Msg::Ask { job, question } => {
                    if self.stopped(job) {
                        continue;
                    }
                    let (out, speed) = self
                        .ask_job(app, models_dir, job, &question)
                        .unwrap_or_else(|message| (WriterOutput::Error { job, message }, None));
                    self.finish(app, out, speed);
                }
            }
            self.rest(app, models_dir);
        }
    }

    /// The spec of the model in memory, if any.
    fn loaded_spec(&self) -> Option<ModelSpec> {
        let m = self.model.peek()?;
        let spec = m.lock().ok()?.spec;
        Some(spec)
    }

    /// Sends a job's result and remembers the speed it ran at.
    fn finish(&self, app: &AppHandle, out: WriterOutput, speed: Option<f64>) {
        if let (WriterOutput::Done { model, .. }, Some(tps)) = (&out, speed) {
            let speed = Speed {
                model: model.clone(),
                tokens_per_second: tps,
                threads: std::env::var("RAYON_NUM_THREADS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(pithpad_ai::default_threads),
            };
            let _ = app
                .state::<SettingsStore>()
                .update(|s| s.last_speed = Some(speed));
        }
        let _ = app.emit("writer-output", out);
        // Give back what the job used for its working memory.
        pithpad_ai::release_memory();
    }

    /// The status between jobs.
    fn rest(&self, app: &AppHandle, models_dir: &Path) {
        let loaded = self.loaded_spec();
        if matches!(self.status(), WriterStatus::Error { .. }) && loaded.is_none() {
            // Keep a load error visible until something changes.
            let fresh = resting_status(app, models_dir, None);
            if matches!(fresh, WriterStatus::Missing { .. }) {
                self.set_status(app, fresh);
            }
            return;
        }
        self.set_status(app, resting_status(app, models_dir, loaded));
    }

    /// The chosen model, loading it unless it is already in memory.
    fn ensure_loaded(
        &self,
        app: &AppHandle,
        models_dir: &Path,
    ) -> Result<Arc<Mutex<Loaded>>, String> {
        let spec = app.state::<SettingsStore>().get().writing_spec();
        if self.loaded_spec().is_some_and(|s| s.id != spec.id) {
            self.model.clear();
        }
        self.model.get_or_load(|| {
            let files = spec.local_files(models_dir).ok_or_else(|| {
                format!(
                    "{} isn't downloaded yet. Download it in Settings or the writing panel.",
                    spec.name
                )
            })?;
            self.set_status(
                app,
                WriterStatus::Loading {
                    model: spec.name.into(),
                },
            );
            let generator = Generator::load(&spec, &files).map_err(|e| {
                let message = format!("Couldn't load {}: {e}", spec.name);
                self.set_status(
                    app,
                    WriterStatus::Error {
                        message: message.clone(),
                    },
                );
                message
            })?;
            Ok(Mutex::new(Loaded { spec, generator }))
        })
    }

    fn rewrite_job(
        &self,
        app: &AppHandle,
        models_dir: &Path,
        job: u64,
        note_id: i64,
        task: WriteTask,
        text: &str,
    ) -> Result<(WriterOutput, Option<f64>), String> {
        let kind = task.rewrite().ok_or("not a rewrite")?;
        // Images never reach the model; the UI puts any back after the result.
        let text = &pithpad_core::strip_images(text);
        if text.trim().is_empty() {
            return Err("Select some text first.".into());
        }
        if text.chars().count() > tasks::MAX_REWRITE_CHARS {
            return Err(format!(
                "That's a long selection. Select at most {} characters, a few paragraphs.",
                tasks::MAX_REWRITE_CHARS
            ));
        }
        let model = self.ensure_loaded(app, models_dir)?;
        let mut loaded = model
            .lock()
            .map_err(|_| "the writing model is unavailable")?;
        let name = loaded.spec.name.to_string();
        self.set_status(
            app,
            WriterStatus::Busy {
                model: name.clone(),
                job,
            },
        );
        let started = Instant::now();
        let (out, generated) = tasks::rewrite(&mut loaded.generator, kind, text, |piece| {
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
        let speed = generated.tokens_per_second();
        Ok((
            WriterOutput::Done {
                job,
                note_id: Some(note_id),
                task: Some(task),
                text: out,
                tags: Vec::new(),
                citations: Vec::new(),
                truncated: false,
                stopped: generated.stopped,
                tokens: generated.tokens,
                seconds: started.elapsed().as_secs_f64(),
                model: name,
            },
            speed,
        ))
    }

    fn note_job(
        &self,
        app: &AppHandle,
        models_dir: &Path,
        job: u64,
        note_id: i64,
        task: WriteTask,
    ) -> Result<(WriterOutput, Option<f64>), String> {
        // Read the note first, then let go of the store while the model works.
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
        // The writing model gets the text only, never images.
        let body = pithpad_core::strip_images(&note.body);
        if note.title.trim().is_empty() && body.trim().is_empty() {
            return Err("This note is empty. Write something first.".into());
        }
        let model = self.ensure_loaded(app, models_dir)?;
        let mut loaded = model
            .lock()
            .map_err(|_| "the writing model is unavailable")?;
        let name = loaded.spec.name.to_string();
        self.set_status(
            app,
            WriterStatus::Busy {
                model: name.clone(),
                job,
            },
        );
        let input = NoteInput {
            title: &note.title,
            body: &body,
            tags: &note.tags,
            vault_tags: &vault_tags,
        };
        let started = Instant::now();
        let kind = task.note_task().ok_or("not a note task")?;
        let out = tasks::run(&mut loaded.generator, kind, &input, |piece| {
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
        let speed = out.generated.tokens_per_second();
        Ok((
            WriterOutput::Done {
                job,
                note_id: Some(note_id),
                task: Some(task),
                text: out.text,
                tags: out.tags,
                citations: Vec::new(),
                truncated: out.truncated,
                stopped: out.generated.stopped,
                tokens: out.generated.tokens,
                seconds: started.elapsed().as_secs_f64(),
                model: name,
            },
            speed,
        ))
    }

    fn ask_job(
        &self,
        app: &AppHandle,
        models_dir: &Path,
        job: u64,
        question: &str,
    ) -> Result<(WriterOutput, Option<f64>), String> {
        let question = question.trim();
        if question.is_empty() {
            return Err("Type a question first.".into());
        }
        let ai = app.state::<Arc<Ai>>();
        let (embedder, search) = ai
            .embedder()
            .ok_or("The search model is still getting ready. Try again in a moment.")?;
        let embed_spec = search.embed_spec().ok_or("search model has no settings")?;
        let started = Instant::now();
        let query = embedder.embed_query(question).map_err(|e| e.to_string())?;
        let (sources, total_notes) = {
            let state = app.state::<AppState>();
            let store = state
                .store
                .lock()
                .map_err(|_| "note store is unavailable")?;
            let sources = store
                .ask_sources(
                    question,
                    Some(&query),
                    search.id,
                    ASK_NOTES,
                    ASK_CHARS_PER_NOTE,
                )
                .map_err(|e| e.to_string())?;
            (sources, store.count_notes().map_err(|e| e.to_string())?)
        };
        let _ = app.emit(
            "writer-output",
            WriterOutput::Sources {
                job,
                sources: sources.clone(),
                total_notes,
            },
        );
        let done = |text: String, citations, stopped, tokens, model: String| WriterOutput::Done {
            job,
            note_id: None,
            task: None,
            text,
            tags: Vec::new(),
            citations,
            truncated: false,
            stopped,
            tokens,
            seconds: started.elapsed().as_secs_f64(),
            model,
        };
        if sources.is_empty() {
            let none = done(
                "No note matches this question.".into(),
                Vec::new(),
                false,
                0,
                String::new(),
            );
            return Ok((none, None));
        }

        let model = self.ensure_loaded(app, models_dir)?;
        let mut loaded = model
            .lock()
            .map_err(|_| "the writing model is unavailable")?;
        let name = loaded.spec.name.to_string();
        self.set_status(
            app,
            WriterStatus::Busy {
                model: name.clone(),
                job,
            },
        );
        let texts: Vec<Source<'_>> = sources
            .iter()
            .map(|s| Source {
                title: &s.note.title,
                text: &s.excerpt,
            })
            .collect();
        let (answer, generated) = ask::answer(&mut loaded.generator, question, &texts, |piece| {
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
        let excerpts: Vec<&str> = sources.iter().map(|s| s.excerpt.as_str()).collect();
        let citations = ask::cite(&embedder, &embed_spec, &answer, &excerpts)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|c| CitationOut {
                start: c.answer.start,
                end: c.answer.end,
                source: c.source,
                quote_start: c.quote.start,
                quote_end: c.quote.end,
            })
            .collect();
        let speed = generated.tokens_per_second();
        Ok((
            done(answer, citations, generated.stopped, generated.tokens, name),
            speed,
        ))
    }
}

/// The status when no job runs: missing, idle (on disk) or ready (loaded).
fn resting_status(app: &AppHandle, models_dir: &Path, loaded: Option<ModelSpec>) -> WriterStatus {
    let spec = app.state::<SettingsStore>().get().writing_spec();
    match loaded {
        Some(m) if m.id == spec.id => WriterStatus::Ready {
            model: m.name.into(),
        },
        _ if spec.local_files(models_dir).is_some() => WriterStatus::Idle {
            model: spec.name.into(),
        },
        _ => WriterStatus::Missing {
            model: spec.name.into(),
            id: spec.id.into(),
            bytes: spec.approx_bytes,
        },
    }
}
