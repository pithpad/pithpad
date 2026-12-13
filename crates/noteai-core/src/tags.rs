//! Tag normalisation: `#Rust`, ` rust ` and `RUST` are all the tag `rust`.

const MAX_TAG_LEN: usize = 40;

/// Normalises one tag. Returns `None` when nothing usable is left.
pub fn normalize(raw: &str) -> Option<String> {
    let tag: String = raw
        .trim()
        .trim_start_matches('#')
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/'))
        .flat_map(char::to_lowercase)
        .take(MAX_TAG_LEN)
        .collect();
    (!tag.is_empty()).then_some(tag)
}

/// Normalises a list of tags, dropping empties and duplicates, keeping order.
pub fn normalize_all<I, S>(raw: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out: Vec<String> = Vec::new();
    for tag in raw.into_iter().filter_map(|t| normalize(t.as_ref())) {
        if !out.contains(&tag) {
            out.push(tag);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_case_hash_and_junk() {
        assert_eq!(normalize("#Rust"), Some("rust".into()));
        assert_eq!(normalize("  to-do/later "), Some("to-do/later".into()));
        assert_eq!(normalize("a b!c"), Some("abc".into()));
        assert_eq!(normalize("#"), None);
        assert_eq!(normalize("   "), None);
    }

    #[test]
    fn dedupes_in_order() {
        assert_eq!(
            normalize_all(["Rust", "#ideas", "rust", ""]),
            vec!["rust", "ideas"]
        );
    }

    #[test]
    fn caps_length() {
        assert_eq!(normalize(&"x".repeat(100)).unwrap().len(), MAX_TAG_LEN);
    }
}
