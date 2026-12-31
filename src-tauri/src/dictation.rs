//! Voice typing. The microphone is opened here rather than in the web page
//! (WebKitGTK has no dependable microphone access), and a thread per
//! dictation turns what it hears into words, sent on the `dictation` event.
//! Audio stays in memory and is dropped as soon as it has been heard.
//!
//! The window that starts a dictation names it (`job`), so it can tell its
//! own events from the other window's. One runs at a time.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use pithpad_ai::{ModelSpec, Recognizer, Resampler, SPEECH_EN};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::idle::IdleSlot;
use crate::settings::{idle_limit, SettingsStore};

/// The model voice typing uses.
pub const MODEL: ModelSpec = SPEECH_EN;

/// The microphone closes by itself after this long without a word.
const GIVE_UP: Duration = Duration::from_secs(120);
/// A microphone that has sent only zeros for this long is muted or blocked.
const MUTED_AFTER: Duration = Duration::from_secs(3);
/// More threads than this don't make it faster (measured).
const MAX_THREADS: usize = 4;

/// One message on the `dictation` event.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Event {
    /// The microphone is on.
    Listening { job: String },
    /// Nothing but silence arrives: muted, or not allowed.
    Muted { job: String },
    /// `text`: finished words to add. `open`: the sentence being spoken,
    /// replacing the last one.
    Text {
        job: String,
        text: String,
        open: Option<String>,
    },
    /// It ended; every word has been sent.
    Done { job: String },
    /// It ended because of a problem; the words before it have been sent.
    Error { job: String, message: String },
}

enum Input {
    Audio(Vec<f32>),
    Stop,
    Failed(String),
}

struct Running {
    job: String,
    input: Sender<Input>,
}

pub struct Dictation {
    model: Arc<IdleSlot<Recognizer>>,
    models_dir: PathBuf,
    running: Mutex<Option<Running>>,
}

impl Dictation {
    pub fn new(app: AppHandle, models_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            model: IdleSlot::new("speech", move || idle_limit(&app), || {}),
            models_dir,
            running: Mutex::new(None),
        })
    }

    pub fn is_downloaded(&self) -> bool {
        MODEL.local_files(&self.models_dir).is_some()
    }

    /// Starts listening, ending any other dictation first.
    pub fn start(self: &Arc<Self>, app: &AppHandle, job: String) -> Result<(), String> {
        if !self.is_downloaded() {
            return Err("Download the voice typing model first, in Models & settings.".into());
        }
        let threads = app
            .try_state::<SettingsStore>()
            .and_then(|s| s.get().threads)
            .unwrap_or_else(pithpad_ai::default_threads)
            .min(MAX_THREADS);
        let (input, heard) = channel();
        let old = self.lock().replace(Running {
            job: job.clone(),
            input: input.clone(),
        });
        if let Some(old) = old {
            let _ = old.input.send(Input::Stop);
        }
        let (me, app) = (Arc::clone(self), app.clone());
        std::thread::Builder::new()
            .name("pithpad-dictation".into())
            .spawn(move || {
                let send = |e: Event| {
                    let _ = app.emit("dictation", e);
                };
                let work = std::panic::AssertUnwindSafe(|| {
                    listen(&job, input, &heard, &send, || {
                        me.model.get_or_load(|| load(&me.models_dir, threads))
                    })
                });
                let result = std::panic::catch_unwind(work)
                    .unwrap_or_else(|_| Err("Voice typing stopped unexpectedly.".into()));
                let mut running = me.lock();
                if running.as_ref().is_some_and(|r| r.job == job) {
                    *running = None;
                }
                drop(running);
                send(match result {
                    Ok(()) => Event::Done { job },
                    Err(message) => Event::Error { job, message },
                });
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Ends dictation `job`, or whichever runs. The last words and `Done`
    /// follow as events.
    pub fn stop(&self, job: Option<&str>) {
        if let Some(r) = self.lock().as_ref() {
            if job.is_none_or(|j| j == r.job) {
                let _ = r.input.send(Input::Stop);
            }
        }
    }

    /// Stops and drops the model from memory, before its files are deleted.
    pub fn unload(&self) {
        self.stop(None);
        self.model.clear();
    }

    fn lock(&self) -> MutexGuard<'_, Option<Running>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn load(models_dir: &Path, threads: usize) -> Result<Recognizer, String> {
    let files = MODEL
        .local_files(models_dir)
        .ok_or("The voice typing model is missing. Download it again in Models & settings.")?;
    Recognizer::load(&MODEL, &files, threads).map_err(|e| e.to_string())
}

/// Listens until told to stop, or until nothing has been said for a while.
fn listen(
    job: &str,
    input: Sender<Input>,
    heard: &Receiver<Input>,
    send: &dyn Fn(Event),
    model: impl FnOnce() -> Result<Arc<Recognizer>, String>,
) -> Result<(), String> {
    // The microphone first: what is said while the model loads is kept.
    let (stream, rate) = open_microphone(input)?;
    send(Event::Listening { job: job.into() });
    let model = model()?;
    let mut dictation = model.dictation().map_err(|e| e.to_string())?;
    let mut resampler = Resampler::new(rate);
    let text = |text: String, open: Option<String>| {
        if !text.is_empty() || open.is_some() {
            send(Event::Text {
                job: job.into(),
                text,
                open,
            });
        }
    };

    let started = Instant::now();
    let mut last_word = Instant::now();
    let mut silent = true;
    let mut told_muted = false;
    let mut result = Ok(());
    loop {
        match heard.recv_timeout(Duration::from_millis(500)) {
            Ok(Input::Audio(samples)) => {
                silent = silent && samples.iter().all(|s| *s == 0.0);
                let h = dictation.push(&resampler.push(&samples));
                if !h.text.is_empty() || h.open.as_ref().is_some_and(|o| !o.is_empty()) {
                    last_word = Instant::now();
                }
                text(h.text, h.open);
            }
            Ok(Input::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Input::Failed(message)) => {
                result = Err(message);
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if silent && !told_muted && started.elapsed() > MUTED_AFTER {
            told_muted = true;
            send(Event::Muted { job: job.into() });
        }
        if last_word.elapsed() > GIVE_UP {
            break;
        }
    }
    // Microphone off, then whatever it had already sent.
    drop(stream);
    for rest in heard.try_iter() {
        if let Input::Audio(samples) = rest {
            let h = dictation.push(&resampler.push(&samples));
            text(h.text, h.open);
        }
    }
    text(dictation.finish(), Some(String::new()));
    result
}

/// Opens the default microphone; its sound arrives as mono on `input`.
/// Returns the stream (dropping it closes the microphone) and its rate.
fn open_microphone(input: Sender<Input>) -> Result<(cpal::Stream, u32), String> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or("No microphone was found.")?;
    let config = device.default_input_config().map_err(explain)?;
    let rate = config.sample_rate();
    macro_rules! open {
        ($($format:ident => $sample:ty),*) => {
            match config.sample_format() {
                $(cpal::SampleFormat::$format => {
                    stream::<$sample>(&device, config.config(), input)
                })*
                other => return Err(format!("This microphone's format ({other}) isn't supported.")),
            }
        };
    }
    let stream = open!(
        F32 => f32, F64 => f64, I8 => i8, I16 => i16, I24 => cpal::I24, I32 => i32,
        U8 => u8, U16 => u16, U32 => u32
    )
    .map_err(explain)?;
    stream.play().map_err(explain)?;
    Ok((stream, rate))
}

fn stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    input: Sender<Input>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let channels = usize::from(config.channels).max(1);
    let errors = input.clone();
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let _ = input.send(Input::Audio(mono(data, channels)));
        },
        move |e| {
            use cpal::ErrorKind::*;
            // The stream carries on after these.
            if !matches!(e.kind(), DeviceChanged | RealtimeDenied | Xrun) {
                let _ = errors.send(Input::Failed(explain(e)));
            }
        },
        Some(Duration::from_secs(5)),
    )
}

