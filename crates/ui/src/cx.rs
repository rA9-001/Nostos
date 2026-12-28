//! What an event handler can ask for besides changing the state: work on another thread, a
//! timer, the clipboard, the window.

use std::any::Any;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub(crate) const WM_WAKE: u32 = WM_APP + 1;

type Then<S> = Box<dyn FnOnce(&mut S, &mut Cx<S>)>;
type Payload = Box<dyn Any + Send>;
type OnProgress<S> = Box<dyn FnMut(&mut S, &mut Cx<S>, Payload)>;
type OnDone<S> = Box<dyn FnOnce(&mut S, &mut Cx<S>, Payload)>;

struct Job<S> {
    progress: Option<OnProgress<S>>,
    done: OnDone<S>,
}

enum Message {
    Progress(u64, Payload),
    Done(u64, Payload),
    /// The work panicked. Its `done` never runs, but it no longer counts as pending.
    Lost(u64),
}

/// Lets another thread wake the window. The handle is filled in once there is one.
#[derive(Clone, Default)]
struct Waker(Arc<Mutex<Option<isize>>>);

impl Waker {
    fn wake(&self) {
        if let Some(hwnd) = *self.0.lock().unwrap_or_else(|e| e.into_inner()) {
            let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), WM_WAKE, WPARAM(0), LPARAM(0)) };
        }
    }
}

/// Handed to background work that reports as it goes.
pub struct Progress<P> {
    id: u64,
    tx: Sender<Message>,
    waker: Waker,
    kind: std::marker::PhantomData<fn(P)>,
}

impl<P> Clone for Progress<P> {
    fn clone(&self) -> Self {
        Self { id: self.id, tx: self.tx.clone(), waker: self.waker.clone(), kind: self.kind }
    }
}

impl<P: Send + 'static> Progress<P> {
    pub fn send(&self, value: P) {
        let _ = self.tx.send(Message::Progress(self.id, Box::new(value)));
        self.waker.wake();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Minimise,
    ToggleMaximise,
    Close,
}

pub struct Cx<S> {
    tx: Sender<Message>,
    rx: Option<Receiver<Message>>,
    waker: Waker,
    jobs: HashMap<u64, Job<S>>,
    timers: Vec<(u64, Instant, Then<S>)>,
    next: u64,
    pub(crate) commands: Vec<Command>,
    pub(crate) clipboard: Option<String>,
    pub(crate) focus: Option<String>,
    pub(crate) scroll_top: Vec<String>,
    pub(crate) reveal: Option<(String, u64)>,
    pub(crate) maximised: bool,
    pub(crate) minimised: bool,
}

impl<S> Default for Cx<S> {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx: Some(rx),
            waker: Waker::default(),
            jobs: HashMap::new(),
            timers: Vec::new(),
            next: 1,
            commands: Vec::new(),
            clipboard: None,
            focus: None,
            scroll_top: Vec::new(),
            reveal: None,
            maximised: false,
            minimised: false,
        }
    }
}

