//! The privileged half of Nostos: a LocalSystem service, and the commands that set it up.
#![cfg(windows)]

mod apply_update;
mod control_pipe_server;
mod file_log_sink;
mod optimizer_daemon;
mod security;
mod self_updater;
#[cfg(test)]
mod test;
mod windows_service_host;

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::sync::OnceLock;

use nostos_core::ipc::PIPE_NAME;
use nostos_core::log::{Log, LogLevel};
use nostos_core::{Cancel, ErrorKind, Result, paths};
use nostos_sys::paths as folders;
use nostos_system::removal::system_removal;
use nostos_system::service_control::service_configuration::ServiceConfiguration;
use nostos_system::service_control::service_installer::{self, SERVICE_NAME, ServiceState};
use windows::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::BOOL;

use file_log_sink::FileLogSink;
use optimizer_daemon::OptimizerDaemon;

const USAGE: &str = r#"
Nostos.Service - the privileged half of Nostos

You do not normally run this by hand. Launching the desktop app sets it up for you.

Commands
  setup         Install and start in one step. What the app runs, elevated.
  install       Register the service without starting it.
  uninstall     Stop and remove the service. Does NOT revert applied tweaks.
  remove        Remove the service AND the data folder. The elevated half of the
                app's "Remove Nostos from this PC"; reverts nothing by itself.
  start / stop  Control the installed service.
  status        Report whether the service is installed and running.
  run           Entry point used by the Service Control Manager.
  --console     Run the daemon in the foreground, for development.
"#;

/// `println!` ends the program when whoever reads its output has gone away.
macro_rules! say {
    ($($text:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), $($text)*);
    }};
}
macro_rules! complain {
    ($($text:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), $($text)*);
    }};
}
use {complain, say};

fn main() -> ExitCode {
    paths::set_base_folders(folders::program_data(), folders::local_app_data());
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let command = args.first().map_or_else(|| "help".into(), |c| c.to_lowercase());
    let argument = |i: usize| args.get(i).map(String::as_str);
    ExitCode::from(match command.as_str() {
        "setup" => guarded(|| setup(argument(1))),
        "install" => guarded(install),
        "uninstall" => guarded(uninstall),
        "remove" => guarded(remove),
        "start" => guarded(|| {
            service_installer::start()?;
            say!("Started. State: {}", service_installer::query_state());
            Ok(0)
        }),
        "stop" => guarded(|| {
            service_installer::stop()?;
            say!("Stopped. State: {}", service_installer::query_state());
            Ok(0)
        }),
        "apply-update" => guarded(|| apply_update::run(argument(1), argument(2))),
        "status" => {
            let configuration = ServiceConfiguration::path();
            say!("Service:  {}", service_installer::query_state());
            if configuration.is_file() {
                say!("Config:   {}", configuration.display());
            } else {
                say!("Config:   (defaults)");
            }
            0
        }
        "run" => run_service(),
        "console" | "--console" => run_console(),
        _ => {
            say!("{USAGE}");
            if matches!(command.as_str(), "help" | "--help" | "-h") { 0 } else { 2 }
        }
    })
}

fn guarded(action: impl FnOnce() -> Result<u8>) -> u8 {
    action().unwrap_or_else(|e| {
        if e.kind == ErrorKind::Access {
            complain!("{e}");
        } else {
            complain!("error  {e}");
        }
        1
    })
}

/// One elevated call that leaves the service installed and running. This is what the app starts
/// when it sets itself up, so that there is one prompt and not one per step.
fn setup(sid: Option<&str>) -> Result<u8> {
    let own = folders::current_exe();
    let registered = service_installer::query_binary_path();
    let repointing = registered.as_ref().is_some_and(|path| !folders::same(path, &own));

    // A running service goes on executing the file it was started with: without this, pointing
    // it elsewhere would report success and change nothing until the next restart.
    if repointing && service_installer::query_state() == ServiceState::Running {
        service_installer::stop()?;
    }

    // Also when it is installed already: this adds the caller to the accounts admitted on the
    // pipe, which is how a second user of the PC gets access.
    service_installer::install(&own, sid)?;
    if registered.is_none() {
        say!("Installed '{SERVICE_NAME}'.");
    } else if repointing {
        say!("Re-pointed '{SERVICE_NAME}' at {}", own.display());
    } else {
        say!("Already installed.");
    }

    service_installer::start()?;
    say!("State: {}", service_installer::query_state());
    Ok(0)
}

fn install() -> Result<u8> {
    let own = folders::current_exe();
    service_installer::install(&own, None)?;
    say!("Registered '{SERVICE_NAME}'.");
    say!("  Binary:  {}", own.display());
    say!("  Account: LocalSystem, delayed auto-start");
    say!("  Config:  {}", ServiceConfiguration::path().display());
    Ok(0)
}

fn uninstall() -> Result<u8> {
    service_installer::uninstall()?;
    say!("Uninstalled '{SERVICE_NAME}'.");
    say!();
    say!("Tweaks already applied to this machine were NOT reverted -- removing the");
    say!("service is not the same as undoing its changes. Use Revert everything in Nostos");
    say!("first if that is what you wanted; the journal is still on disk either way.");
    Ok(0)
}

