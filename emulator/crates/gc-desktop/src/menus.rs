//! The toolbar: View, Cartridge, System and Tools menus plus the run
//! controls and FPS monitor.

use super::*;

/// What the toolbar asked for this frame; `update_ui` acts on it.
#[derive(Default)]
pub(crate) struct ToolbarRequests {
    pub(crate) toggle: bool,
    pub(crate) step: bool,
    pub(crate) reset: bool,
    pub(crate) cart_action: Option<CartAction>,
}

impl DesktopApp {
    pub(crate) fn show_toolbar(&mut self, ctx: &egui::Context) -> ToolbarRequests {
        let mut requests = ToolbarRequests::default();
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.menu_button("View", |ui| {
                    if ui
                        .checkbox(&mut self.settings.show_touch_grid, "Show touch grid (F3)")
                        .on_hover_text("Overlay the 13×10 stylus grid on the game screen")
                        .changed()
                    {
                        self.save_settings();
                    }
                    if ui
                        .checkbox(&mut self.settings.bios_color, "BIOS colour")
                        .on_hover_text(
                            "Colour verified startup-logo and main-menu scenes for the known BIOS. \
                             Other screens keep the original LCD palette.",
                        )
                        .changed()
                    {
                        self.save_settings();
                    }
                    if ui
                        .checkbox(&mut self.settings.colour_packs, "Colour packs")
                        .on_hover_text(
                            "Colour cartridges that have a colour pack. Make or edit one with \
                             Tools > Colourize...",
                        )
                        .changed()
                    {
                        self.save_settings();
                    }
                    if self.settings.bios_color {
                        if self
                            .system
                            .as_ref()
                            .is_some_and(|system| !system.bios_color_supported())
                        {
                            ui.colored_label(
                                egui::Color32::YELLOW,
                                "BIOS colour requires the known internal and external BIOS ROMs.",
                            );
                        } else {
                            ui.label("Only positively identified BIOS logo/menu images are coloured.");
                        }
                    }
                });
                let overclock = self.effective_overclock();
                let patch_overclock = self.system.as_ref().and_then(System::patch_overclock);
                let system_label = match (
                    self.audio.error.is_some(),
                    overclock != OVERCLOCK_STOCK,
                ) {
                    (false, false) => "System".to_owned(),
                    (true, false) => "System (!)".to_owned(),
                    (false, true) => {
                        format!("System ({})", overclock_label(overclock))
                    }
                    (true, true) => {
                        format!("System (!, {})", overclock_label(overclock))
                    }
                };
                ui.menu_button(system_label, |ui| {
                    ui.menu_button("BIOS", |ui| {
                        if ui.button("Load BIOS…").clicked() {
                            ui.close_menu();
                            self.load_bios_dialog();
                        }
                        if ui
                            .button("GC_ROM_DIR")
                            .on_hover_text(
                                "Load BIOS images from the GC_ROM_DIR directory,                                  or the repository's Roms folder",
                            )
                            .clicked()
                        {
                            ui.close_menu();
                            self.load_bios_from_env();
                        }
                    });
                    if ui.button("Controls...").clicked() {
                        ui.close_menu();
                        self.set_controls_open(!self.controls.open, ctx);
                    }
                    let mut disable_auto_power_off = self.settings.disable_auto_power_off;
                    if ui
                        .checkbox(
                            &mut disable_auto_power_off,
                            "Disable BIOS auto power-off",
                        )
                        .on_hover_text(
                            "Prevents the verified BIOS from powering off after inactivity. \
                             If the console is already off, press Power to wake it.",
                        )
                        .changed()
                    {
                        self.set_auto_power_off_disabled(disable_auto_power_off);
                    }
                    if self.settings.disable_auto_power_off
                        && self
                            .system
                            .as_ref()
                            .is_some_and(|system| !system.auto_power_off_disable_supported())
                    {
                        ui.colored_label(
                            egui::Color32::YELLOW,
                            "This setting requires the known internal and external BIOS ROMs.",
                        );
                    }
                    ui.separator();
                    ui.menu_button(
                        if self.audio.error.is_some() {
                            "Audio (!)"
                        } else {
                            "Audio"
                        },
                        |ui| {
                            ui.checkbox(&mut self.audio.muted, "Mute");
                            ui.add(
                                egui::Slider::new(&mut self.audio.volume, 0.0..=1.0).text("Volume"),
                            );
                            let mut smooth = self.settings.smooth_sample_starts;
                            if ui
                                .checkbox(&mut smooth, "Smooth sample starts")
                                .on_hover_text(
                                    "Fade in digitised sounds over 3 ms. Many start far \
                                     from silence and pop, as they do on hardware.",
                                )
                                .changed()
                            {
                                self.set_smooth_sample_starts(smooth);
                            }
                            ui.separator();
                            ui.label("Output");
                            for profile in gc_host::audio_output::OutputProfile::ALL {
                                if ui
                                    .radio(self.settings.audio_profile == profile, profile.label())
                                    .on_hover_text(profile.description())
                                    .clicked()
                                {
                                    self.set_audio_profile(profile);
                                }
                            }
                            ui.separator();
                            ui.label("SG2 noise is experimental (unverified feedback circuit).");
                            if let Some(error) = &self.audio.error {
                                ui.colored_label(egui::Color32::YELLOW, error);
                            }
                            if ui.button("Restart audio device").clicked() {
                                self.open_audio();
                            }
                        },
                    );
                    ui.menu_button(
                        if overclock == OVERCLOCK_STOCK {
                            "Speed".to_owned()
                        } else {
                            format!("Speed ({})", overclock_label(overclock))
                        },
                        |ui| {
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
                                self.set_overclock((multiplier * 100.0).round() as u32);
                            }
                            if let Some(warning) = self.overclock_warning() {
                                ui.colored_label(egui::Color32::YELLOW, warning);
                            }
                            if ui
                                .add_enabled(
                                    patch_overclock.is_none()
                                        && self.settings.overclock != OVERCLOCK_STOCK,
                                    egui::Button::new("Reset to stock speed (1×)"),
                                )
                                .clicked()
                            {
                                self.set_overclock(OVERCLOCK_STOCK);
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
                                self.set_dma_timing(dma_timing);
                            }
                        },
                    );
                })
                .response
                .on_hover_text("System settings; ! indicates an audio error");
                ui.menu_button("Tools", |ui| {
                    let mut typing = self.settings.keyboard_typing;
                    if ui
                        .checkbox(&mut typing, "Keyboard typing (F8)")
                        .on_hover_text(
                            "Type on the cartridge's on-screen keyboard with the PC keyboard; \
                             the keyboard opens itself when needed. Arrow keys still move.",
                        )
                        .changed()
                    {
                        self.toggle_keyboard_typing();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(self.system.is_some(), egui::Button::new("Memory..."))
                        .on_disabled_hover_text("Load a BIOS to inspect memory")
                        .clicked()
                    {
                        ui.close_menu();
                        if self.memory.open {
                            ctx.send_viewport_cmd_to(
                                memory_viewport_id(),
                                egui::ViewportCommand::Focus,
                            );
                        }
                        self.memory.open = true;
                    }
                    if ui
                        .add_enabled(self.system.is_some(), egui::Button::new("Graphics..."))
                        .on_disabled_hover_text("Load a BIOS to inspect graphics")
                        .clicked()
                    {
                        ui.close_menu();
                        self.graphics.open(ctx);
                    }
                    let has_cart = self
                        .system
                        .as_ref()
                        .is_some_and(|system| system.bus().carts().iter().any(Option::is_some));
                    if ui
                        .add_enabled(
                            has_cart,
                            egui::Button::new("Colourize...").shortcut_text("F7"),
                        )
                        .on_hover_text("Paint colours onto the game and save them for this cartridge")
                        .on_disabled_hover_text("Insert a cartridge to colourize it")
                        .clicked()
                    {
                        ui.close_menu();
                        self.colourizer.open(ctx);
                    }
                    if ui
                        .add_enabled(self.system.is_some(), egui::Button::new("CPU Profiler..."))
                        .on_hover_text("Live view of where the emulated CPU spends its time")
                        .on_disabled_hover_text("Load a BIOS to profile the CPU")
                        .clicked()
                    {
                        ui.close_menu();
                        self.cpu.open = true;
                    }
                    if ui
                        .add_enabled(self.system.is_some(), egui::Button::new("Web Link PC..."))
                        .on_hover_text(
                            "Play the PC at the other end of the link cable for Tiger Web Link",
                        )
                        .on_disabled_hover_text("Load a BIOS to use the link cable")
                        .clicked()
                    {
                        ui.close_menu();
                        // One device on the link cable at a time.
                        self.modem.close();
                        self.web_link.open = true;
                    }
                    if ui
                        .add_enabled(self.system.is_some(), egui::Button::new("Modem..."))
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
                });
                ui.menu_button("Cartridge", |ui| {
                    for slot in 0..2 {
                        if ui
                            .add_enabled(
                                self.system.is_some(),
                                egui::Button::new(format!("Insert into slot {}…", slot + 1)),
                            )
                            .clicked()
                        {
                            requests.cart_action = Some(CartAction::Insert(slot));
                            ui.close_menu();
                        }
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
                                requests.cart_action = Some(CartAction::InsertRecent(index));
                                ui.close_menu();
                            }
                        }
                    });
                    ui.separator();
                    for slot in 0..2 {
                        let inserted = self
                            .system
                            .as_ref()
                            .is_some_and(|system| system.bus().carts()[slot].is_some());
                        if ui
                            .add_enabled(inserted, egui::Button::new(format!("Eject slot {}", slot + 1)))
                            .clicked()
                        {
                            requests.cart_action = Some(CartAction::Eject(slot));
                            ui.close_menu();
                        }
                    }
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
                    if changed {
                        self.save_settings();
                    }
                    ui.separator();
                    ui.menu_button("Patches", |ui| {
                        let mut available: Vec<&'static Patch> = Vec::new();
                        if let Some(system) = &self.system {
                            for cart in system.bus().carts().iter().flatten() {
                                for patch in gc_enhance::patches::available(cart) {
                                    if !available.iter().any(|p| p.id == patch.id) {
                                        available.push(patch);
                                    }
                                }
                            }
                        }
                        if available.is_empty() {
                            ui.label("No patches for the inserted cartridges");
                        }
                        for patch in available {
                            let mut enabled = self.settings.patch_enabled(patch);
                            let mut label = patch.name.to_owned();
                            if patch.experimental {
                                label.push_str(" (experimental)");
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
                                .on_hover_text(format!(
                                    "{}\n\n{}\n\n{effect}",
                                    patch.id, patch.description
                                ))
                                .changed()
                            {
                                requests.cart_action = Some(CartAction::SetPatch(patch, enabled));
                                ui.close_menu();
                            }
                        }
                    });
                    ui.menu_button("Cheats", |ui| {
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
                            ui.colored_label(egui::Color32::YELLOW, error);
                        }
                        if ui.button("Reload cheats").clicked() {
                            requests.cart_action = Some(CartAction::ReloadCheats);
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
                                requests.cart_action = Some(CartAction::SetCheat(index, enabled));
                            }
                        }
                        if !available {
                            ui.label("No cheats defined for the inserted cartridges");
                        }
                    });
                });
                let mut states_open = false;
                ui.menu_button(format!("States (slot {})", self.states.slot), |ui| {
                    states_open = true;
                    for slot in 1..=STATE_SLOTS {
                        ui.radio_value(&mut self.states.slot, slot, format!("Slot {slot}"));
                    }
                    ui.separator();
                    self.show_state_preview(ui);
                    ui.separator();
                    if ui.button("Save to slot (F6)").clicked() {
                        self.quick_save();
                        ui.close_menu();
                    }
                    if ui.button("Load from slot (F9)").clicked() {
                        self.quick_load();
                        ui.close_menu();
                    }
                    let history = self.system.as_ref().map_or(0.0, |system| {
                        self.states.rewind.seconds_available(system.frame(), TARGET_FPS)
                    });
                    if ui
                        .add_enabled(
                            self.states.rewind.len() > 0,
                            egui::Button::new(format!("Rewind (hold Backspace) — {history:.0} s kept")),
                        )
                        .clicked()
                    {
                        self.rewind();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Save state as…").clicked() {
                        ui.close_menu();
                        self.save_state_dialog();
                    }
                    if ui.button("Load state…").clicked() {
                        ui.close_menu();
                        self.load_state_dialog();
                    }
                });
                if !states_open {
                    self.states.preview = None;
                    self.states.preview_texture = None;
                }
                if ui
                    .button(if self.running {
                        "Pause (F5)"
                    } else {
                        "Run (F5)"
                    })
                    .clicked()
                {
                    requests.toggle = true;
                }
                if ui.button("Step (F10)").clicked() {
                    requests.step = true;
                }
                if ui.button("Reset (F2)").clicked() {
                    requests.reset = true;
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
                    self.carts.auto_launch = None;
                    self.carts.fast_launch = false;
                    self.cartridge_tap.start();
                    self.running = true;
                    self.next_frame_at = Instant::now();
                    self.status = "Selecting Cartridge on the BIOS menu".to_owned();
                }
                if ui
                    .add_enabled(cart_loaded, egui::Button::new("Boot into game"))
                    .on_hover_text(
                        "Restart the console and skip straight past the BIOS boot and menu                          into the slot 1 cartridge",
                    )
                    .on_disabled_hover_text("Insert a cartridge into slot 1 to boot into it")
                    .clicked()
                {
                    self.boot_into_game();
                }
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
            });
        });
        requests
    }
}
