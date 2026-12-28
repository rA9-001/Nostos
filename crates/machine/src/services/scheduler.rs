//! Task Scheduler through its own interface instead of schtasks.exe: no program to start, no text
//! to take apart, and errors with a number instead of words in the PC's language.

use nostos_core::Result;
use nostos_sys::WinResult;
use nostos_sys::com::{self, ComGuard};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::TaskScheduler::{
    IExecAction, IRegisteredTask, ITaskDefinition, ITaskFolder, ITaskService, TASK_ACTION_EXEC, TASK_CREATE_OR_UPDATE,
    TASK_CREATION, TASK_ENUM_HIDDEN, TASK_LOGON_INTERACTIVE_TOKEN, TASK_TRIGGER_BOOT, TASK_TRIGGER_LOGON,
    TaskScheduler,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, Interface};

/// What the startup list needs to know of a task.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskFacts {
    /// From the root: `\Vendor\Updater`.
    pub path: String,
    pub enabled: bool,
    /// Whether it has a trigger of the kind that is switched on.
    pub at_sign_in: bool,
    pub at_start: bool,
    /// Of the first program it starts. Empty when it starts none.
    pub command: String,
    pub arguments: String,
}

/// A connection to the scheduler of this PC. The interfaces are declared before the guard, so
/// they are released while COM is still there.
pub struct Scheduler {
    service: ITaskService,
    root: ITaskFolder,
    _com: ComGuard,
}

impl Scheduler {
    pub fn connect() -> Result<Self> {
        let com = ComGuard::mta();
        let service: ITaskService = com::create(&TaskScheduler)?;
        let none = VARIANT::default();
        unsafe {
            service.Connect(&none, &none, &none, &none).win()?;
            let root = service.GetFolder(&BSTR::from("\\")).win()?;
            Ok(Self { service, root, _com: com })
        }
    }

    /// `DOMAIN\name` of the account this is connected as, which is the one running this.
    pub fn account(&self) -> Result<String> {
        unsafe { Ok(format!("{}\\{}", self.service.ConnectedDomain().win()?, self.service.ConnectedUser().win()?)) }
    }

    /// Every task this account may read, except those in `\Microsoft\`, which are Windows itself.
    /// One that will not be read is left out.
    pub fn tasks(&self) -> Vec<TaskFacts> {
        let mut found = Vec::new();
        collect(&self.root, true, &mut found);
        found
    }

    pub fn task(&self, path: &str) -> Result<IRegisteredTask> {
        unsafe { self.root.GetTask(&BSTR::from(path)) }.win()
    }

    /// Makes a task from its XML, or replaces the one there, for this account's own sign-in.
    pub fn register(&self, path: &str, xml: &str) -> Result<()> {
        self.submit(path, xml, TASK_CREATE_OR_UPDATE)
    }

    fn submit(&self, path: &str, xml: &str, how: TASK_CREATION) -> Result<()> {
        let none = VARIANT::default();
        let logon = TASK_LOGON_INTERACTIVE_TOKEN;
        match unsafe { self.root.RegisterTask(&BSTR::from(path), &BSTR::from(xml), how.0, &none, &none, logon, &none) }
        {
            // Only validating succeeds without a task to give back.
            Err(e) if e.code().is_err() => Err(e).win(),
            _ => Ok(()),
        }
    }

    /// Makes sure a folder below the root is there, and those above it.
    pub fn create_folder(&self, path: &str) -> Result<()> {
        let path = path.trim_end_matches('\\');
        for end in path.match_indices('\\').map(|(at, _)| at).skip(1).chain([path.len()]) {
            let folder = BSTR::from(&path[..end]);
            unsafe {
                if self.root.GetFolder(&folder).is_err() {
                    self.root.CreateFolder(&folder, &VARIANT::default()).win()?;
                }
            }
        }
        Ok(())
    }

    pub fn delete_task(&self, path: &str) -> Result<()> {
        unsafe { self.root.DeleteTask(&BSTR::from(path), 0) }.win()
    }

