// Release builds open no console window on Windows; stderr goes to the log
// file instead (see `app_log`).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod app_log;
mod app_state;
mod audio;
mod battery;
mod cart_panel;
mod colourizer;
mod controls;
mod cpu_window;
mod crash;
mod explain;
mod fullscreen;
mod gamepad;
mod graphics_viewer;
mod hotkeys;
mod input;
mod input_indicator;
mod input_profile;
mod instance;
mod library;
mod memory_viewer;
mod menus;
mod modem_window;
mod options;
mod palettes;
mod player_status;
mod preferences;
mod presentation;
mod rewind;
mod screen_frame;
mod session;
mod setting_widgets;
mod settings;
mod sibling_patch;
mod state_picker;
mod state_preview;
mod theme;
mod toast;
mod typing;
mod ui;
mod web_link_window;
mod welcome;

use cart_panel::*;
use options::*;
use session::*;
use ui::*;

use app_state::{AudioState, CartSlots, ConfigFile, ControlsState, Debugger, SaveStates};
use menus::ToolbarRequest;
use toast::ToastKind;

use memory_viewer::{MemoryHost, MemoryRegion, MemoryViewer, memory_viewport_id};

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use controls::{Capture, Control, KeyBindings, KeyboardState};
use eframe::egui;
use egui::{TextureHandle, TextureOptions, Vec2};
use gc_core::bus::{BankSource, GRID_COLUMNS, GRID_ROWS, InputState};
use gc_core::cheats::Cheat;
use gc_core::cpu::{decode, format_instr};
use gc_core::patches::Patch;
use gc_core::system::{OVERCLOCK_MAX, OVERCLOCK_MIN, OVERCLOCK_STOCK, SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::{Bios, Cart, StopReason, System, savestate};
use gc_enhance::patches::PatchSet;
use presentation::{Ghosting, PictureAdjust, ScreenFilter};
use settings::{DesktopSettings, RememberedCart};

/// Where eframe keeps the main window's geometry, beside the settings.
const WINDOW_FILE_NAME: &str = "window.ron";

const USAGE: &str = "usage: gc-desktop [[--cart] CARTRIDGE.tgc]";

struct DesktopApp {
    audio: AudioState,
    system: Option<System>,
    screen: Option<TextureHandle>,
    /// Applies the picture adjustment and filter to each shown frame.
    presenter: presentation::Presenter,
    /// Game controllers; none in tests.
    gamepads: gamepad::Gamepads,
    /// The stylus cursor the right stick moves.
    pad_cursor: gamepad::PadCursor,
    /// Whether pad input reaches the console this frame (set while reading
    /// the keyboard).
    pad_input_allowed: bool,
    /// Whether the console's stylus is down from a pad tap, not the mouse.
    pad_touching: bool,
    /// Eases the screen into a new layout.
    screen_move: screen_frame::ScreenMove,
    screen_rect: Option<egui::Rect>,
    running: bool,
    next_frame_at: Instant,
    present_clock: PresentClock,
    status: String,
    cartridge_tap: CartridgeTap,
    emu_fps: FpsCounter,
    ui_fps: FpsCounter,
    controls: ControlsState,
    typing: typing::Typing,
    states: SaveStates,
    settings: ConfigFile<DesktopSettings>,
    cheats: ConfigFile<Vec<DesktopCheat>>,
    /// The built-in patches plus those in `patches/*.toml` beside the settings.
    patch_set: PatchSet,
    /// Why the patch definition files were not loaded.
    patch_files_error: Option<String>,
    carts: CartSlots,
    debugger: Debugger,
    colourizer: colourizer::Colourizer,
    web_link: web_link_window::WebLinkWindow,
    modem: modem_window::ModemWindow,
    palette_editor: palettes::PaletteEditor,
    about: about::AboutWindow,
    hotkeys: hotkeys::HotkeyWindow,
    toasts: toast::Toasts,
    state_picker: state_picker::StatePicker,
    welcome: welcome::Welcome,
    preferences: preferences::Preferences,
    /// Why there is no BIOS yet, for the BIOS panel.
    bios_problem: Option<String>,
    /// The current mouse press must not touch the screen: it began off the
    /// screen, on something drawn over it, or while a menu was open.
    stylus_press_blocked: bool,
    /// The console's battery-backed RAM file.
    battery: battery::BatteryRam,
    fullscreen: fullscreen::Fullscreen,
    /// How the menu and status bars are drawn this frame.
    chrome: fullscreen::Chrome,
    /// Emulation was paused because the window lost focus.
    auto_paused: bool,
    /// Since when (egui input time) none of the app's windows has had focus.
    unfocused_since: Option<f64>,
    /// The game library and its home screen.
    library: library::Library,
    /// This window's claim to be the only one; none in tests, or when
    /// several windows are allowed.
    instance: Option<instance::Instance>,
    startup: Startup,
}

/// Once-only work for the first frames of a real run (not tests).
#[derive(Default)]
struct Startup {
    /// The startup time is still to be logged and the window still to be
    /// fitted to its screen.
    pending: bool,
    /// `--exit-after-start`: quit after the first frame (a packaging check).
    exit_after_start: bool,
}

impl DesktopApp {
    fn open_audio(&mut self) {
        self.audio.output = None;
        match audio::AudioOutput::new() {
            Ok(output) => {
                self.audio.output = Some(output);
                self.audio.error = None;
            }
            Err(error) => {
                eprintln!("{error}");
                self.audio.error = Some(error);
            }
        }
    }

    fn new(
        cc: &eframe::CreationContext<'_>,
        command_line_cart: Option<PathBuf>,
        instance: Option<instance::Instance>,
        exit_after_start: bool,
    ) -> Self {
        let settings_path = controls::settings_path();
        let mut app = Self::with_settings(None, String::new(), settings_path.clone());
        if let Some(instance) = &instance {
            instance.watch(cc.egui_ctx.clone());
        }
        app.instance = instance;
        app.startup = Startup {
            pending: true,
            exit_after_start,
        };
        theme::apply(&cc.egui_ctx, app.settings.theme);
        // Before any cartridge goes in, so its file patches are offered.
        if let Ok(path) = &settings_path {
            (app.patch_set, app.patch_files_error) =
                cart_panel::load_patch_files(&path.with_file_name("patches"));
        }
        app.open_audio();
        app.gamepads = gamepad::Gamepads::open();
        if let Some(error) = &app.gamepads.error {
            eprintln!("{error}");
            if app.status.is_empty() {
                app.status = error.clone();
            }
        }
        app.carts.command_line = command_line_cart;
        // A new settings file: the welcome guide walks through setting up.
        if !app.settings.welcome_done {
            app.open_welcome();
        }
        app.load_startup_bios();
        app
    }

    fn with_settings(
        system: Option<System>,
        status: String,
        bindings_path: Result<PathBuf, String>,
    ) -> Self {
        let running = system.is_some();
        let (bindings, pad_bindings) = input_profile::load_bindings(bindings_path.clone());
        let states_dir = match &bindings_path {
            Ok(path) => Ok(path.with_file_name("states")),
            Err(_) => Err(
                "No configuration directory was found; use Save state as… instead of slots."
                    .to_owned(),
            ),
        };
        let settings_path = match &bindings_path {
            Ok(path) => Ok(path.with_file_name(settings::FILE_NAME)),
            Err(_) => Err(
                "No configuration directory was found; cartridge choices last only for this session."
                    .to_owned(),
            ),
        };
        let mut skipped = Vec::new();
        let mut settings = ConfigFile::load(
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
        let battery_path = bindings_path
            .as_ref()
            .map(|path| path.with_file_name(battery::FILE_NAME))
            .map_err(|_| {
                "No configuration directory was found; high scores last only for this session."
                    .to_owned()
            });
        let library_path = bindings_path
            .as_ref()
            .map(|path| path.with_file_name(library::FILE_NAME))
            .map_err(|_| {
                "No configuration directory was found; play times last only for this session."
                    .to_owned()
            });
        let cheats_path = bindings_path
            .as_ref()
            .map(|path| path.with_file_name("cheats.txt"))
            .map_err(|_| "No configuration directory was found for cheats.".to_owned());
        let cheats = ConfigFile::load(cheats_path, read_cheats, || {
            disabled_cheats(gc_host::cheats::builtin())
        });
        let mut system = system;
        if let Some(system) = &mut system {
            system.set_overclock(settings.overclock);
            system.set_dma_timing(settings.dma_timing);
            system
                .audio_mut()
                .set_smooth_sample_starts(settings.smooth_sample_starts);
            system.set_auto_power_off_disabled(settings.disable_auto_power_off);
            system.set_lcd_pens(settings.lcd_pens());
        }
        Self {
            audio: AudioState {
                muted: settings.muted,
                volume: f32::from(settings.volume) / 100.0,
                ..AudioState::default()
            },
            carts: CartSlots {
                startup_pending: system.is_none(),
                ..CartSlots::default()
            },
            system,
            screen: None,
            presenter: presentation::Presenter::default(),
            gamepads: gamepad::Gamepads::default(),
            pad_cursor: gamepad::PadCursor::default(),
            pad_input_allowed: false,
            pad_touching: false,
            screen_move: screen_frame::ScreenMove::default(),
            screen_rect: None,
            running,
            next_frame_at: Instant::now(),
            present_clock: PresentClock::new(),
            status,
            cartridge_tap: CartridgeTap::default(),
            emu_fps: FpsCounter::new(Instant::now()),
            ui_fps: FpsCounter::new(Instant::now()),
            controls: ControlsState {
                bindings,
                pad: pad_bindings,
                keyboard: KeyboardState::default(),
                open: false,
                rebinding: None,
                rebinding_pad: None,
                pad_wait_from: 0,
                notice: String::new(),
                global_path: bindings_path.clone(),
                cart: None,
                profile: false,
            },
            typing: typing::Typing::default(),
            states: SaveStates::new(states_dir),
            settings,
            cheats,
            patch_set: Default::default(),
            patch_files_error: None,
            debugger: Debugger::default(),
            colourizer: colourizer::Colourizer::default(),
            web_link: web_link_window::WebLinkWindow::default(),
            modem: modem_window::ModemWindow::default(),
            palette_editor: palettes::PaletteEditor::default(),
            about: about::AboutWindow::default(),
            hotkeys: hotkeys::HotkeyWindow::default(),
            toasts: toast::Toasts::default(),
            state_picker: state_picker::StatePicker::default(),
            welcome: welcome::Welcome::default(),
            preferences: preferences::Preferences::default(),
            bios_problem: None,
            stylus_press_blocked: false,
            battery: battery::BatteryRam::new(battery_path),
            fullscreen: fullscreen::Fullscreen::default(),
            chrome: fullscreen::Chrome::Docked,
            auto_paused: false,
            unfocused_since: None,
            library: library::Library::new(library_path),
            instance: None,
            startup: Startup::default(),
        }
    }

    /// The memory viewer and the parts of the app it may use.
    fn memory_and_host(&mut self) -> (&mut MemoryViewer, MemoryHost<'_>) {
        let host = MemoryHost {
            system: &mut self.system,
            running: self.running,
            states_dir: &self.states.dir,
        };
        (&mut self.debugger.memory, host)
    }
}

impl DesktopApp {
    /// After the first frame: logs how long startup took and, when the
    /// window does not fit its screen (a small or high-DPI one), maximises
    /// it. Waits for the screen size, which can come a frame or two late.
    fn after_startup(&mut self, ctx: &egui::Context) {
        if !self.startup.pending {
            return;
        }
        let (inner, monitor, maximized) = ctx.input(|input| {
            let viewport = input.viewport();
            (viewport.inner_rect, viewport.monitor_size, viewport.maximized)
        });
        // Some platforms never report the screen size: stop waiting after 2 s.
        if monitor.is_none() && app_log::since_start_ms() < 2000 {
            ctx.request_repaint();
            return;
        }
        self.startup.pending = false;
        eprintln!("First frame {} ms after start", app_log::since_start_ms());
        // The inner size, as the outer one counts invisible resize borders.
        if let (Some(inner), Some(monitor)) = (inner, monitor)
            && maximized != Some(true)
            && (inner.width() > monitor.x || inner.height() > monitor.y)
        {
            eprintln!(
                "The window ({:.0}x{:.0}) is larger than its screen ({:.0}x{:.0}); maximising it",
                inner.width(),
                inner.height(),
                monitor.x,
                monitor.y
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }
        if self.startup.exit_after_start {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Opens what later instances handed over, and comes to the front.
    fn take_instance_requests(&mut self, ctx: &egui::Context) {
        let Some(instance) = &self.instance else {
            return;
        };
        let requests = instance.take_requests();
        if requests.is_empty() {
            return;
        }
        for request in requests {
            if let instance::Request::Open(path) = request {
                self.choose_startup_cart(&path);
            }
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }
}

/// Removes `flag` from `args`; whether it was there.
fn take_flag(args: &mut Vec<OsString>, flag: &str) -> bool {
    let before = args.len();
    args.retain(|arg| arg != flag);
    args.len() != before
}

/// Shows a command-line error: on stderr, and in a dialog in release builds
/// on Windows, which have no console to show stderr.
fn report_usage(message: &str) {
    eprintln!("{message}");
    if cfg!(all(windows, not(debug_assertions))) && !crash::quiet() {
        rfd::MessageDialog::new()
            .set_title(about::APP_NAME)
            .set_description(message)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

/// Parses `[--cart] CARTRIDGE`; `Ok(None)` when no cartridge is given.
fn parse_args(mut args: impl Iterator<Item = OsString>) -> Result<Option<PathBuf>, String> {
    let mut cart = None;
    while let Some(arg) = args.next() {
        let path = match arg.to_str() {
            Some("-h" | "--help") => return Err(USAGE.to_owned()),
            Some("--cart") => args
                .next()
                .ok_or_else(|| format!("--cart needs a file\n{USAGE}"))?,
            Some(flag) if flag.starts_with('-') => {
                return Err(format!("unknown option {flag}\n{USAGE}"));
            }
            _ => arg,
        };
        if cart.replace(PathBuf::from(path)).is_some() {
            return Err(format!("only one cartridge can be given\n{USAGE}"));
        }
    }
    Ok(cart)
}

impl eframe::App for DesktopApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_ui(ctx);
        self.after_startup(ctx);
        self.take_instance_requests(ctx);
    }

    /// Only the main window's size, position, maximised and fullscreen
    /// state are kept between runs (eframe's window persistence), not the
    /// state of egui's own widgets.
    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(system) = &self.system {
            self.battery.save(system);
        }
        if self.library.unsaved_frames > 0 {
            self.library.save_log();
        }
    }
}

fn main() -> eframe::Result<()> {
    app_log::mark_start();
    let settings_path = controls::settings_path();
    let config_dir = settings_path
        .as_ref()
        .ok()
        .and_then(|path| path.parent())
        .map(Path::to_path_buf);
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let exit_after_start = take_flag(&mut args, "--exit-after-start");
    if exit_after_start {
        // A check run by a script: no dialog may wait for an answer.
        crash::set_quiet();
    }
    let command_line_cart = match parse_args(args.into_iter()) {
        Ok(cart) => cart,
        Err(message) => {
            report_usage(&message);
            std::process::exit(if message == USAGE { 0 } else { 2 });
        }
    };
    // One window: a later start hands its cartridge to the running one. It
    // does so before opening the log, which would move the running one's aside.
    let mut instance = None;
    let mut instance_error = None;
    if let (Ok(path), Some(dir)) = (&settings_path, &config_dir)
        && !exit_after_start
        && DesktopSettings::load_reporting(&path.with_file_name(settings::FILE_NAME))
            .map_or(true, |(settings, _)| settings.single_window)
    {
        match instance::claim(dir, command_line_cart.as_deref()) {
            instance::Claim::First(claim) => instance = Some(claim),
            instance::Claim::Handed => return Ok(()),
            instance::Claim::Unavailable(error) => instance_error = Some(error),
        }
    }
    if let Some(dir) = &config_dir {
        app_log::redirect_stderr(&dir.join(app_log::DIR_NAME));
        crash::install(dir.join(crash::DIR_NAME));
    }
    if let Some(error) = instance_error {
        eprintln!("Running as a separate window: {error}");
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 720.0])
            .with_drag_and_drop(true)
            .with_icon(about::window_icon()),
        // Restores the last size, position (kept on a connected monitor)
        // and maximised state over the defaults above.
        persist_window: true,
        persistence_path: settings_path
            .as_ref()
            .ok()
            .map(|path| path.with_file_name(WINDOW_FILE_NAME)),
        ..Default::default()
    };
    let result = eframe::run_native(
        about::APP_NAME,
        options,
        Box::new(move |cc| {
            Ok(Box::new(DesktopApp::new(
                cc,
                command_line_cart,
                instance,
                exit_after_start,
            )))
        }),
    );
    if let Err(error) = &result {
        // Without a console, a failure to open the window would go unseen.
        eprintln!("Could not start: {error}");
        report_usage(&format!("{} could not start: {error}", about::APP_NAME));
    }
    result
}

#[cfg(test)]
mod tests;
