//! The main window: menus, toolbar, debugger controls, the screen and the
//! frame loop.

use super::*;

pub(crate) const TARGET_FPS: f64 = 59.732155;

pub(crate) const MAX_FRAMES_PER_UPDATE: u32 = 4;

pub(crate) const FPS_WINDOW: Duration = Duration::from_millis(500);

/// Frame rate averaged over [`FPS_WINDOW`]-long windows.
pub(crate) struct FpsCounter {
    pub(crate) window_start: Instant,
    pub(crate) frames: u32,
    pub(crate) fps: f64,
}

impl FpsCounter {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            window_start: now,
            frames: 0,
            fps: 0.0,
        }
    }

    pub(crate) fn record(&mut self, frames: u32) {
        self.frames += frames;
    }

    pub(crate) fn update(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.window_start);
        if elapsed >= FPS_WINDOW {
            self.fps = self.frames as f64 / elapsed.as_secs_f64();
            self.frames = 0;
            self.window_start = now;
        }
    }
}

impl DesktopApp {
    pub(crate) fn add_breakpoint(&mut self) {
        let parsed = self
            .breakpoint_input
            .trim()
            .trim_start_matches('$')
            .trim_start_matches("0x")
            .trim_start_matches("0X");
        match u16::from_str_radix(parsed, 16) {
            Ok(address) => {
                if let Some(system) = &mut self.system {
                    if !system.breakpoints().contains(&address) {
                        system.breakpoints_mut().push(address);
                    }
                    self.status = format!("Breakpoint set at {address:04X}");
                    self.breakpoint_input.clear();
                }
            }
            Err(error) => self.status = format!("Invalid breakpoint address: {error}"),
        }
    }

