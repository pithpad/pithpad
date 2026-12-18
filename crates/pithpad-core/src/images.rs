//! Images in notes. A note refers to an image as `![alt](images/<name>)`,
//! where `<name>` is the SHA-256 of the file's bytes plus its extension and
//! the file sits in the `images` folder next to the database. The app saves
//! and serves the files; this module only reads the Markdown.
//!
//! Images never reach the AI: [`strip_images`] takes them out of the text
//! that is embedded, quoted to Ask, or given to the writing model.

use std::collections::HashSet;

use rusqlite::Connection;

use crate::error::Result;
use crate::plain::{fence_at, link_at};

/// The folder, beside the database, that holds the image files; also the
/// path prefix notes use for them.
pub const IMAGE_DIR: &str = "images";

/// Extensions an image file may have.
pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "gif", "webp"];

/// True for a file name made by the app: 64 lowercase hex digits, a dot and
/// one of [`IMAGE_EXTENSIONS`]. Nothing else is served or deleted, so a
/// name can never point outside the folder.
pub fn is_image_name(name: &str) -> bool {
    let Some((hash, ext)) = name.split_once('.') else {
        return false;
    };
    hash.len() == 64
        && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && IMAGE_EXTENSIONS.contains(&ext)
}

/// The Markdown without its images (`![alt](url)`, alt text included). A
/// line that held only images goes, with the blank line it leaves doubled.
/// Code is kept as written, and text without images comes back unchanged,
/// so notes without images keep their embeddings.
pub fn strip_images(md: &str) -> String {
    if !md.contains("![") {
        return md.to_string();
    }
    let mut lines: Vec<Option<String>> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for line in md.lines() {
        let t = line.trim();
        if let Some((c, n)) = fence {
            if fence_at(t).is_some_and(|(c2, n2)| c2 == c && n2 >= n) {
                fence = None;
            }
            lines.push(Some(line.to_string()));
            continue;
        }
        if let Some(open) = fence_at(t) {
            fence = Some(open);
            lines.push(Some(line.to_string()));
            continue;
        }
        let stripped = strip_line_images(line);
        // A line left with only its list or quote mark goes too.
        let bare = stripped
            .trim()
            .trim_start_matches(['-', '*', '+', '>', ' ']);
        if stripped != line && bare.is_empty() {
            lines.push(None);
        } else {
            lines.push(Some(stripped));
        }
    }
    // Drop a blank line that would now follow another blank line.
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut dropped_since_kept = false;
    for line in lines {
        match line {
            None => dropped_since_kept = true,
            Some(l) => {
                let blank = l.trim().is_empty();
                let prev_blank = out.last().is_none_or(|p| p.trim().is_empty());
                if !(blank && prev_blank && dropped_since_kept) {
                    out.push(l);
                }
                dropped_since_kept = false;
            }
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) && !md.trim_end().is_empty() {
        out.pop();
    }
    let mut text = out.join("\n");
    if md.ends_with('\n') && !text.is_empty() {
        text.push('\n');
    }
    text
}

/// One line without its images; `code` spans are kept.
fn strip_line_images(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' if i + 1 < chars.len() => {
                out.push(chars[i]);
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            '`' => {
                let ticks = chars[i..].iter().take_while(|&&c| c == '`').count();
                let close = (i + ticks..chars.len()).find(|&j| {
                    chars[j..].iter().take_while(|&&c| c == '`').count() == ticks
                        && chars.get(j.wrapping_sub(1)) != Some(&'`')
                });
                let end = close.map_or(i + ticks, |j| j + ticks);
                out.extend(&chars[i..end]);
                i = end;
                continue;
            }
            '!' if chars.get(i + 1) == Some(&'[') => {
                if let Some((_, next)) = link_at(&chars, i + 1) {
                    i = next;
                    continue;
                }
            }
            _ => {}
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Names of the image files `md` refers to (`images/<name>`), code
/// included: a file is only deleted when nothing mentions it.
pub fn image_names(md: &str) -> Vec<String> {
    let prefix = format!("{IMAGE_DIR}/");
    let mut out = Vec::new();
    let mut rest = md;
    while let Some(at) = rest.find(&prefix) {
        let after = &rest[at + prefix.len()..];
        let name: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '.')
            .collect();
        if is_image_name(&name) {
            out.push(name);
        }
        rest = after;
    }
    out
}

/// Every image named by a note, a note in the trash, or a saved version.
pub(crate) fn referenced_images(conn: &Connection) -> Result<HashSet<String>> {
    let mut stmt =
        conn.prepare("SELECT body FROM notes UNION ALL SELECT body FROM note_versions")?;
    let mut out = HashSet::new();
    for body in stmt.query_map([], |r| r.get::<_, String>(0))? {
        out.extend(image_names(&body?));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "3f9a3f9a3f9a3f9a3f9a3f9a3f9a3f9a3f9a3f9a3f9a3f9a3f9a3f9a3f9a3f9a.png";

    #[test]
    fn names_are_checked() {
        assert!(is_image_name(NAME));
        assert!(!is_image_name("../notes.db"));
        assert!(!is_image_name(&NAME.replace(".png", ".svg")));
        assert!(!is_image_name(&NAME.to_uppercase()));
        assert!(!is_image_name("abc.png"));
    }

    #[test]
    fn text_without_images_is_unchanged() {
        for md in [
            "plain",
            "a\n\n\nb\n",
            "a [link](x) and ! [not]",
            "  indented\n\n",
        ] {
            assert_eq!(strip_images(md), md);
        }
    }

    #[test]
    fn images_go() {
        let img = format!("![a cat](images/{NAME})");
        assert_eq!(
            strip_images(&format!("Before\n\n{img}\n\nAfter")),
            "Before\n\nAfter"
        );
        assert_eq!(strip_images(&format!("see {img} here")), "see  here");
        assert_eq!(strip_images(&format!("{img}\n\nText")), "Text");
        assert_eq!(strip_images(&format!("Text\n\n{img}")), "Text");
        assert_eq!(
            strip_images(&format!("- one\n- {img}\n- two")),
            "- one\n- two"
        );
        assert_eq!(strip_images(&img), "");
    }

    #[test]
    fn code_keeps_images() {
        let md = "```md\n![x](images/a.png)\n```\n\nuse `![x](y)` like this";
        assert_eq!(strip_images(md), md);
    }

    #[test]
    fn names_found() {
        let md = format!("![](images/{NAME}) and ![](images/nope.png) and ![](https://x/y.png)");
        assert_eq!(image_names(&md), vec![NAME.to_string()]);
    }
}
