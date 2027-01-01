// Release builds open no console window on Windows; stderr goes to the log
// file instead (see `app_log`).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod app_log;
mod app_state;
mod audio;
mod battery;
mod bios_source;
mod cart_panel;
mod cart_start;
mod colourizer;
mod controls;
mod cpu_window;
mod crash;
mod explain;
mod frame_blend;
mod fullscreen;
mod gamepad;
mod graphics_viewer;
mod hotkeys;
mod input;
mod input_indicator;
mod keep_data;
mod input_profile;
mod instance;
mod library;
mod memory_viewer;
mod menus;
mod link_play_window;
mod local_link;
mod modem_window;
mod net;
mod options;
mod pacing;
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
mod sound;
mod speed;
mod state_picker;
mod state_preview;
mod stylus;
mod theme;
mod toast;
mod typing;
mod ui;
mod update_check;
mod version;
mod web_link_window;
mod welcome;
mod whats_new;

use cart_panel::*;
use cart_start::CartStart;
use options::*;
use session::*;
use ui::*;

use app_state::{ConfigFile, Debugger, Display, Input, Session};
use menus::ToolbarRequest;
use toast::ToastKind;

use memory_viewer::{MemoryHost, MemoryRegion, MemoryViewer, memory_viewport_id};

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use controls::{Capture, Control, KeyBindings};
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
    /// The machine, its cartridges and save states, and running it.
    session: Session,
    /// The screen picture, its layout and fullscreen.
    display: Display,
    /// Keyboard, controllers and stylus: bindings and what is held.
    input: Input,
    settings: ConfigFile<DesktopSettings>,
    debugger: Debugger,
    colourizer: colourizer::Colourizer,
    web_link: web_link_window::WebLinkWindow,
    modem: modem_window::ModemWindow,
    link_play: link_play_window::LinkPlayWindow,
    palette_editor: palettes::PaletteEditor,
    about: about::AboutWindow,
    whats_new: whats_new::WhatsNew,
    update_check: update_check::UpdateCheck,
    hotkeys: hotkeys::HotkeyWindow,
    toasts: toast::Toasts,
    state_picker: state_picker::StatePicker,
    welcome: welcome::Welcome,
    preferences: preferences::Preferences,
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
        self.session.audio.output = None;
        match audio::AudioOutput::new() {
            Ok(output) => {
                self.session.audio.output = Some(output);
                self.session.audio.error = None;
            }
            Err(error) => {
                eprintln!("{error}");
                self.session.audio.error = Some(error);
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
            (app.session.patch_set, app.session.patch_files_error) =
                cart_panel::load_patch_files(&path.with_file_name("patches"));
        }
        app.open_audio();
        app.input.gamepads = gamepad::Gamepads::open();
        if let Some(error) = &app.input.gamepads.error {
            eprintln!("{error}");
            if app.session.status.is_empty() {
                app.session.status = error.clone();
            }
        }
        app.session.carts.command_line = command_line_cart;
        // A new settings file: the welcome guide walks through setting up.
        let new_user = !app.settings.welcome_done;
        if new_user {
            app.open_welcome();
        }
        // The first start after an update shows what changed, and the daily
        // update check starts when it is due.
        let seen = app
            .whats_new
            .note_startup(&mut app.settings.last_seen_version, new_user);
        // Not in the packaging start check, which must not use the network.
        let checked = !exit_after_start
            && app
                .update_check
                .on_startup(&cc.egui_ctx, &mut app.settings.updates);
        if seen || checked {
            app.settings.save_keeping_notice();
        }
        app.load_startup_bios();
        app
    }

    fn with_settings(
        system: Option<System>,
        status: String,
        bindings_path: Result<PathBuf, String>,
    ) -> Self {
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
        let settings = ConfigFile::<DesktopSettings>::load_desktop(settings_path);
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
            settings.configure_system(system);
        }
        Self {
            session: Session::new(
                system,
                status,
                states_dir,
                battery::BatteryRam::new(battery_path),
                cheats,
                &settings,
            ),
            display: Display::new(),
            input: Input::new(bindings, pad_bindings, bindings_path.clone()),
            settings,
            debugger: Debugger::default(),
            colourizer: colourizer::Colourizer::default(),
            web_link: web_link_window::WebLinkWindow::default(),
            modem: modem_window::ModemWindow::default(),
            link_play: link_play_window::LinkPlayWindow::default(),
            palette_editor: palettes::PaletteEditor::default(),
            about: about::AboutWindow::default(),
            whats_new: whats_new::WhatsNew::default(),
            update_check: update_check::UpdateCheck::default(),
            hotkeys: hotkeys::HotkeyWindow::default(),
            toasts: toast::Toasts::default(),
            state_picker: state_picker::StatePicker::default(),
            welcome: welcome::Welcome::default(),
            preferences: preferences::Preferences::default(),
            library: library::Library::new(library_path),
            instance: None,
            startup: Startup::default(),
        }
    }

    /// The memory viewer and the parts of the app it may use.
    fn memory_and_host(&mut self) -> (&mut MemoryViewer, MemoryHost<'_>) {
        let host = MemoryHost {
            system: &mut self.session.system,
            running: self.session.running,
            states_dir: &self.session.states.dir,
        };
        (&mut self.debugger.memory, host)
    }
}

