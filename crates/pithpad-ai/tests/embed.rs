//! Real-model tests. They download all-MiniLM-L6-v2 (~90 MB) once into
//! `target/test-models`, so they are ignored by default:
//!
//!     cargo test -p pithpad-ai -- --ignored

use std::path::PathBuf;
use std::sync::OnceLock;

use pithpad_ai::{Embedder, MINILM};

fn embedder() -> &'static Embedder {
    static E: OnceLock<Embedder> = OnceLock::new();
    E.get_or_init(|| {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-models");
        let files = MINILM.download(&dir, |_, _| true).expect("download model");
        Embedder::load(&MINILM, &files).expect("load model")
    })
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[test]
#[ignore]
fn vectors_are_unit_length_and_384_wide() {
    let v = embedder().embed_query("hello world").unwrap();
    assert_eq!(v.len(), 384);
    assert!((dot(&v, &v) - 1.0).abs() < 1e-4);
}

#[test]
#[ignore]
fn meaning_beats_shared_words() {
    let e = embedder();
    let q = e
        .embed_query("how fast is the model on an old laptop")
        .unwrap();
    let bench = e
        .embed_query("Benchmark tokens per second on the ThinkPad before Friday")
        .unwrap();
    let groceries = e.embed_query("eggs, coffee, oat milk and bread").unwrap();
    let (good, bad) = (dot(&q, &bench), dot(&q, &groceries));
    assert!(
        good > bad + 0.1,
        "benchmark {good:.3} vs groceries {bad:.3}"
    );
}

#[test]
#[ignore]
fn query_and_short_document_agree() {
    let e = embedder();
    let text = "Notes stay in one local SQLite file.";
    let doc = e.embed_document(text).unwrap();
    assert_eq!(doc.len(), 1);
    assert_eq!((doc[0].start, doc[0].end), (0, text.len()));
    let q = e.embed_query(text).unwrap();
    assert!(dot(&q, &doc[0].vector) > 0.999);
}

#[test]
#[ignore]
fn documents_get_a_whole_chunk_then_sentences() {
    let e = embedder();
    let text = (0..120)
        .map(|i| format!("Sentence number {i} is about syncing notes between laptops."))
        .collect::<Vec<_>>()
        .join(" ");
    let chunks = e.embed_document(&text).unwrap();
    assert_eq!(chunks[0].start, 0, "first chunk is the whole note");
    assert_eq!(chunks.len(), 1 + 64, "sentence chunks are capped");
    assert!(chunks.iter().all(|c| text.get(c.start..c.end).is_some()));
    assert!(e.embed_document("").unwrap().is_empty());
}

#[test]
#[ignore]
fn one_relevant_sentence_is_found_in_a_longer_note() {
    let e = embedder();
    let note = "Offline sync kickoff\n\nMet with Sara and Imran to scope sync for the desktop app.\n\
        Notes stay in one local SQLite file; sync is optional and must never block typing.\n\n\
        ## Decisions\n- Conflicts: last write wins per note for v1, and both copies are kept on a clash.\n\
        - Imran benchmarks tokens per second on the old ThinkPad before Friday.";
    let q = e.embed_query("how fast is it on my old laptop").unwrap();
    let best = e
        .embed_document(note)
        .unwrap()
        .into_iter()
        .max_by(|a, b| dot(&q, &a.vector).total_cmp(&dot(&q, &b.vector)))
        .unwrap();
    assert!(
        dot(&q, &best.vector) > 0.25,
        "best {:.3}",
        dot(&q, &best.vector)
    );
    assert!(
        note[best.start..best.end].contains("ThinkPad"),
        "best chunk: {}",
        &note[best.start..best.end]
    );
}

#[test]
#[ignore]
fn answers_cite_the_sentence_they_came_from() {
    use pithpad_ai::ask::cite;
    let e = embedder();
    let sources = [
        "Notes stay in one local SQLite file. … Conflicts: last write wins per note for v1, and both copies are kept on a clash.",
        "Tried both on the ThinkPad T480. candle builds into the binary, llama.cpp needs a sidecar.",
    ];
    let answer = "We decided that last write wins per note for v1. We chose candle because it builds into the binary. The moon is made of cheese.";
    let spec = pithpad_ai::MINILM.embed_spec().unwrap();
    let c = cite(e, &spec, answer, &sources).unwrap();
    let got: Vec<(&str, usize, &str)> = c
        .iter()
        .map(|c| {
            (
                &answer[c.answer.clone()],
                c.source,
                &sources[c.source][c.quote.clone()],
            )
        })
        .collect();
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[0].1, 0);
    assert!(got[0].2.starts_with("Conflicts"), "{got:?}");
    assert_eq!(got[1].1, 1);
    assert!(got[1].2.starts_with("candle builds"), "{got:?}");
    assert!(cite(e, &spec, "Your notes don't say.", &sources)
        .unwrap()
        .is_empty());
}
