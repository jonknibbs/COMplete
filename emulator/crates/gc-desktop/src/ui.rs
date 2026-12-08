//! The main window: menus, toolbar, debugger controls, the screen and the
//! frame loop.

use super::*;
use crate::fullscreen::Chrome;
use crate::hotkeys::Hotkey;
use crate::presentation::Look;

pub(crate) const TARGET_FPS: f64 = 59.732155;

pub(crate) const MAX_FRAMES_PER_UPDATE: u32 = 4;

pub(crate) const FPS_WINDOW: Duration = Duration::from_millis(500);

/// Run controls asked for this frame, from the toolbar, the Colourizer or
/// the keyboard.
#[derive(Default)]
pub(crate) struct RunRequests {
    pub(crate) toggle: bool,
    pub(crate) step: bool,
    pub(crate) reset: bool,
}

/// One frame's keyboard state: the console buttons held and the shortcuts
/// pressed.
pub(crate) struct Shortcuts {
    pub(crate) buttons: u16,
    pub(crate) toggle: bool,
    pub(crate) step: bool,
    pub(crate) reset: bool,
    pub(crate) save: bool,
    pub(crate) load: bool,
    pub(crate) touch_grid: bool,
    pub(crate) colourize: bool,
    pub(crate) rewind: bool,
    pub(crate) typing: bool,
    /// Ctrl+O: File > Open cartridge.
    pub(crate) open_cart: bool,
    /// Ctrl+L: File > Game library.
    pub(crate) library: bool,
    /// Ctrl+,: File > Preferences.
    pub(crate) preferences: bool,
}

impl Shortcuts {
    /// The shortcuts pressed this frame; none when `enabled` is false.
    /// Backspace rewinds only while typing is off.
    pub(crate) fn read(
        input: &egui::InputState,
        buttons: u16,
        enabled: bool,
        typing: bool,
    ) -> Self {
        let shortcut = |key| enabled && controls::shortcut_pressed(&input.events, key);
        let command = |key| {
            enabled && input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key { key: pressed, pressed: true, repeat: false, modifiers, .. }
                        if *pressed == key && modifiers.command_only()
                )
            })
        };
        Shortcuts {
            buttons,
            toggle: shortcut(Hotkey::RunPause.key()),
            step: shortcut(Hotkey::Step.key()),
            reset: shortcut(Hotkey::Reset.key()),
            save: shortcut(Hotkey::SaveState.key()),
            load: shortcut(Hotkey::LoadState.key()),
            touch_grid: shortcut(Hotkey::TouchGrid.key()),
            colourize: shortcut(Hotkey::Colourize.key()),
            rewind: enabled
                && !typing
                && input.modifiers.is_none()
                && input.key_down(Hotkey::Rewind.key()),
            typing: shortcut(Hotkey::Typing.key()),
            open_cart: command(Hotkey::OpenCart.key()),
            library: command(Hotkey::Library.key()),
            preferences: command(Hotkey::Preferences.key()),
        }
    }
}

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

/// Shortest and longest display refresh interval [`PresentClock`] will track.
const PRESENT_INTERVAL_RANGE: (f64, f64) = (1.0 / 400.0, 1.0 / 20.0);

/// Smooths the times at which vsync-paced updates arrive onto a regular
/// refresh grid.
///
/// Updates arrive a millisecond or two either side of the display refresh, and
/// on a 120 Hz display the 59.73 Hz frame deadlines sit close to a refresh
/// boundary for long stretches; deciding against the raw clock then flips
/// frames between one and three refreshes on screen (visible judder). Deciding
/// against this filtered clock keeps the cadence steady while the long-term
/// rate still follows real time. Irregular updates (paused, vsync off, window
/// blocked) unlock it and it returns the raw time.
pub(crate) struct PresentClock {
    last: Option<Instant>,
    interval: f64,
    locked: bool,
}

impl PresentClock {
    pub(crate) fn new() -> Self {
        Self {
            last: None,
            interval: 1.0 / 60.0,
            locked: false,
        }
    }

