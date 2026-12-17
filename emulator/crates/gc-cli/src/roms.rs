//! The cartridge images in a ROM folder, and finding one by CRC-32.
//!
//! Scenarios and fixtures name their cartridge by the CRC-32 of its file, as
//! patches, cheats and colour packs do, so a renamed dump still runs and two
//! dumps of one game cannot be confused.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use gc_core::Cart;

use crate::args::AnyResult;

/// One file in a ROM folder that loads as a cartridge.
pub struct RomCart {
    pub path: PathBuf,
    /// CRC-32 of the file, as [`Cart::file_crc`] gives it.
    pub crc: u32,
    pub size: usize,
    pub title: String,
    /// Game id from the cartridge header (BIOS dumps have none).
    pub game_id: Option<u16>,
}

/// The `.tgc` and `.bin` files in `dir` that load as cartridges, sorted by
/// path. Each folder is read once per run, however many scenarios ask.
pub fn carts(dir: &Path) -> AnyResult<Arc<[RomCart]>> {
    static SCANS: OnceLock<Mutex<HashMap<PathBuf, Arc<[RomCart]>>>> = OnceLock::new();
    // Held while scanning, so parallel `check` jobs scan a folder once.
    let mut scans = SCANS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(list) = scans.get(dir) {
        return Ok(list.clone());
    }
    let list: Arc<[RomCart]> = scan(dir)?.into();
    scans.insert(dir.to_owned(), list.clone());
    Ok(list)
}

fn scan(dir: &Path) -> AnyResult<Vec<RomCart>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("tgc") || e.eq_ignore_ascii_case("bin"))
        })
        .collect();
    paths.sort();
    Ok(paths
        .into_iter()
        .filter_map(|path| {
            let cart = Cart::load(&path).ok()?;
            Some(RomCart {
                crc: cart.file_crc,
                size: cart.file_size,
                title: cart.title().to_owned(),
                game_id: cart.header.as_ref().map(|h| h.game_id),
                path,
            })
        })
        .collect())
}

/// The CRC-32 that `spec` names, when it is eight hex digits.
fn crc_of(spec: &str) -> Option<u32> {
    (spec.len() == 8 && spec.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(spec, 16).ok())
        .flatten()
}

/// The cartridge a scenario or fixture names: eight hex digits are the
/// CRC-32 of a file in `dir`; anything else is a path relative to `dir` (the
/// demo cart, whose CRC changes with each studio release).
pub fn resolve(dir: &Path, spec: &str) -> AnyResult<PathBuf> {
    let Some(crc) = crc_of(spec) else {
        return Ok(dir.join(spec));
    };
    carts(dir)?
        .iter()
        .find(|cart| cart.crc == crc)
        .map(|cart| cart.path.clone())
        .ok_or_else(|| format!("no cartridge with CRC32 {crc:08X} in {}", dir.display()).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_cart_by_crc_whatever_its_name() {
        let dir = std::env::temp_dir().join(format!("gc-cli-roms-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let image = vec![0xA6; 0x8000];
        let crc = Cart::from_bytes(&image).unwrap().file_crc;
        fs::write(dir.join("renamed dump.tgc"), &image).unwrap();
        fs::write(dir.join("truncated.tgc"), &image[..100]).unwrap();
        fs::write(dir.join("notes.txt"), &image).unwrap();

        let found = resolve(&dir, &format!("{crc:08x}")).unwrap();
        assert_eq!(found, dir.join("renamed dump.tgc"));
        assert_eq!(carts(&dir).unwrap().len(), 1, "unloadable and other files are skipped");
        let missing = resolve(&dir, &format!("{:08X}", crc ^ 1)).unwrap_err();
        assert!(missing.to_string().contains("no cartridge with CRC32"));
        // Not eight hex digits: a file name, as before.
        assert_eq!(resolve(&dir, "carts/demo.tgc").unwrap(), dir.join("carts/demo.tgc"));
        assert_eq!(resolve(&dir, "DEADBEEF.tgc").unwrap(), dir.join("DEADBEEF.tgc"));

        fs::remove_dir_all(&dir).unwrap();
    }
}
