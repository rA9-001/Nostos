//! Removes a program, and then removes what its uninstaller left behind.
//!
//! The first half runs the program's own uninstaller, the same thing Windows runs. The second is
//! this program's own work: find the folders and registry keys still bearing the program's name,
//! back the keys up, and move everything to the Recycle Bin.
//!
//! **Nothing here deletes.** Folders go to the Recycle Bin, and every registry key is exported to
//! a .reg file before it is removed, so `reg import` puts it back. The matching that finds
//! leftovers is guesswork, and guesswork is only acceptable when being wrong is survivable.
//!
//! This program never elevates itself: an uninstaller that needs administrator rights raises its
//! own prompt, as it would from Programs and Features.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use nostos_core::text::strip_prefix_ignore_case;
use nostos_core::{Cancel, Result, Timestamp};
use nostos_sys::{Handle, process, tool};
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::System::Threading::{GetExitCodeProcess, GetProcessId, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::app_details::{self, RemovableItem, RemovableKind};
use super::app_folder::find_exe;
use super::installed_apps::{self, AppSource, InstalledApp};
use super::leftovers::{self, Leftover, LeftoverKind};
use super::recycle_bin::{self, RecycleResult};
use crate::files;
use crate::processes::Started;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovalStage {
    /// Running the program's own uninstaller, or the package manager's removal.
    Uninstalling,
    /// Looking for what it left behind.
    Scanning,
    /// Moving leftovers to the Recycle Bin and backing up registry keys.
    Sweeping,
    Finished,
}

/// Where a removal has got to, reported as it happens so the window can show it.
#[derive(Clone, Debug, PartialEq)]
pub struct RemovalProgress {
    pub stage: RemovalStage,
    /// The thing being worked on right now, already in words a reader wants.
    pub detail: String,
}

/// What a removal actually did, for the window and for the journal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemovalReport {
    pub app_id: String,
    pub name: String,
    pub uninstaller_ran: bool,
    pub needed_the_user: bool,
    pub folders_recycled: i32,
    pub keys_removed: i32,
    pub bytes_reclaimed: i64,
    /// Leftovers that are still there. A sweep that could not move something says so.
    pub left: Vec<Leftover>,
    pub problems: Vec<String>,
    /// Folders left on purpose, for looking like they hold something the person made.
    pub kept: i32,
}

impl RemovalReport {
    pub fn is_clean(&self) -> bool {
        self.left.is_empty() && self.problems.is_empty()
    }

    fn of(app: &InstalledApp) -> Self {
        Self { app_id: app.id.clone(), name: app.name.clone(), ..Default::default() }
    }

    fn refused(app: &InstalledApp, why: &str) -> Self {
        Self { problems: vec![why.to_string()], ..Self::of(app) }
    }
}

type Progress<'a> = Option<&'a dyn Fn(RemovalProgress)>;

fn report(progress: Progress, stage: RemovalStage, detail: &str) {
    if let Some(progress) = progress {
        progress(RemovalProgress { stage, detail: detail.to_string() });
    }
}

/// Where exported registry keys are kept, so a sweep can be undone.
pub fn backup_directory() -> PathBuf {
    nostos_core::paths::root().join("removed")
}

/// How long to wait for an uninstaller. Some genuinely take minutes, and one that silently opened
/// a dialog on another desktop would otherwise hold the window forever.
const UNINSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// How long what an uninstaller started may take to finish once the program is off the list.
const AFTERWARDS: Duration = Duration::from_secs(10);

