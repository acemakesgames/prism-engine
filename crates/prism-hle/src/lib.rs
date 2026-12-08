//! Our implementation of the Xbox system API surface.
//!
//! A title imports from three kinds of DLLs, and each gets its own policy:
//!
//! | kind | examples | handled by |
//! |------|----------|------------|
//! | Windows API sets the console shares with PC | `api-ms-win-core-synch-*`, `ws2_32.dll` | host pass-through, overridden here where console behaviour differs (paths, memory) |
//! | console-only system APIs | `xgameruntime.dll`, `xmem.dll`, `d3d12_xs.dll` | implemented here, in [`modules`] |
//! | anything else | | an unimplemented-import stub from the loader |
//!
//! Resolution order for every import: an implementation in [`modules`],
//! then the host if [`HostPolicy`] allows that DLL, then `Missing`.

/// Asserts a struct's size and field offsets against the Xbox console ABI.
#[cfg(test)]
macro_rules! assert_layout {
    ($t:ty, $size:expr, { $($field:ident: $offset:expr),* $(,)? }) => {{
        assert_eq!(::core::mem::size_of::<$t>(), $size, "size of {}", stringify!($t));
        $(
            assert_eq!(
                ::core::mem::offset_of!($t, $field),
                $offset,
                "{}.{}",
                stringify!($t),
                stringify!($field)
            );
        )*
    }};
}

pub mod firstperson;
mod host;
pub mod modules;
pub mod mousehook;
mod registry;
pub mod rainrange;
pub mod runtime;
pub mod settings;

pub use host::HostPolicy;
pub use registry::{HleExport, HleModule, registry};
pub use prism_gpu::bvh;
pub use prism_gpu::cardmem;
pub use prism_gpu::cardzones;
pub use prism_gpu::trace;
pub use prism_gpu::dlss;
pub use prism_gpu::dlssfg;
pub use prism_gpu::ffx;
pub use prism_gpu::fsr;
pub use prism_gpu::sharpen;
pub use prism_gpu::console;
pub use prism_gpu::copyback;
pub use prism_gpu::descriptor::translate_as_host;
pub use prism_gpu::recording;
pub use prism_gpu::reflex;
pub use prism_gpu::antilag;
pub use modules::xmem::alias_pool_pages;
pub use prism_gpu::title_wc_heap;
pub use prism_gpu::wcdemand;
pub use prism_gpu::descriptor::view_slot_freed;
pub use prism_gpu::descriptor::view_slot_freeing;
pub use prism_gpu::heapfeed;
pub use prism_gpu::mips;
pub use prism_gpu::slotfree;
#[cfg(feature = "diagnostics")]
pub use prism_gpu::tableslots;
pub use prism_gpu::rootsize;
pub use prism_gpu::pager;
pub use prism_gpu::pieces;
pub use prism_gpu::streamed;
pub use prism_gpu::tablefill;
pub use prism_gpu::texevents;
pub use prism_gpu::wcheap;

use prism_loader::{ImportResolver, Provenance, Resolution};
use prism_pe::ImportSymbol;

/// Resolves a title's imports against our runtime and the host.
#[derive(Debug, Default)]
pub struct HleResolver {
    pub host: HostPolicy,
}

impl HleResolver {
    pub fn new(host: HostPolicy) -> Self {
        HleResolver { host }
    }

    /// Where an import would come from, without binding anything.
    pub fn classify(&self, dll: &str, symbol: &ImportSymbol) -> Option<Provenance> {
        match self.resolve(dll, symbol) {
            Resolution::Found { provenance, .. } => Some(provenance),
            Resolution::Missing => None,
        }
    }
}

impl ImportResolver for HleResolver {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        // Ordinal imports look up `#n`.
        if let Some(address) = registry::lookup(dll, &symbol.to_string()) {
            return Resolution::Found {
                address,
                provenance: Provenance::Hle,
            };
        }
        match self.host.resolve(dll, symbol) {
            Some(address) => Resolution::Found {
                address,
                provenance: Provenance::Host,
            },
            None => Resolution::Missing,
        }
    }
}
