//! What the writing model is asked to do, and how its raw answers are
//! cleaned up. A 0.5B model follows short, concrete instructions well and
//! long ones poorly, so the prompts are brief and the clean-up is strict.

use crate::error::Result;
use crate::generator::{GenOptions, Generated, Generator};

/// Notes longer than this many tokens are shortened before being sent to
/// the model, which keeps a summary to a few seconds on a laptop CPU.
pub const MAX_NOTE_TOKENS: usize = 1200;

/// The three jobs the writing model does on a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Summary,
    Title,
    Tags,
}

/// A note as the model sees it.
pub struct NoteInput<'a> {
    pub title: &'a str,
    pub body: &'a str,
    /// The note's own tags (never suggested again).
    pub tags: &'a [String],
    /// Tags used elsewhere in the vault; a suggestion that is another form
    /// of one of these becomes that tag.
    pub vault_tags: &'a [String],
}

/// The cleaned-up result of a task.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskOutput {
    /// The summary or title text; for tags, the tags joined by spaces.
    pub text: String,
    /// Suggested tags (only for [`Task::Tags`]).
    pub tags: Vec<String>,
    pub generated: Generated,
    /// True when the note was too long and only its start was read.
    pub truncated: bool,
}

/// Runs `task` on `note`, streaming raw text to `on_text` (summaries only;
/// titles and tags are short and shown once cleaned). Returning `false`
/// from `on_text` stops early.
pub fn run(
    generator: &mut Generator,
    task: Task,
    note: &NoteInput<'_>,
    mut on_text: impl FnMut(&str) -> bool,
) -> Result<TaskOutput> {
    let body = generator.truncate(note.body.trim(), MAX_NOTE_TOKENS)?;
    let truncated = body.len() < note.body.trim().len();
    // An empty body still has a title worth tagging.
    let text = if body.is_empty() {
        note.title.trim()
    } else {
        body
    };

    // Prompts picked by trying variants on real notes (examples/prompts.rs):
    // the note goes in as the user's message, the instruction is the
    // system prompt, and decoding is greedy so the same note gives the same
    // answer.
    let short = GenOptions {
        max_tokens: 24,
        ..Default::default()
    };
    let (system, user, opts) = match task {
        Task::Summary => (
            "Summarize the user's note in one or two short sentences. Keep names and decisions. \
             Do not add anything that is not in the note.",
            text.to_string(),
            GenOptions {
                max_tokens: 120,
                ..Default::default()
            },
        ),
        Task::Title => (
            "You write short titles for notes.",
            format!(
                "Note:\n{text}\n\nWrite a title of 2 to 5 words that says what this note is about:"
            ),
            short,
        ),
        Task::Tags => (
            "You label notes with topics.",
            format!("Note:\n{text}\n\nGive 3 one-word topics for this note, comma separated:"),
            short,
        ),
    };

    let stream = task == Task::Summary;
    let generated = generator.chat(system, &user, &opts, |piece| !stream || on_text(piece))?;
    let (text, tags) = match task {
        Task::Summary => (clean_summary(&generated.text), Vec::new()),
        Task::Title => (clean_title(&generated.text), Vec::new()),
        Task::Tags => {
            let tags = prefer_vault_tags(
                clean_tags(&generated.text, note.tags),
                note.vault_tags,
                note.tags,
            );
            (tags.join(" "), tags)
        }
    };
    Ok(TaskOutput {
        text,
        tags,
        generated,
        truncated,
    })
}

/// Swaps a suggestion for a vault tag that is the same word in another
/// form ("meetings" for "meeting", "app-design" for "design-app" is left
/// alone), so the vault does not grow near-duplicate tags.
pub fn prefer_vault_tags(suggested: Vec<String>, vault: &[String], own: &[String]) -> Vec<String> {
    let stem = |t: &str| t.trim_end_matches('s').to_string();
    let mut out: Vec<String> = Vec::new();
    for tag in suggested {
        let tag = vault
            .iter()
            .find(|v| stem(v) == stem(&tag))
            .cloned()
            .unwrap_or(tag);
        if !own.contains(&tag) && !out.contains(&tag) {
            out.push(tag);
        }
    }
    out
}

