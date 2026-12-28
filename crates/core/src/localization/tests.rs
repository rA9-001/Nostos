use std::collections::BTreeSet;

use super::*;
use crate::Timestamp;

/// The text in one language, without touching the language everything shares.
fn text(language: Language, key: &str) -> &'static str {
    row(key).unwrap()[language as usize].unwrap()
}

fn indexes(text: &str) -> BTreeSet<&str> {
    let holes = text.split('{').skip(1).filter_map(|hole| hole.split(['}', ':']).next());
    holes.filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit())).collect()
}

#[test]
fn both_languages_have_every_key_and_the_same_placeholders() {
    assert!(TABLE.len() > 50);
    for (key, texts) in &TABLE {
        let [Some(english), Some(german)] = texts else { panic!("{key} is missing from en.json or de.json") };
        assert_eq!(indexes(english), indexes(german), "{key}");
    }
}

#[test]
fn every_text_can_be_filled_in() {
    let args: Vec<Arg> = (0..12).map(Arg::from).collect();
    for (key, texts) in &TABLE {
        for text in texts.iter().flatten() {
            assert!(fill(text, &args).is_some(), "{key}: {text}");
        }
    }
}

#[test]
fn category_names_are_the_same_words_in_every_language() {
    for key in keys(Language::English).filter(|k| k.starts_with("category.") && k.ends_with(".name")) {
        assert_eq!(text(Language::English, key), text(Language::German, key), "{key}");
    }
}

/// The catalog's own pages take these from the category; the English here is a copy.
#[test]
fn categories_say_the_same_in_the_table() {
    for key in keys(Language::English) {
        let Some((id, what)) = key.strip_prefix("category.").and_then(|key| key.rsplit_once('.')) else { continue };
        let category = crate::categories::find(id).unwrap_or_else(|| panic!("no category {id}"));
        let expected = match what {
            "name" => category.name,
            "promise" => category.promise,
            _ => panic!("nothing reads {key}"),
        };
        assert_eq!(text(Language::English, key), expected, "{key}");
    }
}

#[test]
fn german_keeps_the_borrowed_terms() {
    for (translated, keep) in [
        ("bilder pro sekunde", "FPS"),
        ("bildrate", "FPS"),
        ("bildzeit", "Frametime"),
        ("eingabeverzögerung", "Input Lag"),
    ] {
        for key in keys(Language::German) {
            assert!(!text(Language::German, key).to_lowercase().contains(translated), "{key}: say \"{keep}\"");
        }
    }
}

/// Everything that depends on the current language, in one test because it is shared.
#[test]
fn text_comes_in_the_current_language_and_falls_back() {
    assert_eq!(language(), Language::English);
    let tuesday = Timestamp::parse("2026-08-25T12:00:00Z").unwrap().utc();
    assert_eq!(get("app.refresh"), "Refresh");
    // Visible on screen, so that somebody reports it.
    assert_eq!(get("no.such.key"), "no.such.key");
    assert_eq!(format("no.such.key", &[]), "no.such.key");
    assert_eq!(get_or("no.such.key", "fallback"), "fallback");
    assert_eq!(plural("app.managed", 1), "1 change managed by this app");
    assert_eq!(plural("app.managed", 4), "4 changes managed by this app");
    assert_eq!(date_text(tuesday, false), "Tuesday 25 August");
    assert_eq!(date_text(tuesday, true), "25 August 2026");

    let before = revision();
    set_language(Language::German);
    set_language(Language::German);
    assert_eq!(revision(), before + 1);
    assert_eq!(get("app.refresh"), text(Language::German, "app.refresh"));
    assert_eq!(date_text(tuesday, false), "Dienstag, 25. August");
    assert_eq!(translate("no.such.key", "as sent"), "as sent");
    let german = text(Language::German, "app.managed.many");
    assert_eq!(translate_with("app.managed.many", "3 changes", Some(&["3".into()])), german.replace("{0}", "3"));
    // Nothing to fill in: the text as it is.
    assert_eq!(translate_with("app.managed.many", "3 changes", None), german);
    assert_eq!(translate_with("no.such.key", "3 changes", Some(&["3".into()])), "3 changes");
    set_language(Language::English);

    for language in Language::ALL {
        assert_eq!(
            (code_of(language), native_name_of(language)),
            match language {
                Language::English => ("en", "English"),
                Language::German => ("de", "Deutsch"),
            }
        );
    }
}
