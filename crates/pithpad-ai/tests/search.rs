//! End to end: the real model indexing a real store. Downloads the model once
//! (see tests/embed.rs), so it is ignored by default:
//!
//!     cargo test --release -p pithpad-ai -- --ignored

use std::path::PathBuf;

use pithpad_ai::{Embedder, MINILM};
use pithpad_core::{ChunkVector, MatchKind, SearchMode, Store};

fn embedder() -> Embedder {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-models");
    Embedder::load(&MINILM, &MINILM.download(&dir, |_, _| true).unwrap()).unwrap()
}

fn vault(e: &Embedder) -> Store {
    let mut s = Store::open_in_memory().unwrap();
    for (title, body) in [
        (
            "Offline sync kickoff",
            "Notes stay in one local SQLite file. Conflicts: last write wins per note for v1.",
        ),
        (
            "candle vs llama.cpp",
            "Imran benchmarks tokens per second on the old ThinkPad before Friday.",
        ),
        ("Weekend groceries", "eggs, coffee, oat milk, bread"),
        (
            "Mum's birthday",
            "Dinner on Saturday at 7, book the Italian place.",
        ),
    ] {
        s.create_note(title, body, &[]).unwrap();
    }
    loop {
        let jobs = s.next_to_embed(MINILM.id, 8).unwrap();
        if jobs.is_empty() {
            break;
        }
        for job in jobs {
            let chunks: Vec<ChunkVector> = e
                .embed_document(&job.text)
                .unwrap()
                .into_iter()
                .map(|c| ChunkVector {
                    start: c.start,
                    end: c.end,
                    vector: c.vector,
                })
                .collect();
            assert!(s.save_embedding(MINILM.id, &job, &chunks).unwrap());
        }
    }
    s
}

#[test]
#[ignore]
fn laptop_speed_finds_the_thinkpad_benchmark() {
    let e = embedder();
    let s = vault(&e);
    let q = "how fast is the model on an old laptop";
    // No note shares these words in a useful way…
    let words = s
        .hybrid_search(q, None, MINILM.id, SearchMode::Words, None, 10)
        .unwrap();
    assert!(words.iter().all(|h| h.note.title != "candle vs llama.cpp"));
    // …but by meaning it is the top hit, and nothing unrelated sneaks in.
    let v = e.embed_query(q).unwrap();
    let hits = s
        .hybrid_search(q, Some(&v), MINILM.id, SearchMode::Hybrid, None, 10)
        .unwrap();
    let titles: Vec<_> = hits.iter().map(|h| h.note.title.as_str()).collect();
    assert_eq!(
        titles.first(),
        Some(&"candle vs llama.cpp"),
        "got {titles:?}"
    );
    assert_eq!(hits[0].matched_by, MatchKind::Meaning);
    assert!(!titles.contains(&"Weekend groceries"), "got {titles:?}");
    assert!(!titles.contains(&"Mum's birthday"), "got {titles:?}");
}

#[test]
#[ignore]
fn related_notes_make_sense() {
    let e = embedder();
    let mut s = vault(&e);
    s.create_note(
        "Sync design sketch",
        "How two laptops merge edits to the same SQLite notes file.",
        &[],
    )
    .unwrap();
    let job = s.next_to_embed(MINILM.id, 1).unwrap().remove(0);
    let chunks: Vec<ChunkVector> = e
        .embed_document(&job.text)
        .unwrap()
        .into_iter()
        .map(|c| ChunkVector {
            start: c.start,
            end: c.end,
            vector: c.vector,
        })
        .collect();
    s.save_embedding(MINILM.id, &job, &chunks).unwrap();
    let related = s.related_notes(MINILM.id, job.id, 3).unwrap();
    assert_eq!(
        related.first().map(|r| r.note.title.as_str()),
        Some("Offline sync kickoff"),
        "got {related:?}"
    );
}
