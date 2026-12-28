//! Everything installed on this machine, from every source that can be enumerated.
//!
//! Windows has no single honest list of this. Settings shows Store packages and per-user
//! installs; Programs and Features shows machine-wide Win32 and hides Store packages; neither
//! shows what scoop or Chocolatey put there. What cannot be enumerated is a program that was
//! never installed: a game unzipped into D:\Games registered nothing.

use std::collections::HashSet;

use nostos_core::text::{contains_ignore_case, strip_prefix_ignore_case};
use nostos_core::time::days_from_civil;
use nostos_sys::paths;
use nostos_sys::registry::{HKCU, HKLM, Hive, Key};
use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringEx, NORM_IGNORECASE, SORT_STRINGSORT};
use windows::core::PCWSTR;

use super::installed_version::Version;
use super::{indirect_string, msi_products};
use crate::{files, walk};

/// Where an installed program was found. Determines how it is removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AppSource {
    /// HKLM Uninstall, 64-bit view. Installed for everyone.
    #[default]
    Machine,
    /// HKLM Uninstall as a 32-bit program sees it. Also installed for everyone.
    Machine32,
    /// HKCU Uninstall. Installed for this account only: Discord, most launchers.
    User,
    /// An MSIX package: the Store, and anything else packaged.
    Store,
    /// Installed by scoop, into the user's own scoop directory.
    Scoop,
    /// Installed by Chocolatey, into ProgramData.
    Chocolatey,
}

/// One program on this machine.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstalledApp {
    /// Stable across a refresh and unique across sources, because it is what the window sends
    /// back when somebody asks to remove something. Built from the source and the key or package
    /// name, never from the display name, which two programs may share.
    pub id: String,
    pub name: String,
    pub source: AppSource,
    pub publisher: Option<String>,
    pub version: Option<String>,
    pub install_location: Option<String>,
    /// The program's own uninstaller. `None` for sources that do not use one.
    pub uninstall_command: Option<String>,
    /// The same with its own silent switches, when the installer author supplied one.
    pub quiet_uninstall_command: Option<String>,
    pub icon_path: Option<String>,
    /// The registry's EstimatedSize, 0 where absent. A hint, never used for arithmetic.
    pub size_bytes: i64,
    /// Year, month, day.
    pub installed_on: Option<(i32, u32, u32)>,
}

impl InstalledApp {
    /// True when removing this needs administrator rights.
    pub fn is_machine_wide(&self) -> bool {
        matches!(self.source, AppSource::Machine | AppSource::Machine32 | AppSource::Chocolatey)
    }

    /// True when this can be removed without the user answering an installer's questions.
    pub fn can_remove_silently(&self) -> bool {
        matches!(self.source, AppSource::Store | AppSource::Scoop)
            || self.quiet_uninstall_command.as_deref().is_some_and(|q| !q.is_empty())
            || self.msi_product_code().is_some()
    }

    /// The MSI product code, when the uninstall command is an MsiExec call. It is the one case
    /// where a silent removal can be constructed even though the installer author never supplied
    /// one, because Windows Installer documents how.
    pub fn msi_product_code(&self) -> Option<&str> {
        let command = self.uninstall_command.as_deref().filter(|c| contains_ignore_case(c, "msiexec"))?;
        let open = command.find('{')?;
        let code = &command[open..=open + command[open..].find('}')?];
        msi_products::guid_digits(code).map(|_| code)
    }

    /// The registry key or package name this was built from.
    pub(crate) fn key(&self) -> &str {
        self.id.split_once(':').map_or(self.id.as_str(), |(_, key)| key)
    }
}

const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const UNINSTALL_KEY_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
pub(crate) const PACKAGE_REPOSITORY: &str =
    r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

/// The hive and key a registered program's entry is in.
pub(crate) fn uninstall_key(source: AppSource) -> Option<(Hive, &'static str)> {
    match source {
        AppSource::Machine => Some((HKLM, UNINSTALL_KEY)),
        AppSource::Machine32 => Some((HKLM, UNINSTALL_KEY_32)),
        AppSource::User => Some((HKCU, UNINSTALL_KEY)),
        _ => None,
    }
}

/// Everything, sorted by name, with duplicates across the two HKLM views merged.
pub fn list() -> Vec<InstalledApp> {
    let mut found = Vec::with_capacity(256);
    from_uninstall_key(AppSource::Machine, "machine", &mut found);
    from_uninstall_key(AppSource::Machine32, "machine32", &mut found);
    from_uninstall_key(AppSource::User, "user", &mut found);
    from_packages(&mut found);
    from_scoop(&mut found);
    from_chocolatey(&mut found);
    deduplicate(found)
}

