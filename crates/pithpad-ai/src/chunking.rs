//! Splits a document's tokens into sentence-sized chunks.
//!
//! Measured with MiniLM: a query matching one sentence of a short meeting
//! note scored 0.32 against that sentence, 0.13 against its paragraph and
//! 0.09 against the whole note. So besides one chunk for the whole note,
//! every sentence gets its own chunk. Fragments too short to mean much on
//! their own (a heading, "Decisions:") are merged into the next sentence.

use std::ops::Range;

/// Sentences shorter than this many word pieces join the next one.
const MIN_TOKENS: usize = 10;
/// Longer sentences are cut into windows of this size…
const MAX_TOKENS: usize = 64;
/// …starting this far apart, so the windows overlap.
const LONG_STRIDE: usize = 48;

/// Byte positions at or just before where a new sentence starts: right after
/// a line break, or on the whitespace after `.`, `!` or `?`. Tokens never
/// start on whitespace, so "the first token at or after a boundary" is the
/// first token of the new sentence.
pub(crate) fn sentence_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        let ends = match c {
            '\n' => true,
            '.' | '!' | '?' => chars.peek().is_some_and(|(_, n)| n.is_whitespace()),
            _ => false,
        };
        if ends {
            if let Some(&(i, _)) = chars.peek() {
                starts.push(i);
            }
        }
    }
    starts
}

/// Token-index ranges, one per chunk, given each token's byte offsets.
pub(crate) fn sentence_chunks(
    text: &str,
    offsets: &[(usize, usize)],
    max_chunks: usize,
) -> Vec<Range<usize>> {
    // 1. Group tokens into sentences.
    let starts = sentence_starts(text);
    let mut sentences = Vec::new();
    let (mut seg, mut b) = (0, 0);
    for (i, &(tok_start, _)) in offsets.iter().enumerate() {
        let mut crossed = false;
        while b < starts.len() && starts[b] <= tok_start {
            b += 1;
            crossed = true;
        }
        if crossed && i > seg {
            sentences.push(seg..i);
            seg = i;
        }
    }
    if seg < offsets.len() {
        sentences.push(seg..offsets.len());
    }

    // 2. Merge fragments forward; the last fragment joins the one before.
    let mut merged: Vec<Range<usize>> = Vec::new();
    let mut pending: Option<Range<usize>> = None;
    for s in sentences {
        let cur = match pending.take() {
            Some(p) => p.start..s.end,
            None => s,
        };
        if cur.len() < MIN_TOKENS {
            pending = Some(cur);
        } else {
            merged.push(cur);
        }
    }
    if let Some(p) = pending {
        match merged.last_mut() {
            Some(last) => last.end = p.end,
            None => merged.push(p),
        }
    }

    // 3. Cut long sentences into overlapping windows.
    let mut out = Vec::new();
    for s in merged {
        if s.len() <= MAX_TOKENS {
            out.push(s);
            continue;
        }
        let mut start = s.start;
        loop {
            let end = (start + MAX_TOKENS).min(s.end);
            out.push(start..end);
            if end == s.end {
                break;
            }
            start += LONG_STRIDE;
        }
    }
    out.truncate(max_chunks);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whitespace "tokenizer" for tests: one token per word, with offsets.
    fn words(text: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut start = None;
        for (i, c) in text
            .char_indices()
            .chain(std::iter::once((text.len(), ' ')))
        {
            match (c.is_whitespace(), start) {
                (false, None) => start = Some(i),
                (true, Some(s)) => {
                    out.push((s, i));
                    start = None;
                }
                _ => {}
            }
        }
        out
    }

    fn texts(text: &str, max: usize) -> Vec<String> {
        let offs = words(text);
        sentence_chunks(text, &offs, max)
            .into_iter()
            .map(|r| text[offs[r.start].0..offs[r.end - 1].1].to_string())
            .collect()
    }

    #[test]
    fn finds_sentence_starts() {
        assert_eq!(sentence_starts("A b. C d!\nE. f.g"), vec![4, 9, 10, 12]);
        assert!(sentence_starts("no end").is_empty());
    }

    #[test]
    fn one_chunk_per_sentence_with_headings_merged() {
        let text = "## Decisions\n\
            Conflicts mean the last write wins per note for v1 and both copies stay kept.\n\
            Imran benchmarks tokens per second on the old ThinkPad before Friday this week.";
        assert_eq!(
            texts(text, 10),
            vec![
                "## Decisions\nConflicts mean the last write wins per note for v1 and both copies stay kept.",
                "Imran benchmarks tokens per second on the old ThinkPad before Friday this week.",
            ]
        );
    }

    #[test]
    fn trailing_fragment_joins_previous() {
        let text =
            "This first sentence is comfortably long enough to stand on its own here. Bye now.";
        assert_eq!(texts(text, 10), vec![text]);
    }

    #[test]
    fn long_sentences_become_overlapping_windows() {
        let text = (0..150)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let offs = words(&text);
        let chunks = sentence_chunks(&text, &offs, 10);
        assert_eq!(chunks, vec![0..64, 48..112, 96..150]);
    }

    #[test]
    fn respects_the_cap_and_empty_input() {
        let text = "Short one here that is long enough to count. ".repeat(20);
        assert_eq!(sentence_chunks(&text, &words(&text), 5).len(), 5);
        assert!(sentence_chunks("", &[], 5).is_empty());
    }
}
