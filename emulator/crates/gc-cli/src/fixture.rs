//! Save-state fixtures: named boot scripts in `tests/fixtures/*.toml` whose
//! end state is generated on first use and cached in `target/fixtures/`.
//!
//! States are never committed (they are RAM/VRAM dumps of copyrighted games).
//! The cache key covers the fixture chain's text and the source of everything
//! that runs it (`build.rs`), so a change to the emulation regenerates them and
//! a stale state cannot hide a regression.

use std::collections::HashMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::sync::{Arc, Mutex, OnceLock};

use gc_core::StopReason;
use gc_core::crc32::crc32;
use gc_core::savestate;
use toml_edit::DocumentMut;

use crate::args::AnyResult;
use crate::cmd::check::{Setup, parse_setup, reject_unknown, strings, uint, workspace_root};
use crate::harness::{ScriptedTyping, apply_input, start_system_with_carts};
use crate::source_hash::source_hash;

const KEYS: &[&str] = &[
    "description",
    "fixture",
    "cart",
    "cart2",
    "frames",
    "press",
    "tap",
    "type",
    "patches",
    "no_patches",
    "cheats",
    "overclock",
    "dma_timing",
    "mame_irq",
    "poke",
    "blit_irq_loss",
    // What the end state must look like; checked by `check --fixtures`.
    "end",
];
const MAX_CHAIN: usize = 8;
/// States kept per fixture, so going back to another branch or undoing a
/// change finds its states still there. Each is about 60 KB.
const KEPT_STATES: usize = 4;

/// `FRAME:ADDR=VALUE` (address and value in hex): write a byte as the CPU
/// would, once, before that frame runs. For starting deep in a game (such as
/// setting its stage number on a menu) where no route or cheat gets there.
#[derive(Debug, PartialEq, Eq)]
struct Poke {
    frame: u64,
    addr: u16,
    value: u8,
}

fn parse_poke(text: &str) -> Result<Poke, String> {
    let bad = || format!("bad poke `{text}`: expected FRAME:ADDR=VALUE (hex address and value)");
    let (frame, write) = text.split_once(':').ok_or_else(bad)?;
    let (addr, value) = write.split_once('=').ok_or_else(bad)?;
    Ok(Poke {
        frame: frame.trim().parse().map_err(|_| bad())?,
        addr: u16::from_str_radix(addr.trim(), 16).map_err(|_| bad())?,
        value: u8::from_str_radix(value.trim(), 16).map_err(|_| bad())?,
    })
}

/// One lock per fixture name, held while its cached state is checked for and
/// built, so that parallel `check` jobs sharing a fixture build it once. A
/// child holds its lock while its parent is prepared (child before parent,
/// and chains are acyclic), so the locks cannot deadlock.
fn build_lock(name: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut locks = LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    locks.entry(name.to_owned()).or_default().clone()
}

pub(crate) fn file(name: &str) -> PathBuf {
    workspace_root().join(format!("tests/fixtures/{name}.toml"))
}

/// The code part of the cache key: the hash of the source this gc-cli was built
/// from (`build.rs`). When the source is different now, the hash may not be
/// that of the code in this program (a file edited while it was being built,
/// say), so the program's own CRC is added and its states are its alone.
fn code_key() -> &'static str {
    static KEY: OnceLock<String> = OnceLock::new();
    KEY.get_or_init(|| {
        let built_from = env!("GC_FIXTURE_SOURCES");
        match source_hash(Path::new(env!("CARGO_MANIFEST_DIR"))) {
            Ok(now) if now == built_from => now,
            _ => {
                let exe = std::env::current_exe().and_then(fs::read).map_or(0, |b| crc32(&b));
                format!("{built_from}{exe:08X}")
            }
        }
    })
}

