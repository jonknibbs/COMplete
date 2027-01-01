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
    UseOpenBios,
    ToggleControls,
    SetAutoPowerOffDisabled(bool),
    SetSound(crate::sound::SoundSettings),
    RestartAudio,
    SetOverclock(u32),
    SetDmaTiming(bool),
    ToggleKeyboardTyping,
    QuickSave,
    QuickLoad,
    Rewind,
    ToggleFastForward,
    ToggleSlowMotion,
    /// Pause and run one frame.
    FrameAdvance,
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
    /// Video > Palette > Edit palettes… (or the Preferences Video page).
    EditPalettes,
    /// Preferences > Paths > Games > Choose folder….
    ChooseGamesFolder,
    /// The games folder setting changed (Preferences > Paths > Restore
    /// defaults): an open library shows the new folder.
    GamesFolderChanged,
}

pub(crate) type Requests = Vec<ToolbarRequest>;

/// The emulated (`emu`) and UI (`ui_rate`) frame rates, shown at the right
/// of the status bar; `synced` is the refreshes per frame while display sync
/// is in effect.
pub(crate) fn fps_readout(
    ui: &mut egui::Ui,
    emu: &FpsCounter,
    ui_rate: &FpsCounter,
    synced: Option<u32>,
) {
    let sync = match synced {
        Some(1) => "\nSynced to the display: one frame each refresh".to_owned(),
        Some(n) => format!("\nSynced to the display: one frame every {n} refreshes"),
        None => String::new(),
    };
    ui.add(
        egui::Label::new(
            egui::RichText::new(format!(
                "Emu {:5.1} FPS ({:3.0}%)  UI {:5.1} FPS",
                emu.fps,
                emu.fps / TARGET_FPS * 100.0,
                ui_rate.fps
            ))
            .monospace(),
        )
        .extend(),
    )
    .on_hover_text(format!(
        "Emulated Game.com frames per second (target 59.73) and UI repaints per second{sync}"
    ));
}