    /// Records an update at `now` and returns its time snapped to the refresh grid.
    pub(crate) fn tick(&mut self, now: Instant) -> Instant {
        let (min, max) = PRESENT_INTERVAL_RANGE;
        let Some(last) = self.last else {
            self.last = Some(now);
            return now;
        };
        let dt = if now >= last {
            (now - last).as_secs_f64()
        } else {
            -(last - now).as_secs_f64()
        };
        let steps = (dt / self.interval).round();
        let error = dt - steps * self.interval;
        if (1.0..=4.0).contains(&steps) && error.abs() < 0.4 * self.interval {
            self.interval = (self.interval + 0.002 * error / steps).clamp(min, max);
            let filtered = last + Duration::from_secs_f64(steps * self.interval + 0.05 * error);
            self.locked = true;
            self.last = Some(filtered);
            filtered
        } else {
            if dt > 0.0 {
                self.interval = (0.8 * self.interval + 0.2 * dt).clamp(min, max);
            }
            self.locked = false;
            self.last = Some(now);
            now
        }
    }

    /// The display refresh interval, while updates are arriving on a steady grid.
    pub(crate) fn interval(&self) -> Option<Duration> {
        self.locked.then(|| Duration::from_secs_f64(self.interval))
    }
}

impl DesktopApp {
    pub(crate) fn add_breakpoint(&mut self) {
        let parsed = self
            .debugger
            .breakpoint_input
            .trim()
            .trim_start_matches('$')
            .trim_start_matches("0x")
            .trim_start_matches("0X");
        match u16::from_str_radix(parsed, 16) {
            Ok(address) => {
                if let Some(system) = &mut self.session.system {
                    if !system.breakpoints().contains(&address) {
                        system.breakpoints_mut().push(address);
                    }
                    self.session.status = format!("Breakpoint set at {address:04X}");
                    self.debugger.breakpoint_input.clear();
                }
            }
            Err(error) => self.session.status = format!("Invalid breakpoint address: {error}"),
        }
    }

    pub(crate) fn update_ui(&mut self, ctx: &egui::Context) {
        let controls_were_open = self.input.controls.open;
        let keyboard_was_focused = ctx.wants_keyboard_input();
        if controls_were_open {
            self.capture_controls(ctx);
        }

        let mut run = RunRequests::default();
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
        let menu_open = input::menu_open(ctx);
        self.display.chrome = self.display.fullscreen.chrome(ctx, menu_open, Instant::now());
        self.display.fullscreen.leave_before_close(ctx);
        for request in self.show_toolbar(ctx) {
            match request {
                ToolbarRequest::Toggle => run.toggle = true,
                ToolbarRequest::Step => run.step = true,
                ToolbarRequest::Reset => run.reset = true,
                ToolbarRequest::Cart(action) => cart_action = Some(action),
                request => self.apply_toolbar_request(ctx, request),
            }
        }
        self.sync_input_profile();
        if self.input.controls.open {
            self.show_controls(ctx);
        }
        if let Some(action) = cart_action.take() {
            self.apply_cart_action(action);
        }
        run.toggle |= self.show_tool_windows(ctx);

        let keyboard_enabled = !controls_were_open
            && !self.input.controls.open
            && !self.welcome.open
            && self.session.carts.prompt.is_none()
            && !self.library.open
            && !keyboard_was_focused
            && !ctx.wants_keyboard_input();
        if keyboard_enabled {
            match fullscreen::take_key(ctx, self.display.fullscreen.on, menu_open) {
                Some(fullscreen::FullscreenKey::Toggle) => {
                    self.display.fullscreen.set(ctx, !self.display.fullscreen.on);
                }
                Some(fullscreen::FullscreenKey::Leave) => self.display.fullscreen.set(ctx, false),
                None => {}
            }
        }
        let keys = self.read_keyboard(ctx, keyboard_enabled);
        // Ctrl+L and Ctrl+, work on the home screen too, unless typing in a field.
        let library_enabled = keyboard_enabled
            || (self.library.open && !self.welcome.open && !ctx.wants_keyboard_input());
        let (library_key, preferences_key) = ctx.input(|input| {
            let keys = Shortcuts::read(input, 0, library_enabled && input.focused, false);
            (keys.library, keys.preferences)
        });
        if library_key && self.session.system.is_some() {
            self.toggle_library();
        }
        if preferences_key {
            self.open_preferences(None);
        }
        run.toggle |= keys.toggle;
        run.step |= keys.step && self.settings.developer_mode;
        run.reset |= keys.reset;
        self.apply_shortcuts(ctx, &keys);
        if keys.open_cart && self.session.system.is_some() {
            self.apply_cart_action(CartAction::Insert(0));
        }

        if self.library.open {
            // The game waits behind the home screen.
            run.toggle = false;
            run.step = false;
        }
        self.route_stylus(ctx, controls_were_open);
        run.toggle |= self.background_pause(ctx, run.toggle || run.step);
        self.apply_run_requests(ctx, &run);
        if self.library.open {
            // Nothing runs behind the home screen.
            self.session.running = false;
        }
        let frame_before = self.session.system.as_ref().map(System::frame);
        let counting = !self.session.carts.fast_launch;
        self.advance_emulation(ctx, run.step);
        if let (Some(before), Some(system)) = (frame_before, &self.session.system)
            && counting
        {
            self.record_play(system.frame().saturating_sub(before));
        }

        let now = Instant::now();
        self.display.ui_fps.record(1);
        self.display.ui_fps.update(now);
        self.session.emu_fps.update(now);

        self.show_status_bar(ctx);
        if self.settings.developer_mode
            && let Some(action) = self.show_cartridge_panel(ctx)
        {
            self.apply_cart_action(action);
            ctx.request_repaint();
        }
        // The space the panels leave, before the screen takes it.
        let free = ctx.available_rect();
        self.show_screen(ctx);
        self.toasts.show(ctx, free);
        // Only one modal at a time: a cartridge prompt waits until the welcome
        // guide closes, and until the windows the guide hands over to close.
        if self.welcome.open {
            self.show_welcome(ctx);
        } else if self.input.controls.open || self.hotkeys.open {
            // The prompt waits.
        } else if let Some(choice) = self.show_cart_prompt(ctx) {
            self.resolve_cart_prompt(choice);
            ctx.request_repaint();
        } else {
            self.show_sibling_patch_question(ctx);
        }
        self.request_next_repaint(ctx);
    }

