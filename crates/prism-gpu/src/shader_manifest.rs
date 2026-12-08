//! The check tool of the shader cache's key (`prism_shader::emit::key`):
//! translates every shader of a corpus with each host profile ([`HOSTS`])
//! and writes `crates/prism-shader/translation-manifest.txt` when, for every
//! profile, what is made changed only where the key changes too. Run it
//! before a release, in release mode (some minutes, every processor):
//!
//! ```text
//! set PRISM_CHECK_CORPUS=<a cache folder>\pipelines\created-shaders.bin   (the first run only)
//! cargo test -p prism-gpu --release --lib shader_manifest::translation_manifest -- --ignored --nocapture
//! ```
//!
//! The first run copies the corpus (every shader the title created, its
//! containers) into the tool's folder ([`check_dir`], not the tree: they are
//! the title's) and keeps it: every later run translates the same programs.
//! Each run keeps there, per profile, every program's rules digest and the
//! digest of its translations, with the sources they were made from.
//!
//! A profile passes when its settings or its epoch and revisions changed
//! (the key changes there: nothing kept is served), or when what it makes
//! is the same as at the last verification, or differs only for programs
//! whose rules by hash changed (their key changes). Otherwise the run fails
//! and names the programs, and the manifest stays as it was: the build
//! keys on the sources until the epoch or a revision in effect there is
//! raised. Each profile runs in a process of its own (this test binary,
//! [`translation_profile`]): the settings are read once per process.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use prism_shader::emit::key::{Manifest, Profile};

/// A host the check translates for: what the layer tells the translator
/// about the card, and the `PRISM_` switches the launcher's options set.
struct Host {
    name: &'static str,
    amd: bool,
    rdna2: bool,
    max_wave: u32,
    env: &'static [(&'static str, &'static str)],
}

/// The launcher's settings players run with: RX 7000/9000 (and RX 6000
/// told apart, `set_host_rdna2`) with the defaults and with the options
/// that reach the translator (`heap_first_lane`, `mesh_counts`,
/// `wave_lanes`), and a card of 32-lane waves. A host with other settings
/// keys on the sources (`shader_cache::keyed_by`).
const HOSTS: &[Host] = &[
    Host { name: "amd-wave64", amd: true, rdna2: false, max_wave: 64, env: &[] },
    Host { name: "amd-wave64-hfl-on", amd: true, rdna2: false, max_wave: 64, env: &[("PRISM_HEAP_FIRST_LANE", "1")] },
    Host { name: "amd-wave64-mesh-exact", amd: true, rdna2: false, max_wave: 64, env: &[("PRISM_MESH_COUNTS", "exact")] },
    Host { name: "amd-wave32", amd: true, rdna2: false, max_wave: 32, env: &[] },
    Host { name: "rdna2-wave64", amd: true, rdna2: true, max_wave: 64, env: &[] },
    Host { name: "rdna2-wave64-hfl-off", amd: true, rdna2: true, max_wave: 64, env: &[("PRISM_HEAP_FIRST_LANE", "0")] },
    Host { name: "other-wave32", amd: false, rdna2: false, max_wave: 32, env: &[] },
];

/// The tool's folder: `PRISM_CHECK_DIR`, else `prism-shader-check` in the
/// user's local application data.
fn check_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("PRISM_CHECK_DIR") {
        return PathBuf::from(dir);
    }
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    local.join("prism-shader-check")
}

fn manifest_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../prism-shader/translation-manifest.txt")
}

/// The corpus's containers by program (the first 16 hex digits of their
/// BLAKE3, as the log names programs), each once: `created-shaders.bin`'s
/// tag, then each container behind its length (`pipeline::created`).
fn corpus(path: &Path) -> BTreeMap<String, Vec<u8>> {
    const TAG: &[u8; 8] = b"VICPSHD1";
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("corpus {}: {e}", path.display()));
    assert!(bytes.starts_with(TAG), "{} is no created-shaders.bin", path.display());
    let mut at = TAG.len();
    let mut programs = BTreeMap::new();
    while at + 4 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let Some(container) = bytes.get(at + 4..at + 4 + len) else { break };
        programs.entry(blake3::hash(container).to_hex()[..16].to_owned()).or_insert_with(|| container.to_vec());
        at += 4 + len;
    }
    programs
}

