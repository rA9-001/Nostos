//! Texts put together the same way in several places.

/// What to say where administrator rights are missing.
pub mod admin {
    use crate::kit::{t, tf};

    pub fn badge() -> &'static str {
        t("admin.badge")
    }

    pub fn explain() -> &'static str {
        t("admin.explain")
    }

    pub fn explain_machine_wide() -> String {
        format!("{} {}", t("admin.explain.machine"), remedy_machine_wide())
    }

    pub fn remedy_machine_wide() -> &'static str {
        t("admin.remedy.machine")
    }

    pub fn status() -> &'static str {
        t("admin.status")
    }

    pub fn more(size: &str) -> String {
        tf!("admin.more", size)
    }
}

/// The catalog's own words. English travels with a tweak; a translation stands beside it.
pub mod catalog {
    use nostos_core::categories::{self, TweakGroup};
    use nostos_core::localization::{self, get_or};
    use nostos_core::tweak::{Evidence, Risk, TweakScope};
    use nostos_tweaks::declarative::catalog_translations::{self, ChoiceTranslation, OptionTranslation};

    fn choice(tweak: &str, choice: &str) -> Option<&'static ChoiceTranslation> {
        catalog_translations::find(localization::language(), tweak)?.choices.get(choice)
    }

    fn option(tweak: &str, choice_id: &str, option: &str) -> Option<&'static OptionTranslation> {
        choice(tweak, choice_id)?.options.get(option)
    }

    pub fn tweak_title<'a>(id: &str, english: &'a str) -> &'a str {
        catalog_translations::find(localization::language(), id).and_then(|t| t.title).unwrap_or(english)
    }

    pub fn tweak_summary<'a>(id: &str, english: &'a str) -> &'a str {
        catalog_translations::find(localization::language(), id).and_then(|t| t.summary).unwrap_or(english)
    }

    pub fn choice_title<'a>(tweak: &str, id: &str, english: &'a str) -> &'a str {
        let own = choice(tweak, id).and_then(|c| c.title);
        own.unwrap_or_else(|| get_or(&format!("choice.{id}.title"), english))
    }

    pub fn choice_description<'a>(tweak: &str, id: &str, english: &'a str) -> &'a str {
        let own = choice(tweak, id).and_then(|c| c.description);
        own.unwrap_or_else(|| get_or(&format!("choice.{id}.description"), english))
    }

    pub fn option_title<'a>(tweak: &str, choice: &str, id: &str, english: &'a str) -> &'a str {
        let own = option(tweak, choice, id).and_then(|o| o.title);
        own.unwrap_or_else(|| get_or(&format!("choice.{choice}.{id}.title"), english))
    }

    pub fn option_description<'a>(tweak: &str, choice: &str, id: &str, english: &'a str) -> &'a str {
        let own = option(tweak, choice, id).and_then(|o| o.description);
        own.unwrap_or_else(|| get_or(&format!("choice.{choice}.{id}.description"), english))
    }

    pub fn category_name(id: &str) -> &str {
        get_or(&format!("category.{id}.name"), categories::name_of(id))
    }

    pub fn category_promise(id: &str) -> Option<&'static str> {
        categories::find(id).map(|c| get_or(&format!("category.{id}.promise"), c.promise))
    }

    fn group_slug(group: TweakGroup) -> &'static str {
        match group {
            TweakGroup::Gaming => "gaming",
            TweakGroup::Security => "security",
            TweakGroup::Windows => "windows",
        }
    }

    pub fn group_name(group: TweakGroup) -> &'static str {
        get_or(&format!("group.{}.name", group_slug(group)), categories::name_of_group(group))
    }

    pub fn group_description(group: TweakGroup) -> &'static str {
        get_or(&format!("group.{}.description", group_slug(group)), categories::description_of_group(group))
    }

    fn risk_slug(risk: Risk) -> &'static str {
        match risk {
            Risk::Safe => "safe",
            Risk::Moderate => "moderate",
            Risk::Risky => "risky",
            Risk::Experimental => "experimental",
        }
    }

    pub fn risk(risk: Risk) -> &'static str {
        get_or(&format!("risk.{}", risk_slug(risk)), risk_slug(risk))
    }

    pub fn risk_band_name(risk: Risk) -> &'static str {
        get_or(&format!("band.risk.{}.name", risk_slug(risk)), risk_slug(risk))
    }

    pub fn risk_band_description(risk: Risk) -> &'static str {
        get_or(&format!("band.risk.{}.description", risk_slug(risk)), "")
    }

    pub fn evidence(evidence: Evidence) -> &'static str {
        match evidence {
            Evidence::Measured => get_or("evidence.measured", "measured"),
            Evidence::Plausible => get_or("evidence.plausible", "plausible"),
        }
    }

    pub fn scope(scope: TweakScope) -> &'static str {
        match scope {
            TweakScope::Machine => get_or("scope.machine", "machine"),
            TweakScope::User => get_or("scope.user", "user"),
            TweakScope::Process => get_or("scope.process", "process"),
        }
    }

    pub fn state(applied: bool) -> &'static str {
        if applied { get_or("state.on", "ON") } else { get_or("state.off", "OFF") }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use nostos_core::localization::{self, Language};
    use nostos_core::tweak::{Evidence, Risk, TweakScope};

    /// The number of values a text asks for, or `None` when a language does not have it.
    fn places(key: &str) -> Option<usize> {
        let in_both = Language::ALL.iter().all(|&l| localization::keys(l).any(|k| k == key));
        in_both.then(|| (0..9).rev().find(|n| localization::get(key).contains(&format!("{{{n}"))).map_or(0, |n| n + 1))
    }

    /// The calls of `name` in a source file: the literal key, and how many values follow it.
    fn calls<'a>(source: &'a str, name: &str) -> Vec<(&'a str, usize)> {
        let mut found = Vec::new();
        for (at, _) in source.match_indices(name) {
            let is_whole = !source[..at].ends_with(|c: char| c.is_alphanumeric() || "_.\"".contains(c));
            let Some(rest) = source[at + name.len()..].trim_start().strip_prefix('"').filter(|_| is_whole) else {
                continue;
            };
            let Some((key, rest)) = rest.split_once('"') else { continue };
            // A comma counts outside of brackets, texts and characters, and with something after it.
            let (mut depth, mut quoted, mut values, mut previous) = (0, false, 0, ' ');
            let mut chars = rest.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => drop(chars.next()),
                    '"' if previous != '\'' => quoted = !quoted,
                    _ if quoted => {}
                    '(' | '[' | '{' => depth += 1,
                    ')' if depth == 0 => break,
                    ')' | ']' | '}' => depth -= 1,
                    ',' if depth == 0 => {
                        while chars.next_if(|c| c.is_whitespace()).is_some() {}
                        values += usize::from(chars.peek() != Some(&')'));
                    }
                    _ => {}
                }
                previous = c;
            }
            found.push((key, values));
        }
        found
    }

    /// A key with a typing error in it would be shown as it is, and so would a text that asks for
    /// a value it is not given. Neither is an error for the compiler.
    #[test]
    fn every_text_in_the_code_exists_in_both_languages_with_its_values() {
        fn check(folder: &Path, wrong: &mut Vec<String>) {
            for file in std::fs::read_dir(folder).unwrap().flatten() {
                if file.path().is_dir() {
                    check(&file.path(), wrong);
                    continue;
                }
                let source = std::fs::read_to_string(file.path()).unwrap();
                let mut expect = |key: &str, values: usize| {
                    // What has no dots, like "{0} GB", is a text already.
                    if key.contains('.') && places(key).is_none_or(|places| places > values) {
                        wrong.push(format!("{}: {key} with {values} value(s)", file.file_name().display()));
                    }
                };
                for (key, _) in calls(&source, "t(") {
                    expect(key, 0);
                }
                for (key, values) in calls(&source, "tf!(") {
                    expect(key, values);
                }
                for (key, _) in calls(&source, "plural(") {
                    expect(&format!("{key}.one"), 1);
                    expect(&format!("{key}.many"), 1);
                }
            }
        }
        let mut wrong = Vec::new();
        check(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut wrong);
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// These keys are put together, and a missing one falls back to a word nobody chose.
    #[test]
    fn every_badge_has_a_word() {
        let lower = |value: &dyn std::fmt::Debug| format!("{value:?}").to_lowercase();
        let risks = [Risk::Safe, Risk::Moderate, Risk::Risky, Risk::Experimental].map(|r| lower(&r));
        let evidence = [Evidence::Measured, Evidence::Plausible].map(|e| lower(&e));
        let scopes = [TweakScope::Machine, TweakScope::User, TweakScope::Process].map(|s| lower(&s));
        for risk in &risks {
            assert!(places(&format!("band.risk.{risk}.name")).is_some(), "{risk}");
            assert!(places(&format!("band.risk.{risk}.description")).is_some(), "{risk}");
        }
        for (prefix, words) in [("risk.", &risks[..]), ("evidence.", &evidence), ("scope.", &scopes)] {
            let mut keys: Vec<_> =
                localization::keys(Language::English).filter_map(|k| k.strip_prefix(prefix)).collect();
            keys.sort_unstable();
            let mut words = words.to_vec();
            words.sort_unstable();
            assert_eq!(keys, words, "{prefix}");
            assert!(words.iter().all(|word| places(&format!("{prefix}{word}")).is_some()), "{prefix}");
        }
    }
}
