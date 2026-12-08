//! What the tuner (`prism_hle::settings`, F8) switches and reads in the
//! layer while the title runs: the frames shown and the draws so far, how
//! the title's barriers are recorded, the DLSS preset, the card's times,
//! and a small panel.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use crate::barriers::Global;

static FRAMES: AtomicU64 = AtomicU64::new(0);

/// At each frame presented.
#[inline(always)]
pub(crate) fn frame() {
    FRAMES.fetch_add(1, Relaxed);
}

/// Frames presented and draws recorded so far.
pub fn so_far() -> (u64, u64) {
    (FRAMES.load(Relaxed), crate::draw::drawn())
}

/// How the title's buffer barriers are recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Barriers {
    /// One for one.
    Own = 0,
    /// Those of one call as one.
    Merged = 1,
    /// As [`Barriers::Merged`], and none between two reads: one behind a
    /// write orders every read after it, and one before a write every read
    /// ahead of it, so that what stood between the reads is not needed.
    Reads = 2,
}

static BARRIERS: AtomicU32 = AtomicU32::new(Barriers::Own as u32);

pub fn set_barriers(how: Barriers) {
    BARRIERS.store(how as u32, Relaxed);
}

/// The accesses that only read a buffer: vertices, constants, indices,
/// shader resources, indirect arguments, copy sources.
const READS: u32 = 0x1 | 0x2 | 0x4 | 0x80 | 0x200 | 0x800;

fn reads(access: u32) -> bool {
    access != 0 && access & !READS == 0
}

static COUNTING: AtomicBool = AtomicBool::new(false);
static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// What the numbers of [`counted`] are.
pub const COUNTED: [&str; 6] = [
    "barrier calls",
    "buffer entries",
    "of them read to read",
    "texture entries",
    "calls with nothing but read to read",
    "full waits",
];

/// Starts counting the title's barriers, or stops.
pub fn count(on: bool) {
    COUNTS.iter().for_each(|c| c.store(0, Relaxed));
    COUNTING.store(on, Relaxed);
}

pub fn counted() -> [u64; 6] {
    std::array::from_fn(|i| COUNTS[i].load(Relaxed))
}

/// A full wait of the title's (`crate::barriers::sync_wait`).
pub(crate) fn full_wait() {
    if COUNTING.load(Relaxed) {
        COUNTS[5].fetch_add(1, Relaxed);
    }
}

/// The buffer barriers of one title call, about to be recorded with
/// `textures` texture barriers.
pub(crate) fn shape(kept: &mut Vec<Global>, textures: usize) {
    let between_reads = |g: &Global| reads(g.access[0]) && reads(g.access[1]);
    if COUNTING.load(Relaxed) {
        let idle = kept.iter().filter(|g| between_reads(g)).count();
        let only = textures == 0 && !kept.is_empty() && idle == kept.len();
        for (count, n) in COUNTS.iter().zip([1, kept.len(), idle, textures, usize::from(only)]) {
            count.fetch_add(n as u64, Relaxed);
        }
    }
    let how = BARRIERS.load(Relaxed);
    if how == Barriers::Own as u32 {
        return;
    }
    if how == Barriers::Reads as u32 {
        kept.retain(|g| !between_reads(g));
        for g in kept.iter_mut() {
            let [before, after] = g.access;
            if after != 0 && !reads(before) {
                g.sync[1] = crate::barriers::SYNC_ALL;
                g.access[1] |= READS;
            }
            if !reads(after) {
                g.sync[0] = crate::barriers::SYNC_ALL;
            }
            if !g.global_takes() {
                g.access = [0, 0];
            }
        }
    }
    if kept.len() > 1 {
        let one = kept.iter().skip(1).fold(kept[0], |all, g| all.with(g));
        if one.global_takes() {
            kept.clear();
            kept.push(one);
        }
    }
}

