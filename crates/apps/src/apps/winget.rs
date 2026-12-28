//! Windows' own package manager, run as a program.
//!
//! Its command line rather than its COM interface: the command line is what winget documents and
//! keeps stable. The output is asked for in English, so the table can be read whatever language
//! Windows speaks.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use nostos_core::text::{contains_ignore_case, strip_prefix_ignore_case};
use nostos_core::{Cancel, Error, Result};
use nostos_sys::registry::{HKCU, Key};
use nostos_sys::{paths, process};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use super::installed_apps::PACKAGE_REPOSITORY;
use super::installed_version::Version;
use super::windows_apps::NameSet;
use crate::files;
use crate::processes::Running;

/// A program winget can update, as `winget upgrade` lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppUpdate {
    pub name: String,
    /// winget's package id, which is what an update is asked for by.
    pub id: String,
    pub version: String,
    pub available: String,
    /// Listed by winget apart, as needing to be named to be updated: mostly programs that update
    /// themselves, where winget's update can get in the way of their own.
    pub explicit_only: bool,
    /// Installed for every user, so updating it needs administrator rights; otherwise installed
    /// for one account, which winget will not update from a program running as administrator.
    pub for_everyone: bool,
}

/// How one update went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppUpdateOutcome {
    Updated,
    UpdatedNeedsRestart,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppUpdateResult {
    pub id: String,
    pub outcome: AppUpdateOutcome,
    /// What went wrong: `in use:` and the programs holding it, `installer:` and the installer's
    /// own code, `busy`, or what winget last said.
    pub message: Option<String>,
    pub exit_code: i32,
    /// The installer's log, where winget kept one.
    pub log_path: Option<String>,
}

impl AppUpdateResult {
    pub fn new(id: &str, outcome: AppUpdateOutcome, exit_code: i32) -> Self {
        Self { id: id.into(), outcome, message: None, exit_code, log_path: None }
    }

    pub fn succeeded(&self) -> bool {
        self.outcome != AppUpdateOutcome::Failed
    }
}

/// winget.exe inside its own package, where only an administrator can write.
///
/// Not the winget on the PATH, which is a link in a folder the user owns. Started from a program
/// running as administrator, that would run whatever the user's account had put there with the
/// administrator's rights. The link is used only by a program that has none to lend.
pub fn find_executable() -> Option<String> {
    let program_files = files::text(paths::program_files());
    let packaged = Key::open(HKCU, PACKAGE_REPOSITORY).and_then(|root| {
        root.subkeys()
            .into_iter()
            .filter_map(|name| {
                let rest = strip_prefix_ignore_case(&name, "Microsoft.DesktopAppInstaller_")?;
                let (version, rest) = rest.split_once('_')?;
                if !rest.eq_ignore_ascii_case("x64__8wekyb3d8bbwe") {
                    return None;
                }
                let folder = root.subkey(&name)?.string_expanded("PackageRootFolder")?;
                let program = files::join(&folder, "winget.exe");
                let is_there = files::below(&folder, &program_files) && files::file_exists(&program);
                is_there.then(|| (Version::parse(version), program))
            })
            .max()
    });
    if let Some((_, program)) = packaged {
        return Some(program);
    }
    if process::is_elevated() {
        return None;
    }
    let link = files::text(paths::local_app_data().join(r"Microsoft\WindowsApps\winget.exe"));
    files::file_exists(&link).then_some(link)
}

pub fn is_available() -> bool {
    find_executable().is_some()
}

const AGREEMENTS: [&str; 4] = ["--accept-source-agreements", "--disable-interactivity", "--output-locale", "en-US"];

/// What winget can update. Asks winget's own source only, which is the one it checks the files of.
pub fn list(cancel: &Cancel) -> Result<Vec<AppUpdate>> {
    // Asked twice, because winget says the scope only when asked for it, and which ones are
    // installed for every user decides how each is updated. Each takes seconds, so together.
    let (all, machine) = std::thread::scope(|scope| {
        let machine = scope.spawn(|| winget(&["upgrade", "--source", "winget", "--scope", "machine"], cancel));
        let all = winget(&["upgrade", "--source", "winget"], cancel);
        (all, machine.join().unwrap_or_else(|_| Err(Error::other("winget did not start"))))
    });
    let ((exit, output), (_, machine)) = (all?, machine?);

    let everyone: NameSet = parse_upgrades(&machine).iter().map(|u| u.id.as_str()).collect();
    let mut found = parse_upgrades(&output);
    for update in &mut found {
        update.for_everyone = everyone.contains(&update.id);
    }
    if found.is_empty() && exit != 0 && !contains_ignore_case(&output, "No installed package") {
        return Err(Error::other(
            last_line(&output).unwrap_or_else(|| format!("winget stopped with code 0x{exit:08X}")),
        ));
    }
    Ok(found)
}

