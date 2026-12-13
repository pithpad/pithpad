//! Development tool: measures how an embedding model scores related and
//! unrelated pairs, to set its cut-offs.
//! `cargo run --release -p pithpad-ai --example similarity [model-id]`
use pithpad_ai::{model_by_id, Embedder, MINILM};

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn main() {
    let spec = std::env::args()
        .nth(1)
        .and_then(|id| model_by_id(&id))
        .unwrap_or(MINILM);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-models");
    let e =
        Embedder::load(&spec, &spec.download(&dir, |_, _| true).expect("download")).expect("load");
    println!("{}", spec.name);
    // (query, passage, related?)
    let search = [
        (
            "how fast is it on my old laptop",
            "Imran benchmarks tokens per second on the old ThinkPad before Friday.",
            true,
        ),
        (
            "how fast is it on my old laptop",
            "Tried both on the ThinkPad T480. Qwen 0.5B Q4 gave usable speed.",
            true,
        ),
        (
            "sync conflicts",
            "Conflicts: last write wins per note for v1, and both copies are kept on a clash.",
            true,
        ),
        (
            "what to buy at the shop",
            "eggs, coffee, oat milk, bread",
            true,
        ),
        (
            "wie schnell ist mein alter Laptop",
            "Imran benchmarks tokens per second on the old ThinkPad before Friday.",
            true,
        ),
        (
            "how fast is it on my old laptop",
            "eggs, coffee, oat milk, bread",
            false,
        ),
        (
            "how fast is it on my old laptop",
            "Dinner on Saturday at 7, book the Italian place.",
            false,
        ),
        (
            "sync conflicts",
            "Dinner on Saturday at 7, book the Italian place.",
            false,
        ),
        (
            "what to buy at the shop",
            "Conflicts: last write wins per note for v1, and both copies are kept on a clash.",
            false,
        ),
        (
            "birthday plans",
            "Notes stay in one local SQLite file; sync is optional and must never block typing.",
            false,
        ),
    ];
    for (q, p, rel) in search {
        let s = dot(
            &e.embed_query(q).unwrap(),
            &e.embed_document(p).unwrap()[0].vector,
        );
        println!(
            "  search {} {s:.3}  {q} | {p}",
            if rel { "REL" } else { "   " }
        );
    }
    // Answer sentence vs. source sentence (both as passages).
    let cite = [
        (
            "We chose candle because it builds into the binary.",
            "candle builds into the binary, llama.cpp needs a sidecar.",
            true,
        ),
        (
            "Imran tests speed.",
            "Imran benchmarks tokens per second on the old ThinkPad before Friday.",
            true,
        ),
        (
            "Qwen gave usable speed on the T480.",
            "Tried both on the ThinkPad T480.",
            false,
        ),
        (
            "Sync is optional.",
            "Conflicts: last write wins per note for v1, and both copies are kept on a clash.",
            false,
        ),
        (
            "We decided that last write wins per note for v1, and both copies are kept on a clash.",
            "Conflicts: last write wins per note for v1, and both copies are kept on a clash.",
            true,
        ),
        (
            "We chose candle because it builds into the binary and llama.cpp needs a sidecar.",
            "candle builds into the binary, llama.cpp needs a sidecar.",
            true,
        ),
        (
            "Imran is testing speed on the ThinkPad.",
            "Imran benchmarks tokens per second on the old ThinkPad before Friday.",
            true,
        ),
        (
            "We chose candle because it builds into the binary and llama.cpp needs a sidecar.",
            "Conflicts: last write wins per note for v1, and both copies are kept on a clash.",
            false,
        ),
        (
            "We decided that last write wins per note for v1.",
            "Tried both on the ThinkPad T480.",
            false,
        ),
        (
            "Your notes don't say.",
            "Notes stay in one local SQLite file; sync is optional and must never block typing.",
            false,
        ),
    ];
    for (a, b, rel) in cite {
        let s = dot(
            &e.embed_document(a).unwrap()[0].vector,
            &e.embed_document(b).unwrap()[0].vector,
        );
        println!(
            "  cite   {} {s:.3}  {a} | {b}",
            if rel { "REL" } else { "   " }
        );
    }
    // Whole note vs. whole note, as "close in meaning" compares them.
    let notes = [
        ("sync", "Offline sync kickoff. Met with Sara and Imran to scope sync for the desktop app. Notes stay in one local SQLite file; sync is optional and must never block typing. Conflicts: last write wins per note for v1."),
        ("sketch", "Sync design sketch. How two computers merge edits to the same notes file without a server."),
        ("bench", "candle vs llama.cpp notes. Tried both on the ThinkPad T480. Qwen 0.5B Q4 gave usable speed; candle builds into the binary."),
        ("laptop", "Laptop upgrade ideas. More RAM matters more than a GPU for the note app. 16 GB is plenty."),
        ("groceries", "Weekend groceries. eggs, coffee, oat milk, bread"),
        ("birthday", "Mum's birthday. Dinner on Saturday at 7, book the Italian place."),
    ];
    let v: Vec<Vec<f32>> = notes
        .iter()
        .map(|(_, t)| e.embed_document(t).unwrap()[0].vector.clone())
        .collect();
    for i in 0..notes.len() {
        for j in i + 1..notes.len() {
            println!(
                "  note   {:.3}  {} ~ {}",
                dot(&v[i], &v[j]),
                notes[i].0,
                notes[j].0
            );
        }
    }
}