/// Uninstalls, then sweeps. `sweep` false stops after the uninstaller and reports what was found
/// without touching it.
pub fn remove(app: &InstalledApp, sweep: bool, progress: Progress, cancel: &Cancel) -> Result<RemovalReport> {
    let mut done = RemovalReport::of(app);

    report(progress, RemovalStage::Uninstalling, &app.name);
    let run = run_uninstaller(app, cancel)?;
    done.uninstaller_ran = run.ran;
    done.needed_the_user = run.needed_the_user;
    done.problems.extend(run.problem);

    report(progress, RemovalStage::Scanning, &app.name);
    let found = leftovers::scan(app);

    // The most important check in this file. A Steam game's uninstaller hands the request to the
    // Steam that is already running and exits at once with code zero, long before Steam has asked
    // whether you meant it. A sweep that trusted the exit code would recycle the game while the
    // user was still deciding, or after they pressed Cancel. So the machine is the evidence: a
    // program that is still registered is still installed.
    if sweep && still_installed(app) {
        done.problems.push(
            "still listed as installed afterwards, so nothing was swept up. Some launchers hand the uninstall to a \
             program that is already running and return immediately -- finish it there, then remove it here again."
                .into(),
        );
        done.left = found;
    } else if sweep {
        sweep_up(found, progress, cancel, &recycle_bin::send, &|key| remove_key(key, app), &mut done)?;
    } else {
        done.left = found;
    }
    report(progress, RemovalStage::Finished, &app.name);
    Ok(done)
}

/// Takes the leftovers away one by one. The two ways of taking something away are passed in, so
/// that what is and is not handed to them can be tested without anything being taken.
fn sweep_up(
    found: Vec<Leftover>,
    progress: Progress,
    cancel: &Cancel,
    recycle: &dyn Fn(&str) -> RecycleResult,
    remove_key: &dyn Fn(&str) -> std::result::Result<(), String>,
    done: &mut RemovalReport,
) -> Result<()> {
    for leftover in found {
        cancel.check()?;
        // A folder that looks like it holds saves, screenshots or edited settings is the one
        // guess too costly to make without asking. It stays, and the row says where it is.
        if leftover.holds_user_data {
            done.left.push(leftover);
            done.kept += 1;
            continue;
        }
        report(progress, RemovalStage::Sweeping, &leftover.path);
        let taken = match leftover.kind {
            LeftoverKind::Folder => {
                let result = recycle(&leftover.path);
                if result.recycled { Ok(()) } else { Err(result.message) }
            }
            LeftoverKind::RegistryKey => remove_key(&leftover.path),
        };
        match (taken, leftover.kind) {
            (Ok(()), LeftoverKind::Folder) => {
                done.folders_recycled += 1;
                done.bytes_reclaimed += leftover.size_bytes;
            }
            (Ok(()), LeftoverKind::RegistryKey) => done.keys_removed += 1,
            (Err(why), _) => {
                done.problems.push(format!("{}: {why}", leftover.path));
                done.left.push(leftover);
            }
        }
    }
    Ok(())
}

/// Removes one thing belonging to a program, and nothing else.
///
/// **The path is checked against what this program actually owns before anything happens.** That
/// is the security boundary: without it a caller who can name an app id could hand over any path
/// on the machine and have it recycled, or any registry key and have it deleted.
pub fn remove_item(app: &InstalledApp, path: &str, progress: Progress, cancel: &Cancel) -> Result<RemovalReport> {
    let Some(item) = owned(app, path) else {
        return Ok(RemovalReport::refused(
            app,
            "that is not one of the things this entry owns, so nothing was touched",
        ));
    };
    cancel.check()?;
    report(progress, RemovalStage::Sweeping, &item.path);

    let mut done = RemovalReport::of(app);
    if item.kind == RemovableKind::RegistryKey {
        match remove_key(&item.path, app) {
            Ok(()) => done.keys_removed = 1,
            Err(why) => done.problems.push(format!("{}: {why}", item.path)),
        }
    } else {
        let result = recycle_bin::send(&item.path);
        if result.recycled {
            done.folders_recycled = 1;
            done.bytes_reclaimed = item.size_bytes;
        } else {
            done.problems.push(format!("{}: {}", item.path, result.message));
        }
    }
    report(progress, RemovalStage::Finished, &app.name);
    Ok(done)
}

/// The removable thing at this path, or `None` when the program does not own one. Read from the
/// machine rather than from anything the caller supplied.
pub fn owned(app: &InstalledApp, path: &str) -> Option<RemovableItem> {
    let wanted = files::backslashed(path);
    app_details::for_app(app, None).removable.into_iter().find(|item| match item.kind {
        RemovableKind::RegistryKey => is_same_key(&item.path, path),
        _ => files::same(&files::backslashed(&item.path), &wanted),
    })
}

