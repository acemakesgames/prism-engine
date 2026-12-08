//! The console's floating point mode for title code: denormal floats
//! flushed to zero. Its own module, with no Windows or HLE dependency, so
//! `audio.rs` uses it the same way in the game and in `tools/audio-tests`.

use std::sync::OnceLock;

/// MXCSR's flush-to-zero (results) and denormals-are-zero (inputs) bits.
pub(crate) const FTZ_DAZ: u32 = 0x8000 | 0x0040;

/// Whether title threads get [`FTZ_DAZ`]: on unless `PRISM_DENORMALS=keep`.
pub(crate) fn flush_denormals() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let keep = std::env::var("PRISM_DENORMALS").is_ok_and(|v| v.trim().eq_ignore_ascii_case("keep"));
        tracing::info!(
            flush = !keep,
            "title threads: denormal floats flushed to zero as on the console (PRISM_DENORMALS=keep turns it off)"
        );
        !keep
    })
}

/// Sets flush-to-zero and denormals-are-zero on the calling thread, as the
/// console runs title code. A Windows thread starts with both off, so
/// decaying values (reverb tails, filters, voices fading out) can fall into
/// denormal arithmetic, which is many times slower on x86. Elsewhere (the
/// native audio tests on other processors) it does nothing.
pub fn console_float_mode() {
    if !flush_denormals() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    {
        let mut csr = 0u32;
        // SAFETY: reads and writes this thread's SSE control word; only the
        // two denormal bits change.
        unsafe {
            std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut csr, options(nostack));
            csr |= FTZ_DAZ;
            std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const csr, options(nostack));
        }
    }
}
