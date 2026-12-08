//! The tuner (F8): tries groups of the title's settings and switches of the
//! layer one after another while the title runs, measures the frames each
//! gives, and puts everything back. It writes nothing to the settings file;
//! what it found goes to `tune.txt` in the folder of the logs.
//!
//! The scene must stand still for it. Every third measurement is of the
//! settings as they are, and a group is held against the two of those around
//! it, so that a slow change of the scene does not count for or against it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use prism_game::settings::When;
use prism_gpu::tuning::{self, Barriers};

use super::{Pick, QUEUED, state};

/// What a group changes.
struct Group {
    name: &'static str,
    /// Options and their choices' texts.
    set: &'static [(&'static str, &'static str)],
    barriers: Barriers,
    /// The DLSS preset (0: the run's own).
    preset: u32,
}

const fn options(name: &'static str, set: &'static [(&'static str, &'static str)]) -> Group {
    Group { name, set, barriers: Barriers::Own, preset: 0 }
}

const RAYS: &[(&str, &str)] = &[
    ("bvh_quality", "low"),
    ("rt_directional_shadows", "low"),
    ("rt_local_shadows", "low"),
    ("rt_lod_light_shadows", "off"),
    ("rt_dynamic_shadows", "off"),
];
const SMALL_SHADOWS: &[(&str, &str)] = &[
    ("shadow_alpha_shadow_quality", "low"),
    ("shadow_alpha_tinted_shadows", "off"),
    ("shadow_grass_shadows", "low"),
    ("shadow_long_shadows", "off"),
    ("shadow_particle_shadows", "off"),
    ("directional_screen_space_shadow_quality", "0"),
    ("world_height_shadow_quality", "0"),
];
const OBJECTS: &[(&str, &str)] =
    &[("lod_scale", "0.5"), ("small_cull_threshold", "2"), ("vehicle_lod_bias", "1"), ("vehicle_hd_count", "2")];
const EFFECTS: &[(&str, &str)] = &[
    ("particle_quality", "low"),
    ("decal_quality", "low"),
    ("pom_quality", "low"),
    ("alpha_transmission", "low"),
    ("fur_display_quality", "low"),
    ("hair_simulation_quality", "low"),
    ("ssro_sample_count", "1"),
    ("timecycle_quality", "low"),
];
const WATER: &[(&str, &str)] = &[
    ("water_quality", "low"),
    ("water_reflection_ssr", "off"),
    ("water_surface_wave_sim_quality", "low"),
    ("water_tessellation_quality", "low"),
];
const PLANTS: &[(&str, &str)] = &[
    ("grass_lod", "0.5"),
    ("tree_quality", "low"),
    ("tree_tessellation_enabled", "off"),
    ("tessellation", "low"),
    ("imposter_quality", "low"),
];
const LIGHT: &[(&str, &str)] = &[("lighting_quality", "low")];
const FOG: &[(&str, &str)] = &[("volumetrics_quality", "low")];
const SUN: &[(&str, &str)] = &[("directional_shadow_quality", "low"), ("shadow_soft_shadows", "low")];
const LAMPS: &[(&str, &str)] = &[("local_shadow_quality", "low")];
const BOUNCED: &[(&str, &str)] = &[("global_illumination_quality", "low")];
const MIRRORS: &[(&str, &str)] = &[("reflection_quality", "low"), ("mirror_quality", "low")];
const FOG_LIGHT: &[(&str, &str)] =
    &[("volumetrics_lighting_quality", "low"), ("volumetrics_raymarch_resolution_unclamped", "off")];
const SURFACES: &[(&str, &str)] = &[
    ("subsurface_scatter_quality", "low"),
    ("deepsurface_quality", "low"),
    ("water_simulation_quality", "low"),
    ("water_lighting_quality", "low"),
];

/// The groups tried, those that need the title's frame reset last.
const GROUPS: &[Group] = &[
    options("reflex off", &[("reflex", "off")]),
    Group { name: "barriers merged", set: &[], barriers: Barriers::Merged, preset: 0 },
    Group { name: "barriers without read to read", set: &[], barriers: Barriers::Reads, preset: 0 },
    options("ray tracing low", RAYS),
    options("small shadows low", SMALL_SHADOWS),
    options("fewer far objects", OBJECTS),
    options("lod_scale 0.75 alone", &[("lod_scale", "0.75")]),
    options("lighting low", LIGHT),
    options("fog low", FOG),
    options("effects low", EFFECTS),
    options("water low", WATER),
    options("plants low", PLANTS),
    options("variable-rate shading", &[("vrs_enabled", "on")]),
    Group { name: "DLSS preset K", set: &[], barriers: Barriers::Own, preset: 11 },
    Group { name: "DLSS preset E", set: &[], barriers: Barriers::Own, preset: 5 },
    options("sun shadows low", SUN),
    options("lamp shadows low", LAMPS),
    options("bounced light low", BOUNCED),
    options("reflections low", MIRRORS),
    options("fog light low", FOG_LIGHT),
    options("surfaces low", SURFACES),
];

