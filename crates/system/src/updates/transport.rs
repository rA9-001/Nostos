//! What the update check in `nostos-core` leaves to Windows: HTTPS.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use nostos_core::updates::update_client::ANSWER_HEADERS;
use nostos_core::updates::{HttpAnswer, Transport, UpdateClient};
use nostos_core::{Cancel, Error, ErrorKind, Result};
use nostos_sys::http::{Request, Response};

/// How long one step may take: connecting, or waiting for the next bytes. Not the whole download.
const TIMEOUT: Duration = Duration::from_secs(60);

pub struct WinHttp;

/// An update client that talks to GitHub.
pub fn client() -> UpdateClient {
    UpdateClient::new(WinHttp)
}

impl Transport for WinHttp {
    fn get(&self, url: &str, headers: &[(&str, &str)], limit: usize) -> Result<HttpAnswer> {
        let response = Request { headers, timeout: TIMEOUT, ..Request::get(url) }.send()?;
        let headers =
            ANSWER_HEADERS.iter().filter_map(|name| Some((name.to_string(), response.header(name)?))).collect();
        Ok(HttpAnswer { status: response.status, headers, body: response.bytes(limit, &Cancel::new())? })
    }

    fn download(&self, url: &str, to: &Path, limit: u64, progress: &dyn Fn(f64), cancel: &Cancel) -> Result<()> {
        cancel.check()?;
        let response = Request { timeout: TIMEOUT, ..Request::get(url) }.send()?;
        if !response.is_success() {
            return Err(Error::new(ErrorKind::Io, format!("the server answered {}", response.status)));
        }
        let saved = save(response, to, limit, progress, cancel);
        if saved.is_err() {
            let _ = std::fs::remove_file(to);
        }
        saved
    }
}

fn save(mut response: Response, to: &Path, limit: u64, progress: &dyn Fn(f64), cancel: &Cancel) -> Result<()> {
    let expected = response.length.filter(|&n| n > 0);
    let too_large = || {
        let name = to.file_name().unwrap_or_default().to_string_lossy();
        Error::new(ErrorKind::Io, format!("'{name}' is larger than the {} MB limit; refusing it.", limit >> 20))
    };
    if expected.is_some_and(|n| n > limit) {
        return Err(too_large());
    }
    let mut file = File::create(to)?;
    let mut buffer = vec![0u8; 256 * 1024];
    let mut written = 0u64;
    loop {
        cancel.check()?;
        let read = response.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        written += read as u64;
        if written > limit {
            return Err(too_large());
        }
        file.write_all(&buffer[..read])?;
        if let Some(expected) = expected {
            progress((written as f64 / expected as f64).min(1.0));
        }
    }
    match expected {
        // The connection can end early without being an error to Windows.
        Some(expected) if written != expected => Err(Error::new(ErrorKind::Io, "the download was cut short")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::io::Read;
    use std::net::TcpListener;

    /// Answers one request with exactly these bytes, and returns the address and the request.
    fn serve(answer: Vec<u8>) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/Nostos.exe", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                request.push(byte[0]);
            }
            let _ = stream.write_all(&answer);
            String::from_utf8(request).unwrap()
        });
        (url, served)
    }

    fn answer(head: &str, body: &[u8]) -> Vec<u8> {
        [format!("HTTP/1.1 {head}\r\nConnection: close\r\n\r\n").as_bytes(), body].concat()
    }

    #[test]
    fn an_answer_comes_with_its_status_and_the_headers_the_check_reads() {
        let (url, served) = serve(answer("403 Forbidden\r\nx-ratelimit-remaining: 0\r\nContent-Length: 2", b"no"));
        let got = WinHttp.get(&url, &[("User-Agent", "Nostos/1.2.3")], 100).unwrap();
        assert_eq!((got.status, got.body.as_slice()), (403, &b"no"[..]));
        assert_eq!(got.header("X-RateLimit-Remaining"), Some("0"));
        assert_eq!(got.header("X-RateLimit-Reset"), None);
        assert!(served.join().unwrap().contains("Nostos/1.2.3"));
    }

    #[test]
    fn a_file_is_saved_whole_or_not_at_all() {
        let folder = crate::test_folder("transport");
        let to = folder.join("Nostos.exe");
        let body: Vec<u8> = (0..=255).cycle().take(700_000).collect();
        let whole = format!("200 OK\r\nContent-Length: {}", body.len());

        let (url, _) = serve(answer(&whole, &body));
        let seen = RefCell::new(Vec::new());
        WinHttp.download(&url, &to, 1 << 20, &|f| seen.borrow_mut().push(f), &Cancel::new()).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), body);
        let seen = seen.into_inner();
        assert!(seen.is_sorted() && seen.last() == Some(&1.0));

        let endless = answer("200 OK", &body);
        for (bytes, limit) in [
            (answer("404 Not Found\r\nContent-Length: 4", b"gone"), 1 << 20),
            (answer(&whole, &body[..1000]), 1 << 20),
            (answer(&whole, &body), 1000),
            (endless, 1000),
        ] {
            std::fs::write(&to, "old").unwrap();
            let (url, _) = serve(bytes);
            assert!(WinHttp.download(&url, &to, limit, &|_| {}, &Cancel::new()).is_err());
            assert!(!to.exists() || std::fs::read(&to).unwrap() == b"old");
        }

        let cancel = Cancel::new();
        cancel.cancel();
        assert!(WinHttp.download(&url, &to, 1 << 20, &|_| {}, &cancel).unwrap_err().is_cancelled());
    }
}
