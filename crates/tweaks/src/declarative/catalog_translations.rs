//! The catalog's text in a language other than English, by tweak id. A file per language, so a
//! translator gets prose and nothing else. Every field may be missing; the English stands in.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use nostos_core::json::strip_comments;
use nostos_core::localization::Language;
use serde::Deserialize;

/// The texts point into the one copy of the file that is kept, which is why it must not contain
/// escapes such as `\"`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TweakTranslation {
    pub title: Option<&'static str>,
    pub summary: Option<&'static str>,
    /// By choice id.
    #[serde(borrow)]
    pub choices: BTreeMap<&'static str, ChoiceTranslation>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChoiceTranslation {
    pub title: Option<&'static str>,
    pub description: Option<&'static str>,
    /// By option id.
    #[serde(borrow)]
    pub options: BTreeMap<&'static str, OptionTranslation>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OptionTranslation {
    pub title: Option<&'static str>,
    pub description: Option<&'static str>,
}

type Table = BTreeMap<&'static str, TweakTranslation>;

fn load() -> serde_json::Result<Table> {
    static TEXT: OnceLock<String> = OnceLock::new();
    serde_json::from_str(TEXT.get_or_init(|| strip_comments(include_str!("../../catalog/de.json"))))
}

/// Everything translated into a language: nothing for English. Read when first asked for.
pub fn all(language: Language) -> &'static Table {
    static NONE: Table = BTreeMap::new();
    static GERMAN: OnceLock<Table> = OnceLock::new();
    match language {
        Language::English => &NONE,
        Language::German => GERMAN.get_or_init(|| load().unwrap_or_default()),
    }
}

/// The translation of one tweak, if somebody has written one.
pub fn find(language: Language, tweak_id: &str) -> Option<&'static TweakTranslation> {
    all(language).get(tweak_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_german_file_loads_and_english_asks_for_none() {
        assert!(!load().expect("de.json does not parse").is_empty());
        assert!(all(Language::English).is_empty());
        let (id, first) = all(Language::German).iter().next().unwrap();
        assert_eq!(find(Language::German, id).unwrap().title, first.title);
        assert!(find(Language::English, id).is_none());
    }
}
