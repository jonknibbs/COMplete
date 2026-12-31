//! Builds a configured `System` for a subcommand and drives scripted input.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::{Bios, Cart, System, savestate};

use crate::args::{AnyResult, Press, StateArgs, Tap};
use crate::fixture;

/// The ROM folder, which must exist: a stale `GC_ROM_DIR` is named once here
/// rather than failing each file looked for in it.
pub fn rom_dir(cli_dir: &Option<PathBuf>) -> AnyResult<&Path> {
    let dir = cli_dir
        .as_deref()
        .ok_or("no ROM directory: pass --roms <dir> or set GC_ROM_DIR")?;
    if !dir.is_dir() {
        return Err(format!(
            "the ROM folder {} does not exist; correct --roms or GC_ROM_DIR",
            dir.display()
        )
        .into());
    }
    Ok(dir)
}

pub fn load_bios(dir: &Option<PathBuf>) -> AnyResult<Bios> {
    Ok(Bios::find_in_dir(rom_dir(dir)?)?)
}

/// Builds the machine and restores `--load-state` if given. Returns the
/// frame the run starts at; scripted frame numbers are relative to it.
pub fn start_system(
    dir: &Option<PathBuf>,
    cart: &Option<PathBuf>,
    state: &StateArgs,
) -> AnyResult<(System, u64)> {
    start_system_with_carts(dir, [cart.clone(), None], state)
}

/// Loads the cartridge at `path`, with the soft-patch `files` applied in turn.
fn load_cart(path: &Path, files: &[PathBuf]) -> AnyResult<Cart> {
    if files.is_empty() {
        return Ok(Cart::load(path).map_err(|e| format!("{}: {e}", path.display()))?);
    }
    let mut data = Cart::load(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .file_bytes()
        .to_vec();
    for file in files {
        data = gc_host::softpatch::apply_file(file, &data)?;
        note!("patch file {} applied to {}", file.display(), path.display());
    }
    Ok(Cart::from_bytes(&data).map_err(|e| format!("{} (patched): {e}", path.display()))?)
}

/// Notes a CPU speed other than stock, and the compatibility warnings for
/// the inserted cartridges at that speed.
fn note_overclock(sys: &System) {
    if sys.patch_overclock().is_some() {
        note!(
            "CPU overclock {}% (set by an enabled patch)",
            sys.overclock()
        );
    } else if sys.overclock() != gc_core::system::OVERCLOCK_STOCK {
        note!("CPU overclock {}%", sys.overclock());
        for cart in sys.bus().carts().iter().flatten() {
            if let Some(warning) = gc_enhance::compat::for_cart(cart).and_then(|e| e.overclock_warning(sys.overclock())) {
                note!("warning: {warning}");
            }
        }
    }
}

/// Turns on the cheats named in `ids` (built-in, or defined in `file`), each
/// for an inserted cartridge. An id named twice (by a fixture and the
/// command line, say) is turned on once.
fn install_cheats(sys: &mut System, ids: &[String], file: Option<&Path>) -> AnyResult<()> {
    let mut unique: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        if !unique.contains(id) {
            unique.push(id.clone());
        }
    }
    let cheats = match file {
        Some(path) => gc_host::cheats::resolve_in(&gc_host::cheats::load_file_with_builtin(path, false)?, &unique)?,
        None => gc_host::cheats::resolve(&unique)?,
    };
    for cheat in &cheats {
        if !sys
            .bus()
            .carts()
            .iter()
            .flatten()
            .any(|cart| cart.original_crc == cheat.cart_crc && cart.file_size == cheat.cart_size)
        {
            return Err(format!(
                "cheat '{}' is for CRC32 {:08X}, which is not inserted",
                cheat.id, cheat.cart_crc
            )
            .into());
        }
        note!(
            "cheat {} enabled (freeze {:04X} at {})",
            cheat.id,
            cheat.address,
            gc_host::cheats::value_text(&cheat.bytes)
        );
    }
    sys.set_cheats(cheats)?;
    Ok(())
}

