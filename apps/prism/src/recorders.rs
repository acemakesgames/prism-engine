//! The title's recording threads at work: which render phase one takes
//! next, the priority they run at, and what they wait for.
//!
//! A frame's render phases that record in parallel are tasks the render
//! thread puts in a ring, all at once, in the order their lists are
//! submitted in. A recording thread takes the first of them, records it and
//! takes the next. So the phases the list ends with begin last, and one of
//! them, the lighting, is the longest of all: it was recorded alone for the
//! last 7 ms of a frame, the other threads out of work and the card idle.
//!
//! With `prism_gpu::recording::by_need` a thread takes the longest phase
//! still in the ring as soon as the rest could be done in the time that one
//! takes ([`take`]), and the first one otherwise. What a phase takes is
//! what it took before ([`took`]). The lists are submitted in the title's
//! order either way: the render thread waits for the tasks one by one, in
//! the order it made them.
//!
//! A task may take pages of the transient pool ahead of those before it up
//! to a budget, by how many unfinished tasks are before it. Past it, the
//! thread waits: for pages of its own, or for its turn, which it needs to
//! hand its lists over in the middle of a phase ([`waits`]).

use std::cell::Cell;
use std::sync::atomic::Ordering::{Acquire, Relaxed};
use std::sync::atomic::{AtomicU32, AtomicUsize};
use std::time::Instant;

use prism_hle::{recording, trace};

/// Offsets in the image of the one build with a table of the recording
/// threads (`prism_game::subrender`).
///
/// In `frame_subrender_worker_main`, under the ring's lock: `mov r14,
/// [rbp + rax*8]`, the load of the task at the ring's read index. rbp is the
/// ring, rcx the lock, for the unlock that follows.
const TAKE: (usize, &[u8]) = (0x43C_42D1, &[0x4C, 0x8B, 0x74, 0xC5, 0x00]);
/// `frame_worker_tagged_wait_q(budget, for pages, unless it is its turn)`.
const TAGGED_WAIT: usize = 0x3_7A50;
/// `g_transient_page_count` and the pages each rank may take (u32 each);
/// the pages any task may still borrow.
const PAGES: usize = 0x75D_F1C8;
const BORROW: usize = 0x9C3_D7EC;

/// The entries of the ring; behind them in the image, the entries in use.
const RING: usize = 128;
const COUNT_AT: usize = 0x420;

/// What a phase took to record, in microseconds, by its number and the
/// second argument of its function (phases that are several tasks have
/// another one each).
static TOOK: [AtomicU32; 1 << 13] = [const { AtomicU32::new(0) }; 1 << 13];

/// The place in [`TOOK`] of the phase whose record is at `phase`.
///
/// # Safety
/// `phase` is a render phase's record of the title's, alive for the call.
unsafe fn place(phase: usize) -> &'static AtomicU32 {
    // SAFETY: by the contract; its number at +1Ch, the argument at +18h.
    let (id, argument) = unsafe { (((phase + 0x1C) as *const u32).read_unaligned(), ((phase + 0x18) as *const u32).read_unaligned()) };
    &TOOK[(id as usize * 64 + (argument as usize & 63)) & (TOOK.len() - 1)]
}

thread_local! {
    /// The time this thread waited inside the phase it records.
    static WAITED: Cell<u64> = const { Cell::new(0) };
    /// The thread's own priority, and the one it was last given.
    static PRIORITY: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

/// A thread records the phase at `phase`: gives it the priority the run
/// wants. The value goes to [`took`].
pub fn begins() -> Instant {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority, SetThreadPriority};
    let want = recording::priority();
    if PRIORITY.get().is_none_or(|(_, last)| last != want) {
        // SAFETY: this thread's own priority.
        unsafe {
            let own = PRIORITY.get().map_or_else(|| GetThreadPriority(GetCurrentThread()), |(own, _)| own);
            SetThreadPriority(GetCurrentThread(), own.max(want));
            PRIORITY.set(Some((own, want)));
        }
    }
    WAITED.set(0);
    Instant::now()
}

