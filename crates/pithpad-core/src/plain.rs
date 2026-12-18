//! Markdown to plain text for previews and snippets. The editor shows notes
//! formatted, so lists of notes shouldn't show `**`, `[ ]` or link syntax.
//! This is for display only; stored notes and the search index keep the
//! Markdown as written.

/// Markdown as one line of plain text. Code inside a fence is kept as
/// written: its `#` or `*` are code, not marks.
pub(crate) fn plain(md: &str) -> String {
    let mut fence: Option<(char, usize)> = None;
    let mut out = Vec::new();
    for line in md.lines() {
        let t = line.trim();
        match fence {
            Some((c, n)) => {
                if fence_at(t).is_some_and(|(c2, n2)| {
                    c2 == c && n2 >= n && t.trim_start_matches(c).trim().is_empty()
                }) {
                    fence = None;
                } else if !t.is_empty() {
                    out.push(t.to_string());
                }
            }
            None => {
                if let Some(open) = fence_at(t) {
                    fence = Some(open);
                } else {
                    let l = strip_line(line);
                    if !l.is_empty() {
                        out.push(l);
                    }
                }
            }
        }
    }
    out.join(" ")
}

/// The fence character and its length, if `t` starts a code fence.
pub(crate) fn fence_at(t: &str) -> Option<(char, usize)> {
    let c = t.chars().next().filter(|&c| c == '`' || c == '~')?;
    let n = t.chars().take_while(|&x| x == c).count();
    (n >= 3).then_some((c, n))
}

/// One line of Markdown without its block marks: headings, quotes, list
/// bullets, numbers and checkboxes. Code fence lines become empty.
pub(crate) fn strip_line(line: &str) -> String {
    let mut s = line.trim();
    if s.starts_with("```") || s.starts_with("~~~") || is_rule(s) {
        return String::new();
    }
    loop {
        let before = s;
        s = s.trim_start_matches('#').trim_start();
        s = s.trim_start_matches('>').trim_start();
        for bullet in ["- ", "* ", "+ "] {
            if let Some(rest) = s.strip_prefix(bullet) {
                s = rest.trim_start();
            }
        }
        if let Some(rest) = strip_number(s) {
            s = rest;
        }
        for check in ["[ ] ", "[x] ", "[X] "] {
            if let Some(rest) = s.strip_prefix(check) {
                s = rest.trim_start();
            }
        }
        if s == before {
            break;
        }
    }
    if is_table_rule(s) {
        return String::new();
    }
    if s.starts_with('|') {
        return table_row(s);
    }
    strip_inline(s)
}

/// A table's `| --- | :---: |` line.
fn is_table_rule(s: &str) -> bool {
    s.contains('|')
        && s.contains('-')
        && s.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

/// `| a | b |` -> "a · b". A `\|` inside a cell is text.
fn table_row(s: &str) -> String {
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut chars = s.chars().skip(1).peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                cell.push_str("\\|");
                chars.next();
            }
            '|' => cells.push(std::mem::take(&mut cell)),
            _ => cell.push(c),
        }
    }
    cells.push(cell);
    cells
        .iter()
        .map(|c| strip_inline(c.trim()))
        .filter(|c| !c.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Removes inline marks: `**bold**`, `*em*`, `_em_`, `~~strike~~`, `code`
/// ticks, `[text](url)` and `![alt](url)` (kept as their text), and
/// backslash escapes. A lone `*` between spaces, as in `2 * 3`, stays.
pub(crate) fn strip_inline(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' if i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() => {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            // Images show nothing in a preview: their alt text is rarely
            // written for reading.
            '!' if chars.get(i + 1) == Some(&'[') => {
                if let Some((_, next)) = link_at(&chars, i + 1) {
                    i = next;
                    continue;
                }
            }
            '[' => {
                if let Some((text, next)) = link_at(&chars, i) {
                    out.push_str(&strip_inline(&text));
                    i = next;
                    continue;
                }
            }
            '`' => {
                i += 1;
                continue;
            }
            '*' | '~' if chars.get(i + 1) == Some(&c) => {
                i += 2;
                continue;
            }
            '*' | '_' => {
                let before = i.checked_sub(1).map(|j| chars[j]);
                let after = chars.get(i + 1).copied();
                let space = |ch: Option<char>| ch.is_none_or(char::is_whitespace);
                let word = |ch: Option<char>| ch.is_some_and(char::is_alphanumeric);
                // An emphasis mark touches text on exactly one side; `_`
                // inside a word (snake_case) and `*` between spaces are text.
                let is_mark = if c == '_' {
                    !(word(before) && word(after)) && (space(before) != space(after))
                } else {
                    space(before) != space(after)
                };
                if is_mark {
                    i += 1;
                    continue;
                }
            }
            _ => {}
        }
        out.push(c);
        i += 1;
    }
    out
}

