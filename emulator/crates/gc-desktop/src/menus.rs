//! The menu bar (File, Emulation, Video, Audio, Input, Tools, Help) and,
//! in Developer mode, the run controls. The FPS monitor is in the status bar.

use super::*;
use crate::fullscreen::Chrome;
use crate::hotkeys::Hotkey;

/// Something the toolbar asked for this frame. The menus change only view
/// state themselves (checkbox values, which windows are open); anything
/// with an effect beyond that is a request, which `update_ui` applies.
pub(crate) enum ToolbarRequest {
    Toggle,
    Step,
    Reset,
    Cart(CartAction),
    /// A View or Cartridge option changed.
    SaveSettings,
    LoadBiosDialog,
    LoadBiosFromEnv,
    ToggleControls,
    SetAutoPowerOffDisabled(bool),
    SetSmoothSampleStarts(bool),
    SetAudioProfile(gc_host::audio_output::OutputProfile),
    RestartAudio,
    SetOverclock(u32),
    SetDmaTiming(bool),
    ToggleKeyboardTyping,
    QuickSave,
    QuickLoad,
    Rewind,
    SaveStateDialog,
    LoadStateDialog,
    LaunchCart,
    BootIntoGame,
    /// View > Palette chose another palette.
    PaletteChanged,
    /// Video > Theme chose another theme.
    SetTheme(theme::ThemeChoice),
    /// Tools > Developer mode was switched.
    SetDeveloperMode(bool),
    /// Video > Fullscreen was switched.
    SetFullscreen(bool),
    /// File > Game library.
    ToggleLibrary,
}

pub(crate) type Requests = Vec<ToolbarRequest>;