impl Global {
    /// One barrier that orders what `self` and `other` order.
    fn with(self, other: &Global) -> Global {
        let sync = [0, 1].map(|i| {
            let both = self.sync[i] | other.sync[i];
            if both & crate::barriers::SYNC_ALL != 0 { crate::barriers::SYNC_ALL } else { both }
        });
        let any = self.access.contains(&0) || other.access.contains(&0);
        let access = [0, 1].map(|i| if any { 0 } else { self.access[i] | other.access[i] });
        Global { sync, access }
    }
}

static PRESET: AtomicU32 = AtomicU32::new(0);

/// The DLSS preset from the next frame on (K is 11); 0: the run's own.
pub fn set_dlss_preset(preset: u32) {
    PRESET.store(preset, Relaxed);
}

pub(crate) fn dlss_preset(own: u32) -> u32 {
    match PRESET.load(Relaxed) {
        0 => own,
        asked => asked,
    }
}

static PRESENT_WHOLE: AtomicBool = AtomicBool::new(false);

/// Whether the picture is presented at its own size on a smaller screen.
pub fn set_present_whole(on: bool) {
    PRESENT_WHOLE.store(on, Relaxed);
}

pub(crate) fn present_whole() -> bool {
    PRESENT_WHOLE.load(Relaxed)
}

/// Frames run in this variant of the forms (`PRISM_FORMS`).
pub fn set_form(variant: usize) {
    crate::forms::hold(variant);
}

/// Sums the card's time by what ran, into the log and the file at `path`
/// every five seconds, until told `None`.
pub fn card_times(path: Option<std::path::PathBuf>) {
    crate::cardzones::live(path);
}

/// Shows `lines` at the top of the picture, or nothing.
pub fn say(lines: &[String]) {
    use crate::overlay::{Band, Panel, Row, Span, Tone};
    if lines.is_empty() {
        crate::overlay::hide_top();
        return;
    }
    let row = |(i, text): (usize, &String)| Row {
        band: if i == 0 { Band::Title } else { Band::Plain },
        spans: vec![Span { column: 1, text: text.clone(), tone: if i == 0 { Tone::Heading } else { Tone::Text } }],
    };
    crate::overlay::show_at_top(Panel { columns: 64, rows: lines.iter().enumerate().map(row).collect() });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both tests set the one switch there is.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    const WRITE_TO_READ: Global = Global { sync: [0x80, 0x80], access: [0x10, 0x80] };
    const READ_TO_INDIRECT: Global = Global { sync: [0x80, 0x800], access: [0x80, 0x200] };
    const READ_TO_WRITE: Global = Global { sync: [0x10, 0x80], access: [0x80, 0x10] };

    fn shaped(how: Barriers, mut kept: Vec<Global>) -> Vec<Global> {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        set_barriers(how);
        shape(&mut kept, 0);
        set_barriers(Barriers::Own);
        kept
    }

    #[test]
    fn one_barrier_orders_what_a_call_ordered() {
        assert_eq!(shaped(Barriers::Own, vec![WRITE_TO_READ, READ_TO_WRITE]), [WRITE_TO_READ, READ_TO_WRITE]);
        assert_eq!(
            shaped(Barriers::Merged, vec![WRITE_TO_READ, READ_TO_INDIRECT]),
            [Global { sync: [0x80, 0x880], access: [0x90, 0x280] }]
        );
        assert_eq!(
            shaped(Barriers::Merged, vec![WRITE_TO_READ, crate::barriers::FULL]),
            [crate::barriers::FULL]
        );
    }

    #[test]
    fn what_stands_between_reads_goes_and_the_rest_covers_it() {
        assert!(shaped(Barriers::Reads, vec![READ_TO_INDIRECT]).is_empty());
        assert_eq!(
            shaped(Barriers::Reads, vec![WRITE_TO_READ]),
            [Global { sync: [0x80, 0x1], access: [0x10, READS] }]
        );
        assert_eq!(
            shaped(Barriers::Reads, vec![READ_TO_WRITE]),
            [Global { sync: [0x1, 0x80], access: [0x80, 0x10] }]
        );
    }
}
