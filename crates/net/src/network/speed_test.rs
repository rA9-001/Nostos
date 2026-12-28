//! Download and upload speed against Cloudflare's speed-test servers, with ping measured the
//! whole time.
//!
//! The speed is the lesser half. The point is how much the ping rises when the line is full: that
//! is bufferbloat, the router or modem queueing packets instead of dropping them, and the usual
//! reason a game lags while someone else in the house watches a video.
//!
//! Uses data: about nine seconds of the line flat out each way, capped at 1.5 GB down.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use nostos_checks::system_check::network_checks::SpeedTestResult;
use nostos_core::{Cancel, Error, ErrorKind, Result};
use nostos_sys::http::{Client, Request};

use super::network_probe::{INTERNET, INTERNET_TARGET, pings};
use super::ping::Ping;

pub const DOWN_URL: &str = "https://speed.cloudflare.com/__down?bytes=";
pub const UP_URL: &str = "https://speed.cloudflare.com/__up";

const PHASE: Duration = Duration::from_secs(9);
const WARM_UP: Duration = Duration::from_millis(1500);
const PING_EVERY: Duration = Duration::from_millis(150);
const DOWN_CAP: u64 = 1_500_000_000;
const STREAMS: usize = 6;
const DOWN_BYTES: u32 = 50_000_000;
const UP_BYTES: u32 = 8_000_000;
const CHUNK: usize = 64 * 1024;

/// The phases, for the page to say which one is running.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Idle,
    Download,
    Upload,
}

pub fn run(progress: &dyn Fn(Step), cancel: &Cancel) -> Result<SpeedTestResult> {
    progress(Step::Idle);
    cancel.check()?;
    let idle = pings(INTERNET_TARGET, 10);
    progress(Step::Download);
    let (down_mbps, loaded_down_ms) = loaded(download, cancel)?;
    progress(Step::Upload);
    let (up_mbps, loaded_up_ms) = loaded(upload, cancel)?;
    let idle_ms = idle.median_ms.unwrap_or(loaded_down_ms.min(loaded_up_ms));
    Ok(SpeedTestResult { down_mbps, up_mbps, idle_ms, loaded_down_ms, loaded_up_ms })
}

struct Line {
    bytes: AtomicU64,
    stop: AtomicBool,
}

/// Ends the streams however the phase ends.
struct Stop(Arc<Line>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.stop.store(true, Relaxed);
    }
}

type Transfer = fn(&Client, &Line) -> Result<()>;

/// One direction: the streams flat out for [`PHASE`], ping throughout. Mbit/s and median ping.
fn loaded(transfer: Transfer, cancel: &Cancel) -> Result<(f64, f64)> {
    // One connection per stream: over HTTP/2 they would share its flow control.
    let client = Client::new(Duration::from_secs(30), false)?;
    let line = Arc::new(Line { bytes: AtomicU64::new(0), stop: AtomicBool::new(false) });
    let stop = Stop(line.clone());
    for _ in 0..STREAMS {
        let (client, line) = (client.clone(), line.clone());
        // Not waited for: one stuck on a dead line ends by its timeout.
        std::thread::spawn(move || {
            while !line.stop.load(Relaxed) {
                if transfer(&client, &line).is_err() {
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        });
    }

    let start = Instant::now();
    // Speed is counted after the connections have ramped up, not from a cold start.
    let mut counted: Option<(Duration, u64)> = None;
    let mut times = Vec::new();
    let mut ping = Ping::new();
    while start.elapsed() < PHASE && line.bytes.load(Relaxed) < DOWN_CAP {
        let round = start.elapsed();
        if counted.is_none() && round >= WARM_UP {
            counted = Some((round, line.bytes.load(Relaxed)));
        }
        let answer = ping.as_mut().map(|p| p.send(INTERNET, 1000));
        if start.elapsed() >= WARM_UP {
            // One that got lost in the queue is as bad as one that waited in it.
            times.extend(answer.map(|ms| ms.unwrap_or(1000.0)));
        }
        if cancel.sleep(PING_EVERY.saturating_sub(start.elapsed() - round)) {
            return Err(Error::cancelled());
        }
    }

    let (from, before) = counted.unwrap_or_default();
    let seconds = (start.elapsed() - from).as_secs_f64();
    let bytes = line.bytes.load(Relaxed) - before;
    drop(stop);

    if bytes == 0 && times.is_empty() {
        return Err(Error::new(ErrorKind::Io, "The speed test server could not be reached."));
    }
    times.sort_by(f64::total_cmp);
    Ok((bytes as f64 * 8.0 / seconds / 1e6, times.get(times.len() / 2).copied().unwrap_or(0.0)))
}

fn download(client: &Client, line: &Line) -> Result<()> {
    let url = format!("{DOWN_URL}{DOWN_BYTES}");
    let mut response = Request::get(&url).send_with(client, 0, |_| Ok(()))?;
    if !response.is_success() {
        return Err(Error::new(ErrorKind::Io, format!("the server answered {}", response.status)));
    }
    let mut buffer = vec![0u8; CHUNK];
    while !line.stop.load(Relaxed) {
        match response.read(&mut buffer)? {
            0 => break,
            n => line.bytes.fetch_add(n as u64, Relaxed),
        };
    }
    Ok(())
}

fn upload(client: &Client, line: &Line) -> Result<()> {
    let filler = filler();
    let headers = [("Content-Type", "application/octet-stream")];
    let request = Request { method: "POST", headers: &headers, ..Request::get(UP_URL) };
    let mut response = request.send_with(client, UP_BYTES, |body| {
        let mut left = UP_BYTES as usize;
        while left > 0 {
            if line.stop.load(Relaxed) {
                return Err(Error::cancelled());
            }
            let n = left.min(CHUNK);
            body.write(&filler[..n])?;
            line.bytes.fetch_add(n as u64, Relaxed);
            left -= n;
        }
        Ok(())
    })?;
    // Read to its end, or the connection is not used again.
    while response.read(&mut [0; 1024])? > 0 {}
    Ok(())
}

/// Bytes nothing on the way can compress.
fn filler() -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut out = Vec::with_capacity(CHUNK);
    while out.len() < CHUNK {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend(state.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_called_off_before_it_loads_the_line_loads_nothing() {
        let cancel = Cancel::new();
        cancel.cancel();
        let steps = std::cell::RefCell::new(Vec::new());
        assert!(run(&|s| steps.borrow_mut().push(s), &cancel).unwrap_err().is_cancelled());
        assert_eq!(*steps.borrow(), [Step::Idle]);
    }

    #[test]
    fn the_filler_does_not_repeat() {
        let filler = filler();
        assert_eq!(filler.len(), CHUNK);
        let distinct: std::collections::HashSet<_> = filler.as_chunks::<8>().0.iter().collect();
        assert_eq!(distinct.len(), CHUNK / 8);
    }
}