    /// The debugger panel and the tool windows. Returns whether the
    /// Colourizer asked to toggle pause.
    fn show_tool_windows(&mut self, ctx: &egui::Context) -> bool {
        let (add_breakpoint, remove_breakpoint) = if self.settings.developer_mode {
            self.show_debugger_panel(ctx)
        } else {
            (false, None)
        };
        if add_breakpoint {
            self.add_breakpoint();
        }
        if let (Some(address), Some(system)) = (remove_breakpoint, &mut self.session.system) {
            system
                .breakpoints_mut()
                .retain(|&breakpoint| breakpoint != address);
        }
        if let Some(system) = &mut self.session.system
            && let Some(jump) = self.debugger.graphics.show(ctx, system)
        {
            self.debugger.memory.jump_to(ctx, jump, system);
        }
        let (memory, mut host) = self.memory_and_host();
        memory.show(ctx, &mut host);
        self.web_link.show(ctx, self.session.system.as_ref());
        self.modem.show(ctx, self.session.system.as_ref());
        self.debugger.cpu.show(ctx, self.session.system.as_ref());
        self.show_palette_editor(ctx);
        self.about.show(ctx);
        self.show_hotkeys(ctx);
        self.show_preferences(ctx);
        self.show_state_picker(ctx);
        self.show_colourizer(ctx)
    }

    /// The Palettes window. Colour drags apply at once and are saved when
    /// the pointer is let go.
    fn show_palette_editor(&mut self, ctx: &egui::Context) {
        let settings = &mut *self.settings;
        let change =
            self.palette_editor
                .show(ctx, &mut settings.palette, &mut settings.custom_palettes);
        if change.changed {
            self.apply_palette();
            self.palette_editor.unsaved = true;
        }
        if self.palette_editor.unsaved
            && !(change.live_only || ctx.input(|input| input.pointer.any_down()))
        {
            self.palette_editor.unsaved = false;
            self.save_settings();
        }
    }

