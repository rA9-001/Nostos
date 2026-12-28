//! Answers "why is this in the list, and what of it is still here?"
//!
//! What puts a program in the list is a registry key rather than the program, and uninstallers
//! do sometimes leave theirs behind. Without this the window can only say that Windows thinks it
//! is installed, which reads as the list being wrong rather than the registry being stale.
//!
//! Every check here is a read. Nothing is opened, started or changed.

use nostos_core::text::strip_prefix_ignore_case;
use nostos_sys::registry::HKCU;
use nostos_sys::{paths, process};

use super::app_removal::{self, is_same_key};
use super::installed_apps::{AppSource, InstalledApp, PACKAGE_REPOSITORY, uninstall_key};
use super::leftovers::{self, Leftover, LeftoverKind};
use crate::files;

/// One thing a program's registration claims about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceItem {
    /// The entry that puts it in the list at all.
    Registration,
    InstallFolder,
    Uninstaller,
    Icon,
}

/// What a removable thing is, which decides how it is taken away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovableKind {
    /// Goes to the Recycle Bin.
    Folder,
    /// Exported to a .reg file, then removed.
    RegistryKey,
    /// Goes to the Recycle Bin.
    File,
}

/// One thing belonging to a program that could be taken away on its own.
#[derive(Clone, Debug, PartialEq)]
pub struct RemovableItem {
    pub kind: RemovableKind,
    pub path: String,
    pub size_bytes: i64,
    pub holds_user_data: bool,
    /// The entry that puts the row in the list: the only item whose removal makes the row go.
    pub is_registration: bool,
    /// Outside the reach of the process that read it. Decided at read time, so the panel can say
    /// so before the button is pressed rather than after reg.exe has returned access denied.
    pub needs_admin: bool,
}

/// A claim the registration makes, and whether it is still true.
#[derive(Clone, Debug, PartialEq)]
pub struct AppEvidence {
    pub item: EvidenceItem,
    pub path: String,
    pub present: bool,
}

/// Everything known about why one row is in the list, and what of it is still on the machine.
#[derive(Clone, Debug, PartialEq)]
pub struct AppDetail {
    pub id: String,
    pub name: String,
    /// The registry key or package that causes the row to exist.
    pub registration: String,
    pub evidence: Vec<AppEvidence>,
    pub leftovers: Vec<Leftover>,
    pub removable: Vec<RemovableItem>,
    /// Whether the registration is something this program could remove on its own.
    pub can_forget: bool,
}

impl AppDetail {
    /// Recorded paths that are no longer there.
    pub fn missing_count(&self) -> usize {
        self.evidence.iter().filter(|e| !e.present).count()
    }

    /// Recorded paths, not counting the registration itself.
    pub fn checked_count(&self) -> usize {
        self.evidence.iter().filter(|e| e.item != EvidenceItem::Registration).count()
    }

    /// Nothing the entry points at still exists: the row describes something that is not there.
    /// Stated as an observation; what to do about it is the reader's decision.
    pub fn nothing_left(&self) -> bool {
        self.checked_count() > 0 && self.missing_count() == self.checked_count()
    }

    pub fn leftover_bytes(&self) -> i64 {
        self.leftovers.iter().map(|l| l.size_bytes).sum()
    }

    /// Removing the registration itself is out of reach without administrator rights.
    pub fn forget_needs_admin(&self) -> bool {
        self.removable.iter().any(|i| i.is_registration && i.needs_admin)
    }
}

/// Reads the machine for one program. Safe to call on any thread. `elevated` is whether the
/// caller could write machine-wide state; `None` asks.
pub fn for_app(app: &InstalledApp, elevated: Option<bool>) -> AppDetail {
    let elevated = elevated.unwrap_or_else(process::is_elevated);
    let registration = registration(app);
    let mut evidence =
        vec![AppEvidence { item: EvidenceItem::Registration, path: registration.clone(), present: true }];

    if let Some(folder) = app.install_location.as_deref().filter(|f| !f.is_empty()) {
        let present = files::folder_exists(folder);
        evidence.push(AppEvidence { item: EvidenceItem::InstallFolder, path: folder.into(), present });
    }
    if let Some(command) = app_removal::command_for(app).filter(|c| !c.file.is_empty()) {
        let path = resolve(&command.file);
        let present = files::file_exists(&path);
        evidence.push(AppEvidence { item: EvidenceItem::Uninstaller, path, present });
    }
    if let Some(icon) = app.icon_path.as_deref().filter(|i| !i.is_empty()) {
        let present = files::file_exists(icon);
        evidence.push(AppEvidence { item: EvidenceItem::Icon, path: icon.into(), present });
    }

    // The scan finds the registration too, being a key under the program's name. Shown in both
    // places it would read as two things to deal with.
    let mut leftovers = leftovers::scan(app);
    leftovers.retain(|l| !is_same_key(&l.path, &registration));

    let can_forget = can_forget(app);
    let removable = removables(&evidence, &leftovers, &registration, can_forget, elevated);
    AppDetail { id: app.id.clone(), name: app.name.clone(), registration, evidence, leftovers, removable, can_forget }
}