/// The phase at `phase` was recorded, from `began` on.
///
/// # Safety
/// As [`place`].
pub unsafe fn took(phase: usize, began: Instant) {
    let took = (began.elapsed().as_micros() as u64).saturating_sub(WAITED.get()).min(100_000) as i64;
    // SAFETY: by the contract.
    let place = unsafe { place(phase) };
    let last = i64::from(place.load(Relaxed));
    // A phase that grows is believed sooner than one that shrinks: begun
    // too late it holds the frame up, too early nothing.
    let step = if took > last { 2 } else { 8 };
    place.store((last + (took - last + if took > last { 1 } else { 0 }) / step).max(0) as u32, Relaxed);
}

/// The recording threads.
static THREADS: AtomicUsize = AtomicUsize::new(5);

/// The tasks taken before older ones that are still being recorded, and the
/// most there may be. All a task ever waits for comes from older tasks: its
/// turn is when every one of them is done. So there must always be threads
/// that take them in their order: with all eight on younger ones, each
/// waiting for its turn, the title hung.
static EARLY: AtomicUsize = AtomicUsize::new(0);
const MOST_EARLY: usize = 2;

thread_local! {
    /// The task this thread took last was taken before older ones.
    static TOOK_EARLY: Cell<bool> = const { Cell::new(false) };
}

/// Takes a task out of the ring for a recording thread, under the ring's
/// lock: the one at `index`, or a later one that needs to begin now, whose
/// place the ones before it move up to. Never one behind a null (an end
/// mark for the threads), nor one that still waits for something.
///
/// # Safety
/// Called in place of the title's load of `ring[index]`, its lock held.
unsafe extern "C" fn take(ring: *mut usize, index: usize) -> usize {
    // (A thread comes here when it is done with its last task.)
    if TOOK_EARLY.replace(false) {
        EARLY.fetch_sub(1, Relaxed);
    }
    // SAFETY: by the contract: the ring's 128 entries, the count behind
    // them, tasks and the records of their phases, which the render thread
    // writes before it puts them in.
    unsafe {
        let first = *ring.add(index & (RING - 1));
        if !recording::by_need() || first == 0 || EARLY.load(Relaxed) >= MOST_EARLY {
            return first;
        }
        let count = (*(ring.byte_add(COUNT_AT) as *const i32)).clamp(1, RING as i32) as usize;
        let (mut all, mut longest, mut at) = (0u64, 0u64, 0usize);
        let mut tasks = 0;
        for k in 0..count {
            let task = *ring.add((index + k) & (RING - 1));
            if task == 0 {
                break;
            }
            tasks += 1;
            let phase = *(task as *const usize);
            let took = u64::from(place(phase).load(Relaxed)) + 100;
            all += took;
            if took > longest {
                // (a gate's count is below 0 while it is open)
                let gate = *(phase as *const usize);
                if gate == 0 || ((*(gate as *const AtomicU32)).load(Acquire) as i32) < 0 {
                    (longest, at) = (took, k);
                }
            }
        }
        let threads = THREADS.load(Relaxed) as u64;
        if at != 0 && longest >= 2_000 && longest * 3 / 2 >= (all - longest) / threads {
            let task = *ring.add((index + at) & (RING - 1));
            for k in (1..=at).rev() {
                *ring.add((index + k) & (RING - 1)) = *ring.add((index + k - 1) & (RING - 1));
            }
            trace::note("early", at as u64 | (tasks as u64) << 16 | longest << 32);
            TOOK_EARLY.set(true);
            EARLY.fetch_add(1, Relaxed);
            return task;
        }
        first
    }
}

unsafe extern "C" {
    fn prism_take_phase();
}