/// Updated with its installer's own window rather than silently.
pub const WINDOW_PREFIX: &str = "window:";
/// Removed and installed again, for an installed edition winget cannot update in place.
pub const REPLACE_PREFIX: &str = "replace:";
/// Installed new, in the scope this process's rights say.
pub const INSTALL_PREFIX: &str = "install:";
/// Installed from the Microsoft Store, by its Store id: Windows' own apps come back this way.
pub const STORE_PREFIX: &str = "store:";

/// The package id in a request, without how it is to be done.
pub fn id_of(request: &str) -> &str {
    [WINDOW_PREFIX, REPLACE_PREFIX, INSTALL_PREFIX, STORE_PREFIX]
        .iter()
        .find_map(|prefix| request.strip_prefix(prefix))
        .unwrap_or(request)
}

/// Programs installed for every user are only ever updated from a process with administrator
/// rights here, and the others only from one without, so the rights this process has say which.
fn scope() -> &'static str {
    if process::is_elevated() { "machine" } else { "user" }
}

/// Updates one program: silently, or in the way its prefix says.
pub fn update(request: &str, cancel: &Cancel) -> Result<AppUpdateResult> {
    let id = id_of(request);
    let run = |arguments: &[&str]| -> Result<AppUpdateResult> {
        let (exit, output) = winget(arguments, cancel)?;
        Ok(interpret(id, exit, &output, &read_log))
    };
    const ACCEPT: &str = "--accept-package-agreements";

    if request.starts_with(REPLACE_PREFIX) {
        // Only ever asked for by name on a program winget refused to update in place. The install
        // is not tried if the removal failed, so a program is never left gone because the first
        // half went wrong.
        let removed = run(&["uninstall", "--id", id, "--exact", "--silent"])?;
        if removed.exit_code != 0 {
            return Ok(removed);
        }
        let mut result = run(&["install", "--id", id, "--exact", "--source", "winget", "--silent", ACCEPT])?;
        if !result.succeeded() {
            result.message = Some(format!("removed:{}", result.message.unwrap_or_default()));
        }
        return Ok(result);
    }
    if request.starts_with(INSTALL_PREFIX) {
        // From winget's own source and by exact id, so winget recognises it again for every
        // update.
        return run(&["install", "--id", id, "--exact", "--source", "winget", "--scope", scope(), "--silent", ACCEPT]);
    }
    if request.starts_with(STORE_PREFIX) {
        return run(&["install", "--id", id, "--exact", "--source", "msstore", "--silent", ACCEPT]);
    }

    let quiet = if request.starts_with(WINDOW_PREFIX) { "--interactive" } else { "--silent" };
    let result = run(&["upgrade", "--id", id, "--exact", "--source", "winget", quiet, ACCEPT])?;
    if result.message.as_deref() != Some("technology") {
        return Ok(result);
    }
    let Some(msi) = msi_edition(id, cancel)? else { return Ok(result) };

    // The installed copy is the MSI edition, and winget matched it to the other one. Its MSI
    // edition is a separate package that winget does not link to the installed copy, but
    // installing it over the older MSI is Windows Installer's own in-place upgrade: nothing is
    // removed first, and settings stay where they are. In the scope the installed copy has, or it
    // would be a second copy beside it.
    let through = run(&["install", "--id", &msi, "--exact", "--source", "winget", "--scope", scope(), quiet, ACCEPT])?;
    Ok(if through.succeeded() { through } else { result })
}

/// The winget ids of everything installed that winget knows, whichever way it got there.
pub fn installed_ids(cancel: &Cancel) -> Result<NameSet> {
    let (_, output) = winget(&["list", "--source", "winget"], cancel)?;
    Ok(parse_table(&output).into_iter().map(|(_, id)| id).collect())
}