/// Removes the registration itself, and everything found under the program's name, without
/// running an uninstaller.
///
/// For the row that outlived its program: [`remove`] would run an uninstaller that is not there,
/// and then refuse to sweep because the entry is still registered. Refused for anything that is
/// not one of the three Uninstall keys: a Store package or a scoop folder is not a note about a
/// program, it is the program.
pub fn forget(app: &InstalledApp, progress: Progress, cancel: &Cancel) -> Result<RemovalReport> {
    if !app_details::can_forget(app) {
        return Ok(RemovalReport::refused(
            app,
            "this is not a registry entry, so there is no registration to remove on its own",
        ));
    }
    let mut done = RemovalReport::of(app);
    report(progress, RemovalStage::Scanning, &app.name);

    // The scan finds the registration too. Removing it twice would work, and then report a
    // failure for the second attempt.
    let registration = app_details::registration(app);
    let mut found = leftovers::scan(app);
    found.retain(|l| !is_same_key(&l.path, &registration));
    sweep_up(found, progress, cancel, &recycle_bin::send, &|key| remove_key(key, app), &mut done)?;

    // Last, so a sweep that fails half way leaves the row in the list with the rest still findable.
    report(progress, RemovalStage::Sweeping, &registration);
    match remove_key(&registration, app) {
        Ok(()) => done.keys_removed += 1,
        Err(why) => done.problems.push(format!("{registration}: {why}")),
    }
    report(progress, RemovalStage::Finished, &app.name);
    Ok(done)
}

/// Whether two registry paths name the same key, allowing for the two ways a hive is spelled.
pub fn is_same_key(left: &str, right: &str) -> bool {
    let long = |path: &str| {
        let text = files::trimmed(path.trim()).to_string();
        [
            ("HKCU", "HKEY_CURRENT_USER"),
            ("HKLM", "HKEY_LOCAL_MACHINE"),
            ("HKCR", "HKEY_CLASSES_ROOT"),
            ("HKU", "HKEY_USERS"),
        ]
        .iter()
        .find_map(|(short, long)| {
            let rest = strip_prefix_ignore_case(&text, short).filter(|rest| rest.starts_with('\\'))?;
            Some(format!("{long}{rest}"))
        })
        .unwrap_or(text)
    };
    files::same(&long(left), &long(right))
}

/// Whether this program is still registered on the machine, asked afresh.
pub fn still_installed(app: &InstalledApp) -> bool {
    installed_apps::find(&app.id).is_some()
}

// ------------------------------------------------------------------ the uninstaller

struct Run {
    ran: bool,
    needed_the_user: bool,
    problem: Option<String>,
}

/// Runs whatever removes this program, and says whether it could be done unattended. "Needed the
/// user" is not a failure: plenty of installers ship no silent switch, and guessing at one for
/// somebody else's setup.exe can run an unattended install.
fn run_uninstaller(app: &InstalledApp, cancel: &Cancel) -> Result<Run> {
    let failed = |problem: String| Run { ran: false, needed_the_user: false, problem: Some(problem) };
    let Some(command) = command_for(app) else {
        return Ok(failed("this program registered no uninstaller".into()));
    };
    let temp = std::env::temp_dir();
    let mut handed_on = Started::watch();
    let started = process::shell_execute(None, &command.file, &command.arguments, Some(&temp), true, SW_SHOWNORMAL);
    let running = match started {
        Ok(Some(running)) => running,
        Ok(None) => return Ok(failed("the uninstaller would not start".into())),
        Err(e) => return Ok(failed(format!("could not start the uninstaller: {e}"))),
    };

    if !finished(&running, &mut handed_on, (UNINSTALL_TIMEOUT, AFTERWARDS), &|| still_installed(app), cancel)? {
        let problem = Some("the uninstaller is still running; it was left alone".into());
        return Ok(Run { ran: true, needed_the_user: true, problem });
    }
    let mut code = 0;
    let _ = unsafe { GetExitCodeProcess(running.get(), &mut code) };
    // 1602 is "user cancelled" and 3010 is "restart required"; neither is an error.
    Ok(match code {
        0 | 3010 => Run { ran: true, needed_the_user: !command.silent, problem: None },
        1602 => Run { ran: false, needed_the_user: true, problem: Some("cancelled in the uninstaller".into()) },
        code => Run {
            ran: true,
            needed_the_user: !command.silent,
            problem: Some(format!("the uninstaller exited with code {}", code as i32)),
        },
    })
}

