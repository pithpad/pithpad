//! Quick capture: a thought typed into the small capture window becomes a
//! note. The first line is the title, the rest is the body, and `#tags`
//! written anywhere become the note's tags.

use crate::tags;

/// A captured thought, split into the parts of a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
}

/// The longest title taken from the first line. A longer first line stays
/// in the body whole and the title is left empty, so nothing is cut.
const MAX_TITLE: usize = 120;

/// Splits captured text into a title, a body and tags. `#tag` words are
/// taken out of the text; a line left empty by that goes too. Code fences
/// and `code spans` are left alone, and `# Heading` (a space after the
/// hash) is a heading, not a tag.
pub fn split_capture(text: &str) -> Capture {
    let mut found = Vec::new();
    let mut lines = Vec::new();
    let mut fence: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(open) = &fence {
            if trimmed.starts_with(open.as_str()) {
                fence = None;
            }
            lines.push(line.to_string());
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = Some(trimmed[..3].to_string());
            lines.push(line.to_string());
            continue;
        }
        let kept = take_tags(line, &mut found);
        if kept.trim().is_empty() && !line.trim().is_empty() {
            continue; // the line held only tags
        }
        lines.push(kept);
    }

    // Leading blank lines go; the first line with text is the title.
    while lines.first().is_some_and(|l| l.trim().is_empty()) {
        lines.remove(0);
    }
    let mut title = String::new();
    if let Some(first) = lines.first() {
        let heading = first.trim().trim_start_matches('#').trim();
        if !heading.is_empty() && heading.chars().count() <= MAX_TITLE {
            title = heading.to_string();
            lines.remove(0);
        }
    }
    while lines.first().is_some_and(|l| l.trim().is_empty()) {
        lines.remove(0);
    }
    let body = lines.join("\n").trim_end().to_string();
    Capture {
        title,
        body,
        tags: tags::normalize_all(found),
    }
}

/// Removes `#tag` words from one line, outside code spans, and collects
/// them. Spacing around a removed tag is tidied.
fn take_tags(line: &str, found: &mut Vec<String>) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String, found: &mut Vec<String>, in_code: bool| {
        if !in_code && is_tag(word) {
            found.push(word.clone());
            // Drop the space before it too, unless it starts the line.
            if out.ends_with(' ') {
                out.pop();
            }
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for c in line.chars() {
        if c == '`' {
            flush(&mut word, &mut out, found, in_code);
            in_code = !in_code;
            out.push(c);
        } else if c.is_whitespace() {
            flush(&mut word, &mut out, found, in_code);
            out.push(c);
        } else {
            word.push(c);
        }
    }
    flush(&mut word, &mut out, found, in_code);
    // A tag at the start of a line leaves a space behind it.
    let lead = line.len() - line.trim_start().len();
    let rest = out[lead.min(out.len())..].trim_start();
    format!("{}{}", &line[..lead], rest).trim_end().to_string()
}

/// `#word`: a hash, then a letter, then letters, digits, `-`, `_` or `/`.
/// Trailing sentence punctuation is not allowed, so `#1` or `#!` stay text.
fn is_tag(word: &str) -> bool {
    let Some(rest) = word.strip_prefix('#') else {
        return false;
    };
    let mut chars = rest.chars();
    chars.next().is_some_and(char::is_alphabetic)
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap(title: &str, body: &str, tags: &[&str]) -> Capture {
        Capture {
            title: title.into(),
            body: body.into(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
        }
    }

    #[test]
    fn first_line_is_the_title() {
        assert_eq!(
            split_capture("Call the bank\nabout the card\nand the loan"),
            cap("Call the bank", "about the card\nand the loan", &[])
        );
        assert_eq!(
            split_capture("  just one line  "),
            cap("just one line", "", &[])
        );
        assert_eq!(
            split_capture("\n\n# Plan\n\nstep one"),
            cap("Plan", "step one", &[])
        );
    }

    #[test]
    fn tags_come_out_of_the_text() {
        assert_eq!(
            split_capture("Ask Sara about the budget #work\ncheck the invoice #Finance #work"),
            cap(
                "Ask Sara about the budget",
                "check the invoice",
                &["work", "finance"]
            )
        );
        assert_eq!(
            split_capture("#idea a faster search\n#later"),
            cap("a faster search", "", &["idea", "later"])
        );
    }

    #[test]
    fn things_that_look_like_tags_but_are_not() {
        let c = split_capture("Issue #12 and C# notes\n`#define` stays\n```\n#include <x>\n```");
        assert!(c.tags.is_empty(), "{:?}", c.tags);
        assert_eq!(c.title, "Issue #12 and C# notes");
        assert_eq!(c.body, "`#define` stays\n```\n#include <x>\n```");
    }

    #[test]
    fn a_long_first_line_stays_whole_in_the_body() {
        let long = "word ".repeat(40);
        let c = split_capture(&long);
        assert_eq!(c.title, "");
        assert_eq!(c.body, long.trim_end());
    }

    #[test]
    fn empty_text_is_empty() {
        assert_eq!(split_capture(""), cap("", "", &[]));
        assert_eq!(split_capture("  \n #tag \n"), cap("", "", &["tag"]));
    }
}