/// What winget's own source has for a few words: names and ids.
pub fn search(query: &str, cancel: &Cancel) -> Result<Vec<(String, String)>> {
    let (_, output) = winget(&["search", "--query", query, "--source", "winget"], cancel)?;
    Ok(parse_table(&output))
}

/// Whether the program has an installer for every user. winget says plainly when it does not.
pub fn for_everyone(id: &str, cancel: &Cancel) -> Result<bool> {
    let (_, output) = winget(&["show", "--id", id, "--exact", "--source", "winget", "--scope", "machine"], cancel)?;
    Ok(!contains_ignore_case(&output, "No applicable installer") && output.contains("Installer"))
}

/// The MSI edition some publishers put beside the ordinary one, under the same id with ".MSI"
/// after it (ImageGlass, for one).
fn msi_edition(id: &str, cancel: &Cancel) -> Result<Option<String>> {
    let candidate = format!("{id}.MSI");
    let (_, output) = winget(&["search", "--id", &candidate, "--exact", "--source", "winget"], cancel)?;
    Ok(parse_table(&output).iter().any(|(_, found)| found.eq_ignore_ascii_case(&candidate)).then_some(candidate))
}

fn read_log(path: &str) -> Option<String> {
    std::fs::read(path).ok().map(|bytes| nostos_sys::tool::decode(&bytes))
}

/// winget's exit code, and the last thing it said, as an outcome. `read_log` reads the installer's
/// own log: the useful reason is often only there, since an installer that stops because the
/// program is open says which processes, and winget only says it failed.
pub fn interpret(id: &str, exit: i32, output: &str, read_log: &dyn Fn(&str) -> Option<String>) -> AppUpdateResult {
    use AppUpdateOutcome::{Failed, Updated, UpdatedNeedsRestart};
    let log_path = log_path(output);
    let failed = |message: String, log_path: Option<String>| AppUpdateResult {
        message: Some(message),
        log_path,
        ..AppUpdateResult::new(id, Failed, exit)
    };
    match exit as u32 {
        0 => return AppUpdateResult::new(id, Updated, exit),
        0x8A15_0109 | 0x8A15_010A => return AppUpdateResult::new(id, UpdatedNeedsRestart, exit),
        // "No applicable upgrade": winget lists a newer version, but none of its installers fits
        // this copy, most often because the newer one only installs for every user. Not a success:
        // nothing was installed.
        0x8A15_002B => return failed("notapplicable".into(), None),
        0x8A15_0101 => return failed("in use:".into(), log_path),
        0x8A15_0102 => return failed("busy".into(), log_path),
        0x8A15_008E => return failed("technology".into(), log_path),
        _ => {}
    }
    let holders = log_path.as_deref().and_then(read_log).map(|log| in_use(&log)).unwrap_or_default();
    if !holders.is_empty() {
        return failed(format!("in use:{}", holders.join(", ")), log_path);
    }
    if let Some(code) = installer_code(output) {
        return failed(format!("installer:{code}"), log_path);
    }
    failed(last_line(output).unwrap_or_else(|| format!("0x{exit:08X}")), log_path)
}

/// The programs an installer says are holding its files. Inno Setup lists them under "The
/// following process(es) use", one "name.exe (PID n)" a line.
pub fn in_use(log: &str) -> Vec<String> {
    const MARK: &[u8] = b"process(es) use";
    let Some(at) = log.as_bytes().windows(MARK.len()).rposition(|w| w.eq_ignore_ascii_case(MARK)) else {
        return Vec::new();
    };
    let listed = &log[at..log.floor_char_boundary(at + 4000)];
    let mut found: Vec<String> = Vec::new();
    for (at, mark) in listed.match_indices(" (PID ") {
        let digits = listed[at + mark.len()..].trim_start_matches(|c: char| c.is_ascii_digit());
        let is_number = digits.starts_with(')') && !listed[at + mark.len()..].starts_with(')');
        let before = &listed[..at];
        let is_part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '-');
        let name = &before[before.trim_end_matches(is_part).len()..];
        let is_new = !found.iter().any(|f| files::same(f, name));
        if is_number && is_new && super::installed_version::is_exe(name) {
            found.push(name.to_string());
        }
    }
    found.truncate(6);
    found
}