/// Everything belonging to this program that could be taken away, one item at a time, in the
/// order somebody would want to work through them: what was found on disk, then the recorded
/// icon, then the registration, which takes the row and this list with it.
///
/// The icon earns its place because a stale entry often points at a file under the publisher's
/// folder (Riot keeps a game's icon in ProgramData\Riot Games\Metadata), which the leftover scan
/// rightly does not propose. The uninstaller is deliberately not offered: deleting it strands a
/// program that is still installed with no supported way to remove it.
fn removables(
    evidence: &[AppEvidence],
    leftovers: &[Leftover],
    registration: &str,
    can_forget: bool,
    elevated: bool,
) -> Vec<RemovableItem> {
    let item = |kind, path: &str| RemovableItem {
        kind,
        path: path.to_string(),
        size_bytes: 0,
        holds_user_data: false,
        is_registration: false,
        needs_admin: !elevated && is_machine_wide(path),
    };
    let mut items: Vec<RemovableItem> = leftovers
        .iter()
        .map(|l| RemovableItem {
            size_bytes: l.size_bytes,
            holds_user_data: l.holds_user_data,
            ..item(
                if l.kind == LeftoverKind::Folder { RemovableKind::Folder } else { RemovableKind::RegistryKey },
                &l.path,
            )
        })
        .collect();

    if let Some(icon) = evidence.iter().find(|e| e.item == EvidenceItem::Icon && e.present) {
        // Offering a file and the folder containing it is offering the same removal twice.
        let path = files::backslashed(&icon.path);
        let covered =
            items.iter().any(|i| i.kind == RemovableKind::Folder && files::below(&path, &files::backslashed(&i.path)));
        if !covered {
            let size_bytes = std::fs::metadata(&icon.path).map_or(0, |m| m.len() as i64);
            items.push(RemovableItem { size_bytes, ..item(RemovableKind::File, &icon.path) });
        }
    }
    if can_forget {
        items.push(RemovableItem { is_registration: true, ..item(RemovableKind::RegistryKey, registration) });
    }
    items
}

/// Whether removing this needs rights an ordinary account does not have, from the path alone:
/// HKLM, and the machine-wide folders. It errs towards saying nothing; claiming rights are needed
/// when they are not teaches somebody to restart the program elevated out of habit.
pub fn is_machine_wide(path: &str) -> bool {
    if ["HKLM", "HKEY_LOCAL_MACHINE", "HKCR", "HKEY_CLASSES_ROOT"]
        .iter()
        .any(|hive| strip_prefix_ignore_case(path, hive).is_some())
    {
        return true;
    }
    let path = files::backslashed(path);
    [paths::program_files(), paths::program_files_x86(), paths::program_data(), paths::windows()]
        .into_iter()
        .map(files::text)
        .any(|folder| !folder.is_empty() && files::below(&path, &folder))
}

/// The exact thing that puts this row in the list, written out in full, so that it can be pasted
/// into regedit and looked at.
pub fn registration(app: &InstalledApp) -> String {
    let key = app.key();
    match (uninstall_key(app.source), app.source) {
        (Some((HKCU, path)), _) => format!("HKEY_CURRENT_USER\\{path}\\{key}"),
        (Some((_, path)), _) => format!("HKEY_LOCAL_MACHINE\\{path}\\{key}"),
        (None, AppSource::Store) => format!("HKEY_CURRENT_USER\\{PACKAGE_REPOSITORY}\\{key}"),
        _ => app.install_location.clone().unwrap_or_else(|| key.to_string()),
    }
}

/// Whether the registration is a note about a program rather than the program itself. A Store
/// package or a scoop folder is the installed thing, and forgetting it would only hide it.
pub fn can_forget(app: &InstalledApp) -> bool {
    uninstall_key(app.source).is_some()
}

/// An uninstall command's executable as a full path. "MsiExec.exe /X{...}" is the commonest
/// uninstall string on any machine, and Windows resolves such names against the search path;
/// checked as they stand, every MSI product would be reported as missing its uninstaller.
pub fn resolve(file: &str) -> String {
    if files::is_rooted(file) {
        return file.to_string();
    }
    let system = files::text(paths::system32());
    let search = std::env::var("PATH").unwrap_or_default();
    std::iter::once(system.as_str())
        .chain(search.split(';'))
        .filter(|folder| !folder.is_empty())
        .map(|folder| files::join(folder, file))
        .find(|candidate| files::file_exists(candidate))
        .unwrap_or_else(|| file.to_string())
}

#[cfg(test)]
mod tests {
    use super::super::leftovers::tests::app;
    use super::*;
    use crate::testing::Folder;

    fn widget(source: AppSource) -> InstalledApp {
        app("Contoso Widget", "Contoso", source)
    }

    fn with(uninstall: &str, icon: Option<&str>) -> InstalledApp {
        InstalledApp {
            uninstall_command: Some(uninstall.into()),
            icon_path: icon.map(String::from),
            ..widget(AppSource::Machine)
        }
    }

    /// A file that is certainly there.
    fn real() -> String {
        files::text(paths::current_exe())
    }

