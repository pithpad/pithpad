//! Development tool: how much memory the models take, and how much comes
//! back when they are dropped. Linux only (reads /proc/self/status).
//!
//! `cargo run --release -p pithpad-ai --example memory [writing-model-id]`
//!
//! Uses the models in `target/test-models` (the real-model tests download
//! them there).
use pithpad_ai::{model_by_id, Embedder, GenOptions, Generator, MINILM, QWEN25_05B};

fn rss_mb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .map_or(0, |kb| kb / 1024)
}

fn show(step: &str) {
    println!("{step:34} {:>5} MB", rss_mb());
}

fn main() {
    pithpad_ai::configure_threads(None);
    let spec = std::env::args()
        .nth(1)
        .and_then(|id| model_by_id(&id))
        .unwrap_or(QWEN25_05B);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-models");
    let files = |s: &pithpad_ai::ModelSpec| s.download(&dir, |_, _| true).expect("model files");

    show("start");
    let search = Embedder::load(&MINILM, &files(&MINILM)).unwrap();
    search.embed_query("warm up").unwrap();
    show("search model loaded");
    let mut writer = Generator::load(&spec, &files(&spec)).unwrap();
    show(&format!("{} loaded", spec.name));
    let opts = GenOptions {
        max_tokens: 40,
        ..Default::default()
    };
    writer
        .chat(
            "You write short summaries.",
            "Summarize: notes stay in one local file and sync must never block typing.",
            &opts,
            |_| true,
        )
        .unwrap();
    pithpad_ai::release_memory();
    show("after one summary");
    drop(writer);
    pithpad_ai::release_memory();
    show("writing model dropped");
    drop(search);
    pithpad_ai::release_memory();
    show("search model dropped");
}
