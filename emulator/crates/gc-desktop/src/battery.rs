//! The console's battery-backed RAM, kept between sessions in a file.
//!
//! The Game.com keeps its 8 KiB of extended RAM while switched off; the BIOS
//! stores the high-score table, phone book and calendar there. The desktop
//! app turns on `System::set_battery_ram`, loads the RAM at startup and saves
//! it on power-cycles, every few seconds while it changes, and at exit.

use gc_core::System;
use gc_core::bus::EXT_RAM_SIZE;
use std::path::PathBuf;

pub(crate) const FILE_NAME: &str = "battery-ram.bin";

/// Frames between checks for changed RAM to save (about 10 seconds).
pub(crate) const SAVE_EVERY_FRAMES: u64 = 600;

pub(crate) type ExtRam = Box<[u8; EXT_RAM_SIZE]>;

pub(crate) struct BatteryRam {
    pub(crate) path: Result<PathBuf, String>,
    /// What the file holds, to skip writes when nothing changed.
    saved: Option<ExtRam>,
    pub(crate) error: Option<String>,
}

impl BatteryRam {
    pub(crate) fn new(path: Result<PathBuf, String>) -> Self {
        Self {
            path,
            saved: None,
            error: None,
        }
    }

    /// The RAM saved by an earlier session, if there is a valid file.
    pub(crate) fn load(&mut self) -> Option<ExtRam> {
        let path = self.path.as_ref().ok()?;
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => {
                self.error = Some(format!("Could not read {}: {error}", path.display()));
                return None;
            }
        };
        match <[u8; EXT_RAM_SIZE]>::try_from(bytes.as_slice()) {
            Ok(ram) => {
                let ram = Box::new(ram);
                self.saved = Some(Box::new(*ram));
                Some(ram)
            }
            Err(_) => {
                self.error = Some(format!(
                    "Ignored {}: {} bytes instead of {EXT_RAM_SIZE}",
                    path.display(),
                    bytes.len()
                ));
                None
            }
        }
    }

    /// Writes the machine's RAM if it differs from the file.
    pub(crate) fn save(&mut self, system: &System) {
        let Ok(path) = &self.path else {
            return;
        };
        let ram = system.bus().ext_ram();
        if self.saved.as_deref() == Some(ram) {
            return;
        }
        // Write a temporary file and rename it, so a crash mid-write cannot
        // leave a truncated file behind.
        let temporary = path.with_extension("bin.tmp");
        let result = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&temporary, &ram[..]))
            .and_then(|()| std::fs::rename(&temporary, path));
        match result {
            Ok(()) => {
                self.saved = Some(Box::new(*ram));
                self.error = None;
            }
            Err(error) => {
                self.error = Some(format!("Could not save {}: {error}", path.display()));
            }
        }
    }
}