/// The elevated half of "remove Nostos from this PC". The app has reverted every tweak before it
/// starts this; what is left is what an ordinary user cannot delete.
///
/// It takes no arguments on purpose: an elevated process that deletes a folder named by an
/// unelevated caller would delete anything for anybody. It only touches paths it works out itself.
fn remove() -> Result<u8> {
    service_installer::uninstall()?;
    say!("Removed '{SERVICE_NAME}'.");

    let root = paths::root();
    let mut leftovers = Vec::new();
    if root.is_dir() {
        system_removal::delete_tree(root, &mut leftovers);
        if root.is_dir() {
            say!("Could not fully delete {}: {} file(s) remain.", root.display(), leftovers.len());
        } else {
            say!("Deleted {}.", root.display());
        }
    }
    for leftover in &leftovers {
        complain!("  left behind: {}", leftover.display());
    }
    // What the service itself unpacked for its last update.
    system_removal::delete_tree(&self_updater::system_state_root(), &mut Vec::new());

    // Where the one-file download installs the service, and where its user cannot delete it. This
    // process runs from there, so the folder goes a moment after it exits; only that folder, and
    // only when this is running from it.
    let installed = self_updater::one_file_install_directory();
    if folders::same(&folders::current_dir_of_exe(), &installed) {
        delete_soon(&installed)?;
        say!("Deleting {} once this exits.", installed.display());
    }
    // Not an error even when files remain. The service is gone, which only this process could do;
    // the caller looks at the disk again and reports the rest itself.
    Ok(0)
}

/// Deletes a folder about three seconds from now, when this process has let go of it.
fn delete_soon(folder: &Path) -> Result<()> {
    let system = folders::system32();
    Command::new(system.join("cmd.exe"))
        // As cmd reads it, not as other programs do: with /s it drops the outer quotes and takes
        // the rest as it is. Quotes escaped with a backslash would end up in the folder's name.
        .raw_arg(format!("/d /s /c \"ping -n 4 127.0.0.1 >nul & rmdir /s /q \"{}\"\"", folder.display()))
        .current_dir(system)
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;
    Ok(())
}

/// Started by the Service Control Manager.
fn run_service() -> u8 {
    let log = || Log::new(FileLogSink::new(paths::logs_directory(), LogLevel::Info, false));
    let started = windows_service_host::run_as_service(move |stopping| {
        // Not before here: run by hand, this command has nothing to do with the data folder.
        let _ = paths::ensure_created();
        let log = log();
        OptimizerDaemon::new(ServiceConfiguration::load(), log.clone())
            .and_then(|daemon| daemon.run(PIPE_NAME, stopping))
            .inspect_err(|e| log.error("the service workload faulted", Some(e)))
    });
    match started {
        Ok(true) => 0,
        Ok(false) => {
            // Said out loud, because a program that silently does nothing costs an afternoon.
            complain!(
                "This process was not launched by the Service Control Manager.\n\
                 Use '--console' to run the daemon in the foreground, or 'setup' to install it."
            );
            2
        }
        Err(e) => {
            log().error("the service host failed", Some(&e));
            1
        }
    }
}

/// The same daemon in the foreground, without the SCM: how the pipe is tried in development.
fn run_console() -> u8 {
    static CONSOLE: OnceLock<(Log, Cancel)> = OnceLock::new();
    unsafe extern "system" fn on_control(event: u32) -> BOOL {
        let Some((log, stopping)) = CONSOLE.get().filter(|_| event == CTRL_C_EVENT || event == CTRL_BREAK_EVENT) else {
            return false.into();
        };
        complain!();
        log.info("Ctrl+C received, shutting down");
        stopping.cancel();
        true.into()
    }

    let _ = paths::ensure_created();
    let log = Log::new(FileLogSink::new(paths::logs_directory(), LogLevel::Debug, true));
    let (log, stopping) = CONSOLE.get_or_init(|| (log, Cancel::new()));
    let run = || {
        let mut configuration = ServiceConfiguration::load();
        if configuration.allowed_sids.is_empty() {
            // Otherwise only SYSTEM and administrators could reach the pipe, and every client
            // would fail with an access error that explains nothing.
            configuration.allowed_sids.push(ServiceConfiguration::current_user_sid()?);
            log.warn("no service.json found; allowing the current user on the control pipe for this run");
        }
        let _ = unsafe { SetConsoleCtrlHandler(Some(on_control), true) };
        let mut daemon = OptimizerDaemon::new(configuration, log.clone())?;
        daemon.verbose = true;
        daemon.run(PIPE_NAME, stopping)
    };
    match run() {
        Ok(()) => 0,
        Err(e) if e.is_cancelled() => 0,
        Err(e) => {
            log.error("the daemon faulted", Some(&e));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_folder_with_a_space_in_its_name_is_gone_a_moment_later() {
        let folder = test::folder("delete soon");
        std::fs::write(folder.join("Nostos.Service.exe"), b"x").unwrap();
        delete_soon(&folder).unwrap();
        assert!(folder.exists());
        let until = Instant::now() + Duration::from_secs(20);
        while folder.exists() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(!folder.exists());
    }
}