/// The corpus's identity: the digest of its programs, and how many.
fn corpus_id(corpus: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hash = blake3::Hasher::new();
    for program in corpus.keys() {
        hash.update(program.as_bytes());
    }
    format!("{} {}", &hash.finalize().to_hex()[..32], corpus.len())
}

/// Every program's rules digest (16 hex) and the digest of its two
/// translations (32 hex: the program's and its quad mask variant's, each
/// as the cache keeps it, or the error), made on as many threads as there
/// are processors.
fn translate_all(corpus: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, (String, String)> {
    let work: Vec<(&String, &Vec<u8>)> = corpus.iter().collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let made = std::sync::Mutex::new(BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut mine = Vec::new();
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&(program, container)) = work.get(i) else { break };
                    let rules = blake3::Hash::from_bytes(prism_shader::emit::rules_for(container)).to_hex();
                    let mut hash = blake3::Hasher::new();
                    for made in [prism_shader::emit::translate(container), prism_shader::emit::translate_quad_masked(container)] {
                        let bytes = match made {
                            Ok(shader) => super::shader_cache::encode_for_check(&shader),
                            Err(e) => format!("error: {e}").into_bytes(),
                        };
                        hash.update(&(bytes.len() as u64).to_le_bytes());
                        hash.update(&bytes);
                    }
                    mine.push((program.clone(), (rules[..16].to_owned(), hash.finalize().to_hex()[..32].to_owned())));
                }
                made.lock().unwrap().extend(mine);
            });
        }
    });
    made.into_inner().unwrap()
}

/// One profile's run: its settings' digest, its epoch and revisions, the
/// digest of everything made, every program's, and what it was made from.
#[derive(Debug, Default)]
struct Results {
    signature: String,
    revisions: String,
    outputs: String,
    stamp: String,
    corpus: String,
    programs: BTreeMap<String, (String, String)>,
}

fn outputs_of(programs: &BTreeMap<String, (String, String)>) -> String {
    let mut hash = blake3::Hasher::new();
    for (program, (rules, out)) in programs {
        hash.update(format!("{program} {rules} {out}\n").as_bytes());
    }
    hash.finalize().to_hex().to_string()
}

fn write_results(path: &Path, r: &Results) {
    let mut text = format!(
        "signature {}\nrevisions {}\noutputs {}\nstamp {}\ncorpus {}\n",
        r.signature, r.revisions, r.outputs, r.stamp, r.corpus
    );
    for (program, (rules, out)) in &r.programs {
        text.push_str(&format!("p {program} {rules} {out}\n"));
    }
    std::fs::write(path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

fn read_results(path: &Path) -> Option<Results> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut r = Results::default();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["signature", v] => r.signature = (*v).to_owned(),
            ["revisions", v] => r.revisions = (*v).to_owned(),
            ["outputs", v] => r.outputs = (*v).to_owned(),
            ["stamp", v] => r.stamp = (*v).to_owned(),
            ["corpus", v @ ..] => r.corpus = v.join(" "),
            ["p", program, rules, out] => {
                r.programs.insert((*program).to_owned(), ((*rules).to_owned(), (*out).to_owned()));
            }
            _ => {}
        }
    }
    Some(r)
}

/// What the sources and the entries' encoding are, as the manifest names them.
fn stamp() -> String {
    format!("{}/{}", prism_shader::SOURCES, env!("PRISM_SHADER_CACHE_SOURCE"))
}

