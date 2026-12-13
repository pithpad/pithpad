//! Development tool: tries prompt variants on the writing model and prints
//! their answers and speed. `cargo run --release -p pithpad-ai --example prompts`
use std::time::Instant;

use pithpad_ai::tasks::{self, NoteInput, Task};
use pithpad_ai::{model_by_id, GenOptions, Generator, QWEN25_05B};

const NOTES: &[&str] = &[
    "Met with Sara and Imran to scope sync for the desktop app.\nNotes stay in one local SQLite file; sync is optional and must never block typing.\n\n## Decisions\n- Conflicts: last write wins per note for v1, and both copies are kept on a clash.\n- Imran benchmarks tokens per second on the old ThinkPad before Friday.",
    "Tried both on the ThinkPad T480. Qwen 0.5B Q4 gave usable speed; SmolLM2-135M was faster but its summaries were vague. candle builds into the binary, llama.cpp needs a sidecar. Going with candle.",
    "eggs, coffee, oat milk, bread",
];

fn main() {
    let threads = pithpad_ai::configure_threads(None);
    let spec = std::env::args()
        .nth(1)
        .and_then(|id| model_by_id(&id))
        .unwrap_or(QWEN25_05B);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-models");
    let mut g = Generator::load(&spec, &spec.download(&dir, |_, _| true).unwrap()).unwrap();
    println!("{} on {threads} threads", spec.name);
    let _ = GenOptions::default();
    for task in [Task::Summary, Task::Title, Task::Tags] {
        for n in NOTES {
            let t = Instant::now();
            let input = NoteInput {
                title: "",
                body: n,
                tags: &[],
                vault_tags: &[],
            };
            let out = tasks::run(&mut g, task, &input, |_| true).unwrap();
            println!(
                "[{task:?}] {:.1}s :: {}",
                t.elapsed().as_secs_f64(),
                out.text.replace('\n', " / ")
            );
        }
    }
}