/// Trims, drops a "Summary:" lead-in, and turns "The user met Sara…"
/// into "Met Sara…": the notes are the reader's own, so the model's habit
/// of calling their author "the user" reads oddly.
pub fn clean_summary(raw: &str) -> String {
    let mut t = raw.trim();
    for lead in ["summary:", "here is a summary:", "here's a summary:"] {
        if t.len() >= lead.len() && t[..lead.len()].eq_ignore_ascii_case(lead) {
            t = t[lead.len()..].trim_start();
        }
    }
    for lead in ["The user ", "The author ", "The writer "] {
        if let Some(rest) = t.strip_prefix(lead) {
            let mut c = rest.chars();
            if let Some(first) = c.next().filter(|c| c.is_lowercase()) {
                return first.to_uppercase().chain(c).collect();
            }
        }
    }
    t.to_string()
}

/// First line only, without quotes, Markdown marks, a "Title:" lead-in or a
/// final full stop; at most 80 characters.
pub fn clean_title(raw: &str) -> String {
    let line = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut t = line.trim_start_matches(['#', '*', '-', ' ']);
    for lead in ["title:", "note:"] {
        if t.len() >= lead.len() && t[..lead.len()].eq_ignore_ascii_case(lead) {
            t = t[lead.len()..].trim_start();
        }
    }
    let t = t
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’' | '*' | '`'))
        .trim()
        .trim_end_matches(['.', ':'])
        .trim();
    t.chars()
        .take(80)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Splits the model's answer into at most 3 clean tags: lowercase letters,
/// digits and hyphens, without `#`, duplicates or tags the note already has.
pub fn clean_tags(raw: &str, existing: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split([',', '\n', ';']) {
        let tag: String = part
            .trim()
            .trim_start_matches(|c: char| {
                c == '#' || c == '-' || c == '*' || c.is_ascii_digit() || c == '.' || c == ' '
            })
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("-")
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '-')
            .flat_map(char::to_lowercase)
            .take(30)
            .collect();
        let tag = tag.trim_matches('-').to_string();
        if tag.is_empty() || tag == "tags" || out.contains(&tag) || existing.contains(&tag) {
            continue;
        }
        out.push(tag);
        if out.len() == 3 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_cleaned() {
        assert_eq!(
            clean_title("\"Offline Sync Kickoff\"\n\nExtra"),
            "Offline Sync Kickoff"
        );
        assert_eq!(
            clean_title("Title: Laptop speed test."),
            "Laptop speed test"
        );
        assert_eq!(clean_title("## **Sync plan**"), "Sync plan");
        assert_eq!(
            clean_title("Note: Qwen speed on the T480"),
            "Qwen speed on the T480"
        );
        assert_eq!(clean_title("   "), "");
        assert_eq!(clean_title(&"word ".repeat(40)).chars().count(), 79);
    }

    #[test]
    fn vault_tags_win_over_near_duplicates() {
        let vault = vec!["meeting".to_string(), "ideas".to_string()];
        let got = prefer_vault_tags(
            vec!["meetings".into(), "idea".into(), "sync".into()],
            &vault,
            &[],
        );
        assert_eq!(got, vec!["meeting", "ideas", "sync"]);
        let own = vec!["meeting".to_string()];
        assert_eq!(
            prefer_vault_tags(vec!["meetings".into()], &vault, &own),
            Vec::<String>::new()
        );
    }

    #[test]
    fn summaries_lose_lead_ins() {
        assert_eq!(clean_summary("Summary: Sync is local."), "Sync is local.");
        assert_eq!(clean_summary("  Sync is local.  "), "Sync is local.");
        assert_eq!(
            clean_summary("The user met with Sara to scope sync."),
            "Met with Sara to scope sync."
        );
        assert_eq!(
            clean_summary("The user's plan is fine."),
            "The user's plan is fine."
        );
    }

    #[test]
    fn tags_are_parsed_normalised_and_capped() {
        let existing = vec!["rust".to_string()];
        assert_eq!(
            clean_tags("#Sync, Rust, data storage, sync", &existing),
            vec!["sync", "data-storage"]
        );
        assert_eq!(
            clean_tags("1. meeting\n2. Decisions\n3. sqlite\n4. more", &[]),
            vec!["meeting", "decisions", "sqlite"]
        );
        assert_eq!(clean_tags("Tags: food", &[]), vec!["tags-food"]);
        assert!(clean_tags("", &[]).is_empty());
    }
}