fn read(name: &str) -> AnyResult<(String, DocumentMut)> {
    let path = file(name);
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("fixture `{name}` (tests/fixtures/{name}.toml): {e}"))?;
    let doc: DocumentMut = text.parse().map_err(|e| format!("fixture `{name}`: {e}"))?;
    reject_unknown(doc.as_table(), KEYS, &format!("fixture `{name}`"))?;
    Ok((text, doc))
}

/// Cache key over the fixture and every fixture it builds on. The `[end]`
/// table is left out: it describes the end state rather than producing it, so
/// blessing it does not throw away cached states.
fn chain_key(name: &str) -> AnyResult<u32> {
    let mut all = code_key().to_owned();
    let mut seen: Vec<String> = Vec::new();
    let mut next = Some(name.to_owned());
    while let Some(n) = next {
        if seen.contains(&n) || seen.len() == MAX_CHAIN {
            return Err(format!(
                "fixture chain from `{name}` is cyclic or deeper than {MAX_CHAIN}"
            )
            .into());
        }
        let (_, mut doc) = read(&n)?;
        doc.as_table_mut().remove("end");
        all.push_str(&doc.to_string());
        next = doc
            .get("fixture")
            .and_then(|i| i.as_str())
            .map(str::to_owned);
        seen.push(n);
    }
    Ok(crc32(all.as_bytes()))
}

/// Holds the fixture's lock file until dropped, so that two gc-cli processes
/// (fullcheck runs two) do not both build it. It is taken in the same child
/// before parent order as [`build_lock`]. Without file locks the work is only
/// done twice, so a failure is ignored.
fn lock_out_other_processes(dir: &Path, name: &str) -> Option<File> {
    let file = File::create(dir.join(format!("{name}.lock"))).ok()?;
    file.lock().ok()?;
    Some(file)
}

/// Whether `path` is a cached state of fixture `name`: `NAME-KEY.gcs`.
fn is_state_of(path: &Path, name: &str) -> bool {
    path.extension().is_some_and(|e| e == "gcs")
        && path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.rsplit_once('-'))
            .is_some_and(|(n, _)| n == name)
}

/// Deletes all but the newest [`KEPT_STATES`] states of fixture `name`.
fn drop_old_states(dir: &Path, name: &str) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut states: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            let written = e.metadata().and_then(|m| m.modified()).ok()?;
            is_state_of(&e.path(), name).then(|| (written, e.path()))
        })
        .collect();
    states.sort();
    states.reverse();
    for (_, old) in states.iter().skip(KEPT_STATES) {
        let _ = fs::remove_file(old);
    }
}

/// Runs the fixture's script and returns its end state.
fn build(
    roms: &Option<PathBuf>,
    name: &str,
    setup: &mut Setup,
    pokes: &[Poke],
    frames: u64,
) -> AnyResult<Vec<u8>> {
    let (mut sys, start) =
        start_system_with_carts(roms, [setup.cart.clone(), setup.cart2.clone()], &setup.state)?;
    let mut typing = ScriptedTyping::new(&sys, std::mem::take(&mut setup.typing))?;
    while sys.frame() - start < frames {
        let frame = sys.frame() - start;
        for poke in pokes.iter().filter(|p| p.frame == frame) {
            sys.poke(poke.addr, poke.value);
        }
        apply_input(&mut sys, start, &setup.press, &setup.tap);
        typing.apply(&mut sys, start);
        let reason = sys.run_frame();
        if reason != StopReason::Done {
            return Err(format!(
                "fixture `{name}` stopped at frame {}: {reason:?}",
                sys.frame() - start
            )
            .into());
        }
    }
    // Text the typist could not enter leaves the cart on the wrong
    // screen: refuse to cache that state, as a scenario would fail.
    if !typing.notices.is_empty() {
        return Err(format!("fixture `{name}`: typing {}", typing.notices.join("; ")).into());
    }
    Ok(sys.save_state())
}