impl DesktopApp {
    /// The menu bar, drawn as `chrome` says; `fullscreen` is whether the
    /// window is fullscreen now.
    pub(crate) fn show_toolbar(
        &mut self,
        ctx: &egui::Context,
        chrome: Chrome,
        fullscreen: bool,
    ) -> Requests {
        let mut requests = Requests::new();
        // One band in the button colour: buttons blend in at rest and show
        // only on hover (docs/ux-design.md, "Toolbar").
        let band = ctx.style().visuals.widgets.inactive.weak_bg_fill;
        let overclock = self.session.effective_overclock(self.settings.overclock);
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
        let contents = |ui: &mut egui::Ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.bg_fill = band;
            widgets.inactive.weak_bg_fill = band;
            ui.horizontal_wrapped(|ui| {
                ui.menu_button("File", |ui| self.file_menu(ui, &mut requests));
                ui.menu_button(emulation_label, |ui| self.emulation_menu(ui, &mut requests));
                ui.menu_button("Video", |ui| self.video_menu(ui, &mut requests, fullscreen));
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
        let system = self.session.system.as_ref();
        let inserted = [0, 1].map(|slot| system.is_some_and(|system| system.bus().carts()[slot].is_some()));
        cart_items(
            ui,
            CartMenu {
                has_system: system.is_some(),
                library_open: self.library.open,
                recent: &self.settings.recent,
                inserted,
            },
            requests,
        );
        ui.separator();
        self.state_items(ui, requests);
        ui.separator();
        bios_menu(ui, requests);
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
            .on_hover_text("Close COMplete")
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
            .add_enabled(
                self.session.system.is_some(),
                egui::Button::new("Save states…"),
            )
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
            self.session.show_state_preview(ui);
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
                egui::Button::new(if self.session.running {
                    "Pause"
                } else {
                    "Resume"
                })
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
        self.rewind_item(ui, requests);
        self.session.speed.menu(
            ui,
            self.settings.game_speed,
            self.game_speed_available(),
            requests,
        );
        ui.separator();
        let cart_loaded = self
            .session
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
        let overclock = self.session.effective_overclock(self.settings.overclock);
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
        self.settings_ctx()
            .pause_in_background_setting(ui, requests);
        self.more_settings(ui, "Startup and more…", Page::General);
    }

    /// Input: key bindings and keyboard typing.
    fn input_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        if self.settings_ctx().controls_button(ui, requests) {
            ui.close_menu();
        }
        self.settings_ctx().keyboard_typing_setting(ui, requests);
    }

    /// Tools: the Colourizer, the link-port devices and Developer mode with
    /// its inspection tools.
    fn tools_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, requests: &mut Requests) {
        let has_cart = self
            .session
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
            .add_enabled(
                self.session.system.is_some(),
                egui::Button::new("Web Link PC…"),
            )
            .on_hover_text("Play the PC at the other end of the link cable for Tiger Web Link")
            .on_disabled_hover_text("Load a BIOS to use the link cable")
            .clicked()
        {
            ui.close_menu();
            // One device on the link cable at a time.
            self.modem.close();
            self.link_play.close();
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
            self.link_play.close();
            self.modem.open = true;
        }
        if ui
            .add_enabled(self.session.system.is_some(), egui::Button::new("Link play…"))
            .on_hover_text(
                "Link to another player's emulator over the network, or to a second console \
                 here, as with a Compete.com cable",
            )
            .on_disabled_hover_text("Load a BIOS to use the link cable")
            .clicked()
        {
            ui.close_menu();
            self.web_link.close();
            self.modem.close();
            self.link_play.open = true;
        }
        ui.separator();
        self.settings_ctx().developer_mode_setting(ui, requests);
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
            .add_enabled(
                self.session.system.is_some(),
                egui::Button::new("Graphics…"),
            )
            .on_disabled_hover_text("Load a BIOS to inspect graphics")
            .clicked()
        {
            ui.close_menu();
            self.debugger.graphics.open(ctx);
        }
        if ui
            .add_enabled(
                self.session.system.is_some(),
                egui::Button::new("CPU Profiler…"),
            )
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
    fn video_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests, fullscreen: bool) {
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
            if self.settings_ctx().scaling_setting(ui, requests) {
                ui.close_menu();
            }
        })
        .response
        .on_hover_text("How the game screen fills the window");
        ui.menu_button("Filter", |ui| {
            if self.settings_ctx().filter_setting(ui, requests) {
                ui.close_menu();
            }
        })
        .response
        .on_hover_text("How the game screen's pixels are smoothed when scaled up");
        ui.menu_button("Picture", |ui| {
            self.settings_ctx().picture_setting(ui, requests);
        })
        .response
        .on_hover_text("Brightness, contrast and gamma of the game screen (not screenshots)");
        ui.menu_button("LCD effects", |ui| {
            self.settings_ctx().lcd_grid_setting(ui, requests);
            ui.separator();
            if self.settings_ctx().ghosting_setting(ui, requests) {
                ui.close_menu();
            }
        })
        .response
        .on_hover_text("Make the screen look like the real LCD (not screenshots)");
        ui.menu_button("Frame pacing", |ui| {
            self.settings_ctx().display_sync_setting(ui, requests);
            self.settings_ctx().frame_blending_setting(ui, requests);
        })
        .response
        .on_hover_text("How frames line up with your display's refresh");
        self.settings_ctx().device_frame_setting(ui, requests);
        ui.separator();
        self.settings_ctx().touch_grid_setting(ui, requests);
        self.settings_ctx().colour_packs_setting(ui, requests);
        ui.menu_button("Palette", |ui| {
            self.settings_ctx().palette_setting(ui, requests);
        })
        .response
        .on_hover_text(
            "Colours of the screen's shades where no colour pack or BIOS colour applies",
        );
        ui.separator();
        self.more_settings(ui, "More video settings…", Page::Video);
    }

    /// Audio: mute, volume and the sound style, and the device error with a
    /// way to restart it; the rest is in Preferences.
    fn audio_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        self.settings_ctx().mute_setting(ui, requests);
        self.settings_ctx().volume_setting(ui, requests);
        ui.separator();
        ui.label("Sound style");
        if self.settings_ctx().sound_style_setting(ui, requests) {
            ui.close_menu();
        }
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

    /// Emulation > Rewind, with how much history is kept.
    fn rewind_item(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        let history = self.session.system.as_ref().map_or(0.0, |system| {
            self.session
                .states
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
    }

    fn speed_menu(&mut self, ui: &mut egui::Ui, requests: &mut Requests) {
        if self.settings_ctx().cpu_speed_setting(ui, requests) {
            ui.close_menu();
        }
        ui.separator();
        self.settings_ctx().dma_timing_setting(ui, requests);
        ui.separator();
        self.settings_ctx().game_speed_setting(ui, requests);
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
            let effect = match (patch.changes_rom(), patch.runtime) {
                (true, false) => "Edits ROM bytes in memory (the file is untouched); toggling power-cycles the machine and save states are kept separate.",
                (true, true) => "Edits ROM bytes in memory (the file is untouched); toggling power-cycles the machine and save states are kept separate. Also changes emulator behavior, so the patch will not work in other emulators.",
                (false, true) => "Changes emulator behavior only; the ROM is untouched and the patch will not work in other emulators.",
                (false, false) => "Display only; takes effect immediately.",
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
                    "{}\nFreeze {:04X} at {}",
                    cheat.definition.id,
                    cheat.definition.address,
                    gc_host::cheats::value_text(&cheat.definition.bytes)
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
            .session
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
            // Leave them unarmed: none is reloaded until the viewer opens.
            self.debugger.memory.watch_game = None;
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
                "{}  Check for updates",
                egui_phosphor::regular::ARROW_CIRCLE_UP
            ))
            .on_hover_text("Ask github.com whether a newer version is out")
            .clicked()
        {
            self.update_check.start(ui.ctx(), true);
            ui.close_menu();
        }
        if ui
            .button(format!("{}  What's new", egui_phosphor::regular::SPARKLE))
            .on_hover_text("What changed in each version")
            .clicked()
        {
            self.whats_new.open = true;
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

/// What File's cartridge items show.
struct CartMenu<'a> {
    has_system: bool,
    library_open: bool,
    recent: &'a [settings::RememberedCart],
    /// Whether each slot holds a cartridge.
    inserted: [bool; 2],
}

/// File's cartridge items: the library, inserting, recent carts and ejecting.
fn cart_items(ui: &mut egui::Ui, menu: CartMenu<'_>, requests: &mut Requests) {
    let CartMenu {
        has_system,
        library_open,
        recent,
        inserted,
    } = menu;
    if ui
        .add_enabled(
            has_system,
            egui::Button::new(if library_open {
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
            has_system,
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
            has_system,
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
        if recent.is_empty() {
            ui.label("No recent cartridges");
        }
        for (index, cart) in recent.iter().enumerate() {
            if ui
                .add_enabled(
                    has_system,
                    egui::Button::new(cart.file_name()),
                )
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
    for slot in 0..inserted.len() {
        let inserted = inserted[slot];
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
}

/// File's BIOS submenu.
fn bios_menu(ui: &mut egui::Ui, requests: &mut Requests) {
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
            .button("Use the open BIOS")
            .on_hover_text("The BIOS that comes with the emulator, in place of your console's. Save \
                 states load only with the BIOS they were made with")
            .clicked()
        {
            ui.close_menu();
            requests.push(ToolbarRequest::UseOpenBios);
        }
        // A developer's shortcut: packaged builds have no repository folder.
        if !cfg!(gc_dist)
            && ui
                .button("Load from GC_ROM_DIR")
                .on_hover_text(
                    "Load BIOS images from the folder named by the GC_ROM_DIR environment \
                     variable, or the repository's Roms folder",
                )
                .clicked()
        {
            ui.close_menu();
            requests.push(ToolbarRequest::LoadBiosFromEnv);
        }
    });
}