// In place of the load: every register but r14 and the flags as they were
// (the title calls the lock's release next, with rcx).
std::arch::global_asm!(
    "
    .globl prism_take_phase
prism_take_phase:
    pushfq
    push rbp
    mov rbp, rsp
    push rax
    push rcx
    push rdx
    push r8
    push r9
    push r10
    push r11
    lea rsp, [rsp - 0x88]
    and rsp, -16
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    movups [rsp + 0x60], xmm4
    movups [rsp + 0x70], xmm5
    mov rcx, [rbp]
    mov rdx, rax
    call {take}
    mov r14, rax
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    movups xmm4, [rsp + 0x60]
    movups xmm5, [rsp + 0x70]
    lea rsp, [rbp - 56]
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdx
    pop rcx
    pop rax
    pop rbp
    popfq
    ret
",
    take = sym take,
);

/// `frame_worker_tagged_wait_q` as it was, and the image's base.
static WAIT: AtomicUsize = AtomicUsize::new(0);
static BASE: AtomicUsize = AtomicUsize::new(0);

/// In place of `frame_worker_tagged_wait_q(budget, pages, turn)`: the
/// function, its time noted if it is going to wait.
extern "system" fn waits(budget: *const AtomicU32, pages: u8, turn: u8) -> u64 {
    // SAFETY: the function as it was.
    let original: extern "system" fn(*const AtomicU32, u8, u8) -> u64 = unsafe { std::mem::transmute(WAIT.load(Acquire)) };
    // SAFETY: the budget word of the task the calling thread records.
    let word = unsafe { (*budget).load(Relaxed) };
    let for_pages = pages & 1 != 0;
    let passes = if for_pages { (word >> 8 & 0xFF) < word & (u32::from(turn) << 25 | 0xFF) } else { word & 1 << 25 != 0 };
    if passes {
        return original(budget, pages, turn);
    }
    let began = Instant::now();
    let _traced = if for_pages { trace::span("pages+", "pages-", u64::from(word)) } else { trace::span("turn+", "turn-", u64::from(word)) };
    let result = original(budget, pages, turn);
    let waited = began.elapsed().as_micros() as u64;
    WAITED.set(WAITED.get() + waited);
    // SAFETY: globals of the image the offsets are for.
    let pool = [PAGES, PAGES + 4, BORROW].map(|rva| unsafe { ((BASE.load(Relaxed) + rva) as *const u32).read_volatile() });
    recording::waited(for_pages, waited, pool);
    result
}

/// Places the hooks in the image at `base`, if it is the build they are
/// for. Call after the recording threads' arrays are moved and before the
/// title runs.
pub fn install(blake3_hex: &str, base: usize, threads: usize) {
    if prism_game::hooks::hooks(blake3_hex).and_then(|h| h.subrender).is_none() {
        tracing::warn!("hook: none for this build (the order of the render phases)");
        return;
    }
    THREADS.store(threads, Relaxed);
    BASE.store(base, Relaxed);
    if let Ok(text) = std::env::var("PRISM_RECORDING") {
        recording::set(&text);
    }
    // `jmp [rip]` and the routine's address.
    let mut stub = vec![0xFF, 0x25, 0, 0, 0, 0];
    stub.extend((prism_take_phase as *const () as usize as u64).to_le_bytes());
    // SAFETY: the offsets are for this exact image (its hash), mapped at
    // `base`; the patch compares the bytes it replaces, the detour decodes
    // the function it is placed in, and no title code runs yet.
    unsafe {
        match prism_loader::call_stub(base + TAKE.0, TAKE.1, &stub) {
            Ok(()) => tracing::debug!("hook: a recording thread's next phase at title+{:#x}", TAKE.0),
            Err(e) => tracing::warn!("hook: a recording thread's next phase at title+{:#x} not placed: {e}", TAKE.0),
        }
        let end = prism_loader::function_ends(base, &[TAGGED_WAIT as u32])[0];
        let placed = end.ok_or_else(|| "no function of the image".to_owned()).and_then(|end| {
            prism_loader::detour_found(base + TAGGED_WAIT, base + end as usize, waits as *const () as usize, &WAIT).map_err(|e| e.to_string())
        });
        match placed {
            Ok(()) => tracing::debug!("hook: the recording threads' waits at title+{TAGGED_WAIT:#x}"),
            Err(e) => tracing::warn!("hook: the recording threads' waits at title+{TAGGED_WAIT:#x} not placed: {e}"),
        }
    }
}
