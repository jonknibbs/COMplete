//! One widget per setting, shared by the menus and the Preferences window
//! so the two always show the same label, hint and effect. Each returns
//! whether the user changed it this frame (menus close on a choice).

use super::*;
use crate::app_state::SettingsContext;
use crate::hotkeys::Hotkey;
use crate::menus::{Requests, ToolbarRequest};
use crate::sibling_patch::SiblingPatchMode;

/// A checkbox for a plain stored flag: saved when changed.
fn flag(
    ui: &mut egui::Ui,
    value: &mut bool,
    label: impl Into<egui::WidgetText>,
    hint: &str,
    requests: &mut Requests,
) -> bool {
    let changed = ui.checkbox(value, label).on_hover_text(hint).changed();
    if changed {
        requests.push(ToolbarRequest::SaveSettings);
    }
    changed
}

/// Radio buttons for a stored choice: saved when changed.
fn choice<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    value: &mut T,
    options: &[T],
    label: impl Fn(T) -> &'static str,
    hint: impl Fn(T) -> &'static str,
    requests: &mut Requests,
) -> bool {
    let mut changed = false;
    for &option in options {
        if ui
            .radio_value(value, option, label(option))
            .on_hover_text(hint(option))
            .clicked()
        {
            changed = true;
            requests.push(ToolbarRequest::SaveSettings);
        }
    }
    changed
}