pub fn start_system_with_carts(
    dir: &Option<PathBuf>,
    carts: [Option<PathBuf>; 2],
    state: &StateArgs,
) -> AnyResult<(System, u64)> {
    if state.direct_launch && (state.fixture.is_some() || state.load_state.is_some()) {
        return Err("a direct launch starts from power-on: not with a fixture or a loaded state".into());
    }
    if let Some(name) = &state.fixture {
        if carts.iter().any(Option::is_some)
            || !state.patches.enable.is_empty()
            || !state.patches.disable.is_empty()
            || !state.patches.files.is_empty()
            || !state.patches.defs.is_empty()
        {
            return Err(format!(
                "--fixture {name} supplies the cart and patches; drop the other options"
            )
            .into());
        }
        let setup = fixture::prepare(dir, name)?;
        let mut fixed = setup.state;
        fixed.save_state = state.save_state.clone();
        // Cheats are not part of a save state, so more can be turned on for
        // the run from the fixture's end.
        fixed.cheats.extend(state.cheats.iter().cloned());
        fixed.cheats_file = state.cheats_file.clone();
        // Timing options apply on top of the fixture, so before/after profiles
        // of a core change can use one.
        if state.overclock != gc_core::system::OVERCLOCK_STOCK {
            fixed.overclock = state.overclock;
        }
        fixed.dma_timing |= state.dma_timing;
        fixed.mame_irq |= state.mame_irq;
        fixed.blit_irq_loss |= state.blit_irq_loss;
        return start_system_with_carts(dir, [setup.cart, setup.cart2], &fixed);
    }
    let mut sys = System::with_registry(load_bios(dir)?, gc_enhance::REGISTRY);
    sys.set_overclock(state.overclock);
    if state.dma_timing {
        sys.set_dma_timing(true);
        note!("DMA timing on");
    }
    if state.mame_irq {
        sys.set_irq_latch(false);
        note!("MAME interrupt handling");
    }
    if state.blit_irq_loss {
        sys.set_blit_irq_loss(true);
        note!("blit interrupt loss on");
    }
    let patch_set = state.patches.load_defs()?;
    let enable = patch_set.resolve(&state.patches.enable)?;
    let disable = patch_set.resolve(&state.patches.disable)?;
    let mut used = Vec::new();
    for (slot, path) in carts.iter().enumerate() {
        if let Some(path) = path {
            let patch_files: &[PathBuf] = if slot == 0 { &state.patches.files } else { &[] };
            let mut cart = load_cart(path, patch_files)?;
            let chosen: Vec<_> = patch_set.available(&cart)
                .filter(|p| {
                    (p.default_enabled || enable.iter().any(|e| e.id == p.id))
                        && !disable.iter().any(|d| d.id == p.id)
                })
                .collect();
            if !chosen.is_empty() {
                cart = cart
                    .with_patches(&chosen)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                for p in &chosen {
                    note!("patch {} enabled on {}", p.id, path.display());
                }
            }
            used.extend(patch_set.available(&cart).map(|p| p.id));
            sys.insert_cart(slot, cart);
        }
    }
    for p in enable.iter().chain(&disable) {
        if !used.contains(&p.id) {
            return Err(format!(
                "patch '{}' is for {} (CRC32 {:08X}), which is not inserted",
                p.id, p.game, p.cart_crc
            )
            .into());
        }
    }
    note_overclock(&sys);
    install_cheats(&mut sys, &state.cheats, state.cheats_file.as_deref())?;
    if state.direct_launch {
        // Never finished: the machine is cold-booted and its RAM not kept.
        gc_enhance::direct_launch::arm(&mut sys)
            .ok_or("a direct launch needs the original BIOS or the COMplete open BIOS")?;
        note!("direct cartridge launch armed");
    }
    if let Some(path) = &state.load_state {
        let data = savestate::read_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        sys.load_state(&data)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        note!(
            "loaded state {} (frame {}, pc {:04X})",
            path.file_name().unwrap_or_default().to_string_lossy(),
            sys.frame(),
            sys.cpu().pc
        );
    }
    let start = sys.frame();
    Ok((sys, start))
}