/// Resolves fixture `name` to the cart and start options that restore its
/// cached end state, building the state first if needed.
pub fn prepare(roms: &Option<PathBuf>, name: &str) -> AnyResult<Setup> {
    let key = chain_key(name)?;
    let (_, doc) = read(name)?;
    let top = doc.as_table();
    let frames = uint(top, "frames")?
        .filter(|&f| f > 0)
        .ok_or_else(|| format!("fixture `{name}` needs `frames` >= 1"))?;
    let mut setup = parse_setup(roms, top, &workspace_root().join("tests/fixtures"))?;
    let pokes = strings(top, "poke")?
        .iter()
        .map(|s| parse_poke(s))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("fixture `{name}`: {e}"))?;
    if let Some(late) = pokes.iter().find(|p| p.frame >= frames) {
        return Err(format!(
            "fixture `{name}`: poke at frame {} never runs (frames = {frames})",
            late.frame
        )
        .into());
    }

    let dir = workspace_root().join("target/fixtures");
    let cache = dir.join(format!("{name}-{key:08X}.gcs"));
    let lock = build_lock(name);
    let _building = lock.lock().unwrap_or_else(|e| e.into_inner());
    if !cache.exists() {
        fs::create_dir_all(&dir)?;
        let _process = lock_out_other_processes(&dir, name);
        // Another process may have built it while this one waited.
        if !cache.exists() {
            let state = build(roms, name, &mut setup, &pokes, frames)?;
            savestate::write_file(&cache, &state).map_err(|e| format!("{}: {e}", cache.display()))?;
            drop_old_states(&dir, name);
            note!("built fixture {name} ({frames} frames)");
        }
    }

    // Restoring needs the machine configuration (cart, patches, cheats...) of
    // the chain's root; the parents' progress is already baked into our state.
    // Cheats are not saved in states, so this fixture's own stay on as well.
    let mut base = match setup.state.fixture.take() {
        Some(parent) => {
            let mut base = prepare(roms, &parent)?;
            base.state.cheats.extend(setup.state.cheats);
            base
        }
        None => setup,
    };
    base.state.load_state = Some(cache);
    base.press.clear();
    base.tap.clear();
    base.typing.clear();
    Ok(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pokes_and_rejects_bad_ones() {
        assert_eq!(
            parse_poke("3200:00C8=0A"),
            Ok(Poke { frame: 3200, addr: 0xC8, value: 0x0A })
        );
        for bad in ["", "3200", "3200:00C8", ":00C8=0A", "x:00C8=0A", "1:10000=0", "1:C8=100", "1:C8=", "-1:C8=1"] {
            assert!(parse_poke(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_the_oldest_states_of_the_same_fixture_are_dropped() {
        let dir = std::env::temp_dir().join(format!("gc-cli-fixtures-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, age: u64| {
            let file = File::create(dir.join(name)).unwrap();
            file.set_modified(SystemTime::now() - std::time::Duration::from_secs(age)).unwrap();
        };
        for age in 0..KEPT_STATES as u64 + 2 {
            write(&format!("mkt-{age:08X}.gcs"), age * 60);
        }
        // Another fixture whose name starts the same, and a lock file.
        write("mkt-pit-00000001.gcs", 9999);
        write("mkt-pit.lock", 9999);
        drop_old_states(&dir, "mkt");
        for age in 0..KEPT_STATES as u64 + 2 {
            let kept = dir.join(format!("mkt-{age:08X}.gcs")).exists();
            assert_eq!(kept, age < KEPT_STATES as u64, "{age}");
        }
        assert!(dir.join("mkt-pit-00000001.gcs").exists());
        assert!(dir.join("mkt-pit.lock").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_second_holder_of_a_fixture_lock_waits() {
        let dir = std::env::temp_dir().join(format!("gc-cli-lock-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let held = lock_out_other_processes(&dir, "mkt").expect("file locks work here");
        let other = File::create(dir.join("mkt.lock")).unwrap();
        assert!(other.try_lock().is_err());
        drop(held);
        assert!(other.try_lock().is_ok());
        drop(other);
        fs::remove_dir_all(&dir).unwrap();
    }
}