    /// The Colourizer window. Returns whether it asked to toggle pause.
    fn show_colourizer(&mut self, ctx: &egui::Context) -> bool {
        let mut toggle = false;
        if ctx.input(|input| input.viewport().close_requested()) {
            self.colourizer.flush_draft();
        }
        if let Some(system) = &mut self.session.system {
            let settings_path = self.settings.path.as_ref().ok().cloned();
            self.colourizer
                .sync(system, &self.settings, settings_path.as_deref());
            let outcome = self.colourizer.show(
                ctx,
                system,
                &mut self.settings,
                settings_path.as_deref(),
                self.session.running,
            );
            if outcome.settings_changed {
                self.save_settings();
            }
            if outcome.toggle_pause {
                toggle = true;
            }
            if let Some(status) = outcome.status {
                self.session.status = status;
            }
        }
        toggle
    }

    /// Reads this frame's keyboard and controllers: the console buttons
    /// held, typing, and the function-key shortcuts. Controllers press
    /// buttons only while the keyboard would, so a pad does not play a game
    /// behind another app or the Controls window.
    fn read_keyboard(&mut self, ctx: &egui::Context, keyboard_enabled: bool) -> Shortcuts {
        let typing = self.sync_typing();
        let news = self.input.gamepads.poll();
        for message in news.messages {
            // Pad news never hides another message, such as a load error.
            if self.session.status.is_empty() || gamepad::is_news(&self.session.status) {
                self.session.status = message;
            }
        }
        self.capture_pad_button(ctx, &news.pressed);
        let pad_buttons = self.input.gamepads.buttons(&self.input.controls.pad);
        ctx.input(|input| {
            let shortcuts_enabled = keyboard_enabled && input.focused;
            self.input.pad_input_allowed = shortcuts_enabled;
            if shortcuts_enabled {
                self.input.typing.collect(input);
            }
            let mut buttons =
                self.input.controls
                    .keyboard
                    .update(input, keyboard_enabled, &self.input.controls.bindings);
            if shortcuts_enabled {
                buttons |= pad_buttons;
            }
            Shortcuts::read(input, buttons, shortcuts_enabled, typing)
        })
    }

    /// Turns keyboard typing on or off to match the setting and the
    /// cartridge; returns whether it is active.
    fn sync_typing(&mut self) -> bool {
        self.input.typing
            .sync(self.settings.keyboard_typing, self.session.system.as_ref());
        let typing = self.input.typing.active();
        self.input.controls.keyboard.typing = typing;
        typing
    }

    /// Acts on the shortcuts other than run controls, and passes the held
    /// buttons to the console.
    fn apply_shortcuts(&mut self, ctx: &egui::Context, keys: &Shortcuts) {
        if keys.typing {
            self.toggle_keyboard_typing();
        }
        if keys.touch_grid {
            self.settings.show_touch_grid = !self.settings.show_touch_grid;
            self.save_settings();
        }
        if keys.colourize
            && self
                .session.system
                .as_ref()
                .is_some_and(|system| system.bus().carts().iter().any(Option::is_some))
        {
            self.colourizer.open(ctx);
        }
        if keys.save {
            self.quick_save();
        }
        if keys.load {
            self.quick_load();
            ctx.request_repaint();
        }
        self.update_rewind_hold(keys.rewind, Instant::now());
        if self.session.states.rewind_hold.is_some() {
            ctx.request_repaint();
        }
        if let Some(system) = &mut self.session.system {
            system.input_mut().buttons = keys.buttons;
        }
    }

    /// Sends the pointer to the console's touch screen, unless a window
    /// over the screen is using it.
    fn route_stylus(&mut self, ctx: &egui::Context, controls_were_open: bool) {
        if controls_were_open
            || self.input.controls.open
            || self.session.carts.prompt.is_some()
            || self.debugger.graphics.blocks_pointer(ctx)
            || self.colourizer.blocks_pointer(ctx)
            || self.web_link.blocks_pointer(ctx)
            || self.modem.blocks_pointer(ctx)
            || self.palette_editor.blocks_pointer(ctx)
            || self.debugger.cpu.blocks_pointer(ctx)
            || self.library.open
            || self.welcome.open
        {
            self.input.pad_touching = false;
            if let Some(system) = &mut self.session.system {
                system.input_mut().stylus = None;
            }
        } else {
            self.update_stylus(ctx);
        }
    }