/// Actions that span the session, input and display: the one place that
/// coordinates them, so each feature's own code touches only its part.
impl DesktopApp {
    /// The settings with the session, for the setting widgets and options.
    pub(crate) fn settings_ctx(&mut self) -> app_state::SettingsContext<'_> {
        app_state::SettingsContext {
            settings: &mut self.settings,
            session: &mut self.session,
        }
    }

    /// Applies a toolbar request other than run control and cartridge actions.
    pub(crate) fn apply_toolbar_request(&mut self, ctx: &egui::Context, request: ToolbarRequest) {
        match request {
            ToolbarRequest::Toggle
            | ToolbarRequest::Step
            | ToolbarRequest::FrameAdvance
            | ToolbarRequest::Reset
            | ToolbarRequest::Cart(_) => unreachable!("handled by update_ui"),
            ToolbarRequest::SaveSettings => self.save_settings(),
            ToolbarRequest::LoadBiosDialog => self.load_bios_dialog(),
            ToolbarRequest::LoadBiosFromEnv => self.load_bios_from_env(),
            ToolbarRequest::UseOpenBios => self.choose_open_bios(),
            ToolbarRequest::ToggleControls => self.set_controls_open(!self.input.controls.open, ctx),
            ToolbarRequest::SetAutoPowerOffDisabled(disabled) => {
                self.settings_ctx().set_auto_power_off_disabled(disabled)
            }
            ToolbarRequest::SetSound(sound) => self.settings_ctx().set_sound(sound),
            ToolbarRequest::RestartAudio => self.open_audio(),
            ToolbarRequest::SetOverclock(percent) => self.settings_ctx().set_overclock(percent),
            ToolbarRequest::SetDmaTiming(enabled) => self.settings_ctx().set_dma_timing(enabled),
            ToolbarRequest::ToggleKeyboardTyping => self.toggle_keyboard_typing(),
            ToolbarRequest::QuickSave => self.quick_save(),
            ToolbarRequest::QuickLoad => self.quick_load(),
            ToolbarRequest::Rewind => self.rewind(),
            ToolbarRequest::ToggleFastForward => {
                self.session.status = self.session.speed.toggle_fast(self.settings.game_speed);
            }
            ToolbarRequest::ToggleSlowMotion => {
                self.session.status = self.session.speed.toggle_slow(self.settings.game_speed);
            }
            ToolbarRequest::SaveStateDialog => self.save_state_dialog(),
            ToolbarRequest::LoadStateDialog => self.load_state_dialog(),
            ToolbarRequest::LaunchCart => self.session.launch_from_bios_menu(),
            ToolbarRequest::BootIntoGame => self.boot_into_game(),
            ToolbarRequest::PaletteChanged => {
                self.settings_ctx().apply_palette();
                self.save_settings();
            }
            ToolbarRequest::EditPalettes => self.palette_editor.open = true,
            ToolbarRequest::ChooseGamesFolder => {
                self.apply_library_action(library::LibraryAction::ChooseFolder)
            }
            ToolbarRequest::GamesFolderChanged => {
                if self.library.open && self.library.folder != self.settings.games_folder() {
                    self.rescan_library();
                }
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

    /// Power-cycles the machine and starts afresh.
    pub(crate) fn boot(&mut self) {
        self.boot_to(self.settings.cart_start);
    }

    /// [`Self::boot`], with a slot 1 cartridge started as `start` says.
    pub(crate) fn boot_to(&mut self, start: CartStart) {
        if self.session.system.is_some() {
            // A new picture appears at once, not out of the last game's.
            self.display.presenter.restart();
        }
        self.power_cycle(start);
    }

    /// Whether fast-forward, slow motion and frame advance can be used: with
    /// a machine, and not linked to another one, which must stay in step.
    pub(crate) fn game_speed_available(&self) -> bool {
        self.session.system.is_some() && !self.link_play.remote()
    }

    /// Runs one emulated frame with the cartridge tap, auto-launch and the
    /// keyboard typist applied.
    pub(crate) fn run_one_frame(&mut self) {
        // A lockstep link that waited left the last frame unfinished.
        let resuming = self.link_play.waiting();
        let Some(system) = self.session.prepare_frame() else {
            return;
        };
        let user_stylus = self.input.typing.before_frame(system, resuming);
        self.emulate_frame(user_stylus);
    }

    /// Loads the save state at `path`, called `label` in messages.
    pub(crate) fn load_state_from(&mut self, path: &std::path::Path, label: &str) {
        if self.load_state_file(path, label) {
            self.display.presenter.invalidate();
        }
    }

    /// F8 and Tools > Keyboard typing.
    pub(crate) fn toggle_keyboard_typing(&mut self) {
        self.settings.keyboard_typing = !self.settings.keyboard_typing;
        self.save_settings();
        let on = self.settings.keyboard_typing;
        let profile = self.input.typing.sync(on, self.session.system.as_ref());
        self.session.status = typing::Typing::switched_message(on, profile);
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
        if let Some(system) = &mut self.session.system {
            self.session.carts.end_auto_launch(system);
            // No window is left to show it in; the log keeps it.
            let _ = self.session.battery.save(system);
            if let Some(error) = &self.session.battery.save_error {
                eprintln!("{error}");
            }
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
