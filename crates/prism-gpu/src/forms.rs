//! The forms programs run in, and a way to compare them in one scene.
//!
//! In the normal form a program is what its translation is in the pipelines
//! of earlier runs. Beside it a mesh program can run split
//! (`crate::splitmesh`), and any program in the direct form
//! (`crate::direct`). Which ones do is a [`Variant`]: a run has one, or
//! up to [`MOST`] for a test (`PRISM_FORMS`), which goes from one to the next
//! every five seconds ([`next`]) while the title runs.

use std::collections::HashSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The most variants a run compares.
pub(crate) const MOST: usize = 4;

/// Some of the programs, by hash.
enum Which {
    None,
    All,
    Listed(HashSet<String>),
    AllBut(HashSet<String>),
}

impl Which {
    /// What `text` says: nothing, `0` or `off` none of them, `all` every
    /// one, else a file of hashes, one a line.
    fn read(text: &str) -> Which {
        match text.trim() {
            "" | "0" | "off" => Which::None,
            "all" => Which::All,
            path => match std::fs::read_to_string(path) {
                Ok(text) => Which::Listed(text.split_whitespace().map(str::to_owned).collect()),
                Err(e) => {
                    tracing::warn!(error = %e, path, "forms: a list of programs is not readable, none is taken");
                    Which::None
                }
            },
        }
    }

    fn has(&self, hash: &str) -> bool {
        match self {
            Which::None => false,
            Which::All => true,
            Which::Listed(set) => set.contains(hash),
            Which::AllBut(set) => !set.contains(hash),
        }
    }
}

/// Which programs run in which form.
struct Variant {
    name: String,
    /// The mesh programs that run as amplification shaders.
    split: Which,
    /// The programs in the direct form.
    direct: Which,
    /// The mesh programs, of those not split, that declare their own counts
    /// (`prism_shader::emit::translate_counts`).
    counts: Which,
    /// The programs in the lean form, and which of its parts they take
    /// (`prism_shader::emit::translate_lean`).
    lean: Which,
    lean_bits: u32,
    /// The Reflex mode its frames run with, if it names one.
    reflex: Option<crate::reflex::Mode>,
    /// Mesh pipelines have no pixel stage (a measurement of what the
    /// geometry costs; the picture is wrong).
    no_pixels: bool,
    /// The processors the driver's background compiling may use while its
    /// frames run (0: all), if it says so.
    background: Option<usize>,
}

/// The run's variants: those of `PRISM_FORMS`, each `split=`, `direct=` and
/// `counts=` with what [`Which::read`] takes, `reflex=` with `off`, `on` or `boost`,
/// `background=` with a number of processors, and `pixels=off`, between
/// commas, the variants between `|`; without it one, of `PRISM_SPLIT_MESH`,
/// `PRISM_DIRECT` and `PRISM_COUNTS`.
fn variants() -> &'static [Variant] {
    static VARIANTS: OnceLock<Vec<Variant>> = OnceLock::new();
    VARIANTS.get_or_init(|| {
        let var = |name| std::env::var(name).unwrap_or_default();
        let Some(forms) = std::env::var("PRISM_FORMS").ok().filter(|f| !f.trim().is_empty()) else {
            // The programs measured to run faster in another form, unless the run names its own.
            let listed = |name, own: &str| match std::env::var(name) {
                Ok(text) => Which::read(&text),
                Err(_) => Which::Listed(own.split_whitespace().map(str::to_owned).collect()),
            };
            return vec![Variant {
                name: "order=need,prio=2".to_owned(),
                split: listed("PRISM_SPLIT_MESH", include_str!("forms/split.txt")),
                direct: listed("PRISM_DIRECT", include_str!("forms/direct.txt")),
                counts: Which::read(&var("PRISM_COUNTS")),
                // Every program but those the validator refuses in it.
                lean: match std::env::var("PRISM_LEAN") {
                    Ok(text) => Which::read(&text),
                    Err(_) => Which::AllBut(
                        include_str!("forms/lean-refused.txt").split_whitespace().map(str::to_owned).collect(),
                    ),
                },
                lean_bits: 7,
                reflex: None,
                no_pixels: false,
                background: Some(var("PRISM_BACKGROUND_CPUS").trim().parse().unwrap_or(1)),
            }];
        };
        let variants: Vec<Variant> = forms
            .split('|')
            .take(MOST)
            .map(|text| {
                let of = |key| text.split(',').find_map(|p| p.trim().strip_prefix(key)?.strip_prefix('=')).unwrap_or("");
                Variant {
                    name: text.trim().to_owned(),
                    split: Which::read(of("split")),
                    direct: Which::read(of("direct")),
                    counts: Which::read(of("counts")),
                    lean: Which::read(of("lean")),
                    lean_bits: of("bits").parse().unwrap_or(5),
                    reflex: match of("reflex") {
                        "off" => Some(crate::reflex::Mode::Off),
                        "on" => Some(crate::reflex::Mode::On),
                        "boost" => Some(crate::reflex::Mode::Boost),
                        _ => None,
                    },
                    no_pixels: of("pixels") == "off",
                    background: of("background").parse().ok(),
                }
            })
            .collect();
        tracing::info!(n = variants.len(), forms, "forms: the run goes from one variant to the next every five seconds");
        variants
    })
}