    /// Run/pause, step and reset.
    fn apply_run_requests(&mut self, ctx: &egui::Context, run: &RunRequests) {
        if run.toggle {
            if let Some(audio) = &self.session.audio.output {
                self.session.audio.error = audio.clear().err();
            }
            self.session.running = !self.session.running;
            if self.session.running {
                self.session.next_frame_at = Instant::now();
            }
        }
        if run.step {
            self.session.running = false;
        }
        if run.reset
            && let Some(system) = &mut self.session.system
        {
            system.reset();
            self.display.presenter.invalidate();
            // The restarted program knows nothing of a call or link session.
            self.web_link.unplug();
            self.modem.unplug();
            self.session.states.rewind.clear();
            self.debugger.memory.heatmap.reset();
            ctx.request_repaint();
            if let Some(audio) = &self.session.audio.output {
                self.session.audio.error = audio.clear().err();
            }
            self.session.cartridge_tap.cancel(system.input_mut());
            self.session.carts.auto_launch = None;
            self.session.carts.fast_launch = false;
            self.session.status = "Machine reset".to_owned();
        }
    }

    /// Runs the frames that are due (or one instruction when stepping) and
    /// feeds the audio device.
    fn advance_emulation(&mut self, ctx: &egui::Context, step: bool) {
        if step {
            if let Some(system) = &mut self.session.system {
                system.step();
                ctx.request_repaint();
            }
        } else if self.session.system.is_some() {
            if self.fast_launching() {
                self.run_fast_launch(FAST_LAUNCH_BUDGET);
                ctx.request_repaint();
            }
            self.run_due_frames();
            let now = Instant::now();
            self.submit_audio();
            if now >= self.session.next_frame_at {
                // Too far behind (e.g. window was blocked): drop frames rather than spiral.
                self.session.next_frame_at = now;
            }
        }
    }

    /// Runs the frames whose deadlines have come, at most
    /// `MAX_FRAMES_PER_UPDATE`, while running and not rewinding or fast-launching.
    fn run_due_frames(&mut self) {
        // Fixed timestep: deadlines advance by one period so frame pacing
        // does not depend on the display refresh rate. A frame runs on the
        // refresh nearest its deadline (up to half a refresh early),
        // judged on the smoothed refresh clock so jitter cannot flip it.
        let period = Duration::from_secs_f64(1.0 / TARGET_FPS);
        let present = self.session.present_clock.tick(Instant::now());
        let lead = self
            .session.present_clock
            .interval()
            .map_or(Duration::ZERO, |interval| (interval / 2).min(period / 2));
        let mut frames_run = 0;
        while self.session.running
            && self.session.carts.sibling.question().is_none()
            && self.session.states.rewind_hold.is_none()
            && !self.fast_launching()
            && frames_run < MAX_FRAMES_PER_UPDATE
            && present + lead >= self.session.next_frame_at
        {
            self.run_one_frame();
            self.session.next_frame_at += period;
            frames_run += 1;
        }
    }

    /// Passes the samples made since the last call to the audio device.
    fn submit_audio(&mut self) {
        let fast_launching = self.fast_launching();
        if let Some(system) = &mut self.session.system {
            let dropped = system.audio_mut().take_dropped_samples();
            if dropped != 0 {
                self.session.audio.error = Some(format!(
                    "Audio synthesis overrun: dropped {dropped} samples"
                ));
            }
            if let Some(audio) = &self.session.audio.output {
                if let Err(error) = audio.submit(
                    system.audio_mut().drain_speaker_samples(),
                    self.session.running
                        && !self.session.audio.muted
                        && self.session.carts.prompt.is_none()
                        && !fast_launching
                        && self.session.states.rewind_hold.is_none(),
                    self.session.audio.volume,
                    self.settings.audio_profile,
                ) {
                    self.session.audio.error = Some(error);
                }
                if let Some(error) = audio.error() {
                    self.session.audio.error = Some(error);
                }
            } else {
                system.audio_mut().clear_samples();
            }
        }
    }