/// Whether a profile's fresh run may stand ([`translation_manifest`]), and
/// what to say of it; `Err` with what failed.
fn verdict(entry: Option<&Profile>, last: Option<&Results>, last_stamp: &str, corpus: &str, fresh: &Results) -> Result<String, String> {
    let Some(entry) = entry else { return Ok("new profile".into()) };
    if entry.signature != fresh.signature {
        return Ok("its settings changed (the key changes there)".into());
    }
    if entry.revisions != fresh.revisions {
        return Ok("its epoch or a revision in effect there changed (the key changes there)".into());
    }
    if entry.outputs == fresh.outputs {
        return Ok("what it makes is unchanged".into());
    }
    let Some(last) = last.filter(|l| l.stamp == last_stamp && l.corpus == corpus && l.outputs == entry.outputs) else {
        return Err("what it makes changed, and the per-program results of the last verification are not here to tell \
                    a rule's change from the code's: raise the epoch or a revision in effect there"
            .into());
    };
    let mut changed = Vec::new();
    let mut by_rules = 0;
    for (program, (rules, out)) in &fresh.programs {
        match last.programs.get(program) {
            Some((was_rules, was_out)) if was_out != out => {
                if was_rules == rules {
                    changed.push(program.clone());
                } else {
                    by_rules += 1;
                }
            }
            _ => {}
        }
    }
    if changed.is_empty() {
        return Ok(format!("{by_rules} programs changed, each with its rules by hash (their key changes)"));
    }
    let shown: Vec<&str> = changed.iter().take(20).map(String::as_str).collect();
    Err(format!(
        "{} programs make something else with the same key (raise the epoch or a revision in effect there): {}",
        changed.len(),
        shown.join(" ")
    ))
}

