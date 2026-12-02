mod audio;
mod battery;
mod cart_panel;
mod colourizer;
mod controls;
mod cpu_window;
mod graphics_viewer;
mod input;
mod memory_viewer;
mod menus;
mod options;
mod rewind;
mod session;
mod settings;
mod state_preview;
mod typing;
mod ui;
mod modem_window;
mod web_link_window;

use cart_panel::*;
use options::*;
use session::*;
use ui::*;

use memory_viewer::{MemoryHost, MemoryRegion, MemoryTab, MemoryViewer, memory_viewport_id};

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use controls::{Capture, Control, KeyBindings, KeyboardState};
use eframe::egui;
use egui::{ColorImage, TextureHandle, TextureOptions, Vec2};
use gc_core::cheats::Cheat;
use gc_core::cpu::{decode, format_instr};
use gc_core::memory::{BankSource, GRID_COLUMNS, GRID_ROWS, InputState};
use gc_core::patches::Patch;
use gc_core::system::{OVERCLOCK_MAX, OVERCLOCK_MIN, OVERCLOCK_STOCK, SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::{Bios, Cart, StopReason, System, savestate};
use settings::{DesktopSettings, RememberedCart};

const USAGE: &str = "usage: gc-desktop [[--cart] CARTRIDGE.tgc]";

struct DesktopApp {
    audio: Option<audio::AudioOutput>,
    audio_error: Option<String>,
    audio_muted: bool,
    audio_volume: f32,
    system: Option<System>,
    screen: Option<TextureHandle>,
    screen_rect: Option<egui::Rect>,
    running: bool,
    next_frame_at: Instant,
    present_clock: PresentClock,
    breakpoint_input: String,
    status: String,
    cartridge_tap: CartridgeTap,
    emu_fps: FpsCounter,
    ui_fps: FpsCounter,
    bindings: KeyBindings,
    bindings_path: Result<PathBuf, String>,
    bindings_error: Option<String>,
    keyboard: KeyboardState,
    typing: typing::Typing,
    controls_open: bool,
    rebinding: Option<Control>,
    controls_notice: String,
    states_dir: Result<PathBuf, String>,
    state_slot: u8,
    state_preview: Option<(PathBuf, Result<Option<state_preview::Preview>, String>)>,
    state_preview_texture: Option<TextureHandle>,
    /// Recent in-memory snapshots for rewinding.
    rewind: rewind::RewindBuffer,
    /// Set while the rewind key is held.
    rewind_hold: Option<rewind::Hold>,
    settings: DesktopSettings,
    settings_path: Result<PathBuf, String>,
    settings_error: Option<String>,
    cheats_path: Result<PathBuf, String>,
    cheats_error: Option<String>,
    cheats: Vec<DesktopCheat>,
    /// The startup cartridge has not been chosen yet; happens once a BIOS is available.
    startup_pending: bool,
    command_line_cart: Option<PathBuf>,
    cart_prompt: Option<CartPrompt>,
    /// File each slot's cartridge was loaded from, with its CRC32.
    slot_files: [Option<(u32, PathBuf)>; 2],
    slot_warning: Option<String>,
    auto_launch: Option<AutoLaunch>,
    /// Boot into game: run the BIOS boot and auto-launch unthrottled and
    /// silent while `auto_launch` is armed.
    fast_launch: bool,
    graphics: graphics_viewer::GraphicsViewer,
    colourizer: colourizer::Colourizer,
    memory: MemoryViewer,
    web_link: web_link_window::WebLinkWindow,
    modem: modem_window::ModemWindow,
    cpu: cpu_window::CpuWindow,
    /// The console's battery-backed RAM file.
    battery: battery::BatteryRam,
}

impl DesktopApp {
    fn open_audio(&mut self) {
        self.audio = None;
        match audio::AudioOutput::new() {
            Ok(output) => {
                self.audio = Some(output);
                self.audio_error = None;
            }
            Err(error) => {
                eprintln!("{error}");
                self.audio_error = Some(error);
            }
        }
    }

    fn new(cc: &eframe::CreationContext<'_>, command_line_cart: Option<PathBuf>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut app = Self::with_settings(None, String::new(), controls::settings_path());
        app.open_audio();
        app.command_line_cart = command_line_cart;
        app.load_startup_bios();
        app
    }

    fn with_settings(
        system: Option<System>,
        status: String,
        bindings_path: Result<PathBuf, String>,
    ) -> Self {
        let running = system.is_some();
        let (bindings, bindings_error) = match &bindings_path {
            Ok(path) => match KeyBindings::load(path) {
                Ok(bindings) => (bindings, None),
                Err(error) => (
                    KeyBindings::default(),
                    Some(format!("{error}; using defaults.")),
                ),
            },
            Err(error) => (KeyBindings::default(), Some(error.clone())),
        };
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
        let (settings, settings_error) = match &settings_path {
            Ok(path) => match DesktopSettings::load(path) {
                Ok(settings) => (settings, None),
                Err(error) => (
                    DesktopSettings::default(),
                    Some(format!("{error}; using defaults.")),
                ),
            },
            Err(_) => (DesktopSettings::default(), None),
        };
        let battery_path = bindings_path
            .as_ref()
            .map(|path| path.with_file_name(battery::FILE_NAME))
            .map_err(|_| "No configuration directory was found; high scores last only for this session.".to_owned());
        let cheats_path = bindings_path
            .as_ref()
            .map(|path| path.with_file_name("cheats.txt"))
            .map_err(|_| "No configuration directory was found for cheats.".to_owned());
        let (cheats, cheats_error) = match &cheats_path {
            Ok(path) => match read_cheats(path) {
                Ok(cheats) => (cheats, None),
                Err(error) => (disabled_cheats(gc_core::cheats::builtin()), Some(error)),
            },
            Err(error) => (
                disabled_cheats(gc_core::cheats::builtin()),
                Some(error.clone()),
            ),
        };
        let mut system = system;
        if let Some(system) = &mut system {
            system.set_overclock(settings.overclock);
            system.set_dma_timing(settings.dma_timing);
            system
                .audio_mut()
                .set_smooth_sample_starts(settings.smooth_sample_starts);
            system.set_auto_power_off_disabled(settings.disable_auto_power_off);
        }
        Self {
            audio: None,
            audio_error: None,
            audio_muted: false,
            audio_volume: 0.5,
            startup_pending: system.is_none(),
            system,
            screen: None,
            screen_rect: None,
            running,
            next_frame_at: Instant::now(),
            present_clock: PresentClock::new(),
            breakpoint_input: String::new(),
            status,
            cartridge_tap: CartridgeTap::default(),
            emu_fps: FpsCounter::new(Instant::now()),
            ui_fps: FpsCounter::new(Instant::now()),
            bindings,
            bindings_path,
            bindings_error,
            keyboard: KeyboardState::default(),
            typing: typing::Typing::default(),
            controls_open: false,
            rebinding: None,
            controls_notice: String::new(),
            states_dir,
            state_slot: 1,
            state_preview: None,
            state_preview_texture: None,
            rewind: rewind::RewindBuffer::default(),
            rewind_hold: None,
            settings,
            settings_path,
            settings_error,
            cheats_path,
            cheats_error,
            cheats,
            command_line_cart: None,
            cart_prompt: None,
            slot_files: [None, None],
            slot_warning: None,
            auto_launch: None,
            fast_launch: false,
            graphics: graphics_viewer::GraphicsViewer::default(),
            colourizer: colourizer::Colourizer::default(),
            web_link: web_link_window::WebLinkWindow::default(),
            modem: modem_window::ModemWindow::default(),
            cpu: cpu_window::CpuWindow::default(),
            battery: battery::BatteryRam::new(battery_path),
            memory: MemoryViewer::default(),
        }
    }

    /// The memory viewer and the parts of the app it may use.
    fn memory_and_host(&mut self) -> (&mut MemoryViewer, MemoryHost<'_>) {
        let host = MemoryHost {
            system: &mut self.system,
            running: self.running,
            states_dir: &self.states_dir,
        };
        (&mut self.memory, host)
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
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(system) = &self.system {
            self.battery.save(system);
        }
    }
}

fn main() -> eframe::Result<()> {
    gc_enhance::install();
    let command_line_cart = match parse_args(std::env::args_os().skip(1)) {
        Ok(cart) => cart,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(if message == USAGE { 0 } else { 2 });
        }
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 720.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "Game.comPLETE",
        options,
        Box::new(|cc| Ok(Box::new(DesktopApp::new(cc, command_line_cart)))),
    )
}

#[cfg(test)]
mod tests;