    /// Windows refuses while anything is left in it.
    pub fn delete_folder(&self, path: &str) -> Result<()> {
        unsafe { self.root.DeleteFolder(&BSTR::from(path.trim_end_matches('\\')), 0) }.win()
    }
}

fn collect(folder: &ITaskFolder, root: bool, found: &mut Vec<TaskFacts>) {
    unsafe {
        if let Ok(tasks) = folder.GetTasks(TASK_ENUM_HIDDEN.0) {
            for index in 1..=tasks.Count().unwrap_or(0) {
                found.extend(tasks.get_Item(&VARIANT::from(index)).and_then(|task| read(&task)));
            }
        }
        if let Ok(folders) = folder.GetFolders(0) {
            for index in 1..=folders.Count().unwrap_or(0) {
                let Ok(folder) = folders.get_Item(&VARIANT::from(index)) else { continue };
                let windows = root && folder.Name().is_ok_and(|n| n.to_string().eq_ignore_ascii_case("Microsoft"));
                if !windows {
                    collect(&folder, false, found);
                }
            }
        }
    }
}

fn read(task: &IRegisteredTask) -> windows::core::Result<TaskFacts> {
    unsafe {
        let definition = task.Definition()?;
        let mut facts = TaskFacts { path: task.Path()?.to_string(), ..Default::default() };
        let mut enabled = VARIANT_BOOL::default();
        definition.Settings()?.Enabled(&mut enabled)?;
        facts.enabled = enabled.as_bool();
        read_triggers(&definition, &mut facts)?;
        if facts.at_sign_in || facts.at_start {
            read_program(&definition, &mut facts)?;
        }
        Ok(facts)
    }
}

unsafe fn read_triggers(definition: &ITaskDefinition, facts: &mut TaskFacts) -> windows::core::Result<()> {
    unsafe {
        let triggers = definition.Triggers()?;
        let mut count = 0;
        triggers.Count(&mut count)?;
        for index in 1..=count {
            let trigger = triggers.get_Item(index)?;
            let (mut kind, mut enabled) = Default::default();
            trigger.Type(&mut kind)?;
            trigger.Enabled(&mut enabled)?;
            facts.at_sign_in |= kind == TASK_TRIGGER_LOGON && enabled.as_bool();
            facts.at_start |= kind == TASK_TRIGGER_BOOT && enabled.as_bool();
        }
        Ok(())
    }
}

unsafe fn read_program(definition: &ITaskDefinition, facts: &mut TaskFacts) -> windows::core::Result<()> {
    unsafe {
        let actions = definition.Actions()?;
        let mut count = 0;
        actions.Count(&mut count)?;
        for index in 1..=count {
            let action = actions.get_Item(index)?;
            let mut kind = Default::default();
            action.Type(&mut kind)?;
            if kind == TASK_ACTION_EXEC {
                let program: IExecAction = action.cast()?;
                let (mut command, mut arguments) = (BSTR::new(), BSTR::new());
                program.Path(&mut command)?;
                program.Arguments(&mut arguments)?;
                facts.command = command.to_string().trim().into();
                facts.arguments = arguments.to_string().trim().into();
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use windows::Win32::System::TaskScheduler::TASK_VALIDATE_ONLY;

    use super::*;

    /// Lets Task Scheduler check a task's XML. Registers nothing.
    pub fn validate(xml: &str) -> Result<()> {
        Scheduler::connect()?.submit(r"\NostosTest", xml, TASK_VALIDATE_ONLY)
    }

    #[test]
    fn a_task_or_folder_that_is_not_there_is_said_to_be_missing() {
        let scheduler = Scheduler::connect().unwrap();
        let missing = scheduler.task(r"\NostosNoSuchTask").unwrap_err();
        assert_eq!(missing.kind, nostos_core::ErrorKind::NotFound);
        let user = std::env::var("USERNAME").unwrap_or_default();
        assert!(scheduler.account().unwrap().to_lowercase().ends_with(&format!("\\{}", user.to_lowercase())));
    }
}
