//! Host options kept in the settings file: CPU speed, DMA timing and BIOS
//! auto power-off.

use super::*;

/// Formats an overclock percentage as a multiplier, e.g. `1.75×`.
pub(crate) fn overclock_label(percent: u32) -> String {
    let text = format!("{:.2}", percent as f64 / 100.0);
    format!("{}×", text.trim_end_matches('0').trim_end_matches('.'))
}

impl DesktopApp {
    pub(crate) fn save_settings(&mut self) {
        if self.settings.path.is_err() {
            return;
        }
        self.settings.store(DesktopSettings::save, |path, error| {
            format!(
                "Could not save desktop settings to {}: {error}; cartridge choices last only for this session.",
                path.display()
            )
        });
    }

    /// Shows plain frames in the chosen palette.
    pub(crate) fn apply_palette(&mut self) {
        let pens = self.settings.lcd_pens();
        if let Some(system) = &mut self.session.system {
            system.set_lcd_pens(pens);
        }
    }

    pub(crate) fn effective_overclock(&self) -> u32 {
        self.session.system
            .as_ref()
            .map_or(self.settings.overclock, System::overclock)
    }

    /// Changes the configured CPU speed of the running machine and remembers it.
    pub(crate) fn set_overclock(&mut self, percent: u32) {
        let percent = percent.clamp(OVERCLOCK_MIN, OVERCLOCK_MAX);
        if let Some(system) = &mut self.session.system {
            system.set_overclock(percent);
        }
        if self.settings.overclock != percent {
            self.settings.overclock = percent;
            self.save_settings();
        }
        self.session.status = format!("CPU speed {}", overclock_label(self.effective_overclock()));
        if let Some(warning) = self.overclock_warning() {
            self.session.status = format!("{}: {warning}", self.session.status);
        }
    }

    /// The compatibility database's warning for the inserted cartridges at
    /// the configured CPU speed (none while a patch sets the speed).
    pub(crate) fn overclock_warning(&self) -> Option<String> {
        let system = self.session.system.as_ref()?;
        if system.patch_overclock().is_some() {
            return None;
        }
        system.bus().carts().iter().flatten().find_map(|cart| {
            gc_enhance::compat::for_cart(cart)?.overclock_warning(system.overclock())
        })
    }

    /// Switches DMA timing on the running machine and remembers it.
    pub(crate) fn set_dma_timing(&mut self, enabled: bool) {
        if let Some(system) = &mut self.session.system {
            system.set_dma_timing(enabled);
        }
        if self.settings.dma_timing != enabled {
            self.settings.dma_timing = enabled;
            self.save_settings();
        }
        self.session.status = format!("DMA timing {}", if enabled { "on" } else { "off" });
    }

    /// Switches sample-start smoothing on the running machine and remembers it.
    pub(crate) fn set_smooth_sample_starts(&mut self, enabled: bool) {
        if let Some(system) = &mut self.session.system {
            system.audio_mut().set_smooth_sample_starts(enabled);
        }
        if self.settings.smooth_sample_starts != enabled {
            self.settings.smooth_sample_starts = enabled;
            self.save_settings();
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
            self.save_settings();
        }
        self.session.status = format!("Audio output: {}", profile.label());
    }

    pub(crate) fn set_auto_power_off_disabled(&mut self, disabled: bool) {
        if let Some(system) = &mut self.session.system {
            system.set_auto_power_off_disabled(disabled);
        }
        if self.settings.disable_auto_power_off != disabled {
            self.settings.disable_auto_power_off = disabled;
            self.save_settings();
        }
        self.session.status = format!(
            "BIOS auto power-off {}",
            if disabled { "disabled" } else { "enabled" }
        );
    }
}
