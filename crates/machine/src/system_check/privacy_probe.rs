//! Reads what the Privacy page judges.
//!
//! Who used the camera, microphone and location comes from the record Windows keeps for Settings'
//! own "recent activity": a key per app, with when it last started and stopped. The settings are
//! read the way Windows resolves them: a policy wins over the user's switch, and a value nobody
//! has written means Windows' default.

use std::path::Path;

use nostos_checks::system_check::privacy_checks::{AppAccess, PrivacyFacts};
use nostos_core::Timestamp;
use nostos_sys::registry::{self, HKCU, HKLM, Key};
use nostos_sys::version::FileVersion;

const CONSENT_STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

pub fn read() -> PrivacyFacts {
    const SYSTEM_POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows\System";
    const PRIVACY: &str = r"Software\Microsoft\Windows\CurrentVersion\Privacy";
    const CONTENT: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
    let user = |key, name| registry::read_dword(HKCU, key, name);
    let machine = |key, name| registry::read_dword(HKLM, key, name);
    PrivacyFacts {
        camera: Some(access("webcam")),
        microphone: Some(access("microphone")),
        location: Some(access("location")),
        advertising_id_on: Some(
            machine(r"SOFTWARE\Policies\Microsoft\Windows\AdvertisingInfo", "DisabledByGroupPolicy") != Some(1)
                && user(r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo", "Enabled") != Some(0),
        ),
        activity_history_on: Some(
            machine(SYSTEM_POLICY, "PublishUserActivities") != Some(0)
                && machine(SYSTEM_POLICY, "UploadUserActivities") != Some(0)
                && user(PRIVACY, "ActivityHistoryEnabled") != Some(0),
        ),
        // The policy if there is one, else what Settings chose. Windows' own default is 3, optional.
        diagnostic_level: machine(r"SOFTWARE\Policies\Microsoft\Windows\DataCollection", "AllowTelemetry")
            .or_else(|| machine(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\DataCollection", "AllowTelemetry"))
            .map_or(Some(3), |level| Some(level as i32)),
        tailored_experiences_on: Some(user(PRIVACY, "TailoredExperiencesWithDiagnosticDataEnabled") != Some(0)),
        suggestions_on: Some(
            user(CONTENT, "SystemPaneSuggestionsEnabled") != Some(0)
                || user(CONTENT, "SubscribedContent-338389Enabled") != Some(0),
        ),
        online_speech_on: Some(
            user(r"Software\Microsoft\Speech_OneCore\Settings\OnlineSpeechPrivacy", "HasAccepted") == Some(1),
        ),
        typing_data_on: Some(
            user(r"Software\Microsoft\InputPersonalization", "RestrictImplicitTextCollection") != Some(1),
        ),
        website_language_on: Some(
            user(r"Control Panel\International\User Profile", "HttpAcceptLanguageOptOut") != Some(1),
        ),
        feedback_requests_on: Some(user(r"Software\Microsoft\Siuf\Rules", "NumberOfSIUFInPeriod") != Some(0)),
    }
}

/// Every app with a record for this capability, Store apps and desktop programs alike.
fn access(capability: &str) -> Vec<AppAccess> {
    let Some(root) = Key::open(HKCU, &format!("{CONSENT_STORE}\\{capability}")) else { return Vec::new() };
    let mut found = Vec::new();
    for name in root.subkeys() {
        let Some(key) = root.subkey(&name) else { continue };
        if name.eq_ignore_ascii_case("NonPackaged") {
            found.extend(key.subkeys().iter().filter_map(|p| record(&key.subkey(p)?, || program_name(p))));
        } else {
            found.extend(record(&key, || package_name(&name)));
        }
    }
    found
}

/// `None` for an app that has never used it, whose name is then not looked up.
fn record(key: &Key, app: impl FnOnce() -> String) -> Option<AppAccess> {
    let start = key.qword("LastUsedTimeStart").filter(|start| *start as i64 > 0)?;
    Some(AppAccess {
        app: app(),
        last_used_utc: Some(Timestamp::from_filetime(start as i64)),
        // A start without an end yet.
        in_use: key.qword("LastUsedTimeStop") == Some(0),
    })
}

/// A program is filed under its path: `C:#Program Files#Discord#Discord.exe`.
pub fn program_name(key: &str) -> String {
    let path = key.replace('#', r"\");
    // The name the program gives itself, "OBS Studio" rather than "obs64", where it has one.
    if let Some(version) = FileVersion::read(&path) {
        let named = ["FileDescription", "ProductName"].into_iter().filter_map(|name| version.string(name));
        if let Some(name) = named.map(|n| n.trim().to_string()).find(|n| (2..=40).contains(&n.chars().count())) {
            return name;
        }
    }
    let file = Path::new(&path).file_stem().map(|stem| stem.to_string_lossy().into_owned());
    file.unwrap_or_else(|| key.into())
}

/// "Microsoft.WindowsCamera_8wekyb3d8bbwe" to "Camera", "Discord_abc" to "Discord".
pub fn package_name(key: &str) -> String {
    /// Windows' own apps whose package names say nothing to a person.
    const KNOWN: [(&str, &str); 7] = [
        ("immersivecontrolpanel", "Settings"),
        ("WindowsCamera", "Camera"),
        ("ScreenSketch", "Snipping Tool"),
        ("WindowsSoundRecorder", "Sound Recorder"),
        ("WindowsMaps", "Maps"),
        ("YourPhone", "Phone Link"),
        ("549981C3F5F10", "Cortana"),
    ];
    let name = key.split('_').next().unwrap_or(key);
    let short = name.rsplit('.').next().filter(|s| !s.is_empty()).unwrap_or(name);
    KNOWN.iter().find(|k| k.0.eq_ignore_ascii_case(short)).map_or(short, |k| k.1).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_get_the_name_a_person_knows() {
        for (key, name) in [
            ("Microsoft.WindowsCamera_8wekyb3d8bbwe", "Camera"),
            ("windows.immersivecontrolpanel_cw5n1h2txyewy", "Settings"),
            ("Discord_abc", "Discord"),
            ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0", "SpotifyMusic"),
            ("Ends.With.Dot._x", "Ends.With.Dot."),
        ] {
            assert_eq!(package_name(key), name);
        }
        assert_eq!(program_name("C:#No such folder#app-1.0#Thing.exe"), "Thing");
        let explorer = nostos_sys::paths::windows().join("explorer.exe").to_string_lossy().replace('\\', "#");
        assert_ne!(program_name(&explorer), "explorer");
    }
}