    fn show_status_bar(&mut self, ctx: &egui::Context) {
        if let Some(notice) = self.input.typing.take_notices().pop() {
            self.session.status = format!("Keyboard typing: {notice}");
        }
        match self.display.chrome {
            Chrome::Docked => {
                egui::TopBottomPanel::bottom("status").show(ctx, |ui| self.status_contents(ui));
            }
            Chrome::Overlay => fullscreen::overlay_bar(
                ctx,
                "status_overlay",
                false,
                egui::Frame::side_top_panel(&ctx.style()),
                |ui| self.status_contents(ui),
            ),
            Chrome::Hidden => {}
        }
    }

    /// The status message, input indicator, FPS and settings errors.
    fn status_contents(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            // FPS first, from the right; the status takes what is left.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.fps_readout(ui);
                ui.separator();
                let input = self
                    .session.system
                    .as_ref()
                    .map(|system| *system.bus().input())
                    .unwrap_or_default();
                input_indicator::show(ui, input);
                ui.separator();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    self.status_badges(ui);
                    ui.add(egui::Label::new(&self.session.status).truncate());
                    self.show_typing_badge(ui);
                });
            });
        });
        for error in [&self.input.controls.bindings.error, &self.settings.error]
            .into_iter()
            .flatten()
        {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
    }

    /// The game screen, with the touch grid and rewind overlays. Fullscreen
    /// uses the whole display, with black around the picture.
    fn show_screen(&mut self, ctx: &egui::Context) {
        if let Some(worker) = &self.library.pictures.worker {
            // Thumbnails wait while a game is being played.
            worker.set_paused(!self.library.open);
        }
        if self.library.open {
            self.display.screen_rect = None;
            // The game screen comes back in place, not from where it was.
            self.display.screen_move = Default::default();
            let actions = egui::CentralPanel::default()
                .show(ctx, |ui| self.show_library(ui))
                .inner;
            for action in actions {
                self.apply_library_action(action);
                ctx.request_repaint();
            }
            return;
        }
        let mut panel = egui::CentralPanel::default();
        // Black around the picture; the BIOS panel keeps the theme's colours.
        if self.display.fullscreen.on && self.session.system.is_some() {
            panel = panel.frame(egui::Frame::NONE.fill(egui::Color32::BLACK));
        }
        panel.show(ctx, |ui| {
            let pixels_per_point = ui.ctx().pixels_per_point();
            let area = ui.available_rect_before_wrap();
            // Where the frame does not fit, the screen is shown without it.
            let framed = self
                .settings
                .device_frame
                .then(|| {
                    crate::screen_frame::framed_screen_rect(
                        area,
                        self.settings.scaling,
                        pixels_per_point,
                    )
                })
                .flatten();
            let frame = framed.is_some();
            let target = framed
                .unwrap_or_else(|| screen_rect_in(area, self.settings.scaling, pixels_per_point));
            let now = ui.ctx().input(|input| input.time);
            let rect = self.display.screen_move.place(
                target,
                (self.settings.scaling, frame),
                now,
                self.settings.transitions,
            );
            let scale = whole_device_scale(rect, pixels_per_point);
            if let Some(texture) = self.update_screen_texture(ui.ctx(), scale) {
                if self.display.presenter.settling() || self.display.screen_move.moving() {
                    // Fades and moves go on even while the game is paused.
                    ui.ctx().request_repaint();
                }
                if frame {
                    crate::screen_frame::paint_device_frame(ui.painter(), rect);
                }
                let response = ui.allocate_rect(rect, egui::Sense::hover());
                egui::Image::new((texture, rect.size())).paint_at(ui, rect);
                if self.settings.lcd_grid {
                    let unlit = crate::presentation::unlit_colour(
                        &self.settings.lcd_pens(),
                        self.settings.picture,
                    );
                    crate::presentation::paint_pixel_grid(
                        ui.painter(),
                        rect,
                        pixels_per_point,
                        unlit,
                    );
                }
                self.display.screen_rect = Some(response.rect);
                self.paint_screen_overlays(ui, response.rect);
            } else {
                self.display.screen_rect = None;
                self.show_bios_needed(ui);
            }
        });
    }

    /// Uploads the current frame, adjusted and filtered for display, to the
    /// screen texture; `None` without a system. `scale` is the whole number
    /// of device pixels per console pixel.
    fn update_screen_texture(
        &mut self,
        ctx: &egui::Context,
        scale: usize,
    ) -> Option<egui::TextureId> {
        let system = self.session.system.as_ref()?;
        if self.display.screen.is_none() {
            self.display.presenter.invalidate();
        }
        // Only a changed frame or setting is rebuilt and uploaded.
        let look = Look {
            filter: self.settings.screen_filter,
            adjust: self.settings.picture,
            ghosting: self.settings.lcd_ghosting,
            source: self.colouring_id(),
            transitions: self.settings.transitions,
        };
        let now = ctx.input(|input| input.time);
        if let Some((image, options)) = self.display.presenter.update(
            &system.framebuffer_rgba_with_bios_colour(self.settings.bios_colour),
            look,
            scale,
            now,
        ) {
            match &mut self.display.screen {
                Some(texture) => texture.set(image, options),
                None => self.display.screen = Some(ctx.load_texture("gamecom-screen", image, options)),
            }
        }
        self.display.screen.as_ref().map(TextureHandle::id)
    }

    /// Identifies how the framebuffer is coloured, so a change of palette,
    /// BIOS colour or colour packs crossfades.
    fn colouring_id(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.settings.lcd_pens().hash(&mut hasher);
        self.settings.bios_colour.hash(&mut hasher);
        self.settings.colour_packs.hash(&mut hasher);
        hasher.finish()
    }

    /// The touch grid, when shown, and the rewind overlay while rewinding.
    fn paint_screen_overlays(&self, ui: &egui::Ui, rect: egui::Rect) {
        self.paint_paused_overlay(ui, rect);
        self.paint_pad_cursor(ui, rect);
        if self.settings.show_touch_grid {
            self.paint_touch_grid(ui.painter(), rect, self.hovered_touch_cell(ui.ctx()));
        }
        if let (Some(hold), Some(system)) = (&self.session.states.rewind_hold, &self.session.system) {
            let frame = system.frame();
            rewind::paint_overlay(
                ui.painter(),
                rect,
                hold.start_frame.saturating_sub(frame) as f64 / TARGET_FPS,
                self.session.states.rewind.seconds_available(frame, TARGET_FPS),
            );
        }
    }

    fn request_next_repaint(&self, ctx: &egui::Context) {
        if self.session.running {
            // Repaint every refresh and let vsync pace the loop: egui subtracts
            // a predicted 1/60 s frame time from `request_repaint_after`, so a
            // wait of under one emulated frame would round to zero anyway.
            ctx.request_repaint();
        } else if self.session.emu_fps.fps > 0.0 {
            // Keep repainting until the paused readout has decayed to zero.
            ctx.request_repaint_after(FPS_WINDOW);
        } else if self.input.gamepads.has_any() {
            // Keep reading the pads, so their events do not pile up and
            // plugging or unplugging one shows.
            ctx.request_repaint_after(gamepad::IDLE_POLL);
        }
        if self.input.controls.open && self.input.gamepads.has_any() {
            // The Controls window's live preview and button capture.
            ctx.request_repaint_after(gamepad::PREVIEW_POLL);
        }
    }

    /// The debugger side panel. Returns whether "add breakpoint" was pressed
    /// and a breakpoint to remove, if any.
    fn show_debugger_panel(&mut self, ctx: &egui::Context) -> (bool, Option<u16>) {
        let mut breakpoint_requests = (false, None);
        egui::SidePanel::right("debugger")
            .resizable(true)
            .default_width(300.0)
            .show(ctx, |ui| {
                ui.heading("Debugger");
                if let Some(system) = &self.session.system {
                    cpu_state(ui, system);
                    ui.separator();
                    breakpoint_requests =
                        breakpoint_list(ui, system, &mut self.debugger.breakpoint_input);
                    ui.separator();
                    disassembly(ui, system);
                } else {
                    ui.label("Load a BIOS to start emulation.");
                }
                ui.separator();
                ui.label("Choose Input > Controls… to view or change keyboard bindings.");
                ui.label("Hold the left mouse button on the screen to use the stylus.");
                ui.label("At the BIOS menu, use Emulation > Launch cartridge or hold the Cartridge icon.");
            });
        breakpoint_requests
    }
}

