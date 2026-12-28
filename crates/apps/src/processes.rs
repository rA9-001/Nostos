//! Running programs, held by a handle: while one is held its id cannot come to mean another.

use nostos_core::Timestamp;
use nostos_sys::{Handle, from_wide};
use windows::Win32::Foundation::{FILETIME, WAIT_TIMEOUT};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::core::PWSTR;

use crate::files;

pub struct Listed {
    pub id: u32,
    pub parent: u32,
}

pub fn list() -> Vec<Listed> {
    let mut found = Vec::with_capacity(512);
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(Handle) else { return found };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot.get(), &mut entry).is_ok();
        while more {
            found.push(Listed { id: entry.th32ProcessID, parent: entry.th32ParentProcessID });
            more = Process32NextW(snapshot.get(), &mut entry).is_ok();
        }
    }
    found
}

pub struct Running {
    pub id: u32,
    pub path: String,
    started: Timestamp,
    handle: Handle,
}

impl Running {
    /// `None` for one that is gone, or not ours to stop.
    pub fn open(id: u32) -> Option<Self> {
        unsafe {
            let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
            let handle = Handle(OpenProcess(access, false, id).ok()?);
            let mut buffer = [0u16; 2048];
            let mut size = buffer.len() as u32;
            QueryFullProcessImageNameW(handle.get(), PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut size).ok()?;
            let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
            GetProcessTimes(handle.get(), &mut created, &mut exited, &mut kernel, &mut user).ok()?;
            let started = nostos_sys::time::from_filetime(created);
            Some(Self { id, path: from_wide(&buffer), started, handle })
        }
    }

    pub fn is_running(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle.get(), 0) == WAIT_TIMEOUT }
    }

    /// The program's name, without ".exe".
    pub fn name(&self) -> &str {
        let file = files::name_of(&self.path);
        file.rsplit_once('.').map_or(file, |(name, _)| name)
    }

    /// Ends it and everything it started. Never a tree this program is part of. True when it is
    /// gone or going.
    pub fn end_tree(&self) -> bool {
        let all = list();
        let mut above = std::process::id();
        // A parent's id may have been given to another program since, so the chain can loop.
        for _ in 0..64 {
            if above == self.id {
                return false;
            }
            match all.iter().find(|p| p.id == above) {
                Some(process) if process.parent != 0 => above = process.parent,
                _ => break,
            }
        }
        self.end()
    }

    fn end(&self) -> bool {
        // The parent first, so that it starts nothing more while its children are looked for.
        let ended = unsafe { TerminateProcess(self.handle.get(), u32::MAX) }.is_ok() || !self.is_running();
        for child in list().into_iter().filter(|p| p.parent == self.id && p.id != self.id) {
            if let Some(child) = Self::open(child.id).filter(|c| c.started >= self.started) {
                child.end();
            }
        }
        ended
    }
}