/// Waits for an uninstaller, and for what it started. A program cannot delete itself, so many
/// uninstallers copy themselves to the temp folder, start the copy and end at once: 7-Zip's,
/// Firefox's and every one made with NSIS. False when it still runs after the first of the limits;
/// the second is for what goes on running once the program is off the list.
fn finished(
    running: &Handle,
    handed_on: &mut Started,
    (limit, afterwards): (Duration, Duration),
    installed: &dyn Fn() -> bool,
    cancel: &Cancel,
) -> Result<bool> {
    let id = unsafe { GetProcessId(running.get()) };
    let mut until = Instant::now() + limit;
    let mut look = Instant::now();
    let mut gone = false;
    loop {
        cancel.check()?;
        let ended = unsafe { WaitForSingleObject(running.get(), 100) } == WAIT_OBJECT_0;
        let busy = handed_on.by(id);
        if ended && !busy {
            return Ok(true);
        }
        let now = Instant::now();
        if now >= until {
            return Ok(gone);
        }
        // Some open a page in the browser when they are done, and that may stay open for hours.
        if ended && !gone && now >= look {
            gone = !installed();
            look = now + Duration::from_secs(1);
            if gone {
                until = until.min(now + afterwards);
            }
        }
    }
}

/// What removes a program, and whether it will run unattended.
#[derive(Clone, Debug, PartialEq)]
pub struct RemovalCommand {
    pub file: String,
    pub arguments: String,
    pub silent: bool,
}

/// What to run, or `None` for a program that registered no uninstaller.
pub fn command_for(app: &InstalledApp) -> Option<RemovalCommand> {
    let run = |file: &str, arguments: String, silent| Some(RemovalCommand { file: file.into(), arguments, silent });
    let key = app.key();
    match app.source {
        AppSource::Store => {
            let arguments = format!("-NoProfile -NonInteractive -Command \"Remove-AppxPackage -Package '{key}'\"");
            return run("powershell.exe", arguments, true);
        }
        AppSource::Scoop => return run("cmd.exe", format!("/c scoop uninstall {}", process::quote(key)), true),
        AppSource::Chocolatey => return run("cmd.exe", format!("/c choco uninstall {} -y", process::quote(key)), true),
        _ => {}
    }
    // /qn has no user interface at all, and so no way to ask for administrator rights: a program
    // installed for every account then fails to uninstall without a word. /passive is just as
    // unattended, shows a progress bar, and lets Windows ask.
    if let Some(code) = app.msi_product_code() {
        let quiet = if app.is_machine_wide() { "/passive" } else { "/qn" };
        return run("msiexec.exe", format!("/x {code} {quiet} /norestart"), true);
    }
    let given = [(&app.quiet_uninstall_command, true), (&app.uninstall_command, false)];
    let (command, silent) =
        given.into_iter().find_map(|(c, silent)| Some((c.as_deref().filter(|c| !c.is_empty())?, silent)))?;
    let (file, arguments) = split_command(command);
    run(file, arguments.into(), silent)
}

/// Splits a registry uninstall string into an executable and its arguments. The path may be
/// quoted, or contain spaces without being quoted; splitting on the first space would turn
/// C:\Program Files\Thing\unins.exe into C:\Program.
pub fn split_command(command: &str) -> (&str, &str) {
    let text = command.trim();
    if let Some((file, arguments)) = text.strip_prefix('"').and_then(|t| t.split_once('"')) {
        return (file, arguments.trim());
    }
    if let Some(end) = find_exe(text) {
        return (&text[..end], text[end..].trim());
    }
    text.split_once(' ').map_or((text, ""), |(file, arguments)| (file, arguments.trim()))
}