    pub(crate) fn update_ui(&mut self, ctx: &egui::Context) {
        let controls_were_open = self.controls_open;
        let keyboard_was_focused = ctx.wants_keyboard_input();
        if controls_were_open {
            self.capture_controls(ctx);
        }

        let mut toggle_requested = false;
        let mut step_requested = false;
        let mut reset_requested = false;
        let mut cart_action = None;
        let dropped = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .find_map(|file| file.path.clone())
        });
        if let Some(path) = dropped {
            self.choose_startup_cart(&path);
        }
        let requests = self.show_toolbar(ctx);
        toggle_requested |= requests.toggle;
        step_requested |= requests.step;
        reset_requested |= requests.reset;
        if requests.cart_action.is_some() {
            cart_action = requests.cart_action;
        }
        if self.controls_open {
            self.show_controls(ctx);
        }
        if let Some(action) = cart_action.take() {
            self.apply_cart_action(action);
        }

        let (add_breakpoint, remove_breakpoint) = self.show_debugger_panel(ctx);
        if add_breakpoint {
            self.add_breakpoint();
        }
        if let (Some(address), Some(system)) = (remove_breakpoint, &mut self.system) {
            system
                .breakpoints_mut()
                .retain(|&breakpoint| breakpoint != address);
        }
        if let Some(system) = &mut self.system
            && let Some(jump) = self.graphics.show(ctx, system)
        {
            self.memory.region = jump.region;
            self.memory.start = jump.offset;
            self.memory.selected_offset = Some(jump.offset);
            self.memory.address = format!("{:04X}", jump.region.base_address() + jump.offset);
            self.memory.edit_value = format!(
                "{:02X}",
                jump.region
                    .read(system, jump.offset)
                    .expect("graphics viewer selected a valid memory address")
            );
            self.memory.tab = MemoryTab::Hex;
            self.memory.hex_reset_scroll = true;
            self.memory.heatmap.reset();
            self.memory.error = None;
            self.memory.open = true;
            ctx.send_viewport_cmd_to(memory_viewport_id(), egui::ViewportCommand::Focus);
        }
        let (memory, mut host) = self.memory_and_host();
        memory.show(ctx, &mut host);
        if ctx.input(|input| input.viewport().close_requested()) {
            self.colourizer.flush_draft();
        }
        if let Some(system) = &mut self.system {
            let settings_path = self.settings_path.as_ref().ok().cloned();
            self.colourizer
                .sync(system, &self.settings, settings_path.as_deref());
            let outcome = self.colourizer.show(
                ctx,
                system,
                &mut self.settings,
                settings_path.as_deref(),
                self.running,
            );
            if outcome.settings_changed {
                self.save_settings();
            }
            if outcome.toggle_pause {
                toggle_requested = true;
            }
            if let Some(status) = outcome.status {
                self.status = status;
            }
        }

        let keyboard_enabled = !controls_were_open
            && !self.controls_open
            && self.cart_prompt.is_none()
            && !keyboard_was_focused
            && !ctx.wants_keyboard_input();
        let (buttons, toggle_key, step_key, reset_key, save_key, load_key, touch_grid_key) = ctx
            .input(|input| {
                let shortcuts_enabled = keyboard_enabled && input.focused;
                let shortcut =
                    |key| shortcuts_enabled && controls::shortcut_pressed(&input.events, key);
                (
                    self.keyboard
                        .update(input, keyboard_enabled, &self.bindings),
                    shortcut(egui::Key::F5),
                    shortcut(egui::Key::F10),
                    shortcut(egui::Key::F2),
                    shortcut(egui::Key::F6),
                    shortcut(egui::Key::F9),
                    shortcut(egui::Key::F3),
                )
            });
        if touch_grid_key {
            self.settings.show_touch_grid = !self.settings.show_touch_grid;
            self.save_settings();
        }
        if save_key {
            self.quick_save();
        }
        if load_key {
            self.quick_load();
            ctx.request_repaint();
        }
        if let Some(system) = &mut self.system {
            system.input_mut().buttons = buttons;
        }
        if controls_were_open
            || self.controls_open
            || self.cart_prompt.is_some()
            || self.graphics.blocks_pointer(ctx)
            || self.colourizer.blocks_pointer(ctx)
        {
            if let Some(system) = &mut self.system {
                system.input_mut().stylus = None;
            }
        } else {
            self.update_stylus(ctx);
        }

        if toggle_requested || toggle_key {
            if let Some(audio) = &self.audio {
                self.audio_error = audio.clear().err();
            }
            self.running = !self.running;
            if self.running {
                self.next_frame_at = Instant::now();
            }
        }
        step_requested |= step_key;
        if step_requested {
            self.running = false;
        }
        if (reset_requested || reset_key)
            && let Some(system) = &mut self.system
        {
            system.reset();
            self.memory.heatmap.reset();
            ctx.request_repaint();
            if let Some(audio) = &self.audio {
                self.audio_error = audio.clear().err();
            }
            self.cartridge_tap.cancel(system.input_mut());
            self.auto_launch = None;
            self.status = "Machine reset".to_owned();
        }

        if step_requested {
            if let Some(system) = &mut self.system {
                system.step();
                ctx.request_repaint();
            }
        } else if let Some(system) = &mut self.system {
            // Fixed timestep: deadlines advance by one period so frame pacing
            // does not depend on the display refresh rate.
            let period = Duration::from_secs_f64(1.0 / TARGET_FPS);
            let mut frames_run = 0;
            while self.running
                && frames_run < MAX_FRAMES_PER_UPDATE
                && Instant::now() >= self.next_frame_at
            {
                self.cartridge_tap.apply(system.input_mut());
                let previous_frame = system.frame();
                let reason = system.run_frame();
                self.emu_fps
                    .record(system.frame().saturating_sub(previous_frame) as u32);
                if system.frame() != previous_frame {
                    if self.cartridge_tap.frame_completed(system.input_mut())
                        && self.auto_launch.is_none()
                    {
                        self.status =
                            "Cartridge selection sent; if still in the BIOS menu, try again"
                                .to_owned();
                    }
                    let event = self
                        .auto_launch
                        .as_mut()
                        .and_then(|auto| auto.frame_completed(system, &mut self.cartridge_tap));
                    match event {
                        Some(AutoLaunchEvent::Attempt(attempt)) => {
                            self.status = format!(
                                "Auto-launching the cartridge from the BIOS menu (attempt {attempt} of {AUTO_LAUNCH_ATTEMPTS})"
                            );
                        }
                        Some(AutoLaunchEvent::Launched) => {
                            self.auto_launch = None;
                            self.status = "Cartridge launched".to_owned();
                        }
                        Some(AutoLaunchEvent::GaveUp) => {
                            self.auto_launch = None;
                            self.status =
                                "Auto-launch did not start the cartridge; select Launch cart on the BIOS menu"
                                    .to_owned();
                        }
                        None => {}
                    }
                }
                match reason {
                    StopReason::Done => {}
                    reason => {
                        self.running = false;
                        self.status = format!("Execution stopped: {reason:?}");
                    }
                }
                self.next_frame_at += period;
                frames_run += 1;
            }
            let now = Instant::now();
            if let Some(system) = &mut self.system {
                let dropped = system.audio_mut().take_dropped_samples();
                if dropped != 0 {
                    self.audio_error = Some(format!(
                        "Audio synthesis overrun: dropped {dropped} samples"
                    ));
                }
                if let Some(audio) = &self.audio {
                    if let Err(error) = audio.submit(
                        system.audio_mut().drain_speaker_samples(),
                        self.running && !self.audio_muted && self.cart_prompt.is_none(),
                        self.audio_volume,
                    ) {
                        self.audio_error = Some(error);
                    }
                    if let Some(error) = audio.error() {
                        self.audio_error = Some(error);
                    }
                } else {
                    system.audio_mut().clear_samples();
                }
            }
            if now >= self.next_frame_at {
                // Too far behind (e.g. window was blocked): drop frames rather than spiral.
                self.next_frame_at = now;
            }
        }

        let now = Instant::now();
        self.ui_fps.record(1);
        self.ui_fps.update(now);
        self.emu_fps.update(now);

        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.label(&self.status);
            for error in [&self.bindings_error, &self.settings_error]
                .into_iter()
                .flatten()
            {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
        });
        if let Some(action) = self.show_cartridge_panel(ctx) {
            self.apply_cart_action(action);
            ctx.request_repaint();
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.heading("Tiger Game.com");
                if let Some(system) = &self.system {
                    let image = ColorImage::from_rgba_unmultiplied(
                        [SCREEN_WIDTH, SCREEN_HEIGHT],
                        &system.framebuffer_rgba_with_bios_color(self.settings.bios_color),
                    );
                    let texture = self.screen.get_or_insert_with(|| {
                        ui.ctx().load_texture(
                            "gamecom-screen",
                            image.clone(),
                            TextureOptions::NEAREST,
                        )
                    });
                    texture.set(image, TextureOptions::NEAREST);
                    let available = ui.available_size();
                    let scale = (available.x / SCREEN_WIDTH as f32)
                        .min(available.y / SCREEN_HEIGHT as f32)
                        .max(1.0);
                    let size = Vec2::new(SCREEN_WIDTH as f32 * scale, SCREEN_HEIGHT as f32 * scale);
                    let response = ui.image((texture.id(), size));
                    self.screen_rect = Some(response.rect);
                    if self.settings.show_touch_grid {
                        self.paint_touch_grid(
                            ui.painter(),
                            response.rect,
                            self.hovered_touch_cell(ui.ctx()),
                        );
                    }
                } else {
                    self.screen_rect = None;
                    ui.label("No BIOS loaded");
                }
            });
        });
        if let Some(choice) = self.show_cart_prompt(ctx) {
            self.resolve_cart_prompt(choice);
            ctx.request_repaint();
        }
        if self.running {
            ctx.request_repaint_after(self.next_frame_at.saturating_duration_since(Instant::now()));
        } else if self.emu_fps.fps > 0.0 {
            // Keep repainting until the paused readout has decayed to zero.
            ctx.request_repaint_after(FPS_WINDOW);
        }
    }

    /// The debugger side panel. Returns whether "add breakpoint" was pressed
    /// and a breakpoint to remove, if any.
    fn show_debugger_panel(&mut self, ctx: &egui::Context) -> (bool, Option<u16>) {
        let mut add_breakpoint = false;
        let mut remove_breakpoint = None;
        egui::SidePanel::right("debugger")
            .resizable(true)
            .default_width(300.0)
            .show(ctx, |ui| {
                ui.heading("Debugger");
                if let Some(system) = &self.system {
                    ui.label(format!(
                        "Frame: {}   Cycles: {}",
                        system.frame(),
                        system.cycles()
                    ));
                    ui.monospace(format!(
                        "PC {:04X}   SP {:04X}\nPS0 {:02X}   PS1 {:02X}   SYS {:02X}",
                        system.cpu().pc,
                        system.cpu().sp,
                        system.cpu().ps0,
                        system.cpu().ps1,
                        system.cpu().sys
                    ));
                    ui.separator();
                    ui.label("Registers");
                    egui::Grid::new("registers").num_columns(4).show(ui, |ui| {
                        for row in 0..8 {
                            for col in 0..2 {
                                let reg = row + col * 8;
                                ui.monospace(format!("r{reg:X}"));
                                ui.monospace(format!("{:02X}", system.cpu().r(reg as u8)));
                            }
                            ui.end_row();
                        }
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Breakpoint");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.breakpoint_input)
                                .id(egui::Id::new("breakpoint_input")),
                        );
                        if ui.button("Add").clicked() {
                            add_breakpoint = true;
                        }
                    });
                    for &address in system.breakpoints() {
                        ui.horizontal(|ui| {
                            ui.monospace(format!("{address:04X}"));
                            if ui.small_button("Remove").clicked() {
                                remove_breakpoint = Some(address);
                            }
                        });
                    }
                    ui.separator();
                    ui.label("Disassembly");
                    let mut address = system.cpu().pc;
                    for _ in 0..12 {
                        let instr = decode(address, |at| system.peek(at));
                        let text = format!("{:04X}: {}", address, format_instr(&instr));
                        if address == system.cpu().pc {
                            ui.monospace(
                                egui::RichText::new(text)
                                    .strong()
                                    .color(egui::Color32::YELLOW),
                            );
                        } else {
                            ui.monospace(text);
                        }
                        address = instr.next_addr();
                    }
                } else {
                    ui.label("Load a BIOS to start emulation.");
                }
                ui.separator();
                ui.label("Choose System > Controls... to view or change keyboard bindings.");
                ui.label("Hold the left mouse button on the screen to use the stylus.");
                ui.label("At the BIOS menu, use Launch cart or hold the Cartridge icon.");
            });
        (add_breakpoint, remove_breakpoint)
    }
}