impl DesktopApp {
    pub(crate) fn show_toolbar(&mut self, ctx: &egui::Context) -> Requests {
        let mut requests = Requests::new();
        // One band in the button colour: buttons blend in at rest and show
        // only on hover (docs/ux-design.md, "Toolbar").
        let band = ctx.style().visuals.widgets.inactive.weak_bg_fill;
        let overclock = self.effective_overclock();
        let emulation_label = if overclock == OVERCLOCK_STOCK {
            "Emulation".to_owned()
        } else {
            format!("Emulation ({})", overclock_label(overclock))
        };
        let audio_label = if self.audio.error.is_some() {
            "Audio (!)"
        } else {
            "Audio"
        };
        let frame = egui::Frame::side_top_panel(&ctx.style()).fill(band);
        let chrome = self.chrome;
        let contents = |ui: &mut egui::Ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.bg_fill = band;
            widgets.inactive.weak_bg_fill = band;
            ui.horizontal_wrapped(|ui| {
                ui.menu_button("File", |ui| self.file_menu(ui, &mut requests));
                ui.menu_button(emulation_label, |ui| self.emulation_menu(ui, &mut requests));
                ui.menu_button("Video", |ui| self.video_menu(ui, &mut requests));
                ui.menu_button(audio_label, |ui| self.audio_menu(ui, &mut requests))
                    .response
                    .on_hover_text("Sound settings; ! indicates an audio error");
                ui.menu_button("Input", |ui| self.input_menu(ui, &mut requests));
                ui.menu_button("Tools", |ui| self.tools_menu(ui, ctx, &mut requests));
                ui.menu_button("Help", |ui| self.help_menu(ui));
                if self.settings.developer_mode {
                    ui.separator();
                    self.run_controls(ui, &mut requests);
                }
            });
        };
        match chrome {
            Chrome::Docked => {
                egui::TopBottomPanel::top("toolbar")
                    .frame(frame)
                    .show(ctx, contents);
            }
            Chrome::Overlay => {
                fullscreen::overlay_bar(ctx, "toolbar_overlay", true, frame, contents)
            }
            Chrome::Hidden => {}
        }
        requests
    }

    /// File: cartridges, save states and the BIOS.
    fn file_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        if ui
            .add_enabled(
                self.system.is_some(),
                egui::Button::new(if self.library.open {
                    "Back to game"
                } else {
                    "Game library"
                })
                .shortcut_text(Hotkey::Library.menu_keys()),
            )
            .on_hover_text("Your cartridges: search, favourites and play times")
            .on_disabled_hover_text("Load a BIOS first")
            .clicked()
        {
            requests.push(ToolbarRequest::ToggleLibrary);
            ui.close_menu();
        }
        if ui
            .add_enabled(
                self.system.is_some(),
                egui::Button::new("Open cartridge…").shortcut_text(Hotkey::OpenCart.menu_keys()),
            )
            .on_hover_text("Insert a cartridge into slot 1")
            .on_disabled_hover_text("Load a BIOS first")
            .clicked()
        {
            requests.push(ToolbarRequest::Cart(CartAction::Insert(0)));
            ui.close_menu();
        }
        if ui
            .add_enabled(
                self.system.is_some(),
                egui::Button::new("Insert into slot 2…"),
            )
            .on_hover_text("Insert a second cartridge, for games that use both slots")
            .on_disabled_hover_text("Load a BIOS first")
            .clicked()
        {
            requests.push(ToolbarRequest::Cart(CartAction::Insert(1)));
            ui.close_menu();
        }
        ui.menu_button("Recent cartridges", |ui| {
            if self.settings.recent.is_empty() {
                ui.label("No recent cartridges");
            }
            for (index, cart) in self.settings.recent.iter().enumerate() {
                if ui
                    .add_enabled(self.system.is_some(), egui::Button::new(cart.file_name()))
                    .on_hover_text(format!(
                        "Insert into slot 1\n{}\nCRC32 {:08X}",
                        cart.path.display(),
                        cart.crc
                    ))
                    .clicked()
                {
                    requests.push(ToolbarRequest::Cart(CartAction::InsertRecent(index)));
                    ui.close_menu();
                }
            }
        });
        for slot in 0..2 {
            let inserted = self
                .system
                .as_ref()
                .is_some_and(|system| system.bus().carts()[slot].is_some());
            if ui
                .add_enabled(
                    inserted,
                    egui::Button::new(format!("Eject slot {}", slot + 1)),
                )
                .on_hover_text("Take the cartridge out of this slot")
                .on_disabled_hover_text("No cartridge in this slot")
                .clicked()
            {
                requests.push(ToolbarRequest::Cart(CartAction::Eject(slot)));
                ui.close_menu();
            }
        }
        ui.separator();
        self.state_items(ui, requests);
        ui.separator();
        ui.menu_button("BIOS", |ui| {
            if ui
                .button("Load BIOS…")
                .on_hover_text("Choose the BIOS files: the internal one, then the external one")
                .clicked()
            {
                ui.close_menu();
                requests.push(ToolbarRequest::LoadBiosDialog);
            }
            if ui
                .button("GC_ROM_DIR")
                .on_hover_text(
                    "Load BIOS images from the GC_ROM_DIR directory, or the repository's Roms folder",
                )
                .clicked()
            {
                ui.close_menu();
                requests.push(ToolbarRequest::LoadBiosFromEnv);
            }
        });
        ui.separator();
        if ui
            .add(egui::Button::new("Quit").shortcut_text(Hotkey::Quit.menu_keys()))
            .on_hover_text("Close Game.comPLETE")
            .clicked()
        {
            ui.close_menu();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// File's save-state items; the slot preview is dropped while the
    /// State slot submenu is closed.
    fn state_items(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        let slot = self.states.slot;
        if ui
            .add(
                egui::Button::new(format!("Save state (slot {slot})"))
                    .shortcut_text(Hotkey::SaveState.menu_keys()),
            )
            .on_hover_text("Save the game as it is now into the current slot")
            .clicked()
        {
            requests.push(ToolbarRequest::QuickSave);
            ui.close_menu();
        }
        if ui
            .add(
                egui::Button::new(format!("Load state (slot {slot})"))
                    .shortcut_text(Hotkey::LoadState.menu_keys()),
            )
            .on_hover_text("Go back to the game as saved in the current slot")
            .clicked()
        {
            requests.push(ToolbarRequest::QuickLoad);
            ui.close_menu();
        }
        if ui
            .add_enabled(self.system.is_some(), egui::Button::new("Save states…"))
            .on_hover_text("Every slot for this game, with pictures and save times")
            .clicked()
        {
            self.state_picker.open = true;
            self.state_picker.stale = true;
            ui.close_menu();
        }
        let mut slots_open = false;
        ui.menu_button("State slot", |ui| {
            slots_open = true;
            for slot in 1..=STATE_SLOTS {
                ui.radio_value(&mut self.states.slot, slot, format!("Slot {slot}"))
                    .on_hover_text(format!(
                        "Save ({}) and Load ({}) use this slot",
                        Hotkey::SaveState.keys(),
                        Hotkey::LoadState.keys()
                    ));
            }
            ui.separator();
            self.show_state_preview(ui);
        });
        if !slots_open {
            self.states.preview = None;
            self.states.preview_texture = None;
        }
        if ui
            .button("Save state as…")
            .on_hover_text("Save the game to a file of your choice")
            .clicked()
        {
            ui.close_menu();
            requests.push(ToolbarRequest::SaveStateDialog);
        }
        if ui
            .button("Load state…")
            .on_hover_text("Load a save state from a file")
            .clicked()
        {
            ui.close_menu();
            requests.push(ToolbarRequest::LoadStateDialog);
        }
    }

    /// Emulation: run control, speed, patches, cheats and startup options.
    fn emulation_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        if ui
            .add(
                egui::Button::new(if self.running { "Pause" } else { "Resume" })
                    .shortcut_text(Hotkey::RunPause.menu_keys()),
            )
            .on_hover_text("Stop or continue the emulation")
            .clicked()
        {
            requests.push(ToolbarRequest::Toggle);
            ui.close_menu();
        }
        if ui
            .add(egui::Button::new("Reset").shortcut_text(Hotkey::Reset.menu_keys()))
            .on_hover_text("Restart the console, like its reset button (memory is kept)")
            .clicked()
        {
            requests.push(ToolbarRequest::Reset);
            ui.close_menu();
        }
        if self.settings.developer_mode
            && ui
                .add(egui::Button::new("Step instruction").shortcut_text(Hotkey::Step.menu_keys()))
                .on_hover_text("Run one CPU instruction, then pause")
                .clicked()
        {
            requests.push(ToolbarRequest::Step);
            ui.close_menu();
        }
        let history = self.system.as_ref().map_or(0.0, |system| {
            self.states
                .rewind
                .seconds_available(system.frame(), TARGET_FPS)
        });
        if ui
            .add_enabled(
                self.states.rewind.len() > 0,
                egui::Button::new(format!("Rewind ({history:.0} s kept)"))
                    .shortcut_text(Hotkey::Rewind.menu_keys()),
            )
            .on_hover_text(format!(
                "Step back to an earlier moment; hold {} to keep going back \
                 (with keyboard typing off)",
                Hotkey::Rewind.key().name()
            ))
            .on_disabled_hover_text("Nothing to rewind yet")
            .clicked()
        {
            requests.push(ToolbarRequest::Rewind);
            ui.close_menu();
        }
        ui.separator();
        let cart_loaded = self
            .system
            .as_ref()
            .is_some_and(|system| system.bus().carts()[0].is_some());
        if ui
            .add_enabled(cart_loaded, egui::Button::new("Launch cartridge"))
            .on_hover_text("On the BIOS main menu, hold the Cartridge icon for one second")
            .on_disabled_hover_text("Insert a cartridge into slot 1 to launch it")
            .clicked()
        {
            requests.push(ToolbarRequest::LaunchCart);
            ui.close_menu();
        }
        if ui
            .add_enabled(cart_loaded, egui::Button::new("Boot into game"))
            .on_hover_text(
                "Restart the console and skip straight past the BIOS boot and menu into the slot 1 cartridge",
            )
            .on_disabled_hover_text("Insert a cartridge into slot 1 to boot into it")
            .clicked()
        {
            requests.push(ToolbarRequest::BootIntoGame);
            ui.close_menu();
        }
        ui.separator();
        let overclock = self.effective_overclock();
        let patch_overclock = self.system.as_ref().and_then(System::patch_overclock);
        ui.menu_button(
            if overclock == OVERCLOCK_STOCK {
                "Speed".to_owned()
            } else {
                format!("Speed ({})", overclock_label(overclock))
            },
            |ui| self.speed_menu(ui, overclock, patch_overclock, requests),
        );
        ui.menu_button("Patches", |ui| self.patches_menu(ui, requests));
        ui.menu_button("Cheats", |ui| self.cheats_menu(ui, requests));
        ui.separator();
        let mut changed = ui
            .checkbox(
                &mut self.settings.auto_load,
                "Auto-load last cartridge at startup",
            )
            .on_hover_text("When off, a cartridge prompt is shown at startup")
            .changed();
        if ui
            .checkbox(&mut self.settings.auto_launch, "Auto-launch cartridge")
            .on_hover_text(
                "After inserting a slot 1 cartridge, select it on the BIOS menu automatically",
            )
            .changed()
        {
            changed = true;
            if !self.settings.auto_launch {
                self.carts.auto_launch = None;
                self.carts.fast_launch = false;
            }
        }
        changed |= ui
            .checkbox(
                &mut self.settings.pause_in_background,
                "Pause in background",
            )
            .on_hover_text("Pause while the window is not active, and carry on when you come back")
            .changed();
        if changed {
            requests.push(ToolbarRequest::SaveSettings);
        }
        let mut disable_auto_power_off = self.settings.disable_auto_power_off;
        if ui
            .checkbox(&mut disable_auto_power_off, "Disable BIOS auto power-off")
            .on_hover_text(
                "Prevents the verified BIOS from powering off after inactivity. \
                 If the console is already off, press Power to wake it.",
            )
            .changed()
        {
            requests.push(ToolbarRequest::SetAutoPowerOffDisabled(
                disable_auto_power_off,
            ));
        }
        if self.settings.disable_auto_power_off
            && self
                .system
                .as_ref()
                .is_some_and(|system| !system.auto_power_off_disable_supported())
        {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "This setting requires the known internal and external BIOS ROMs.",
            );
        }
    }

    /// Input: key bindings and keyboard typing.
    fn input_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        if ui
            .button("Controls…")
            .on_hover_text("Choose the keys and controller buttons for the console")
            .clicked()
        {
            ui.close_menu();
            requests.push(ToolbarRequest::ToggleControls);
        }
        let mut typing = self.settings.keyboard_typing;
        if ui
            .checkbox(&mut typing, Hotkey::Typing.hint("Keyboard typing"))
            .on_hover_text(
                "Type on the cartridge's on-screen keyboard with the PC keyboard; \
                 the keyboard opens itself when needed. Arrow keys still move.",
            )
            .changed()
        {
            requests.push(ToolbarRequest::ToggleKeyboardTyping);
        }
    }

    /// Tools: the Colourizer, the link-port devices and Developer mode with
    /// its inspection tools.
    fn tools_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, requests: &mut Requests) {
        let has_cart = self
            .system
            .as_ref()
            .is_some_and(|system| system.bus().carts().iter().any(Option::is_some));
        if ui
            .add_enabled(
                has_cart,
                egui::Button::new("Colourize…").shortcut_text(Hotkey::Colourize.menu_keys()),
            )
            .on_hover_text("Paint colours onto the game and save them for this cartridge")
            .on_disabled_hover_text("Insert a cartridge to colourize it")
            .clicked()
        {
            ui.close_menu();
            self.colourizer.open(ctx);
        }
        if ui
            .add_enabled(self.system.is_some(), egui::Button::new("Web Link PC…"))
            .on_hover_text("Play the PC at the other end of the link cable for Tiger Web Link")
            .on_disabled_hover_text("Load a BIOS to use the link cable")
            .clicked()
        {
            ui.close_menu();
            // One device on the link cable at a time.
            self.modem.close();
            self.web_link.open = true;
        }
        if ui
            .add_enabled(self.system.is_some(), egui::Button::new("Modem…"))
            .on_hover_text(
                "Plug a modem into the link port for Game.com Internet; a mock online service answers every number",
            )
            .on_disabled_hover_text("Load a BIOS to use the link cable")
            .clicked()
        {
            ui.close_menu();
            self.web_link.close();
            self.modem.open = true;
        }
        ui.separator();
        let mut developer = self.settings.developer_mode;
        if ui
            .checkbox(&mut developer, "Developer mode")
            .on_hover_text(
                "Show the debugger panel, the cartridge slots, the run controls and the \
                 inspection tools (Memory, Graphics, CPU Profiler)",
            )
            .changed()
        {
            requests.push(ToolbarRequest::SetDeveloperMode(developer));
        }
        if !self.settings.developer_mode {
            return;
        }
        if ui
            .add_enabled(self.system.is_some(), egui::Button::new("Memory…"))
            .on_disabled_hover_text("Load a BIOS to inspect memory")
            .clicked()
        {
            ui.close_menu();
            if self.debugger.memory.open {
                ctx.send_viewport_cmd_to(memory_viewport_id(), egui::ViewportCommand::Focus);
            }
            self.debugger.memory.open = true;
        }
        if ui
            .add_enabled(self.system.is_some(), egui::Button::new("Graphics…"))
            .on_disabled_hover_text("Load a BIOS to inspect graphics")
            .clicked()
        {
            ui.close_menu();
            self.debugger.graphics.open(ctx);
        }
        if ui
            .add_enabled(self.system.is_some(), egui::Button::new("CPU Profiler…"))
            .on_hover_text("Live view of where the emulated CPU spends its time")
            .on_disabled_hover_text("Load a BIOS to profile the CPU")
            .clicked()
        {
            ui.close_menu();
            self.debugger.cpu.open = true;
        }
    }

    /// Video: fullscreen, scaling, palette, colour, the touch grid and the
    /// app theme.
    fn video_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        let fullscreen = self.fullscreen.on;
        if ui
            .add(
                egui::Button::new("Fullscreen")
                    .selected(fullscreen)
                    .shortcut_text(Hotkey::Fullscreen.menu_keys()),
            )
            .on_hover_text(format!(
                "Borderless fullscreen; {} switches it, {} leaves it",
                Hotkey::Fullscreen.keys(),
                Hotkey::LeaveFullscreen.keys()
            ))
            .clicked()
        {
            requests.push(ToolbarRequest::SetFullscreen(!fullscreen));
            ui.close_menu();
        }
        ui.menu_button("Scaling", |ui| {
            for scaling in ScreenScaling::ALL {
                if ui
                    .radio_value(&mut self.settings.scaling, scaling, scaling.label())
                    .on_hover_text(scaling.hint())
                    .clicked()
                {
                    requests.push(ToolbarRequest::SaveSettings);
                    ui.close_menu();
                }
            }
        })
        .response
        .on_hover_text("How the game screen fills the window");
        ui.menu_button("Filter", |ui| {
            for filter in ScreenFilter::ALL {
                if ui
                    .radio_value(&mut self.settings.screen_filter, filter, filter.label())
                    .on_hover_text(filter.hint())
                    .clicked()
                {
                    requests.push(ToolbarRequest::SaveSettings);
                    ui.close_menu();
                }
            }
        })
        .response
        .on_hover_text("How the game screen's pixels are smoothed when scaled up");
        ui.menu_button("Picture", |ui| {
            if picture_menu(ui, &mut self.settings.picture) {
                requests.push(ToolbarRequest::SaveSettings);
            }
        })
        .response
        .on_hover_text("Brightness, contrast and gamma of the game screen (not screenshots)");
        ui.menu_button("LCD effects", |ui| {
            if ui
                .checkbox(&mut self.settings.lcd_grid, "Pixel grid")
                .on_hover_text(
                    "Thin light lines between pixels, where the unlit panel shows through. \
                     Shown from 3x size up.",
                )
                .changed()
            {
                requests.push(ToolbarRequest::SaveSettings);
            }
            ui.separator();
            for ghosting in Ghosting::ALL {
                if ui
                    .radio_value(&mut self.settings.lcd_ghosting, ghosting, ghosting.label())
                    .on_hover_text(ghosting.hint())
                    .clicked()
                {
                    requests.push(ToolbarRequest::SaveSettings);
                    ui.close_menu();
                }
            }
        })
        .response
        .on_hover_text("Make the screen look like the real LCD (not screenshots)");
        if ui
            .checkbox(&mut self.settings.device_frame, "Device frame")
            .on_hover_text("Draw a handheld around the screen; the stylus still uses the screen")
            .changed()
        {
            requests.push(ToolbarRequest::SaveSettings);
        }
        if ui
            .checkbox(&mut self.settings.transitions, "Smooth transitions")
            .on_hover_text(
                "Fade between palettes, colours and picture settings, and on reset or \
                 state load; ease the screen into a new scaling or frame",
            )
            .changed()
        {
            requests.push(ToolbarRequest::SaveSettings);
        }
        ui.separator();
        if ui
            .checkbox(
                &mut self.settings.show_touch_grid,
                Hotkey::TouchGrid.hint("Show touch grid"),
            )
            .on_hover_text("Overlay the 13×10 stylus grid on the game screen")
            .changed()
        {
            requests.push(ToolbarRequest::SaveSettings);
        }
        if ui
            .checkbox(&mut self.settings.bios_colour, "BIOS colour")
            .on_hover_text(
                "Colour verified startup-logo and main-menu scenes for the known BIOS. \
                 Other screens keep the original LCD palette.",
            )
            .changed()
        {
            requests.push(ToolbarRequest::SaveSettings);
        }
        if ui
            .checkbox(&mut self.settings.colour_packs, "Colour packs")
            .on_hover_text(
                "Colour cartridges that have a colour pack. Make or edit one with \
                 Tools > Colourize...",
            )
            .changed()
        {
            requests.push(ToolbarRequest::SaveSettings);
        }
        let settings = &mut *self.settings;
        let mut edit = false;
        ui.menu_button("Palette", |ui| {
            let (changed, open_editor) =
                palettes::menu(ui, &mut settings.palette, &settings.custom_palettes);
            if changed {
                requests.push(ToolbarRequest::PaletteChanged);
            }
            edit = open_editor;
        })
        .response
        .on_hover_text(
            "Colours of the screen's shades where no colour pack or BIOS colour applies",
        );
        if edit {
            self.palette_editor.open = true;
        }
        ui.menu_button("Theme", |ui| {
            if let Some(choice) = theme::menu(ui, self.settings.theme) {
                requests.push(ToolbarRequest::SetTheme(choice));
                ui.close_menu();
            }
        })
        .response
        .on_hover_text("Colours of the app's own windows and menus (not the game screen)");
        if self.settings.bios_colour {
            if self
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
    }

    fn audio_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        if ui
            .checkbox(&mut self.audio.muted, "Mute")
            .on_hover_text("Silence the emulator")
            .changed()
        {
            self.settings.muted = self.audio.muted;
            requests.push(ToolbarRequest::SaveSettings);
        }
        let volume = ui
            .add(egui::Slider::new(&mut self.audio.volume, 0.0..=1.0).text("Volume"))
            .on_hover_text("How loud the game plays");
        // Saved when the drag ends (or on a click or key change), not per step.
        if volume.drag_stopped() || volume.changed() && !volume.dragged() {
            self.settings.volume = (self.audio.volume * 100.0).round() as u8;
            requests.push(ToolbarRequest::SaveSettings);
        }
        let mut smooth = self.settings.smooth_sample_starts;
        if ui
            .checkbox(&mut smooth, "Smooth sample starts")
            .on_hover_text(
                "Fade in digitised sounds over 3 ms. Many start far \
                 from silence and pop, as they do on hardware.",
            )
            .changed()
        {
            requests.push(ToolbarRequest::SetSmoothSampleStarts(smooth));
        }
        ui.separator();
        ui.label("Output");
        for profile in gc_host::audio_output::OutputProfile::ALL {
            if ui
                .radio(self.settings.audio_profile == profile, profile.label())
                .on_hover_text(profile.description())
                .clicked()
            {
                requests.push(ToolbarRequest::SetAudioProfile(profile));
            }
        }
        ui.separator();
        ui.label("SG2 noise is experimental (unverified feedback circuit).");
        if let Some(error) = &self.audio.error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        if ui
            .button("Restart audio device")
            .on_hover_text("Reconnect to the sound output, after changing speakers or headphones")
            .clicked()
        {
            requests.push(ToolbarRequest::RestartAudio);
        }
    }

    fn speed_menu(
        &mut self,
        ui: &mut egui::Ui,
        overclock: u32,
        patch_overclock: Option<u32>,
        requests: &mut Requests,
    ) {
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
        if let Some(warning) = self.overclock_warning() {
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
            requests.push(ToolbarRequest::SetOverclock(OVERCLOCK_STOCK));
            ui.close_menu();
        }
        ui.separator();
        let mut dma_timing = self.settings.dma_timing;
        if ui
            .checkbox(&mut dma_timing, "Real-hardware DMA timing")
            .on_hover_text(
                "Gives each graphics transfer an estimated hardware duration instead \
                 of finishing it instantly (as MAME does). Graphics-heavy games such \
                 as Batman and Robin then run at their real speed. A higher CPU \
                 speed also shortens transfers.",
            )
            .changed()
        {
            requests.push(ToolbarRequest::SetDmaTiming(dma_timing));
        }
    }

    /// The patches for the inserted cartridges, as checkboxes.
    fn patches_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        let mut available: Vec<&'static Patch> = Vec::new();
        if let Some(system) = &self.system {
            for cart in system.bus().carts().iter().flatten() {
                for patch in self.patch_set.available(cart) {
                    if !available.iter().any(|p| p.id == patch.id) {
                        available.push(patch);
                    }
                }
            }
        }
        if available.is_empty() {
            ui.label("No patches for the inserted cartridges");
        }
        if let Some(error) = &self.patch_files_error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        for patch in available {
            let mut enabled = self.settings.patch_enabled(patch);
            let mut label = patch.name.to_owned();
            if patch.experimental {
                label.push_str(" (experimental)");
            }
            if !gc_enhance::patches::is_builtin(patch) {
                label.push_str(" (from file)");
            }
            let effect = if patch.changes_rom() {
                "Edits ROM bytes in memory (the file is untouched); toggling power-cycles the machine and save states are kept separate."
            } else if patch.runtime {
                "Changes emulator behavior only; the ROM is untouched and the patch will not work in other emulators."
            } else {
                "Display only; takes effect immediately."
            };
            if ui
                .checkbox(&mut enabled, label)
                .on_hover_text(format!("{}\n\n{}\n\n{effect}", patch.id, patch.description))
                .changed()
            {
                requests.push(ToolbarRequest::Cart(CartAction::SetPatch(patch, enabled)));
                ui.close_menu();
            }
        }
    }

    /// The cheats for the inserted cartridges, as checkboxes.
    fn cheats_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        if let Ok(path) = &self.cheats.path {
            ui.label(format!("Definitions: {}", path.display()));
        }
        if let Some(system) = &self.system {
            for (slot, cart) in system.bus().carts().iter().enumerate() {
                if let Some(cart) = cart {
                    ui.label(format!(
                        "Slot {}: original CRC32 {:08X}, size {:X} hex",
                        slot + 1,
                        cart.original_crc,
                        cart.file_size
                    ));
                }
            }
        }
        ui.label("Cheats are off by default and apply only while cartridge code runs.");
        if let Some(error) = &self.cheats.error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        if ui
            .button("Reload cheats")
            .on_hover_text("Read the cheat files again, after editing them")
            .clicked()
        {
            requests.push(ToolbarRequest::Cart(CartAction::ReloadCheats));
            ui.close_menu();
        }
        ui.separator();
        let mut available = false;
        for (index, cheat) in self.cheats.iter().enumerate() {
            let matches_cart = self.system.as_ref().is_some_and(|system| {
                system.bus().carts().iter().flatten().any(|cart| {
                    cart.original_crc == cheat.definition.cart_crc
                        && cart.file_size == cheat.definition.cart_size
                })
            });
            if !matches_cart {
                continue;
            }
            available = true;
            let mut enabled = cheat.enabled;
            if ui
                .checkbox(&mut enabled, &cheat.definition.name)
                .on_hover_text(format!(
                    "{}\nFreeze {:04X} at {:02X}",
                    cheat.definition.id, cheat.definition.address, cheat.definition.value
                ))
                .changed()
            {
                requests.push(ToolbarRequest::Cart(CartAction::SetCheat(index, enabled)));
            }
        }
        if !available {
            ui.label("No cheats defined for the inserted cartridges");
        }
    }

    /// Run, step, reset and cartridge launch.
    fn run_controls(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        if ui
            .button(if self.running { "Pause" } else { "Run" })
            .on_hover_text(Hotkey::RunPause.hint("Run or pause the emulation"))
            .clicked()
        {
            requests.push(ToolbarRequest::Toggle);
        }
        if ui
            .button("Step")
            .on_hover_text(Hotkey::Step.hint("Run one CPU instruction"))
            .clicked()
        {
            requests.push(ToolbarRequest::Step);
        }
        if ui
            .button("Reset")
            .on_hover_text(Hotkey::Reset.hint("Restart the console"))
            .clicked()
        {
            requests.push(ToolbarRequest::Reset);
        }
        let cart_loaded = self
            .system
            .as_ref()
            .is_some_and(|system| system.bus().carts()[0].is_some());
        if ui
            .add_enabled(cart_loaded, egui::Button::new("Launch cart"))
            .on_hover_text("On the BIOS main menu, hold the Cartridge icon for one second")
            .on_disabled_hover_text("Insert a cartridge into slot 1 to launch it")
            .clicked()
        {
            requests.push(ToolbarRequest::LaunchCart);
        }
        if ui
            .add_enabled(cart_loaded, egui::Button::new("Boot into game"))
            .on_hover_text(
                "Restart the console and skip straight past the BIOS boot and menu into the slot 1 cartridge",
            )
            .on_disabled_hover_text("Insert a cartridge into slot 1 to boot into it")
            .clicked()
        {
            requests.push(ToolbarRequest::BootIntoGame);
        }
    }

    /// The emulated and UI frame rates, shown at the right of the status bar.
    pub(crate) fn fps_readout(&self, ui: &mut egui::Ui) {
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!(
                    "Emu {:5.1} FPS ({:3.0}%)  UI {:5.1} FPS",
                    self.emu_fps.fps,
                    self.emu_fps.fps / TARGET_FPS * 100.0,
                    self.ui_fps.fps
                ))
                .monospace(),
            )
            .extend(),
        )
        .on_hover_text(
            "Emulated Game.com frames per second (target 59.73) and UI repaints per second",
        );
    }

    /// Applies a toolbar request other than run control and cartridge actions.
    pub(crate) fn apply_toolbar_request(&mut self, ctx: &egui::Context, request: ToolbarRequest) {
        match request {
            ToolbarRequest::Toggle
            | ToolbarRequest::Step
            | ToolbarRequest::Reset
            | ToolbarRequest::Cart(_) => unreachable!("handled by update_ui"),
            ToolbarRequest::SaveSettings => self.save_settings(),
            ToolbarRequest::LoadBiosDialog => self.load_bios_dialog(),
            ToolbarRequest::LoadBiosFromEnv => self.load_bios_from_env(),
            ToolbarRequest::ToggleControls => self.set_controls_open(!self.controls.open, ctx),
            ToolbarRequest::SetAutoPowerOffDisabled(disabled) => {
                self.set_auto_power_off_disabled(disabled)
            }
            ToolbarRequest::SetSmoothSampleStarts(smooth) => self.set_smooth_sample_starts(smooth),
            ToolbarRequest::SetAudioProfile(profile) => self.set_audio_profile(profile),
            ToolbarRequest::RestartAudio => self.open_audio(),
            ToolbarRequest::SetOverclock(percent) => self.set_overclock(percent),
            ToolbarRequest::SetDmaTiming(enabled) => self.set_dma_timing(enabled),
            ToolbarRequest::ToggleKeyboardTyping => self.toggle_keyboard_typing(),
            ToolbarRequest::QuickSave => self.quick_save(),
            ToolbarRequest::QuickLoad => self.quick_load(),
            ToolbarRequest::Rewind => self.rewind(),
            ToolbarRequest::SaveStateDialog => self.save_state_dialog(),
            ToolbarRequest::LoadStateDialog => self.load_state_dialog(),
            ToolbarRequest::LaunchCart => {
                self.carts.auto_launch = None;
                self.carts.fast_launch = false;
                self.cartridge_tap.start();
                self.running = true;
                self.next_frame_at = Instant::now();
                self.status = "Selecting Cartridge on the BIOS menu".to_owned();
            }
            ToolbarRequest::BootIntoGame => self.boot_into_game(),
            ToolbarRequest::PaletteChanged => {
                self.apply_palette();
                self.save_settings();
            }
            ToolbarRequest::SetTheme(choice) => {
                self.settings.theme = choice;
                theme::set_choice(ctx, choice);
                self.save_settings();
            }
            ToolbarRequest::SetDeveloperMode(enabled) => self.set_developer_mode(enabled),
            ToolbarRequest::SetFullscreen(on) => self.fullscreen.set(ctx, on),
            ToolbarRequest::ToggleLibrary => self.toggle_library(),
        }
    }

    /// Shows or hides the debugger panel, cartridge slots, run controls and
    /// inspection tools. Turning it off closes the inspection windows.
    pub(crate) fn set_developer_mode(&mut self, enabled: bool) {
        self.settings.developer_mode = enabled;
        if !enabled {
            self.debugger.memory.close();
            self.debugger.graphics.close();
            self.debugger.cpu.open = false;
            // Breakpoints and write-watches would otherwise keep stopping the
            // game with no way to see or clear them.
            if let Some(system) = &mut self.system {
                system.breakpoints_mut().clear();
                system.set_write_watches(Vec::new());
                system.set_profiling(false);
            }
        }
        self.save_settings();
    }

    fn help_menu(&mut self, ui: &mut egui::Ui) {
        if ui
            .button(format!(
                "{}  Welcome guide",
                egui_phosphor::regular::HAND_WAVING
            ))
            .on_hover_text("Set up the BIOS, your games folder and the controls")
            .clicked()
        {
            self.open_welcome();
            ui.close_menu();
        }
        if ui
            .button(format!(
                "{}  Keyboard shortcuts",
                egui_phosphor::regular::KEYBOARD
            ))
            .on_hover_text("Every shortcut and the controls as bound now, ready to print")
            .clicked()
        {
            self.hotkeys.open = true;
            ui.close_menu();
        }
        if ui
            .button(format!(
                "{}  About {}",
                egui_phosphor::regular::INFO,
                about::APP_NAME
            ))
            .on_hover_text("Version, credits and licences")
            .clicked()
        {
            self.about.open = true;
            ui.close_menu();
        }
    }
}

/// Video > Picture: brightness, contrast and gamma sliders and a reset.
/// Returns whether to save the settings: when a drag ends, or on a click,
/// key change or reset, not on every step of a drag.
fn picture_menu(ui: &mut egui::Ui, picture: &mut PictureAdjust) -> bool {
    let mut save = false;
    let mut slider = |ui: &mut egui::Ui, slider: egui::Slider, hint: &str| {
        let response = ui.add(slider).on_hover_text(hint);
        save |= response.drag_stopped() || response.changed() && !response.dragged();
    };
    slider(
        ui,
        egui::Slider::new(&mut picture.brightness, PictureAdjust::BRIGHTNESS).text("Brightness"),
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
    save
}
