use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::messages::*;
use super::{PIPE_NAME, PROTOCOL_VERSION, commands};
use crate::{Error, ErrorKind, Result};

/// Client half of the control pipe. One connection carries many requests, so applying a tweak
/// is a single write. Errors of kind `Unavailable` mean the service is not there to ask.
pub struct OptimizerClient {
    pipe: Mutex<BufReader<File>>,
}

impl OptimizerClient {
    /// How long [`connect`](Self::connect) usually waits.
    pub const TIMEOUT: Duration = Duration::from_secs(3);

    pub fn connect(timeout: Duration) -> Result<Self> {
        Self::connect_to(PIPE_NAME, timeout)
    }

    /// For the tests of the service, which must not meet an installed one.
    pub fn connect_to(pipe_name: &str, timeout: Duration) -> Result<Self> {
        const PIPE_BUSY: i32 = 231;
        let path = format!(r"\\.\pipe\{pipe_name}");
        let until = Instant::now() + timeout;
        loop {
            // Not there and busy both pass: the service may be starting, or serving others.
            match OpenOptions::new().read(true).write(true).open(&path) {
                Ok(pipe) => return Ok(Self { pipe: Mutex::new(BufReader::new(pipe)) }),
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    return Err(Error::unavailable(
                        "The optimizer service refused this account. The control pipe only accepts the account \
                         that installed the service, plus administrators.",
                    ));
                }
                Err(e) if e.kind() != std::io::ErrorKind::NotFound && e.raw_os_error() != Some(PIPE_BUSY) => {
                    return Err(e.into());
                }
                Err(_) => {}
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::unavailable("The background service of Nostos is not running."));
            }
            std::thread::sleep(left.min(Duration::from_millis(20)));
        }
    }

    /// Round-trips one request. Concurrent callers queue rather than interleave.
    pub fn send(&self, request: &IpcRequest) -> Result<IpcResponse> {
        let mut line = serde_json::to_vec(request)?;
        line.push(b'\n');

        let mut pipe = self.pipe.lock().unwrap_or_else(PoisonError::into_inner);
        pipe.get_mut().write_all(&line)?;
        line.clear();
        pipe.read_until(b'\n', &mut line)?;
        drop(pipe);

        if line.is_empty() {
            return Err(Error::unavailable("The service closed the connection."));
        }
        serde_json::from_slice(&line).map_err(|_| Error::unavailable("The service returned an unreadable response."))
    }

    fn call<T: DeserializeOwned>(&self, command: &str) -> Result<T> {
        answer(command, self.send(&IpcRequest::create(command))?)
    }

    fn call_with<T: DeserializeOwned>(&self, command: &str, payload: &impl Serialize) -> Result<T> {
        answer(command, self.send(&IpcRequest::with_payload(command, payload)?)?)
    }

    /// Also checks that both sides speak the same protocol.
    pub fn ping(&self) -> Result<PingResult> {
        let result: PingResult = self.call(commands::PING)?;
        if result.protocol_version != PROTOCOL_VERSION {
            return Err(Error::new(
                ErrorKind::Unavailable,
                format!(
                    "Protocol mismatch: this client speaks v{PROTOCOL_VERSION}, the installed service speaks v{}. \
                     Reinstall the service to match.",
                    result.protocol_version
                ),
            ));
        }
        Ok(result)
    }

    pub fn status(&self, request: &ChangeRequest) -> Result<Vec<TweakStatusSummary>> {
        self.call_with(commands::STATUS, request)
    }

    pub fn apply(&self, request: &ChangeRequest) -> Result<Vec<ChangeResult>> {
        self.call_with(commands::APPLY, request)
    }

    pub fn revert(&self, request: &ChangeRequest) -> Result<Vec<ChangeResult>> {
        self.call_with(commands::REVERT, request)
    }

    pub fn journal(&self, tail: i32) -> Result<Vec<JournalLine>> {
        self.call_with(commands::JOURNAL, &JournalRequest { tail })
    }

    pub fn profiles(&self) -> Result<Vec<ProfileSummary>> {
        self.call(commands::PROFILES)
    }

    pub fn apply_profile(&self, request: &ApplyProfileRequest) -> Result<Vec<ChangeResult>> {
        self.call_with(commands::APPLY_PROFILE, request)
    }

    /// Switches a machine-wide startup entry. There is no call for listing them: the list is
    /// readable without any privilege, so the app reads it itself.
    pub fn startup_set(&self, request: &StartupSetRequest) -> Result<StartupSetResult> {
        self.call_with(commands::STARTUP_SET, request)
    }

    /// When each program last ran, as Windows' Prefetch folder remembers it.
    pub fn program_runs(&self) -> Result<Vec<ProgramRun>> {
        self.call(commands::PROGRAM_RUNS)
    }

    pub fn network_repair(&self, request: &NetworkRepairRequest) -> Result<NetworkRepairResult> {
        self.call_with(commands::NETWORK_REPAIR, request)
    }

    /// Downloads and installs one Windows update. Can take minutes.
    pub fn windows_update_install(&self, request: &WindowsUpdateInstallRequest) -> Result<WindowsUpdateInstallResult> {
        self.call_with(commands::WINDOWS_UPDATE_INSTALL, request)
    }

    /// Asks the service to install the latest release over itself. Takes as long as the download.
    pub fn self_update(&self, request: &SelfUpdateRequest) -> Result<SelfUpdateResult> {
        self.call_with(commands::SELF_UPDATE, request)
    }
}
