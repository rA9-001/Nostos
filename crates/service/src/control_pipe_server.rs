//! The control pipe: the only way in to a LocalSystem process that can rewrite HKLM.
//!
//! What keeps it safe, most important first:
//!
//! 1. Who may open it is explicit: SYSTEM, administrators, and the accounts recorded when the
//!    service was installed. Never everyone. A pipe anybody can write to would hand SYSTEM to any
//!    program on the PC, and that is the bug most tools of this kind actually ship.
//! 2. It answers this PC only, never the network.
//! 3. Requests have a size limit, so a caller cannot choose how much memory this process takes.
//! 4. A request that fails is an answer to that one caller. It never takes down the listener.
//!
//! One thread waits for clients, and each client has a thread while it is connected. All of them
//! sleep in Windows until something arrives; nothing here polls.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use nostos_core::ipc::{IpcRequest, IpcResponse, MAX_REQUEST_BYTES};
use nostos_core::log::Log;
use nostos_core::{Error, ErrorKind, Result};
use nostos_sys::{Handle, WinResult, last_error, wide, win_error};
use nostos_system::service_control::service_configuration::ServiceConfiguration;
use windows::Win32::Foundation::{ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::PCWSTR;

use crate::security::{self, SecurityDescriptor};

const MAX_CLIENTS: usize = 4;
const BUFFER_BYTES: usize = 8192;

/// Read, write and synchronize: enough to send requests and read the answers. Not enough to
/// change who may use the pipe, or to add an instance of it and pose as this service.
const CLIENT_RIGHTS: &str = "0x12019b";

/// How long a client may take over the rest of a request it began, or over reading its answer.
/// Between requests it may be silent for as long as it likes: the app stays connected.
const PATIENCE: Duration = Duration::from_secs(30);

/// So that something that goes on failing, like a pipe name in use, does not fill the log.
const BACK_OFF: Duration = Duration::from_secs(2);

pub type Handler<'a> = dyn Fn(&IpcRequest) -> Result<IpcResponse> + Sync + 'a;

pub struct ControlPipeServer {
    path: Vec<u16>,
    security: SecurityDescriptor,
    log: Log,
    /// Log who connects and what they ask. Finding out a name can take a moment, so it is only
    /// done when somebody is there to read it.
    verbose: bool,
    /// False until the pipe's name is ours.
    named: AtomicBool,
    /// Which of the pipe's instances have a client.
    taken: [AtomicBool; MAX_CLIENTS],
    /// Set when one of them is free again.
    freed: Handle,
    /// Set once, for good.
    stopping: Handle,
}

impl ControlPipeServer {
    pub fn new(pipe_name: &str, configuration: &ServiceConfiguration, log: Log, verbose: bool) -> Result<Self> {
        Ok(Self {
            path: wide(format!(r"\\.\pipe\{pipe_name}")),
            security: SecurityDescriptor::parse(&access_rules(configuration, &log)?)?,
            log,
            verbose,
            named: AtomicBool::new(false),
            taken: Default::default(),
            freed: event(false)?,
            stopping: event(true)?,
        })
    }

    /// Serves clients until [`stop`](Self::stop), and returns when the last request is finished.
    pub fn run(&self, handler: &Handler) {
        thread::scope(|scope| {
            while let Some(client) = self.next_client() {
                // Without a thread the client is dropped here, which hangs up on it.
                let served = thread::Builder::new().spawn_scoped(scope, move || self.serve(&client, handler));
                if let Err(e) = served {
                    self.log.warn(format!("pipe: no thread for a client: {e}"));
                }
            }
        });
    }

    pub fn stop(&self) {
        let _ = unsafe { SetEvent(self.stopping.get()) };
    }

    /// `None` once the server is stopping.
    fn next_client(&self) -> Option<Client<'_>> {
        loop {
            let Some(index) = self.taken.iter().position(|taken| !taken.load(Ordering::Acquire)) else {
                if self.stopped_within(None, Some(&self.freed)) {
                    return None;
                }
                continue;
            };
            match self.listen(index) {
                Ok(client) => return Some(client),
                Err(e) if e.is_cancelled() => return None,
                Err(e) => {
                    self.log.warn(format!("pipe listener {index}: {e}"));
                    if self.stopped_within(Some(BACK_OFF), None) {
                        return None;
                    }
                }
            }
        }
    }

    /// Waits for as long as `limit`, or for `other`. True when it was the stop that ended it.
    fn stopped_within(&self, limit: Option<Duration>, other: Option<&Handle>) -> bool {
        let events: Vec<_> = [&self.stopping].into_iter().chain(other).map(Handle::get).collect();
        unsafe { WaitForMultipleObjects(&events, false, milliseconds(limit)) == WAIT_OBJECT_0 }
    }

    fn listen(&self, index: usize) -> Result<Client<'_>> {
        // The first one must be the first there is. Otherwise another program took the name, and
        // joining it would let that program pose as this service.
        let named = self.named.load(Ordering::Relaxed);
        let flags = if named { Default::default() } else { FILE_FLAG_FIRST_PIPE_INSTANCE };
        let pipe = Handle(unsafe {
            CreateNamedPipeW(
                PCWSTR(self.path.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | flags,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                MAX_CLIENTS as u32,
                BUFFER_BYTES as u32,
                BUFFER_BYTES as u32,
                0,
                Some(&self.security.attributes()),
            )
        });
        if !pipe.is_valid() {
            return Err(last_error());
        }
        self.named.store(true, Ordering::Relaxed);
        let client = Client { server: self, index, done: event(true)?, pipe };
        client.transfer(None, |pipe, overlapped| match unsafe { ConnectNamedPipe(pipe, Some(overlapped)) } {
            // It was faster than this line, and Windows does not set the event for that.
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => Ok(false),
            other => other.map(|()| true),
        })?;
        self.taken[index].store(true, Ordering::Release);
        Ok(client)
    }

    fn serve(&self, client: &Client, handler: &Handler) {
        let caller = if self.verbose { client.account() } else { String::new() };
        if self.verbose {
            self.log.debug(format!("pipe: connection from {caller}"));
        }
        let mut received = Vec::new();
        loop {
            let answered = client.request(&mut received).and_then(|line| {
                let Some(line) = line else { return Ok(false) };
                let mut answer = serde_json::to_vec(&self.answer(&caller, &line, handler)?)?;
                answer.push(b'\n');
                client.send(&answer)?;
                Ok(true)
            });
            match answered {
                Ok(true) => {}
                Ok(false) => break,
                // Without hanging up on the client, which may still be reading its last answer.
                Err(e) if e.is_cancelled() => return,
                Err(e) => {
                    self.log.warn(format!("pipe listener {}: {e}", client.index));
                    break;
                }
            }
        }
        // Only this gives the place free while the client keeps its end open.
        let _ = unsafe { DisconnectNamedPipe(client.pipe.get()) };
        if self.verbose {
            self.log.debug(format!("pipe: {caller} disconnected"));
        }
    }

    /// An error here is the stop and nothing else: whatever goes wrong with a request is told to
    /// the caller, and the service goes on.
    fn answer(&self, caller: &str, line: &[u8], handler: &Handler) -> Result<IpcResponse> {
        let line = line.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(line);
        let mut id = "unknown".to_string();
        let answer = serde_json::from_slice::<Option<IpcRequest>>(line)
            .map_err(Error::from)
            .and_then(|request| request.ok_or_else(|| Error::invalid("empty request")))
            .and_then(|request| {
                id.clone_from(&request.id);
                if self.verbose {
                    self.log.debug(format!("pipe: {caller} -> {}", request.command));
                }
                handler(&request)
            });
        answer.or_else(|e| {
            if e.is_cancelled() {
                return Err(e);
            }
            self.log.warn(format!("pipe: request failed: {e}"));
            Ok(IpcResponse::failure(&id, e.message))
        })
    }
}

