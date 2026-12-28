//! "Start later": a program from this account's Run key starts a minute after sign-in instead of
//! with it, so the PC is ready sooner and the program still opens by itself.
//!
//! Done the way Windows does delayed starts: a scheduled task in `\Nostos\Start later\` with a
//! sign-in trigger and a delay, running as this account with its normal rights, and the original
//! entry switched off as Task Manager does it. Both are this account's own, so no administrator
//! prompt. The task keeps working if Nostos is removed.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use nostos_core::{ErrorKind, Result, paths};

use super::scheduler::Scheduler;
use super::startup_items::{self, StartupItem, StartupSource};

pub const FOLDER: &str = r"\Nostos\Start later\";

pub const DELAY: Duration = Duration::from_secs(60);

/// Per account: the tasks are, and another account must not see or undo this one's.
fn record_path() -> PathBuf {
    let folder = if paths::is_portable() { paths::root().to_path_buf() } else { paths::local_state_root() };
    folder.join("start-later.json")
}

/// Only this account's own Run entries: neither their task nor their switch needs an administrator.
pub fn can_delay(item: &StartupItem) -> bool {
    item.source == StartupSource::UserRun
}

/// The ids of the entries started later, as recorded when they were set.
pub fn delayed() -> BTreeSet<String> {
    std::fs::read(record_path()).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
}

/// Creates the task, then switches the entry off. Nothing is switched off when there is no task.
pub fn start(item: &StartupItem) -> bool {
    let Some((exe, arguments)) = can_delay(item).then(|| split(&item.command)).flatten() else { return false };
    let Ok(scheduler) = Scheduler::connect() else { return false };
    let task = task_name(item);
    let made = scheduler
        .create_folder(FOLDER)
        .and_then(|()| scheduler.register(&task, &task_xml(&exe, &arguments, &item.name, &scheduler.account()?)));
    if made.is_err() {
        return false;
    }
    // With the entry still on, the program would start twice at every sign-in, so the task goes
    // again and nothing has changed.
    if startup_items::set_enabled(item, false).is_err() {
        let _ = scheduler.delete_task(&task);
        return false;
    }
    record(&item.id, true);
    true
}

/// Deletes the task and switches the entry back on. With a task that cannot be deleted the entry
/// stays off: a program started twice is worse than one started a minute late.
pub fn undo(item: &StartupItem) -> Result<bool> {
    let scheduler = Scheduler::connect()?;
    if scheduler.delete_task(&task_name(item)).is_err_and(|e| e.kind != ErrorKind::NotFound) {
        return Ok(false);
    }
    startup_items::set_enabled(item, true)?;
    record(&item.id, false);
    Ok(true)
}

/// Puts every entry this account started later back, for removing Nostos: the tasks would outlive
/// it with nothing left that knows of them. Returns how many were put back.
pub fn undo_all() -> usize {
    let ids = delayed();
    if ids.is_empty() {
        return 0;
    }
    // One that fails is left as it is: it still starts, a minute late.
    let items = startup_items::list(false);
    let undone = items.iter().filter(|i| ids.contains(&i.id) && undo(i).unwrap_or(false)).count();
    if let Ok(scheduler) = Scheduler::connect() {
        // Only goes once it is empty.
        let _ = scheduler.delete_folder(FOLDER);
    }
    undone
}

pub fn task_name(item: &StartupItem) -> String {
    let safe = |c: char| if c < ' ' || r#""<>|:*?\/"#.contains(c) { '_' } else { c };
    format!("{FOLDER}{}", item.name.chars().map(safe).collect::<String>()).trim().into()
}

