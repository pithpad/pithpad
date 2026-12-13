//! Development tool: runs "ask your notes" (answer + citations) on the
//! writing models and prints speed.
//! `cargo run --release -p pithpad-ai --example ask [model-id]`
use std::time::Instant;

use pithpad_ai::ask::{self, Source};
use pithpad_ai::{model_by_id, Embedder, Generator, MINILM, QWEN25_05B};

const SOURCES: &[(&str, &str)] = &[
    ("Offline sync kickoff", "Notes stay in one local SQLite file; sync is optional and must never block typing. … Conflicts: last write wins per note for v1, and both copies are kept on a clash. … Imran benchmarks tokens per second on the old ThinkPad before Friday."),
    ("candle vs llama.cpp notes", "Tried both on the ThinkPad T480. Qwen 0.5B Q4 gave usable speed; SmolLM2-135M was faster but its summaries were vague. candle builds into the binary, llama.cpp needs a sidecar. Going with candle."),
    ("Weekend groceries", "eggs, coffee, oat milk, bread"),
];
const QUESTIONS: &[&str] = &[
    "What did we decide about sync conflicts, and who is testing speed?",
    "Why did we pick candle?",
    "What is the wifi password?",
];
fn main() {
    let threads = pithpad_ai::configure_threads(None);
    let spec = std::env::args()
        .nth(1)
        .and_then(|id| model_by_id(&id))
        .unwrap_or(QWEN25_05B);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-models");
    let mut g = Generator::load(&spec, &spec.download(&dir, |_, _| true).unwrap()).unwrap();
    let e = Embedder::load(&MINILM, &MINILM.download(&dir, |_, _| true).unwrap()).unwrap();
    let cite_spec = MINILM.embed_spec().unwrap();
    println!("{} on {threads} threads", spec.name);
    let sources: Vec<Source> = SOURCES
        .iter()
        .map(|(title, text)| Source { title, text })
        .collect();
    let texts: Vec<&str> = SOURCES.iter().map(|s| s.1).collect();
    for q in QUESTIONS {
        let t = Instant::now();
        let (answer, gen) = ask::answer(&mut g, q, &sources, |_| true).unwrap();
        let cites = ask::cite(&e, &cite_spec, &answer, &texts).unwrap();
        println!(
            "{:.1}s total (prompt {} tok in {:.2}s, {:.0} tok/s after) :: {q}\n    {answer}\n    cites: {:?}",
            t.elapsed().as_secs_f64(),
            gen.prompt_tokens,
            gen.prompt_seconds,
            gen.tokens_per_second().unwrap_or(0.0),
            cites.iter().map(|c| c.source + 1).collect::<Vec<_>>()
        );
    }
}
