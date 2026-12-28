#![windows_subsystem = "windows"]

use nostos_app::startup::{carried_files::Carried, embedded_service};
use nostos_apps::apps::winget_batch;
use nostos_checks::watch::watch_alerts;
use nostos_core::paths;
use nostos_system::updates::update_installer::UpdateInstaller;

fn main() {
    nostos_sys::time::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The same file also does small jobs for other processes, without a window.
    match args.first().map(String::as_str) {
        Some(winget_batch::ARGUMENT) if args.len() >= 2 => {
            let _ = winget_batch::run(&args[1], &args[2..]);
            return;
        }
        Some(embedded_service::SETUP_ARGUMENT) => {
            std::process::exit(embedded_service::set_up_elevated(args.get(1).map(String::as_str)))
        }
        Some(embedded_service::EXTRACT_ARGUMENT) => {
            std::process::exit(embedded_service::extract(args.get(1).map(String::as_str)))
        }
        _ => {}
    }

    let beside = nostos_sys::paths::current_dir_of_exe();
    let has = |arg: &str| args.iter().any(|a| a.eq_ignore_ascii_case(arg));
    if has("--portable")
        || beside.join("portable.txt").exists()
        || !beside.join(embedded_service::EXE_NAME).is_file()
            && (beside.join("data").is_dir() || !Carried::Service.is_there())
    {
        // A folder that cannot be written to is told about in the window.
        let _ = paths::use_portable_root(beside.join("data"));
    }
    UpdateInstaller::clean_up_displaced_build();
    if let Err(e) = nostos_app::run(has(watch_alerts::OPEN_ARGUMENT)) {
        nostos_app::startup::report_fatal(&e.to_string());
    }
}