pub fn finish_state(sys: &System, state: &StateArgs) -> AnyResult<()> {
    if let Some(path) = &state.save_state {
        savestate::write_file(path, &sys.save_state())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!("saved state {} (frame {})", path.display(), sys.frame());
    }
    Ok(())
}

/// Sets the pad and stylus from the script; frame numbers are relative to `start`.
pub fn apply_input(sys: &mut System, start: u64, press: &[Press], taps: &[Tap]) {
    let f = sys.frame() - start;
    sys.input_mut().buttons = press
        .iter()
        .filter(|p| p.held(f))
        .fold(0, |acc, p| acc | p.buttons);
    sys.input_mut().stylus = taps
        .iter()
        .rev()
        .find(|tap| f >= tap.frame && f - tap.frame < tap.frames)
        .map(|tap| {
            let col = tap.x * gc_core::bus::GRID_COLUMNS as u32 / SCREEN_WIDTH as u32;
            let row = tap.y * gc_core::bus::GRID_ROWS as u32 / SCREEN_HEIGHT as u32;
            (col as u8, row as u8)
        });
}

/// Scripted typing on the inserted cart's on-screen keyboard.
pub struct ScriptedTyping {
    typist: Option<gc_host::typing::Typist>,
    texts: Vec<crate::args::TypeText>,
    /// Notices about text that could not be typed, as `@FRAME message`.
    pub notices: Vec<String>,
}

impl ScriptedTyping {
    pub fn new(sys: &System, texts: Vec<crate::args::TypeText>) -> AnyResult<Self> {
        let typist = if texts.is_empty() {
            None
        } else {
            // The BIOS apps' keyboards too, whoever owns the screen at the
            // start: a scripted run may type in the BIOS before or after a cart.
            let mut profiles = gc_host::typing::profiles_on(sys);
            for bios in gc_host::typing::bios_profiles() {
                if !profiles.iter().any(|p| std::ptr::eq(*p, bios)) {
                    profiles.push(bios);
                }
            }
            if profiles.is_empty() {
                return Err("typing needs a cart or BIOS app with an on-screen keyboard profile".into());
            }
            Some(gc_host::typing::Typist::with_profiles(profiles))
        };
        Ok(Self {
            typist,
            texts,
            notices: Vec::new(),
        })
    }

    /// Queues text due at this frame (relative to `start`) and presses the
    /// next key. Call after [`apply_input`].
    pub fn apply(&mut self, sys: &mut System, start: u64) {
        let Some(typist) = &mut self.typist else {
            return;
        };
        let f = sys.frame() - start;
        for t in self.texts.iter().filter(|t| t.frame == f) {
            typist.push_str(&t.text);
        }
        gc_host::typing::step(sys, typist);
        for n in typist.take_notices() {
            note!("typing @{f}: {n}");
            self.notices.push(format!("@{f} {n}"));
        }
    }
}

/// Queues the link-port host's scripted bytes due at this frame (relative to
/// `start`), to arrive at the console during the frame.
pub fn apply_link(sys: &mut System, start: u64, sends: &[crate::args::LinkSend]) {
    let f = sys.frame() - start;
    for send in sends.iter().filter(|s| s.frame == f) {
        sys.link_mut().send_to_console(&send.bytes);
    }
}

/// A Hayes modem on the link port with the mock online service behind it,
/// for the Game.com Internet cartridge. It keeps every byte the console sent,
/// since it takes them from the UART.
pub struct ModemHost {
    peer: gc_host::link::ModemPeer,
    port: gc_host::link::LinkPort,
}

impl ModemHost {
    /// A recording modem, plugged into `sys`'s link port.
    pub fn plugged_into(sys: &mut System) -> Self {
        let peer = gc_host::link::ModemPeer::recording();
        gc_host::link::LinkPort::plug(sys, &peer);
        ModemHost {
            peer,
            port: Default::default(),
        }
    }

