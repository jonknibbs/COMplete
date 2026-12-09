//! Inspection commands: bios, info, patches, cheats, scan and state.

use std::path::{Path, PathBuf};

use gc_core::{Bios, Cart, System, patches, savestate};
use gc_enhance::compat;

use crate::args::AnyResult;
use crate::harness::{load_bios, rom_dir};

pub fn bios(roms: &Option<PathBuf>) -> AnyResult<()> {
    let info = load_bios(roms)?.info();
    let tag = |ok: bool| if ok { "known good" } else { "UNKNOWN" };
    println!(
        "internal ROM CRC32 {:08X} ({})",
        info.internal_crc,
        tag(info.internal_known())
    );
    println!(
        "kernel ROM   CRC32 {:08X} ({})",
        info.kernel_crc,
        tag(info.kernel_known())
    );
    Ok(())
}

pub fn info(cart: &Path) -> AnyResult<()> {
    let c = Cart::load(cart)?;
    println!("file      {}", cart.display());
    println!("size      {} bytes (0x{:X})", c.file_size, c.file_size);
    println!("crc32     {:08X}", c.file_crc);
    match &c.header {
        Some(h) => {
            println!("header at 0x{:05X}", h.offset);
            println!("title     {}", h.title);
            println!("game id   {:04X}", h.game_id);
            println!(
                "entry     bank {:02X} addr {:04X} (tentative)",
                h.entry_bank(),
                h.entry_addr()
            );
            let (b, x, y) = h.icon();
            println!("icon      bank {b:02X} x {x:02X} y {y:02X} (tentative)");
            let hex: Vec<String> = h.raw.iter().map(|b| format!("{b:02X}")).collect();
            println!("raw       {}", hex.join(" "));
        }
        None => println!("header    not found"),
    }
    for p in gc_enhance::patches::available(&c) {
        println!("patch     {}{}", p.id, patch_tags(p));
    }
    match compat::for_cart(&c) {
        Some(e) => {
            println!("compat    {} (pacing: {})", e.title, e.pacing.label());
            if let Some(percent) = e.overclock {
                println!("speed     {percent}% recommended");
            }
            for note in e.notes {
                println!("note      {note}");
            }
        }
        None => println!("compat    not in the database"),
    }
    Ok(())
}

pub fn patches(cart: Option<&Path>, set: &gc_enhance::patches::PatchSet) -> AnyResult<()> {
    let list: Vec<&patches::Patch> = match cart {
        Some(path) => set
            .available(&Cart::load(path).map_err(|e| format!("{}: {e}", path.display()))?)
            .collect(),
        None => set.all(),
    };
    if list.is_empty() {
        println!("no patches");
    }
    for p in list {
        println!("{}{}", p.id, patch_tags(p));
        println!(
            "  {} - {} (CRC32 {:08X}, {} KiB)",
            p.game,
            p.name,
            p.cart_crc,
            p.cart_size / 1024
        );
        println!("  {}", p.description);
    }
    Ok(())
}

pub fn cheats(cart: Option<&Path>) -> AnyResult<()> {
    let mut list = gc_host::cheats::builtin();
    if let Some(path) = cart {
        let c = Cart::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
        list.retain(|ch| ch.cart_crc == c.original_crc && ch.cart_size == c.file_size);
    }
    if list.is_empty() {
        println!("no cheats");
    }
    for ch in list {
        println!("{}", ch.id);
        println!(
            "  {} (CRC32 {:08X}, {} KiB): freeze {:04X} at {}",
            ch.name,
            ch.cart_crc,
            ch.cart_size / 1024,
            ch.address,
            gc_host::cheats::value_text(&ch.bytes)
        );
    }
    Ok(())
}

pub fn scan(roms: &Option<PathBuf>, dir: Option<PathBuf>) -> AnyResult<()> {
    let dir = match dir {
        Some(d) => d,
        None => rom_dir(roms)?.to_owned(),
    };
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("tgc") || e.eq_ignore_ascii_case("bin"))
        })
        .collect();
    paths.sort();
    println!(
        "{:<10} {:>8} {:<10} {:<6} file",
        "title", "size", "crc32", "id"
    );
    for p in paths {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        // Files of non-cart sizes (BIOS images etc.) are skipped.
        if let Ok(c) = Cart::load(&p) {
            let id = c
                .header
                .as_ref()
                .map_or("-".to_owned(), |h| format!("{:04X}", h.game_id));
            println!(
                "{:<10} {:>7}K {:08X}   {:<6} {name}",
                c.title(),
                c.file_size / 1024,
                c.file_crc,
                id
            );
        }
    }
    Ok(())
}

pub fn state(roms: &Option<PathBuf>, file: &Path) -> AnyResult<()> {
    let data = savestate::read_file(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let info = savestate::inspect(&data).map_err(|e| format!("{}: {e}", file.display()))?;
    let m = &info.machine;
    println!("file      {}", file.display());
    println!("version   {}", info.version);
    println!("internal  CRC32 {:08X}", m.internal_crc);
    println!("kernel    CRC32 {:08X}", m.kernel_crc);
    for (slot, cart) in m.carts.iter().enumerate() {
        match cart {
            Some(c) => println!("slot {slot}    {c}"),
            None => println!("slot {slot}    empty"),
        }
    }
    println!(
        "frame     {}  cycles {}  pc {:04X}{}",
        info.frame,
        info.cycles,
        info.pc,
        if info.halted { "  (halted)" } else { "" }
    );
    if let Some(dir) = roms {
        let bios = Bios::find_in_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        let sys = System::with_registry(bios, gc_enhance::REGISTRY);
        let ours = sys.machine_id();
        let ok = ours.internal_crc == m.internal_crc && ours.kernel_crc == m.kernel_crc;
        println!(
            "bios      {}",
            if ok {
                "matches ROM directory"
            } else {
                "DOES NOT match ROM directory"
            }
        );
    }
    Ok(())
}

pub fn patch_tags(p: &patches::Patch) -> String {
    let mut tags = vec![if p.changes_rom() {
        "rom edit"
    } else if p.runtime {
        "emulator runtime"
    } else {
        "display only"
    }];
    tags.push(if p.default_enabled {
        "default on"
    } else {
        "default off"
    });
    if p.experimental {
        tags.push("experimental");
    }
    if !gc_enhance::patches::is_builtin(p) {
        tags.push("from file");
    }
    format!(" [{}]", tags.join(", "))
}
