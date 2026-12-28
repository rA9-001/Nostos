//! Runs a program that comes with Windows and reads what it prints.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows::Win32::Globalization::{CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

pub struct ToolResult {
    pub exit_code: i32,
    pub output: String,
    pub error: String,
}

impl ToolResult {
    pub fn ok(&self) -> bool {
        self.exit_code == 0
    }
}

/// Runs `tool` from System32, never one of the same name found on the PATH. `None` when it could
/// not be started; exit code -1 when it was still running after `timeout` and was ended.
pub fn run<S: AsRef<std::ffi::OsStr>>(tool: &str, args: &[S], timeout: Duration) -> Option<ToolResult> {
    run_path(&crate::paths::system32().join(tool), args, timeout)
}

/// The usual fifteen seconds.
pub fn run_default<S: AsRef<std::ffi::OsStr>>(tool: &str, args: &[S]) -> Option<ToolResult> {
    run(tool, args, Duration::from_secs(15))
}

pub fn run_path<S: AsRef<std::ffi::OsStr>>(
    program: &std::path::Path,
    args: &[S],
    timeout: Duration,
) -> Option<ToolResult> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .ok()?;

    // Both pipes are drained while it runs: a full one would stop the program for good.
    let drain = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    };
    let output = drain(Box::new(child.stdout.take()?));
    let error = drain(Box::new(child.stderr.take()?));

    let until = Instant::now() + timeout;
    let mut pause = 1;
    let exit_code = loop {
        match child.try_wait().ok()? {
            Some(status) => break status.code().unwrap_or(-1),
            None if Instant::now() >= until => {
                let _ = child.kill();
                let _ = child.wait();
                break -1;
            }
            None => std::thread::sleep(Duration::from_millis(pause)),
        }
        pause = (pause * 2).min(20);
    };

    Some(ToolResult {
        exit_code,
        output: decode(&output.join().unwrap_or_default()),
        error: decode(&error.join().unwrap_or_default()),
    })
}

/// Console tools answer in UTF-16 with a mark, in UTF-8, or in the console's old code page.
pub fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest.as_chunks().0.iter().map(|&unit| u16::from_le_bytes(unit)).collect();
        return String::from_utf16_lossy(&units);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    unsafe {
        let size = MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, None);
        let mut buffer = vec![0u16; size.max(0) as usize];
        MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, Some(&mut buffer));
        String::from_utf16_lossy(&buffer)
    }
}