    /// Exchanges bytes after an emulated frame (unplugging the modem first
    /// if the machine went back in time).
    pub fn frame_completed(&mut self, sys: &mut System) {
        self.port.frame_completed(sys, &mut self.peer);
    }

    /// Every byte the console sent.
    pub fn sent(&self) -> &[u8] {
        self.peer.sent.as_deref().unwrap_or_default()
    }

    /// The modem's commands and result codes, one per line.
    pub fn summary(&self) -> String {
        use gc_host::link::modem::LogEntry;
        self.peer
            .modem
            .log()
            .filter_map(|entry| match entry {
                LogEntry::Command(c) => Some(format!("modem: > {c}")),
                LogEntry::Result(r) => Some(format!("modem: < {r}")),
                _ => None,
            })
            .chain(std::iter::once(format!(
                "modem: {}",
                self.peer.modem.line().describe()
            )))
            .collect::<Vec<_>>()
            .join("
")
    }
}

pub fn is_png(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

pub fn write_ppm(path: &Path, sys: &System, bios_colour: bool) -> io::Result<()> {
    let mut f = BufWriter::new(File::create(path)?);
    write!(f, "P6\n{SCREEN_WIDTH} {SCREEN_HEIGHT}\n255\n")?;
    let rgba = sys.framebuffer_rgba_with_bios_colour(bios_colour);
    let (pixels, remainder) = rgba.as_chunks::<4>();
    if !remainder.is_empty() {
        return Err(io::Error::other("RGBA framebuffer has an incomplete pixel"));
    }
    for pixel in pixels {
        f.write_all(&pixel[..3])?;
    }
    f.flush()
}

/// A blank machine with recognisable bytes in RAM, VRAM, ext RAM and cart 2.
#[cfg(test)]
pub fn test_system() -> System {
    let internal = vec![0; gc_core::bios::INTERNAL_SIZE];
    let kernel = vec![0; gc_core::bios::KERNEL_SIZE];
    let mut system = System::new(Bios::from_bytes(&internal, &kernel).unwrap());
    system.bus_mut().ram_mut()[0x30] = 0xA5;
    system.bus_mut().vram_mut()[0] = 0x5A;
    system.bus_mut().ext_ram_mut()[0] = 0xC3;
    system.insert_cart(1, Cart::from_bytes(&vec![0xA6; 0x8000]).unwrap());
    system
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::parse_press;

    #[test]
    fn applies_and_releases_stylus_taps_by_frame() {
        let internal = vec![0; gc_core::bios::INTERNAL_SIZE];
        let kernel = vec![0; gc_core::bios::KERNEL_SIZE];
        let mut system = System::new(Bios::from_bytes(&internal, &kernel).unwrap());
        let tap = Tap {
            frame: 0,
            x: 20,
            y: 30,
            frames: 1,
        };

        apply_input(&mut system, 0, &[], &[tap]);
        assert_eq!(system.bus().input().stylus, Some((1, 1)));
        system.test_set_frame(1);
        apply_input(&mut system, 0, &[], &[tap]);
        assert_eq!(system.bus().input().stylus, None);
    }

    #[test]
    fn scripted_frames_count_from_the_starting_frame() {
        let internal = vec![0; gc_core::bios::INTERNAL_SIZE];
        let kernel = vec![0; gc_core::bios::KERNEL_SIZE];
        let mut system = System::new(Bios::from_bytes(&internal, &kernel).unwrap());
        let press = parse_press("2:a:3").unwrap();
        system.test_set_frame(500);
        system.input_mut().buttons = 0xFFF;
        apply_input(&mut system, 500, &[press], &[]);
        assert_eq!(system.bus().input().buttons, 0, "restored input is replaced");
        system.test_set_frame(502);
        apply_input(&mut system, 500, &[press], &[]);
        assert_eq!(system.bus().input().buttons, press.buttons);
        system.test_set_frame(505);
        apply_input(&mut system, 500, &[press], &[]);
        assert_eq!(system.bus().input().buttons, 0);
    }
}
