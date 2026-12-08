//! The menu bar (File, Emulation, Video, Audio, Input, Tools, Help) and,
//! in Developer mode, the run controls. The FPS monitor is in the status bar.

use super::*;
use crate::fullscreen::Chrome;
use crate::hotkeys::Hotkey;
use crate::preferences::Page;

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
    /// Preferences > General > Theme chose another theme.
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
        let audio_label = if self.session.audio.error.is_some() {
            "Audio (!)"
        } else {
            "Audio"
        };
        let frame = egui::Frame::side_top_panel(&ctx.style()).fill(band);
        let chrome = self.display.chrome;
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
                self.session.system.is_some(),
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
                self.session.system.is_some(),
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
                self.session.system.is_some(),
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
                    .add_enabled(self.session.system.is_some(), egui::Button::new(cart.file_name()))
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
                .session.system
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
            .add(egui::Button::new("Preferences…").shortcut_text(Hotkey::Preferences.menu_keys()))
            .on_hover_text("Every setting in one window")
            .clicked()
        {
            self.open_preferences(None);
            ui.close_menu();
        }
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
        let slot = self.session.states.slot;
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
            .add_enabled(self.session.system.is_some(), egui::Button::new("Save states…"))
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
                ui.radio_value(&mut self.session.states.slot, slot, format!("Slot {slot}"))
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
            self.session.states.preview = None;
            self.session.states.preview_texture = None;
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

    /// Emulation: run control, speed, patches, cheats and pausing in the
    /// background; the startup options are in Preferences.
    fn emulation_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        if ui
            .add(
                egui::Button::new(if self.session.running { "Pause" } else { "Resume" })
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
        let history = self.session.system.as_ref().map_or(0.0, |system| {
            self.session.states
                .rewind
                .seconds_available(system.frame(), TARGET_FPS)
        });
        if ui
            .add_enabled(
                self.session.states.rewind.len() > 0,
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
            .session.system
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
        ui.menu_button(
            if overclock == OVERCLOCK_STOCK {
                "Speed".to_owned()
            } else {
                format!("Speed ({})", overclock_label(overclock))
            },
            |ui| self.speed_menu(ui, requests),
        );
        ui.menu_button("Patches", |ui| self.patches_menu(ui, requests));
        ui.menu_button("Cheats", |ui| self.cheats_menu(ui, requests));
        ui.separator();
        self.pause_in_background_setting(ui, requests);
        self.more_settings(ui, "Startup and more…", Page::General);
    }

    /// Input: key bindings and keyboard typing.
    fn input_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        if self.controls_button(ui, requests) {
            ui.close_menu();
        }
        self.keyboard_typing_setting(ui, requests);
    }

    /// Tools: the Colourizer, the link-port devices and Developer mode with
    /// its inspection tools.
    fn tools_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, requests: &mut Requests) {
        let has_cart = self
            .session.system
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
            .add_enabled(self.session.system.is_some(), egui::Button::new("Web Link PC…"))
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
            .add_enabled(self.session.system.is_some(), egui::Button::new("Modem…"))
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
        self.developer_mode_setting(ui, requests);
        if !self.settings.developer_mode {
            return;
        }
        if ui
            .add_enabled(self.session.system.is_some(), egui::Button::new("Memory…"))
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
            .add_enabled(self.session.system.is_some(), egui::Button::new("Graphics…"))
            .on_disabled_hover_text("Load a BIOS to inspect graphics")
            .clicked()
        {
            ui.close_menu();
            self.debugger.graphics.open(ctx);
        }
        if ui
            .add_enabled(self.session.system.is_some(), egui::Button::new("CPU Profiler…"))
            .on_hover_text("Live view of where the emulated CPU spends its time")
            .on_disabled_hover_text("Load a BIOS to profile the CPU")
            .clicked()
        {
            ui.close_menu();
            self.debugger.cpu.open = true;
        }
    }

    /// Video: the most-used screen settings; the rest (and the app theme)
    /// are in Preferences.
    fn video_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        let fullscreen = self.display.fullscreen.on;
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
            if self.scaling_setting(ui, requests) {
                ui.close_menu();
            }
        })
        .response
        .on_hover_text("How the game screen fills the window");
        ui.menu_button("Filter", |ui| {
            if self.filter_setting(ui, requests) {
                ui.close_menu();
            }
        })
        .response
        .on_hover_text("How the game screen's pixels are smoothed when scaled up");
        ui.menu_button("Picture", |ui| {
            self.picture_setting(ui, requests);
        })
        .response
        .on_hover_text("Brightness, contrast and gamma of the game screen (not screenshots)");
        ui.menu_button("LCD effects", |ui| {
            self.lcd_grid_setting(ui, requests);
            ui.separator();
            if self.ghosting_setting(ui, requests) {
                ui.close_menu();
            }
        })
        .response
        .on_hover_text("Make the screen look like the real LCD (not screenshots)");
        self.device_frame_setting(ui, requests);
        ui.separator();
        self.touch_grid_setting(ui, requests);
        self.colour_packs_setting(ui, requests);
        ui.menu_button("Palette", |ui| {
            self.palette_setting(ui, requests);
        })
        .response
        .on_hover_text(
            "Colours of the screen's shades where no colour pack or BIOS colour applies",
        );
        ui.separator();
        self.more_settings(ui, "More video settings…", Page::Video);
    }

    /// Audio: mute and volume, and the device error with a way to restart
    /// it; the rest is in Preferences.
    fn audio_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        self.mute_setting(ui, requests);
        self.volume_setting(ui, requests);
        if let Some(error) = &self.session.audio.error {
            ui.separator();
            ui.colored_label(ui.visuals().warn_fg_color, error);
            if ui
                .button("Restart audio device")
                .on_hover_text(
                    "Reconnect to the sound output, after changing speakers or headphones",
                )
                .clicked()
            {
                requests.push(ToolbarRequest::RestartAudio);
                ui.close_menu();
            }
        }
        ui.separator();
        self.more_settings(ui, "More audio settings…", Page::Audio);
    }

    /// The last item of a menu: its page of Preferences, for the settings the
    /// menu leaves out.
    fn more_settings(&mut self, ui: &mut egui::Ui, label: &str, page: Page) {
        if ui
            .button(label)
            .on_hover_text(format!("Open the {} page of Preferences", page.label()))
            .clicked()
        {
            self.open_preferences(Some(page));
            ui.close_menu();
        }
    }

    fn speed_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        if self.cpu_speed_setting(ui, requests) {
            ui.close_menu();
        }
        ui.separator();
        self.dma_timing_setting(ui, requests);
    }

    /// The patches for the inserted cartridges, as checkboxes.
    fn patches_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        let mut available: Vec<&'static Patch> = Vec::new();
        if let Some(system) = &self.session.system {
            for cart in system.bus().carts().iter().flatten() {
                for patch in self.session.patch_set.available(cart) {
                    if !available.iter().any(|p| p.id == patch.id) {
                        available.push(patch);
                    }
                }
            }
        }
        if available.is_empty() {
            ui.label("No patches for the inserted cartridges");
        }
        if let Some(error) = &self.session.patch_files_error {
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
        if let Ok(path) = &self.session.cheats.path {
            ui.label(format!("Definitions: {}", path.display()));
        }
        if let Some(system) = &self.session.system {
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
        if let Some(error) = &self.session.cheats.error {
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
        for (index, cheat) in self.session.cheats.iter().enumerate() {
            let matches_cart = self.session.system.as_ref().is_some_and(|system| {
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
            .button(if self.session.running { "Pause" } else { "Run" })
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
            .session.system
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
                    self.session.emu_fps.fps,
                    self.session.emu_fps.fps / TARGET_FPS * 100.0,
                    self.display.ui_fps.fps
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
            ToolbarRequest::ToggleControls => self.set_controls_open(!self.input.controls.open, ctx),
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
                self.session.carts.auto_launch = None;
                self.session.carts.fast_launch = false;
                self.session.cartridge_tap.start();
                self.session.running = true;
                self.session.next_frame_at = Instant::now();
                self.session.status = "Selecting Cartridge on the BIOS menu".to_owned();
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
            ToolbarRequest::SetFullscreen(on) => self.display.fullscreen.set(ctx, on),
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
            if let Some(system) = &mut self.session.system {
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
