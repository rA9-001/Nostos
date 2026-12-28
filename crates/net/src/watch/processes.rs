use windows::Win32::Foundation::{NTSTATUS, STATUS_INFO_LENGTH_MISMATCH};
use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;

pub struct RunningProcess<'a> {
    pub id: u32,
    pub session_id: u32,
    pub working_set: usize,
    /// "nostos-watch.exe"
    pub image_name: &'a [u16],
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, information: *mut u8, length: u32, returned: *mut u32) -> NTSTATUS;
}

/// Every process, from the one list Task Manager reads: it has the memory of those this account
/// may not open, and nothing is opened for it.
pub fn for_each(mut visit: impl FnMut(RunningProcess)) {
    const PROCESSES: u32 = 5;
    let mut buffer: Vec<u64> = vec![0; 64 * 1024];
    let mut needed = 0;
    loop {
        let size = size_of_val(&*buffer) as u32;
        let status = unsafe { NtQuerySystemInformation(PROCESSES, buffer.as_mut_ptr().cast(), size, &mut needed) };
        if status.is_ok() {
            break;
        }
        if status != STATUS_INFO_LENGTH_MISMATCH || needed <= size {
            return;
        }
        // With room for the processes that start before it asks again.
        buffer = vec![0; needed as usize / 8 + 8192];
    }

    let mut at = 0;
    loop {
        // Written by the kernel: aligned, and every name inside the buffer.
        let p = unsafe { &*buffer.as_ptr().byte_add(at).cast::<SYSTEM_PROCESS_INFORMATION>() };
        let name = &p.ImageName;
        visit(RunningProcess {
            id: p.UniqueProcessId.0 as usize as u32,
            session_id: p.SessionId,
            working_set: p.WorkingSetSize,
            image_name: if name.Buffer.is_null() {
                &[]
            } else {
                unsafe { std::slice::from_raw_parts(name.Buffer.0, usize::from(name.Length / 2)) }
            },
        });
        if p.NextEntryOffset == 0 {
            return;
        }
        at += p.NextEntryOffset as usize;
    }
}