/// The program and its arguments from a Run value: quoted or not, with or without arguments.
pub fn split(command: &str) -> Option<(String, String)> {
    let text = nostos_sys::paths::expand_env(command.trim());
    if text.is_empty() {
        return None;
    }
    if let Some(rest) = text.strip_prefix('"') {
        let (exe, arguments) = rest.split_once('"')?;
        return (!exe.is_empty()).then(|| (exe.into(), arguments.trim().into()));
    }
    let end = text.as_bytes().windows(4).position(|w| w.eq_ignore_ascii_case(b".exe")).filter(|at| *at > 0);
    let (exe, arguments) = text.split_at(end.map_or(text.len(), |at| at + 4));
    Some((exe.into(), arguments.trim().into()))
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '&' => out.push_str("&amp;"),
            c => out.push(c),
        }
    }
    out
}

/// A sign-in trigger for `user` with the delay, normal rights, no time limit, and on battery too.
pub fn task_xml(exe: &str, arguments: &str, name: &str, user: &str) -> String {
    let description = escape(&format!(
        "Starts {name} a minute after sign-in, instead of with it. Set by Nostos: switch it back on the Startup page."
    ));
    let (exe, arguments, user, delay) = (escape(exe), escape(arguments), escape(user), DELAY.as_secs());
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>Nostos</Author>
    <Description>{description}</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId><Delay>PT{delay}S</Delay></LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec><Command>{exe}</Command><Arguments>{arguments}</Arguments></Exec>
  </Actions>
</Task>"#
    )
}

fn record(id: &str, add: bool) {
    let mut ids = delayed();
    if if add { ids.insert(id.into()) } else { ids.remove(id) } {
        let path = record_path();
        // The task is there either way; without the record the row just will not say "later".
        let _ = path.parent().map(std::fs::create_dir_all);
        let _ = serde_json::to_vec(&ids).map(|json| std::fs::write(path, json));
    }
}

#[cfg(test)]
mod tests {
    use super::super::scheduler;
    use super::*;

    #[test]
    fn a_run_command_is_split_into_program_and_arguments() {
        for (command, expected) in [
            (
                r#""C:\Users\me\AppData\Local\Discord\Update.exe" --processStart Discord.exe"#,
                Some((r"C:\Users\me\AppData\Local\Discord\Update.exe", "--processStart Discord.exe")),
            ),
            (r"C:\Program Files\Tool\tool.exe /background", Some((r"C:\Program Files\Tool\tool.exe", "/background"))),
            (r#""C:\a b\c.exe""#, Some((r"C:\a b\c.exe", ""))),
            ("notepad", Some(("notepad", ""))),
            (r#""C:\never closed"#, None),
            ("  ", None),
        ] {
            assert_eq!(split(command), expected.map(|(e, a)| (e.into(), a.into())), "{command}");
        }
    }

    #[test]
    fn the_task_starts_it_a_minute_after_this_accounts_sign_in_with_normal_rights() {
        let xml = task_xml(r"C:\a & b\app.exe", "--min <x>", "App & Co", r"PC\me");
        for part in [
            r"<UserId>PC\me</UserId><Delay>PT60S</Delay></LogonTrigger>",
            "<RunLevel>LeastPrivilege</RunLevel>",
            r"<Command>C:\a &amp; b\app.exe</Command><Arguments>--min &lt;x&gt;</Arguments>",
            "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
        ] {
            assert!(xml.contains(part), "{part}");
        }
    }

    #[test]
    fn task_scheduler_accepts_the_task() {
        let user = Scheduler::connect().unwrap().account().unwrap();
        scheduler::tests::validate(&task_xml(r"C:\a & b\app.exe", "--min <x>", "App & Co", &user)).unwrap();
        assert!(scheduler::tests::validate("<Task/>").is_err());
    }

    #[test]
    fn a_name_becomes_one_the_scheduler_can_file() {
        let item = StartupItem {
            id: "user-run:a".into(),
            name: r"A/B: C\D ".into(),
            source: StartupSource::UserRun,
            command: String::new(),
            executable_path: None,
            is_enabled: true,
            location: String::new(),
        };
        assert_eq!(task_name(&item), r"\Nostos\Start later\A_B_ C_D");
        assert!(can_delay(&item));
        assert!(!can_delay(&StartupItem { source: StartupSource::MachineRun, ..item }));
    }
}
