//! Save-state fixtures: named boot scripts in `tests/fixtures/*.toml` whose
//! end state is generated on first use and cached in `target/fixtures/`.
//!
//! States are never committed (they are RAM/VRAM dumps of copyrighted games).
//! The cache key covers the fixture chain's text and the running gc-cli binary,
//! so any rebuild regenerates them and a stale state cannot hide a regression.

use std::fs;
use std::path::PathBuf;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gc_core::StopReason;
use gc_core::crc32::crc32;
use gc_core::savestate;
use toml_edit::DocumentMut;

use crate::args::AnyResult;
use crate::cmd::check::{Setup, parse_setup, reject_unknown, strings, uint, workspace_root};
use crate::harness::{ScriptedTyping, apply_input, start_system_with_carts};

const KEYS: &[&str] = &[
    "description",
    "fixture",
    "cart",
    "cart2",
    "load_state",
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

fn exe_crc() -> u32 {
    static CRC: OnceLock<u32> = OnceLock::new();
    *CRC.get_or_init(|| {
        std::env::current_exe()
            .and_then(fs::read)
            .map_or(0, |b| crc32(&b))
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
    let mut all = format!("{:08X}", exe_crc());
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
        let (mut sys, start) = start_system_with_carts(roms, [setup.cart.clone(), setup.cart2.clone()], &setup.state)?;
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
        fs::create_dir_all(&dir)?;
        // Drop states cached for older builds or edits of this fixture. The
        // current key's file is kept: another process (a background agent's
        // copy of gc-cli, say) may have just written it and be reading it.
        for old in fs::read_dir(&dir)?.filter_map(|e| e.ok().map(|e| e.path())) {
            let stem = old.file_stem().unwrap_or_default().to_string_lossy();
            if old != cache && stem.rsplit_once('-').is_some_and(|(n, _)| n == name) {
                let _ = fs::remove_file(&old);
            }
        }
        savestate::write_file(&cache, &sys.save_state())
            .map_err(|e| format!("{}: {e}", cache.display()))?;
        note!("built fixture {name} ({frames} frames)");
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
}
