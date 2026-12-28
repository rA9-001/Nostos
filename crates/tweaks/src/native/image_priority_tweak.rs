use std::collections::BTreeMap;

use nostos_core::tweak::{
    Applicability, Risk, Tweak, TweakChoice, TweakChoiceOption, TweakContext, TweakMetadata, TweakSnapshot, TweakState,
};
use nostos_core::{Error, Result, categories};
use nostos_machine::services::image_priority;
use nostos_machine::services::process_control::ProcessPriorityClass;

use crate::retired_tweak::no_longer_offered;
use crate::snapshots::field;

/// Gave an executable a CPU priority that Windows applies every time it starts. Retired, so what is
/// left is reading and undoing it.
pub struct ImagePriorityTweak {
    metadata: TweakMetadata,
}

impl Default for ImagePriorityTweak {
    fn default() -> Self {
        let option = |id: &str, title: &str, description: &str, recommended| TweakChoiceOption {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            recommended,
        };
        Self {
            // Machine-wide although it is about a program: the value is in HKLM and outlives every
            // process it affects.
            metadata: TweakMetadata {
                id: "process.persistent-priority".into(),
                title: "Always start a game at a higher priority".into(),
                summary: "Records a CPU priority for the game's executable that Windows applies every time it \
                          launches, so it does not have to be set again after each restart."
                    .into(),
                category: categories::PERFORMANCE,
                takes_target_process: Some(true),
                risk: Risk::Moderate,
                tags: ["priority", "ifeo", "persistent", "startup"].map(Into::into).to_vec(),
                choices: vec![TweakChoice {
                    id: "priority".into(),
                    title: "Scheduling priority".into(),
                    description: "Where the game sits in the scheduler's queue relative to everything else running, \
                                  from the moment it starts."
                        .into(),
                    default_option: "abovenormal".into(),
                    options: vec![
                        option(
                            "abovenormal",
                            "Above normal",
                            "A gentle nudge ahead of ordinary background work. The safer pick for a permanent \
                             setting, and for a machine you also work on.",
                            true,
                        ),
                        option(
                            "high",
                            "High",
                            "Ahead of essentially everything except the system itself. Worth knowing that a game \
                             which hangs at High is harder to click away from than one at Above normal, and this \
                             setting applies every launch.",
                            false,
                        ),
                    ],
                }],
                ..Default::default()
            },
        }
    }
}

/// The executable this is about: one named outright, or else the program picked in the window.
fn image_name(context: &TweakContext) -> Option<String> {
    let named = context.get_string("exe").filter(|n| !n.trim().is_empty());
    image_priority::normalise_image_name(named.or(context.target_process_name.as_deref())?).ok()
}

/// The images that had a permanent priority when the snapshot was taken, each with its value.
///
/// `None` when the snapshot has no such list, which is not the same as an empty one: empty means
/// there were none and a revert removes them all, missing means nobody knows and it must not.
pub fn captured(snapshot: &TweakSnapshot) -> Result<Option<Vec<(String, u32)>>> {
    // The numbers are signed in the journal, the way .NET reads a DWORD.
    let images: Option<BTreeMap<String, i32>> = field(snapshot, "images")?;
    Ok(images.map(|images| images.into_iter().map(|(image, value)| (image, value as u32)).collect()))
}

/// What turns `current` back into `captured`; no value means the image's entry goes.
pub fn revert_plan<'a>(captured: &'a [(String, u32)], current: &'a [(String, u32)]) -> Vec<(&'a str, Option<u32>)> {
    let value_in = |list: &[(String, u32)], image: &str| {
        list.iter().find(|(i, _)| i.to_lowercase() == image.to_lowercase()).map(|(_, value)| *value)
    };
    // Set after the capture, by this tweak for another game or by anybody else.
    let added = current.iter().filter(|(image, _)| value_in(captured, image).is_none());
    // Changed or removed since, whoever it belongs to.
    let changed = captured.iter().filter(|(image, value)| value_in(current, image) != Some(*value));
    added.map(|(image, _)| (image.as_str(), None)).chain(changed.map(|(i, value)| (i.as_str(), Some(*value)))).collect()
}