// ------------------------------------------------------------------ the registry sweep

/// Exports a key to a .reg file, then removes it. The export is not best-effort: a key that could
/// not be backed up is left alone.
fn remove_key(path: &str, app: &InstalledApp) -> std::result::Result<(), String> {
    remove_key_keeping(path, app, &backup_directory())
}

fn remove_key_keeping(path: &str, app: &InstalledApp, backups: &std::path::Path) -> std::result::Result<(), String> {
    std::fs::create_dir_all(backups).map_err(|e| format!("could not create the backup folder: {e}"))?;
    let now = Timestamp::now().utc();
    let stamp =
        format!("{:04}{:02}{:02}{:02}{:02}{:02}", now.year, now.month, now.day, now.hour, now.minute, now.second);
    let backup = backups.join(format!("{}-{stamp}-{}.reg", sanitise(&app.name), sanitise(path)));
    let backup = files::text(backup);

    reg(&["export", path, &backup, "/y"])
        .map_err(|e| format!("could not back the key up, so it was left alone ({e})"))?;
    if !files::file_exists(&backup) {
        return Err("the backup file was not written, so the key was left alone".into());
    }
    reg(&["delete", path, "/f"])
}

fn reg(arguments: &[&str]) -> std::result::Result<(), String> {
    let Some(result) = tool::run("reg.exe", arguments, Duration::from_secs(30)) else {
        return Err("reg.exe would not start".into());
    };
    match (result.ok(), result.error.trim()) {
        (true, _) => Ok(()),
        (false, _) if result.exit_code == -1 => Err("reg.exe did not finish".into()),
        (false, "") => Err(format!("reg.exe exited with {}", result.exit_code)),
        (false, error) => Err(format!("reg.exe exited with {}: {error}", result.exit_code)),
    }
}

/// A name fit for a file, whatever it was made from.
pub fn sanitise(value: &str) -> String {
    value.chars().take(60).map(|c| if c == ' ' || files::is_invalid_in_name(c) { '_' } else { c }).collect()
}

