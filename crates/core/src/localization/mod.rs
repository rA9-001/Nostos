//! The interface's text, in the language the user picked.
//!
//! English is the fallback for every key, so a German string that has not been written yet shows
//! the English one rather than a blank. The tables are compiled in: a language file that could be
//! edited on disk would be a way to change what the confirmation before a destructive action says.

mod format;

use format::fill;
pub use format::{Arg, regional, set_regional_dates};

use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

use crate::time::Civil;

// `TABLE`: key, then the English and the German text, sorted by key. Written by build.rs.
include!(concat!(env!("OUT_DIR"), "/strings.rs"));

/// The languages the interface is available in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    English,
    German,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::English, Self::German];
}

static LANGUAGE: AtomicU8 = AtomicU8::new(Language::English as u8);
static REVISION: AtomicU32 = AtomicU32::new(0);

/// The language the interface is in. English until something sets it.
pub fn language() -> Language {
    Language::ALL[usize::from(LANGUAGE.load(Ordering::Relaxed))]
}

pub fn set_language(language: Language) {
    if LANGUAGE.swap(language as u8, Ordering::Relaxed) != language as u8 {
        REVISION.fetch_add(1, Ordering::Relaxed);
    }
}

/// Goes up every time the language changes, for anything that keeps text it has looked up.
pub fn revision() -> u32 {
    REVISION.load(Ordering::Relaxed)
}

fn row(key: &str) -> Option<&'static [Option<&'static str>; 2]> {
    TABLE.binary_search_by(|(k, _)| (*k).cmp(key)).ok().map(|i| &TABLE[i].1)
}

/// The text in the current language only.
fn own(key: &str) -> Option<&'static str> {
    row(key)?[language() as usize]
}

/// The text in the current language, or in English.
fn find(key: &str) -> Option<&'static str> {
    let texts = row(key)?;
    texts[language() as usize].or(texts[Language::English as usize])
}

/// The text for a key. Falls back to English and then to the key itself: a key on screen is
/// ugly and gets reported, a blank label is a bug that ships.
pub fn get(key: &str) -> &str {
    find(key).unwrap_or(key)
}

/// The text for a key, with `{0}`, `{1}` and so on filled in: `format("x", &[3.into()])`.
/// A text asking for a value that is not there is shown as it is.
pub fn format(key: &str, args: &[Arg]) -> String {
    let text = get(key);
    fill(text, args).unwrap_or_else(|| text.into())
}

/// A counted noun: "1 change", "4 Änderungen". Two keys per noun, `.one` and `.many`, because
/// plurals are not formed the same way in every language.
pub fn plural(key_prefix: &str, count: i64) -> String {
    let form = if count == 1 { "one" } else { "many" };
    format(&format!("{key_prefix}.{form}"), &[count.into()])
}

/// The text for a key, or `fallback` when the table has no such key.
pub fn get_or<'a>(key: &str, fallback: &'a str) -> &'a str {
    find(key).unwrap_or(fallback)
}

/// A translation for text that arrived in English, or that English back. Unlike [`get_or`] it
/// never falls through to the English table: the caller is holding better English than that,
/// such as a profile the user edited or the sentence the service sent.
pub fn translate<'a>(key: &str, english: &'a str) -> &'a str {
    own(key).unwrap_or(english)
}

/// The same with values filled in. The English is already complete, so they only ever go into a
/// translation; one that does not fit them is passed over for the English.
pub fn translate_with(key: &str, english: &str, args: Option<&[String]>) -> String {
    let Some(text) = own(key) else { return english.into() };
    match args {
        None | Some([]) => text.into(),
        Some(args) => {
            let args: Vec<Arg> = args.iter().map(|a| a.as_str().into()).collect();
            fill(text, &args).unwrap_or_else(|| english.into())
        }
    }
}

/// Every key in a language's table.
pub fn keys(language: Language) -> impl Iterator<Item = &'static str> {
    TABLE.iter().filter(move |(_, texts)| texts[language as usize].is_some()).map(|(key, _)| *key)
}

/// A date written out: "Tuesday 25 August", "Dienstag, 25. August". The order is part of the
/// translation. With the year the weekday goes: it is no help once the week is forgotten.
pub fn date_text(when: Civil, with_year: bool) -> String {
    let month = get(&format!("date.month.{}", when.month)).into();
    if with_year {
        format("date.withyear", &[when.day.into(), month, when.year.into()])
    } else {
        let day = get(&format!("date.day.{}", when.weekday())).into();
        format("date.withweekday", &[day, when.day.into(), month])
    }
}

/// The two-letter code, for settings files.
pub fn code_of(language: Language) -> &'static str {
    match language {
        Language::English => "en",
        Language::German => "de",
    }
}

/// The language's name written in itself: a picker listing "German" only helps somebody who
/// already reads English.
pub fn native_name_of(language: Language) -> &'static str {
    match language {
        Language::English => "English",
        Language::German => "Deutsch",
    }
}

#[cfg(test)]
mod tests;
