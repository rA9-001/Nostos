//! What each part of the System check costs on this PC. Reads only.
//! `cargo run --release -p nostos-machine --example system_probe`

use std::time::Instant;

use nostos_machine::services::{
    boot_times, power_schemes, running_programs, startup_items, startup_services, startup_tasks,
};
use nostos_machine::system_check::{
    battery_probe, displays, drive_health_probe, graphics_adapters, privacy_probe, security_probe, smbios, storage,
    system_probe,
};

fn time<T>(what: &str, read: impl Fn() -> T) {
    let mut first = None;
    let mut best = f64::MAX;
    for _ in 0..5 {
        let started = Instant::now();
        drop(read());
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        first.get_or_insert(ms);
        best = best.min(ms);
    }
    println!("{what:<20} first {:>7.2} ms   best {best:>7.2} ms", first.unwrap_or_default());
}

fn main() {
    // The whole first, while nothing is loaded or cached for this process.
    time("whole pass", || system_probe::read(|| None, |_| {}));
    time("security", security_probe::read);
    time("displays", displays::read);
    time("graphics", graphics_adapters::read);
    time("privacy", privacy_probe::read);
    time("drives", storage::read_drives);
    time("drive health", drive_health_probe::read);
    time("libraries", storage::read_libraries);
    time("memory", smbios::read_memory_modules);
    time("batteries", battery_probe::read);
    time("power plans", || power_schemes::copies_of(power_schemes::ULTIMATE_PERFORMANCE));
    time("startup, quick", || startup_items::list(false));
    time("startup tasks", startup_tasks::list);
    time("startup services", startup_services::list);
    time("startup, all", || startup_items::list(true));
    time("running programs", running_programs::snapshot);
    time("boot times", || boot_times::read(10));
    if std::env::args().any(|a| a == "--facts") {
        println!("{:#?}", system_probe::read(|| None, |_| {}));
    }
}