/// The form of a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Form {
    pub(crate) split: bool,
    pub(crate) direct: bool,
    pub(crate) counts: bool,
    /// The parts of the lean form it takes (0: none).
    pub(crate) lean: u32,
}

pub(crate) fn count() -> usize {
    variants().len()
}

/// Whether any variant has a split program; a program in the direct form.
pub(crate) fn splits() -> bool {
    variants().iter().any(|v| !matches!(v.split, Which::None))
}

pub(crate) fn directs() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| variants().iter().any(|v| !matches!(v.direct, Which::None)))
}

/// The form program `hash` of `stage` has in `variant`. A program with a
/// replacement stays in the normal form, which that is written against.
pub(crate) fn of(variant: usize, hash: &str, stage: &str) -> Form {
    let v = &variants()[variant];
    let own = !crate::shader_replace::takes(hash, stage);
    let split = own && stage == "mesh" && v.split.has(hash) && crate::splitmesh::ready();
    // Plain products in mesh programs alone: a filter that goes from frame to frame in a compute
    // program may read what memory held before its first frame, where the console's rule throws
    // a NaN away. (Looked for as the cause of white specks and blocks in lamps' shadows, seen in
    // 2 starts of 8; with this still in 1 of 14, so that cause is open.)
    let products = if stage == "mesh" { 0 } else { prism_shader::emit::LEAN_PRODUCTS };
    let lean = if own && v.lean.has(hash) { v.lean_bits & !products } else { 0 };
    Form { split, direct: own && v.direct.has(hash), counts: own && stage == "mesh" && !split && v.counts.has(hash), lean }
}

/// Whether mesh pipelines have no pixel stage in `variant`.
pub(crate) fn no_pixels(variant: usize) -> bool {
    variants()[variant].no_pixels
}

/// The first variant in which program `hash` of `stage` has the form it has
/// in `variant`.
pub(crate) fn first_alike(variant: usize, hash: &str, stage: &str) -> usize {
    if variant == 0 {
        return 0;
    }
    let form = of(variant, hash, stage);
    (0..variant).find(|&v| of(v, hash, stage) == form).unwrap_or(variant)
}

/// The processor's cores this process kept busy since the last call.
fn cores() -> f64 {
    use std::sync::Mutex;
    use std::time::Instant;
    static LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    let [mut born, mut ended, mut kernel, mut user] = [windows::Win32::Foundation::FILETIME::default(); 4];
    // SAFETY: the process's own times into four locals.
    let read = unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        GetProcessTimes(GetCurrentProcess(), &mut born, &mut ended, &mut kernel, &mut user)
    };
    if read.is_err() {
        return 0.0;
    }
    let of = |t: windows::Win32::Foundation::FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    let now = (Instant::now(), of(kernel) + of(user));
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner()).replace(now);
    last.map_or(0.0, |(at, busy)| (now.1 - busy) as f64 / 1e7 / (now.0 - at).as_secs_f64().max(1e-3))
}

static NOW: AtomicUsize = AtomicUsize::new(0);

/// The variant draws and dispatches recorded now run in.
pub(crate) fn now() -> usize {
    NOW.load(Ordering::Relaxed)
}

/// Whether the tuner says which variant runs ([`hold`]).
static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Frames from now on run in `variant` (one of the run's), until told again.
pub(crate) fn hold(variant: usize) {
    if variant >= count() {
        return;
    }
    HELD.store(true, Ordering::Relaxed);
    if NOW.swap(variant, Ordering::Relaxed) != variant {
        crate::recording::set(&variants()[variant].name);
    }
}

/// With the frame line, every five seconds: says which variant the frames
/// since the last one ran in, and goes on to the next.
pub(crate) fn next() {
    let n = count();
    static BEGUN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if n == 1 && !BEGUN.swap(true, Ordering::Relaxed) {
        crate::recording::set(&variants()[0].name);
        if let Some(cpus) = variants()[0].background {
            crate::background::limit(cpus);
        }
    }
    if n > 1 && !HELD.load(Ordering::Relaxed) {
        let was = now();
        let next = (was + 1) % n;
        NOW.store(next, Ordering::Relaxed);
        crate::recording::set(&variants()[next].name);
        if let Some(mode) = variants()[next].reflex {
            crate::reflex::set(mode);
        }
        if let Some(cpus) = variants()[next].background {
            crate::background::limit(cpus);
        }
        let cores = cores();
        tracing::info!("forms: the frames of these lines ran in variant {was} ({}), {cores:.2} cores", variants()[was].name);
    }
}