impl Tweak for ImagePriorityTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, context: &TweakContext) -> Result<Applicability> {
        Ok(match image_name(context) {
            Some(_) => Applicability::APPLICABLE,
            None => Applicability::no_with_key(
                "notapplicable.noexe",
                "no target executable specified: pick a running program, or pass exe=game.exe",
                &[],
            ),
        })
    }

    fn read(&self, context: &TweakContext) -> Result<TweakState> {
        // Asked about no game in particular, as after a revert: describe the machine.
        let Some(image) = image_name(context) else {
            let mut images: Vec<_> = image_priority::all().into_iter().map(|(image, _)| image).collect();
            images.sort_by_cached_key(|i| i.to_uppercase());
            return Ok(TweakState::unknown(if images.is_empty() {
                "no executable has a permanent priority on this machine".into()
            } else {
                format!("{} executable(s) have a permanent priority: {}", images.len(), images.join(", "))
            }));
        };

        let requested = context.get_string("priority").unwrap_or("abovenormal");
        let desired = ProcessPriorityClass::parse(requested)
            .ok_or_else(|| Error::invalid(format!("Unknown priority class '{requested}'.")))
            .and_then(image_priority::to_ifeo)?;
        let current = image_priority::read(&image)?;
        let shown = match current {
            Some(value) => format!("{image}: always starts at {}", image_priority::describe(value)),
            None => format!("{image}: no permanent priority set (starts at whatever launched it asks for)"),
        };
        Ok(TweakState::new(current == Some(desired), shown))
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        no_longer_offered(&self.metadata.id)
    }

    fn apply(&self, _: &TweakContext) -> Result<()> {
        no_longer_offered(&self.metadata.id)
    }

    /// Puts all of the machine's permanent priorities back. It could be set for several games while
    /// the journal keeps one snapshot, the oldest, so the snapshot is the whole list and undoing it
    /// undoes every game.
    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        let Some(captured) = captured(snapshot)? else {
            context.log.warn(format!(
                "{}: the journal entry has no record of what was set, so there is nothing safe to restore. Remove \
                 the entries under Image File Execution Options by hand if they are unwanted.",
                self.metadata.id
            ));
            return Ok(());
        };
        for (image, value) in revert_plan(&captured, &image_priority::all()) {
            match value {
                Some(value) => image_priority::set(image, value)?,
                None => image_priority::clear(image)?,
            }
        }
        Ok(())
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}

/// Nothing here writes: a mistake would be permanent and machine-wide, so the tests cover what
/// decides what would be written.
#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::test::with;

    #[test]
    fn it_has_to_be_told_which_program_and_is_machine_wide_all_the_same() {
        let tweak = ImagePriorityTweak::default();
        assert!(tweak.metadata().takes_target_process() && tweak.metadata().requires_elevation);

        let refused = tweak.check_applicability(&with(&[])).unwrap();
        assert_eq!(refused.reason_key.as_deref(), Some("notapplicable.noexe"));

        let picked = TweakContext { target_process_name: Some("cs2".into()), ..with(&[("exe", " ")]) };
        assert_eq!(image_name(&picked).as_deref(), Some("cs2.exe"));
        // A selection left over in the window does not win over a name somebody typed.
        let named = TweakContext { target_process_name: Some("cs2".into()), ..with(&[("exe", "valorant.exe")]) };
        assert_eq!(image_name(&named).as_deref(), Some("valorant.exe"));
        assert_eq!(image_name(&with(&[("exe", r"C:\Games\")])), None);
    }

    #[test]
    fn asked_about_no_game_in_particular_it_describes_the_machine() {
        let state = ImagePriorityTweak::default().read(&with(&[])).unwrap();
        assert!(!state.is_applied && state.description.contains("permanent priority"));
    }

    fn list(images: &[(&str, u32)]) -> Vec<(String, u32)> {
        images.iter().map(|(i, v)| (i.to_string(), *v)).collect()
    }

    #[test]
    fn a_revert_restores_the_machine_and_not_only_the_last_game() {
        for (what, captured, current, plan) in [
            (
                "set after the capture",
                &[][..],
                &[("cs2.exe", 6), ("v.exe", 3)][..],
                &[("cs2.exe", None), ("v.exe", None)][..],
            ),
            (
                "somebody else's value",
                &[("theirs.exe", 5)],
                &[("theirs.exe", 3), ("ours.exe", 6)],
                &[("ours.exe", None), ("theirs.exe", Some(5))],
            ),
            ("deleted since", &[("gone.exe", 6)], &[], &[("gone.exe", Some(6))]),
            ("already back", &[("theirs.exe", 5)], &[("theirs.exe", 5)], &[]),
            ("spelt differently", &[("CS2.EXE", 6)], &[("cs2.exe", 6)], &[]),
        ] {
            assert_eq!(revert_plan(&list(captured), &list(current)), plan, "{what}");
        }
    }

    #[test]
    fn an_empty_list_and_no_list_mean_opposite_things() {
        let read = |data: Value| captured(&TweakSnapshot::create("process.persistent-priority", data));
        assert_eq!(read(json!({ "image": "cs2.exe" })).unwrap(), None);
        assert_eq!(read(json!({ "image": null, "images": {} })).unwrap(), Some(Vec::new()));
        assert_eq!(read(json!({ "images": { "cs2.exe": 6 } })).unwrap(), Some(list(&[("cs2.exe", 6)])));
        assert!(read(json!({ "images": { "cs2.exe": "high" } })).is_err());
    }
}
