//! NoteAI's on-device models. Everything runs in-process on the CPU with
//! candle: no Python, no Ollama, no model server.
//!
//! Two models:
//! - a sentence embedder (all-MiniLM-L6-v2) that turns text into 384
//!   numbers, so notes can be compared by meaning;
//! - a small chat model (Qwen2.5-0.5B-Instruct, 4-bit) that writes
//!   summaries, titles and tags.

mod chunking;
mod download;
mod embedder;
mod error;
mod generator;
pub mod tasks;

pub use download::{ModelFile, ModelSpec, MINILM, QWEN25_05B};
pub use embedder::{Chunk, Embedder};
pub use error::{Error, Result};
pub use generator::{GenOptions, Generated, Generator};

/// Sets how many threads candle uses, unless `RAYON_NUM_THREADS` is already
/// set. Call once at startup, before any other thread exists.
///
/// Measured on a 14-core laptop (6 fast + 8 slow cores): Qwen2.5-0.5B made
/// 11 tokens/s with all 14 threads and 40 with 8, because every step waits
/// for the slowest thread. Generation is limited by memory speed, so more
/// than about 8 threads never helps.
pub fn configure_threads() -> usize {
    if let Some(n) = std::env::var("RAYON_NUM_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return n;
    }
    let cpus = std::thread::available_parallelism().map_or(4, |n| n.get());
    let n = (cpus / 2).clamp(2, 8);
    // SAFETY: called at startup before other threads are spawned.
    unsafe { std::env::set_var("RAYON_NUM_THREADS", n.to_string()) };
    n
}
