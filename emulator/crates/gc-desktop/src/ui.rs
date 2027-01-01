//! The main window: menus, toolbar, debugger controls, the screen and the
//! frame loop.

use super::*;
use crate::fullscreen::Chrome;
use crate::hotkeys::Hotkey;
use crate::presentation::Look;

mod layout;
pub(crate) use layout::*;

mod debugger_panel;
use debugger_panel::*;

pub(crate) const TARGET_FPS: f64 = 59.732155;

pub(crate) const MAX_FRAMES_PER_UPDATE: u32 = 4;

/// The longest one update spends running fast-forward frames.
const FAST_FORWARD_BUDGET: Duration = Duration::from_millis(12);

pub(crate) const FPS_WINDOW: Duration = Duration::from_millis(500);

/// Run controls asked for this frame, from the toolbar, the Colourizer or
/// the keyboard.
#[derive(Default)]
pub(crate) struct RunRequests {
    pub(crate) toggle: bool,
    pub(crate) step: bool,
    /// Pause and run one frame.
    pub(crate) frame_advance: bool,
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
    /// The fast-forward key is held.
    pub(crate) fast_forward: bool,
    pub(crate) slow_motion: bool,
    /// Pressed, or repeating while held.
    pub(crate) frame_advance: bool,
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
    /// Backspace rewinds and ` fast-forwards only while typing is off.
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
        let held = |key| enabled && !typing && input.modifiers.is_none() && input.key_down(key);
        Shortcuts {
            buttons,
            toggle: shortcut(Hotkey::RunPause.key()),
            step: shortcut(Hotkey::Step.key()),
            reset: shortcut(Hotkey::Reset.key()),
            save: shortcut(Hotkey::SaveState.key()),
            load: shortcut(Hotkey::LoadState.key()),
            touch_grid: shortcut(Hotkey::TouchGrid.key()),
            colourize: shortcut(Hotkey::Colourize.key()),
            rewind: held(Hotkey::Rewind.key()),
            fast_forward: held(Hotkey::FastForward.key()),
            slow_motion: shortcut(Hotkey::SlowMotion.key()),
            frame_advance: enabled
                && input.modifiers.is_none()
                && input.num_presses(Hotkey::FrameAdvance.key()) > 0,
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

/// Frames a lockstep link may fall behind while it waits for the other
/// player and still catch up; past this it drops them, as after a pause.
const LINK_CATCH_UP_FRAMES: f64 = 4.0;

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

    /// Keys typed outside any text field: fullscreen, library, preferences and
    /// the emulator shortcuts.
    fn keyboard_shortcuts(
        &mut self,
        ctx: &egui::Context,
        controls_were_open: bool,
        keyboard_was_focused: bool,
        menu_open: bool,
        run: &mut RunRequests,
    ) {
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
        run.frame_advance |= keys.frame_advance;
        run.frame_advance &= self.game_speed_available();
        run.reset |= keys.reset;
        self.apply_shortcuts(ctx, &keys);
        if keys.open_cart && self.session.system.is_some() {
            self.apply_cart_action(CartAction::Insert(0));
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
        let menu_open = stylus::menu_open(ctx);
        self.display.chrome = self.display.fullscreen.chrome(ctx, menu_open, Instant::now());
        self.display.fullscreen.leave_before_close(ctx);
        let (chrome, fullscreen) = (self.display.chrome, self.display.fullscreen.on);
        for request in self.show_toolbar(ctx, chrome, fullscreen) {
            match request {
                ToolbarRequest::Toggle => run.toggle = true,
                ToolbarRequest::Step => run.step = true,
                ToolbarRequest::FrameAdvance => run.frame_advance = true,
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

        self.keyboard_shortcuts(
            ctx,
            controls_were_open,
            keyboard_was_focused,
            menu_open,
            &mut run,
        );

        if self.library.open {
            // The game waits behind the home screen.
            run.toggle = false;
            run.step = false;
            run.frame_advance = false;
        }
        self.route_stylus(ctx, controls_were_open);
        run.toggle |= self.background_pause(ctx, run.toggle || run.step || run.frame_advance);
        self.apply_run_requests(ctx, &run);
        if self.library.open {
            // Nothing runs behind the home screen.
            self.session.running = false;
        }
        let frame_before = self.session.system.as_ref().map(System::frame);
        let counting = !self.session.carts.fast_launch;
        self.advance_emulation(ctx, &run);
        if let (Some(before), Some(system)) = (frame_before, &self.session.system)
            && counting
        {
            self.library.record_play(system.frame().saturating_sub(before));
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
        self.finish_homebrew();
        self.show_screen(ctx);
        let can_ask = !self.welcome.open;
        if self.update_check.show(
            ctx,
            &mut self.settings.updates,
            &mut self.toasts,
            can_ask,
        ) {
            self.save_settings();
        }
        self.toasts.show(ctx, free);
        // Only one modal at a time: a cartridge prompt waits until the welcome
        // guide closes, until the windows the guide hands over to close, and
        // until What's new (open by itself after an update) closes.
        if self.welcome.open {
            let controls = welcome::ControlsSummary::of(&self.input);
            self.show_welcome(ctx, &controls);
        } else if self.input.controls.open || self.hotkeys.open || self.whats_new.open {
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
        self.link_play.show(ctx, self.session.system.as_mut());
        self.debugger.cpu.show(ctx, self.session.system.as_ref());
        self.show_palette_editor(ctx);
        self.about.show(ctx);
        self.whats_new.show(ctx);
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
            self.settings_ctx().apply_palette();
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
        let (pad_fast, pad_slow) = self
            .input
            .gamepads
            .speed_buttons(&self.input.controls.pad, &news.pressed);
        self.input.gamepads.first_pad_stylus = self.link_play.local_mut().is_some();
        let pad_buttons = self.input.gamepads.buttons_per_player(&self.input.controls.pad);
        ctx.input(|input| {
            let shortcuts_enabled = keyboard_enabled && input.focused;
            self.input.pad_input_allowed = shortcuts_enabled;
            if shortcuts_enabled {
                self.input.typing.collect(input);
            }
            let keyboard =
                self.input.controls
                    .keyboard
                    .update(input, keyboard_enabled, &self.input.controls.bindings);
            let pads = if shortcuts_enabled { pad_buttons } else { [0; gamepad::PLAYERS] };
            let buttons = self.link_play.route_buttons(keyboard, pads);
            let mut keys = Shortcuts::read(input, buttons, shortcuts_enabled, typing);
            // Off while the Controls window is open, as the keys are.
            if shortcuts_enabled {
                keys.fast_forward |= pad_fast;
                keys.slow_motion |= pad_slow;
            }
            keys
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
        self.session.speed.hold(keys.fast_forward);
        if keys.slow_motion && self.game_speed_available() {
            self.apply_toolbar_request(ctx, ToolbarRequest::ToggleSlowMotion);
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
            || self.link_play.blocks_pointer(ctx)
            || self.palette_editor.blocks_pointer(ctx)
            || self.debugger.cpu.blocks_pointer(ctx)
            || self.library.open
            || self.welcome.open
        {
            self.input.pad_touching = false;
            if let Some(system) = &mut self.session.system {
                system.input_mut().stylus = None;
            }
            if let Some(local) = self.link_play.local_mut() {
                local.update_stylus(ctx, false);
            }
        } else {
            self.update_stylus(ctx);
            if let Some(local) = self.link_play.local_mut() {
                local.update_stylus(ctx, true);
            }
        }
    }

    /// Touches the console's stylus where the mouse or a pad presses the screen.
    pub(crate) fn update_stylus(&mut self, ctx: &egui::Context) {
        let screen = self.display.screen_rect;
        self.input.update_stylus(ctx, screen, self.session.system.as_mut());
    }

    /// Run/pause, step and reset.
    pub(crate) fn apply_run_requests(&mut self, ctx: &egui::Context, run: &RunRequests) {
        if run.toggle {
            if let Some(audio) = &self.session.audio.output {
                self.session.audio.error = audio.clear().err();
            }
            self.session.running = !self.session.running;
            if self.session.running {
                self.session.pacing.restart(Instant::now());
            }
        }
        if run.step || run.frame_advance {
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
            self.session.carts.cancel_launch(Some(system));
            self.keep_saved_data();
            self.session.status = "Machine reset".to_owned();
        }
    }

    /// Runs the frames that are due (or one instruction when stepping) and
    /// feeds the audio device.
    fn advance_emulation(&mut self, ctx: &egui::Context, run: &RunRequests) {
        if run.step {
            // As the frame loop does, wait for the patch question: stepping
            // the unpatched cart would be thrown away when it is answered.
            if self.session.carts.sibling.question().is_none()
                && let Some(system) = &mut self.session.system
            {
                system.step();
                ctx.request_repaint();
            }
        } else if self.session.system.is_some() {
            if self.session.fast_launching() {
                self.run_fast_launch(FAST_LAUNCH_BUDGET);
                ctx.request_repaint();
            }
            self.run_due_frames();
            if run.frame_advance && self.session.carts.sibling.question().is_none() {
                // Paused by the request, so no due frame ran.
                self.run_one_frame();
                ctx.request_repaint();
            }
            let now = Instant::now();
            self.submit_audio();
            // A lockstep link that waited a little catches up; one that
            // waited longer (the other player paused) starts afresh.
            let slack = if self.link_play.waiting() {
                ctx.request_repaint();
                Duration::from_secs_f64(LINK_CATCH_UP_FRAMES / TARGET_FPS)
            } else {
                Duration::ZERO
            };
            self.session.pacing.end(now, slack);
        }
    }

    /// Runs the frames that are due (see [`crate::pacing`]), at most
    /// [`pacing::max_frames_per_update`], while running and not rewinding or
    /// fast-launching. Fast-forward also stops at [`FAST_FORWARD_BUDGET`], so
    /// a computer too slow for the speed chosen stays responsive.
    fn run_due_frames(&mut self) {
        let sync = self.settings.display_sync;
        let started = Instant::now();
        let rate = self
            .session
            .speed
            .rate(self.settings.game_speed, self.link_play.remote());
        self.session.pacing.set_rate(rate, started);
        self.session.pacing.begin(started, sync);
        let max_frames = pacing::max_frames_per_update(rate);
        let mut frames_run = 0;
        while self.session.running
            && !self.guide_holds_game()
            && self.session.carts.sibling.question().is_none()
            && self.session.states.rewind_hold.is_none()
            && !self.session.fast_launching()
            && frames_run < max_frames
            && (frames_run == 0 || rate <= 1.0 || started.elapsed() < FAST_FORWARD_BUDGET)
            && self.session.pacing.due()
        {
            self.run_one_frame();
            if self.link_play.waiting() {
                // The frame stopped early for the other player: it carries on
                // at the next update, and its deadline still stands.
                break;
            }
            self.session.pacing.frame_done();
            frames_run += 1;
        }
    }

    /// Passes the samples made since the last call to the audio device.
    fn submit_audio(&mut self) {
        let fast_launching = self.session.fast_launching();
        let held = self.guide_holds_game();
        if let Some(system) = &mut self.session.system {
            let dropped = system.audio_mut().take_dropped_samples();
            if dropped != 0 {
                self.session.audio.error = Some(format!(
                    "Audio synthesis overrun: dropped {dropped} samples"
                ));
            }
            if let Some(audio) = &self.session.audio.output {
                if let Err(error) = audio.submit(
                    system.audio_mut().drain_speaker_frames(),
                    self.session.running
                        && !held
                        && !self.session.audio.muted
                        && self.session.carts.prompt.is_none()
                        && !fast_launching
                        && !self.session.speed.silent(self.link_play.remote())
                        && self.session.states.rewind_hold.is_none(),
                    self.session.audio.volume,
                    self.settings.sound.current().output,
                    self.session.pacing.speed(),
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
                menus::fps_readout(
                    ui,
                    &self.session.emu_fps,
                    &self.display.ui_fps,
                    self.session.pacing.synced(),
                );
                ui.separator();
                let input = self
                    .session.system
                    .as_ref()
                    .map(|system| *system.bus().input())
                    .unwrap_or_default();
                input_indicator::show(ui, input);
                ui.separator();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    self.status_badges(ui, &self.input.gamepads.connected());
                    ui.add(egui::Label::new(&self.session.status).truncate());
                    if self.settings.keyboard_typing {
                        self.input.typing.show_badge(ui);
                    }
                });
            });
        });
        for error in [
            &self.input.controls.bindings.error,
            &self.settings.error,
            &self.session.battery.save_error,
        ]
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
            let style = ScreenStyle {
                scaling: self.settings.scaling,
                device_frame: self.settings.device_frame,
                grid: self.settings.lcd_grid.then(|| {
                    crate::presentation::grid_colour(&self.settings.lcd_pens(), self.settings.picture)
                }),
                pixels_per_point: ui.ctx().pixels_per_point(),
            };
            let mut area = ui.available_rect_before_wrap();
            // Local link play: the other consoles share the area with the first.
            let others = self.link_play.local_mut().map(|local| {
                let mut places = crate::local_link::layout(area, local.consoles());
                area = places.remove(0);
                places
            });
            let (target, frame) = style.place(area);
            let now = ui.ctx().input(|input| input.time);
            let rect = self.display.screen_move.place(
                target,
                (self.settings.scaling, frame),
                now,
                self.settings.transitions,
            );
            let scale = whole_device_scale(rect, style.pixels_per_point);
            if let Some(texture) = self.update_screen_texture(ui.ctx(), scale) {
                if self.display.presenter.settling() || self.display.screen_move.moving() {
                    // Fades and moves go on even while the game is paused.
                    ui.ctx().request_repaint();
                }
                let rect = style.paint(ui, rect, frame, texture);
                self.display.screen_rect = Some(rect);
                self.paint_screen_overlays(ui, rect);
                let (look, bios_colour) = (self.look(), self.settings.bios_colour);
                if let (Some(places), Some(local)) = (others, self.link_play.local_mut()) {
                    local.show(ui, &places, rect, &style, look, bios_colour);
                }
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
        let look = self.look();
        let now = ctx.input(|input| input.time);
        let rgba = system.framebuffer_rgba_with_bios_colour(self.settings.bios_colour);
        let phase = (self.settings.frame_blending && self.session.running)
            .then(|| self.session.pacing.phase())
            .flatten();
        let shown = self.display.blend.apply(&rgba, system.frame(), phase);
        if let Some((image, options)) = self.display.presenter.update(shown, look, scale, now) {
            match &mut self.display.screen {
                Some(texture) => texture.set(image, options),
                None => self.display.screen = Some(ctx.load_texture("gamecom-screen", image, options)),
            }
        }
        self.display.screen.as_ref().map(TextureHandle::id)
    }

    /// How game screens are adjusted and filtered for display.
    fn look(&self) -> Look {
        Look {
            filter: self.settings.screen_filter,
            adjust: self.settings.picture,
            ghosting: self.settings.lcd_ghosting,
            source: self.colouring_id(),
            transitions: self.settings.transitions,
        }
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

    /// The paused, switched-off and rewind overlays, and the touch grid when shown.
    fn paint_screen_overlays(&self, ui: &egui::Ui, rect: egui::Rect) {
        self.paint_paused_overlay(ui, rect);
        self.paint_off_overlay(ui, rect);
        self.input.paint_pad_cursor(ui, rect);
        if self.settings.show_touch_grid {
            let touched = self.session.system.as_ref().and_then(|system| system.bus().input().stylus);
            stylus::paint_touch_grid(
                ui.painter(),
                rect,
                self.display.screen_rect.and_then(|screen| stylus::hovered_touch_cell(ui.ctx(), screen)),
                touched.map(|(column, row)| (column as usize, row as usize)),
            );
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
