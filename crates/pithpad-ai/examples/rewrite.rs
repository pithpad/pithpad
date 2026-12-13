//! Development tool: tries wordings for "rewrite a selection" on sample
//! paragraphs. `cargo run --release -p pithpad-ai --example rewrite [model-id]`
use std::time::Instant;

use pithpad_ai::{model_by_id, GenOptions, Generator, QWEN25_05B};

const TEXTS: &[&str] = &[
    "We talked about how conflicts should work and agreed that for the first version the last write wins on each note, but when two edits clash both of the copies gets kept so nobody looses work, and we also said models should run inside the app using candle.",
    "i think the new laptop is to slow for the model, it take 9 second to write a summary and the fan is loud. maybe we should try the smaller model or less threads",
    "Tried both on the ThinkPad T480. Qwen 0.5B Q4 gave usable speed; SmolLM2-135M was faster but its summaries were vague. candle builds into the binary, llama.cpp needs a sidecar. Going with candle.",
    "Buy eggs and coffee, then pick up the parcel from the post office before 5, and call Mum about Saturday dinner at the Italian place.",
];

const VARIANTS: &[(&str, &str)] = &[
    ("shorter-a", "Rewrite the user's text so it is shorter. Keep every fact, name and number. Do not add anything. Reply with the rewritten text only."),
    ("shorter-b", "Make the user's text about half as long. Keep the names, numbers and decisions. Reply with the shorter text only."),
    ("shorter-c", "Rewrite the user's text in fewer words. Keep every name, number and decision, and keep the meaning exactly. Reply with the rewritten text only."),
    ("shorter-d", "Remove filler words and repetition from the user's text so it reads shorter. Keep its sentences, facts and meaning. Reply with the result only."),
    ("shorter-e", "Shorten the user's text. Keep all facts. Use plain, short sentences. Reply with the shortened text only."),
    ("grammar-a", "Fix the spelling, grammar and punctuation of the user's text. Keep the wording and meaning otherwise. Reply with the corrected text only."),
    ("grammar-b", "Correct the mistakes in the user's text. Change as few words as possible and keep its meaning. Reply with the corrected text only."),
    ("list-a", "Turn the user's text into a bulleted list. One point per line, each starting with \"- \". Keep every fact. Reply with the list only."),
    ("list-b", "Rewrite the user's text as a short Markdown list: one line per idea, each line starting with \"- \". Do not add anything. Reply with the list only."),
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
    if std::env::args().nth(2).as_deref() == Some("shipped") {
        for kind in [
            pithpad_ai::tasks::Rewrite::Grammar,
            pithpad_ai::tasks::Rewrite::List,
        ] {
            println!("\n=== {kind:?} (as shipped)");
            for text in TEXTS {
                let t = Instant::now();
                let (out, _) = pithpad_ai::tasks::rewrite(&mut g, kind, text, |_| true).unwrap();
                println!(
                    "[{:.1}s] {}",
                    t.elapsed().as_secs_f64(),
                    out.replace('\n', " ⏎ ")
                );
            }
        }
        return;
    }
    let only = std::env::args().nth(2);
    for (name, system) in VARIANTS {
        if only.as_deref().is_some_and(|o| !name.starts_with(o)) {
            continue;
        }
        println!("\n=== {name}");
        for text in TEXTS {
            let t = Instant::now();
            let opts = GenOptions {
                max_tokens: 200,
                ..Default::default()
            };
            let out = g.chat(system, text, &opts, |_| true).unwrap();
            println!(
                "[{:.1}s] {}",
                t.elapsed().as_secs_f64(),
                out.text.trim().replace('\n', " ⏎ ")
            );
        }
    }
}
