//! Updates several programs in a copy of Nostos started as administrator, so that Windows asks
//! once for all of them rather than once for each.
//!
//! A program installed for every user needs administrator rights to update, and one installed for
//! one account must not be updated with them: winget refuses that outright. So the window updates
//! the kind its own rights suit and hands the other kind here. The copy started for this does
//! nothing else: it updates the programs it was given, writes a line per program to a file the
//! window reads, and exits.

use std::io::Write;
use std::time::Duration;

use nostos_core::{Cancel, Result};
use nostos_sys::process::{self, quote};
use nostos_sys::{Handle, paths};
use windows::Win32::Foundation::WAIT_TIMEOUT;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use super::desktop_launch;
use super::winget::{self, AppUpdateOutcome, AppUpdateResult};
use crate::files;

/// What Nostos.exe is started with to run as this, rather than as a window.
pub const ARGUMENT: &str = "--winget-batch";

/// Runs the batch, in the copy started for it.
pub fn run(results_file: &str, ids: &[String]) -> Result<()> {
    let write = |line: &str| -> Result<()> {
        let mut file = std::fs::OpenOptions::new().append(true).create(true).open(results_file)?;
        Ok(file.write_all(format!("{line}\n").as_bytes())?)
    };
    for id in ids.iter().filter(|id| is_package_id(id)) {
        if files::file_exists(&stop_file(results_file)) {
            break;
        }
        write(&format!("start\t{}", winget::id_of(id)))?;
        let result = winget::update(id, &Cancel::new()).unwrap_or_else(|e| AppUpdateResult {
            message: Some(e.message),
            ..AppUpdateResult::new(winget::id_of(id), AppUpdateOutcome::Failed, e.code.unwrap_or(-1))
        });
        write(&format(&result))?;
    }
    write("end")
}

fn stop_file(results_file: &str) -> String {
    format!("{results_file}.stop")
}

