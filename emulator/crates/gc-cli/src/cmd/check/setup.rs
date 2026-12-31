//! Reads how a scenario or fixture starts from its TOML table.
//!
//! Part of what a fixture's end state depends on: `source_hash.rs` puts this file
//! into the fixture cache key, so keep unrelated code out of it.

use std::path::{Path, PathBuf};

use toml_edit::{Item, Table};

use crate::args::{
    AnyResult, PatchArgs, Press, StateArgs, Tap, TypeText, parse_overclock, parse_press, parse_tap,
    parse_type,
};
use crate::harness::rom_dir;

/// Keys that configure the machine itself; a fixture supplies these.
/// `cheats` is not one: cheats are not saved in states, so a scenario can
/// add some to the fixture's.
const MACHINE_KEYS: &[&str] = &[
    "cart",
    "cart2",
    "load_state",
    "patches",
    "no_patches",
    "patch_defs",
    "overclock",
    "dma_timing",
    "mame_irq",
    "direct_launch",
    "blit_irq_loss",
];

pub(crate) fn strings(t: &Table, key: &str) -> AnyResult<Vec<String>> {
    let Some(item) = t.get(key) else {
        return Ok(Vec::new());
    };
    let arr = item
        .as_array()
        .ok_or_else(|| format!("`{key}` must be an array of strings"))?;
    arr.iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("`{key}` must be an array of strings").into())
        })
        .collect()
}

pub(crate) fn flag(t: &Table, key: &str) -> AnyResult<bool> {
    match t.get(key) {
        None => Ok(false),
        Some(i) => i
            .as_bool()
            .ok_or_else(|| format!("`{key}` must be true or false").into()),
    }
}

pub(crate) fn uint(t: &Table, key: &str) -> AnyResult<Option<u64>> {
    match t.get(key) {
        None => Ok(None),
        Some(i) => match i.as_integer() {
            Some(n) if n >= 0 => Ok(Some(n as u64)),
            _ => Err(format!("`{key}` must be a non-negative integer").into()),
        },
    }
}

pub(crate) fn reject_unknown(t: &Table, allowed: &[&str], what: &str) -> AnyResult<()> {
    for (k, _) in t.iter() {
        if !allowed.contains(&k) {
            return Err(
                format!("unknown {what} key `{k}` (allowed: {})", allowed.join(", ")).into(),
            );
        }
    }
    Ok(())
}

/// How a scenario or fixture starts: machine configuration plus scripted input.
pub(crate) struct Setup {
    pub cart: Option<PathBuf>,
    pub cart2: Option<PathBuf>,
    pub state: StateArgs,
    pub press: Vec<Press>,
    pub tap: Vec<Tap>,
    pub typing: Vec<TypeText>,
}

pub(crate) fn parse_setup(roms: &Option<PathBuf>, top: &Table, base: &Path) -> AnyResult<Setup> {
    let press = strings(top, "press")?
        .iter()
        .map(|s| parse_press(s))
        .collect::<Result<Vec<_>, _>>()?;
    let tap = strings(top, "tap")?
        .iter()
        .map(|s| parse_tap(s))
        .collect::<Result<Vec<_>, _>>()?;
    let typing = strings(top, "type")?
        .iter()
        .map(|s| parse_type(s))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(item) = top.get("fixture") {
        let name = item.as_str().ok_or("`fixture` must be a string")?;
        if let Some(k) = MACHINE_KEYS.iter().find(|k| top.contains_key(k)) {
            return Err(format!("`{k}` comes from fixture `{name}`; remove one of them").into());
        }
        let mut state = StateArgs::plain();
        state.fixture = Some(name.to_owned());
        state.cheats = strings(top, "cheats")?;
        return Ok(Setup {
            cart: None,
            cart2: None,
            state,
            press,
            tap,
            typing,
        });
    }
    let rom = |key: &str| -> AnyResult<Option<PathBuf>> {
        top.get(key)
            .map(|i| {
                i.as_str()
                    .ok_or_else(|| format!("`{key}` must be a string").into())
                    .and_then(|c| crate::roms::resolve(rom_dir(roms)?, c))
            })
            .transpose()
    };
    let cart = rom("cart")?;
    let cart2 = rom("cart2")?;
    let state = StateArgs {
        load_state: top
            .get("load_state")
            .and_then(Item::as_str)
            .map(|s| base.join(s)),
        save_state: None,
        patches: PatchArgs {
            enable: strings(top, "patches")?,
            disable: strings(top, "no_patches")?,
            files: Vec::new(),
            defs: strings(top, "patch_defs")?
                .into_iter()
                .map(|f| base.join(f))
                .collect(),
        },
        cheats: strings(top, "cheats")?,
        cheats_file: None,
        overclock: parse_overclock(top.get("overclock").and_then(Item::as_str).unwrap_or("1"))?,
        dma_timing: flag(top, "dma_timing")?,
        mame_irq: flag(top, "mame_irq")?,
        direct_launch: flag(top, "direct_launch")?,
        blit_irq_loss: flag(top, "blit_irq_loss")?,
        fixture: None,
    };
    Ok(Setup {
        cart,
        cart2,
        state,
        press,
        tap,
        typing,
    })
}
