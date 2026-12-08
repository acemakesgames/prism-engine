//! Names and digests that are in the files on disk already, kept as they were
//! when those were written. Changing one throws away what it stands for: the
//! shader cache took this PC half an hour to make.

/// The translator's sources and the cache entries' encoding
/// (`prism_shader::SOURCES`, `PRISM_SHADER_CACHE_SOURCE`) of the build that
/// made the cache, tag amd-4.6. This translator makes the same normal
/// translations: checked by running `shader_manifest::translation_profile`
/// on both and comparing what it wrote. A change to what it makes
/// of a program has to put its own digests here, which translates
/// everything again.
pub(crate) const SOURCES: [&str; 2] = ["a9752342b310148a5c15cac6d0d5ec1acdb339d9298a251fc26f125becec4ee9", "43f6011a044ec201a780bad97b6732243644b187b196628e7431fa37b42e34ca"];

/// The package version that build had.
pub(crate) const VERSION: &str = "0.1.0";

/// What the names of the switches began with then.
pub(crate) const SWITCH: &str = "LARP_";

/// The name of a switch as the cache's key has it.
pub(crate) fn switch(name: &str) -> String {
    format!("{SWITCH}{}", name.strip_prefix("PRISM_").unwrap_or(name))
}