/// Starts the batch in a copy with the other kind of rights from this one, and follows it: as
/// administrator from a program running without, which costs one prompt, and with the desktop's
/// ordinary rights from a program running as administrator, which costs none. False when Windows
/// was not given permission, in which case nothing was updated.
pub fn run_apart(
    ids: &[String],
    started: &dyn Fn(&str),
    finished: &dyn Fn(AppUpdateResult),
    stop: &dyn Fn() -> bool,
) -> Result<bool> {
    let executable = files::text(paths::current_exe());
    let results_file =
        files::text(std::env::temp_dir().join(format!("nostos-updates-{}.txt", nostos_core::id::new_id())));
    std::fs::write(&results_file, "")?;

    let mut arguments = vec![ARGUMENT.to_string(), results_file.clone()];
    arguments.extend(ids.iter().filter(|id| is_package_id(id)).cloned());
    let copy: Result<Option<Handle>> = if process::is_elevated() {
        desktop_launch::start(&executable, &arguments).map(Some)
    } else {
        let line = arguments.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
        process::shell_execute(Some("runas"), &executable, &line, None, true, SW_HIDE)
    };
    let Ok(copy) = copy else {
        // Declined at the prompt, or no desktop to borrow from: nothing ran either way.
        let _ = std::fs::remove_file(&results_file);
        return Ok(false);
    };

    let mut read = 0;
    let mut stopping = false;
    loop {
        // Asked before reading, so that what it wrote last is still read.
        let is_over = copy.as_ref().is_some_and(|c| unsafe { WaitForSingleObject(c.get(), 0) } != WAIT_TIMEOUT);
        let text = std::fs::read(&results_file).unwrap_or_default();
        if follow(&text, &mut read, started, finished) || is_over {
            for file in [stop_file(&results_file), results_file] {
                let _ = std::fs::remove_file(file);
            }
            return Ok(true);
        }
        if !stopping && stop() {
            stopping = true;
            std::fs::write(stop_file(&results_file), "")?;
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// Passes on the lines that came since `read`, only whole ones: the last may still be being
/// written. True at the end.
fn follow(text: &[u8], read: &mut usize, started: &dyn Fn(&str), finished: &dyn Fn(AppUpdateResult)) -> bool {
    while let Some(length) = text.get(*read..).and_then(|rest| rest.iter().position(|&b| b == b'\n')) {
        let line = String::from_utf8_lossy(&text[*read..*read + length]).into_owned();
        *read += length + 1;
        if line == "end" {
            return true;
        }
        if let Some(id) = line.strip_prefix("start\t") {
            started(id);
        } else if let Some(result) = parse(&line) {
            finished(result);
        }
    }
    false
}

/// winget's ids are letters, digits and a few separators. Anything else is not passed on.
pub fn is_package_id(request: &str) -> bool {
    let id = winget::id_of(request).as_bytes();
    (1..=128).contains(&id.len())
        && id[0].is_ascii_alphanumeric()
        && id.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'_' | b'-'))
}

const OUTCOMES: [(AppUpdateOutcome, &str); 3] = [
    (AppUpdateOutcome::Updated, "Updated"),
    (AppUpdateOutcome::UpdatedNeedsRestart, "UpdatedNeedsRestart"),
    (AppUpdateOutcome::Failed, "Failed"),
];

pub fn format(result: &AppUpdateResult) -> String {
    let clean = |text: &Option<String>| text.as_deref().unwrap_or_default().replace(['\t', '\n', '\r'], " ");
    let outcome = OUTCOMES.iter().find(|(o, _)| *o == result.outcome).map_or("", |(_, name)| name);
    let (message, log) = (clean(&result.message), clean(&result.log_path));
    format!("done\t{}\t{outcome}\t{}\t{message}\t{log}", result.id, result.exit_code)
}

pub fn parse(line: &str) -> Option<AppUpdateResult> {
    let parts: Vec<&str> = line.split('\t').collect();
    let ["done", id, outcome, exit, message, log, ..] = parts[..] else { return None };
    let (outcome, _) = *OUTCOMES.iter().find(|(_, name)| *name == outcome)?;
    let given = |text: &str| (!text.is_empty()).then(|| text.to_string());
    Some(AppUpdateResult {
        id: id.to_string(),
        outcome,
        message: given(message),
        exit_code: exit.parse().unwrap_or(0),
        log_path: given(log),
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn failed() -> AppUpdateResult {
        AppUpdateResult {
            id: "Git.Git".into(),
            outcome: AppUpdateOutcome::Failed,
            message: Some("in use:tail.exe\twith\ttabs".into()),
            exit_code: -5,
            log_path: Some(r"C:\x.log".into()),
        }
    }

    #[test]
    fn a_batch_line_reads_back_as_the_result_it_was_written_from() {
        let expected = AppUpdateResult { message: Some("in use:tail.exe with tabs".into()), ..failed() };
        assert_eq!(parse(&format(&failed())), Some(expected));
        let plain = AppUpdateResult::new("a.b", AppUpdateOutcome::UpdatedNeedsRestart, 3010);
        assert_eq!(parse(&format(&plain)), Some(plain));
        for other in ["", "done\tx\tNonsense\t0\t\t", "done\tx\tUpdated"] {
            assert_eq!(parse(other), None);
        }
    }

    #[test]
    fn only_a_package_id_is_passed_on_whichever_way_it_is_asked_for() {
        for id in ["Microsoft.VCRedist.2015+.x64", "replace:DuongDieuPhap.ImageGlass", "store:9WZDNCRFHVN5"] {
            assert!(is_package_id(id), "{id}");
        }
        for id in ["Git.Git & calc", "replace:a b", "", "window:", "--id", "Git.Git\n"] {
            assert!(!is_package_id(id), "{id:?}");
        }
    }

    #[test]
    fn a_line_still_being_written_is_left_for_the_next_look() {
        let whole = format!("start\tGit.Git\n{}\nend\n", format(&failed()));
        let heard = RefCell::new(Vec::new());
        let started = |id: &str| heard.borrow_mut().push(format!("started {id}"));
        let finished = |r: AppUpdateResult| heard.borrow_mut().push(format!("finished {}", r.id));
        let mut read = 0;
        assert!(!follow(&whole.as_bytes()[..5], &mut read, &started, &finished));
        assert!(!follow(&whole.as_bytes()[..30], &mut read, &started, &finished));
        assert_eq!(*heard.borrow(), ["started Git.Git"]);
        assert!(follow(whole.as_bytes(), &mut read, &started, &finished));
        assert_eq!(heard.take(), ["started Git.Git", "finished Git.Git"]);
    }
}
