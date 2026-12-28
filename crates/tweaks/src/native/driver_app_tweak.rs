use nostos_core::text::strip_prefix_ignore_case;
use nostos_core::tweak::{Applicability, Tweak, TweakContext, TweakMetadata, TweakSnapshot, TweakState};
use nostos_core::{Error, Result, categories};
use nostos_games::nvidia::driver_profiles::{self, BASE_PROFILE_NAME, DriverProfile};
use serde_json::json;

use crate::snapshots::field;

/// A program attached to an NVIDIA driver profile, and the profile itself when it had to be made.
/// This is how a game NVIDIA has never heard of gets settings of its own.
///
/// Undoing it takes the program off, and deletes the profile if this created it and nothing else is
/// attached to it. Settings changed on that profile are changes of their own, and undone first
/// because the journal is undone newest first.
///
/// Programs go by file name alone, never by path: a program can only be in one profile, and a path
/// beside a bare name for the same file is where the driver's own bookkeeping goes wrong.
pub struct DriverAppTweak {
    metadata: TweakMetadata,
    profile: String,
    application: String,
}

/// A name the NVIDIA tab cannot use, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameProblem {
    /// Names the translated reason, under `nvidia.name.`.
    pub key: &'static str,
    /// The English one, for the command line and the log.
    pub message: String,
}

fn problem(key: &'static str, message: impl Into<String>) -> Option<NameProblem> {
    Some(NameProblem { key, message: message.into() })
}

impl DriverAppTweak {
    /// Ids look like `nvidia-app:My Game|mygame.exe`. A file name cannot contain the bar, so the
    /// last one is the separator whatever the profile is called.
    pub const ID_PREFIX: &str = "nvidia-app:";

    /// Set to `true` when the profile is meant to be new. Without it a profile that does not exist
    /// is refused, so a typo cannot quietly make a second one.
    pub const CREATE_OPTION: &str = "create";

    fn new(profile: &str, application: &str) -> Self {
        Self {
            metadata: TweakMetadata {
                id: Self::id_for(profile, application),
                title: title(profile, application),
                summary: format!(
                    "Attaches {application} to the NVIDIA driver profile '{profile}', creating the profile if asked to."
                ),
                category: categories::PERFORMANCE,
                requires_elevation: false,
                reapplies_on_drift: false,
                tags: vec!["nvidia".into(), "driver-profile".into()],
                ..Default::default()
            },
            profile: profile.into(),
            application: application.into(),
        }
    }

    pub fn owns(tweak_id: &str) -> bool {
        strip_prefix_ignore_case(tweak_id, Self::ID_PREFIX).is_some()
    }

    pub fn id_for(profile: &str, application: &str) -> String {
        format!("{}{profile}|{application}", Self::ID_PREFIX)
    }

    /// The profile and the program an id names.
    pub fn try_parse(tweak_id: &str) -> Option<(&str, &str)> {
        let (profile, application) = strip_prefix_ignore_case(tweak_id, Self::ID_PREFIX)?.rsplit_once('|')?;
        let usable = Self::check_application(application).is_none() && Self::check_profile(profile).is_none();
        usable.then_some((profile, application))
    }

    pub fn try_create(tweak_id: &str) -> Option<Self> {
        Self::try_parse(tweak_id).map(|(profile, application)| Self::new(profile, application))
    }

    pub fn title_for(tweak_id: &str) -> Option<String> {
        Self::try_parse(tweak_id).map(|(profile, application)| title(profile, application))
    }

    /// Why a name cannot be attached: it has to be a bare file name ending in .exe.
    pub fn check_application(application: &str) -> Option<NameProblem> {
        const FORBIDDEN: [char; 7] = ['"', '<', '>', '|', ':', '*', '?'];
        if application.trim().is_empty() {
            return problem("app.empty", "enter the program's file name, such as mygame.exe");
        }
        if application != application.trim() {
            return problem("app.spaces", "the program's name starts or ends with a space");
        }
        if application.contains(['\\', '/']) {
            return problem("app.folder", "enter the file name only, such as mygame.exe, without a folder");
        }
        if application.contains(|c: char| c < ' ' || FORBIDDEN.contains(&c)) {
            return problem("app.invalid", format!("'{application}' is not a valid file name"));
        }
        let extension = application.len().checked_sub(4).filter(|&at| at > 0).and_then(|at| application.get(at..));
        if !extension.is_some_and(|e| e.eq_ignore_ascii_case(".exe")) {
            return problem("app.notexe", "the program's name has to end in .exe");
        }
        if application.encode_utf16().count() > 255 {
            return problem("app.long", "the program's name is longer than Windows allows");
        }
        None
    }

    /// Why a profile name cannot be used.
    pub fn check_profile(profile: &str) -> Option<NameProblem> {
        if profile.trim().is_empty() {
            return problem("profile.empty", "enter a name for the profile");
        }
        if profile != profile.trim() {
            return problem("profile.spaces", "the profile's name starts or ends with a space");
        }
        if profile.encode_utf16().count() > 2000 {
            return problem("profile.long", "the profile's name is too long");
        }
        None
    }

    fn read_profile(&self) -> Result<Option<DriverProfile>> {
        driver_profiles::read_profile(&self.profile)
    }

    fn no_such_profile(&self) -> String {
        format!("the driver has no profile called '{}'", self.profile)
    }
}

