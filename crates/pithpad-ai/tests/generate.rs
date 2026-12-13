//! Tests with the real Qwen2.5-0.5B model (about 500 MB, downloaded once
//! into target/test-models). Run with:
//!     cargo test --release -p pithpad-ai --test generate -- --ignored --nocapture

use std::path::PathBuf;
use std::time::Instant;

use pithpad_ai::tasks::{self, NoteInput, Task};
use pithpad_ai::{GenOptions, Generator, QWEN25_05B};

fn generator() -> Generator {
    pithpad_ai::configure_threads(None);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-models");
    let files = QWEN25_05B.download(&dir, |_, _| true).expect("download");
    Generator::load(&QWEN25_05B, &files).expect("load")
}

const SYNC: &str = "Met with Sara and Imran to scope sync for the desktop app.\n\
Notes stay in one local SQLite file; sync is optional and must never block typing.\n\n\
## Decisions\n- Conflicts: last write wins per note for v1, and both copies are kept on a clash.\n\
- Imran benchmarks tokens per second on the old ThinkPad before Friday.";

fn note<'a>(body: &'a str, tags: &'a [String], vault: &'a [String]) -> NoteInput<'a> {
    NoteInput {
        title: "",
        body,
        tags,
        vault_tags: vault,
    }
}

#[test]
#[ignore]
fn summary_streams_and_mentions_the_facts() {
    let mut g = generator();
    let mut streamed = String::new();
    let t = Instant::now();
    let out = tasks::run(&mut g, Task::Summary, &note(SYNC, &[], &[]), |p| {
        streamed.push_str(p);
        true
    })
    .unwrap();
    let secs = t.elapsed().as_secs_f64();
    println!(
        "summary ({} tokens, {:.1} tok/s): {}",
        out.generated.tokens,
        out.generated.tokens as f64 / secs,
        out.text
    );
    assert_eq!(streamed.trim(), out.generated.text.trim());
    let lower = out.text.to_lowercase();
    assert!(lower.contains("sync"), "{}", out.text);
    assert!(!out.text.is_empty() && out.text.len() < 600);
}

#[test]
#[ignore]
fn title_is_short_and_on_topic() {
    let mut g = generator();
    let out = tasks::run(&mut g, Task::Title, &note(SYNC, &[], &[]), |_| true).unwrap();
    println!("title: {:?}", out.text);
    let words = out.text.split_whitespace().count();
    assert!((1..=8).contains(&words), "{:?}", out.text);
    assert!(out.text.to_lowercase().contains("sync"), "{:?}", out.text);
}

#[test]
#[ignore]
fn tags_are_clean_and_new() {
    let mut g = generator();
    let own = vec!["meeting".to_string()];
    let vault = vec![
        "meeting".into(),
        "rust".into(),
        "ideas".into(),
        "food".into(),
    ];
    let out = tasks::run(&mut g, Task::Tags, &note(SYNC, &own, &vault), |_| true).unwrap();
    println!("tags: {:?} (raw {:?})", out.tags, out.generated.text);
    assert!(!out.tags.is_empty() && out.tags.len() <= 3);
    assert!(!out.tags.contains(&"meeting".to_string()));
    assert!(out
        .tags
        .iter()
        .all(|t| t.chars().all(|c| c.is_alphanumeric() || c == '-')));
}

#[test]
#[ignore]
fn stopping_ends_generation_early() {
    let mut g = generator();
    let mut pieces = 0;
    let out = g
        .chat(
            "You are helpful.",
            "Count from 1 to 100, separated by commas.",
            &GenOptions {
                max_tokens: 300,
                ..Default::default()
            },
            |_| {
                pieces += 1;
                pieces < 5
            },
        )
        .unwrap();
    assert!(out.stopped);
    assert!(out.tokens <= 8, "kept going for {} tokens", out.tokens);
}
