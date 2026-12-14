//! Pithpad's on-device models. Everything runs in-process on the CPU with
//! candle: no Python, no Ollama, no model server.
//!
//! Two models:
//! - a sentence embedder (all-MiniLM-L6-v2) that turns text into 384
//!   numbers, so notes can be compared by meaning;
//! - a small chat model (Qwen2.5-0.5B or 1.5B Instruct, 4-bit) that writes
//!   summaries, titles, tags and answers to questions.

pub mod ask;
mod chunking;
mod download;
mod embedder;
mod error;
mod generator;
mod qwen2;
pub mod tasks;

pub use download::{
    model_by_id, EmbedSpec, ModelFile, ModelKind, ModelSpec, E5_SMALL, LFM2_350M, MINILM,
    PLEIAS_RAG_350M, QWEN25_05B, QWEN25_15B, QWEN3_06B, SEARCH_MODELS, WRITING_MODELS,
};
pub use embedder::{Chunk, Embedder};
pub use error::{Error, Result};
pub use generator::{GenOptions, Generated, Generator};

/// Sets how many threads candle uses and returns the number. Order of
/// precedence: `RAYON_NUM_THREADS` if set, then `preferred`, then half the
/// logical CPUs (2 to 8). Call once at startup, before any other thread
/// exists.
///
/// Measured on a 14-core laptop (6 fast + 8 slow cores): Qwen2.5-0.5B made
/// 11 tokens/s with all 14 threads and 40 with 8, because every step waits
/// for the slowest thread. Generation is limited by memory speed, so more
/// than about 8 threads rarely helps.
pub fn configure_threads(preferred: Option<usize>) -> usize {
    if let Some(n) = std::env::var("RAYON_NUM_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return n;
    }
    let n = preferred.filter(|&n| n > 0).unwrap_or_else(default_threads);
    // SAFETY: called at startup before other threads are spawned.
    unsafe { std::env::set_var("RAYON_NUM_THREADS", n.to_string()) };
    n
}

/// Half the logical CPUs, from 2 to 8.
pub fn default_threads() -> usize {
    (cpu_count() / 2).clamp(2, 8)
}

/// Logical CPUs.
pub fn cpu_count() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

/// Gives freed memory back to the system. After a model is dropped, glibc
/// keeps most of its pages for reuse (about 300 MB for Qwen2.5-0.5B); this
/// returns them. Does nothing where that isn't needed.
pub fn release_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: malloc_trim only releases unused heap pages.
        unsafe {
            malloc_trim(0);
        }
    }
}