/// What follows the first `mark`, whatever its case.
fn after<'a>(text: &'a str, mark: &str) -> Option<&'a str> {
    let at = text.as_bytes().windows(mark.len()).position(|w| w.eq_ignore_ascii_case(mark.as_bytes()))?;
    Some(text[at + mark.len()..].trim_start())
}

fn log_path(output: &str) -> Option<String> {
    let line = after(output, "Installer log is available at:")?.lines().next()?;
    let end = line.as_bytes().windows(4).position(|w| w.eq_ignore_ascii_case(b".log")).filter(|&at| at > 0)?;
    Some(line[..end + 4].to_string())
}

fn installer_code(output: &str) -> Option<&str> {
    let rest = after(output, "Installer failed with exit code:")?;
    let sign = usize::from(rest.starts_with('-'));
    let digits = rest[sign..].bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0).then(|| &rest[..sign + digits])
}

/// The tables in `winget upgrade`'s output.
///
/// Read by column position, the way winget lays them out: a name can hold spaces, and so can a
/// version ("< 5.5.3"). Positions count screen cells rather than characters, because a name in
/// Chinese or Japanese takes two cells a character and pads the rest to match.
pub fn parse_upgrades(output: &str) -> Vec<AppUpdate> {
    let lines = lines(output);
    let mut found = Vec::new();
    let mut explicit_only = false;
    let mut at = 0;
    while at + 1 < lines.len() {
        explicit_only |= contains_ignore_case(lines[at], "explicit targeting");
        let Some(columns) = Columns::of(lines[at]).filter(|_| is_rule(lines[at + 1])) else {
            at += 1;
            continue;
        };
        at += 2;
        while let Some(line) = lines.get(at).filter(|line| cells(line) > columns.available) {
            at += 1;
            let id = slice(line, columns.id, columns.version);
            // An id winget cut short cannot be asked for.
            if id.is_empty() || id.ends_with('…') || id.contains(' ') {
                continue;
            }
            found.push(AppUpdate {
                name: slice(line, 0, columns.id),
                id,
                version: slice(line, columns.version, columns.available),
                available: slice(line, columns.available, columns.source),
                explicit_only,
                for_everyone: false,
            });
        }
    }
    found
}

/// Where each column starts, in cells.
struct Columns {
    id: usize,
    version: usize,
    available: usize,
    source: usize,
}

impl Columns {
    fn of(header: &str) -> Option<Self> {
        let start = |word: &str| header.find(word).map(|at| cells(&header[..=at]));
        if !header.starts_with("Name") {
            return None;
        }
        Some(Self {
            id: start(" Id")?,
            version: start(" Version")?,
            available: start(" Available")?,
            source: start(" Source").unwrap_or(usize::MAX),
        })
    }
}

/// The Name and Id columns of any winget table, `search`'s included, which has no Available column.
pub fn parse_table(output: &str) -> Vec<(String, String)> {
    let lines = lines(output);
    for (at, pair) in lines.windows(2).enumerate() {
        let header = pair[0];
        let Some(id) = header.find(" Id").filter(|_| header.starts_with("Name") && is_rule(pair[1])) else { continue };
        let start = cells(&header[..=id]);
        let rest = &header[id + 3..];
        // Where the word after "Id" begins, if there is one.
        let end =
            rest.find(' ').map_or(usize::MAX, |gap| cells(&header[..header.len() - rest[gap..].trim_start().len()]));
        return lines[at + 2..]
            .iter()
            .take_while(|line| cells(line) > start)
            .map(|line| (slice(line, 0, start), slice(line, start, end)))
            .collect();
    }
    Vec::new()
}

fn is_rule(line: &str) -> bool {
    line.len() > 10 && line.trim().bytes().all(|b| b == b'-')
}

/// The text between two cell positions, trimmed.
fn slice(line: &str, from: usize, to: usize) -> String {
    let mut cell = 0;
    let within = line.chars().filter(|&c| {
        let here = cell;
        cell += width(c);
        (from..to).contains(&here)
    });
    within.collect::<String>().trim().to_string()
}

fn cells(text: &str) -> usize {
    text.chars().map(width).sum()
}

