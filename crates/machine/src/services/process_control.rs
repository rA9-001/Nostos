//! Tuning one running process from the outside: its priority and its part in EcoQoS. Everything
//! here ends when the process does. Nothing reads or writes another process's memory.

use std::fmt;

use nostos_core::{Error, ErrorKind, Result};
use nostos_sys::{Handle, WinResult, last_error};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetPriorityClass, GetProcessInformation,
    HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, OpenProcess, PROCESS_ACCESS_RIGHTS,
    PROCESS_CREATION_FLAGS, PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SYNCHRONIZE,
    ProcessPowerThrottling, REALTIME_PRIORITY_CLASS, SetPriorityClass, SetProcessInformation, WaitForSingleObject,
};

/// Written into journals by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcessPriorityClass {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
    RealTime,
}

impl ProcessPriorityClass {
    const ALL: [(Self, PROCESS_CREATION_FLAGS); 6] = [
        (Self::Idle, IDLE_PRIORITY_CLASS),
        (Self::BelowNormal, BELOW_NORMAL_PRIORITY_CLASS),
        (Self::Normal, NORMAL_PRIORITY_CLASS),
        (Self::AboveNormal, ABOVE_NORMAL_PRIORITY_CLASS),
        (Self::High, HIGH_PRIORITY_CLASS),
        (Self::RealTime, REALTIME_PRIORITY_CLASS),
    ];

    /// By name, ignoring case.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().map(|p| p.0).find(|p| p.to_string().eq_ignore_ascii_case(name.trim()))
    }

    fn flags(self) -> PROCESS_CREATION_FLAGS {
        Self::ALL[self as usize].1
    }
}

impl fmt::Display for ProcessPriorityClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

/// What the scheduler has been told about a process. Written into journals by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QosMode {
    /// Nothing: Windows decides, which on Windows 11 can mean throttling.
    SystemManaged,
    /// Throttled.
    Efficiency,
    /// Never throttled.
    HighPerformance,
}

impl QosMode {
    pub fn parse(name: &str) -> Option<Self> {
        [Self::SystemManaged, Self::Efficiency, Self::HighPerformance].into_iter().find(|m| m.to_string() == name)
    }
}

impl fmt::Display for QosMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

pub fn get_priority(pid: u32) -> Result<ProcessPriorityClass> {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let class = unsafe { GetPriorityClass(process.get()) };
    if class == 0 {
        return Err(last_error());
    }
    let known = ProcessPriorityClass::ALL.iter().find(|p| p.1.0 == class);
    known.map(|p| p.0).ok_or_else(|| Error::other(format!("process {pid} has unknown priority class {class}")))
}

pub fn set_priority(pid: u32, priority: ProcessPriorityClass) -> Result<()> {
    let process = open(pid, PROCESS_SET_INFORMATION)?;
    unsafe { SetPriorityClass(process.get(), priority.flags()) }.win()
}

pub fn get_qos(pid: u32) -> Result<QosMode> {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut state =
        PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
    unsafe {
        GetProcessInformation(
            process.get(),
            ProcessPowerThrottling,
            (&raw mut state).cast(),
            size_of_val(&state) as u32,
        )
    }
    .win()
    .map_err(|e| Error { message: format!("GetProcessInformation failed. {}", e.message), ..e })?;

    Ok(match (state.ControlMask & SPEED, state.StateMask & SPEED) {
        (0, _) => QosMode::SystemManaged,
        (_, 0) => QosMode::HighPerformance,
        _ => QosMode::Efficiency,
    })
}

const SPEED: u32 = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;

/// `SystemManaged` withdraws any opinion rather than guessing a default, so a revert really
/// restores what was there.
pub fn set_qos(pid: u32, mode: QosMode) -> Result<()> {
    let process = open(pid, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION)?;
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: if mode == QosMode::SystemManaged { 0 } else { SPEED },
        StateMask: if mode == QosMode::Efficiency { SPEED } else { 0 },
    };
    unsafe {
        SetProcessInformation(
            process.get(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of_val(&state) as u32,
        )
    }
    .win()
    .map_err(|e| Error { message: format!("SetProcessInformation failed. {}", e.message), ..e })
}

pub fn is_running(pid: u32) -> bool {
    match open(pid, PROCESS_SYNCHRONIZE) {
        // A process that has ended keeps its number for as long as anybody holds it open.
        Ok(process) => unsafe { WaitForSingleObject(process.get(), 0) != WAIT_OBJECT_0 },
        Err(e) => e.kind == ErrorKind::Access,
    }
}

fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Result<Handle> {
    // Windows rounds a process number down to a multiple of four, and would open another process.
    if pid == 0 || !pid.is_multiple_of(4) {
        return Err(Error::not_found(format!("Process with an Id of {pid} is not running.")));
    }
    unsafe { OpenProcess(access, false, pid) }.win().map(Handle).map_err(|e| match e.kind {
        // What Windows says for a number nobody has.
        ErrorKind::Invalid => Error::not_found(format!("Process with an Id of {pid} is not running.")),
        _ => Error { message: format!("OpenProcess({pid}) failed. {}", e.message), ..e },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_can_be_read_and_one_that_is_not_there_is_not_running() {
        let me = std::process::id();
        assert!(is_running(me));
        get_priority(me).unwrap();
        get_qos(me).unwrap();
        assert!(!is_running(me + 1));
        assert!(!is_running(0));
        assert_eq!(get_priority(0xFFFF_FFFC).unwrap_err().kind, ErrorKind::NotFound);
    }

    #[test]
    fn names_are_those_the_journal_holds() {
        for (priority, flags) in ProcessPriorityClass::ALL {
            assert_eq!(priority.flags(), flags);
            assert_eq!(ProcessPriorityClass::parse(&priority.to_string().to_uppercase()), Some(priority));
        }
        assert_eq!(ProcessPriorityClass::RealTime.to_string(), "RealTime");
        assert_eq!(ProcessPriorityClass::parse("fast"), None);
        assert_eq!(QosMode::parse("HighPerformance"), Some(QosMode::HighPerformance));
        assert_eq!(QosMode::parse(""), None);
    }
}