/// Nothing here runs an uninstaller, uses the Recycle Bin or touches a key that is not the test's
/// own: whether something would be removed is asked of the functions that decide it.
#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use nostos_sys::registry::{self, HKCU, Key, Value};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    use super::super::leftovers::tests::app;
    use super::*;
    use crate::testing::Folder;

    fn widget(source: AppSource, uninstall: Option<&str>) -> InstalledApp {
        InstalledApp { uninstall_command: uninstall.map(String::from), ..app("Contoso Widget", "Contoso", source) }
    }

    #[test]
    fn an_uninstall_string_is_split_without_breaking_a_path_that_has_spaces_in_it() {
        for (command, file, arguments) in [
            (r#""C:\Program Files\Thing\unins000.exe" /SILENT"#, r"C:\Program Files\Thing\unins000.exe", "/SILENT"),
            (r"C:\Program Files\Thing\unins000.exe /S", r"C:\Program Files\Thing\unins000.exe", "/S"),
            (r"C:\Thing\unins.exe", r"C:\Thing\unins.exe", ""),
            ("helper /remove now", "helper", "/remove now"),
        ] {
            assert_eq!(split_command(command), (file, arguments));
        }
    }

    /// Runs a command the way an uninstaller is run, and says how the waiting ended and how long
    /// it took. The program leaves the list after `listed`.
    fn waited(command: &str, limit: u64, listed: Duration) -> (bool, Duration) {
        let mut handed_on = Started::watch();
        let begun = Instant::now();
        let running = process::shell_execute(None, "cmd.exe", command, None, true, SW_HIDE).unwrap().unwrap();
        let limits = (Duration::from_secs(limit), Duration::from_secs(1));
        let ended = finished(&running, &mut handed_on, limits, &|| begun.elapsed() < listed, &Cancel::new());
        (ended.unwrap(), begun.elapsed())
    }

    /// `ping` sends one a second, so three of them take two seconds.
    #[test]
    fn an_uninstaller_that_hands_on_to_a_copy_of_itself_is_waited_for() {
        const FOREVER: Duration = Duration::from_secs(3600);
        std::thread::scope(|scope| {
            // The first ends at once. The second starts a third, and ends too.
            let copy = r#"/c start /b cmd /c "ping -n 2 127.0.0.1 >nul & start /b ping -n 2 127.0.0.1 >nul""#;
            let copy = scope.spawn(move || waited(copy, 60, FOREVER));
            let alone = scope.spawn(|| waited("/c exit", 60, FOREVER));
            let stuck = scope.spawn(|| waited("/c start /b ping -n 6 127.0.0.1 >nul", 1, FOREVER));

            let (ended, took) = copy.join().unwrap();
            assert!(ended && took >= Duration::from_millis(1700), "{took:?}");
            let (ended, took) = alone.join().unwrap();
            assert!(ended && took < Duration::from_secs(20), "{took:?}");
            assert!(!stuck.join().unwrap().0);
        });
    }

    /// The browser it opened a page in is not the uninstaller.
    #[test]
    fn once_the_program_is_gone_what_is_left_running_is_not_waited_for_long() {
        let (ended, took) = waited("/c start /b ping -n 21 127.0.0.1 >nul", 600, Duration::ZERO);
        assert!(ended && took >= Duration::from_secs(1) && took < Duration::from_secs(15), "{took:?}");
    }

    #[test]
    fn an_msi_can_be_removed_unattended_even_with_no_quiet_string_of_its_own() {
        const CODE: &str = "{2A3F1B44-8E7C-4C0A-9A21-1C1B4E3D5F60}";
        let uninstall = format!("MsiExec.exe /I{CODE}");
        // Installed for every account: /qn could not ask for administrator rights and would fail.
        for (source, quiet) in [(AppSource::Machine, "/passive"), (AppSource::User, "/qn")] {
            let app = widget(source, Some(&uninstall));
            assert_eq!(app.msi_product_code(), Some(CODE));
            assert!(app.can_remove_silently());
            assert_eq!(
                command_for(&app),
                Some(RemovalCommand {
                    file: "msiexec.exe".into(),
                    arguments: format!("/x {CODE} {quiet} /norestart"),
                    silent: true
                })
            );
        }
    }

    #[test]
    fn an_installer_with_no_silent_switch_is_run_visibly_rather_than_guessed_at() {
        let mut app = widget(AppSource::Machine, Some(r"C:\Program Files\Thing\unins000.exe"));
        assert!(!app.can_remove_silently() && !command_for(&app).unwrap().silent);
        app.quiet_uninstall_command = Some(r"C:\Program Files\Thing\unins000.exe /S".into());
        assert!(app.can_remove_silently() && command_for(&app).unwrap().silent);
        assert_eq!(command_for(&widget(AppSource::Machine, None)), None);
    }

    #[test]
    fn a_backup_file_name_cannot_escape_the_backup_folder() {
        let name = sanitise(r"HKLM\SOFTWARE\Contoso/..\Widget: x");
        assert_eq!(name, "HKLM_SOFTWARE_Contoso_.._Widget__x");
        assert_eq!(sanitise(&"é".repeat(100)).chars().count(), 60);
    }

    #[test]
    fn the_two_ways_of_spelling_a_hive_name_are_the_same_key() {
        for (left, right, same) in [
            (r"HKCU\SOFTWARE\Contoso", r"HKEY_CURRENT_USER\SOFTWARE\Contoso", true),
            (r"HKLM\SOFTWARE\Contoso", r"HKEY_LOCAL_MACHINE\software\Contoso", true),
            (r"HKEY_CURRENT_USER\SOFTWARE\Contoso\", r"HKEY_CURRENT_USER\SOFTWARE\Contoso", true),
            (r"HKCU\SOFTWARE\Contoso", r"HKEY_CURRENT_USER\SOFTWARE\Fabrikam", false),
            (r"HKCU\SOFTWARE\Contoso", r"HKEY_LOCAL_MACHINE\SOFTWARE\Contoso", false),
        ] {
            assert_eq!(is_same_key(left, right), same, "{left} and {right}");
        }
    }

    #[test]
    fn a_path_the_program_does_not_own_is_nobodys_to_remove() {
        let app = widget(AppSource::User, None);
        let somebody_elses = Folder::new();
        for path in
            [somebody_elses.root(), r"C:\Windows\System32", r"C:\", r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows"]
        {
            assert_eq!(owned(&app, path), None, "{path}");
        }
        // Its own registration is, under either spelling of the hive.
        let key = r"hkcu\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Contoso Widget";
        assert!(owned(&app, key).unwrap().is_registration);
    }

    #[test]
    fn forgetting_something_that_is_not_a_registry_entry_is_refused() {
        // Returns before anything is looked for, let alone removed.
        let report = forget(&widget(AppSource::Store, None), None, &Cancel::new()).unwrap();
        assert_eq!((report.problems.len(), report.keys_removed, report.folders_recycled), (1, 0, 0));
        assert!(!report.uninstaller_ran);
    }

    #[test]
    fn a_sweep_takes_what_it_found_except_what_somebody_made_and_reports_what_would_not_go() {
        let leftover =
            |kind, path: &str, holds_user_data| Leftover { kind, path: path.into(), size_bytes: 100, holds_user_data };
        let found = vec![
            leftover(LeftoverKind::Folder, "cache", false),
            leftover(LeftoverKind::Folder, "saves", true),
            leftover(LeftoverKind::Folder, "held", false),
            leftover(LeftoverKind::RegistryKey, "key", false),
            leftover(LeftoverKind::RegistryKey, "denied", false),
        ];
        let handed_over = RefCell::new(Vec::new());
        let recycle = |path: &str| {
            handed_over.borrow_mut().push(path.to_string());
            RecycleResult { path: path.into(), recycled: path != "held", message: "in use".into() }
        };
        let remove_key = |path: &str| {
            handed_over.borrow_mut().push(path.to_string());
            if path == "denied" { Err("access denied".to_string()) } else { Ok(()) }
        };

        let mut done = RemovalReport::default();
        sweep_up(found.clone(), None, &Cancel::new(), &recycle, &remove_key, &mut done).unwrap();

        assert_eq!(handed_over.take(), ["cache", "held", "key", "denied"]);
        assert_eq!((done.folders_recycled, done.keys_removed, done.bytes_reclaimed, done.kept), (1, 1, 100, 1));
        assert_eq!(done.left.iter().map(|l| l.path.as_str()).collect::<Vec<_>>(), ["saves", "held", "denied"]);
        assert_eq!(done.problems, ["held: in use", "denied: access denied"]);

        let cancel = Cancel::new();
        cancel.cancel();
        assert!(sweep_up(found, None, &cancel, &recycle, &remove_key, &mut done).unwrap_err().is_cancelled());
        assert!(handed_over.take().is_empty());
    }

    #[test]
    fn a_key_is_backed_up_before_it_goes_and_stays_when_it_cannot_be() {
        let backups = Folder::new();
        let name = format!("apps-{}", nostos_core::id::new_id());
        let path = format!(r"Software\NostosTests\{name}");
        registry::write(HKCU, &path, "x", &Value::Dword(7)).unwrap();
        let app = widget(AppSource::User, None);

        // A file where the backup folder should be: no backup, so no removal.
        let blocked = backups.file("not a folder", 1);
        assert!(remove_key_keeping(&format!("HKCU\\{path}"), &app, blocked.as_ref()).is_err());
        assert!(registry::exists(HKCU, &path));

        remove_key_keeping(&format!("HKCU\\{path}"), &app, backups.path("removed").as_ref()).unwrap();
        assert!(!registry::exists(HKCU, &path));
        let saved = std::fs::read_dir(backups.path("removed")).unwrap().next().unwrap().unwrap();
        assert!(tool::decode(&std::fs::read(saved.path()).unwrap()).contains("dword:00000007"));

        let _ = Key::open_write(HKCU, r"Software\NostosTests").map(|k| k.delete_tree(&name));
    }
}
