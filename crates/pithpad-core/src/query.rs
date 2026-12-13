//! Turns what a person types into a safe FTS5 query.
//!
//! FTS5 has its own query syntax (`AND`, `NEAR`, `"`, `*`, `-`, column
//! filters…), so raw input can fail to parse or mean something unexpected.
//! We keep only word characters, quote every term, and make the last term a
//! prefix so results update while the person is still typing.

/// Builds an FTS5 MATCH expression, or `None` if the input has no words.
pub fn to_fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\""))
        .collect();
    let (last, rest) = terms.split_last()?;
    let mut query = rest.join(" ");
    if !query.is_empty() {
        query.push(' ');
    }
    query.push_str(last);
    query.push('*');
    Some(query)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_terms_and_prefixes_the_last() {
        assert_eq!(
            to_fts_query("sync conf").as_deref(),
            Some("\"sync\" \"conf\"*")
        );
    }

    #[test]
    fn strips_fts_syntax() {
        assert_eq!(
            to_fts_query("title:\"foo\" AND -bar*").as_deref(),
            Some("\"title\" \"foo\" \"AND\" \"bar\"*")
        );
    }

    #[test]
    fn empty_input_is_none() {
        assert_eq!(to_fts_query("  \"*- "), None);
        assert_eq!(to_fts_query(""), None);
    }

    #[test]
    fn keeps_unicode_words() {
        assert_eq!(to_fts_query("café").as_deref(), Some("\"café\"*"));
    }
}