/// Every program the lists of `crate::forms` name, in the form it runs in on
/// an NVIDIA card: translated, and taken by the host's shader validator.
#[test]
#[ignore = "needs PRISM_CHECK_CORPUS: a cache folder's pipelines\\created-shaders.bin"]
fn own_forms_are_valid() {
    use prism_shader::emit;
    let Some(from) = std::env::var_os("PRISM_CHECK_CORPUS") else { return };
    let corpus = corpus(Path::new(&from));
    emit::set_host_amd(false);
    emit::set_host_max_wave(32);
    let (heap, title) = crate::descriptor::host::portable_view_limits();
    emit::set_view_heap_limit(heap);
    emit::set_view_title_limit(title);
    let list = |text: &'static str| text.split_whitespace().collect::<std::collections::BTreeSet<_>>();
    let (split, direct) = (list(include_str!("forms/split.txt")), list(include_str!("forms/direct.txt")));
    let path = emit::validator::Validator::default_path().expect("dxil.dll");
    let mut v = emit::validator::Validator::load(Some(&path)).expect("the validator");
    let [mut good, mut absent] = [0; 2];
    let mut bad = Vec::new();
    for &program in split.union(&direct) {
        let Some(container) = corpus.get(program) else {
            absent += 1;
            continue;
        };
        let made = if direct.contains(program) {
            emit::translate_direct(container, split.contains(program))
        } else {
            emit::translate_split(container)
        };
        let checked = made.map_err(|e| format!("not translated: {e}")).and_then(|mut shader| {
            v.validate(&mut shader.dxil)?;
            if shader.mesh_copy.is_empty() { Ok(()) } else { v.validate(&mut shader.mesh_copy) }
        });
        match checked {
            Ok(()) => good += 1,
            Err(why) => bad.push(format!("{program}: {}", why.lines().next().unwrap_or_default())),
        }
    }
    eprintln!("{good} valid, {} not, {absent} not in the corpus", bad.len());
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Which programs can run in the direct form (a mesh program with its own
/// counts, `prism_shader::emit::translate_counts`): translated, and taken by
/// the host's shader validator. Their hashes go to `direct-<stage>.txt` and
/// those of mesh programs with their counts in the normal form to
/// `counts.txt`, in the folder `PRISM_CHECK_OUT`.
#[test]
#[ignore = "needs PRISM_CHECK_CORPUS: a cache folder's pipelines\\created-shaders.bin"]
fn programs_the_fast_forms_take() {
    use prism_shader::{emit, native::StageIo};
    let Some(from) = std::env::var_os("PRISM_CHECK_CORPUS") else { return };
    let out = PathBuf::from(std::env::var_os("PRISM_CHECK_OUT").expect("PRISM_CHECK_OUT"));
    let corpus = corpus(Path::new(&from));
    emit::set_host_amd(false);
    emit::set_host_max_wave(32);
    let (heap, title) = crate::descriptor::host::portable_view_limits();
    emit::set_view_heap_limit(heap);
    emit::set_view_title_limit(title);
    let path = emit::validator::Validator::default_path().expect("dxil.dll");
    let work: Vec<(&String, &Vec<u8>)> = corpus.iter().collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let good = std::sync::Mutex::new(BTreeMap::<String, Vec<String>>::new());
    let bad = std::sync::Mutex::new(BTreeMap::<String, usize>::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            scope.spawn(|| {
                let mut v = emit::validator::Validator::load(Some(&path)).expect("the validator");
                while let Some(&(program, container)) = work.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let stage = prism_shader::Container::parse(container)
                        .ok()
                        .and_then(|c| prism_shader::native_programs(c.part(prism_shader::FourCC::DXIL)?.data).ok())
                        .and_then(|p| {
                            p.iter().find_map(|p| match p.io {
                                StageIo::Ms(_) => Some("mesh"),
                                StageIo::Ps { .. } => Some("pixel"),
                                StageIo::Vs { .. } => Some("vertex"),
                                StageIo::Cs(_) => Some("compute"),
                                _ => None,
                            })
                        })
                        .unwrap_or("other");
                    // With `PRISM_CHECK_SPLIT=<file>`: which of the mesh programs it lists the
                    // validator takes split, in the lean form they run in, to `split-valid.txt`.
                    if let Ok(list) = std::env::var("PRISM_CHECK_SPLIT") {
                        let listed = std::fs::read_to_string(&list).expect("PRISM_CHECK_SPLIT");
                        if stage != "mesh" || !listed.split_whitespace().any(|h| h == program) {
                            continue;
                        }
                        let direct = include_str!("forms/direct.txt").split_whitespace().any(|h| h == program);
                        let checked = emit::translate_lean(container, true, direct, 7)
                            .map_err(|e| e.to_string())
                            .and_then(|mut shader| v.validate(&mut shader.dxil));
                        match checked {
                            Ok(()) => good.lock().unwrap().entry("split-valid".to_owned()).or_default().push(program.clone()),
                            Err(why) => {
                                *bad.lock().unwrap().entry(format!("split: {program} {}", why.lines().next().unwrap_or_default())).or_default() += 1;
                            }
                        }
                        continue;
                    }
                    // With `PRISM_CHECK_LEAN=<bits>`: those the validator refuses in the lean
                    // form they run in, to `lean-refused.txt`.
                    if let Some(bits) = std::env::var("PRISM_CHECK_LEAN").ok().and_then(|b| b.parse().ok()) {
                        let in_list = |list: &str| list.split_whitespace().any(|h| h == program);
                        let split = stage == "mesh" && in_list(include_str!("forms/split.txt"));
                        let direct = in_list(include_str!("forms/direct.txt"));
                        let checked = emit::translate_lean(container, split, direct, bits)
                            .map_err(|e| e.to_string())
                            .and_then(|mut shader| v.validate(&mut shader.dxil));
                        if let Err(why) = checked {
                            good.lock().unwrap().entry("lean-refused".to_owned()).or_default().push(program.clone());
                            *bad.lock().unwrap().entry(format!("lean: {}", why.lines().next().unwrap_or_default())).or_default() += 1;
                        }
                        continue;
                    }
                    let forms: &[&str] = if stage == "mesh" { &["direct-mesh", "counts"] } else { &["direct"] };
                    for &form in forms {
                        let made = match form {
                            "direct" => emit::translate_direct(container, false),
                            _ => emit::translate_counts(container, form == "direct-mesh"),
                        };
                        let list = if form == "direct" { format!("direct-{stage}") } else { form.to_owned() };
                        let checked = made.map_err(|e| e.to_string()).and_then(|mut shader| v.validate(&mut shader.dxil));
                        match checked {
                            Ok(()) => good.lock().unwrap().entry(list).or_default().push(program.clone()),
                            Err(why) => {
                                let why = format!("{list}: {}", why.lines().next().unwrap_or_default());
                                *bad.lock().unwrap().entry(why).or_default() += 1;
                            }
                        }
                    }
                }
            });
        }
    });
    let mut bad: Vec<_> = bad.into_inner().unwrap().into_iter().collect();
    bad.sort_by_key(|b| std::cmp::Reverse(b.1));
    for (why, n) in bad.iter().take(25) {
        eprintln!("{n} not: {why}");
    }
    for (list, mut programs) in good.into_inner().unwrap() {
        programs.sort();
        eprintln!("{list}: {} valid", programs.len());
        std::fs::write(out.join(format!("{list}.txt")), programs.join("
") + "
").unwrap();
    }
}

/// One profile's run, in a process of its own (started by
/// [`translation_manifest`] with `PRISM_CHECK_PROFILE`, `PRISM_CHECK_CORPUS_FILE`
/// and `PRISM_CHECK_OUT`); without them it does nothing.
#[test]
#[ignore = "the check tool's own process for one profile"]
fn translation_profile() {
    let Ok(name) = std::env::var("PRISM_CHECK_PROFILE") else { return };
    let host = HOSTS.iter().find(|h| h.name == name).unwrap_or_else(|| panic!("no profile {name}"));
    let corpus_file = PathBuf::from(std::env::var_os("PRISM_CHECK_CORPUS_FILE").expect("PRISM_CHECK_CORPUS_FILE"));
    let out = PathBuf::from(std::env::var_os("PRISM_CHECK_OUT").expect("PRISM_CHECK_OUT"));
    // SAFETY: this process runs this one test on one thread, started so by
    // `translation_manifest`, before any translation reads a setting.
    unsafe {
        for (key, _) in std::env::vars_os() {
            let key = key.to_string_lossy().into_owned();
            if key.starts_with("PRISM_") && !key.starts_with("PRISM_CHECK_") {
                std::env::remove_var(&key);
            }
        }
        for (key, value) in host.env {
            std::env::set_var(key, value);
        }
    }
    prism_shader::emit::set_host_amd(host.amd);
    prism_shader::emit::set_host_rdna2(host.rdna2);
    prism_shader::emit::set_host_max_wave(host.max_wave);
    let (heap, title) = crate::descriptor::host::portable_view_limits();
    prism_shader::emit::set_view_heap_limit(heap);
    prism_shader::emit::set_view_title_limit(title);
    let corpus = corpus(&corpus_file);
    let began = std::time::Instant::now();
    let programs = translate_all(&corpus);
    let results = Results {
        signature: super::shader_cache::host_signature(),
        revisions: prism_shader::emit::key::revisions_digest(),
        outputs: outputs_of(&programs),
        stamp: stamp(),
        corpus: corpus_id(&corpus),
        programs,
    };
    write_results(&out, &results);
    eprintln!("{name}: {} programs in {:.0} s", corpus.len(), began.elapsed().as_secs_f64());
}

/// The check tool (module docs): every profile in a process of its own,
/// then the manifest, if every profile passes.
#[test]
#[ignore = "the shader cache's check tool: some minutes on every processor"]
fn translation_manifest() {
    let dir = check_dir();
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let frozen = dir.join("corpus.bin");
    if !frozen.exists() {
        let from = std::env::var_os("PRISM_CHECK_CORPUS")
            .expect("the first run needs PRISM_CHECK_CORPUS: a cache folder's pipelines\\created-shaders.bin");
        std::fs::copy(&from, &frozen).unwrap_or_else(|e| panic!("copying the corpus: {e}"));
    }
    let corpus = corpus_id(&corpus(&frozen));
    let old = Manifest::parse(&std::fs::read_to_string(manifest_path()).unwrap_or_default());
    let last_stamp = format!("{}/{}", old.sources, old.cache_source);
    let exe = std::env::current_exe().expect("the test binary");
    let mut new = Manifest {
        sources: prism_shader::SOURCES.to_owned(),
        cache_source: env!("PRISM_SHADER_CACHE_SOURCE").to_owned(),
        corpus: corpus.clone(),
        profiles: Vec::new(),
    };
    let mut failed = Vec::new();
    for host in HOSTS {
        let out = dir.join(format!("{}.new", host.name));
        let _ = std::fs::remove_file(&out);
        let status = std::process::Command::new(&exe)
            .args(["shader_manifest::translation_profile", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
            .env("PRISM_CHECK_PROFILE", host.name)
            .env("PRISM_CHECK_CORPUS_FILE", &frozen)
            .env("PRISM_CHECK_OUT", &out)
            .status()
            .expect("the profile's process");
        assert!(status.success(), "profile {} failed: {status}", host.name);
        let fresh = read_results(&out).unwrap_or_else(|| panic!("profile {} wrote no results", host.name));
        let entry = old.profiles.iter().find(|p| p.name == host.name);
        let last = read_results(&dir.join(format!("{}.detail", host.name)));
        match verdict(entry, last.as_ref(), &last_stamp, &corpus, &fresh) {
            Ok(said) => eprintln!("{}: passes, {said}", host.name),
            Err(why) => {
                eprintln!("{}: FAILS, {why}", host.name);
                failed.push(host.name);
            }
        }
        new.profiles.push(Profile {
            name: host.name.to_owned(),
            signature: fresh.signature,
            revisions: fresh.revisions,
            outputs: fresh.outputs,
        });
    }
    assert!(failed.is_empty(), "the manifest is not written; profiles failing: {failed:?}");
    std::fs::write(manifest_path(), new.render()).expect("writing the manifest");
    for host in HOSTS {
        let _ = std::fs::rename(dir.join(format!("{}.new", host.name)), dir.join(format!("{}.detail", host.name)));
    }
    eprintln!("manifest written: {}", manifest_path().display());
}

#[test]
fn a_profile_passes_only_where_the_key_changes_with_what_it_makes() {
    let profile = |sig: &str, rev: &str, out: &str| Profile {
        name: "p".into(),
        signature: sig.into(),
        revisions: rev.into(),
        outputs: out.into(),
    };
    let results = |out: &str, programs: &[(&str, &str, &str)]| Results {
        signature: "s".into(),
        revisions: "r".into(),
        outputs: out.into(),
        stamp: "stamp".into(),
        corpus: "c".into(),
        programs: programs.iter().map(|&(p, r, o)| (p.to_owned(), (r.to_owned(), o.to_owned()))).collect(),
    };
    let last = results("o1", &[("a", "r0", "x"), ("b", "r0", "y")]);
    // New, other settings, other revisions, unchanged: pass.
    assert!(verdict(None, None, "stamp", "c", &results("o2", &[])).is_ok());
    assert!(verdict(Some(&profile("other", "r", "o1")), None, "stamp", "c", &results("o2", &[])).is_ok());
    assert!(verdict(Some(&profile("s", "other", "o1")), None, "stamp", "c", &results("o2", &[])).is_ok());
    assert!(verdict(Some(&profile("s", "r", "o1")), None, "stamp", "c", &results("o1", &[])).is_ok());
    // Changed with the same key: fails without the last results, and where
    // a program's rules did not change.
    assert!(verdict(Some(&profile("s", "r", "o1")), None, "stamp", "c", &results("o2", &[])).is_err());
    let code = results("o2", &[("a", "r0", "x2"), ("b", "r0", "y")]);
    assert!(verdict(Some(&profile("s", "r", "o1")), Some(&last), "stamp", "c", &code).unwrap_err().contains(" a"));
    // Changed only where the rules changed: passes.
    let rules = results("o2", &[("a", "r1", "x2"), ("b", "r0", "y")]);
    assert!(verdict(Some(&profile("s", "r", "o1")), Some(&last), "stamp", "c", &rules).is_ok());
    // The last results of another verification or corpus tell nothing.
    assert!(verdict(Some(&profile("s", "r", "o1")), Some(&last), "other", "c", &rules).is_err());
    assert!(verdict(Some(&profile("s", "r", "o1")), Some(&last), "stamp", "other", &rules).is_err());
}
