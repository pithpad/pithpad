//! Development tool: tries prompt variants on the writing model and prints
//! their answers and speed. `cargo run --release -p noteai-ai --example prompts`
use std::time::Instant;

use noteai_ai::{GenOptions, Generator, QWEN25_05B};

const NOTES: &[&str] = &[
    "Met with Sara and Imran to scope sync for the desktop app.\nNotes stay in one local SQLite file; sync is optional and must never block typing.\n\n## Decisions\n- Conflicts: last write wins per note for v1, and both copies are kept on a clash.\n- Imran benchmarks tokens per second on the old ThinkPad before Friday.",
    "Tried both on the ThinkPad T480. Qwen 0.5B Q4 gave usable speed; SmolLM2-135M was faster but its summaries were vague. candle builds into the binary, llama.cpp needs a sidecar. Going with candle.",
    "eggs, coffee, oat milk, bread",
];

fn main() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-models");
    let mut g = Generator::load(&QWEN25_05B.download(&dir, |_, _| {}).unwrap()).unwrap();
    let threads = candle_core::utils::get_num_threads();
    println!("threads {threads}");
    let variants: &[(&str, &str, &str)] = &[
        ("sum-c", "Summarize the note in one or two short sentences. Keep names and decisions. Do not add anything that is not in the note.", "{}"),
        ("title-b", "You write short titles for notes.", "Note:\n{}\n\nWrite a title of 2 to 5 words that says what this note is about:"),
        ("title-c", "You name notes. A good name says what the note is about, like \"Kitchen renovation budget\" or \"Call with the landlord\".", "{}\n\nName this note in 2 to 5 words."),
    ];
    for (name, sys, user) in variants {
        for n in NOTES {
            let t = Instant::now();
            let mut first = None;
            let out = g
                .chat(
                    sys,
                    &user.replace("{}", n),
                    &GenOptions {
                        max_tokens: 80,
                        temperature: None,
                        ..Default::default()
                    },
                    |_| {
                        first.get_or_insert(t.elapsed());
                        true
                    },
                )
                .unwrap();
            let total = t.elapsed();
            let first = first.unwrap_or(total);
            let gen_rate =
                (out.tokens.saturating_sub(1)) as f64 / (total - first).as_secs_f64().max(1e-3);
            println!(
                "[{name}] prompt {} tok, first {:.2}s, {:.1} tok/s :: {}",
                out.prompt_tokens,
                first.as_secs_f64(),
                gen_rate,
                out.text.replace('\n', " / ")
            );
        }
    }
}
