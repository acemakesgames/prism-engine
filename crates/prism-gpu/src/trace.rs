//! What the threads of the title's frame do, as events with their times,
//! written to a file once: `PRISM_TRACE=<path>[;from second;seconds]`, the
//! seconds counted from the first event (200 and 12 if not given). Nothing
//! otherwise.
//!
//! A line an event: the performance counter's time in nanoseconds, the
//! thread, what happened, a value.

use std::cell::Cell;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

struct Trace {
    path: String,
    from: u64,
    to: u64,
    events: Mutex<Vec<(u64, u32, &'static str, u64)>>,
    done: AtomicBool,
}

static TRACE: OnceLock<Option<Trace>> = OnceLock::new();

/// The performance counter's time in nanoseconds (the counter runs at
/// 10 MHz on every PC this is used on).
fn now() -> u64 {
    let mut count = 0;
    // SAFETY: a valid out pointer.
    unsafe { windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut count) };
    count as u64 * 100
}

fn trace() -> Option<&'static Trace> {
    TRACE
        .get_or_init(|| {
            let asked = std::env::var("PRISM_TRACE").ok()?;
            let mut parts = asked.split([';', ',']);
            let path = parts.next().filter(|p| !p.is_empty())?.to_owned();
            let mut seconds = |or: u64| parts.next().and_then(|s| s.trim().parse().ok()).unwrap_or(or);
            let from = now() + seconds(200) * 1_000_000_000;
            let to = from + seconds(12) * 1_000_000_000;
            Some(Trace { path, from, to, events: Mutex::new(Vec::new()), done: AtomicBool::new(false) })
        })
        .as_ref()
}

/// Whether events are noted at all.
pub fn on() -> bool {
    trace().is_some()
}

/// `what` happens now on this thread.
pub fn note(what: &'static str, value: u64) {
    if trace().is_none() {
        return;
    }
    // SAFETY: a plain call.
    note_at(now(), unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }, what, value);
}

/// [`note`] of something that happened at `at` (the counter's nanoseconds)
/// on `thread` (1 and 2: the card's queues).
pub(crate) fn note_at(at: u64, thread: u32, what: &'static str, value: u64) {
    let Some(t) = trace() else { return };
    if at < t.from || t.done.load(Relaxed) {
        return;
    }
    let mut events = t.events.lock().unwrap_or_else(|e| e.into_inner());
    if at < t.to {
        events.push((at, thread, what, value));
        return;
    }
    if t.done.swap(true, Relaxed) {
        return;
    }
    let events = std::mem::take(&mut *events);
    std::thread::spawn(move || {
        let mut text = String::new();
        for (at, thread, what, value) in events {
            let _ = writeln!(text, "{at}\t{thread}\t{what}\t{value}");
        }
        let _ = std::fs::write(&t.path, text);
        tracing::info!("trace: written to {}", t.path);
    });
}

thread_local! {
    static DRAWS: Cell<u64> = const { Cell::new(0) };
}

/// This thread recorded a draw or dispatch: the first since its last
/// [`closed`] is an event.
pub(crate) fn draw() {
    if on() {
        let n = DRAWS.get();
        if n == 0 {
            note("draws+", 0);
        }
        DRAWS.set(n + 1);
    }
}

/// This thread closed a list of the title's.
pub(crate) fn closed() {
    if on() {
        note("close", DRAWS.replace(0));
    }
}

/// An event now, and another when this is dropped.
pub struct Span(&'static str);

pub fn span(begins: &'static str, ends: &'static str, value: u64) -> Span {
    note(begins, value);
    Span(ends)
}

impl Drop for Span {
    fn drop(&mut self) {
        note(self.0, 0);
    }
}
