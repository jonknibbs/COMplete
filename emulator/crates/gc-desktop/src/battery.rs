//! The console's battery-backed RAM, kept between sessions in a file.
//!
//! The Game.com keeps its 8 KiB of extended RAM while switched off; the BIOS
//! stores the high-score table, phone book and calendar there. The desktop
//! app turns on `System::set_battery_ram`, loads the RAM at startup and saves
//! it on power-cycles, every few seconds while it changes, and at exit.

use gc_core::System;
use gc_core::bus::EXT_RAM_SIZE;
use gc_core::file::ReadError;
use std::path::{Path, PathBuf};

pub(crate) const FILE_NAME: &str = "battery-ram.bin";

/// Folder beside [`FILE_NAME`] of the RAM that save states replaced, one dated
/// file each.
pub(crate) const COPIES_DIR: &str = "battery-ram-copies";

/// Copies kept, under 1 MB in all (see [`remove_old_copies`]).
const MAX_COPIES: usize = 100;

/// Frames between checks for changed RAM to save (about 10 seconds).
pub(crate) const SAVE_EVERY_FRAMES: u64 = 600;

pub(crate) type ExtRam = Box<[u8; EXT_RAM_SIZE]>;

pub(crate) struct BatteryRam {
    pub(crate) path: Result<PathBuf, String>,
    /// What the file holds, to skip writes when nothing changed.
    saved: Option<ExtRam>,
    /// Why the file was not used at startup.
    pub(crate) load_error: Option<String>,
    /// Why the last save failed, until one succeeds.
    pub(crate) save_error: Option<String>,
    /// The file exists but could not be read: never save over it.
    read_only: bool,
    /// RAM that save states replaced, until it is written to [`COPIES_DIR`].
    /// [`Self::save`] writes nothing over the file before that.
    replaced: Vec<ExtRam>,
    /// The RAM the last state loaded put in place: still in that state's
    /// file, so it needs no copy.
    from_state: Option<ExtRam>,
    /// The player has been told about [`COPIES_DIR`] this session.
    told: bool,
}

impl BatteryRam {
    pub(crate) fn new(path: Result<PathBuf, String>) -> Self {
        Self {
            path,
            saved: None,
            load_error: None,
            save_error: None,
            read_only: false,
            replaced: Vec::new(),
            from_state: None,
            told: false,
        }
    }

