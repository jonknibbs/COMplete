//! The settings file (loading and saving it) and the host options kept in it:
//! CPU speed, DMA timing and BIOS auto power-off.

use super::*;
use crate::app_state::{Session, SettingsContext};

/// Formats an overclock percentage as a multiplier, e.g. `1.75×`.
pub(crate) fn overclock_label(percent: u32) -> String {
    let text = format!("{:.2}", percent as f64 / 100.0);
    format!("{}×", text.trim_end_matches('0').trim_end_matches('.'))
}

impl ConfigFile<DesktopSettings> {
    /// Loads the desktop settings, noting lines that could not be read or that
    /// this version does not know.
    pub(crate) fn load_desktop(settings_path: Result<PathBuf, String>) -> Self {
        let mut skipped = Vec::new();
        let mut settings = Self::load(
            settings_path,
            |path| {
                let (settings, lines) = DesktopSettings::load_reporting(path)
                    .map_err(|error| format!("{error}; using defaults."))?;
                skipped = lines;
                Ok(settings)
            },
            DesktopSettings::default,
        );
        if let (Some(first), Ok(path)) = (skipped.first(), &settings.path) {
            let more = match skipped.len() - 1 {
                0 => String::new(),
                1 => " (and 1 more line)".to_owned(),
                n => format!(" (and {n} more lines)"),
            };
            let message = format!(
                "Some desktop settings in {} could not be read and were left at their \
                 defaults: {first}{more}.",
                path.display()
            );
            settings.loaded_in_part(message);
        } else if !settings.unknown_lines.is_empty() && settings.error.is_none() {
            // Kept for a newer build, but a typo would otherwise go unnoticed.
            // Shown until the next save, which keeps the lines.
            let names: Vec<&str> = settings
                .unknown_lines
                .iter()
                .filter_map(|line| line.split_once('=').map(|(name, _)| name.trim()))
                .collect();
            settings.error = Some(format!(
                "Kept settings this version does not know (from a newer version?): {}.",
                names.join(", ")
            ));
        }
        if settings.path.is_err() {
            // Without a configuration directory, settings just last for the session.
            settings.error = None;
        }
        settings
    }

    /// Saves the settings; a failure is kept in `error` for the UI.
    pub(crate) fn save(&mut self) {
        if self.path.is_err() {
            return;
        }
        self.store(DesktopSettings::save, |path, error| {
            format!(
                "Could not save desktop settings to {}: {error}; cartridge choices last only for this session.",
                path.display()
            )
        });
    }
}

impl ConfigFile<DesktopSettings> {
    /// Saves a change the app made by itself, not the player (the version
    /// last run, when it last checked for updates). A save clears a settings
    /// notice (unknown lines kept, say), which the player has then not seen,
    /// so a successful save puts it back.
    pub(crate) fn save_keeping_notice(&mut self) {
        let notice = self.error.clone();
        self.save();
        if self.error.is_none() {
            self.error = notice;
        }
    }
}

impl DesktopApp {
    pub(crate) fn save_settings(&mut self) {
        self.settings.save();
    }
}

impl Session {
    /// The CPU speed the machine runs at: the `configured` one, unless an
    /// enabled patch sets another.
    pub(crate) fn effective_overclock(&self, configured: u32) -> u32 {
        self.system.as_ref().map_or(configured, System::overclock)
    }

    /// The compatibility database's warning for the inserted cartridges at
    /// the configured CPU speed (none while a patch sets the speed).
    pub(crate) fn overclock_warning(&self) -> Option<String> {
        let system = self.system.as_ref()?;
        if system.patch_overclock().is_some() {
            return None;
        }
        system.bus().carts().iter().flatten().find_map(|cart| {
            gc_enhance::compat::for_cart(cart)?.overclock_warning(system.overclock())
        })
    }
}