/// Finds one app by the id the window sent back.
///
/// The machine is read afresh rather than a cached list being trusted, because this is the
/// security boundary for removal: anything that is not currently an installed program is refused.
pub fn find(id: &str) -> Option<InstalledApp> {
    list().into_iter().find(|a| files::same(&a.id, id))
}

/// Merges the entries that are the same program seen twice: in both HKLM views, or installed for
/// this user as well as machine-wide. Matched on name and version, because the key name is
/// exactly what differs. The machine-wide one, found first, wins: that is the install that has to
/// go to be rid of it.
fn deduplicate(mut found: Vec<InstalledApp>) -> Vec<InstalledApp> {
    let mut seen = HashSet::with_capacity(found.len());
    found.retain(|a| seen.insert((a.name.to_lowercase(), a.version.clone().unwrap_or_default().to_lowercase())));

    let mut named: Vec<(Vec<u16>, InstalledApp)> =
        found.into_iter().map(|a| (a.name.encode_utf16().collect(), a)).collect();
    named.sort_by(|(a, app), (b, other)| {
        // By this user's language, where Ä sorts beside A.
        let order =
            unsafe { CompareStringEx(PCWSTR::null(), NORM_IGNORECASE | SORT_STRINGSORT, a, b, None, None, None) };
        order.0.cmp(&CSTR_EQUAL.0).then(app.source.cmp(&other.source))
    });
    named.into_iter().map(|(_, app)| app).collect()
}

// ------------------------------------------------------------------ Win32

fn from_uninstall_key(source: AppSource, prefix: &str, found: &mut Vec<InstalledApp>) {
    let Some(root) = uninstall_key(source).and_then(|(hive, path)| Key::open(hive, path)) else { return };
    for name in root.subkeys() {
        let Some(key) = root.subkey(&name) else { continue };
        let read = |value: &str| key.string_expanded(value).filter(|t| !t.is_empty());
        let Some(display) = read("DisplayName") else { continue };

        // Windows' own rule for what Programs and Features shows, which is what turns some 300
        // keys into the programs a person would recognise: no system components, and no updates of
        // something else.
        if key.dword("SystemComponent") == Some(1)
            || read("ParentKeyName").is_some()
            || read("ParentDisplayName").is_some()
            || read("ReleaseType")
                .is_some_and(|r| matches!(r.as_str(), "Update" | "Security Update" | "Hotfix" | "ServicePack"))
        {
            continue;
        }

        found.push(InstalledApp {
            id: format!("{prefix}:{name}"),
            name: display.trim().to_string(),
            source,
            publisher: read("Publisher"),
            version: read("DisplayVersion"),
            install_location: read("InstallLocation").map(|l| files::trimmed(l.trim()).to_string()),
            uninstall_command: read("UninstallString"),
            quiet_uninstall_command: read("QuietUninstallString"),
            icon_path: icon_from(read("DisplayIcon").as_deref()),
            // In kilobytes, and absent more often than not.
            size_bytes: i64::from(key.dword("EstimatedSize").unwrap_or(0)) * 1024,
            installed_on: parse_install_date(read("InstallDate").as_deref()),
        });
    }
}

/// DisplayIcon is a path, sometimes with a resource index after a comma. A path may contain a
/// comma of its own, so only a trailing `,<digits>` is an index.
pub fn icon_from(display_icon: Option<&str>) -> Option<String> {
    let mut path = display_icon?.trim().trim_matches('"');
    if let Some((before, index)) = path.rsplit_once(',') {
        let digits = index.strip_prefix('-').unwrap_or(index);
        if !before.is_empty() && !index.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            path = before;
        }
    }
    let path = path.trim().trim_matches('"');
    (!path.is_empty()).then(|| path.to_string())
}

/// InstallDate is "yyyyMMdd", when it is there at all and when it is not garbage.
pub fn parse_install_date(raw: Option<&str>) -> Option<(i32, u32, u32)> {
    let raw = raw.filter(|r| r.len() == 8 && r.bytes().all(|b| b.is_ascii_digit()))?;
    let date = (raw[..4].parse().ok()?, raw[4..6].parse().ok()?, raw[6..].parse().ok()?);
    let (year, month, day) = date;
    let next = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    let valid = year > 0
        && (1..=12).contains(&month)
        && day > 0
        && days_from_civil(year, month, day) < days_from_civil(next.0, next.1, 1);
    valid.then_some(date)
}

// ------------------------------------------------------------------ MSIX