/// Everything of the groups at once, but for the far objects.
const ALL: &[&[(&str, &str)]] = &[
    RAYS, SMALL_SHADOWS, EFFECTS, WATER, PLANTS, LIGHT, FOG, SUN, LAMPS, BOUNCED, MIRRORS, FOG_LIGHT, SURFACES,
];

/// How long a measurement takes, and how long the title gets before it
/// after a change that takes effect at once and after a frame reset.
const MEASURE: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_millis(1500);
const SETTLE_RESET: Duration = Duration::from_secs(4);
const CARD_TIMES: Duration = Duration::from_secs(16);

static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

/// The tuner's key was pressed: it starts, or stops if it runs.
pub fn key() {
    if RUNNING.swap(true, Ordering::AcqRel) {
        STOP.store(true, Ordering::Release);
        return;
    }
    STOP.store(false, Ordering::Release);
    let begun = std::thread::Builder::new().name("prism-tuner".into()).spawn(|| {
        run();
        RUNNING.store(false, Ordering::Release);
    });
    if begun.is_err() {
        RUNNING.store(false, Ordering::Release);
    }
}

/// Why the tuner goes no further.
struct Stopped;

/// Waits for `time`, unless the key is pressed again or the menu opened.
fn wait(time: Duration) -> Result<(), Stopped> {
    let end = Instant::now() + time;
    loop {
        if STOP.load(Ordering::Acquire) || super::is_open() {
            return Err(Stopped);
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
}

/// What this run of the tuner found, and the options as it found them.
struct Run {
    own: Vec<Pick>,
    path: PathBuf,
    text: String,
    step: usize,
    of: usize,
}

impl Run {
    fn note(&mut self, line: &str) {
        println!("tuner          {line}");
        self.text.push_str(line);
        self.text.push('\n');
        let _ = std::fs::write(&self.path, &self.text);
    }

    /// Gives the title and the layer `set`, and every other option as the
    /// tuner found it. Whether that takes a frame reset.
    fn give(&self, set: &[(&str, &str)]) -> bool {
        let mut reset = false;
        let mut guard = state();
        let Some(s) = guard.as_mut() else { return false };
        let live = s.live;
        for (o, &own) in s.opts.iter_mut().zip(&self.own) {
            let asked = set.iter().find(|(key, _)| *key == o.def.key);
            let to = match asked.map(|(_, text)| o.def.choices.iter().position(|c| c.text == *text)) {
                Some(Some(pick)) => Some(pick),
                _ => own,
            };
            let when = o.when(live);
            if to == o.queued.unwrap_or(o.running) || o.env.is_some() || matches!(when, When::Start(_)) {
                continue;
            }
            if o.def.target.in_block() {
                reset |= when == When::Reset;
                o.queued = Some(to);
                QUEUED.store(true, Ordering::Release);
            } else {
                o.running = to;
                super::ours(o.def.target, to.map(|i| o.def.choices[i].value));
            }
        }
        reset
    }

    /// Frames a second and draws a frame with `group` given.
    fn measure(&mut self, group: &Group) -> Result<(f64, f64), Stopped> {
        self.step += 1;
        tuning::say(&[
            format!("Prism tuner   {} of {}", self.step, self.of),
            format!("Testing: {}", group.name),
            "Stand still, don't move the camera. F8 stops.".to_owned(),
        ]);
        tuning::set_barriers(group.barriers);
        tuning::set_dlss_preset(group.preset);
        let reset = self.give(group.set);
        let given = Instant::now();
        while QUEUED.load(Ordering::Acquire) && given.elapsed() < Duration::from_secs(3) {
            wait(Duration::from_millis(50))?;
        }
        wait(if reset || group.preset != 0 { SETTLE_RESET } else { SETTLE })?;
        let (from, begun) = (tuning::so_far(), Instant::now());
        wait(MEASURE)?;
        let (to, took) = (tuning::so_far(), begun.elapsed().as_secs_f64());
        let frames = (to.0 - from.0).max(1) as f64;
        Ok((frames / took, (to.1 - from.1) as f64 / frames))
    }

    fn all(&mut self) -> Result<(), Stopped> {
        const OWN: Group = options("your settings", &[]);
        tuning::count(true);
        let first = tuning::so_far().0;
        let mut base = self.measure(&OWN)?;
        let frames = (tuning::so_far().0 - first).max(1) as f64;
        let counts: Vec<String> = tuning::COUNTED
            .iter()
            .zip(tuning::counted())
            .map(|(name, n)| format!("{name} {:.0}", n as f64 / frames))
            .collect();
        tuning::count(false);
        self.note(&format!("a frame's barriers: {}", counts.join(", ")));
        self.note(&format!("{:<34}{:>7.2} fps {:>6.0} draws", OWN.name, base.0, base.1));

        let together: &'static [(&str, &str)] = Vec::leak(ALL.concat());
        let objects_too: &'static [(&str, &str)] = Vec::leak([together, OBJECTS].concat());
        let last = [options("everything low", together), options("everything low, fewer objects", objects_too)];
        let groups: Vec<&Group> = GROUPS.iter().chain(&last).collect();
        for pair in groups.chunks(2) {
            let mut got = Vec::new();
            for group in pair {
                got.push((group, self.measure(group)?));
            }
            let after = self.measure(&OWN)?;
            for (i, (group, (fps, draws))) in got.iter().enumerate() {
                // Milliseconds a frame against those of the settings as they
                // are, at this group's place between the two measurements.
                let at = (i + 1) as f64 / (got.len() + 1) as f64;
                let own = (1e3 / base.0) * (1.0 - at) + (1e3 / after.0) * at;
                self.note(&format!(
                    "{:<34}{fps:>7.2} fps {draws:>6.0} draws  {:+.2} ms, {:+.1} % fps",
                    group.name,
                    1e3 / fps - own,
                    (fps * own / 1e3 - 1.0) * 100.0,
                ));
            }
            self.note(&format!("{:<34}{:>7.2} fps {:>6.0} draws", OWN.name, after.0, after.1));
            base = after;
        }
        self.card("your settings", &[])?;
        self.card("everything low", together)
    }

    /// The card's times by what ran, with `set` given.
    fn card(&mut self, name: &str, set: &[(&str, &str)]) -> Result<(), Stopped> {
        self.step += 1;
        tuning::say(&[
            format!("Prism tuner   {} of {}", self.step, self.of),
            "Timing the graphics card (slower for a moment)".to_owned(),
            "Stand still, don't move the camera. F8 stops.".to_owned(),
        ]);
        self.give(set);
        wait(SETTLE_RESET)?;
        let file = self.path.with_file_name(format!("tune-card-{}.txt", name.replace(' ', "-")));
        let _ = std::fs::remove_file(&file);
        tuning::card_times(Some(file));
        let waited = wait(CARD_TIMES);
        tuning::card_times(None);
        waited
    }
}

fn run() {
    let Some(mut run) = begin() else {
        tuning::say(&["Prism tuner".to_owned(), "It can't run here: settings can't change in this run.".to_owned()]);
        std::thread::sleep(Duration::from_secs(5));
        tuning::say(&[]);
        return;
    };
    let done = run.all();
    tuning::count(false);
    tuning::set_barriers(Barriers::Own);
    tuning::set_dlss_preset(0);
    run.give(&[]);
    let end = if done.is_ok() { "Done. Your settings are back." } else { "Stopped. Your settings are back." };
    run.note(end);
    tuning::say(&["Prism tuner".to_owned(), end.to_owned()]);
    std::thread::sleep(Duration::from_secs(10));
    tuning::say(&[]);
}

/// The options as they stand, written down with the title's own values.
/// `None` with the title's settings not applied yet or not to be changed
/// while it runs.
fn begin() -> Option<Run> {
    let guard = state();
    let s = guard.as_ref().filter(|s| s.live && s.applied)?;
    let own = s.opts.iter().map(|o| o.running).collect();
    let values: Vec<String> = s
        .opts
        .iter()
        .filter(|o| o.def.target.in_block())
        .map(|o| {
            let title = o.title.map_or("?".to_owned(), |v| o.number(v));
            match o.written() {
                Some(v) => format!("{}={} (the title's {title})", o.def.key, o.number(v)),
                None => format!("{}={title}", o.def.key),
            }
        })
        .collect();
    drop(guard);
    let folder = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.parent()?.join("logs")));
    let folder = folder.filter(|f| f.is_dir()).unwrap_or_else(|| Path::new(".").to_owned());
    let singles = GROUPS.len() + 2;
    let mut run =
        Run { own, path: folder.join("tune.txt"), text: String::new(), step: 0, of: singles + singles.div_ceil(2) + 3 };
    run.note(&format!("the settings: {}", values.join(", ")));
    Some(run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_game::settings::SETTINGS;

    /// Every option and every choice a group names is there.
    #[test]
    fn the_groups_name_real_choices() {
        for (key, text) in GROUPS.iter().flat_map(|g| g.set).chain(ALL.iter().copied().flatten()) {
            let def = SETTINGS.iter().find(|s| s.key == *key).unwrap_or_else(|| panic!("no option {key}"));
            assert!(def.choices.iter().any(|c| c.text == *text), "{key} has no choice {text}");
        }
    }
}
