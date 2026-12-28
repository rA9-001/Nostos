//! The connection: what it is, how fast it is, and putting it right.

pub mod dns_probe;
pub mod dns_servers;
pub mod network_interface;
pub mod network_probe;
pub mod network_repair;
pub mod ping;
pub mod speed_test;
pub mod tcp_stack;
pub mod wifi_info;

use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{PCSTR, PCWSTR};

/// A function of a Windows DLL that not every Windows has. Linked the usual way, one that is
/// missing would keep the whole program from starting.
fn optional_function(library: PCWSTR, name: PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe { GetProcAddress(LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?, name) }
}
