//! What is running now, by executable, so the startup list can say what each entry costs. Copies
//! are added together: Discord runs as a handful of processes from one file.

use std::collections::HashMap;

use nostos_core::Timestamp;
use nostos_sys::Handle;
use windows::Win32::Foundation::{FILETIME, STATUS_INFO_LENGTH_MISMATCH, UNICODE_STRING};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

use crate::ntdll::NtQuerySystemInformation;

/// A program running right now: when its first copy started and what all its copies use.
#[derive(Clone, Debug, PartialEq)]
pub struct RunningProgram {
    pub path: String,
    /// `None` when Windows would not say.
    pub start_utc: Option<Timestamp>,
    pub memory_bytes: i64,
    pub processes: i32,
}

/// Programs by full path, and by name those whose path Windows keeps to itself (services, mostly).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunningSnapshot {
    by_path: HashMap<String, RunningProgram>,
    by_name: HashMap<String, RunningProgram>,
}

impl RunningSnapshot {
    pub fn find(&self, executable: Option<&str>) -> Option<&RunningProgram> {
        let key = executable.filter(|e| !e.is_empty())?.to_lowercase();
        self.by_path.get(&key).or_else(|| {
            let file = key.rsplit(['\\', '/']).next()?;
            self.by_name.get(file.rsplit_once('.').map_or(file, |(stem, _)| stem))
        })
    }

    fn add(&mut self, name: &str, known: Option<(String, Timestamp)>, memory: i64) {
        let (map, path, start) = match known {
            Some((path, start)) => (&mut self.by_path, path, Some(start)),
            None => (&mut self.by_name, name.strip_suffix(".exe").unwrap_or(name).to_string(), None),
        };
        let program = map.entry(path.to_lowercase()).or_insert(RunningProgram {
            path,
            start_utc: start,
            memory_bytes: 0,
            processes: 0,
        });
        program.start_utc = program.start_utc.min(start);
        program.memory_bytes += memory;
        program.processes += 1;
    }
}

/// The head of SYSTEM_PROCESS_INFORMATION, up to the last field used here.
#[repr(C)]
struct ProcessEntry {
    next_entry_offset: u32,
    number_of_threads: u32,
    reserved: [i64; 6],
    image_name: UNICODE_STRING,
    base_priority: i32,
    process_id: usize,
    parent_process_id: usize,
    handle_count: u32,
    session_id: u32,
    unique_process_key: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
}

const SYSTEM_PROCESS_INFORMATION: u32 = 5;

/// Names and memory come from the one list Task Manager reads. Only path and start time need a
/// handle, opened with the least access there is.
pub fn snapshot() -> RunningSnapshot {
    let mut found = RunningSnapshot::default();
    let Some(buffer) = process_list() else { return found };
    let mut at = 0;
    loop {
        // The kernel wrote these entries: aligned, and chained inside the buffer.
        let entry = unsafe { &*buffer.as_ptr().cast::<u8>().add(at).cast::<ProcessEntry>() };
        // 0 is the idle process and 4 the kernel.
        if !matches!(entry.process_id, 0 | 4) {
            let name = if entry.image_name.Buffer.is_null() {
                String::new()
            } else {
                let units = usize::from(entry.image_name.Length) / 2;
                String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(entry.image_name.Buffer.0, units) })
            };
            found.add(&name, describe(entry.process_id as u32), entry.working_set_size as i64);
        }
        if entry.next_entry_offset == 0 {
            return found;
        }
        at += entry.next_entry_offset as usize;
    }
}

fn process_list() -> Option<Vec<u64>> {
    let mut size = 512 * 1024;
    // The list can grow between two calls, so this asks again with room to spare.
    for _ in 0..8 {
        let mut buffer = vec![0u64; size / 8];
        let mut needed = 0;
        let status = unsafe {
            NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, buffer.as_mut_ptr().cast(), size as u32, &mut needed)
        };
        if status != STATUS_INFO_LENGTH_MISMATCH {
            return status.is_ok().then_some(buffer);
        }
        size = (needed as usize + 64 * 1024).next_multiple_of(8);
    }
    None
}

fn describe(id: u32) -> Option<(String, Timestamp)> {
    unsafe {
        let process = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?);
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        QueryFullProcessImageNameW(process.get(), PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut size).ok()?;
        let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
        GetProcessTimes(process.get(), &mut created, &mut exited, &mut kernel, &mut user).ok()?;
        Some((String::from_utf16_lossy(&buffer[..size as usize]), nostos_sys::time::from_filetime(created)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_are_added_together_and_the_first_start_counts() {
        let mut found = RunningSnapshot::default();
        found.add("Discord.exe", Some((r"C:\Discord.exe".into(), Timestamp(20))), 100);
        found.add("Discord.exe", Some((r"c:\discord.EXE".into(), Timestamp(10))), 50);
        found.add("BraveUpdate.exe", None, 7);
        let discord = found.find(Some(r"C:\DISCORD.exe")).unwrap();
        assert_eq!((discord.start_utc, discord.memory_bytes, discord.processes), (Some(Timestamp(10)), 150, 2));
        let service = found.find(Some(r"C:\Program Files\Brave\BraveUpdate.exe")).unwrap();
        assert_eq!((service.start_utc, service.memory_bytes), (None, 7));
        assert_eq!(found.find(None), None);
        assert_eq!(found.find(Some(r"C:\other.exe")), None);
    }

    #[test]
    fn this_program_is_running() {
        let me = nostos_sys::paths::current_exe();
        let found = snapshot();
        let program = found.find(me.to_str()).unwrap();
        assert!(program.memory_bytes > 0 && program.start_utc.unwrap() < Timestamp::now());
    }
}