    #[test]
    fn the_registration_is_written_out_in_full_so_it_can_be_looked_at() {
        for (id, source, expected) in [
            (
                "user:Riot Game tft.live",
                AppSource::User,
                r"HKEY_CURRENT_USER\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Riot Game tft.live",
            ),
            (
                "machine32:Widget",
                AppSource::Machine32,
                r"HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Widget",
            ),
            (
                "machine:Widget",
                AppSource::Machine,
                r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Widget",
            ),
        ] {
            assert_eq!(registration(&InstalledApp { id: id.into(), source, ..Default::default() }), expected);
        }
    }

    #[test]
    fn missing_paths_are_counted_and_only_an_entry_with_none_left_is_called_a_leftover() {
        let real = real();
        let gone = r"C:\ProgramData\Contoso\Metadata\gone.ico";
        for (app, missing, checked, nothing_left) in [
            (with(r"C:\Riot Games\Riot Client\gone.exe --uninstall-product=tft", Some(gone)), 2, 2, true),
            (with(&format!("\"{real}\" --uninstall-product=tft"), Some(gone)), 1, 2, false),
            (with(&format!("\"{real}\" /S"), Some(&real)), 0, 2, false),
            (widget(AppSource::Machine), 0, 0, false),
        ] {
            let detail = for_app(&app, None);
            assert_eq!((detail.missing_count(), detail.checked_count()), (missing, checked), "{:?}", detail.evidence);
            assert_eq!(detail.nothing_left(), nothing_left);
        }
    }

    #[test]
    fn an_uninstaller_named_without_a_path_is_not_reported_as_missing() {
        let detail = for_app(&with("MsiExec.exe /X{ad8a2fa1-06e7-4b0d-927d-6e54b3d31028}", None), None);
        let uninstaller = detail.evidence.iter().find(|e| e.item == EvidenceItem::Uninstaller).unwrap();
        assert!(uninstaller.present && files::is_rooted(&uninstaller.path), "{uninstaller:?}");
    }

    #[test]
    fn the_registration_is_the_last_thing_offered_and_only_where_there_is_one() {
        for (source, forgettable) in [
            (AppSource::Machine, true),
            (AppSource::Machine32, true),
            (AppSource::User, true),
            (AppSource::Store, false),
            (AppSource::Scoop, false),
            (AppSource::Chocolatey, false),
        ] {
            let detail = for_app(&widget(source), None);
            assert_eq!(detail.can_forget, forgettable);
            let registrations: Vec<_> = detail.removable.iter().filter(|i| i.is_registration).collect();
            assert_eq!(registrations.len(), usize::from(forgettable));
            if forgettable {
                let last = detail.removable.last().unwrap();
                assert!(last.is_registration && last.kind == RemovableKind::RegistryKey);
                assert_eq!(last.path, detail.registration);
            }
        }
    }

    #[test]
    fn an_icon_outside_the_programs_own_folder_can_be_cleared_up_and_the_uninstaller_cannot() {
        let root = Folder::new();
        let icon = root.file("contoso.ico", 128);
        let detail = for_app(&with(&format!("\"{}\" /S", real()), Some(&icon)), None);
        let file: Vec<_> = detail.removable.iter().filter(|i| i.kind == RemovableKind::File).collect();
        assert_eq!((file.len(), file[0].path.as_str(), file[0].size_bytes), (1, icon.as_str(), 128));
        assert!(!detail.removable.iter().any(|i| files::same(&i.path, &real())));

        let gone = for_app(&with("x.exe", Some(r"C:\ProgramData\Contoso\Metadata\gone.ico")), None);
        assert!(!gone.removable.iter().any(|i| i.kind == RemovableKind::File));
    }

    #[test]
    fn an_icon_inside_a_folder_already_offered_is_not_offered_again() {
        let root = Folder::new();
        let icon = root.file(r"Widget\widget.ico", 8).replace('\\', "/");
        let app = InstalledApp { install_location: Some(root.path("Widget")), ..with("x.exe", Some(&icon)) };
        let kinds: Vec<_> = for_app(&app, None).removable.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, [RemovableKind::Folder, RemovableKind::RegistryKey]);
    }

    #[test]
    fn what_an_ordinary_account_cannot_remove_is_known_from_the_path() {
        for (path, machine_wide) in [
            (r"HKLM\SOFTWARE\Contoso", true),
            (r"hkey_local_machine\software\contoso", true),
            (r"C:\Program Files\Contoso", true),
            ("C:/ProgramData/Contoso/Metadata", true),
            (r"HKCU\SOFTWARE\Contoso", false),
            (r"HKEY_CURRENT_USER\SOFTWARE\Contoso", false),
            (r"C:\Users\Someone\AppData\Local\Contoso", false),
            (r"D:\Games\Contoso", false),
        ] {
            assert_eq!(is_machine_wide(path), machine_wide, "{path}");
        }
        for (source, elevated, needs_admin) in
            [(AppSource::Machine, false, true), (AppSource::Machine, true, false), (AppSource::User, false, false)]
        {
            assert_eq!(for_app(&widget(source), Some(elevated)).forget_needs_admin(), needs_admin);
        }
    }
}