/// `[text](url)` starting at `open`: the text and the index after `)`.
pub(crate) fn link_at(chars: &[char], open: usize) -> Option<(String, usize)> {
    let close = (open + 1..chars.len()).find(|&j| chars[j] == ']')?;
    if chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let end = (close + 2..chars.len()).find(|&j| chars[j] == ')')?;
    Some((chars[open + 1..close].iter().collect(), end + 1))
}

/// "12. rest" -> "rest".
fn strip_number(s: &str) -> Option<&str> {
    let digits = s.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 9 {
        return None;
    }
    let rest = &s[digits..];
    rest.strip_prefix(". ")
        .or_else(|| rest.strip_prefix(") "))
        .map(str::trim_start)
}

/// `---`, `***` or `___` on its own line.
fn is_rule(s: &str) -> bool {
    let t: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3
        && (t.chars().all(|c| c == '-')
            || t.chars().all(|c| c == '*')
            || t.chars().all(|c| c == '_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_notes_become_one_line() {
        let md = "Met with **Sara**.\n\n## To do\n\n- [x] call the [venue](https://v.example)\n\n```\ncargo run\n```";
        assert_eq!(plain(md), "Met with Sara. To do call the venue cargo run");
    }

    #[test]
    fn code_is_kept_as_written() {
        let md = "Run:\n\n```sh\n# build it\n- not a list\n```\n\nDone";
        assert_eq!(plain(md), "Run: # build it - not a list Done");
        let md = "````\n```\ninner\n```\n````\nafter";
        assert_eq!(plain(md), "``` inner ``` after");
    }

    #[test]
    fn tables_become_cells() {
        let md = "| Model | Speed |\n| :--- | ---: |\n| **Qwen** | 42 \\| fast |\n|  | 7 |";
        assert_eq!(plain(md), "Model · Speed Qwen · 42 | fast 7");
        assert_eq!(strip_line("> | a | b |"), "a · b");
    }

    #[test]
    fn block_marks_go() {
        assert_eq!(strip_line("## Decisions"), "Decisions");
        assert_eq!(strip_line("- [x] call the venue"), "call the venue");
        assert_eq!(strip_line("  - [ ] book"), "book");
        assert_eq!(strip_line("> quoted - [ ] text"), "quoted - [ ] text");
        assert_eq!(strip_line("12. twelfth"), "twelfth");
        assert_eq!(strip_line("```rust"), "");
        assert_eq!(strip_line("---"), "");
        assert_eq!(strip_line("-1 degrees"), "-1 degrees");
    }

    #[test]
    fn inline_marks_go() {
        assert_eq!(
            strip_inline("Notes stay in **one local file**; ok"),
            "Notes stay in one local file; ok"
        );
        assert_eq!(
            strip_inline("an *idea* and _another_"),
            "an idea and another"
        );
        assert_eq!(strip_inline("~~gone~~ and `code`"), "gone and code");
        assert_eq!(
            strip_inline("see the [candle repo](https://x.y/z) now"),
            "see the candle repo now"
        );
        assert_eq!(
            strip_inline("see ![a diagram](images/d.png) here"),
            "see  here"
        );
    }

    #[test]
    fn text_that_only_looks_like_marks_stays() {
        assert_eq!(strip_inline("2 * 3 = 6"), "2 * 3 = 6");
        assert_eq!(strip_inline("snake_case_name"), "snake_case_name");
        assert_eq!(
            strip_inline("a [note] without a link"),
            "a [note] without a link"
        );
        assert_eq!(strip_inline(r"2 \* 3"), "2 * 3");
    }
}
