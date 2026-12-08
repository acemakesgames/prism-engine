//! Long mesh programs run as amplification shaders
//! (`prism_shader::emit::translate_split`).
//!
//! The card reserves the outputs a mesh group declares while the group runs.
//! The title's programs declare 128 vertices of up to a dozen rows, of which
//! an RTX 5060 keeps about 65 groups running at a time; the vegetation's take
//! 200 microseconds each, and the card waits for them with most of its
//! threads free. Run as an amplification shader the same program leaves its
//! vertices in a ring in the card's memory, and a mesh shader that takes two
//! microseconds copies them out: four to five times as many groups run.
//!
//! The copy costs more than it saves for a short program, so only the long
//! ones run so (`crate::forms`).

use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::host::host;
use crate::hostmem::Pool;

/// Whether a mesh program can run as an amplification shader: there is a
/// ring.
pub(crate) fn ready() -> bool {
    ring().is_some()
}

struct Ring(ID3D12Resource);

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Ring {}
// SAFETY: as above.
unsafe impl Sync for Ring {}

/// The ring the programs leave their vertices in (`prism_shader`'s
/// `RING_BYTES`): never cleared, never read by the CPU.
fn ring() -> Option<&'static ID3D12Resource> {
    static RING: OnceLock<Option<Ring>> = OnceLock::new();
    RING.get_or_init(|| {
        let buffer = host()?.uav_buffer(Pool::Geometry, prism_shader::emit::RING_BUFFER)?;
        crate::host::name(&buffer, || "split mesh programs' ring".into());
        Some(Ring(buffer))
    })
    .as_ref()
    .map(|r| &r.0)
}

/// Shows the ring in view heap `heap` at the slot shaders know, if any
/// program is split and `first_dynamic`, the heap's first dynamic slot, puts
/// that slot where shaders know it.
pub(crate) fn show(heap: &crate::descriptor::host::HostHeap, first_dynamic: u32) {
    if !crate::forms::splits() {
        return;
    }
    let slot = prism_shader::emit::ring_slot();
    if first_dynamic + 2 != slot {
        tracing::warn!(first_dynamic, slot, "split mesh programs: their ring is not shown in a view heap whose slots lie elsewhere");
        return;
    }
    if let Some(ring) = ring() {
        heap.raw_uav_at(slot, ring, 0, prism_shader::emit::RING_BUFFER);
    }
}
