//! Prints cosine similarity between a query and some texts, to tune thresholds.
//! cargo run --release -p noteai-ai --example similarity -- "query" "text 1" "text 2" ...
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (query, texts) = args.split_first().expect("usage: similarity QUERY TEXT...");
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-models");
    let files = noteai_ai::MINILM
        .download(&dir, |_, _| {})
        .expect("download");
    let e = noteai_ai::Embedder::load(&files).expect("load");
    let q = e.embed_query(query).expect("embed");
    for t in texts {
        let v = e.embed_query(t).expect("embed");
        let s: f32 = q.iter().zip(&v).map(|(a, b)| a * b).sum();
        println!("{s:.3}  {t}");
    }
}