/// Two cells for the wide characters of East Asian scripts, one for everything else.
fn width(c: char) -> usize {
    match u32::from(c) {
        0x1100..=0x115F
        | 0x2E80..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1FAFF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// The output as lines, with winget's progress drawing taken out: it redraws a spinner and a bar
/// in place with carriage returns and backspaces, and only the last state of a line counts.
fn lines(output: &str) -> Vec<&str> {
    output
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .map(|line| line.rsplit('\r').next().unwrap_or_default())
        .filter(|line| !line.contains('\u{8}'))
        .map(str::trim_end)
        .filter(|line| !line.chars().all(|c| matches!(c, '-' | '\\' | '|' | '/' | ' ')) || is_rule(line))
        .collect()
}

/// The last thing winget said that is not progress, for a failure's reason.
fn last_line(output: &str) -> Option<String> {
    const NOISE: [&str; 9] = [
        "Installer log is available",
        "Found ",
        "This application is licensed",
        "Microsoft is not responsible",
        "Downloading ",
        "Successfully verified",
        "Starting package",
        "█",
        "▒",
    ];
    let said = |line: &&str| line.chars().count() > 3 && !NOISE.iter().any(|n| line.contains(n));
    lines(output).into_iter().map(str::trim).rfind(said).map(String::from)
}

/// Runs winget with these arguments and the ones every call shares. Cancelling ends it and
/// whatever installer it started.
fn winget(arguments: &[&str], cancel: &Cancel) -> Result<(i32, String)> {
    cancel.check()?;
    let executable = find_executable().ok_or_else(|| Error::not_found("winget is not installed"))?;
    let mut child = Command::new(executable)
        .args(arguments)
        .args(AGREEMENTS)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;

    // Both pipes are drained while it runs: a full one would stop it for good.
    let drain = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    };
    let output = child.stdout.take().map(|pipe| drain(Box::new(pipe)));
    let errors = child.stderr.take().map(|pipe| drain(Box::new(pipe)));

    let exit = loop {
        if let Some(status) = child.try_wait()? {
            break status.code().unwrap_or(-1);
        }
        if cancel.sleep(Duration::from_millis(50)) {
            if let Some(running) = Running::open(child.id()) {
                running.end_tree();
            }
            let _ = child.wait();
            return Err(Error::cancelled());
        }
    };
    let text = |thread: Option<std::thread::JoinHandle<Vec<u8>>>| {
        String::from_utf8_lossy(&thread.and_then(|t| t.join().ok()).unwrap_or_default()).into_owned()
    };
    Ok((exit, format!("{}\n{}", text(output), text(errors))))
}

/// A version as winget writes it, for the table.
pub fn version(text: &str) -> &str {
    if text.eq_ignore_ascii_case("Unknown") { "?" } else { text }
}

/// Reading what winget says, from its own output on a real PC. winget itself is never run.
#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: &str = "\
Name                                                         Id                                 Version       Available
---------------------------------------------------------------------------------------------------------------------------
Git                                                          Git.Git                            2.55.0.2      2.56.1.2
Microsoft Visual C++ v14 Redistributable (x64) - 14.51.36247 Microsoft.VCRedist.2015+.x64       14.51.36247.0 14.52.37029.0
Tesseract-OCR - open source OCR engine                       tesseract-ocr.tesseract            < 5.5.3       5.5.3
Battle.net                                                   Blizzard.BattleNet                 Unknown       2.0.0.4232
4 upgrades available.

The following packages have an upgrade available, but require explicit targeting for upgrade:
Name    Id              Version Available
------------------------------------------
Discord Discord.Discord 1.0.9   1.0.9200
";

    #[test]
    fn every_row_of_both_tables_is_read_with_spaces_inside_names_and_versions() {
        for output in [OUTPUT.to_string(), OUTPUT.replace('\n', "\r\n")] {
            let found = parse_upgrades(&output);
            assert_eq!(
                found.iter().map(|f| (f.id.as_str(), f.explicit_only)).collect::<Vec<_>>(),
                [
                    ("Git.Git", false),
                    ("Microsoft.VCRedist.2015+.x64", false),
                    ("tesseract-ocr.tesseract", false),
                    ("Blizzard.BattleNet", false),
                    ("Discord.Discord", true),
                ]
            );
            assert_eq!(found[1].name, "Microsoft Visual C++ v14 Redistributable (x64) - 14.51.36247");
            assert_eq!((found[2].version.as_str(), found[2].available.as_str()), ("< 5.5.3", "5.5.3"));
        }
        assert_eq!(parse_upgrades("No installed package found matching input criteria."), []);
    }

    #[test]
    fn progress_drawing_and_a_cut_off_id_are_left_out() {
        let output = "   - \r   \\ \rName       Id                Version Available
-----------------------------------------------
Long one   Some.Very.Long.I… 1.0     2.0
Short      Short.App         1.0     2.0
";
        let ids: Vec<_> = parse_upgrades(output).into_iter().map(|f| f.id).collect();
        assert_eq!(ids, ["Short.App"]);
    }

    /// Each of these takes two cells, and winget pads the name to the cells it takes.
    #[test]
    fn a_wide_character_name_keeps_the_columns_in_place() {
        let output = "\
Name     Id       Version Available
-----------------------------------
微信     Tencent. 3.9     4.0
";
        let found = parse_upgrades(output);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].name.as_str(), found[0].id.as_str(), found[0].available.as_str()),
            ("微信", "Tencent.", "4.0")
        );
    }

    #[test]
    fn a_search_table_is_read_for_its_names_and_ids() {
        let output = "\
Name             Id                           Version
--------------------------------------------------------
ImageGlass       DuongDieuPhap.ImageGlass     10.0.906.0
ImageGlass (MSI) DuongDieuPhap.ImageGlass.MSI 10.0.6.906
";
        assert_eq!(
            parse_table(output),
            [("ImageGlass", "DuongDieuPhap.ImageGlass"), ("ImageGlass (MSI)", "DuongDieuPhap.ImageGlass.MSI")]
                .map(|(name, id)| (name.to_string(), id.to_string()))
        );
        assert_eq!(parse_table("No package found matching input criteria."), []);
    }

    #[test]
    fn an_exit_code_says_how_it_went() {
        use AppUpdateOutcome::*;
        for (exit, outcome, message) in [
            (0, Updated, None),
            (0x8A15_0109_u32, UpdatedNeedsRestart, None),
            (0x8A15_002B, Failed, Some("notapplicable")),
            (0x8A15_0101, Failed, Some("in use:")),
            (0x8A15_0102, Failed, Some("busy")),
            (0x8A15_008E, Failed, Some("technology")),
            (0x8000_4005, Failed, Some("0x80004005")),
        ] {
            let result = interpret("Git.Git", exit as i32, "", &|_| None);
            assert_eq!((result.outcome, result.message.as_deref()), (outcome, message), "{exit:x}");
            assert_eq!(result.succeeded(), outcome != Failed);
        }
    }

    #[test]
    fn an_installer_held_up_by_open_programs_names_them_from_its_own_log() {
        let output = "Installer failed with exit code: 1\nInstaller log is available at: C:\\Logs\\Git.Git.log\n";
        let log = "Defaulting to Cancel for suppressed message box (Retry/Cancel):\n The following process(es) use \
                   Git for Windows:\n\n tail.exe (PID 21108)\n cut.exe (PID 22120)\n tail.exe (PID 1684)\n notes (PID 5)\n";
        let read = |path: &str| (path == r"C:\Logs\Git.Git.log").then(|| log.to_string());
        let result = interpret("Git.Git", 1, output, &read);
        assert_eq!(result.message.as_deref(), Some("in use:tail.exe, cut.exe"));
        assert_eq!(result.log_path.as_deref(), Some(r"C:\Logs\Git.Git.log"));
        assert!(in_use("nothing useful").is_empty());
    }

    #[test]
    fn otherwise_the_installers_own_code_or_the_last_thing_winget_said_is_the_reason() {
        for (output, message) in [
            ("Installer failed with exit code: 6\nInstaller log is available at: C:\\x.log\n", "installer:6"),
            ("Installer failed with exit code: -1978\n", "installer:-1978"),
            (
                "Found Git [Git.Git]\nDownloading https://x\nThe package could not be installed.\n",
                "The package could not be installed.",
            ),
        ] {
            let result = interpret("OBS", 6, output, &|_| Some("nothing useful".into()));
            assert_eq!(result.message.as_deref(), Some(message));
        }
    }

    #[test]
    fn how_an_update_is_asked_for_comes_off_its_id_cleanly() {
        for request in ["Git.Git", "window:Git.Git", "replace:Git.Git", "install:Git.Git", "store:Git.Git"] {
            assert_eq!(id_of(request), "Git.Git");
        }
        assert_eq!((version("Unknown"), version("< 5.5.3")), ("?", "< 5.5.3"));
    }
}