/// Averages the channels of each frame.
fn mono<T: cpal::Sample>(data: &[T], channels: usize) -> Vec<f32>
where
    f32: cpal::FromSample<T>,
{
    data.chunks(channels)
        .map(|frame| {
            let sum: f32 = frame.iter().map(|s| s.to_sample::<f32>()).sum();
            sum / frame.len() as f32
        })
        .collect()
}

fn explain(e: cpal::Error) -> String {
    use cpal::ErrorKind::*;
    match e.kind() {
        DeviceNotAvailable | StreamInvalidated => "The microphone was disconnected.".into(),
        DeviceBusy => "Another app is using the microphone.".into(),
        PermissionDenied => {
            "Pithpad isn't allowed to use the microphone. Allow it in your system's privacy settings."
                .into()
        }
        _ => format!("Couldn't use the microphone: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_are_averaged() {
        assert_eq!(mono(&[0.5f32, -0.5, 1.0, 0.0], 2), vec![0.0, 0.5]);
        assert_eq!(mono(&[i16::MIN, 0], 1), vec![-1.0, 0.0]);
    }

    #[test]
    fn events_look_the_way_the_page_reads_them() {
        let e = Event::Text {
            job: "main-1".into(),
            text: "Hello.".into(),
            open: None,
        };
        assert_eq!(
            serde_json::to_value(e).unwrap(),
            serde_json::json!({"kind": "text", "job": "main-1", "text": "Hello.", "open": null})
        );
    }

    /// Dictates from the default microphone for `PITHPAD_LISTEN` seconds:
    /// `PITHPAD_LISTEN=10 cargo test -p pithpad microphone -- --ignored --nocapture`
    /// Needs the model downloaded in the app.
    #[test]
    #[ignore = "needs a microphone and the model"]
    fn microphone() {
        let seconds = std::env::var("PITHPAD_LISTEN").map_or(10, |s| s.parse().unwrap());
        let models = std::env::var_os("PITHPAD_MODELS").map_or_else(
            || crate::settings::data_dir().unwrap().join("models"),
            PathBuf::from,
        );
        let (input, heard) = channel();
        let stop = input.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(seconds));
            let _ = stop.send(Input::Stop);
        });
        let print = |e: Event| println!("{e:?}");
        listen("test", input, &heard, &print, || {
            load(&models, 4).map(Arc::new)
        })
        .unwrap();
    }
}
