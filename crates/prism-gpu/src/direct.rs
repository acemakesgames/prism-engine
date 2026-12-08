//! Programs in the direct form (`prism_shader::emit::translate_direct`).
//!
//! In the normal form a program finds every place it reads through a chain
//! of raw loads, in each of its lanes: the word of its table's list, the
//! shift of the view the word names, then the bytes; and all constants are
//! raw loads too. An RTX 5060 waits for those most of the frame. In the
//! direct form the lists come in a root constant buffer, a word holds the
//! shift, and constants at fixed offsets are read as constants, through
//! constant buffer views over the fed heap
//! (`prism_shader::emit::SLOT_LISTS` says how a word is read).
//!
//! The host keeps a table's list in the normal form's terms, what the
//! program replacements (`crate::shader_replace`) read, and writes it for a
//! stage in the terms its program takes (`crate::draw`, `stage_lists`).

/// Whether any program runs in the direct form.
pub(crate) fn on() -> bool {
    crate::forms::directs()
}

/// What a list's word is, in the direct form's terms, where a program reads
/// no constants: those of the first null constant buffer view.
pub(crate) const NULL_PLACE: u32 = place_of(FIRST_NULL);

/// The dynamic slots of a view heap with a place of their own: the heap
/// view's, the loop report's, the split mesh programs' ring's, then null
/// constant buffer views up to the windows, then the windows.
pub(crate) const FIRST_NULL: u32 = 3;
pub(crate) const FIXED: u32 = prism_shader::emit::WINDOW_FIRST + prism_shader::emit::WINDOWS;
/// The bytes of the fed heap the windows show.
pub(crate) const REACH: u64 = prism_shader::emit::WINDOWS as u64 * prism_shader::emit::WINDOW_BYTES as u64;

/// The word of the constants the constant buffer view at dynamic slot
/// `dynamic` shows from its first byte on.
pub(crate) const fn place_of(dynamic: u32) -> u32 {
    prism_shader::emit::PLACE | dynamic * (prism_shader::emit::WINDOW_BYTES / 16)
}

/// The bytes a program's lists lie in: its root constant buffer.
pub(crate) const LISTS: u64 = 1 << 16;

/// Where in a scratch chunk of `width` bytes (no fewer than [`LISTS`]) the
/// root constant buffer begins that shows the lists from byte `from` to byte
/// `to`: on 32 KiB if it can, so that bind after bind has the same one. None
/// if they lie too far apart.
pub(crate) fn window(from: u64, to: u64, width: u64) -> Option<u64> {
    let last = width.checked_sub(LISTS)?;
    [from & !0x7fff, from & !0xff].map(|at| at.min(last)).into_iter().find(|at| to - at <= LISTS)
}

#[cfg(test)]
#[test]
fn a_window_shows_the_lists_and_lies_in_the_chunk() {
    assert_eq!(window(0, 100, 1 << 18), Some(0));
    assert_eq!(window(0x9100, 0xa000, 1 << 18), Some(0x8000));
    // (at the chunk's end, the last 64 KiB)
    assert_eq!(window(0x3f000, 0x40000, 1 << 18), Some(0x30000));
    // (from the lists' own first byte where 32 KiB earlier is too early)
    assert_eq!(window(0x7f00, 0x17e00, 1 << 18), Some(0x7f00));
    assert_eq!(window(0x100, 0x10200, 1 << 18), None);
}
