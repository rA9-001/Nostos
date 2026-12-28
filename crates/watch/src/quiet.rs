//! What keeps a program that runs all day out of the way: it waits without using the processor,
//! does long work in the background, and gives memory back afterwards.

use std::cell::UnsafeCell;
use std::thread;
use std::time::Duration;

use nostos_core::Result;
use nostos_sys::{Handle, WinResult};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::NetworkManagement::IpHelper::NotifyAddrChange;
use windows::Win32::System::IO::OVERLAPPED;
use windows::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
use windows::Win32::System::Threading::*;
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;

/// How much later than asked Windows may wake the watcher, so that it can do so together with
/// something else.
const TOLERANCE: Duration = Duration::from_secs(5);

/// A network that just changed needs a moment before it can be judged.
const SETTLE: Duration = Duration::from_secs(15);

/// Waits for the next look, or for the network to change. Windows sets an event for that; no
/// thread of ours waits for it.
pub struct Waiter {
    timer: Handle,
    changed: Handle,
    /// Windows writes to it for as long as a request is open, which is as long as the program
    /// runs. Never freed.
    request: &'static UnsafeCell<OVERLAPPED>,
}

impl Waiter {
    pub fn new() -> Result<Self> {
        let timer = Handle(unsafe { CreateWaitableTimerW(None, false, None) }.win()?);
        let changed = Handle(unsafe { CreateEventW(None, false, false, None) }.win()?);
        let request = UnsafeCell::new(OVERLAPPED { hEvent: changed.get(), ..Default::default() });
        let waiter = Self { timer, changed, request: Box::leak(Box::new(request)) };
        waiter.listen();
        Ok(waiter)
    }

    /// Asks for the next change of an IPv4 address: a cable, a Wi-Fi, a VPN. Should Windows
    /// refuse, the watcher still looks every minute.
    fn listen(&self) {
        let mut unused = HANDLE::default();
        unsafe { NotifyAddrChange(&mut unused, self.request.get()) };
    }

    /// Waits for `time`, or less when the network changes: then true. Time asleep does not
    /// count, so a PC that wakes up gets its network back before it is judged.
    pub fn wait(&self, time: Duration) -> bool {
        let until = awake() + time;
        loop {
            let left = until.saturating_sub(awake());
            // Relative, in 100 ns.
            let due = -((left.as_nanos() / 100) as i64);
            let tolerance = TOLERANCE.min(time / 10).as_millis() as u32;
            if unsafe { SetWaitableTimerEx(self.timer.get(), &due, 0, None, None, None, tolerance) }.is_err() {
                thread::sleep(left);
                return false;
            }
            let handles = [self.changed.get(), self.timer.get()];
            if unsafe { WaitForMultipleObjects(&handles, false, INFINITE) } == WAIT_OBJECT_0 {
                self.listen();
                return true;
            }
            if awake() + Duration::from_millis(100) >= until {
                return false;
            }
        }
    }

    /// Lets a network that just changed settle, and folds the burst of notices Windows sends
    /// into this one.
    pub fn settle(&self) {
        thread::sleep(SETTLE);
        if unsafe { WaitForSingleObject(self.changed.get(), 0) } == WAIT_OBJECT_0 {
            self.listen();
        }
    }
}

/// How long the PC has been running, without the time it slept.
fn awake() -> Duration {
    let mut time = 0;
    let _ = unsafe { QueryUnbiasedInterruptTime(&mut time) };
    Duration::from_nanos(time.saturating_mul(100))
}

/// Says once that nothing here is in a hurry: Windows picks the efficient cores and a low clock.
pub fn no_hurry() {
    let mask = PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: mask,
        StateMask: mask,
    };
    let size = size_of_val(&state) as u32;
    // Windows before 11 refuses the second part, and then keeps its usual ways.
    let _ =
        unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw const state).cast(), size) };
}

/// Does something long, with many files to look at, in the time and with the disk nobody else
/// wants. Not for the looks at the network: a busy game would starve those, and a starved look
/// is an outage that never was.
pub fn in_background<T>(work: impl FnOnce() -> T) -> T {
    let process = unsafe { GetCurrentProcess() };
    let _ = unsafe { SetPriorityClass(process, PROCESS_MODE_BACKGROUND_BEGIN) };
    let result = work();
    let _ = unsafe { SetPriorityClass(process, PROCESS_MODE_BACKGROUND_END) };
    result
}

/// Gives back the memory the last look needed.
pub fn give_memory_back() {
    // HEAP_OPTIMIZE_RESOURCES_INFORMATION: version 1, no flags. For every heap.
    let caches = [1u32, 0];
    unsafe {
        let _ = HeapSetInformation(None, HeapOptimizeResources, Some((&raw const caches).cast()), size_of_val(&caches));
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// A change of the network ends a wait early, which can happen on any PC, so only the longest
    /// it may take is checked.
    #[test]
    fn a_wait_ends_when_it_should() {
        let waiter = Waiter::new().unwrap();
        let from = Instant::now();
        let changed = waiter.wait(Duration::from_millis(300));
        assert!(changed || from.elapsed() >= Duration::from_millis(190), "{:?}", from.elapsed());
        assert!(from.elapsed() < Duration::from_secs(5), "{:?}", from.elapsed());
    }

    #[test]
    fn a_change_ends_the_wait() {
        let waiter = Waiter::new().unwrap();
        unsafe { SetEvent(waiter.changed.get()) }.unwrap();
        let from = Instant::now();
        assert!(waiter.wait(Duration::from_secs(60)));
        assert!(from.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn background_work_returns_what_it_found_and_ends() {
        assert_eq!(in_background(|| 7), 7);
        assert_ne!(unsafe { GetPriorityClass(GetCurrentProcess()) }, IDLE_PRIORITY_CLASS.0);
        give_memory_back();
    }
}