impl SettingsContext<'_> {
    /// Shows plain frames in the chosen palette.
    pub(crate) fn apply_palette(&mut self) {
        let pens = self.settings.lcd_pens();
        if let Some(system) = &mut self.session.system {
            system.set_lcd_pens(pens);
        }
    }

    pub(crate) fn effective_overclock(&self) -> u32 {
        self.session.effective_overclock(self.settings.overclock)
    }

    /// Changes the configured CPU speed of the running machine and remembers it.
    pub(crate) fn set_overclock(&mut self, percent: u32) {
        let percent = percent.clamp(OVERCLOCK_MIN, OVERCLOCK_MAX);
        if let Some(system) = &mut self.session.system {
            system.set_overclock(percent);
        }
        if self.settings.overclock != percent {
            self.settings.overclock = percent;
            self.settings.save();
        }
        self.session.status = format!("CPU speed {}", overclock_label(self.effective_overclock()));
        if let Some(warning) = self.session.overclock_warning() {
            self.session.status = format!("{}: {warning}", self.session.status);
        }
    }

    /// Switches DMA timing on the running machine and remembers it.
    pub(crate) fn set_dma_timing(&mut self, enabled: bool) {
        if let Some(system) = &mut self.session.system {
            system.set_dma_timing(enabled);
        }
        if self.settings.dma_timing != enabled {
            self.settings.dma_timing = enabled;
            self.settings.save();
        }
        self.session.status = format!("DMA timing {}", if enabled { "on" } else { "off" });
    }

    /// Switches note-edge smoothing on the running machine and remembers it.
    pub(crate) fn set_smooth_note_edges(&mut self, enabled: bool) {
        if let Some(system) = &mut self.session.system {
            system.audio_mut().set_smooth_note_edges(enabled);
        }
        if self.settings.smooth_note_edges != enabled {
            self.settings.smooth_note_edges = enabled;
            self.settings.save();
        }
        self.session.status = format!(
            "Smooth note edges {}",
            if enabled { "on" } else { "off" }
        );
    }

    /// Switches between muting digitised sound under the music channels and
    /// mixing it with them, on the running machine, and remembers it.
    pub(crate) fn set_mix_samples_with_music(&mut self, enabled: bool) {
        if let Some(system) = &mut self.session.system {
            system.audio_mut().set_mix_dac_with_tones(enabled);
        }
        if self.settings.mix_samples_with_music != enabled {
            self.settings.mix_samples_with_music = enabled;
            self.settings.save();
        }
        self.session.status = format!(
            "Sampled sound {} music",
            if enabled { "mixed with" } else { "muted under" }
        );
    }

    /// Switches sample-start smoothing on the running machine and remembers it.
    pub(crate) fn set_smooth_sample_starts(&mut self, enabled: bool) {
        if let Some(system) = &mut self.session.system {
            system.audio_mut().set_smooth_sample_starts(enabled);
        }
        if self.settings.smooth_sample_starts != enabled {
            self.settings.smooth_sample_starts = enabled;
            self.settings.save();
        }
        self.session.status = format!(
            "Smooth sample starts {}",
            if enabled { "on" } else { "off" }
        );
    }

    /// Chooses the playback output stage and remembers it. Only what the host
    /// plays changes; the emulated machine is untouched.
    pub(crate) fn set_audio_profile(&mut self, profile: gc_host::audio_output::OutputProfile) {
        if self.settings.audio_profile != profile {
            self.settings.audio_profile = profile;
            self.settings.save();
        }
        self.session.status = format!("Audio output: {}", profile.label());
    }

    /// Chooses the enhanced rendering of the speaker signal on the running
    /// machine and remembers it. Only what the host plays changes.
    pub(crate) fn set_audio_render(&mut self, options: gc_core::audio::RenderOptions) {
        if let Some(system) = &mut self.session.system {
            system.audio_mut().set_render_options(options);
        }
        if self.settings.audio_render != options {
            self.settings.audio_render = options;
            self.settings.save();
        }
        self.session.status = "Sound rendering changed".to_owned();
    }

    pub(crate) fn set_auto_power_off_disabled(&mut self, disabled: bool) {
        if let Some(system) = &mut self.session.system {
            system.set_auto_power_off_disabled(disabled);
        }
        if self.settings.disable_auto_power_off != disabled {
            self.settings.disable_auto_power_off = disabled;
            self.settings.save();
        }
        self.session.status = format!(
            "BIOS auto power-off {}",
            if disabled { "disabled" } else { "enabled" }
        );
    }
}
