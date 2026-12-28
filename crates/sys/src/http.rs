//! HTTPS through WinHTTP: the system's proxy, certificates and TLS, and nothing to ship.

use std::ffi::c_void;
use std::sync::Arc;
use std::time::Duration;

use nostos_core::{Cancel, Error, ErrorKind, Result};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{PCWSTR, PWSTR, w};

use crate::{WinResult, from_pwstr, wide};

struct Session(*mut c_void);

// WinHTTP's handles may be used from any thread.
unsafe impl Send for Session {}
unsafe impl Sync for Session {}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn owned(handle: *mut c_void) -> Result<Session> {
    if handle.is_null() { Err(network(crate::last_error())) } else { Ok(Session(handle)) }
}

fn network(e: Error) -> Error {
    let message = match e.code.map(|c| c & 0xFFFF) {
        Some(12002) => "the server did not answer in time".to_string(),
        Some(12007) => "the server's address could not be found".to_string(),
        Some(12029) => "could not connect to the server".to_string(),
        Some(12030) => "the connection was closed".to_string(),
        Some(12175) => "a secure connection could not be made".to_string(),
        _ => e.message.clone(),
    };
    Error { kind: ErrorKind::Io, message, code: e.code }
}

pub struct Response {
    pub status: u32,
    /// `Content-Length`, when the server sent one.
    pub length: Option<u64>,
    // Closed in this order: request, connection, session.
    request: Session,
    _connection: Session,
    _client: Client,
}

/// Keeps connections open from one request to the next. Cloning shares it.
#[derive(Clone)]
pub struct Client(Arc<Session>);

impl Client {
    /// Without `http2`, requests running at the same time each get a connection of their own.
    pub fn new(timeout: Duration, http2: bool) -> Result<Self> {
        let none = PCWSTR::null();
        unsafe {
            let session = owned(WinHttpOpen(w!("Nostos"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, none, none, 0))?;
            let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
            WinHttpSetTimeouts(session.0, ms, ms, ms, ms).win()?;
            if http2 {
                let flag = WINHTTP_PROTOCOL_FLAG_HTTP2.to_le_bytes();
                let _ = WinHttpSetOption(Some(session.0), WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, Some(&flag));
            }
            Ok(Self(Arc::new(session)))
        }
    }
}

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: &'a [u8],
    pub timeout: Duration,
}

impl<'a> Request<'a> {
    pub fn get(url: &'a str) -> Self {
        Self { method: "GET", url, headers: &[], body: &[], timeout: Duration::from_secs(30) }
    }

    /// Follows redirects, but never from HTTPS to HTTP.
    pub fn send(&self) -> Result<Response> {
        self.send_with(&Client::new(self.timeout, true)?, self.body.len() as u32, |_| Ok(()))
    }

    /// Over a client's connections, whose own timeout counts. `write` sends whatever `body` does
    /// not hold of the `length` bytes the request promises.
    pub fn send_with(
        &self,
        client: &Client,
        length: u32,
        write: impl FnOnce(&Upload) -> Result<()>,
    ) -> Result<Response> {
        let url = wide(self.url);
        let mut parts = URL_COMPONENTS {
            dwStructSize: size_of::<URL_COMPONENTS>() as u32,
            dwHostNameLength: u32::MAX,
            dwUrlPathLength: u32::MAX,
            dwExtraInfoLength: u32::MAX,
            ..Default::default()
        };
        unsafe {
            WinHttpCrackUrl(&url[..url.len() - 1], 0, &mut parts)
                .map_err(|_| Error::invalid(format!("'{}' is not a web address", self.url)))?;
            let host = slice(parts.lpszHostName, parts.dwHostNameLength);
            let path = slice(parts.lpszUrlPath, parts.dwUrlPathLength + parts.dwExtraInfoLength);
            let (host, path) = (wide(host), wide(path));

            let connection = owned(WinHttpConnect(client.0.0, PCWSTR(host.as_ptr()), parts.nPort, 0))?;
            let secure = parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;
            let method = wide(self.method);
            let request = owned(WinHttpOpenRequest(
                connection.0,
                PCWSTR(method.as_ptr()),
                PCWSTR(path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) },
            ))?;

            let headers: String = self.headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
            if !headers.is_empty() {
                let headers = wide(headers);
                WinHttpAddRequestHeaders(request.0, &headers[..headers.len() - 1], WINHTTP_ADDREQ_FLAG_ADD).win()?;
            }
            let body = (!self.body.is_empty()).then(|| self.body.as_ptr().cast());
            WinHttpSendRequest(request.0, None, body, self.body.len() as u32, length, 0).win().map_err(network)?;
            write(&Upload(&request))?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut()).win().map_err(network)?;

            let mut response =
                Response { status: 0, length: None, request, _connection: connection, _client: client.clone() };
            response.status = response.number(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
            response.length = response.header("Content-Length").and_then(|v| v.trim().parse().ok());
            Ok(response)
        }
    }
}

/// A request whose body is still going out.
pub struct Upload<'a>(&'a Session);

impl Upload<'_> {
    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        let mut written = 0;
        unsafe { WinHttpWriteData(self.0.0, Some(bytes.as_ptr().cast()), bytes.len() as u32, &mut written) }
            .win()
            .map_err(network)
    }
}

unsafe fn slice(p: PWSTR, length: u32) -> String {
    if p.is_null() {
        return String::new();
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p.0, length as usize) })
}

impl Response {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    fn number(&self, what: u32) -> Option<u32> {
        let (mut value, mut size) = (0u32, 4u32);
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                what | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut value).cast()),
                &mut size,
                std::ptr::null_mut(),
            )
        }
        .ok()
        .map(|()| value)
    }

    pub fn header(&self, name: &str) -> Option<String> {
        let name = wide(name);
        let mut buffer = vec![0u16; 2048];
        let mut size = (buffer.len() * 2) as u32;
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_CUSTOM,
                PCWSTR(name.as_ptr()),
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
                std::ptr::null_mut(),
            )
            .ok()?;
            Some(from_pwstr(PWSTR(buffer.as_mut_ptr())))
        }
    }

    /// Fills part of `buffer`; zero means the end.
    pub fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let mut read = 0;
        unsafe { WinHttpReadData(self.request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut read) }
            .win()
            .map_err(network)?;
        Ok(read as usize)
    }

    /// The whole body, refusing one larger than `limit`.
    pub fn bytes(mut self, limit: usize, cancel: &Cancel) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(self.length.unwrap_or(0).min(limit as u64) as usize);
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            cancel.check()?;
            match self.read(&mut buffer)? {
                0 => return Ok(out),
                n if out.len() + n > limit => return Err(Error::new(ErrorKind::Io, "the answer was too large")),
                n => out.extend_from_slice(&buffer[..n]),
            }
        }
    }
}
