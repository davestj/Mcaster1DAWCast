//! On Linux a plugin has no event loop of its own: it asks the host to call it when a file it
//! waits for has news, or some time has passed. All of this happens on the main thread.

use std::cell::RefCell;
use std::os::fd::RawFd;
use std::time::{Duration, Instant};

use vst3::Steinberg::Linux::*;
use vst3::{ComPtr, ComRef};

struct Timer {
    handler: ComPtr<ITimerHandler>,
    every: Duration,
    next: Instant,
}

thread_local! {
    static FILES: RefCell<Vec<(ComPtr<IEventHandler>, RawFd)>> = const { RefCell::new(Vec::new()) };
    static TIMERS: RefCell<Vec<Timer>> = const { RefCell::new(Vec::new()) };
}

/// # Safety
/// `handler` must be null or a live object, as the plugin interface demands.
pub unsafe fn add_file(handler: *mut IEventHandler, fd: RawFd) -> bool {
    let Some(h) = (unsafe { ComRef::from_raw(handler) }) else { return false };
    FILES.with_borrow_mut(|f| f.push((h.to_com_ptr(), fd)));
    true
}

pub fn remove_file(handler: *mut IEventHandler) -> bool {
    // Dropped after the list is free again: letting go may call back.
    let gone: Vec<_> = FILES.with_borrow_mut(|f| f.extract_if(.., |(h, _)| h.as_ptr() == handler).collect());
    !gone.is_empty()
}

/// # Safety
/// As for `add_file`.
pub unsafe fn add_timer(handler: *mut ITimerHandler, milliseconds: u64) -> bool {
    let Some(h) = (unsafe { ComRef::from_raw(handler) }) else { return false };
    let every = Duration::from_millis(milliseconds.max(1));
    TIMERS.with_borrow_mut(|t| t.push(Timer { handler: h.to_com_ptr(), every, next: Instant::now() + every }));
    true
}

pub fn remove_timer(handler: *mut ITimerHandler) -> bool {
    let gone: Vec<_> = TIMERS.with_borrow_mut(|t| t.extract_if(.., |t| t.handler.as_ptr() == handler).collect());
    !gone.is_empty()
}

/// Wait for news for at most this long, and pass it on. `own` is a file the host itself waits for.
pub fn turn(longest: Duration, own: Option<RawFd>) {
    let files: Vec<_> = FILES.with_borrow(|f| f.iter().map(|(h, fd)| (h.clone(), *fd)).collect());
    let now = Instant::now();
    let due = TIMERS.with_borrow(|t| t.iter().map(|t| t.next.saturating_duration_since(now)).min());
    let wait = due.map_or(longest, |d| d.min(longest));
    let mut polled: Vec<libc::pollfd> =
        files.iter().map(|f| f.1).chain(own).map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
    let millis = wait.as_micros().div_ceil(1000) as i32;
    unsafe { libc::poll(polled.as_mut_ptr(), polled.len() as _, millis) };

    for ((h, fd), p) in files.iter().zip(&polled) {
        // One handler may have taken another away.
        let still = || FILES.with_borrow(|f| f.iter().any(|(o, ofd)| o.as_ptr() == h.as_ptr() && ofd == fd));
        if p.revents != 0 && still() {
            unsafe { h.onFDIsSet(*fd) };
        }
    }
    let now = Instant::now();
    let ringing: Vec<_> = TIMERS.with_borrow_mut(|t| {
        let due = t.iter_mut().filter(|t| t.next <= now);
        due.map(|t| {
            t.next = now + t.every;
            t.handler.clone()
        })
        .collect()
    });
    for h in ringing {
        if TIMERS.with_borrow(|t| t.iter().any(|t| t.handler.as_ptr() == h.as_ptr())) {
            unsafe { h.onTimer() };
        }
    }
}
