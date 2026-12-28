//! Comparing text the way Windows and the search boxes do: without case.

/// Whether `text` contains `part`, ignoring case.
pub fn contains_ignore_case(text: &str, part: &str) -> bool {
    if part.is_ascii() {
        // Bytes of an ASCII needle never match inside a multi-byte character.
        let (text, part) = (text.as_bytes(), part.as_bytes());
        return part.is_empty() || text.windows(part.len()).any(|w| w.eq_ignore_ascii_case(part));
    }
    text.to_lowercase().contains(&part.to_lowercase())
}

/// The rest of `text` after `prefix`, ignoring ASCII case.
pub fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &text[prefix.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_does_not_matter() {
        assert!(contains_ignore_case("Größe der ÜBERSICHT", "übersicht"));
        assert!(contains_ignore_case("Größe", "GR"));
        assert!(contains_ignore_case("x", ""));
        assert!(!contains_ignore_case("ab", "abc"));
        assert_eq!(strip_prefix_ignore_case("APP:x", "app:"), Some("x"));
        assert_eq!(strip_prefix_ignore_case("äpp", "a"), None);
    }
}