impl<S: 'static> Cx<S> {
    /// Runs `work` on another thread, then `done` with its result back on this one.
    pub fn spawn<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut S, &mut Self, T) + 'static,
    ) {
        self.start(None, |_: Progress<()>| work(), done);
    }

    /// The same, with reports on the way.
    pub fn spawn_progress<P: Send + 'static, T: Send + 'static>(
        &mut self,
        work: impl FnOnce(Progress<P>) -> T + Send + 'static,
        mut progress: impl FnMut(&mut S, &mut Self, P) + 'static,
        done: impl FnOnce(&mut S, &mut Self, T) + 'static,
    ) {
        let relay = move |s: &mut S, cx: &mut Self, p: Payload| {
            if let Ok(p) = p.downcast::<P>() {
                progress(s, cx, *p);
            }
        };
        self.start(Some(Box::new(relay)), work, done);
    }

    fn start<P: Send + 'static, T: Send + 'static>(
        &mut self,
        progress: Option<OnProgress<S>>,
        work: impl FnOnce(Progress<P>) -> T + Send + 'static,
        done: impl FnOnce(&mut S, &mut Self, T) + 'static,
    ) {
        let id = self.next;
        self.next += 1;
        let done = move |s: &mut S, cx: &mut Self, v: Payload| {
            if let Ok(v) = v.downcast::<T>() {
                done(s, cx, *v);
            }
        };
        self.jobs.insert(id, Job { progress, done: Box::new(done) });

        let report = Progress { id, tx: self.tx.clone(), waker: self.waker.clone(), kind: std::marker::PhantomData };
        let guard = Finish { id, tx: self.tx.clone(), waker: self.waker.clone(), sent: false };
        std::thread::spawn(move || {
            let mut guard = guard;
            let value = work(report);
            guard.sent = true;
            let _ = guard.tx.send(Message::Done(id, Box::new(value)));
        });
    }

    /// Calls `then` once, after `delay`. Returns a number for `cancel_timer`.
    pub fn after(&mut self, delay: Duration, then: impl FnOnce(&mut S, &mut Self) + 'static) -> u64 {
        let id = self.next;
        self.next += 1;
        self.timers.push((id, Instant::now() + delay, Box::new(then)));
        id
    }

    pub fn cancel_timer(&mut self, id: u64) {
        self.timers.retain(|t| t.0 != id);
    }

    pub fn copy(&mut self, text: impl Into<String>) {
        self.clipboard = Some(text.into());
    }

    /// Puts the caret into the input with this key.
    pub fn focus(&mut self, key: &str) {
        self.focus = Some(key.to_string());
    }

    /// Moves the scroll area or list with this key back to its top.
    pub fn scroll_to_top(&mut self, key: &str) {
        self.scroll_top.push(key.to_string());
    }

    /// Scrolls the list with this key as far as it takes to see one of its rows.
    pub fn reveal(&mut self, list: &str, row: u64) {
        self.reveal = Some((list.to_string(), row));
    }

    pub fn minimise(&mut self) {
        self.commands.push(Command::Minimise);
    }

    pub fn toggle_maximise(&mut self) {
        self.commands.push(Command::ToggleMaximise);
    }

    pub fn close(&mut self) {
        self.commands.push(Command::Close);
    }

    pub(crate) fn attach(&mut self, hwnd: HWND) {
        *self.waker.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(hwnd.0 as isize);
        self.waker.wake();
    }

    /// Delivers whatever finished and every timer that is due. True when anything ran.
    pub(crate) fn pump(&mut self, state: &mut S) -> bool {
        let mut ran = false;
        let Some(rx) = self.rx.take() else {
            return false;
        };
        while let Ok(message) = rx.try_recv() {
            self.deliver(state, message);
            ran = true;
        }
        self.rx = Some(rx);

        let now = Instant::now();
        while let Some(i) = self.timers.iter().position(|t| t.1 <= now) {
            let (_, _, then) = self.timers.swap_remove(i);
            then(state, self);
            ran = true;
        }
        ran
    }

    fn deliver(&mut self, state: &mut S, message: Message) {
        match message {
            Message::Progress(id, p) => {
                // Taken out while it runs, so it may start work of its own.
                if let Some(mut f) = self.jobs.get_mut(&id).and_then(|j| j.progress.take()) {
                    f(state, self, p);
                    if let Some(job) = self.jobs.get_mut(&id) {
                        job.progress = Some(f);
                    }
                }
            }
            Message::Done(id, v) => {
                if let Some(job) = self.jobs.remove(&id) {
                    (job.done)(state, self, v);
                }
            }
            Message::Lost(id) => {
                self.jobs.remove(&id);
            }
        }
    }

    pub(crate) fn next_timer(&self) -> Option<Instant> {
        self.timers.iter().map(|t| t.1).min()
    }

    /// For tests: delivers results until no work is left, without waiting for timers.
    pub fn settle(&mut self, state: &mut S) {
        while !self.jobs.is_empty() {
            let Some(rx) = self.rx.take() else { return };
            let message = rx.recv_timeout(Duration::from_secs(20));
            self.rx = Some(rx);
            self.deliver(state, message.expect("background work did not finish"));
        }
    }

    /// For tests: runs every timer now, however long it still had to wait.
    pub fn fire_timers(&mut self, state: &mut S) {
        for (_, _, then) in std::mem::take(&mut self.timers) {
            then(state, self);
        }
    }

    /// For tests: what would have gone to the clipboard.
    pub fn copied(&self) -> Option<&str> {
        self.clipboard.as_deref()
    }

    pub fn is_maximised(&self) -> bool {
        self.maximised
    }

    /// Nobody is looking: a good time to leave things be.
    pub fn is_minimised(&self) -> bool {
        self.minimised
    }
}

struct Finish {
    id: u64,
    tx: Sender<Message>,
    waker: Waker,
    sent: bool,
}

impl Drop for Finish {
    fn drop(&mut self) {
        if !self.sent {
            let _ = self.tx.send(Message::Lost(self.id));
        }
        self.waker.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_reports_then_finishes_and_may_start_more() {
        let mut cx = Cx::<Vec<i32>>::default();
        let mut s = vec![];
        cx.spawn_progress(
            |p: Progress<i32>| {
                p.send(1);
                p.send(2);
                3
            },
            |s, _, p| s.push(p),
            |s, cx, v| {
                s.push(v);
                cx.spawn(|| 4, |s, _, v| s.push(v));
            },
        );
        cx.settle(&mut s);
        assert_eq!(s, [1, 2, 3, 4]);
    }

    #[test]
    fn a_cancelled_timer_never_runs() {
        let mut cx = Cx::<i32>::default();
        let mut s = 0;
        let id = cx.after(Duration::ZERO, |s, _| *s += 1);
        cx.after(Duration::ZERO, |s, _| *s += 10);
        cx.cancel_timer(id);
        assert!(cx.pump(&mut s));
        assert_eq!(s, 10);
    }
}
