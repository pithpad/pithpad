//! Development tool: dictates recordings (raw 32-bit float, mono) the way a
//! microphone would and prints the words. The word error rate in
//! `download.rs` comes from this on Google's FLEURS English test clips.
//! `cargo run --release -p pithpad-ai --example dictate -- <rate> <file.f32>...`
use pithpad_ai::{Recognizer, Resampler, SPEECH_EN};

fn main() {
    let mut args = std::env::args().skip(1);
    let rate: u32 = args.next().and_then(|r| r.parse().ok()).expect("a rate");
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-models");
    let files = SPEECH_EN.download(&dir, |_, _| true).unwrap();
    let recognizer = Recognizer::load(&SPEECH_EN, &files, 4).unwrap();
    for path in args {
        let samples: Vec<f32> = std::fs::read(&path)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let mut resampler = Resampler::new(rate);
        let mut dictation = recognizer.dictation().unwrap();
        let mut text: Vec<String> = samples
            .chunks(rate as usize / 10)
            .map(|c| dictation.push(&resampler.push(c)).text)
            .collect();
        text.push(dictation.finish());
        text.retain(|t| !t.is_empty());
        println!("{path}\t{}", text.join(" "));
    }
}
