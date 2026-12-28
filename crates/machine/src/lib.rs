//! Reading and changing this PC: its startup list, services, power plans and processes, and the
//! facts the System check judges.
#![cfg(windows)]

mod ntdll;
pub mod services;
pub mod system_check;