fn from_packages(found: &mut Vec<InstalledApp>) {
    let Some(root) = Key::open(HKCU, PACKAGE_REPOSITORY) else { return };
    let mut packages = Vec::new();
    for full_name in root.subkeys() {
        if is_framework(&full_name) {
            continue;
        }
        let Some(key) = root.subkey(&full_name) else { continue };
        let Some(folder) = key.string_expanded("PackageRootFolder").filter(|f| !f.is_empty()) else { continue };
        // The Windows shell itself: the Start menu, the file picker, the lock screen. Removing one
        // breaks the machine in a way no uninstaller offers to.
        if contains_ignore_case(&folder, r"\Windows\SystemApps\") {
            continue;
        }
        packages.push((full_name, folder, key.string_expanded("DisplayName")));
    }

    // Opening a package's resource index is the slow part of the whole list, and waits on the
    // disk rather than the processor.
    let share = packages.len().div_ceil(8).max(4);
    std::thread::scope(|scope| {
        let threads: Vec<_> =
            packages.chunks(share).map(|chunk| scope.spawn(|| chunk.iter().map(package).collect::<Vec<_>>())).collect();
        found.extend(threads.into_iter().flat_map(|t| t.join().unwrap_or_default()));
    });
}

fn package((full_name, folder, stored): &(String, String, Option<String>)) -> InstalledApp {
    InstalledApp {
        id: format!("store:{full_name}"),
        name: package_display_name(full_name, stored.as_deref()),
        source: AppSource::Store,
        publisher: publisher_from(full_name),
        version: version_from(full_name),
        install_location: Some(folder.clone()),
        ..Default::default()
    }
}

/// A shared runtime rather than something a person installed. Several apps depend on one, and
/// removing it breaks whatever still needs it.
pub fn is_framework(package_full_name: &str) -> bool {
    [
        ".VCLibs.",
        ".NET.Native.",
        "Microsoft.WindowsAppRuntime",
        "Microsoft.UI.Xaml",
        "Microsoft.Services.Store.Engagement",
        "Microsoft.Advertising.Xaml",
    ]
    .iter()
    .any(|marker| contains_ignore_case(package_full_name, marker))
}

/// The name a person would recognise. A stored name is often an unresolved resource reference;
/// when Windows cannot resolve it, "Microsoft.AV1VideoExtension" becomes "AV1 Video Extension",
/// which beats a row that reads "ms-resource:AppName".
pub fn package_display_name(package_full_name: &str, stored: Option<&str>) -> String {
    let identity = identity(package_full_name);
    let Some(stored) = stored.filter(|s| !s.is_empty()) else { return humanise(identity) };
    if strip_prefix_ignore_case(stored, "ms-resource:").is_none() && !stored.starts_with("@{") {
        return stored.to_string();
    }
    indirect_string::resolve(package_full_name, identity, stored).unwrap_or_else(|| humanise(identity))
}

fn identity(package_full_name: &str) -> &str {
    package_full_name.split('_').next().unwrap_or_default()
}

/// "Microsoft.AV1VideoExtension" -> "AV1 Video Extension".
pub fn humanise(identity: &str) -> String {
    let last: Vec<char> = identity.rsplit('.').next().unwrap_or_default().chars().collect();
    let mut text = String::with_capacity(last.len() + 8);
    for (i, &c) in last.iter().enumerate() {
        // A capital starts a new word after a small letter, or when it is the last of a run and a
        // small letter follows, so "AV1Video" splits once and not three times.
        let starts_word = i > 0
            && c.is_uppercase()
            && (!last[i - 1].is_uppercase() || last.get(i + 1).is_some_and(|next| next.is_lowercase()));
        if starts_word {
            text.push(' ');
        }
        text.push(c);
    }
    text
}

fn publisher_from(package_full_name: &str) -> Option<String> {
    identity(package_full_name).split_once('.').map(|(p, _)| p).filter(|p| !p.is_empty()).map(String::from)
}

fn version_from(package_full_name: &str) -> Option<String> {
    package_full_name.split('_').nth(1).filter(|v| Version::parse(v).is_some()).map(String::from)
}

// ------------------------------------------------------------------ package managers

fn from_scoop(found: &mut Vec<InstalledApp>) {
    let root = files::text(paths::user_profile().join(r"scoop\apps"));
    found.extend(walk::subfolders(&root).into_iter().map(|folder| InstalledApp {
        id: format!("scoop:{}", files::name_of(&folder)),
        name: files::name_of(&folder).to_string(),
        source: AppSource::Scoop,
        // scoop keeps a "current" junction pointing at the version in use.
        version:
            walk::subfolders(&folder).iter().map(|v| files::name_of(v)).find(|v| *v != "current").map(String::from),
        install_location: Some(folder),
        ..Default::default()
    }));
}