    /// The RAM saved by an earlier session, if there is a valid file.
    pub(crate) fn load(&mut self) -> Option<ExtRam> {
        let path = self.path.as_ref().ok()?;
        // One byte past the RAM size is enough to tell that a file is too long.
        let size = match gc_core::file::read_capped(path, EXT_RAM_SIZE as u64) {
            Ok(bytes) => match <[u8; EXT_RAM_SIZE]>::try_from(bytes.as_slice()) {
                Ok(ram) => {
                    let ram = Box::new(ram);
                    self.saved = Some(ram.clone());
                    return Some(ram);
                }
                Err(_) => bytes.len().to_string(),
            },
            Err(ReadError::TooLarge { .. }) => format!("more than {EXT_RAM_SIZE}"),
            Err(ReadError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(ReadError::Io(error)) => {
                // Possibly a passing lock (sync tool, antivirus): saving zeroed
                // RAM now would destroy the user's high scores and phone book.
                self.read_only = true;
                self.load_error = Some(format!(
                    "Could not read {}: {error}; battery RAM will not be saved this session",
                    path.display()
                ));
                return None;
            }
        };
        let bad = path.with_extension("bin.bad");
        let kept = match std::fs::rename(path, &bad) {
            Ok(()) => format!("kept as {}", bad.display()),
            Err(error) => {
                self.read_only = true;
                format!("could not move it aside ({error}), so it will not be saved over")
            }
        };
        self.load_error = Some(format!(
            "Ignored {}: {size} bytes instead of {EXT_RAM_SIZE}; {kept}",
            path.display()
        ));
        None
    }

    /// Writes the machine's RAM if it differs from the file. Returns the
    /// failure to tell the player about, once for each new reason.
    #[must_use]
    pub(crate) fn save(&mut self, system: &System) -> Option<String> {
        let result = self.write(system.bus().ext_ram());
        self.saved_or_failed(result)
    }

    /// A save state replaced `before`. The RAM holds every game's scores, the
    /// phone book and the calendar, so what a load replaces is kept in
    /// [`COPIES_DIR`], unless an earlier load put it there. Returns whether to
    /// tell the player about the copies (once a session), and a new failure.
    pub(crate) fn state_loaded(&mut self, before: ExtRam, system: &System) -> (bool, Option<String>) {
        let loaded = Box::new(*system.bus().ext_ram());
        let blank = before.iter().all(|&byte| byte == 0);
        let safe = blank || before == loaded || self.from_state.as_ref() == Some(&before);
        self.from_state = Some(loaded);
        if safe || self.read_only || self.path.is_err() {
            return (false, None);
        }
        self.replaced.push(before);
        let result = self.write_replaced();
        let tell = result.is_ok() && !self.told;
        self.told |= tell;
        (tell, self.saved_or_failed(result))
    }

    /// Keeps the outcome of a write in `save_error`; returns a new failure.
    fn saved_or_failed(&mut self, result: Result<(), String>) -> Option<String> {
        let error = result.err();
        let new = error.clone().filter(|_| error != self.save_error);
        self.save_error = error;
        new
    }

    fn write(&mut self, ram: &[u8; EXT_RAM_SIZE]) -> Result<(), String> {
        if self.read_only {
            return Ok(());
        }
        self.write_replaced()?;
        let Ok(path) = &self.path else {
            return Ok(());
        };
        if self.saved.as_deref() != Some(ram) {
            write_file(path, ram)?;
            self.saved = Some(Box::new(*ram));
        }
        Ok(())
    }

    fn write_replaced(&mut self) -> Result<(), String> {
        let Ok(path) = &self.path else {
            return Ok(());
        };
        let dir = path.with_file_name(COPIES_DIR);
        while let Some(ram) = self.replaced.first() {
            // Names sort by age.
            let stamp = chrono::Local::now().format("%Y-%m-%d %H%M%S%.3f");
            let copy = unused_path(&dir, &stamp.to_string(), "bin");
            write_file(&copy, ram)?;
            self.replaced.remove(0);
            remove_old_copies(&dir, &copy);
        }
        Ok(())
    }
}

/// The path `name.extension` in `dir`, numbered if there is a file there.
pub(crate) fn unused_path(dir: &Path, name: &str, extension: &str) -> PathBuf {
    let mut path = dir.join(format!("{name}.{extension}"));
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("{name}_{n}.{extension}"));
        n += 1;
    }
    path
}

/// Removes copies over [`MAX_COPIES`], the oldest first, but never `newest`.
/// The first copy of each day goes only when nothing else is left: some games
/// change the RAM all the time, so a day of retrying from a save state makes
/// copies that differ little, after one with the player's own data. A copy
/// that cannot be removed only takes space, so that is not reported.
fn remove_old_copies(dir: &Path, newest: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut copies: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension == "bin"))
        .collect();
    copies.sort();
    let extra = copies.len().saturating_sub(MAX_COPIES);
    let mut last_day = None;
    let (firsts, others): (Vec<_>, Vec<_>) = copies.into_iter().partition(|path| {
        // The date that starts the name.
        let day = path
            .file_name()
            .map(|name| name.to_string_lossy().chars().take(10).collect::<String>());
        let first = day != last_day;
        last_day = day;
        first
    });
    let removable = others.iter().chain(&firsts).filter(|path| *path != newest);
    for path in removable.take(extra) {
        let _ = std::fs::remove_file(path);
    }
}

fn write_file(path: &Path, ram: &[u8; EXT_RAM_SIZE]) -> Result<(), String> {
    crate::settings::write_atomic(path, ram)
        .map_err(|error| format!("Could not save high scores and phone book to {}: {error}", path.display()))
}
