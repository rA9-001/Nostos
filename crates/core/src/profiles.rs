//! Named sets of tweaks, applied in one go. Plain JSON, so they can be read, shared and compared
//! without running anything. A profile is a shortcut, not a mode: nothing applies it later.

use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use crate::engine::TweakSelection;
use crate::json::{from_lenient, null_default, pascal_keys};
use crate::text::contains_ignore_case;
use crate::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TweakProfile {
    pub name: String,
    #[serde(default, deserialize_with = "null_default")]
    pub description: String,
    /// Where it sits in the list, lower first. Zero when the file does not say.
    #[serde(default)]
    pub order: i32,
    #[serde(default, deserialize_with = "null_default")]
    pub tweaks: Vec<TweakSelection>,
}

pub fn load(path: &Path) -> Result<TweakProfile> {
    let json = std::fs::read_to_string(path)?;
    let shown = path.display();
    let unreadable = |e: Error| Error::invalid(format!("'{shown}' is not a profile: {e}"));
    // People write these by hand: comments are fine, and so is any spelling of a name.
    let value: Value = from_lenient(&json).map_err(unreadable)?;
    let profile: TweakProfile =
        serde_json::from_value(pascal_keys(value, &["Options"])).map_err(|e| unreadable(e.into()))?;

    // A profile that parses but applies nothing is the worst outcome: everything reports success
    // and the machine is untouched. The usual reason is a file from before the lists were merged.
    if profile.tweaks.is_empty() {
        let older = contains_ignore_case(&json, "\"persistent\"") || contains_ignore_case(&json, "\"session\"");
        let hint = if older {
            " It looks like an older profile: merge its \"persistent\" and \"session\" lists into a single \
             \"tweaks\" list."
        } else {
            ""
        };
        return Err(Error::invalid(format!(
            "Profile '{}' in '{shown}' lists no tweaks, so applying it would do nothing.{hint}",
            profile.name
        )));
    }
    Ok(profile)
}

/// Every profile in a folder, by order and then by name.
pub fn load_directory(directory: &Path) -> Result<Vec<TweakProfile>> {
    let files = match std::fs::read_dir(directory) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        files => files?,
    };
    let mut profiles = Vec::new();
    for file in files {
        let path = file?.path();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) && path.is_file() {
            profiles.push(load(&path)?);
        }
    }
    profiles.sort_by_cached_key(|p| (p.order, p.name.to_uppercase()));
    Ok(profiles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::TempDir;

    fn write(dir: &TempDir, name: &str, json: &str) -> std::path::PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, json).unwrap();
        path
    }

    fn names(directory: &Path) -> Vec<String> {
        load_directory(directory).unwrap().into_iter().map(|p| p.name).collect()
    }

    #[test]
    fn a_profile_keeps_its_tweaks_and_their_selected_options() {
        let dir = TempDir::new();
        let path = write(
            &dir,
            "good.json",
            r#"{
              // by hand
              "name": "example",
              "Description": "Does a thing.",
              "tweaks": [
                { "tweakId": "a.one" },
                { "tweakId": "a.two", "options": { "level": "balanced" } },
              ]
            }"#,
        );
        let profile = load(&path).unwrap();
        assert_eq!((profile.name.as_str(), profile.description.as_str()), ("example", "Does a thing."));
        assert!(profile.tweaks[0].options.is_empty());
        assert_eq!(profile.tweaks[1].options["level"], "balanced");
    }

    #[test]
    fn a_profile_that_would_apply_nothing_is_refused_and_an_old_one_says_how_to_fix_it() {
        let dir = TempDir::new();
        let empty = write(&dir, "empty.json", r#"{ "name": "empty", "description": null, "tweaks": null }"#);
        let message = load(&empty).unwrap_err().message;
        assert!(message.contains("'empty'") && message.contains("no tweaks"), "{message}");

        let legacy = write(
            &dir,
            "legacy.json",
            r#"{ "name": "legacy", "persistent": [ { "tweakId": "a.one" } ], "trigger": { "executables": ["x"] } }"#,
        );
        let message = load(&legacy).unwrap_err().message;
        assert!(message.contains("older profile") && message.contains("\"tweaks\""), "{message}");
    }

    #[test]
    fn profiles_come_by_order_and_then_by_name() {
        let dir = TempDir::new();
        write(&dir, "mine.json", r#"{ "name": "mine", "tweaks": [ { "tweakId": "a" } ] }"#);
        write(&dir, "theirs.json", r#"{ "name": "theirs", "order": 5, "tweaks": [ { "tweakId": "b" } ] }"#);
        write(&dir, "also.json", r#"{ "name": "Also-mine", "tweaks": [ { "tweakId": "c" } ] }"#);
        write(&dir, "notes.txt", "not a profile");
        assert_eq!(names(dir.path()), ["Also-mine", "mine", "theirs"]);
        assert!(names(&dir.path().join("none")).is_empty());
    }

    #[test]
    fn the_shipped_profiles_load_in_their_order() {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
        assert_eq!(names(&shipped), ["recommended", "security"]);
    }
}