/// Frame and cycle counts, the CPU's control registers and r0-rF.
fn cpu_state(ui: &mut egui::Ui, system: &System) {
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
}

/// The breakpoint entry and the breakpoints set. Returns whether Add was
/// pressed and a breakpoint to remove, if any.
fn breakpoint_list(ui: &mut egui::Ui, system: &System, input: &mut String) -> (bool, Option<u16>) {
    let mut add = false;
    let mut remove = None;
    ui.horizontal(|ui| {
        ui.label("Breakpoint");
        ui.add(egui::TextEdit::singleline(input).id(egui::Id::new("breakpoint_input")));
        if ui
            .button("Add")
            .on_hover_text("Pause when the CPU reaches this address (hex)")
            .clicked()
        {
            add = true;
        }
    });
    for &address in system.breakpoints() {
        ui.horizontal(|ui| {
            ui.monospace(format!("{address:04X}"));
            if ui.small_button("Remove").clicked() {
                remove = Some(address);
            }
        });
    }
    (add, remove)
}

/// The twelve instructions from PC, the current one highlighted.
fn disassembly(ui: &mut egui::Ui, system: &System) {
    ui.label("Disassembly");
    let mut address = system.cpu().pc;
    for _ in 0..12 {
        let instr = decode(address, |at| system.peek(at));
        let text = format!("{:04X}: {}", address, format_instr(&instr));
        if address == system.cpu().pc {
            ui.monospace(
                egui::RichText::new(text)
                    .strong()
                    .color(crate::theme::tokens(ui).accent),
            );
        } else {
            ui.monospace(text);
        }
        address = instr.next_addr();
    }
}