/// One connected client. Hangs up when it is dropped, and gives its place to the next.
struct Client<'a> {
    server: &'a ControlPipeServer,
    index: usize,
    /// Set by Windows at the end of each transfer.
    done: Handle,
    pipe: Handle,
}

impl Drop for Client<'_> {
    fn drop(&mut self) {
        // The pipe first: its place is free only when Windows no longer counts it.
        drop(std::mem::replace(&mut self.pipe, Handle(HANDLE::default())));
        self.server.taken[self.index].store(false, Ordering::Release);
        let _ = unsafe { SetEvent(self.server.freed.get()) };
    }
}

impl Client<'_> {
    /// Runs one transfer to its end, or until the server stops or the time is up. `start` says
    /// whether Windows will set the event for it. Returns the number of bytes.
    fn transfer(
        &self,
        limit: Option<Duration>,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> windows::core::Result<bool>,
    ) -> Result<usize> {
        let mut overlapped = OVERLAPPED { hEvent: self.done.get(), ..Default::default() };
        let mut interrupted = None;
        match start(self.pipe.get(), &mut overlapped) {
            Ok(true) => {}
            Ok(false) => return Ok(0),
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                let events = [self.done.get(), self.server.stopping.get()];
                let ended = unsafe { WaitForMultipleObjects(&events, false, milliseconds(limit)) };
                if ended != WAIT_OBJECT_0 {
                    let _ = unsafe { CancelIoEx(self.pipe.get(), Some(&overlapped)) };
                    interrupted = Some(if ended.0 == WAIT_OBJECT_0.0 + 1 {
                        Error::cancelled()
                    } else {
                        Error::new(ErrorKind::Timeout, "the client did not go on in time")
                    });
                }
            }
            Err(e) => return Err(win_error(e)),
        }
        // Also after a cancel: until this returns, Windows may still write to the caller's buffer
        // and to `overlapped`.
        let mut bytes = 0;
        let result = unsafe { GetOverlappedResult(self.pipe.get(), &overlapped, &mut bytes, true) };
        interrupted.map_or(Ok(()), Err)?;
        result.win()?;
        Ok(bytes as usize)
    }

    /// The next line, without its end. `None` when the client hung up. `received` keeps what came
    /// after the line for the next call.
    fn request(&self, received: &mut Vec<u8>) -> Result<Option<Vec<u8>>> {
        let mut searched = 0;
        loop {
            let end = received[searched..].iter().position(|&b| b == b'\n').map(|at| searched + at);
            if end.unwrap_or(received.len()) > MAX_REQUEST_BYTES {
                return Err(Error::invalid(format!("request exceeded {MAX_REQUEST_BYTES} bytes and was refused")));
            }
            if let Some(end) = end {
                let rest = received.split_off(end + 1);
                return Ok(Some(trimmed(std::mem::replace(received, rest))));
            }
            searched = received.len();

            received.resize(searched + BUFFER_BYTES, 0);
            let limit = (searched > 0).then_some(PATIENCE);
            let read = self.transfer(limit, |pipe, overlapped| {
                unsafe { ReadFile(pipe, Some(&mut received[searched..]), None, Some(overlapped)) }.map(|()| true)
            });
            received.truncate(searched + *read.as_ref().unwrap_or(&0));
            match read {
                Ok(0) => {}
                Err(e) if e.code == Some(ERROR_BROKEN_PIPE.to_hresult().0) => {}
                other => {
                    other?;
                    continue;
                }
            }
            // The last request need not end in a new line.
            let last = std::mem::take(received);
            return Ok((!last.is_empty()).then(|| trimmed(last)));
        }
    }

    fn send(&self, mut bytes: &[u8]) -> Result<()> {
        while !bytes.is_empty() {
            let sent = self.transfer(Some(PATIENCE), |pipe, overlapped| {
                unsafe { WriteFile(pipe, Some(bytes), None, Some(overlapped)) }.map(|()| true)
            })?;
            bytes = &bytes[sent..];
        }
        Ok(())
    }

    /// For the log.
    fn account(&self) -> String {
        let mut process = 0;
        unsafe { GetNamedPipeClientProcessId(self.pipe.get(), &mut process) }
            .ok()
            .and_then(|()| security::account_of_process(process))
            .unwrap_or_else(|| "unknown".into())
    }
}

fn trimmed(mut line: Vec<u8>) -> Vec<u8> {
    while line.last().is_some_and(|b| matches!(b, b'\r' | b'\n')) {
        line.pop();
    }
    line
}

/// The pipe's access rules as SDDL.
fn access_rules(configuration: &ServiceConfiguration, log: &Log) -> Result<String> {
    // The account this runs as needs everything: only then may it create more than one instance
    // of the pipe. For the installed service that is SYSTEM; in the foreground it is the user.
    let own = ServiceConfiguration::current_user_sid()?;
    let mut rules = format!("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{own})");
    for sid in &configuration.allowed_sids {
        match security::normal_sid(sid) {
            Some(sid) => rules.push_str(&format!("(A;;{CLIENT_RIGHTS};;;{sid})")),
            None => log.warn(format!("ignoring malformed SID in service.json: '{sid}'")),
        }
    }
    Ok(rules)
}

fn event(manual_reset: bool) -> Result<Handle> {
    unsafe { CreateEventW(None, manual_reset, false, None) }.map(Handle).win()
}

fn milliseconds(limit: Option<Duration>) -> u32 {
    limit.map_or(INFINITE, |limit| limit.as_millis() as u32)
}
