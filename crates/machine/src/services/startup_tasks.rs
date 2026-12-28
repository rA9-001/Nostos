//! Scheduled tasks that start programs with Windows or at sign-in: updaters, overlays, vendor
//! tools that want administrator rights without a prompt. Task Manager's Startup tab does not show
//! them, so they are the part of a slow start people cannot find.
//!
//! Switching uses the task's own Enabled setting, as Task Scheduler's "Disable" does; the task is
//! never deleted. Without administrator rights Windows only lists the tasks this account may read,
//! so the list can be shorter there. The service sees all of them.

use nostos_core::{Error, ErrorKind, Result};
use nostos_sys::WinResult;
use windows::Win32::Foundation::VARIANT_BOOL;

use super::scheduler::{Scheduler, TaskFacts};
use super::startup_items::{self, StartupItem, StartupSource};

pub fn list() -> Vec<StartupItem> {
    let tasks = Scheduler::connect().map(|s| s.tasks()).unwrap_or_default();
    tasks.into_iter().filter_map(item).collect()
}

/// `None` for a task that does not start with Windows or starts no program.
fn item(task: TaskFacts) -> Option<StartupItem> {
    if !(task.at_sign_in || task.at_start) || task.command.is_empty() {
        return None;
    }
    let source = if task.at_sign_in { StartupSource::TaskAtSignIn } else { StartupSource::TaskAtStart };
    let program = task.command.trim_matches('"');
    let program = if program.contains(' ') { format!("\"{program}\"") } else { program.into() };
    Some(StartupItem {
        id: format!("task:{}", task.path),
        name: task.path.rsplit('\\').next().filter(|n| !n.is_empty()).unwrap_or(&task.path).into(),
        source,
        executable_path: startup_items::resolve_executable(&program),
        command: if task.arguments.is_empty() { task.command } else { format!("{} {}", task.command, task.arguments) },
        is_enabled: task.enabled,
        location: startup_items::location_of(source).into(),
    })
}

/// Needs the rights the task's owner set.
pub fn set_enabled(item: &StartupItem, enabled: bool) -> Result<()> {
    let path = item.id.strip_prefix("task:").unwrap_or(&item.id);
    let scheduler = Scheduler::connect()?;
    let task = scheduler.task(path)?;
    unsafe { task.SetEnabled(VARIANT_BOOL::from(enabled)) }.win().map_err(|e| match e.kind {
        ErrorKind::Access => {
            Error { message: "Task Scheduler refused: this task needs administrator rights to change".into(), ..e }
        }
        _ => e,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(path: &str, command: &str) -> TaskFacts {
        TaskFacts { path: path.into(), command: command.into(), enabled: true, ..Default::default() }
    }

    #[test]
    fn tasks_that_start_at_sign_in_or_with_windows_are_listed() {
        let program = r"C:\Program Files (x86)\RivaTuner Statistics Server\RTSS.exe";
        let rtss = item(TaskFacts { at_sign_in: true, ..task(r"\RTSS", program) }).unwrap();
        assert_eq!((rtss.id.as_str(), rtss.name.as_str()), (r"task:\RTSS", "RTSS"));
        assert_eq!(rtss.source, StartupSource::TaskAtSignIn);
        assert!(rtss.is_enabled && rtss.is_machine_wide());
        assert_eq!(rtss.executable_path.as_deref(), Some(program));

        let updater = item(TaskFacts {
            at_start: true,
            enabled: false,
            arguments: "/silent".into(),
            ..task(r"\Vendor\Updater", r#""C:\Vendor\up.exe""#)
        })
        .unwrap();
        assert_eq!((updater.source, updater.is_enabled), (StartupSource::TaskAtStart, false));
        assert_eq!(updater.name, "Updater");
        assert_eq!(updater.executable_path.as_deref(), Some(r"C:\Vendor\up.exe"));
        assert_eq!(updater.command, r#""C:\Vendor\up.exe" /silent"#);
    }

    #[test]
    fn tasks_on_a_schedule_and_tasks_without_a_program_are_not() {
        assert_eq!(item(task(r"\Nightly", r"C:\Tools\nightly.exe")), None);
        assert_eq!(item(TaskFacts { at_sign_in: true, ..task(r"\ComHandler", "") }), None);
    }

    /// Task Scheduler's own tool must say the same. Starts it, so it is slow and run by hand.
    #[test]
    #[ignore = "compares with schtasks.exe on this PC"]
    fn the_list_is_the_one_schtasks_gives() {
        let dump = nostos_sys::tool::run_default("schtasks.exe", &["/query", "/xml"]).unwrap().output;
        let (mut expected, mut paths) = (Vec::new(), Vec::new());
        for part in dump.split("<!-- ").skip(1) {
            let (path, xml) = part.split_once(" -->").unwrap();
            let active = |tag: &str| {
                xml.match_indices(&format!("<{tag}")).any(|(at, _)| {
                    let rest = &xml[at..];
                    let empty = rest.find("/>").unwrap_or(usize::MAX) < rest[1..].find('<').unwrap_or(usize::MAX);
                    let end = rest.find(&format!("</{tag}>")).unwrap_or(0);
                    empty || !rest[..end].contains("<Enabled>false</Enabled>")
                })
            };
            let settings = xml.split_once("<Settings>").map_or("", |s| s.1.split("</Settings>").next().unwrap());
            if path.starts_with(r"\Microsoft\") {
                continue;
            }
            paths.push(path.to_string());
            if (active("LogonTrigger") || active("BootTrigger")) && xml.contains("<Command>") {
                expected.push((format!("task:{path}"), !settings.contains("<Enabled>false</Enabled>")));
            }
        }
        expected.sort();
        paths.sort();
        let started = std::time::Instant::now();
        let mut all: Vec<_> = Scheduler::connect().unwrap().tasks().into_iter().map(|t| t.path).collect();
        println!("{} tasks in {:?}", all.len(), started.elapsed());
        all.sort();
        assert_eq!(all, paths);
        let mut found: Vec<_> = list().into_iter().map(|i| (i.id, i.is_enabled)).collect();
        found.sort();
        println!("{} start with Windows", found.len());
        assert_eq!(found, expected);
    }
}