/// How the screen fills the space it has (Video > Scaling).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ScreenScaling {
    /// As large as fits, keeping the aspect ratio.
    Fit,
    /// The largest whole multiple of 200x160 device pixels that fits, so
    /// every console pixel is the same size.
    Integer,
    /// All the space, ignoring the aspect ratio.
    Stretch,
}

impl ScreenScaling {
    pub(crate) const ALL: [Self; 3] = [Self::Fit, Self::Integer, Self::Stretch];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Fit => "fit",
            Self::Integer => "integer",
            Self::Stretch => "stretch",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|scaling| scaling.id().eq_ignore_ascii_case(id))
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Fit => "Fit",
            Self::Integer => "Integer",
            Self::Stretch => "Stretch",
        }
    }

    pub(crate) fn hint(self) -> &'static str {
        match self {
            Self::Fit => "As large as fits, keeping the screen's shape",
            Self::Integer => "Whole multiples only: every pixel the same size, maybe with a border",
            Self::Stretch => "Fill the space, ignoring the screen's shape",
        }
    }
}

/// Whole device pixels per console pixel for a screen drawn in `rect`, at
/// least 1. Allows for the rounding in `rect`'s stored corners, which at
/// fractional display scales can leave an exact 3x a hair under 3.
pub(crate) fn whole_device_scale(rect: egui::Rect, pixels_per_point: f32) -> usize {
    let native = Vec2::new(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32);
    let scale = (rect.size() * pixels_per_point / native).min_elem();
    ((scale + 1e-3).floor() as usize).max(1)
}

/// Where the screen goes in `area`: scaled by `scaling`, never smaller than
/// 1:1, centred (top-left aligned on an axis where it does not fit), and on
/// whole device pixels.
pub(crate) fn screen_rect_in(
    area: egui::Rect,
    scaling: ScreenScaling,
    pixels_per_point: f32,
) -> egui::Rect {
    let native = Vec2::new(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32);
    let ratio = area.size() / native;
    let size = match scaling {
        ScreenScaling::Fit => native * ratio.min_elem().max(1.0),
        ScreenScaling::Integer => {
            // Whole device pixels per console pixel.
            // At least 1:1 in points, as the other modes are.
            let factor = (ratio.min_elem() * pixels_per_point)
                .floor()
                .max(pixels_per_point.ceil());
            native * factor / pixels_per_point
        }
        ScreenScaling::Stretch => area.size().max(native),
    };
    let min = area.min + ((area.size() - size) / 2.0).max(Vec2::ZERO);
    let snap = |value: f32| (value * pixels_per_point).round() / pixels_per_point;
    egui::Rect::from_min_size(egui::pos2(snap(min.x), snap(min.y)), size)
}