fn title(profile: &str, application: &str) -> String {
    format!("NVIDIA: {application} on '{profile}'")
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl Tweak for DriverAppTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, context: &TweakContext) -> Result<Applicability> {
        if let Some(reason) = driver_profiles::unavailable() {
            return Ok(Applicability::no(reason));
        }
        let Self { profile, application, .. } = self;
        let target = self.read_profile()?;

        // Every game inherits from these, so a program attached to one would be matched for all.
        if target.as_ref().is_some_and(|t| t.is_base || t.is_global) || same(profile, BASE_PROFILE_NAME) {
            return Ok(Applicability::no(format!(
                "programs cannot be attached to '{profile}', which every game already inherits from"
            )));
        }

        Ok(match driver_profiles::profile_of_application(application)? {
            // Already done is not a refusal: the read says so, and the engine reports it.
            Some(owner) if same(&owner, profile) => Applicability::APPLICABLE,
            Some(owner) => Applicability::no(format!(
                "{application} already belongs to the profile '{owner}'. A program can only be in one profile, so \
                 change that profile's settings instead"
            )),
            None => match (context.get_bool(Self::CREATE_OPTION, false), target.is_some()) {
                (true, true) => Applicability::no(format!(
                    "a profile called '{profile}' already exists. Pick it in the list and add the program there"
                )),
                (false, false) => Applicability::no(self.no_such_profile()),
                _ => Applicability::APPLICABLE,
            },
        })
    }

    /// Looks at the one profile only. Which other might have the program is for the applicability
    /// check: it means going through eight thousand of them.
    fn read(&self, _: &TweakContext) -> Result<TweakState> {
        let Self { profile, application, .. } = self;
        Ok(match self.read_profile()? {
            None => TweakState::new(false, format!("there is no profile called '{profile}'")),
            Some(found) if found.applications.iter().any(|a| same(a, application)) => {
                TweakState::new(true, format!("{application} is attached to '{profile}'"))
            }
            Some(_) => TweakState::new(false, format!("{application} is not attached to '{profile}'")),
        })
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        let data = json!({
            "profile": self.profile,
            "application": self.application,
            // Undoing this only ever deletes a profile that was not there before it.
            "profileExisted": self.read_profile()?.is_some(),
        });
        Ok(TweakSnapshot::create(&self.metadata.id, data))
    }

    fn apply(&self, context: &TweakContext) -> Result<()> {
        let Self { profile, application, metadata } = self;
        let create = self.read_profile()?.is_none();
        if create && !context.get_bool(Self::CREATE_OPTION, false) {
            return Err(Error::other(self.no_such_profile()));
        }
        driver_profiles::attach_application(profile, application, create)?;
        let done = if create { "created the profile and attached" } else { "attached" };
        context.log.info(format!("{}: {done} {application}", metadata.id));
        Ok(())
    }

    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        // A snapshot that does not say is read the cautious way: the other one deletes a profile.
        let existed = field(snapshot, "profileExisted")?.unwrap_or(true);
        driver_profiles::detach_application(&self.profile, &self.application, !existed)?;
        let profile = if existed { "" } else { " and removed the profile if empty" };
        context.log.info(format!("{}: detached {}{profile}", self.metadata.id, self.application));
        Ok(())
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::nvidia_changes;

    #[test]
    fn an_id_round_trips_even_when_the_profile_name_has_a_bar() {
        let id = DriverAppTweak::id_for("Foo | Bar", "game.exe");
        assert_eq!(id, "nvidia-app:Foo | Bar|game.exe");
        assert_eq!(DriverAppTweak::try_parse(&id), Some(("Foo | Bar", "game.exe")));
        assert_eq!(nvidia_changes::title_for(&id).unwrap(), "NVIDIA: game.exe on 'Foo | Bar'");

        let tweak = nvidia_changes::try_create(&id).unwrap();
        assert_eq!(tweak.metadata().id, id);
        assert!(!tweak.metadata().reapplies_on_drift && !tweak.metadata().requires_elevation);
    }

    #[test]
    fn something_that_is_not_a_program_id_does_not_resolve_as_one() {
        for id in [
            "nvidia-app:",
            "nvidia-app:My Game",
            "nvidia-app:My Game|",
            "nvidia-app:|game.exe",
            "nvidia-app:My Game|C:/Games/game.exe",
            "nvidia-app:My Game|game",
            "nvidia:My Game:1057EB71",
        ] {
            assert!(DriverAppTweak::try_create(id).is_none(), "{id}");
        }
    }

    #[test]
    fn only_a_bare_exe_file_name_can_be_attached() {
        for (name, problem) in [
            ("game.exe", None),
            ("Game Launcher.EXE", None),
            ("é.exe", None),
            ("", Some("app.empty")),
            (" game.exe", Some("app.spaces")),
            (r"C:\Games\game.exe", Some("app.folder")),
            ("bin/game.exe", Some("app.folder")),
            ("ga*me.exe", Some("app.invalid")),
            ("game", Some("app.notexe")),
            ("gameé", Some("app.notexe")),
            (".exe", Some("app.notexe")),
        ] {
            assert_eq!(DriverAppTweak::check_application(name).map(|p| p.key), problem, "{name}");
        }
        let long = "x".repeat(252) + ".exe";
        assert_eq!(DriverAppTweak::check_application(&long).unwrap().key, "app.long");
    }

    #[test]
    fn a_profile_needs_a_name_without_stray_spaces() {
        for (name, problem) in [
            ("My Game", None),
            ("Halo: The Master Chief Collection", None),
            ("", Some("profile.empty")),
            ("  ", Some("profile.empty")),
            ("My Game ", Some("profile.spaces")),
        ] {
            assert_eq!(DriverAppTweak::check_profile(name).map(|p| p.key), problem, "{name}");
        }
    }
}
