use unicode_normalization::UnicodeNormalization;

use crate::SortOrder;

/// Keys are only for comparison. Display strings are stored separately, unchanged.
pub fn key(s: &str) -> String {
    let nfc: String = s.nfc().collect();
    let folded = caseless::default_case_fold_str(&nfc);
    let mut out = String::with_capacity(folded.len());
    for word in folded.nfc().collect::<String>().split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// The part of `key`, a [`key`], that `order` sorts by: for
/// [`SortOrder::Natural`], without a leading "the", "a", or "an".
pub fn sort_key(key: &str, order: SortOrder) -> &str {
    match order {
        SortOrder::Lexicographical => key,
        SortOrder::Natural => ["the ", "a ", "an "]
            .into_iter()
            .find_map(|article| key.strip_prefix(article))
            .unwrap_or(key),
    }
}

#[cfg(test)]
#[path = "tests/normalize_test.rs"]
mod tests;
