//! The driver's background compiling kept to a corner of the processor.
//!
//! The runtime lets the driver compile programs again while the title runs,
//! on its "D3D Background Thread"s (one for each core, of idle priority), for
//! minutes after pipelines were made. At idle priority they take no
//! processor from the title's threads, but they fill the other half of the
//! cores those run on, and a thread beside a busy one is a good third
//! slower: on six cores they ran for 1.4 to 3.1 processors' time while the
//! title waited for its own recording threads. The runtime's call that
//! stops them (`SetBackgroundProcessingMode`) works in Windows' developer
//! mode alone, so they are given few processors to run on instead
//! ([`limit`]): the work gets done, later.
//!
//! They also hold locks others wait for: a pipeline made in play stood for
//! a quarter of a second behind the lock of the driver's shader cache, held
//! by one of them that got no processor to let go of it. So while a draw
//! waits for a pipeline they run like any other thread ([`boost`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Threading::*;

/// The processors they may use (0: all).
static WANTED: AtomicUsize = AtomicUsize::new(0);

/// The threads found: id, handle, own priority.
static THREADS: Mutex<Vec<(u32, usize, i32)>> = Mutex::new(Vec::new());

/// Draws waiting for their pipeline now ([`boost`]).
static BOOSTS: AtomicUsize = AtomicUsize::new(0);

/// Gives the background threads the last `cpus` processors of those the
/// process may use, or all of them (0). They are looked for on a thread of
/// its own (a list of all of the system's takes milliseconds), and again
/// now and then: the runtime makes them when it first needs them.
pub(crate) fn limit(cpus: usize) {
    WANTED.store(cpus, Relaxed);
    apply();
    static KEEPER: std::sync::Once = std::sync::Once::new();
    KEEPER.call_once(|| {
        let _ = std::thread::Builder::new().name("prism-background".into()).spawn(|| {
            loop {
                let found = look();
                std::thread::sleep(Duration::from_secs(if found == 0 { 5 } else { 60 }));
            }
        });
    });
}

/// Looks for background threads not known yet: how many are known.
fn look() -> usize {
    let mut new = 0;
    each_thread(|id, name| {
        if !name.starts_with("D3D Background Thread") || threads().iter().any(|t| t.0 == id) {
            return;
        }
        // SAFETY: a handle kept for the rest of the run.
        unsafe {
            let thread = OpenThread(THREAD_SET_INFORMATION | THREAD_QUERY_INFORMATION, 0, id);
            if !thread.is_null() {
                threads().push((id, thread as usize, GetThreadPriority(thread)));
                new += 1;
            }
        }
    });
    if new != 0 {
        apply();
        tracing::info!(new, cpus = WANTED.load(Relaxed), "the driver's background compiling: kept to so many processors (0: all)");
    }
    threads().len()
}

fn threads() -> std::sync::MutexGuard<'static, Vec<(u32, usize, i32)>> {
    THREADS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sets each thread's processors and priority to what is wanted now.
fn apply() {
    let threads = threads();
    if threads.is_empty() {
        return;
    }
    let boosted = BOOSTS.load(Relaxed) != 0;
    let cpus = if boosted { 0 } else { WANTED.load(Relaxed) };
    let (mut all, mut system) = (0usize, 0usize);
    // SAFETY: the process's own masks into two locals; the threads' handles
    // stay open.
    unsafe {
        if GetProcessAffinityMask(GetCurrentProcess(), &mut all, &mut system) == 0 || all == 0 {
            return;
        }
        let mut mask = all;
        while cpus != 0 && mask.count_ones() as usize > cpus {
            mask &= mask - 1;
        }
        for &(_, thread, own) in threads.iter() {
            SetThreadAffinityMask(thread as HANDLE, mask);
            SetThreadPriority(thread as HANDLE, if boosted { own.max(THREAD_PRIORITY_NORMAL) } else { own });
        }
    }
}

/// While one of these lives, the background threads have every processor
/// and normal priority.
pub(crate) struct Boost(());

pub(crate) fn boost() -> Boost {
    if BOOSTS.fetch_add(1, Relaxed) == 0 {
        apply();
    }
    Boost(())
}

impl Drop for Boost {
    fn drop(&mut self) {
        if BOOSTS.fetch_sub(1, Relaxed) == 1 {
            apply();
        }
    }
}

/// Calls `f` with each of the process's threads and its name.
fn each_thread(mut f: impl FnMut(u32, &str)) {
    // SAFETY: a snapshot made and closed here, walked as documented.
    unsafe {
        let own = GetCurrentProcessId();
        let all: HANDLE = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if all == INVALID_HANDLE_VALUE {
            return;
        }
        let mut t: THREADENTRY32 = std::mem::zeroed();
        t.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut more = Thread32First(all, &mut t) != 0;
        while more {
            if t.th32OwnerProcessID == own {
                f(t.th32ThreadID, &crate::stall::name_of(t.th32ThreadID));
            }
            more = Thread32Next(all, &mut t) != 0;
        }
        CloseHandle(all);
    }
}