fn from_chocolatey(found: &mut Vec<InstalledApp>) {
    let root = files::text(paths::program_data().join(r"chocolatey\lib"));
    found.extend(walk::subfolders(&root).into_iter().map(|folder| InstalledApp {
        id: format!("choco:{}", files::name_of(&folder)),
        name: files::name_of(&folder).to_string(),
        source: AppSource::Chocolatey,
        install_location: Some(folder),
        ..Default::default()
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_with_an_unresolvable_name_still_gets_a_readable_one() {
        for (identity, expected) in [
            ("Microsoft.AV1VideoExtension", "AV1 Video Extension"),
            ("Microsoft.WindowsCalculator", "Windows Calculator"),
            ("Contoso.Widget", "Widget"),
        ] {
            assert_eq!(humanise(identity), expected);
        }
        assert_eq!(package_display_name("Contoso.Widget_1.0_x64__x", None), "Widget");
        assert_eq!(package_display_name("Contoso.Widget_1.0_x64__x", Some("ms-resource:Name")), "Widget");
        assert_eq!(package_display_name("Contoso.Widget_1.0_x64__x", Some("My Widget")), "My Widget");
    }

    #[test]
    fn an_icon_path_keeps_its_commas_and_loses_only_the_resource_index() {
        for (raw, expected) in [
            (r"C:\Program Files\Thing\app.exe,0", Some(r"C:\Program Files\Thing\app.exe")),
            (r#""C:\Program Files\Thing\app.exe",-1"#, Some(r"C:\Program Files\Thing\app.exe")),
            (r"C:\Program Files\Thing\app.exe", Some(r"C:\Program Files\Thing\app.exe")),
            (r"C:\One, Two\app.exe", Some(r"C:\One, Two\app.exe")),
            ("", None),
        ] {
            assert_eq!(icon_from(Some(raw)).as_deref(), expected);
        }
    }

    #[test]
    fn an_install_date_is_read_when_it_is_there_and_never_invented() {
        assert_eq!(parse_install_date(Some("20240115")), Some((2024, 1, 15)));
        assert_eq!(parse_install_date(Some("20240229")), Some((2024, 2, 29)));
        for raw in [None, Some(""), Some("not a date"), Some("00000000"), Some("20230229"), Some("20241301")] {
            assert_eq!(parse_install_date(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn shared_runtimes_are_not_offered_as_things_to_uninstall() {
        for (full_name, framework) in [
            ("Microsoft.VCLibs.140.00_14.0_x64__8wekyb3d8bbwe", true),
            ("Microsoft.NET.Native.Framework.2.2_2.2_x64__8wekyb3d8bbwe", true),
            ("Microsoft.WindowsAppRuntime.1.5_5000.0_x64__8wekyb3d8bbwe", true),
            ("Microsoft.WindowsCalculator_11.0_x64__8wekyb3d8bbwe", false),
            ("9426MICRO-STARINTERNATION.MSICenter_2.0_x64__kzh8wxbdkxb8p", false),
        ] {
            assert_eq!(is_framework(full_name), framework, "{full_name}");
        }
    }

    #[test]
    fn a_packages_publisher_and_version_come_out_of_its_name() {
        let name = "Contoso.Widget_1.2.3.0_x64__abc";
        assert_eq!(
            (publisher_from(name).as_deref(), version_from(name).as_deref()),
            (Some("Contoso"), Some("1.2.3.0"))
        );
        assert_eq!((publisher_from("Widget"), version_from("Widget")), (None, None));
    }

    #[test]
    fn one_program_seen_twice_is_one_row_and_the_machine_wide_one_wins() {
        let app = |id: &str, name: &str, source| InstalledApp {
            id: id.into(),
            name: name.into(),
            source,
            version: Some("1".into()),
            ..Default::default()
        };
        let found = deduplicate(vec![
            app("machine:z", "zebra", AppSource::Machine),
            app("machine32:w", "Widget", AppSource::Machine32),
            app("user:w", "WIDGET", AppSource::User),
            app("user:a", "Ärger", AppSource::User),
            app("user:b", "Bear", AppSource::User),
        ]);
        assert_eq!(
            found.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
            ["user:a", "user:b", "machine32:w", "machine:z"]
        );
    }

    /// Against the real machine, on what is true of any: no row without a name or with another's
    /// id, every id leading back to its row, and no resource reference shown as a name.
    #[test]
    fn the_machine_can_be_enumerated() {
        let all = list();
        let ids: HashSet<_> = all.iter().map(|a| a.id.to_lowercase()).collect();
        assert_eq!(ids.len(), all.len());
        for app in &all {
            assert!(!app.name.trim().is_empty() && !app.key().is_empty(), "{app:?}");
            assert!(!contains_ignore_case(&app.name, "ms-resource") && !app.name.starts_with("@{"), "{app:?}");
        }
        if let Some(last) = all.last() {
            assert_eq!(find(&last.id.to_uppercase()).as_ref(), Some(last));
        }
    }
}
