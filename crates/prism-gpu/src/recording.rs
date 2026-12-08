//! What a run tells the title's recording threads (`apps/prism`,
//! `recorders.rs`, acts on it): the order they take the render phases in
//! and the priority they run at. `PRISM_RECORDING` says it for a run, the
//! variants of `crate::forms` for a test that goes from one to the next.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};

/// The priority that leaves a thread its own.
pub const OWN: i32 = i32::MIN;

static ORDER: AtomicBool = AtomicBool::new(false);
static PRIORITY: AtomicI32 = AtomicI32::new(OWN);

/// Whether a thread takes the phase that needs to begin now before those
/// queued ahead of it.
pub fn by_need() -> bool {
    ORDER.load(Relaxed)
}

/// The priority the threads that record run at, at least ([`OWN`]: theirs).
pub fn priority() -> i32 {
    PRIORITY.load(Relaxed)
}

/// Takes `order=need|title` and `prio=<n>|title` from `text`, between
/// commas; what it does not name stays.
pub fn set(text: &str) {
    for part in text.split(',') {
        match part.trim().split_once('=') {
            Some(("order", how)) => ORDER.store(how == "need", Relaxed),
            Some(("prio", n)) => PRIORITY.store(n.parse().unwrap_or(OWN), Relaxed),
            _ => {}
        }
    }
}

/// Since the last [`report`]: the recording threads' waits for pages of the
/// transient pool and for their turn, and the microseconds of each.
static WAITS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// The pool's pages, the bytes of one, and the pages any task may borrow,
/// as of the last wait.
static POOL: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];

/// A recording thread waited `us` microseconds for pages (or its turn);
/// `pool` is the pool's pages, their size and those left to borrow.
pub fn waited(for_pages: bool, us: u64, pool: [u32; 3]) {
    let kind = if for_pages { 0 } else { 2 };
    WAITS[kind].fetch_add(1, Relaxed);
    WAITS[kind + 1].fetch_add(us, Relaxed);
    for (now, n) in POOL.iter().zip(pool) {
        now.store(n, Relaxed);
    }
}

/// With the frame line, every five seconds: what the recording threads
/// waited for.
pub(crate) fn report() {
    let [pages, pages_us, turns, turns_us] = WAITS.each_ref().map(|n| n.swap(0, Relaxed));
    if pages + turns == 0 {
        return;
    }
    let [count, size, borrow] = POOL.each_ref().map(|n| n.load(Relaxed));
    tracing::info!(
        "recording threads: waited {pages} times for pages ({:.1} ms), {turns} for their turn ({:.1} ms); the transient pool has \
         {count} pages of {} KiB, {borrow} to borrow",
        pages_us as f64 / 1e3,
        turns_us as f64 / 1e3,
        size >> 10
    );
}
