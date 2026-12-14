//! "Ask your notes": the writing model answers a question from a few
//! notes, then each sentence of the answer is matched to the source
//! sentence it came from.
//!
//! A 0.5B model cannot be trusted to write its own citations: asked to, it
//! copied the notes back or dropped the numbers (examples/ask.rs). So the
//! answer is written plainly, and citations are found afterwards by meaning
//! with the search model. A citation therefore always points at a sentence
//! that really says much the same thing.

use std::ops::Range;

use crate::chunking::sentence_starts;
use crate::download::EmbedSpec;
use crate::embedder::Embedder;
use crate::error::Result;
use crate::generator::{GenOptions, Generated, Generator};
use crate::tasks::clean_summary;

/// What the model says when the notes don't hold the answer.
pub const NO_ANSWER: &str = "Your notes don't say.";

/// One note given to the model.
pub struct Source<'a> {
    pub title: &'a str,
    /// The passages of the note that matched the question.
    pub text: &'a str,
}

/// Answers `question` from `sources`, streaming text to `on_text`
/// (returning `false` stops). The answer is cleaned like a summary.
pub fn answer(
    generator: &mut Generator,
    question: &str,
    sources: &[Source<'_>],
    on_text: impl FnMut(&str) -> bool,
) -> Result<(String, Generated)> {
    if generator.is_pleias_rag() {
        return answer_pleias(generator, question, sources, on_text);
    }
    // Chosen by trying variants on real notes (examples/ask.rs).
    let system = "Answer the user's question from their notes below. Quote the facts closely \
                  and include who does what. Two or three sentences at most. If the notes don't \
                  answer it, say: Your notes don't say.";
    let mut user = String::from("Notes:\n\n");
    for (i, s) in sources.iter().enumerate() {
        user.push_str(&format!(
            "[{}] {}\n{}\n\n",
            i + 1,
            s.title.trim(),
            s.text.trim()
        ));
    }
    user.push_str(&format!("Question: {}", question.trim()));
    let opts = GenOptions {
        max_tokens: 160,
        ..Default::default()
    };
    let generated = generator.chat(system, &user, &opts, on_text)?;
    Ok((clean_summary(&generated.text), generated))
}

/// Pleias-RAG's own format (as in its library, Pleias-RAG-Library): the
/// query and numbered sources between its tags. It reasons before
/// answering, so it needs far more tokens than a chat model; only the
/// answer comes back, without its `<ref>` tags.
fn answer_pleias(
    generator: &mut Generator,
    question: &str,
    sources: &[Source<'_>],
    on_text: impl FnMut(&str) -> bool,
) -> Result<(String, Generated)> {
    let mut prompt = format!("<|query_start|>{}<|query_end|>\n", question.trim());
    for (i, s) in sources.iter().enumerate() {
        prompt.push_str(&format!(
            "<|source_start|><|source_id|>{} {}\n{}<|source_end|>\n",
            i + 1,
            s.title.trim(),
            s.text.trim()
        ));
    }
    prompt.push_str("<|language_start|>\n");
    let opts = GenOptions {
        max_tokens: 1024,
        repeat_penalty: 1.0,
        ..Default::default()
    };
    let generated = generator.complete(&prompt, &opts, on_text)?;
    Ok((clean_summary(&strip_refs(&generated.text)), generated))
}

/// Drops `<ref name="…">quoted text</ref>` citations from an answer.
fn strip_refs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<ref") {
        out.push_str(&rest[..start]);
        match rest[start..].find("</ref>") {
            Some(end) => rest = &rest[start + end + "</ref>".len()..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" .", ".")
        .replace(" ,", ",")
}

/// A sentence of the answer and the source sentence it rests on.
#[derive(Debug, Clone, PartialEq)]
pub struct Citation {
    /// Byte range of the sentence in the answer.
    pub answer: Range<usize>,
    /// Index into the sources.
    pub source: usize,
    /// Byte range of the cited sentence in that source's text.
    pub quote: Range<usize>,
    pub similarity: f32,
}

/// Matches each answer sentence to its closest source sentence, under the
/// model's rule (see [`crate::EmbedSpec::cite_similarity`]).
pub fn cite(
    embedder: &Embedder,
    spec: &EmbedSpec,
    answer: &str,
    sources: &[&str],
) -> Result<Vec<Citation>> {
    if answer.trim() == NO_ANSWER {
        return Ok(Vec::new());
    }
    let mut pool: Vec<(usize, Range<usize>, Vec<f32>)> = Vec::new();
    for (i, text) in sources.iter().enumerate() {
        for r in sentences(text) {
            if let Some(c) = embedder
                .embed_document(&text[r.clone()])?
                .into_iter()
                .next()
            {
                pool.push((i, r, c.vector));
            }
        }
    }
    let mut out = Vec::new();
    for r in sentences(answer) {
        let Some(a) = embedder
            .embed_document(&answer[r.clone()])?
            .into_iter()
            .next()
        else {
            continue;
        };
        let mine = content_words(&answer[r.clone()]);
        let best = pool
            .iter()
            .map(|(i, q, v)| (dot(&a.vector, v), *i, q))
            .filter(|(sim, i, q)| {
                *sim >= spec.cite_floor
                    && (*sim >= spec.cite_similarity
                        || shared(&mine, &content_words(&sources[*i][(*q).clone()])) >= 2)
            })
            .max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((similarity, source, quote)) = best {
            out.push(Citation {
                answer: r,
                source,
                quote: quote.clone(),
                similarity,
            });
        }
    }
    Ok(out)
}

/// Sentence ranges of `text`, trimmed of spaces and the " … " that joins
/// passages; empty pieces dropped.
pub fn sentences(text: &str) -> Vec<Range<usize>> {
    let mut bounds = vec![0];
    bounds.extend(sentence_starts(text));
    bounds.push(text.len());
    bounds
        .windows(2)
        .filter_map(|w| {
            let piece = &text[w[0]..w[1]];
            let lead = piece.len()
                - piece
                    .trim_start_matches(|c: char| c.is_whitespace() || c == '…')
                    .len();
            let trail = piece.len()
                - piece
                    .trim_end_matches(|c: char| c.is_whitespace() || c == '…')
                    .len();
            let r = w[0] + lead..w[1] - trail;
            (r.start < r.end && text[r.clone()].chars().any(char::is_alphanumeric)).then_some(r)
        })
        .collect()
}

/// Lowercase words of three letters or more, minus common filler words.
fn content_words(text: &str) -> Vec<String> {
    const STOP: &[&str] = &[
        "the", "and", "for", "are", "was", "were", "with", "that", "this", "our", "but", "not",
        "you", "your", "they", "their", "from", "into", "has", "have", "had", "its", "it's", "per",
        "because", "which", "will", "would", "about", "also", "then", "than", "there", "what",
        "who", "when", "both", "all", "any", "can", "did", "decided", "chose", "notes",
    ];
    let mut words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() >= 3 && !STOP.contains(&w.as_str()))
        .collect();
    words.sort();
    words.dedup();
    words
}

fn shared(a: &[String], b: &[String]) -> usize {
    a.iter().filter(|w| b.contains(w)).count()
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pleias_refs_are_dropped() {
        assert_eq!(
            strip_refs("Imran runs it <ref name=\"1\">Imran benchmarks tokens</ref>. Before Friday<ref name=\"1\">x</ref>."),
            "Imran runs it. Before Friday."
        );
        assert_eq!(strip_refs("Open <ref name=\"2\">never closed"), "Open");
    }

    #[test]
    fn splits_sentences_and_passage_joins() {
        let t = "Sync is optional. … Last write wins.\nImran tests speed! ok";
        let got: Vec<&str> = sentences(t).into_iter().map(|r| &t[r]).collect();
        assert_eq!(
            got,
            vec![
                "Sync is optional.",
                "Last write wins.",
                "Imran tests speed!",
                "ok"
            ]
        );
        assert!(sentences(" … ").is_empty());
    }

    #[test]
    fn content_words_skip_filler() {
        assert_eq!(
            content_words("We chose candle because it builds into the binary."),
            vec!["binary", "builds", "candle", "it"]
                .into_iter()
                .filter(|w| w.len() >= 3)
                .map(String::from)
                .collect::<Vec<_>>()
        );
        let a = content_words("Qwen gave usable speed on the T480.");
        assert_eq!(
            shared(&a, &content_words("Tried both on the ThinkPad T480.")),
            1
        );
    }
}