impl SettingsContext<'_> {
    // General

    pub(crate) fn theme_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        let chosen = theme::menu(ui, self.settings.theme);
        if let Some(choice) = chosen {
            requests.push(ToolbarRequest::SetTheme(choice));
        }
        chosen.is_some()
    }

    pub(crate) fn sibling_patches_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        ui.label("A .bps or .ips file next to a cartridge, with the same name:");
        choice(
            ui,
            &mut self.settings.sibling_patches,
            &SiblingPatchMode::ALL,
            SiblingPatchMode::label,
            SiblingPatchMode::hint,
            requests,
        )
    }

    pub(crate) fn pause_in_background_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        flag(
            ui,
            &mut self.settings.pause_in_background,
            "Pause in background",
            "Pause while the window is not active, and carry on when you come back",
            requests,
        )
    }

    pub(crate) fn single_window_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        flag(
            ui,
            &mut self.settings.single_window,
            "Open cartridges in the running window",
            "A cartridge opened while the app runs (a double-clicked .tgc, say) goes to \
             this window instead of starting another. Takes effect at the next start.",
            requests,
        )
    }

    /// Unticked until the player agrees, also while they have not been asked.
    pub(crate) fn update_check_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let mut check = self.settings.updates.check == Some(true);
        let changed = flag(
            ui,
            &mut check,
            "Check for updates once a day",
            "At startup, asks github.com for the latest version number and offers a newer \
             one; nothing is downloaded or installed. Help > Check for updates checks now.",
            requests,
        );
        if changed {
            self.settings.updates.check = Some(check);
        }
        changed
    }

    pub(crate) fn auto_load_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        flag(
            ui,
            &mut self.settings.auto_load,
            "Auto-load last cartridge at startup",
            "When off, a cartridge prompt is shown at startup",
            requests,
        )
    }

    pub(crate) fn auto_launch_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let changed = flag(
            ui,
            &mut self.settings.auto_launch,
            "Auto-launch cartridge",
            "After inserting a slot 1 cartridge, select it on the BIOS menu automatically",
            requests,
        );
        if changed && !self.settings.auto_launch {
            self.session.carts.auto_launch = None;
            self.session.carts.fast_launch = false;
        }
        changed
    }

    // Video

    pub(crate) fn scaling_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        choice(
            ui,
            &mut self.settings.scaling,
            &ScreenScaling::ALL,
            ScreenScaling::label,
            ScreenScaling::hint,
            requests,
        )
    }

    pub(crate) fn filter_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        choice(
            ui,
            &mut self.settings.screen_filter,
            &ScreenFilter::ALL,
            ScreenFilter::label,
            ScreenFilter::hint,
            requests,
        )
    }

    /// Brightness, contrast and gamma sliders and a reset. Saved when a drag
    /// ends, or on a click, key change or reset, not on every step.
    pub(crate) fn picture_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        let picture = &mut self.settings.picture;
        let mut save = false;
        let mut slider = |ui: &mut egui::Ui, slider: egui::Slider, hint: &str| {
            let response = ui.add(slider).on_hover_text(hint);
            save |= response.drag_stopped() || response.changed() && !response.dragged();
        };
        slider(
            ui,
            egui::Slider::new(&mut picture.brightness, PictureAdjust::BRIGHTNESS)
                .text("Brightness"),
            "Lighten or darken every shade",
        );
        slider(
            ui,
            egui::Slider::new(&mut picture.contrast, PictureAdjust::CONTRAST)
                .text("Contrast")
                .suffix("%"),
            "Spread the shades apart or bring them together",
        );
        slider(
            ui,
            egui::Slider::new(&mut picture.gamma, PictureAdjust::GAMMA)
                .text("Gamma")
                .custom_formatter(|value, _| format!("{:.2}", value / 100.0))
                .custom_parser(|text| text.trim().parse::<f64>().ok().map(|value| value * 100.0)),
            "Lighten (above 1) or darken (below 1) the middle shades only",
        );
        if ui
            .add_enabled(!picture.is_neutral(), egui::Button::new("Reset"))
            .on_hover_text("Back to the unadjusted picture")
            .clicked()
        {
            *picture = PictureAdjust::NEUTRAL;
            save = true;
        }
        if save {
            requests.push(ToolbarRequest::SaveSettings);
        }
        save
    }

    pub(crate) fn lcd_grid_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        flag(
            ui,
            &mut self.settings.lcd_grid,
            "Pixel grid",
            "Thin light lines between pixels, where the unlit panel shows through. \
             Shown from 3x size up.",
            requests,
        )
    }

    pub(crate) fn ghosting_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        choice(
            ui,
            &mut self.settings.lcd_ghosting,
            &Ghosting::ALL,
            Ghosting::label,
            Ghosting::hint,
            requests,
        )
    }

    pub(crate) fn device_frame_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        flag(
            ui,
            &mut self.settings.device_frame,
            "Device frame",
            "Draw a handheld around the screen; the stylus still uses the screen",
            requests,
        )
    }

    pub(crate) fn transitions_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        flag(
            ui,
            &mut self.settings.transitions,
            "Smooth transitions",
            "Fade between palettes, colours and picture settings, and on reset or \
             state load; ease the screen into a new scaling or frame",
            requests,
        )
    }

    pub(crate) fn display_sync_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        flag(
            ui,
            &mut self.settings.display_sync,
            "Sync to display",
            "On a 60, 120 or 240 Hz display, show every frame for the same number of \
             refreshes, so scrolling never hitches. The game runs up to 1% off real \
             speed to match the display; other refresh rates are not affected",
            requests,
        )
    }

    pub(crate) fn frame_blending_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        flag(
            ui,
            &mut self.settings.frame_blending,
            "Frame blending",
            "On a display that sync cannot match (144 Hz, say), show each refresh \
             part-way between the last two frames so motion is even. Shows the game \
             one frame later",
            requests,
        )
    }

    pub(crate) fn touch_grid_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        flag(
            ui,
            &mut self.settings.show_touch_grid,
            Hotkey::TouchGrid.hint("Show touch grid"),
            "Overlay the 13×10 stylus grid on the game screen",
            requests,
        )
    }

    /// The BIOS colour switch, with a note on what it colours.
    pub(crate) fn bios_colour_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let changed = flag(
            ui,
            &mut self.settings.bios_colour,
            "BIOS colour",
            "Colour verified startup-logo and main-menu scenes for the known BIOS. \
             Other screens keep the original LCD palette.",
            requests,
        );
        if self.settings.bios_colour {
            if self
                .session
                .system
                .as_ref()
                .is_some_and(|system| !system.bios_colour_supported())
            {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "BIOS colour requires the known internal and external BIOS ROMs.",
                );
            } else {
                ui.label("Only positively identified BIOS logo/menu images are coloured.");
            }
        }
        changed
    }

    pub(crate) fn colour_packs_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        flag(
            ui,
            &mut self.settings.colour_packs,
            "Colour packs",
            "Colour cartridges that have a colour pack. Make or edit one with \
             Tools > Colourize...",
            requests,
        )
    }

    /// The palette list and "Edit palettes…", which opens the editor.
    pub(crate) fn palette_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        let settings = &mut **self.settings;
        let (changed, edit) = palettes::menu(ui, &mut settings.palette, &settings.custom_palettes);
        if changed {
            requests.push(ToolbarRequest::PaletteChanged);
        }
        if edit {
            requests.push(ToolbarRequest::EditPalettes);
        }
        changed || edit
    }

    // Audio

    pub(crate) fn mute_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        let changed = ui
            .checkbox(&mut self.session.audio.muted, "Mute")
            .on_hover_text("Silence the emulator")
            .changed();
        if changed {
            self.settings.muted = self.session.audio.muted;
            requests.push(ToolbarRequest::SaveSettings);
        }
        changed
    }

    /// Saved when the drag ends (or on a click or key change), not per step.
    pub(crate) fn volume_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        let volume = ui
            .add(egui::Slider::new(&mut self.session.audio.volume, 0.0..=1.0).text("Volume"))
            .on_hover_text("How loud the game plays");
        let save = volume.drag_stopped() || volume.changed() && !volume.dragged();
        if save {
            self.settings.volume = (self.session.audio.volume * 100.0).round() as u8;
            requests.push(ToolbarRequest::SaveSettings);
        }
        save
    }

    pub(crate) fn smooth_samples_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let mut smooth = self.settings.smooth_sample_starts;
        let changed = ui
            .checkbox(&mut smooth, "Smooth sample starts")
            .on_hover_text(
                "Fade in digitised sounds over 3 ms. Many start far \
                 from silence and pop, as they do on hardware.",
            )
            .changed();
        if changed {
            requests.push(ToolbarRequest::SetSmoothSampleStarts(smooth));
        }
        changed
    }

    pub(crate) fn smooth_notes_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let mut smooth = self.settings.smooth_note_edges;
        let changed = ui
            .checkbox(&mut smooth, "Smooth note edges")
            .on_hover_text(
                "Some games' music cuts each note to silence and restarts it \
                 at full volume in a single step (Duke Nukem 3D's does this \
                 between every note). The sound chip's output jumps at that \
                 instant, which makes a faint pop after each note. The real \
                 console's speaker pops too, so this is off by default. \
                 Turned on, the jump itself is hidden and its level fades \
                 out over about a tenth of a second, too slowly to hear: \
                 notes keep their timing and volume, and the pop goes. It \
                 is meant for notes starting and stopping; a game that \
                 played sampled sound by rapidly changing volumes would \
                 sound duller with it (none is known). It changes only what \
                 you hear; recordings of the raw output, save states and \
                 the game itself are unaffected.",
            )
            .changed();
        ui.weak("Removes the faint pop between music notes in some games.");
        if changed {
            requests.push(ToolbarRequest::SetSmoothNoteEdges(smooth));
        }
        changed
    }

    /// Whether digitised sound is muted while a music channel is on, or
    /// mixed with the music. Returns whether it changed.
    pub(crate) fn sample_mixing_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let mix = self.settings.mix_samples_with_music;
        ui.label("Sample playback");
        let choices = [
            (
                false,
                "Muted while music plays",
                "Digitised sound (voices, effects) is silent whenever a music \
                 channel is switched on. This is the usual emulation of the \
                 hardware, but it is unverified: Defender in Williams Arcade \
                 Classics plays its sound effects this way and is silent.",
            ),
            (
                true,
                "Mixed with music",
                "Digitised sound plays on top of the music channels. Defender's \
                 sound effects become audible. Games that switch their music \
                 off for samples sound the same either way.",
            ),
        ];
        let mut changed = false;
        for (value, label, hover) in choices {
            if ui.radio(mix == value, label).on_hover_text(hover).clicked() && mix != value {
                requests.push(ToolbarRequest::SetMixSamplesWithMusic(value));
                changed = true;
            }
        }
        changed
    }

    /// The enhanced rendering options. Returns whether one changed.
    pub(crate) fn audio_render_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let mut options = self.settings.audio_render;
        ui.label("Enhanced sound");
        let mut changed = ui
            .checkbox(&mut options.band_limited, "Band-limited")
            .on_hover_text(
                "Renders the sound chip at four times the output rate and \
                 filters it down, so high notes and sharp edges no longer \
                 fold back as harsh, out-of-tune noise. Adds 0.25 ms of delay.",
            )
            .changed();
        changed |= ui
            .checkbox(&mut options.interpolate_samples, "Smooth samples")
            .on_hover_text(
                "Plays digitised sound (voices, effects, Lost World's music) \
                 along a smooth curve through its values instead of a \
                 staircase, which removes most of its whine and hiss. \
                 The sound runs about 0.25 ms later.",
            )
            .changed();
        changed |= ui
            .checkbox(&mut options.smooth_waves, "Smooth music waves (experimental)")
            .on_hover_text(
                "Glides the two music channels between their 32 wave steps \
                 for rounder tones. Some games rely on the stepped sound, so \
                 this can make them duller.",
            )
            .changed();
        changed |= ui
            .add(egui::Slider::new(&mut options.stereo_width, 0..=100).text("Stereo width"))
            .on_hover_text(
                "Spreads the two music channels left and right for \
                 headphones; the noise channel and digitised sound stay in \
                 the middle. The console itself is mono. 0 plays mono.",
            )
            .changed();
        ui.weak("These change only what you hear; the game and save states are unaffected.");
        if changed {
            requests.push(ToolbarRequest::SetAudioRender(options));
        }
        changed
    }

    /// The output stage radios, the noise note, any audio error and the
    /// device restart button.
    pub(crate) fn audio_output_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let mut changed = false;
        ui.label("Output");
        for profile in gc_host::audio_output::OutputProfile::ALL {
            if ui
                .radio(self.settings.audio_profile == profile, profile.label())
                .on_hover_text(profile.description())
                .clicked()
            {
                changed = true;
                requests.push(ToolbarRequest::SetAudioProfile(profile));
            }
        }
        ui.label("SG2 noise is experimental (unverified feedback circuit).");
        if let Some(error) = &self.session.audio.error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        if ui
            .button("Restart audio device")
            .on_hover_text("Reconnect to the sound output, after changing speakers or headphones")
            .clicked()
        {
            changed = true;
            requests.push(ToolbarRequest::RestartAudio);
        }
        changed
    }

    // Input

    pub(crate) fn keyboard_typing_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let mut typing = self.settings.keyboard_typing;
        let changed = ui
            .checkbox(&mut typing, Hotkey::Typing.hint("Keyboard typing"))
            .on_hover_text(
                "Type on the cartridge's on-screen keyboard with the PC keyboard; \
                 the keyboard opens itself when needed. Arrow keys still move.",
            )
            .changed();
        if changed {
            requests.push(ToolbarRequest::ToggleKeyboardTyping);
        }
        changed
    }

    pub(crate) fn controls_button(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        let clicked = ui
            .button("Controls…")
            .on_hover_text("Choose the keys and controller buttons for the console")
            .clicked();
        if clicked {
            requests.push(ToolbarRequest::ToggleControls);
        }
        clicked
    }

    // Enhancements

    /// The CPU speed slider, with any warning and a reset to stock.
    pub(crate) fn cpu_speed_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        let overclock = self.effective_overclock();
        let patch_overclock = self
            .session
            .system
            .as_ref()
            .and_then(System::patch_overclock);
        if patch_overclock.is_some() {
            ui.label(format!(
                "An enabled patch has set the CPU speed to {}.",
                overclock_label(overclock)
            ));
            ui.label(format!(
                "Disable the patch to restore {}.",
                overclock_label(self.settings.overclock)
            ));
        }
        let mut changed = false;
        let mut multiplier = overclock as f32 / 100.0;
        if ui
            .add_enabled(
                patch_overclock.is_none(),
                egui::Slider::new(
                    &mut multiplier,
                    OVERCLOCK_MIN as f32 / 100.0..=OVERCLOCK_MAX as f32 / 100.0,
                )
                .step_by(0.25)
                .suffix("×")
                .text("CPU speed"),
            )
            .on_hover_text(
                "Runs the CPU faster while vblank, timers and sound stay at real time. \
                 CPU-bound games draw more frames, but games that advance once per \
                 frame also play faster.",
            )
            .changed()
        {
            requests.push(ToolbarRequest::SetOverclock(
                (multiplier * 100.0).round() as u32
            ));
        }
        if let Some(warning) = self.session.overclock_warning() {
            ui.colored_label(ui.visuals().warn_fg_color, warning);
        }
        if ui
            .add_enabled(
                patch_overclock.is_none() && self.settings.overclock != OVERCLOCK_STOCK,
                egui::Button::new("Reset to stock speed (1×)"),
            )
            .on_hover_text("Run the CPU at the console's own speed")
            .clicked()
        {
            changed = true;
            requests.push(ToolbarRequest::SetOverclock(OVERCLOCK_STOCK));
        }
        changed
    }

    pub(crate) fn dma_timing_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let mut dma_timing = self.settings.dma_timing;
        let changed = ui
            .checkbox(&mut dma_timing, "Real-hardware DMA timing")
            .on_hover_text(
                "Gives each graphics transfer an estimated hardware duration instead \
                 of finishing it instantly (as MAME does). Graphics-heavy games such \
                 as Batman and Robin then run at their real speed. A higher CPU \
                 speed also shortens transfers.",
            )
            .changed();
        if changed {
            requests.push(ToolbarRequest::SetDmaTiming(dma_timing));
        }
        changed
    }

    /// The BIOS auto power-off switch, with a note when the BIOS is unknown.
    pub(crate) fn auto_power_off_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let mut disabled = self.settings.disable_auto_power_off;
        let changed = ui
            .checkbox(&mut disabled, "Disable BIOS auto power-off")
            .on_hover_text(
                "Prevents the verified BIOS from powering off after inactivity. \
                 If the console is already off, press Power to wake it.",
            )
            .changed();
        if changed {
            requests.push(ToolbarRequest::SetAutoPowerOffDisabled(disabled));
        }
        if self.settings.disable_auto_power_off
            && self
                .session
                .system
                .as_ref()
                .is_some_and(|system| !system.auto_power_off_disable_supported())
        {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "This setting requires the known internal and external BIOS ROMs.",
            );
        }
        changed
    }

    // Advanced

    pub(crate) fn developer_mode_setting(
        &mut self,
        ui: &mut egui::Ui,
        requests: &mut Requests,
    ) -> bool {
        let mut developer = self.settings.developer_mode;
        let changed = ui
            .checkbox(&mut developer, "Developer mode")
            .on_hover_text(
                "Show the debugger panel, the cartridge slots, the run controls and the \
                 inspection tools (Memory, Graphics, CPU Profiler)",
            )
            .changed();
        if changed {
            requests.push(ToolbarRequest::SetDeveloperMode(developer));
        }
        changed
    }
}
