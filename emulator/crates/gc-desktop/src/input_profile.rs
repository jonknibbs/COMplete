//! Per-game input profiles (PLAN item 32): a game can have its own key and
//! controller bindings, kept in `profiles/<CRC32>/` beside `controls.txt`
//! and keyed by the CRC-32 of the unpatched cartridge file, so ROM patches
//! keep the profile. Without a profile a game uses the usual bindings.

use std::path::{Path, PathBuf};

use crate::DesktopApp;
use crate::app_state::ConfigFile;
use crate::controls::KeyBindings;
use crate::gamepad::{self, PadBindings};

/// The folder holding the profile of the cartridge with CRC `crc`, given
/// the usual `controls.txt`.
pub(crate) fn profile_dir(controls: &Path, crc: u32) -> PathBuf {
    controls
        .with_file_name("profiles")
        .join(format!("{crc:08X}"))
}

/// Loads the key bindings at `controls` and the controller bindings beside
/// it, falling back to defaults.
pub(crate) fn load_bindings(
    controls: Result<PathBuf, String>,
) -> (ConfigFile<KeyBindings>, ConfigFile<PadBindings>) {
    let pad_path = controls
        .as_ref()
        .map(|path| path.with_file_name(gamepad::FILE_NAME))
        .map_err(Clone::clone);
    let keys = ConfigFile::load(
        controls,
        |path| KeyBindings::load(path).map_err(|error| format!("{error}; using defaults.")),
        KeyBindings::default,
    );
    let pad = ConfigFile::load(
        pad_path,
        |path| PadBindings::load(path).map_err(|error| format!("{error}; using defaults.")),
        PadBindings::default,
    );
    (keys, pad)
}

impl DesktopApp {
    /// Switches to the inserted cartridge's profile, or back to the usual
    /// bindings, when the cartridge changes. Call once per UI update.
    pub(crate) fn sync_input_profile(&mut self) {
        let cart = self
            .session.system
            .as_ref()
            .and_then(|system| system.bus().carts().iter().flatten().next())
            .map(|cart| (cart.original_crc, cart.title().trim().to_owned()));
        if cart.as_ref().map(|(crc, _)| *crc) == self.input.controls.cart.as_ref().map(|(crc, _)| *crc) {
            return;
        }
        let was_profile = self.input.controls.profile;
        self.input.controls.cart = cart;
        let profile = self.profile_dir().filter(|dir| dir.is_dir());
        if profile.is_some() || was_profile {
            self.use_bindings(profile);
        }
    }

    /// The profile folder for the inserted cartridge, if there is one and a
    /// configuration folder.
    pub(crate) fn profile_dir(&self) -> Option<PathBuf> {
        let (crc, _) = self.input.controls.cart.as_ref()?;
        let global = self.input.controls.global_path.as_ref().ok()?;
        Some(profile_dir(global, *crc))
    }

    /// Loads the profile in `profile`, or the usual bindings.
    fn use_bindings(&mut self, profile: Option<PathBuf>) {
        let path = match &profile {
            Some(dir) => Ok(dir.join("controls.txt")),
            None => self.input.controls.global_path.clone(),
        };
        let (keys, pad) = load_bindings(path);
        self.input.controls.bindings = keys;
        self.input.controls.pad = pad;
        self.input.controls.profile = profile.is_some();
        self.input.controls.rebinding = None;
        self.input.controls.rebinding_pad = None;
        self.input.controls.notice.clear();
    }

    /// Gives the inserted cartridge its own bindings, starting from the
    /// ones in use, or deletes its profile and goes back to the usual ones.
    pub(crate) fn set_game_profile(&mut self, on: bool) {
        let Some(dir) = self.profile_dir() else {
            return;
        };
        if on == self.input.controls.profile {
            return;
        }
        if !on {
            // Already gone (deleted outside the app) counts as deleted.
            if let Err(error) = std::fs::remove_dir_all(&dir)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                self.input.controls.notice =
                    format!("Could not delete the profile at {}: {error}", dir.display());
                return;
            }
            self.use_bindings(None);
            return;
        }
        if let Err(error) = std::fs::create_dir_all(&dir) {
            self.input.controls.notice =
                format!("Could not create the profile at {}: {error}", dir.display());
            return;
        }
        let keys = (*self.input.controls.bindings).clone();
        let pad = (*self.input.controls.pad).clone();
        let (mut new_keys, mut new_pad) = load_bindings(Ok(dir.join("controls.txt")));
        *new_keys = keys;
        *new_pad = pad;
        self.input.controls.bindings = new_keys;
        self.input.controls.pad = new_pad;
        self.input.controls.profile = true;
        self.save_controls();
        self.save_pad_bindings();
    }
}
