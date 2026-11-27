mod audio;
mod colourizer;
mod controls;
mod graphics_viewer;
mod memory_heatmap;
mod settings;
mod state_preview;

use std::collections::HashMap;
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

/// Formats an overclock percentage as a multiplier, e.g. `1.75×`.
fn overclock_label(percent: u32) -> String {
    let text = format!("{:.2}", percent as f64 / 100.0);
    format!("{}×", text.trim_end_matches('0').trim_end_matches('.'))
}

const CARTRIDGE_TAP_FRAMES: u8 = 60;
/// Frames after power-on by which the BIOS main menu accepts the Cartridge icon.
const AUTO_LAUNCH_FRAME: u64 = 1200;
/// Frames to watch for cartridge code after a tap before tapping again.
const AUTO_LAUNCH_RETRY_FRAMES: u64 = 240;
const AUTO_LAUNCH_ATTEMPTS: u8 = 3;
const USAGE: &str = "usage: gc-desktop [[--cart] CARTRIDGE.tgc]";
const STATE_SLOTS: u8 = 9;
const TARGET_FPS: f64 = 59.732155;
const MAX_FRAMES_PER_UPDATE: u32 = 4;
const FPS_WINDOW: Duration = Duration::from_millis(500);

fn memory_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("memory_visualizer")
}

/// Frame rate averaged over [`FPS_WINDOW`]-long windows.
struct FpsCounter {
    window_start: Instant,
    frames: u32,
    fps: f64,
}

impl FpsCounter {
    fn new(now: Instant) -> Self {
        Self {
            window_start: now,
            frames: 0,
            fps: 0.0,
        }
    }

    fn record(&mut self, frames: u32) {
        self.frames += frames;
    }

    fn update(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.window_start);
        if elapsed >= FPS_WINDOW {
            self.fps = self.frames as f64 / elapsed.as_secs_f64();
            self.frames = 0;
            self.window_start = now;
        }
    }
}

#[derive(Default)]
struct CartridgeTap {
    frames_left: u8,
}

impl CartridgeTap {
    fn start(&mut self) {
        self.frames_left = CARTRIDGE_TAP_FRAMES;
    }

    fn apply(&self, input: &mut InputState) {
        if self.frames_left > 0 {
            input.set_stylus_pixel(30, 40);
        }
    }

    fn cancel(&mut self, input: &mut InputState) {
        if self.frames_left > 0 {
            input.stylus = None;
            self.frames_left = 0;
        }
    }

    fn frame_completed(&mut self, input: &mut InputState) -> bool {
        if self.frames_left == 0 {
            return false;
        }
        self.frames_left -= 1;
        if self.frames_left == 0 {
            input.stylus = None;
            return true;
        }
        false
    }

    fn active(&self) -> bool {
        self.frames_left > 0
    }
}

#[derive(Debug, PartialEq, Eq)]
enum AutoLaunchEvent {
    Attempt(u8),
    Launched,
    GaveUp,
}

/// Runs the cartridge tap once the BIOS menu should be up, retrying until
/// cartridge code is seen running.
#[derive(Debug)]
struct AutoLaunch {
    next_attempt_frame: u64,
    attempts: u8,
}

impl AutoLaunch {
    fn new() -> Self {
        Self {
            next_attempt_frame: AUTO_LAUNCH_FRAME,
            attempts: 0,
        }
    }

    fn frame_completed(
        &mut self,
        system: &System,
        tap: &mut CartridgeTap,
    ) -> Option<AutoLaunchEvent> {
        if self.attempts > 0 && running_cart_code(system) {
            return Some(AutoLaunchEvent::Launched);
        }
        if tap.active() || system.frame() < self.next_attempt_frame {
            return None;
        }
        if self.attempts == AUTO_LAUNCH_ATTEMPTS {
            return Some(AutoLaunchEvent::GaveUp);
        }
        self.attempts += 1;
        tap.start();
        self.next_attempt_frame =
            system.frame() + u64::from(CARTRIDGE_TAP_FRAMES) + AUTO_LAUNCH_RETRY_FRAMES;
        Some(AutoLaunchEvent::Attempt(self.attempts))
    }
}

/// Whether the CPU is executing from slot 1's ROM.
fn running_cart_code(system: &System) -> bool {
    let pc = system.cpu().pc;
    (0x2000..0xA000).contains(&pc)
        && system.bus().banks[usize::from((pc - 0x2000) >> 13)].source == BankSource::Cart(0)
}

/// The startup cartridge prompt; `message` explains why it is shown.
struct CartPrompt {
    message: Option<String>,
}

enum PromptChoice {
    Choose,
    Recent(usize),
    WithoutCart,
    Cancel,
}

enum CartAction {
    Insert(usize),
    InsertRecent(usize),
    Eject(usize),
    SetPatch(&'static Patch, bool),
    SetCheat(usize, bool),
    ReloadCheats,
}

struct DesktopCheat {
    definition: Cheat,
    enabled: bool,
}

fn disabled_cheats(definitions: Vec<Cheat>) -> Vec<DesktopCheat> {
    definitions
        .into_iter()
        .map(|definition| DesktopCheat {
            definition,
            enabled: false,
        })
        .collect()
}

/// Built-in cheats followed by any definitions in the user's file.
fn read_cheats(path: &Path) -> Result<Vec<DesktopCheat>, String> {
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(disabled_cheats(gc_core::cheats::builtin()));
        }
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    gc_core::cheats::parse_with_builtin(&contents)
        .map(disabled_cheats)
        .map_err(|error| format!("Invalid cheats in {}: {error}", path.display()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
enum MemoryRegion {
    #[default]
    Cpu,
    Ram,
    Vram,
    ExtendedRam,
    InternalBios,
    KernelBios,
    Cart1,
    Cart2,
}

impl MemoryRegion {
    const ALL: [Self; 8] = [
        Self::Cpu,
        Self::Ram,
        Self::Vram,
        Self::ExtendedRam,
        Self::InternalBios,
        Self::KernelBios,
        Self::Cart1,
        Self::Cart2,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU-visible address space",
            Self::Ram => "RAM",
            Self::Vram => "VRAM",
            Self::ExtendedRam => "Extended RAM",
            Self::InternalBios => "Internal BIOS",
            Self::KernelBios => "Kernel BIOS",
            Self::Cart1 => "Cartridge slot 1",
            Self::Cart2 => "Cartridge slot 2",
        }
    }

    fn base_address(self) -> usize {
        match self {
            Self::Cpu | Self::Ram => 0x0000,
            Self::InternalBios => 0x1000,
            Self::Vram => 0xA000,
            Self::ExtendedRam => 0xE000,
            Self::KernelBios | Self::Cart1 | Self::Cart2 => 0,
        }
    }

    fn len(self, system: &System) -> usize {
        match self {
            Self::Cpu => 0x1_0000,
            Self::Ram => gc_core::memory::RAM_SIZE,
            Self::Vram => gc_core::memory::VRAM_SIZE,
            Self::ExtendedRam => gc_core::memory::EXT_RAM_SIZE,
            Self::InternalBios => system.bus().bios.internal.len(),
            Self::KernelBios => system.bus().bios.kernel.len(),
            Self::Cart1 => system.bus().carts[0]
                .as_ref()
                .map_or(0, |cart| cart.rom.len()),
            Self::Cart2 => system.bus().carts[1]
                .as_ref()
                .map_or(0, |cart| cart.rom.len()),
        }
    }

    fn read(self, system: &System, offset: usize) -> Option<u8> {
        match self {
            Self::Cpu => Some(system.peek(offset as u16)),
            Self::Ram => system.bus().ram.get(offset).copied(),
            Self::Vram => system.bus().vram.get(offset).copied(),
            Self::ExtendedRam => system.bus().ext_ram.get(offset).copied(),
            Self::InternalBios => system.bus().bios.internal.get(offset).copied(),
            Self::KernelBios => system.bus().bios.kernel.get(offset).copied(),
            Self::Cart1 => system.bus().carts[0]
                .as_ref()
                .and_then(|cart| cart.rom.get(offset))
                .copied(),
            Self::Cart2 => system.bus().carts[1]
                .as_ref()
                .and_then(|cart| cart.rom.get(offset))
                .copied(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum MemoryTab {
    #[default]
    Hex,
    HeatMap,
    Vram,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum MemorySearchFilter {
    #[default]
    Changed,
    Unchanged,
    Increased,
    Decreased,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum MemoryInterpretation {
    #[default]
    Byte,
    Word,
    Pointer,
}

impl MemorySearchFilter {
    const ALL: [Self; 4] = [
        Self::Changed,
        Self::Unchanged,
        Self::Increased,
        Self::Decreased,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Changed => "Changed",
            Self::Unchanged => "Unchanged",
            Self::Increased => "Increased",
            Self::Decreased => "Decreased",
        }
    }

    fn matches(self, previous: u16, current: u16) -> bool {
        match self {
            Self::Changed => previous != current,
            Self::Unchanged => previous == current,
            Self::Increased => current > previous,
            Self::Decreased => current < previous,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NamedMemoryWatch {
    address: u16,
    name: String,
}

fn memory_value(system: &System, region: MemoryRegion, offset: usize, word: bool) -> Option<u16> {
    let high = u16::from(region.read(system, offset)?);
    if word {
        Some((high << 8) | u16::from(region.read(system, offset + 1)?))
    } else {
        Some(high)
    }
}

fn find_memory_values(
    system: &System,
    region: MemoryRegion,
    target: u16,
    word: bool,
) -> Vec<(usize, u16)> {
    let len = region.len(system).saturating_sub(usize::from(word));
    (0..len)
        .filter_map(|offset| {
            let value = memory_value(system, region, offset, word)?;
            (value == target).then_some((offset, value))
        })
        .collect()
}

fn narrow_memory_values(
    system: &System,
    region: MemoryRegion,
    word: bool,
    filter: MemorySearchFilter,
    candidates: &mut Vec<(usize, u16)>,
) {
    candidates.retain_mut(|(offset, previous)| {
        let Some(current) = memory_value(system, region, *offset, word) else {
            return false;
        };
        let keep = filter.matches(*previous, current);
        *previous = current;
        keep
    });
}

fn vram_tile_image(
    system: &System,
    page: usize,
    start: usize,
    width: usize,
    height: usize,
    use_lcd_palette: bool,
) -> ColorImage {
    let width = width.clamp(1, SCREEN_WIDTH);
    let height = height.clamp(1, SCREEN_HEIGHT);
    let page_start = (page.min(1)) * 0x2000;
    let page_end = page_start + 0x2000;
    let lcdc = system.bus().reg(gc_core::regs::LCDC);
    let lcd_palette = gc_core::system::lcd_palette(lcdc);
    let grayscale = [0, 85, 170, 255];
    let mut image = ColorImage::new([width, height], egui::Color32::BLACK);
    for x in 0..width {
        for y in 0..height {
            let address = page_start + start + x * 40 + y / 4;
            if address >= page_end {
                continue;
            }
            let packed = system.bus().vram[address];
            let value = usize::from((packed >> (6 - 2 * (y % 4))) & 3);
            let color = if use_lcd_palette {
                let [r, g, b] = gc_core::system::PENS[lcd_palette[value] as usize];
                egui::Color32::from_rgb(r, g, b)
            } else {
                let shade = grayscale[value];
                egui::Color32::from_gray(shade)
            };
            image.pixels[y * width + x] = color;
        }
    }
    image
}

fn memory_write_address(region: MemoryRegion, offset: usize) -> Option<u16> {
    let address = match region {
        MemoryRegion::Cpu if (0x80..0x400).contains(&offset) => offset,
        MemoryRegion::Cpu if (0xA000..0x1_0000).contains(&offset) => offset,
        MemoryRegion::Ram if (0x80..0x400).contains(&offset) => offset,
        MemoryRegion::Vram if offset < gc_core::memory::VRAM_SIZE => 0xA000 + offset,
        MemoryRegion::ExtendedRam if offset < gc_core::memory::EXT_RAM_SIZE => 0xE000 + offset,
        _ => return None,
    };
    Some(address as u16)
}

fn memory_watch_address(region: MemoryRegion, offset: usize) -> Option<u16> {
    let address = match region {
        MemoryRegion::Cpu if offset <= u16::MAX as usize => offset,
        MemoryRegion::Ram if offset < gc_core::memory::RAM_SIZE => offset,
        MemoryRegion::Vram if offset < gc_core::memory::VRAM_SIZE => 0xA000 + offset,
        MemoryRegion::ExtendedRam if offset < gc_core::memory::EXT_RAM_SIZE => 0xE000 + offset,
        _ => return None,
    };
    Some(address as u16)
}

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
    breakpoint_input: String,
    status: String,
    cartridge_tap: CartridgeTap,
    emu_fps: FpsCounter,
    ui_fps: FpsCounter,
    bindings: KeyBindings,
    bindings_path: Result<PathBuf, String>,
    bindings_error: Option<String>,
    keyboard: KeyboardState,
    controls_open: bool,
    rebinding: Option<Control>,
    controls_notice: String,
    states_dir: Result<PathBuf, String>,
    state_slot: u8,
    state_preview: Option<(PathBuf, Result<Option<state_preview::Preview>, String>)>,
    state_preview_texture: Option<TextureHandle>,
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
    graphics: graphics_viewer::GraphicsViewer,
    colourizer: colourizer::Colourizer,
    memory_open: bool,
    memory_region: MemoryRegion,
    memory_address: String,
    memory_start: usize,
    memory_error: Option<String>,
    memory_tab: MemoryTab,
    memory_graph_page: usize,
    memory_graph_start: String,
    memory_graph_width: usize,
    memory_graph_height: usize,
    memory_graph_use_lcd_palette: bool,
    memory_graph_texture: Option<TextureHandle>,
    memory_heatmap: memory_heatmap::HeatMap,
    memory_heatmap_mode: memory_heatmap::HeatMapMode,
    memory_hex_reset_scroll: bool,
    memory_selected_offset: Option<usize>,
    memory_interpretation: MemoryInterpretation,
    memory_edit_value: String,
    memory_pending_edit: Option<(u16, u8)>,
    memory_pending_breakpoint: Option<u16>,
    memory_search_value: String,
    memory_search_word: bool,
    memory_search_filter: MemorySearchFilter,
    memory_search_candidates: Vec<(usize, u16)>,
    memory_pending_search: Option<bool>,
    memory_last_values: HashMap<(MemoryRegion, usize), u8>,
    memory_changed_tick: HashMap<(MemoryRegion, usize), u64>,
    memory_tick: u64,
    memory_watch_name: String,
    memory_watches: Vec<NamedMemoryWatch>,
    memory_watch_game: Option<String>,
    memory_pending_watch: Option<NamedMemoryWatch>,
    memory_pending_watch_remove: Option<usize>,
}

impl DesktopApp {
    fn paint_touch_grid(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        hovered: Option<(usize, usize)>,
    ) {
        let cell_rect = |column: usize, row: usize| {
            egui::Rect::from_min_max(
                egui::pos2(
                    rect.left() + rect.width() * column as f32 / GRID_COLUMNS as f32,
                    rect.top() + rect.height() * row as f32 / GRID_ROWS as f32,
                ),
                egui::pos2(
                    rect.left() + rect.width() * (column + 1) as f32 / GRID_COLUMNS as f32,
                    rect.top() + rect.height() * (row + 1) as f32 / GRID_ROWS as f32,
                ),
            )
        };

        if let Some((column, row)) = hovered {
            painter.rect_filled(
                cell_rect(column, row),
                0.0,
                egui::Color32::from_rgba_unmultiplied(48, 48, 48, 36),
            );
        }
        if let Some((column, row)) = self
            .system
            .as_ref()
            .and_then(|system| system.bus().input.stylus)
            .map(|(column, row)| (column as usize, row as usize))
        {
            painter.rect_filled(
                cell_rect(column, row),
                0.0,
                egui::Color32::from_rgba_unmultiplied(48, 48, 48, 96),
            );
        }

        let grid_color = egui::Color32::from_rgba_unmultiplied(48, 48, 48, 150);
        for column in 0..=GRID_COLUMNS {
            let x = rect.left() + rect.width() * column as f32 / GRID_COLUMNS as f32;
            painter.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                egui::Stroke::new(1.0_f32, grid_color),
            );
        }
        for row in 0..=GRID_ROWS {
            let y = rect.top() + rect.height() * row as f32 / GRID_ROWS as f32;
            painter.line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                egui::Stroke::new(1.0_f32, grid_color),
            );
        }
    }

    fn hovered_touch_cell(&self, ctx: &egui::Context) -> Option<(usize, usize)> {
        let rect = self.screen_rect?;
        let pos = ctx.input(|input| input.pointer.hover_pos())?;
        if !rect.contains(pos) {
            return None;
        }
        let x = ((pos.x - rect.left()) * SCREEN_WIDTH as f32 / rect.width()) as u32;
        let y = ((pos.y - rect.top()) * SCREEN_HEIGHT as f32 / rect.height()) as u32;
        let mut input = InputState::default();
        input.set_stylus_pixel(
            x.min(SCREEN_WIDTH as u32 - 1),
            y.min(SCREEN_HEIGHT as u32 - 1),
        );
        input
            .stylus
            .map(|(column, row)| (column as usize, row as usize))
    }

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

    /// Loads the BIOS from `GC_ROM_DIR`, falling back to the remembered paths.
    fn load_startup_bios(&mut self) {
        let env_error = match std::env::var_os("GC_ROM_DIR") {
            Some(_) => match load_bios_from_env() {
                Ok((bios, paths)) => {
                    self.install_bios(bios, Some(paths), "BIOS loaded from GC_ROM_DIR");
                    return;
                }
                Err(error) => Some(error),
            },
            None => None,
        };
        let remembered_error = match self.settings.bios.clone() {
            Some((internal, external)) => match Bios::load(&internal, &external) {
                Ok(bios) => {
                    self.install_bios(
                        bios,
                        Some((internal, external)),
                        "BIOS loaded from the last used files",
                    );
                    return;
                }
                Err(error) => Some(format!(
                    "Could not load the last used BIOS: {error}; load BIOS files to start"
                )),
            },
            None => None,
        };
        self.status = match (env_error, remembered_error) {
            (Some(env), Some(remembered)) => format!("{env}. {remembered}"),
            (Some(error), None) | (None, Some(error)) => error,
            (None, None) => "Set GC_ROM_DIR or load BIOS files to start".to_owned(),
        };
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
            breakpoint_input: String::new(),
            status,
            cartridge_tap: CartridgeTap::default(),
            emu_fps: FpsCounter::new(Instant::now()),
            ui_fps: FpsCounter::new(Instant::now()),
            bindings,
            bindings_path,
            bindings_error,
            keyboard: KeyboardState::default(),
            controls_open: false,
            rebinding: None,
            controls_notice: String::new(),
            states_dir,
            state_slot: 1,
            state_preview: None,
            state_preview_texture: None,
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
            graphics: graphics_viewer::GraphicsViewer::default(),
            colourizer: colourizer::Colourizer::default(),
            memory_open: false,
            memory_region: MemoryRegion::default(),
            memory_address: "0000".to_owned(),
            memory_start: 0,
            memory_error: None,
            memory_tab: MemoryTab::Hex,
            memory_graph_page: 0,
            memory_graph_start: "0000".to_owned(),
            memory_graph_width: SCREEN_WIDTH,
            memory_graph_height: SCREEN_HEIGHT,
            memory_graph_use_lcd_palette: true,
            memory_graph_texture: None,
            memory_heatmap: memory_heatmap::HeatMap::default(),
            memory_heatmap_mode: memory_heatmap::HeatMapMode::default(),
            memory_hex_reset_scroll: false,
            memory_selected_offset: None,
            memory_interpretation: MemoryInterpretation::default(),
            memory_edit_value: String::new(),
            memory_pending_edit: None,
            memory_pending_breakpoint: None,
            memory_search_value: String::new(),
            memory_search_word: false,
            memory_search_filter: MemorySearchFilter::default(),
            memory_search_candidates: Vec::new(),
            memory_pending_search: None,
            memory_last_values: HashMap::new(),
            memory_changed_tick: HashMap::new(),
            memory_tick: 0,
            memory_watch_name: String::new(),
            memory_watches: Vec::new(),
            memory_watch_game: None,
            memory_pending_watch: None,
            memory_pending_watch_remove: None,
        }
    }

    /// Slot files live in a per-game folder so slot numbers are not shared
    /// between cartridges.
    fn slot_path(&self) -> Result<PathBuf, String> {
        let system = self
            .system
            .as_ref()
            .ok_or("Load a BIOS before using save states")?;
        let dir = self.states_dir.as_ref().map_err(Clone::clone)?;
        Ok(dir.join(game_state_key(system)).join(format!(
            "slot{}.{}",
            self.state_slot,
            savestate::EXTENSION
        )))
    }

    fn quick_save(&mut self) {
        let label = format!("slot {}", self.state_slot);
        match self.slot_path() {
            Ok(path) => {
                if let Some(dir) = path.parent()
                    && let Err(error) = std::fs::create_dir_all(dir)
                {
                    self.status = format!("Could not save {label}: {}: {error}", dir.display());
                    return;
                }
                self.save_state_to(&path, &label);
            }
            Err(error) => self.status = error,
        }
    }

    fn quick_load(&mut self) {
        let label = format!("slot {}", self.state_slot);
        match self.slot_path() {
            Ok(path) if !path.exists() => {
                self.status = format!("{label} is empty for this game");
            }
            Ok(path) => self.load_state_from(&path, &label),
            Err(error) => self.status = error,
        }
    }

    fn save_state_to(&mut self, path: &std::path::Path, label: &str) {
        let Some(system) = &self.system else {
            self.status = "Load a BIOS before using save states".to_owned();
            return;
        };
        let state = system.save_state();
        let screenshot = state_preview::encode(
            &system.framebuffer_rgba_with_bios_color(self.settings.bios_color),
            &state,
        );
        self.state_preview = None;
        self.status = match savestate::write_file(path, &state) {
            Ok(()) => {
                let image_path = path.with_extension("gcs.png");
                let result = screenshot
                    .map_err(std::io::Error::other)
                    .and_then(|data| savestate::write_file(&image_path, &data));
                match result {
                    Ok(()) => format!("Saved {label} at frame {}", system.frame()),
                    Err(error) => {
                        let cleanup = match std::fs::remove_file(&image_path) {
                            Ok(()) => String::new(),
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                                String::new()
                            }
                            Err(error) => format!("; could not remove old screenshot: {error}"),
                        };
                        format!(
                            "Saved {label}, but could not save screenshot to {}: {error}{cleanup}",
                            image_path.display()
                        )
                    }
                }
            }
            Err(error) => format!("Could not save {label} to {}: {error}", path.display()),
        };
    }

    fn show_state_preview(&mut self, ui: &mut egui::Ui) {
        let path = match self.slot_path() {
            Ok(path) => path,
            Err(error) => {
                ui.label(error);
                return;
            }
        };
        if self
            .state_preview
            .as_ref()
            .is_none_or(|(cached, _)| cached != &path)
        {
            let preview = state_preview::read(&path);
            self.state_preview_texture = preview
                .as_ref()
                .ok()
                .and_then(|preview| preview.as_ref())
                .and_then(|preview| preview.image.clone())
                .map(|image| {
                    ui.ctx()
                        .load_texture("state-preview", image, TextureOptions::NEAREST)
                });
            self.state_preview = Some((path, preview));
        }
        match &self.state_preview.as_ref().unwrap().1 {
            Ok(Some(preview)) => {
                ui.label(format!("Saved: {}", preview.saved_at));
                if let Some(texture) = &self.state_preview_texture {
                    ui.image((
                        texture.id(),
                        Vec2::new(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32),
                    ));
                } else {
                    ui.label("No screenshot available");
                }
            }
            Ok(None) => {
                ui.label("Empty slot for this game");
            }
            Err(error) => {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
        }
    }

    fn load_state_from(&mut self, path: &std::path::Path, label: &str) {
        let Some(system) = &mut self.system else {
            self.status = "Load a BIOS before using save states".to_owned();
            return;
        };
        let data = savestate::read_file(path);
        if let Ok(data) = &data
            && let Ok(info) = savestate::inspect(data)
        {
            self.slot_warning =
                slot_layout_warning(&info.machine.carts, &system.machine_id().carts);
        }
        let result = data.and_then(|data| system.load_state(&data));
        self.status = match result {
            Ok(()) => {
                self.memory_heatmap.reset();
                if let Some(audio) = &self.audio {
                    self.audio_error = audio.clear().err();
                }
                self.cartridge_tap.cancel(system.input_mut());
                self.auto_launch = None;
                self.next_frame_at = Instant::now();
                format!("Loaded {label} at frame {}", system.frame())
            }
            Err(error) => format!("Could not load {label}: {error}"),
        };
    }

    fn save_state_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save state as")
            .add_filter("Game.com save state", &[savestate::EXTENSION])
            .set_file_name(format!("state.{}", savestate::EXTENSION))
            .save_file()
        else {
            return;
        };
        let label = path.display().to_string();
        self.save_state_to(&path, &label);
    }

    fn load_state_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Load state")
            .add_filter("Game.com save state", &[savestate::EXTENSION])
            .pick_file()
        else {
            return;
        };
        let label = path.display().to_string();
        self.load_state_from(&path, &label);
    }

    /// Replaces the BIOS, keeping any inserted cartridges, and power-cycles.
    /// The first BIOS of a session also chooses the startup cartridge.
    fn install_bios(&mut self, bios: Bios, paths: Option<(PathBuf, PathBuf)>, status: &str) {
        let carts = self
            .system
            .as_ref()
            .map(|system| system.bus().carts.clone())
            .unwrap_or([None, None]);
        let mut system = System::new(bios);
        system.set_overclock(self.settings.overclock);
        system.set_dma_timing(self.settings.dma_timing);
        system.set_auto_power_off_disabled(self.settings.disable_auto_power_off);
        let cheats = self
            .cheats
            .iter()
            .filter(|cheat| cheat.enabled)
            .map(|cheat| cheat.definition.clone())
            .collect();
        if let Err(error) = system.set_cheats(cheats) {
            self.cheats_error = Some(error);
            for cheat in &mut self.cheats {
                cheat.enabled = false;
            }
        }
        system.audio_mut().set_capture(true);
        for (slot, cart) in carts.into_iter().enumerate() {
            if let Some(cart) = cart {
                system.insert_cart(slot, cart);
            }
        }
        self.system = Some(system);
        self.graphics.clear_capture();
        self.memory_heatmap.reset();
        self.cartridge_tap = CartridgeTap::default();
        if let Some((internal, external)) = paths {
            let paths = Some((absolute(&internal), absolute(&external)));
            if self.settings.bios != paths {
                self.settings.bios = paths;
                self.save_settings();
            }
        }
        self.status = status.to_owned();
        if self.startup_pending {
            self.begin_startup();
        } else {
            self.boot();
            self.running = true;
        }
    }

    /// Power-cycles the machine and arms auto-launch for a slot 1 cartridge.
    fn boot(&mut self) {
        if let Some(audio) = &self.audio {
            self.audio_error = audio.clear().err();
        }
        let Some(system) = &mut self.system else {
            return;
        };
        system.power_on();
        self.memory_heatmap.reset();
        self.cartridge_tap.cancel(system.input_mut());
        self.auto_launch =
            (self.settings.auto_launch && system.bus().carts[0].is_some()).then(AutoLaunch::new);
        self.next_frame_at = Instant::now();
    }

    /// Inserts the command-line or remembered cartridges, or asks for one.
    fn begin_startup(&mut self) {
        self.startup_pending = false;
        let command_line = self.command_line_cart.take();
        let mut carts = [None, None];
        let remembered = [self.settings.cart.clone(), self.settings.cart2.clone()];
        for (slot, remembered) in remembered.into_iter().enumerate() {
            let loaded = if slot == 0
                && let Some(path) = &command_line
            {
                Cart::load(path)
                    .map(|cart| Some((cart, path.clone())))
                    .map_err(|error| format!("Could not load {}: {error}", path.display()))
            } else if self.settings.auto_load
                && let Some(remembered) = remembered
            {
                remembered
                    .load_verified()
                    .map(|cart| Some((cart, remembered.path)))
            } else {
                Ok(None)
            };
            match loaded {
                Ok(cart) => carts[slot] = cart,
                Err(message) => {
                    self.open_cart_prompt(Some(message));
                    return;
                }
            }
        }
        if carts.iter().all(Option::is_none) {
            self.open_cart_prompt(None);
            return;
        }
        let mut descriptions = Vec::new();
        for (slot, cart) in carts.into_iter().enumerate() {
            if let Some((cart, path)) = cart {
                descriptions.push(format!(
                    "{} ({}) in slot {}",
                    cart.title(),
                    path.display(),
                    slot + 1
                ));
                self.put_cart(slot, cart, &path);
            }
        }
        self.boot();
        self.running = true;
        self.status = if let Some(path) = command_line {
            format!("Loaded {} from the command line", path.display())
        } else {
            format!("Loaded the last cartridges: {}", descriptions.join("; "))
        };
    }

    /// Holds the BIOS until the prompt is answered.
    fn open_cart_prompt(&mut self, message: Option<String>) {
        self.running = false;
        self.status = message
            .clone()
            .unwrap_or_else(|| "Choose a cartridge to start".to_owned());
        self.cart_prompt = Some(CartPrompt { message });
    }

    fn put_cart(&mut self, slot: usize, cart: Cart, path: &Path) {
        let cart = self.with_enabled_patches(cart);
        if let Some(system) = &mut self.system {
            self.slot_files[slot] = Some((cart.file_crc, absolute(path)));
            system.insert_cart(slot, cart);
            self.slot_warning = None;
        }
    }

    /// Loads a cartridge file into `slot` and power-cycles. Both slots remember
    /// their startup cartridge and update the recent list.
    fn insert_cart_file(&mut self, slot: usize, path: &Path) -> Result<(), String> {
        if self.system.is_none() {
            return Err("Load a BIOS before inserting a cartridge".to_owned());
        }
        let cart = Cart::load(path)
            .map_err(|error| format!("Could not load {}: {error}", path.display()))?;
        let remembered = RememberedCart::new(path, cart.file_crc);
        let title = cart.title().to_owned();
        self.put_cart(slot, cart, path);
        if slot == 0 {
            self.settings.remember_cart(remembered);
        } else {
            self.settings.add_recent(remembered.clone());
            self.settings.cart2 = Some(remembered);
        }
        self.save_settings();
        self.boot();
        self.running = true;
        self.status = match (slot, self.auto_launch.is_some()) {
            (0, true) => {
                format!("Loaded {title} into slot 1; it will be launched from the BIOS menu")
            }
            (0, false) => format!(
                "Loaded {title} into slot 1; wait for the BIOS menu, then select Launch cart"
            ),
            _ => format!("Loaded {title} into slot {}", slot + 1),
        };
        Ok(())
    }

    fn pick_cart_file(slot: usize) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title(format!("Select a Game.com cartridge for slot {}", slot + 1))
            .add_filter("Game.com cartridge", &["tgc"])
            .pick_file()
    }

    fn insert_cart_dialog(&mut self, slot: usize) {
        if let Some(path) = Self::pick_cart_file(slot)
            && let Err(error) = self.insert_cart_file(slot, &path)
        {
            self.status = error;
        }
    }

    fn eject_cart(&mut self, slot: usize) {
        let Some(system) = &mut self.system else {
            return;
        };
        if system.eject_cart(slot).is_none() {
            return;
        }
        self.slot_files[slot] = None;
        self.slot_warning = None;
        self.boot();
        self.status = format!("Cartridge ejected from slot {}", slot + 1);
    }

    /// Inserts a cartridge chosen in the prompt, a recent list or by
    /// drag-and-drop into slot 1, closing the prompt on success.
    fn choose_startup_cart(&mut self, path: &Path) {
        match self.insert_cart_file(0, path) {
            Ok(()) => self.cart_prompt = None,
            Err(error) => {
                if let Some(prompt) = &mut self.cart_prompt {
                    prompt.message = Some(error.clone());
                }
                self.status = error;
            }
        }
    }

    fn resolve_cart_prompt(&mut self, choice: PromptChoice) {
        match choice {
            PromptChoice::Choose => {
                if let Some(path) = Self::pick_cart_file(0) {
                    self.choose_startup_cart(&path);
                }
            }
            PromptChoice::Recent(index) => {
                if let Some(cart) = self.settings.recent.get(index) {
                    let path = cart.path.clone();
                    self.choose_startup_cart(&path);
                }
            }
            PromptChoice::WithoutCart | PromptChoice::Cancel => {
                let forget = matches!(choice, PromptChoice::WithoutCart);
                if forget {
                    let cart = self.settings.cart.take();
                    let cart2 = self.settings.cart2.take();
                    if cart.is_some() || cart2.is_some() {
                        self.save_settings();
                    }
                }
                self.cart_prompt = None;
                self.boot();
                self.running = true;
                self.status = if forget {
                    "Started without a cartridge".to_owned()
                } else {
                    "Cartridge prompt cancelled; started without a cartridge".to_owned()
                };
            }
        }
    }

    fn save_settings(&mut self) {
        if let Ok(path) = &self.settings_path {
            self.settings_error = self.settings.save(path).err().map(|error| {
                format!(
                    "Could not save desktop settings to {}: {error}; cartridge choices last only for this session.",
                    path.display()
                )
            });
        }
    }

    fn effective_overclock(&self) -> u32 {
        self.system
            .as_ref()
            .map_or(self.settings.overclock, System::overclock)
    }

    /// Changes the configured CPU speed of the running machine and remembers it.
    fn set_overclock(&mut self, percent: u32) {
        let percent = percent.clamp(OVERCLOCK_MIN, OVERCLOCK_MAX);
        if let Some(system) = &mut self.system {
            system.set_overclock(percent);
        }
        if self.settings.overclock != percent {
            self.settings.overclock = percent;
            self.save_settings();
        }
        self.status = format!("CPU speed {}", overclock_label(self.effective_overclock()));
    }

    /// Switches DMA timing on the running machine and remembers it.
    fn set_dma_timing(&mut self, enabled: bool) {
        if let Some(system) = &mut self.system {
            system.set_dma_timing(enabled);
        }
        if self.settings.dma_timing != enabled {
            self.settings.dma_timing = enabled;
            self.save_settings();
        }
        self.status = format!("DMA timing {}", if enabled { "on" } else { "off" });
    }

    fn set_auto_power_off_disabled(&mut self, disabled: bool) {
        if let Some(system) = &mut self.system {
            system.set_auto_power_off_disabled(disabled);
        }
        if self.settings.disable_auto_power_off != disabled {
            self.settings.disable_auto_power_off = disabled;
            self.save_settings();
        }
        self.status = format!(
            "BIOS auto power-off {}",
            if disabled { "disabled" } else { "enabled" }
        );
    }

    fn load_bios_dialog(&mut self) {
        let Some(internal) = rfd::FileDialog::new()
            .set_title("Select the 4 KiB internal BIOS")
            .add_filter("BIOS ROM", &["bin", "rom"])
            .pick_file()
        else {
            return;
        };
        let Some(kernel) = rfd::FileDialog::new()
            .set_title("Select the 256 KiB external BIOS")
            .add_filter("BIOS ROM", &["bin", "rom"])
            .pick_file()
        else {
            return;
        };
        match Bios::load(&internal, &kernel) {
            Ok(bios) => {
                self.install_bios(bios, Some((internal, kernel)), "BIOS loaded; machine reset")
            }
            Err(error) => self.status = format!("Could not load BIOS: {error}"),
        }
    }

    fn load_bios_from_env(&mut self) {
        match load_bios_from_env() {
            Ok((bios, paths)) => self.install_bios(bios, Some(paths), "BIOS loaded; machine reset"),
            Err(error) => self.status = error,
        }
    }

    fn set_controls_open(&mut self, open: bool, ctx: &egui::Context) {
        if self.controls_open != open {
            self.controls_open = open;
            self.rebinding = None;
            if let Some(id) = ctx.memory(|memory| memory.focused()) {
                ctx.memory_mut(|memory| memory.surrender_focus(id));
            }
            ctx.request_repaint();
        }
    }

    fn save_controls(&mut self) {
        self.bindings_error = match &self.bindings_path {
            Ok(path) => self.bindings.save(path).err().map(|error| {
                format!(
                    "Could not save keyboard settings to {}: {error}; changes last only for this session.",
                    path.display()
                )
            }),
            Err(error) => Some(error.clone()),
        };
    }

    fn capture_controls(&mut self, ctx: &egui::Context) {
        let Some(control) = self.rebinding else {
            return;
        };
        let captured = ctx.input_mut(|input| {
            if !input.focused {
                return None;
            }
            let captured = controls::capture_key(&input.events).or_else(|| {
                (!input.modifiers.is_none())
                    .then_some(Capture::Rejected(controls::SINGLE_KEY_REASON))
            });
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                )
            });
            captured
        });
        match captured {
            Some(Capture::Cancel) => {
                self.rebinding = None;
                self.controls_notice = "Remapping cancelled.".to_owned();
            }
            Some(Capture::Rejected(reason)) => self.controls_notice = reason.to_owned(),
            Some(Capture::Key(key)) => {
                let previous = self.bindings.key(control);
                match self.bindings.bind(control, key) {
                    Ok(swapped) => {
                        self.rebinding = None;
                        self.controls_notice = match swapped {
                            Some(other) => format!(
                                "{} is {}; {} was moved to {}.",
                                control.label(),
                                key.name(),
                                other.label(),
                                previous.name()
                            ),
                            None => format!("{} is {}.", control.label(), key.name()),
                        };
                        self.save_controls();
                    }
                    Err(reason) => self.controls_notice = reason.to_owned(),
                }
            }
            None => {}
        }
    }

    fn show_controls(&mut self, ctx: &egui::Context) {
        let mut open = self.controls_open;
        let mut close_requested = false;
        let mut restore_requested = false;
        let mut cancel_requested = false;
        let mut selected = None;
        egui::Window::new("Keyboard controls")
            .open(&mut open)
            .resizable(false)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.label("Select a binding, then press a key. Esc cancels.");
                ui.label(
                    "Tab, F2/F3/F5/F10 and F6/F9 (save states) are reserved; modifiers and combinations are not supported.",
                );
                ui.label("If a key is already assigned, the two bindings are swapped.");
                ui.label(
                    "Close this window to use game inputs. Emulation continues unless paused.",
                );
                ui.separator();
                egui::Grid::new("keyboard_bindings")
                    .num_columns(2)
                    .spacing([16.0, 4.0])
                    .show(ui, |ui| {
                        for control in Control::ALL {
                            ui.label(control.label());
                            let label = if self.rebinding == Some(control) {
                                "Press a key..."
                            } else {
                                self.bindings.key(control).name()
                            };
                            if ui
                                .add(egui::Button::new(label).min_size(Vec2::new(120.0, 0.0)))
                                .clicked()
                            {
                                selected = Some(control);
                            }
                            ui.end_row();
                        }
                    });
                if !self.controls_notice.is_empty() {
                    ui.label(&self.controls_notice);
                }
                if let Some(error) = &self.bindings_error {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                }
                ui.horizontal(|ui| {
                    if ui.button("Restore defaults").clicked() {
                        restore_requested = true;
                    }
                    if self.rebinding.is_some() && ui.button("Cancel").clicked() {
                        cancel_requested = true;
                    }
                    if ui.button("Close").clicked() {
                        close_requested = true;
                    }
                });
            });

        if !open || close_requested {
            self.set_controls_open(false, ctx);
        } else if restore_requested {
            self.bindings = KeyBindings::default();
            self.rebinding = None;
            self.controls_notice = "Default keyboard controls restored.".to_owned();
            self.save_controls();
        } else if cancel_requested {
            self.rebinding = None;
            self.controls_notice = "Remapping cancelled.".to_owned();
        } else if let Some(control) = selected {
            self.rebinding = Some(control);
            self.controls_notice = format!("Press a key for {}.", control.label());
        }
        if restore_requested || cancel_requested || selected.is_some() {
            ctx.request_repaint();
        }
    }

    fn update_stylus(&mut self, ctx: &egui::Context) {
        let Some(rect) = self.screen_rect else {
            return;
        };
        let (down, pos) = ctx.input(|input| {
            (
                input.focused && input.pointer.primary_down(),
                input.pointer.interact_pos(),
            )
        });
        let stylus = if down {
            pos.filter(|pos| rect.contains(*pos)).map(|pos| {
                let x = ((pos.x - rect.left()) * SCREEN_WIDTH as f32 / rect.width()) as u32;
                let y = ((pos.y - rect.top()) * SCREEN_HEIGHT as f32 / rect.height()) as u32;
                (
                    x.min(SCREEN_WIDTH as u32 - 1),
                    y.min(SCREEN_HEIGHT as u32 - 1),
                )
            })
        } else {
            None
        };
        if let Some((x, y)) = stylus {
            if let Some(system) = &mut self.system {
                system.input_mut().set_stylus_pixel(x, y);
            }
        } else if let Some(system) = &mut self.system {
            system.input_mut().stylus = None;
        }
    }

    fn add_breakpoint(&mut self) {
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
}

fn load_bios_from_env() -> Result<(Bios, (PathBuf, PathBuf)), String> {
    let Some(path) = std::env::var_os("GC_ROM_DIR").map(PathBuf::from) else {
        return Err("Set GC_ROM_DIR or load BIOS files to start".to_owned());
    };
    Bios::find_paths_in_dir(&path)
        .and_then(|(internal, external)| {
            Bios::load(&internal, &external).map(|bios| (bios, (internal, external)))
        })
        .map_err(|error| format!("Could not load BIOS from {}: {error}", path.display()))
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

/// Describes how a save state's cartridge slots differ from the inserted ones.
fn slot_layout_warning(
    state: &[Option<savestate::CartId>; 2],
    current: &[Option<savestate::CartId>; 2],
) -> Option<String> {
    let describe = |cart: &Option<savestate::CartId>| match cart {
        Some(cart) => format!("CRC32 {:08X}", cart.crc),
        None => "Empty".to_owned(),
    };
    let differences: Vec<String> = (0..2)
        .filter(|&slot| state[slot] != current[slot])
        .map(|slot| {
            format!(
                "slot {} needs {} but has {}",
                slot + 1,
                describe(&state[slot]),
                describe(&current[slot])
            )
        })
        .collect();
    (!differences.is_empty()).then(|| {
        format!(
            "The save state's cartridge layout does not match: {}.",
            differences.join("; ")
        )
    })
}

fn format_size(bytes: usize) -> String {
    if bytes >= 1 << 20 {
        format!("{} MiB", bytes as f64 / (1 << 20) as f64)
    } else {
        format!("{} KiB", bytes / 1024)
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

/// Folder name for a machine's state slots, e.g. `LIGHTS OUT-496EFA62`.
fn game_state_key(system: &System) -> String {
    let parts: Vec<String> = system
        .bus()
        .carts
        .iter()
        .enumerate()
        .filter_map(|(slot, cart)| {
            let cart = cart.as_ref()?;
            let title: String = cart
                .title()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
                .collect();
            let title = match title.trim() {
                "" => "cart",
                title => title,
            };
            let prefix = if slot == 0 { "" } else { "slot2 " };
            Some(format!("{prefix}{title}-{:08X}", cart.file_crc))
        })
        .collect();
    if parts.is_empty() {
        "no-cart".to_owned()
    } else {
        parts.join(" + ")
    }
}

impl DesktopApp {
    fn memory_watches_path(&self) -> Result<PathBuf, String> {
        let system = self.system.as_ref().ok_or("Load a BIOS first")?;
        let dir = self.states_dir.as_ref().map_err(Clone::clone)?;
        Ok(dir.join(game_state_key(system)).join("memory-watches.txt"))
    }

    fn load_memory_watches(&mut self) {
        let Some(system) = self.system.as_ref() else {
            return;
        };
        let game = game_state_key(system);
        if self.memory_watch_game.as_deref() == Some(&game) {
            return;
        }
        self.memory_watch_game = Some(game);
        self.memory_watches.clear();
        self.memory_error = None;
        if let Some(system) = &mut self.system {
            system.set_write_watches(Vec::new());
        }
        let path = match self.memory_watches_path() {
            Ok(path) => path,
            Err(error) => {
                self.memory_error = Some(error);
                return;
            }
        };
        match std::fs::read_to_string(&path) {
            Ok(contents) => {
                let mut lines = contents.lines();
                if lines.next() != Some("version=1") {
                    self.memory_error =
                        Some(format!("Invalid memory watch list in {}.", path.display()));
                    return;
                }
                for (line_index, line) in lines.enumerate() {
                    let Some((address, name)) = line.split_once('\t') else {
                        self.memory_error = Some(format!(
                            "Invalid memory watch on line {} in {}.",
                            line_index + 2,
                            path.display()
                        ));
                        self.memory_watches.clear();
                        break;
                    };
                    let Ok(address) = u16::from_str_radix(address, 16) else {
                        self.memory_error = Some(format!(
                            "Invalid address on line {} in {}.",
                            line_index + 2,
                            path.display()
                        ));
                        self.memory_watches.clear();
                        break;
                    };
                    if name.trim().is_empty() {
                        self.memory_error = Some(format!(
                            "Empty watch name on line {} in {}.",
                            line_index + 2,
                            path.display()
                        ));
                        self.memory_watches.clear();
                        break;
                    }
                    self.memory_watches.push(NamedMemoryWatch {
                        address,
                        name: name.to_owned(),
                    });
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                self.memory_error = Some(format!(
                    "Could not read memory watches from {}: {error}",
                    path.display()
                ));
            }
        }
        if let Some(system) = &mut self.system {
            system.set_write_watches(
                self.memory_watches
                    .iter()
                    .map(|watch| (watch.address, watch.address))
                    .collect(),
            );
        }
    }

    fn save_memory_watches(&self) -> Result<(), String> {
        let path = self.memory_watches_path()?;
        let mut contents = String::from("version=1\n");
        for watch in &self.memory_watches {
            if watch.name.contains(['\n', '\r', '\t']) {
                return Err("Watch names cannot contain tabs or line breaks.".into());
            }
            contents.push_str(&format!("{:04X}\t{}\n", watch.address, watch.name));
        }
        settings::write_atomic(&path, contents.as_bytes()).map_err(|error| {
            format!(
                "Could not save memory watches to {}: {error}",
                path.display()
            )
        })
    }

    fn show_memory_window(&mut self, ctx: &egui::Context) {
        if !self.memory_open {
            return;
        }
        self.load_memory_watches();
        let Some(system) = self.system.as_ref() else {
            self.memory_open = false;
            return;
        };

        self.memory_tick = self.memory_tick.wrapping_add(1);
        let mut open = self.memory_open;
        let mut draw = |ui: &mut egui::Ui| {
            ui.horizontal(|ui| {
                ui.label("Region");
                let old_region = self.memory_region;
                egui::ComboBox::from_label("")
                    .selected_text(self.memory_region.label())
                    .show_ui(ui, |ui| {
                        for region in MemoryRegion::ALL {
                            let available = region.len(system) > 0;
                            ui.add_enabled_ui(available, |ui| {
                                ui.selectable_value(
                                    &mut self.memory_region,
                                    region,
                                    region.label(),
                                );
                            });
                        }
                    });
                if self.memory_region != old_region {
                    self.memory_start = 0;
                    self.memory_address = format!("{:04X}", self.memory_region.base_address());
                    self.memory_selected_offset = None;
                    self.memory_search_candidates.clear();
                    self.memory_error = None;
                }

                ui.label("Address");
                let address = ui.add(
                    egui::TextEdit::singleline(&mut self.memory_address)
                        .desired_width(80.0)
                        .font(egui::TextStyle::Monospace),
                );
                let mut jump = ui.button("Go").clicked();
                if address.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    jump = true;
                }
                if jump {
                    let text = self.memory_address.trim();
                    let text = text
                        .strip_prefix("0x")
                        .or_else(|| text.strip_prefix("0X"))
                        .unwrap_or(text);
                    let parsed = usize::from_str_radix(text, 16);
                    let region = self.memory_region;
                    let size = region.len(system);
                    match parsed {
                        Ok(address) => {
                            let offset = address.checked_sub(region.base_address());
                            if let Some(offset) = offset.filter(|offset| *offset < size) {
                                self.memory_start = offset;
                                self.memory_hex_reset_scroll = true;
                                self.memory_error = None;
                            } else {
                                self.memory_error = Some(format!(
                                    "Address is outside the {} region.",
                                    region.label()
                                ));
                            }
                        }
                        Err(_) => {
                            self.memory_error =
                                Some("Enter a hexadecimal address (for example 2A40).".into());
                        }
                    }
                }
                if self.memory_region == MemoryRegion::Cpu {
                    if ui.small_button("PC").clicked() {
                        self.memory_start = usize::from(system.cpu().pc);
                        self.memory_address = format!("{:04X}", system.cpu().pc);
                        self.memory_hex_reset_scroll = true;
                        self.memory_error = None;
                    }
                    if ui.small_button("SP").clicked() {
                        self.memory_start = usize::from(system.cpu().sp);
                        self.memory_address = format!("{:04X}", system.cpu().sp);
                        self.memory_hex_reset_scroll = true;
                        self.memory_error = None;
                    }
                    if ui.small_button("Regs").clicked() {
                        self.memory_start = 0;
                        self.memory_address = "0000".to_owned();
                        self.memory_hex_reset_scroll = true;
                        self.memory_error = None;
                    }
                }
            });

            if let Some(error) = &self.memory_error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }

            let region = self.memory_region;
            let size = region.len(system);
            if size == 0 {
                ui.label("This region is empty. Insert a cartridge to inspect it.");
                return;
            }
            self.memory_start = self.memory_start.min(size - 1);
            let first_row = self.memory_start / 16;
            let row_count = (size - first_row * 16).div_ceil(16);

            if region == MemoryRegion::Cpu {
                ui.horizontal_wrapped(|ui| {
                    ui.label("MMU banks:");
                    for (index, bank) in system.bus().banks.iter().enumerate() {
                        let source = match bank.source {
                            BankSource::Kernel => "BIOS".to_owned(),
                            BankSource::Cart(slot) => format!("cart {}", slot + 1),
                        };
                        ui.monospace(format!(
                            "{:04X}-{:04X} {} @ {:05X}",
                            0x2000 + index * 0x2000,
                            0x3FFF + index * 0x2000,
                            source,
                            bank.offset
                        ));
                    }
                });
            } else {
                ui.label(format!(
                    "{} bytes  ·  base address {:04X}",
                    size,
                    region.base_address()
                ));
            }

            let previous_tab = self.memory_tab;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.memory_tab, MemoryTab::Hex, "Hex");
                ui.selectable_value(&mut self.memory_tab, MemoryTab::HeatMap, "Heat map");
                ui.selectable_value(&mut self.memory_tab, MemoryTab::Vram, "VRAM pixels");
                ui.selectable_value(&mut self.memory_tab, MemoryTab::Search, "Search");
            });
            if previous_tab == MemoryTab::HeatMap && self.memory_tab != MemoryTab::HeatMap {
                self.memory_heatmap.reset();
            }
            ui.separator();
            match self.memory_tab {
                MemoryTab::Hex => {
                    ui.horizontal(|ui| {
                        ui.monospace("ADDRESS");
                        ui.add_space(18.0);
                        ui.monospace("00 01 02 03 04 05 06 07 08 09 0A 0B 0C 0D 0E 0F");
                        ui.add_space(12.0);
                        ui.monospace("ASCII");
                    });
                    let mut scroll = egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height((ui.available_height() - 115.0).max(40.0));
                    if self.memory_hex_reset_scroll {
                        scroll = scroll.vertical_scroll_offset(0.0);
                        self.memory_hex_reset_scroll = false;
                    }
                    scroll.show_rows(
                        ui,
                        ui.text_style_height(&egui::TextStyle::Monospace) + 4.0,
                        row_count,
                        |ui, rows| {
                            for row in rows {
                                let offset = (first_row + row) * 16;
                                ui.horizontal(|ui| {
                                    ui.monospace(format!("{:04X}", region.base_address() + offset));
                                    for column in 0..16 {
                                        let byte_offset = offset + column;
                                        if let Some(byte) = region.read(system, byte_offset) {
                                            let key = (region, byte_offset);
                                            if let Some(previous) =
                                                self.memory_last_values.insert(key, byte)
                                                && previous != byte
                                            {
                                                self.memory_changed_tick
                                                    .insert(key, self.memory_tick);
                                            }
                                            let changed = self
                                                .memory_changed_tick
                                                .get(&key)
                                                .is_some_and(|tick| {
                                                    self.memory_tick.saturating_sub(*tick) < 4
                                                });
                                            let selected =
                                                self.memory_selected_offset == Some(byte_offset);
                                            let color = if changed {
                                                egui::Color32::YELLOW
                                            } else {
                                                egui::Color32::from_rgb(130, 210, 220)
                                            };
                                            if ui
                                                .selectable_label(
                                                    selected,
                                                    egui::RichText::new(format!("{byte:02X}"))
                                                        .monospace()
                                                        .color(color),
                                                )
                                                .clicked()
                                            {
                                                self.memory_selected_offset = Some(byte_offset);
                                                self.memory_edit_value = format!("{byte:02X}");
                                            }
                                        } else {
                                            ui.add_sized([20.0, 18.0], egui::Label::new("  "));
                                        }
                                    }
                                    let ascii: String = (0..16)
                                        .map(|column| {
                                            region.read(system, offset + column).map_or(
                                                ' ',
                                                |byte| {
                                                    if byte.is_ascii_graphic() {
                                                        char::from(byte)
                                                    } else {
                                                        '.'
                                                    }
                                                },
                                            )
                                        })
                                        .collect();
                                    ui.monospace(ascii);
                                });
                            }
                        },
                    );

                    ui.separator();
                    if let Some(offset) = self.memory_selected_offset {
                        let address = region.base_address() + offset;
                        ui.horizontal(|ui| {
                            ui.label(format!("Selected {:04X}", address));
                            egui::ComboBox::from_id_salt("memory_interpretation")
                                .selected_text(match self.memory_interpretation {
                                    MemoryInterpretation::Byte => "Byte",
                                    MemoryInterpretation::Word => "Word",
                                    MemoryInterpretation::Pointer => "Pointer",
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut self.memory_interpretation,
                                        MemoryInterpretation::Byte,
                                        "Byte",
                                    );
                                    ui.selectable_value(
                                        &mut self.memory_interpretation,
                                        MemoryInterpretation::Word,
                                        "Word (big-endian)",
                                    );
                                    ui.selectable_value(
                                        &mut self.memory_interpretation,
                                        MemoryInterpretation::Pointer,
                                        "Pointer",
                                    );
                                });
                            let displayed_value = match self.memory_interpretation {
                                MemoryInterpretation::Byte => {
                                    memory_value(system, region, offset, false)
                                        .map_or_else(|| "--".into(), |value| format!("{value:02X}"))
                                }
                                MemoryInterpretation::Word => {
                                    memory_value(system, region, offset, true)
                                        .map_or_else(|| "--".into(), |value| format!("{value:04X}"))
                                }
                                MemoryInterpretation::Pointer => memory_value(
                                    system, region, offset, true,
                                )
                                .map_or_else(|| "--".into(), |value| format!("→ {value:04X}")),
                            };
                            ui.monospace(displayed_value);
                            ui.label("Edit");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.memory_edit_value)
                                    .desired_width(44.0)
                                    .font(egui::TextStyle::Monospace),
                            );
                            let can_edit =
                                !self.running && memory_write_address(region, offset).is_some();
                            let write = ui
                                .add_enabled(can_edit, egui::Button::new("Write"))
                                .on_disabled_hover_text(
                                    "Pause first; ROM, BIOS, and hardware registers are read-only",
                                )
                                .clicked();
                            if write {
                                let Some(address) = memory_write_address(region, offset) else {
                                    self.memory_error = Some("This address is read-only.".into());
                                    return;
                                };
                                match u8::from_str_radix(
                                    self.memory_edit_value
                                        .trim()
                                        .trim_start_matches("0x")
                                        .trim_start_matches("0X"),
                                    16,
                                ) {
                                    Ok(value) => {
                                        self.memory_pending_edit = Some((address, value));
                                    }
                                    Err(error) => {
                                        self.memory_error =
                                            Some(format!("Invalid byte value: {error}"));
                                    }
                                }
                            }
                            ui.label("Watch name");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.memory_watch_name)
                                    .desired_width(100.0),
                            );
                            if ui.button("Add write watch").clicked() {
                                if let Some(address) = memory_watch_address(region, offset) {
                                    let name = self.memory_watch_name.trim();
                                    self.memory_pending_watch = Some(NamedMemoryWatch {
                                        address,
                                        name: if name.is_empty() {
                                            format!("Watch {address:04X}")
                                        } else {
                                            name.to_owned()
                                        },
                                    });
                                } else {
                                    self.memory_error =
                                        Some("Write watches require a CPU-visible address.".into());
                                }
                            }
                            if ui.button("Add breakpoint").clicked() {
                                if region == MemoryRegion::Cpu {
                                    self.memory_pending_breakpoint = Some(address as u16);
                                } else {
                                    self.memory_error =
                                        Some("Breakpoints require a CPU-visible address.".into());
                                }
                            }
                        });
                    } else {
                        ui.label("Select a byte to inspect, edit, or add a debugger watch.");
                    }
                    ui.collapsing("Named write watches", |ui| {
                        if self.memory_watches.is_empty() {
                            ui.label("No named watches for this game.");
                        }
                        let mut remove = None;
                        for (index, watch) in self.memory_watches.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.monospace(format!("{:04X}", watch.address));
                                ui.label(&watch.name);
                                ui.monospace(format!("{:02X}", system.peek(watch.address)));
                                if ui.small_button("Remove").clicked() {
                                    remove = Some(index);
                                }
                            });
                        }
                        if let Some(index) = remove {
                            self.memory_pending_watch_remove = Some(index);
                        }
                    });
                }
                MemoryTab::HeatMap => {
                    let mut start =
                        self.memory_start / memory_heatmap::PAGE_BYTES * memory_heatmap::PAGE_BYTES;
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(start > 0, egui::Button::new("Previous page"))
                            .clicked()
                        {
                            start -= memory_heatmap::PAGE_BYTES;
                            self.memory_start = start;
                            self.memory_address = format!("{:04X}", region.base_address() + start);
                        }
                        if ui
                            .add_enabled(
                                start + memory_heatmap::PAGE_BYTES < size,
                                egui::Button::new("Next page"),
                            )
                            .clicked()
                        {
                            start += memory_heatmap::PAGE_BYTES;
                            self.memory_start = start;
                            self.memory_address = format!("{:04X}", region.base_address() + start);
                        }
                        ui.selectable_value(
                            &mut self.memory_heatmap_mode,
                            memory_heatmap::HeatMapMode::Changes,
                            "Recent changes",
                        );
                        ui.selectable_value(
                            &mut self.memory_heatmap_mode,
                            memory_heatmap::HeatMapMode::Values,
                            "Byte values",
                        );
                    });
                    self.memory_heatmap.sample(system, region, start);
                    let byte_count = self.memory_heatmap.len();
                    let rows = byte_count.div_ceil(memory_heatmap::COLUMNS);
                    ui.label(format!(
                        "{:04X}–{:04X}  ·  64 bytes per row  ·  {} recently changed",
                        region.base_address() + start,
                        region.base_address() + start + byte_count - 1,
                        self.memory_heatmap.active_count()
                    ));
                    ui.horizontal_wrapped(|ui| match self.memory_heatmap_mode {
                        memory_heatmap::HeatMapMode::Changes => {
                            ui.label("Changes between samples:");
                            ui.colored_label(egui::Color32::from_rgb(39, 81, 137), "older");
                            ui.colored_label(egui::Color32::from_rgb(141, 75, 156), "→");
                            ui.colored_label(egui::Color32::from_rgb(236, 112, 62), "→");
                            ui.colored_label(egui::Color32::from_rgb(255, 239, 140), "newer");
                            ui.label("(not a write trace)");
                        }
                        memory_heatmap::HeatMapMode::Values => {
                            ui.label("Byte value: black 00 → white FF");
                        }
                    });
                    if self.memory_heatmap_mode == memory_heatmap::HeatMapMode::Changes {
                        if self.memory_heatmap.active_count() == 0 {
                            ui.label(
                                "No changes yet. Run or step the emulator to compare snapshots.",
                            );
                        } else {
                            ui.label("Colors fade as emulation advances; they stay visible while paused.");
                        }
                    }
                    if region == MemoryRegion::Cpu && start < 0xE000 && start + byte_count > 0xA000
                    {
                        ui.label("CPU reads return 00 for write-only VRAM; select the VRAM region to inspect its contents.");
                    }
                    let image = self.memory_heatmap.image(self.memory_heatmap_mode);
                    let texture = self.memory_graph_texture.get_or_insert_with(|| {
                        ui.ctx().load_texture(
                            "memory-heat-map",
                            image.clone(),
                            TextureOptions::NEAREST,
                        )
                    });
                    texture.set(image, TextureOptions::NEAREST);
                    let scale = ((ui.available_width() - 70.0) / memory_heatmap::COLUMNS as f32)
                        .min((ui.available_height() - 48.0) / rows as f32)
                        .clamp(2.0, 8.0);
                    let map_size =
                        Vec2::new(memory_heatmap::COLUMNS as f32 * scale, rows as f32 * scale);
                    let mut hovered = None;
                    ui.horizontal(|ui| {
                        let (response, painter) =
                            ui.allocate_painter(Vec2::new(64.0, map_size.y), egui::Sense::hover());
                        for row in (0..rows).step_by(8) {
                            let address =
                                region.base_address() + start + row * memory_heatmap::COLUMNS;
                            painter.text(
                                egui::pos2(
                                    response.rect.right() - 4.0,
                                    response.rect.top() + row as f32 * scale,
                                ),
                                egui::Align2::RIGHT_TOP,
                                format!("{address:04X}"),
                                egui::FontId::monospace(10.0),
                                ui.visuals().text_color(),
                            );
                        }
                        let response = ui.add(
                            egui::Image::new((texture.id(), map_size)).sense(egui::Sense::click()),
                        );
                        if let Some(pos) = response.hover_pos() {
                            hovered = memory_heatmap::index_at(response.rect, pos, byte_count);
                        }
                        if response.clicked()
                            && let Some(index) = hovered
                            && let Some(value) = self.memory_heatmap.value(index)
                        {
                            let offset = start + index;
                            self.memory_selected_offset = Some(offset);
                            self.memory_start = offset;
                            self.memory_address = format!("{:04X}", region.base_address() + offset);
                            self.memory_edit_value = format!("{value:02X}");
                            self.memory_hex_reset_scroll = true;
                            self.memory_heatmap.reset();
                            self.memory_tab = MemoryTab::Hex;
                        }
                    });
                    if let Some(index) = hovered {
                        if let Some(value) = self.memory_heatmap.value(index) {
                            ui.monospace(format!(
                                "{:04X}  =  {value:02X}    ·  click to inspect in Hex",
                                region.base_address() + start + index
                            ));
                        }
                    } else {
                        ui.label(
                            "Hover a cell for its address and value; click to inspect it in Hex.",
                        );
                    }
                }
                MemoryTab::Vram => {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.memory_graph_page, 0, "VRAM page 0");
                        ui.selectable_value(&mut self.memory_graph_page, 1, "VRAM page 1");
                        let displayed_page =
                            usize::from(system.bus().reg(gc_core::regs::LCDC) & 0x40 != 0);
                        ui.label(if displayed_page == self.memory_graph_page {
                            "Displayed by LCD"
                        } else {
                            "Off-screen page"
                        });
                        ui.checkbox(&mut self.memory_graph_use_lcd_palette, "LCD palette");
                    });
                    ui.horizontal(|ui| {
                        ui.label("Start offset");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.memory_graph_start)
                                .desired_width(72.0)
                                .font(egui::TextStyle::Monospace),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.memory_graph_width, 1..=SCREEN_WIDTH)
                                .text("Width"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.memory_graph_height, 1..=SCREEN_HEIGHT)
                                .text("Height"),
                        );
                    });
                    let start_text = self.memory_graph_start.trim();
                    let start_text = start_text
                        .strip_prefix("0x")
                        .or_else(|| start_text.strip_prefix("0X"))
                        .unwrap_or(start_text);
                    let start = match usize::from_str_radix(start_text, 16) {
                        Ok(start) if start < 0x2000 => start,
                        _ => {
                            ui.colored_label(
                                egui::Color32::LIGHT_RED,
                                "Start offset must be within 0000-1FFF.",
                            );
                            0
                        }
                    };
                    let image = vram_tile_image(
                        system,
                        self.memory_graph_page,
                        start,
                        self.memory_graph_width,
                        self.memory_graph_height,
                        self.memory_graph_use_lcd_palette,
                    );
                    let texture = self.memory_graph_texture.get_or_insert_with(|| {
                        ui.ctx().load_texture(
                            "memory-vram-page",
                            image.clone(),
                            TextureOptions::NEAREST,
                        )
                    });
                    texture.set(image, TextureOptions::NEAREST);
                    let scale = (ui.available_width() / self.memory_graph_width as f32)
                        .min(ui.available_height() / self.memory_graph_height as f32)
                        .max(1.0);
                    let size = Vec2::new(
                        self.memory_graph_width as f32 * scale,
                        self.memory_graph_height as f32 * scale,
                    );
                    let response =
                        ui.add(egui::Image::new((texture.id(), size)).sense(egui::Sense::click()));
                    if response.clicked()
                        && let Some(pointer) = response.interact_pointer_pos()
                    {
                        let x = (((pointer.x - response.rect.left()) / response.rect.width())
                            * self.memory_graph_width as f32)
                            as usize;
                        let y = (((pointer.y - response.rect.top()) / response.rect.height())
                            * self.memory_graph_height as f32)
                            as usize;
                        let offset = self.memory_graph_page * 0x2000 + start + x * 40 + y / 4;
                        if offset < (self.memory_graph_page + 1) * 0x2000 {
                            self.memory_region = MemoryRegion::Vram;
                            self.memory_selected_offset = Some(offset);
                            self.memory_start = offset;
                            self.memory_address = format!("{:04X}", 0xA000 + offset);
                            self.memory_edit_value = format!("{:02X}", system.bus().vram[offset]);
                            self.memory_hex_reset_scroll = true;
                            self.memory_tab = MemoryTab::Hex;
                        }
                    }
                    ui.label(
                        "Click a pixel to inspect its VRAM byte. Decoded as column-major 2-bit pixels.",
                    );
                }
                MemoryTab::Search => {
                    ui.horizontal(|ui| {
                        ui.label("Value");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.memory_search_value)
                                .desired_width(72.0)
                                .font(egui::TextStyle::Monospace),
                        );
                        ui.checkbox(&mut self.memory_search_word, "16-bit big-endian");
                        if ui.button("Find value").clicked() {
                            self.memory_pending_search = Some(true);
                        }
                    });
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_label("Filter candidates")
                            .selected_text(self.memory_search_filter.label())
                            .show_ui(ui, |ui| {
                                for filter in MemorySearchFilter::ALL {
                                    ui.selectable_value(
                                        &mut self.memory_search_filter,
                                        filter,
                                        filter.label(),
                                    );
                                }
                            });
                        if ui
                            .add_enabled(
                                !self.memory_search_candidates.is_empty(),
                                egui::Button::new("Narrow"),
                            )
                            .clicked()
                        {
                            self.memory_pending_search = Some(false);
                        }
                        if ui.button("Clear").clicked() {
                            self.memory_search_candidates.clear();
                        }
                        ui.label(format!(
                            "{} candidates",
                            self.memory_search_candidates.len()
                        ));
                    });
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for (offset, value) in
                            self.memory_search_candidates.iter().take(100).copied()
                        {
                            if ui
                                .button(format!(
                                    "{:04X}    {:0width$X}",
                                    region.base_address() + offset,
                                    value,
                                    width = if self.memory_search_word { 4 } else { 2 }
                                ))
                                .clicked()
                            {
                                self.memory_selected_offset = Some(offset);
                                self.memory_start = offset;
                                self.memory_address =
                                    format!("{:04X}", region.base_address() + offset);
                                self.memory_hex_reset_scroll = true;
                                self.memory_tab = MemoryTab::Hex;
                            }
                        }
                    });
                }
            }
            ui.separator();
            ui.label("Reads are side-effect-free. Editing is available only while paused.");
        };
        ctx.show_viewport_immediate(
            memory_viewport_id(),
            egui::ViewportBuilder::default()
                .with_title("Memory Visualizer")
                .with_inner_size([840.0, 560.0]),
            |child_ctx, class| {
                if class == egui::ViewportClass::Embedded {
                    egui::Window::new("Memory Visualizer")
                        .open(&mut open)
                        .default_size([840.0, 560.0])
                        .show(child_ctx, &mut draw);
                } else {
                    if child_ctx.input(|input| input.viewport().close_requested()) {
                        open = false;
                    }
                    egui::CentralPanel::default().show(child_ctx, &mut draw);
                }
            },
        );
        if !open {
            self.memory_heatmap.reset();
            ctx.request_repaint();
        }
        self.memory_open = open;
        if let Some((address, value)) = self.memory_pending_edit.take() {
            if self.running {
                self.memory_error = Some("Pause emulation before editing memory.".into());
            } else if let Some(system) = &mut self.system {
                system.poke(address, value);
                self.memory_error = None;
                ctx.request_repaint();
            }
        }
        if let Some(address) = self.memory_pending_breakpoint.take()
            && let Some(system) = &mut self.system
            && !system.breakpoints().contains(&address)
        {
            system.breakpoints_mut().push(address);
        }
        if let Some(index) = self.memory_pending_watch_remove.take()
            && index < self.memory_watches.len()
        {
            self.memory_watches.remove(index);
            if let Err(error) = self.save_memory_watches() {
                self.memory_error = Some(error);
            }
            if let Some(system) = &mut self.system {
                system.set_write_watches(
                    self.memory_watches
                        .iter()
                        .map(|watch| (watch.address, watch.address))
                        .collect(),
                );
            }
        }
        if let Some(watch) = self.memory_pending_watch.take()
            && !self
                .memory_watches
                .iter()
                .any(|existing| existing.address == watch.address)
        {
            self.memory_watches.push(watch.clone());
            if let Some(system) = &mut self.system {
                system.add_write_watch((watch.address, watch.address));
            }
            if let Err(error) = self.save_memory_watches() {
                self.memory_error = Some(error);
            }
        }
        if let Some(start_search) = self.memory_pending_search.take() {
            let Some(system) = self.system.as_ref() else {
                return;
            };
            let text = self.memory_search_value.trim();
            let text = text
                .strip_prefix("0x")
                .or_else(|| text.strip_prefix("0X"))
                .unwrap_or(text);
            let parsed = u16::from_str_radix(text, 16);
            let max_value = if self.memory_search_word {
                u16::MAX
            } else {
                u8::MAX.into()
            };
            match parsed {
                Ok(target) if target <= max_value => {
                    if start_search {
                        self.memory_search_candidates = find_memory_values(
                            system,
                            self.memory_region,
                            target,
                            self.memory_search_word,
                        );
                    } else {
                        narrow_memory_values(
                            system,
                            self.memory_region,
                            self.memory_search_word,
                            self.memory_search_filter,
                            &mut self.memory_search_candidates,
                        );
                    }
                    self.memory_error = None;
                }
                Ok(_) => {
                    self.memory_error = Some(if self.memory_search_word {
                        "A word search value must be between 0000 and FFFF.".into()
                    } else {
                        "A byte search value must be between 00 and FF.".into()
                    });
                }
                Err(error) => self.memory_error = Some(format!("Invalid search value: {error}")),
            }
        }
    }

    fn update_ui(&mut self, ctx: &egui::Context) {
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
                    self.audio_error.is_some(),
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
                            .on_hover_text("Load BIOS images from the GC_ROM_DIR directory")
                            .clicked()
                        {
                            ui.close_menu();
                            self.load_bios_from_env();
                        }
                    });
                    if ui.button("Controls...").clicked() {
                        ui.close_menu();
                        self.set_controls_open(!self.controls_open, ctx);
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
                        if self.audio_error.is_some() {
                            "Audio (!)"
                        } else {
                            "Audio"
                        },
                        |ui| {
                            ui.checkbox(&mut self.audio_muted, "Mute");
                            ui.add(
                                egui::Slider::new(&mut self.audio_volume, 0.0..=1.0).text("Volume"),
                            );
                            ui.label("SG2 noise is experimental (unverified feedback circuit).");
                            if let Some(error) = &self.audio_error {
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
                                ui.label("High-refresh patch: CPU speed temporarily set to 8×.");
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
                    if ui
                        .add_enabled(self.system.is_some(), egui::Button::new("Memory..."))
                        .on_disabled_hover_text("Load a BIOS to inspect memory")
                        .clicked()
                    {
                        ui.close_menu();
                        if self.memory_open {
                            ctx.send_viewport_cmd_to(
                                memory_viewport_id(),
                                egui::ViewportCommand::Focus,
                            );
                        }
                        self.memory_open = true;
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
                        .is_some_and(|system| system.bus().carts.iter().any(Option::is_some));
                    if ui
                        .add_enabled(has_cart, egui::Button::new("Colourize..."))
                        .on_hover_text("Paint colours onto the game and save them for this cartridge")
                        .on_disabled_hover_text("Insert a cartridge to colourize it")
                        .clicked()
                    {
                        ui.close_menu();
                        self.colourizer.open(ctx);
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
                            cart_action = Some(CartAction::Insert(slot));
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
                                cart_action = Some(CartAction::InsertRecent(index));
                                ui.close_menu();
                            }
                        }
                    });
                    ui.separator();
                    for slot in 0..2 {
                        let inserted = self
                            .system
                            .as_ref()
                            .is_some_and(|system| system.bus().carts[slot].is_some());
                        if ui
                            .add_enabled(inserted, egui::Button::new(format!("Eject slot {}", slot + 1)))
                            .clicked()
                        {
                            cart_action = Some(CartAction::Eject(slot));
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
                            self.auto_launch = None;
                        }
                    }
                    if changed {
                        self.save_settings();
                    }
                    ui.separator();
                    ui.menu_button("Patches", |ui| {
                        let mut available: Vec<&'static Patch> = Vec::new();
                        if let Some(system) = &self.system {
                            for cart in system.bus().carts.iter().flatten() {
                                for patch in cart.available_patches() {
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
                                cart_action = Some(CartAction::SetPatch(patch, enabled));
                                ui.close_menu();
                            }
                        }
                    });
                    ui.menu_button("Cheats", |ui| {
                        if let Ok(path) = &self.cheats_path {
                            ui.label(format!("Definitions: {}", path.display()));
                        }
                        if let Some(system) = &self.system {
                            for (slot, cart) in system.bus().carts.iter().enumerate() {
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
                        if let Some(error) = &self.cheats_error {
                            ui.colored_label(egui::Color32::YELLOW, error);
                        }
                        if ui.button("Reload cheats").clicked() {
                            cart_action = Some(CartAction::ReloadCheats);
                            ui.close_menu();
                        }
                        ui.separator();
                        let mut available = false;
                        for (index, cheat) in self.cheats.iter().enumerate() {
                            let matches_cart = self.system.as_ref().is_some_and(|system| {
                                system.bus().carts.iter().flatten().any(|cart| {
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
                                cart_action = Some(CartAction::SetCheat(index, enabled));
                            }
                        }
                        if !available {
                            ui.label("No cheats defined for the inserted cartridges");
                        }
                    });
                });
                let mut states_open = false;
                ui.menu_button(format!("States (slot {})", self.state_slot), |ui| {
                    states_open = true;
                    for slot in 1..=STATE_SLOTS {
                        ui.radio_value(&mut self.state_slot, slot, format!("Slot {slot}"));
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
                    self.state_preview = None;
                    self.state_preview_texture = None;
                }
                if ui
                    .button(if self.running {
                        "Pause (F5)"
                    } else {
                        "Run (F5)"
                    })
                    .clicked()
                {
                    toggle_requested = true;
                }
                if ui.button("Step (F10)").clicked() {
                    step_requested = true;
                }
                if ui.button("Reset (F2)").clicked() {
                    reset_requested = true;
                }
                let cart_loaded = self
                    .system
                    .as_ref()
                    .is_some_and(|system| system.bus().carts[0].is_some());
                if ui
                    .add_enabled(cart_loaded, egui::Button::new("Launch cart"))
                    .on_hover_text("On the BIOS main menu, hold the Cartridge icon for one second")
                    .on_disabled_hover_text("Insert a cartridge into slot 1 to launch it")
                    .clicked()
                {
                    self.auto_launch = None;
                    self.cartridge_tap.start();
                    self.running = true;
                    self.next_frame_at = Instant::now();
                    self.status = "Selecting Cartridge on the BIOS menu".to_owned();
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
        if self.controls_open {
            self.show_controls(ctx);
        }
        if let Some(action) = cart_action.take() {
            self.apply_cart_action(action);
        }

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
            self.memory_region = jump.region;
            self.memory_start = jump.offset;
            self.memory_selected_offset = Some(jump.offset);
            self.memory_address = format!("{:04X}", jump.region.base_address() + jump.offset);
            self.memory_edit_value = format!(
                "{:02X}",
                jump.region
                    .read(system, jump.offset)
                    .expect("graphics viewer selected a valid memory address")
            );
            self.memory_tab = MemoryTab::Hex;
            self.memory_hex_reset_scroll = true;
            self.memory_heatmap.reset();
            self.memory_error = None;
            self.memory_open = true;
            ctx.send_viewport_cmd_to(memory_viewport_id(), egui::ViewportCommand::Focus);
        }
        self.show_memory_window(ctx);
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
            self.memory_heatmap.reset();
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
}

impl DesktopApp {
    fn apply_cart_action(&mut self, action: CartAction) {
        match action {
            CartAction::Insert(slot) => self.insert_cart_dialog(slot),
            CartAction::InsertRecent(index) => {
                if let Some(cart) = self.settings.recent.get(index) {
                    let path = cart.path.clone();
                    if let Err(error) = self.insert_cart_file(0, &path) {
                        self.status = error;
                    }
                }
            }
            CartAction::Eject(slot) => self.eject_cart(slot),
            CartAction::SetPatch(patch, enabled) => self.set_patch(patch, enabled),
            CartAction::SetCheat(index, enabled) => self.set_cheat(index, enabled),
            CartAction::ReloadCheats => self.reload_cheats(),
        }
    }

    fn set_cheat(&mut self, index: usize, enabled: bool) {
        let Some(cheat) = self.cheats.get(index) else {
            self.status = "Could not change cheat: definition no longer exists".to_owned();
            return;
        };
        let name = cheat.definition.name.clone();
        let selected = self
            .cheats
            .iter()
            .enumerate()
            .filter(|(i, cheat)| if *i == index { enabled } else { cheat.enabled })
            .map(|(_, cheat)| cheat.definition.clone())
            .collect();
        let Some(system) = &mut self.system else {
            self.status = "Load a BIOS before enabling cheats".to_owned();
            return;
        };
        match system.set_cheats(selected) {
            Ok(()) => {
                self.cheats[index].enabled = enabled;
                self.status = format!(
                    "Cheat {name} {}",
                    if enabled { "enabled" } else { "disabled" }
                );
            }
            Err(error) => self.status = format!("Could not enable cheat: {error}"),
        }
    }

    fn reload_cheats(&mut self) {
        let result = self
            .cheats_path
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|path| read_cheats(path));
        match result {
            Ok(cheats) => {
                if let Some(system) = &mut self.system {
                    system
                        .set_cheats(Vec::new())
                        .expect("empty cheat list is valid");
                }
                self.cheats = cheats;
                self.cheats_error = None;
                self.status = "Cheats reloaded; all cheats are disabled".to_owned();
            }
            Err(error) => {
                self.status =
                    format!("Could not reload cheats; previous cheats remain active: {error}");
                self.cheats_error = Some(error);
            }
        }
    }

    /// Switches a patch in the settings and on any inserted cartridge it
    /// targets. Display-only patches take effect at once; ROM edits power-cycle.
    fn set_patch(&mut self, patch: &'static Patch, enabled: bool) {
        self.settings.set_patch(patch, enabled);
        self.save_settings();
        let state = if enabled { "enabled" } else { "disabled" };
        let Some(system) = &mut self.system else {
            return;
        };
        let mut swapped = false;
        for slot in 0..2 {
            let Some(cart) = &system.bus().carts[slot] else {
                continue;
            };
            if !cart.available_patches().any(|p| p.id == patch.id) {
                continue;
            }
            let chosen: Vec<_> = cart
                .available_patches()
                .filter(|p| self.settings.patch_enabled(p))
                .collect();
            match cart.with_patches(&chosen) {
                Ok(cart) => {
                    if let Some((crc, _)) = &mut self.slot_files[slot] {
                        *crc = cart.file_crc;
                    }
                    system.insert_cart(slot, cart);
                    swapped = true;
                }
                Err(error) => {
                    self.status = format!("Could not apply {}: {error}", patch.id);
                    return;
                }
            }
        }
        self.status = if !swapped {
            format!(
                "Patch {} {state}; it applies when {} is inserted",
                patch.id, patch.game
            )
        } else if patch.changes_rom() {
            self.boot();
            self.running = true;
            format!("Patch {} {state}; the machine was power-cycled", patch.id)
        } else {
            format!("Patch {} {state}", patch.id)
        };
    }

    /// Applies the patches enabled in the settings to a freshly loaded cartridge.
    fn with_enabled_patches(&self, cart: Cart) -> Cart {
        let chosen: Vec<_> = cart
            .available_patches()
            .filter(|p| self.settings.patch_enabled(p))
            .collect();
        if chosen.is_empty() {
            return cart;
        }
        // The CRC already matched the patch target, so this cannot fail in
        // practice; fall back to the unpatched image if it does.
        cart.with_patches(&chosen).unwrap_or(cart)
    }

    /// Always-visible summary of both cartridge slots, read from the running machine.
    fn show_cartridge_panel(&mut self, ctx: &egui::Context) -> Option<CartAction> {
        let mut action = None;
        egui::TopBottomPanel::bottom("cartridges").show(ctx, |ui| {
            egui::Grid::new("cartridge_slots")
                .num_columns(7)
                .spacing([12.0, 2.0])
                .show(ui, |ui| {
                    for slot in 0..2 {
                        let cart = self
                            .system
                            .as_ref()
                            .and_then(|system| system.bus().carts[slot].as_ref());
                        let name = format!("Slot {}", slot + 1);
                        if slot == 0 {
                            ui.strong(name).on_hover_text(
                                "The BIOS Cartridge icon and Launch cart start this slot",
                            );
                        } else {
                            ui.label(name);
                        }
                        match cart {
                            Some(cart) => {
                                ui.label(cart.title());
                                let file = self.slot_files[slot]
                                    .as_ref()
                                    .filter(|(crc, _)| *crc == cart.file_crc)
                                    .map(|(_, path)| path);
                                match file {
                                    Some(path) => {
                                        ui.label(
                                            path.file_name().map_or_else(String::new, |name| {
                                                name.to_string_lossy().into_owned()
                                            }),
                                        )
                                        .on_hover_text(path.display().to_string());
                                    }
                                    None => {
                                        ui.weak("(unknown file)");
                                    }
                                }
                                ui.label(format_size(cart.file_size));
                                ui.monospace(format!("CRC32 {:08X}", cart.file_crc));
                            }
                            None => {
                                ui.weak("Empty");
                                ui.label("");
                                ui.label("");
                                ui.label("");
                            }
                        }
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(self.system.is_some(), egui::Button::new("Insert…"))
                                .on_hover_text(format!("Insert a cartridge into slot {}", slot + 1))
                                .clicked()
                            {
                                action = Some(CartAction::Insert(slot));
                            }
                            if ui
                                .add_enabled(cart.is_some(), egui::Button::new("Eject"))
                                .on_hover_text(format!("Eject slot {}", slot + 1))
                                .clicked()
                            {
                                action = Some(CartAction::Eject(slot));
                            }
                        });
                        if slot == 0 {
                            ui.weak("BIOS launches this slot");
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });
            if let Some(warning) = &self.slot_warning {
                ui.colored_label(egui::Color32::YELLOW, warning);
            }
        });
        action
    }

    fn show_cart_prompt(&self, ctx: &egui::Context) -> Option<PromptChoice> {
        let prompt = self.cart_prompt.as_ref()?;
        let mut choice = None;
        let response = egui::Modal::new(egui::Id::new("cartridge_prompt")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.heading("Choose a cartridge");
            if let Some(message) = &prompt.message {
                ui.colored_label(egui::Color32::YELLOW, message);
            }
            ui.label("The cartridge is inserted into slot 1 before the BIOS starts.");
            if ui.button("Choose cartridge…").clicked() {
                choice = Some(PromptChoice::Choose);
            }
            if !self.settings.recent.is_empty() {
                ui.separator();
                ui.label("Recent cartridges");
                egui::ScrollArea::vertical()
                    .max_height(200.0)
                    .show(ui, |ui| {
                        for (index, cart) in self.settings.recent.iter().enumerate() {
                            if ui
                                .button(cart.file_name())
                                .on_hover_text(format!(
                                    "{}\nCRC32 {:08X}",
                                    cart.path.display(),
                                    cart.crc
                                ))
                                .clicked()
                            {
                                choice = Some(PromptChoice::Recent(index));
                            }
                        }
                    });
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .button("Start without cartridge")
                    .on_hover_text("Boot the BIOS only and forget the startup cartridge")
                    .clicked()
                {
                    choice = Some(PromptChoice::WithoutCart);
                }
                if ui
                    .button("Cancel")
                    .on_hover_text("Boot the BIOS without a cartridge this time")
                    .clicked()
                {
                    choice = Some(PromptChoice::Cancel);
                }
            });
        });
        choice.or_else(|| response.should_close().then_some(PromptChoice::Cancel))
    }
}

impl eframe::App for DesktopApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_ui(ctx);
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
        "Game.com Emulator",
        options,
        Box::new(|cc| Ok(Box::new(DesktopApp::new(cc, command_line_cart)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::bios::{BiosError, INTERNAL_SIZE, KERNEL_SIZE};
    use gc_core::memory::{BankSource, button};
    use std::fs;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_directory(name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "gamecom-desktop-{name}-{}-{unique}",
            std::process::id()
        ))
    }

    fn test_app(path: PathBuf) -> DesktopApp {
        gc_enhance::install();
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut app =
            DesktopApp::with_settings(Some(System::new(bios)), "Test machine".to_owned(), Ok(path));
        app.running = false;
        app
    }

    fn key_event(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn ui_frame(
        ctx: &egui::Context,
        app: &mut DesktopApp,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ui_frame_at_size(ctx, app, events, Vec2::new(1100.0, 720.0))
    }

    fn ui_frame_at_size(
        ctx: &egui::Context,
        app: &mut DesktopApp,
        events: Vec<egui::Event>,
        size: Vec2,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| app.update_ui(ctx))
    }

    fn text_rect(shape: &egui::Shape, text: &str) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Text(shape) if shape.galley.text() == text => {
                Some(shape.visual_bounding_rect())
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| text_rect(shape, text)),
            _ => None,
        }
    }

    fn visible_text_position(output: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
        output.shapes.iter().find_map(|shape| {
            let position = text_rect(&shape.shape, text)?.center();
            shape.clip_rect.contains(position).then_some(position)
        })
    }

    fn click_text(
        ctx: &egui::Context,
        app: &mut DesktopApp,
        output: &egui::FullOutput,
        text: &str,
    ) -> egui::FullOutput {
        click_text_at_size(ctx, app, output, text, Vec2::new(1100.0, 720.0))
    }

    fn click_text_at_size(
        ctx: &egui::Context,
        app: &mut DesktopApp,
        output: &egui::FullOutput,
        text: &str,
        size: Vec2,
    ) -> egui::FullOutput {
        let pos = visible_text_position(output, text)
            .unwrap_or_else(|| panic!("could not find UI text {text:?}"));
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = ui_frame_at_size(
            ctx,
            app,
            vec![egui::Event::PointerMoved(pos), pointer(true)],
            size,
        );
        ui_frame_at_size(ctx, app, vec![pointer(false)], size)
    }

    fn hover_submenu_at_size(
        ctx: &egui::Context,
        app: &mut DesktopApp,
        output: &egui::FullOutput,
        text: &str,
        size: Vec2,
    ) -> egui::FullOutput {
        let pos = visible_text_position(output, text)
            .unwrap_or_else(|| panic!("could not find submenu {text:?}"));
        let _ = ui_frame_at_size(ctx, app, vec![egui::Event::PointerMoved(pos)], size);
        ui_frame_at_size(ctx, app, vec![], size)
    }

    fn click_menu_item(
        ctx: &egui::Context,
        app: &mut DesktopApp,
        output: &egui::FullOutput,
        menu: &str,
        item: &str,
    ) -> egui::FullOutput {
        let _ = click_text(ctx, app, output, menu);
        let output = ui_frame(ctx, app, vec![]);
        click_text(ctx, app, &output, item)
    }

    fn buttons(app: &DesktopApp) -> u16 {
        app.system.as_ref().unwrap().bus().input.buttons
    }

    fn zero_bios() -> Bios {
        Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap()
    }

    #[test]
    fn cheats_menu_only_shows_matching_definitions_and_toggles_them() {
        let mut app = test_app(test_directory("cheat-menu").join("controls.txt"));
        let cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
        let cheat = Cheat {
            id: "test/lives".into(),
            name: "Test lives".into(),
            cart_crc: cart.original_crc,
            cart_size: cart.file_size,
            address: 0xe123,
            value: 9,
        };
        let mut other = cheat.clone();
        other.id = "other/lives".into();
        other.name = "Other game".into();
        other.cart_crc ^= 1;
        app.cheats = vec![
            DesktopCheat {
                definition: cheat,
                enabled: false,
            },
            DesktopCheat {
                definition: other,
                enabled: false,
            },
        ];
        let system = app.system.as_mut().unwrap();
        system.insert_cart(0, cart);
        system.insert_cart(1, Cart::from_bytes(&[1; 0x8000]).unwrap());
        system.cpu_mut().pc = 0x2000;
        system.bus_mut().banks[0].source = BankSource::Cart(0);

        let ctx = egui::Context::default();
        let size = Vec2::new(800.0, 400.0);
        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        click_text_at_size(&ctx, &mut app, &output, "Cartridge", size);
        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "Cheats", size);
        assert!(visible_text_position(&output, "Other game").is_none());
        click_text_at_size(&ctx, &mut app, &output, "Test lives", size);
        assert!(app.cheats[0].enabled);
        app.system.as_mut().unwrap().step();
        assert_eq!(app.system.as_ref().unwrap().bus().ext_ram[0x123], 9);
        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        click_text_at_size(&ctx, &mut app, &output, "Test lives", size);
        assert!(!app.cheats[0].enabled);
    }

    #[test]
    fn reload_cheats_rejects_bad_files_without_disabling_existing_cheats() {
        let dir = test_directory("cheat-reload");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cheats.txt");
        let mut app = test_app(dir.join("controls.txt"));
        let user = gc_core::cheats::builtin().len();
        fs::write(&path, "test|12345678|8000|E123|09|Test\n").unwrap();
        app.reload_cheats();
        assert_eq!(app.cheats.len(), user + 1);
        app.set_cheat(user, true);
        fs::write(&path, "bad definition").unwrap();
        app.reload_cheats();
        assert!(app.cheats[user].enabled);
        assert!(app.cheats_error.as_ref().unwrap().contains("line 1"));
        fs::write(&path, "test|12345678|8000|E123|05|Test\n").unwrap();
        app.reload_cheats();
        assert!(!app.cheats[user].enabled);
        assert_eq!(app.cheats[user].definition.value, 5);
        assert!(app.cheats_error.is_none());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn memory_region_reads_are_side_effect_free() {
        let mut system = System::new(zero_bios());
        system.bus_mut().ram[0x30] = 0xA5;
        system.bus_mut().vram[0] = 0x5A;
        system.bus_mut().ext_ram[0] = 0xC3;
        system.bus_mut().write_watches.push((0xA000, 0xA000));
        let cycles = system.cycles();
        let frame = system.frame();
        let framebuffer = system.framebuffer().to_vec();

        assert_eq!(MemoryRegion::Cpu.read(&system, 0x30), Some(0xA5));
        assert_eq!(MemoryRegion::Ram.read(&system, 0x30), Some(0xA5));
        assert_eq!(MemoryRegion::Vram.read(&system, 0), Some(0x5A));
        assert_eq!(MemoryRegion::ExtendedRam.read(&system, 0), Some(0xC3));
        assert_eq!(MemoryRegion::InternalBios.read(&system, 0), Some(0));
        assert_eq!(system.cycles(), cycles);
        assert_eq!(system.frame(), frame);
        assert_eq!(system.framebuffer().as_slice(), framebuffer);
        assert_eq!(system.bus().watch_hit, None);
    }

    #[test]
    fn cpu_memory_view_tracks_active_mmu_bank_mapping() {
        let mut system = System::new(zero_bios());
        system.bus_mut().bios.kernel[0] = 0x19;
        assert_eq!(MemoryRegion::Cpu.read(&system, 0x2000), Some(0x19));

        let mut cart = Cart::from_bytes(&vec![0; 0x8000]).unwrap();
        cart.rom[0] = 0xA7;
        system.insert_cart(0, cart);
        system.bus_mut().banks[0] = gc_core::memory::Bank {
            source: BankSource::Cart(0),
            offset: 0,
        };
        assert_eq!(MemoryRegion::Cpu.read(&system, 0x2000), Some(0xA7));
    }

    #[test]
    fn memory_vram_decode_uses_column_major_pixels_and_palettes() {
        let mut system = System::new(zero_bios());
        system.bus_mut().vram[0] = 0b00_01_10_11;
        system.bus_mut().vram[0x2000] = 0b11_10_01_00;

        let lcd = vram_tile_image(&system, 0, 0, 1, 4, true);
        assert_eq!(lcd.size, [1, 4]);
        assert_eq!(lcd.pixels[0], egui::Color32::from_rgb(0xDF, 0xFF, 0x8F));
        assert_eq!(lcd.pixels[1], egui::Color32::from_rgb(0x8F, 0xCF, 0x8F));
        assert_eq!(lcd.pixels[2], egui::Color32::from_rgb(0x6F, 0x8F, 0x4F));
        assert_eq!(lcd.pixels[3], egui::Color32::BLACK);

        let gray = vram_tile_image(&system, 1, 0, 1, 4, false);
        assert_eq!(
            gray.pixels,
            [
                egui::Color32::from_gray(255),
                egui::Color32::from_gray(170),
                egui::Color32::from_gray(85),
                egui::Color32::BLACK
            ]
        );
    }

    #[test]
    fn memory_search_finds_and_narrows_values() {
        let mut system = System::new(zero_bios());
        system.bus_mut().ram[0x90] = 0x20;
        system.bus_mut().ram[0x91] = 0x12;
        system.bus_mut().ram[0x92] = 0x34;

        let mut candidates = find_memory_values(&system, MemoryRegion::Ram, 0x20, false);
        assert_eq!(candidates, [(0x90, 0x20)]);
        system.bus_mut().ram[0x90] = 0x25;
        narrow_memory_values(
            &system,
            MemoryRegion::Ram,
            false,
            MemorySearchFilter::Changed,
            &mut candidates,
        );
        assert_eq!(candidates, [(0x90, 0x25)]);
        system.bus_mut().ram[0x90] = 0x30;
        narrow_memory_values(
            &system,
            MemoryRegion::Ram,
            false,
            MemorySearchFilter::Increased,
            &mut candidates,
        );
        assert_eq!(candidates, [(0x90, 0x30)]);

        let words = find_memory_values(&system, MemoryRegion::Ram, 0x1234, true);
        assert_eq!(words, [(0x91, 0x1234)]);
    }

    #[test]
    fn memory_writes_exclude_rom_registers_and_unmapped_regions() {
        assert_eq!(memory_write_address(MemoryRegion::Cpu, 0x30), None);
        assert_eq!(memory_write_address(MemoryRegion::Cpu, 0x80), Some(0x80));
        assert_eq!(memory_write_address(MemoryRegion::Cpu, 0x2000), None);
        assert_eq!(
            memory_write_address(MemoryRegion::Cpu, 0xA000),
            Some(0xA000)
        );
        assert_eq!(memory_write_address(MemoryRegion::Vram, 0), Some(0xA000));
        assert_eq!(
            memory_write_address(MemoryRegion::ExtendedRam, 0x1FFF),
            Some(0xFFFF)
        );
        assert_eq!(memory_write_address(MemoryRegion::Cart1, 0), None);
        assert_eq!(
            memory_watch_address(MemoryRegion::Cpu, 0x2000),
            Some(0x2000)
        );
    }

    #[test]
    fn named_memory_watches_persist_per_game_and_install_on_the_bus() {
        let dir = test_directory("memory-watches");
        let path = dir.join("controls.txt");
        let mut app = test_app(path.clone());
        app.memory_watches.push(NamedMemoryWatch {
            address: 0xA123,
            name: "sprite byte".to_owned(),
        });
        app.save_memory_watches().unwrap();

        let mut restored = test_app(path);
        restored.load_memory_watches();
        assert_eq!(
            restored.memory_watches,
            [NamedMemoryWatch {
                address: 0xA123,
                name: "sprite byte".to_owned(),
            }]
        );
        assert_eq!(
            restored.system.as_ref().unwrap().bus().write_watches,
            [(0xA123, 0xA123)]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn memory_native_viewport_opens_refreshes_closes_and_reopens() {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let mut app = test_app(test_directory("memory-viewport").join("settings"));
        let close = Rc::new(Cell::new(false));
        let send_keys = Rc::new(Cell::new(false));
        let child_outputs = Rc::new(RefCell::new(Vec::new()));

        egui::Context::set_immediate_viewport_renderer({
            let close = Rc::clone(&close);
            let send_keys = Rc::clone(&send_keys);
            let child_outputs = Rc::clone(&child_outputs);
            move |ctx, mut viewport| {
                assert_eq!(viewport.ids.this, memory_viewport_id());
                assert_eq!(viewport.ids.parent, egui::ViewportId::ROOT);
                assert_eq!(viewport.builder.title.as_deref(), Some("Memory Visualizer"));
                let mut input = egui::RawInput {
                    viewport_id: viewport.ids.this,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(840.0, 560.0),
                    )),
                    ..Default::default()
                };
                let mut info = egui::ViewportInfo {
                    parent: Some(viewport.ids.parent),
                    ..Default::default()
                };
                if close.replace(false) {
                    info.events.push(egui::ViewportEvent::Close);
                }
                if send_keys.replace(false) {
                    input.events.push(key_event(egui::Key::F5, true));
                    input.events.push(key_event(egui::Key::Z, true));
                }
                input.viewports.insert(viewport.ids.this, info);
                let output = ctx.run(input, |ctx| (viewport.viewport_ui_cb)(ctx));
                child_outputs.borrow_mut().push(output);
            }
        });

        let output = ui_frame(&ctx, &mut app, vec![]);
        let output = click_menu_item(&ctx, &mut app, &output, "Tools", "Memory...");
        assert!(app.memory_open);
        assert!(visible_text_position(&output, "ADDRESS").is_none());
        assert!(visible_text_position(child_outputs.borrow().last().unwrap(), "ADDRESS").is_some());

        app.system.as_mut().unwrap().bus_mut().ram[0x30] = 0xA5;
        app.memory_start = 0x30;
        send_keys.set(true);
        let frame = app.system.as_ref().unwrap().frame();
        let cycles = app.system.as_ref().unwrap().cycles();
        ui_frame(&ctx, &mut app, vec![]);
        assert!(!app.running);
        assert_eq!(buttons(&app), 0);
        assert_eq!(app.system.as_ref().unwrap().frame(), frame);
        assert_eq!(app.system.as_ref().unwrap().cycles(), cycles);
        assert!(visible_text_position(child_outputs.borrow().last().unwrap(), "0030").is_some());
        assert!(visible_text_position(child_outputs.borrow().last().unwrap(), "A5").is_some());

        close.set(true);
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(!app.memory_open);
        let calls_after_close = child_outputs.borrow().len();
        ui_frame(&ctx, &mut app, vec![]);
        assert_eq!(child_outputs.borrow().len(), calls_after_close);

        click_menu_item(&ctx, &mut app, &output, "Tools", "Memory...");
        assert!(app.memory_open);
        assert!(child_outputs.borrow().len() > calls_after_close);
        assert_eq!(app.memory_start, 0x30);
    }

    #[test]
    fn memory_view_uses_embedded_fallback_when_native_viewports_are_unavailable() {
        let ctx = egui::Context::default();
        let mut app = test_app(test_directory("memory-embedded").join("settings"));
        app.memory_open = true;

        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(app.memory_open);
        assert!(visible_text_position(&output, "Memory Visualizer").is_some());
        assert!(visible_text_position(&output, "ADDRESS").is_some());
    }

    #[test]
    fn graphics_native_viewport_controls_trace_lifecycle_without_changing_machine_state() {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let mut app = test_app(test_directory("graphics-viewport").join("settings"));
        let before = app.system.as_ref().unwrap().save_state();
        let close = Rc::new(Cell::new(false));
        let send_keys = Rc::new(Cell::new(false));
        let child_outputs = Rc::new(RefCell::new(Vec::new()));
        egui::Context::set_immediate_viewport_renderer({
            let close = Rc::clone(&close);
            let send_keys = Rc::clone(&send_keys);
            let child_outputs = Rc::clone(&child_outputs);
            move |ctx, mut viewport| {
                assert_eq!(
                    viewport.ids.this,
                    egui::ViewportId::from_hash_of("graphics_viewer")
                );
                assert_eq!(viewport.builder.title.as_deref(), Some("Graphics Viewer"));
                let mut input = egui::RawInput {
                    viewport_id: viewport.ids.this,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1080.0, 760.0),
                    )),
                    ..Default::default()
                };
                let mut info = egui::ViewportInfo {
                    parent: Some(viewport.ids.parent),
                    ..Default::default()
                };
                if close.replace(false) {
                    info.events.push(egui::ViewportEvent::Close);
                }
                if send_keys.replace(false) {
                    input.events.push(key_event(egui::Key::F5, true));
                    input.events.push(key_event(egui::Key::Z, true));
                }
                input.viewports.insert(viewport.ids.this, info);
                let output = ctx.run(input, |ctx| (viewport.viewport_ui_cb)(ctx));
                child_outputs.borrow_mut().push(output);
            }
        });

        let output = ui_frame(&ctx, &mut app, vec![]);
        click_menu_item(&ctx, &mut app, &output, "Tools", "Graphics...");
        assert!(
            app.system
                .as_ref()
                .unwrap()
                .bus()
                .graphics_trace()
                .is_some()
        );
        assert_eq!(app.system.as_ref().unwrap().save_state(), before);
        assert!(
            visible_text_position(child_outputs.borrow().last().unwrap(), "VRAM pages").is_some()
        );
        send_keys.set(true);
        ui_frame(&ctx, &mut app, vec![]);
        assert!(!app.running);
        assert_eq!(buttons(&app), 0);
        assert_eq!(app.system.as_ref().unwrap().save_state(), before);

        close.set(true);
        ui_frame(&ctx, &mut app, vec![]);
        assert!(
            app.system
                .as_ref()
                .unwrap()
                .bus()
                .graphics_trace()
                .is_none()
        );
        let calls_after_close = child_outputs.borrow().len();
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert_eq!(child_outputs.borrow().len(), calls_after_close);
        click_menu_item(&ctx, &mut app, &output, "Tools", "Graphics...");
        assert!(
            app.system
                .as_ref()
                .unwrap()
                .bus()
                .graphics_trace()
                .is_some()
        );
        assert_eq!(app.system.as_ref().unwrap().save_state(), before);
    }

    #[test]
    fn colourize_window_opens_for_a_cartridge_and_view_menu_toggles_packs() {
        let ctx = egui::Context::default();
        let directory = test_directory("colourize");
        let mut app = test_app(directory.join("settings"));
        // Without a cartridge or open window nothing is tracked.
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(!app.system.as_ref().unwrap().colour_tracking());
        click_menu_item(&ctx, &mut app, &output, "View", "Colour packs");
        assert!(!app.settings.colour_packs);
        let saved = std::fs::read_to_string(app.settings_path.as_ref().unwrap()).unwrap();
        assert!(saved.contains("colour_packs=false"), "{saved}");

        app.system
            .as_mut()
            .unwrap()
            .insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
        let before = app.system.as_ref().unwrap().save_state();
        let output = ui_frame(&ctx, &mut app, vec![]);
        click_menu_item(&ctx, &mut app, &output, "Tools", "Colourize...");
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "Colourize this cartridge").is_some());
        assert!(app.system.as_ref().unwrap().colour_tracking());
        assert_eq!(app.system.as_ref().unwrap().save_state(), before);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn graphics_browser_click_opens_memory_and_arrow_keys_do_not_press_game_controls() {
        let ctx = egui::Context::default();
        let mut app = test_app(test_directory("graphics-browser").join("settings"));
        app.system.as_mut().unwrap().bus_mut().vram[801] = 0xA5;
        let before = app.system.as_ref().unwrap().save_state();

        let output = ui_frame(&ctx, &mut app, vec![]);
        click_menu_item(&ctx, &mut app, &output, "Tools", "Graphics...");
        let output = ui_frame(&ctx, &mut app, vec![]);
        click_text(&ctx, &mut app, &output, "Graphics browser");
        let output = ui_frame(&ctx, &mut app, vec![]);
        let texture_id = app.graphics.browser_texture_id().unwrap();
        let image_rect = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect
                            .brush
                            .as_ref()
                            .is_some_and(|brush| brush.fill_texture_id == texture_id) =>
                    {
                        Some((rect.rect, shape.clip_rect))
                    }
                    _ => None,
                })
                .expect("graphics browser image is visible")
        };
        let (image, _) = image_rect(&output);
        let initial_pos = egui::pos2(image.left() + 41.0, image.top() + 11.0);
        let output = ui_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(initial_pos)]);
        let (image, clip) = image_rect(&output);
        let pos = egui::pos2(image.left() + 41.0, image.top() + 11.0);
        assert!(clip.contains(pos));
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        ui_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(pos), pointer(true)],
        );
        assert_eq!(app.system.as_ref().unwrap().bus().input.stylus, None);
        ui_frame(&ctx, &mut app, vec![pointer(false)]);
        assert!(app.memory_open);
        assert_eq!(app.memory_region, MemoryRegion::Vram);
        assert_eq!(app.memory_start, 801);
        assert_eq!(app.memory_selected_offset, Some(801));
        assert_eq!(app.memory_edit_value, "A5");
        assert_eq!(app.system.as_ref().unwrap().save_state(), before);

        app.memory_open = false;
        ui_frame(&ctx, &mut app, vec![]);
        ui_frame(&ctx, &mut app, vec![key_event(egui::Key::ArrowRight, true)]);
        assert_eq!(app.graphics.browser_cursor(), ("0001", SCREEN_WIDTH));
        assert_eq!(buttons(&app), 0);
        ui_frame(&ctx, &mut app, vec![key_event(egui::Key::ArrowUp, true)]);
        assert_eq!(app.graphics.browser_cursor(), ("0001", SCREEN_WIDTH + 1));
        assert_eq!(buttons(&app), 0);
    }

    #[test]
    fn graphics_blit_log_freezes_outlines_and_opens_the_source() {
        let ctx = egui::Context::default();
        let mut app = test_app(test_directory("graphics-blits").join("settings"));
        let output = ui_frame(&ctx, &mut app, vec![]);
        click_menu_item(&ctx, &mut app, &output, "Tools", "Graphics...");
        let system = app.system.as_mut().unwrap();
        system.bus_mut().vram[0] = 0x1B;
        for (reg, value) in [
            (gc_core::regs::DMDX, 3),
            (gc_core::regs::DMDY, 0),
            (gc_core::regs::DMX2, 8),
            (gc_core::regs::DMVP, 2),
            (gc_core::regs::DMPL, 0xE4),
            (gc_core::regs::DMC, 0x81),
        ] {
            system.poke(reg, value);
        }
        system.bus_mut().handle_dma();

        let output = ui_frame(&ctx, &mut app, vec![]);
        click_text(&ctx, &mut app, &output, "DMA blit log");
        let output = ui_frame(&ctx, &mut app, vec![]);
        let output = click_text(&ctx, &mut app, &output, "#0  4×1  VRAM 00000 → VRAM 02002");
        click_text(&ctx, &mut app, &output, "Freeze frame");
        assert_eq!(app.graphics.frozen_vram_byte(0), Some(0x1B));
        let system = app.system.as_mut().unwrap();
        assert_eq!(system.run_frame(), StopReason::Done);
        system.bus_mut().vram[0] = 0xFF;
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "Frame 1 (frozen) · 1 DMA transfers").is_some());
        assert_eq!(app.graphics.frozen_vram_byte(0), Some(0x1B));

        let output = click_text(&ctx, &mut app, &output, "VRAM pages");
        fn yellow_outline(shape: &egui::Shape) -> bool {
            match shape {
                egui::Shape::Rect(rect) => rect.stroke.color == egui::Color32::YELLOW,
                egui::Shape::Vec(shapes) => shapes.iter().any(yellow_outline),
                _ => false,
            }
        }
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| yellow_outline(&shape.shape))
        );

        let output = click_text(&ctx, &mut app, &output, "DMA blit log");
        click_text(&ctx, &mut app, &output, "Open selected source");
        assert_eq!(app.graphics.browser_cursor(), ("0000", 4));
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "Row-major").is_some());
        click_text(&ctx, &mut app, &output, "Resume live");
        assert_eq!(app.graphics.frozen_vram_byte(0), None);
        let output = ui_frame(&ctx, &mut app, vec![]);
        click_text(&ctx, &mut app, &output, "Freeze frame");
        assert!(app.graphics.frozen_vram_byte(0).is_some());
        app.system.as_mut().unwrap().reset();
        ui_frame(&ctx, &mut app, vec![]);
        assert_eq!(app.graphics.frozen_vram_byte(0), None);
    }

    #[test]
    fn heatmap_hover_and_click_open_the_correct_hex_byte() {
        let ctx = egui::Context::default();
        let mut app = test_app(test_directory("memory-heatmap").join("settings"));
        app.memory_open = true;
        app.memory_region = MemoryRegion::Ram;
        app.memory_tab = MemoryTab::HeatMap;
        app.system.as_mut().unwrap().bus_mut().ram[0xC5] = 0x5A;
        let cycles = app.system.as_ref().unwrap().cycles();

        let output = ui_frame(&ctx, &mut app, vec![]);
        let texture_id = app.memory_graph_texture.as_ref().unwrap().id();
        let image = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect
                        .brush
                        .as_ref()
                        .is_some_and(|brush| brush.fill_texture_id == texture_id) =>
                {
                    Some((rect.rect, shape.clip_rect))
                }
                _ => None,
            })
            .expect("heat map image is visible");
        let pos = egui::pos2(
            image.0.left() + image.0.width() * 5.5 / 64.0,
            image.0.top() + image.0.height() * 3.5 / 16.0,
        );
        assert!(image.1.contains(pos));
        let output = ui_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)]);
        assert!(
            visible_text_position(&output, "00C5  =  5A    ·  click to inspect in Hex").is_some()
        );

        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        ui_frame(&ctx, &mut app, vec![pointer(true)]);
        ui_frame(&ctx, &mut app, vec![pointer(false)]);
        assert_eq!(app.memory_tab, MemoryTab::Hex);
        assert_eq!(app.memory_start, 0xC5);
        assert_eq!(app.memory_selected_offset, Some(0xC5));
        assert_eq!(app.memory_edit_value, "5A");
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "Selected 00C5").is_some());
        assert_eq!(app.system.as_ref().unwrap().cycles(), cycles);
    }

    #[test]
    fn heatmap_paging_and_value_mode_follow_the_selected_region() {
        let ctx = egui::Context::default();
        let mut app = test_app(test_directory("memory-heatmap-pages").join("settings"));
        app.memory_open = true;
        app.memory_region = MemoryRegion::Vram;
        app.memory_tab = MemoryTab::HeatMap;
        app.system.as_mut().unwrap().bus_mut().vram[0x1000] = 0xA5;

        let output = ui_frame(&ctx, &mut app, vec![]);
        let output = click_text(&ctx, &mut app, &output, "Next page");
        assert_eq!(app.memory_start, 0x1000);
        assert_eq!(app.memory_address, "B000");
        assert_eq!(app.memory_heatmap.value(0), Some(0xA5));
        let output = click_text(&ctx, &mut app, &output, "Byte values");
        assert!(app.memory_heatmap_mode == memory_heatmap::HeatMapMode::Values);
        assert_eq!(
            app.memory_heatmap
                .image(memory_heatmap::HeatMapMode::Values)
                .pixels[0],
            egui::Color32::from_gray(0xA5)
        );
        click_text(&ctx, &mut app, &output, "Previous page");
        assert_eq!(app.memory_start, 0);
        assert_eq!(app.memory_address, "A000");
        assert_eq!(app.memory_heatmap.active_count(), 0);
    }

    #[test]
    fn stylus_is_released_when_main_window_loses_focus() {
        let ctx = egui::Context::default();
        let mut app = test_app(test_directory("stylus-focus").join("settings"));
        app.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(200.0, 160.0),
        ));
        let pos = egui::pos2(50.0, 50.0);
        let input = egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.update_stylus(ctx));
        assert!(app.system.as_ref().unwrap().bus().input.stylus.is_some());

        let input = egui::RawInput {
            focused: false,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.update_stylus(ctx));
        assert_eq!(app.system.as_ref().unwrap().bus().input.stylus, None);
    }

    #[test]
    fn touch_grid_uses_transparent_dark_gray() {
        let mut app = test_app(test_directory("touch-grid-colors").join("controls.txt"));
        app.system.as_mut().unwrap().bus_mut().input.stylus = Some((1, 1));
        let ctx = egui::Context::default();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            app.paint_touch_grid(
                &painter,
                egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 160.0)),
                Some((0, 0)),
            );
        });

        let mut fills = Vec::new();
        let mut lines = 0;
        for shape in output.shapes {
            match shape.shape {
                egui::Shape::Rect(rect) => fills.push(rect.fill),
                egui::Shape::LineSegment { stroke, .. } => {
                    assert_eq!(
                        stroke.color,
                        egui::Color32::from_rgba_unmultiplied(48, 48, 48, 150)
                    );
                    lines += 1;
                }
                _ => {}
            }
        }
        assert_eq!(
            fills,
            [
                egui::Color32::from_rgba_unmultiplied(48, 48, 48, 36),
                egui::Color32::from_rgba_unmultiplied(48, 48, 48, 96),
            ]
        );
        assert_eq!(lines, GRID_COLUMNS + GRID_ROWS + 2);
    }

    #[test]
    fn high_refresh_patch_overrides_speed_without_persisting_it() {
        let directory = test_directory("high-refresh-speed");
        let path = directory.join("controls.txt");
        let mut app = test_app(path.clone());
        let patch = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let mut cart = Cart::from_bytes(&vec![0; patch.cart_size]).unwrap();
        cart.original_crc = patch.cart_crc;
        app.system.as_mut().unwrap().insert_cart(0, cart);
        app.set_overclock(250);

        app.set_patch(patch, true);
        assert_eq!(app.effective_overclock(), 800);
        assert_eq!(app.settings.overclock, 250);
        let saved = DesktopSettings::load(&path.with_file_name(settings::FILE_NAME)).unwrap();
        assert_eq!(saved.overclock, 250);
        assert!(saved.patch_enabled(patch));

        let ctx = egui::Context::default();
        let size = Vec2::new(800.0, 400.0);
        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        assert!(visible_text_position(&output, "System (8×)").is_some());
        click_text_at_size(&ctx, &mut app, &output, "System (8×)", size);
        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "Speed (8×)", size);
        assert!(
            visible_text_position(
                &output,
                "High-refresh patch: CPU speed temporarily set to 8×."
            )
            .is_some()
        );
        assert!(visible_text_position(&output, "Disable the patch to restore 2.5×.").is_some());

        app.install_bios(zero_bios(), None, "BIOS reloaded");
        assert_eq!(app.effective_overclock(), 800);
        app.set_patch(patch, false);
        assert_eq!(app.effective_overclock(), 250);
        app.set_patch(patch, true);
        app.eject_cart(0);
        assert_eq!(app.effective_overclock(), 250);

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn overclock_setting_applies_and_persists_across_bios_loads() {
        let directory = test_directory("overclock");
        let path = directory.join("controls.txt");
        let mut app = test_app(path.clone());
        assert_eq!(app.system.as_ref().unwrap().overclock(), OVERCLOCK_STOCK);

        app.set_overclock(250);
        assert_eq!(app.system.as_ref().unwrap().overclock(), 250);
        assert_eq!(app.status, "CPU speed 2.5×");
        let settings_path = path.with_file_name(settings::FILE_NAME);
        assert_eq!(
            DesktopSettings::load(&settings_path).unwrap().overclock,
            250
        );

        app.install_bios(zero_bios(), None, "BIOS reloaded");
        assert_eq!(app.system.as_ref().unwrap().overclock(), 250);
        let reopened = test_app(path.clone());
        assert_eq!(reopened.system.as_ref().unwrap().overclock(), 250);

        app.set_overclock(800);
        assert_eq!(app.system.as_ref().unwrap().overclock(), 800);
        assert_eq!(app.status, "CPU speed 8×");
        assert_eq!(
            DesktopSettings::load(&settings_path).unwrap().overclock,
            800
        );
        app.install_bios(zero_bios(), None, "BIOS reloaded at 8×");
        assert_eq!(app.system.as_ref().unwrap().overclock(), 800);
        let reopened = test_app(path.clone());
        assert_eq!(reopened.system.as_ref().unwrap().overclock(), 800);

        app.set_overclock(9999);
        assert_eq!(app.settings.overclock, OVERCLOCK_MAX);
        app.set_overclock(OVERCLOCK_STOCK);
        assert_eq!(app.system.as_ref().unwrap().overclock(), OVERCLOCK_STOCK);
        assert_eq!(
            DesktopSettings::load(&settings_path).unwrap().overclock,
            OVERCLOCK_STOCK
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn dma_timing_defaults_on_and_persists_across_bios_loads() {
        let directory = test_directory("dma-timing");
        let path = directory.join("controls.txt");
        let mut app = test_app(path.clone());
        assert!(app.system.as_ref().unwrap().dma_timing());

        app.set_dma_timing(false);
        assert!(!app.system.as_ref().unwrap().dma_timing());
        assert_eq!(app.status, "DMA timing off");
        let settings_path = path.with_file_name(settings::FILE_NAME);
        assert!(!DesktopSettings::load(&settings_path).unwrap().dma_timing);
        app.install_bios(zero_bios(), None, "BIOS reloaded");
        assert!(!app.system.as_ref().unwrap().dma_timing());
        let reopened = test_app(path.clone());
        assert!(!reopened.system.as_ref().unwrap().dma_timing());

        app.set_dma_timing(true);
        assert!(app.system.as_ref().unwrap().dma_timing());
        assert!(DesktopSettings::load(&settings_path).unwrap().dma_timing);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn auto_power_off_setting_applies_and_persists_across_bios_loads() {
        let directory = test_directory("auto-power-off");
        let path = directory.join("controls.txt");
        let mut app = test_app(path.clone());
        assert!(!app.system.as_ref().unwrap().auto_power_off_disabled());

        app.set_auto_power_off_disabled(true);
        assert!(app.system.as_ref().unwrap().auto_power_off_disabled());
        assert_eq!(app.status, "BIOS auto power-off disabled");
        let settings_path = path.with_file_name(settings::FILE_NAME);
        assert!(
            DesktopSettings::load(&settings_path)
                .unwrap()
                .disable_auto_power_off
        );

        app.install_bios(zero_bios(), None, "BIOS reloaded");
        assert!(app.system.as_ref().unwrap().auto_power_off_disabled());
        let reopened = test_app(path.clone());
        assert!(reopened.system.as_ref().unwrap().auto_power_off_disabled());

        app.set_auto_power_off_disabled(false);
        assert!(!app.system.as_ref().unwrap().auto_power_off_disabled());
        assert!(
            !DesktopSettings::load(&settings_path)
                .unwrap()
                .disable_auto_power_off
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn overclock_labels_are_compact() {
        assert_eq!(overclock_label(100), "1×");
        assert_eq!(overclock_label(150), "1.5×");
        assert_eq!(overclock_label(175), "1.75×");
        assert_eq!(overclock_label(400), "4×");
        assert_eq!(overclock_label(800), "8×");
    }

    #[test]
    fn auto_power_off_option_is_available_in_the_system_menu() {
        let directory = test_directory("auto-power-off-menu");
        let path = directory.join("controls.txt");
        let mut app = test_app(path.clone());
        let ctx = egui::Context::default();

        let output = ui_frame(&ctx, &mut app, vec![]);
        click_text(&ctx, &mut app, &output, "System");
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "Disable BIOS auto power-off").is_some());
        click_text(&ctx, &mut app, &output, "Disable BIOS auto power-off");

        assert!(app.settings.disable_auto_power_off);
        assert!(app.system.as_ref().unwrap().auto_power_off_disabled());
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(
            visible_text_position(
                &output,
                "This setting requires the known internal and external BIOS ROMs."
            )
            .is_some()
        );
        assert!(
            DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
                .unwrap()
                .disable_auto_power_off
        );

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn touch_grid_shortcut_persists_without_changing_emulation() {
        let directory = test_directory("touch-grid");
        let path = directory.join("controls.txt");
        let mut app = test_app(path.clone());
        let framebuffer = app.system.as_ref().unwrap().framebuffer().to_vec();
        let ctx = egui::Context::default();

        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F3, true)]);
        assert!(app.settings.show_touch_grid);
        assert_eq!(
            app.system.as_ref().unwrap().framebuffer().as_ref(),
            framebuffer.as_slice()
        );
        assert!(
            DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
                .unwrap()
                .show_touch_grid
        );

        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F3, false)]);
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F3, true)]);
        assert!(!app.settings.show_touch_grid);
        assert!(
            !DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
                .unwrap()
                .show_touch_grid
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn touch_grid_can_be_toggled_from_view_menu() {
        let directory = test_directory("touch-grid-menu");
        let path = directory.join("controls.txt");
        let mut app = test_app(path.clone());
        let ctx = egui::Context::default();

        let output = ui_frame(&ctx, &mut app, vec![]);
        let _ = click_text(&ctx, &mut app, &output, "View");
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "Show touch grid (F3)").is_some());
        click_text(&ctx, &mut app, &output, "Show touch grid (F3)");

        assert!(app.settings.show_touch_grid);
        assert!(
            DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
                .unwrap()
                .show_touch_grid
        );
        fs::remove_dir_all(directory).unwrap();
    }

    /// Writes a 32 KiB cartridge with header title `title`; returns its path and CRC32.
    fn write_cart(dir: &Path, file: &str, title: &[u8; 9], fill: u8) -> (PathBuf, u32) {
        let mut rom = vec![fill; 0x8000];
        rom[5..14].copy_from_slice(gc_core::cart::HEADER_MAGIC);
        rom[0x11..0x1A].copy_from_slice(title);
        fs::create_dir_all(dir).unwrap();
        let path = dir.join(file);
        fs::write(&path, &rom).unwrap();
        (path, Cart::from_bytes(&rom).unwrap().file_crc)
    }

    /// A new session whose BIOS becomes available, as at startup.
    fn launch(dir: &Path, command_line_cart: Option<PathBuf>) -> DesktopApp {
        let mut app = DesktopApp::with_settings(None, String::new(), Ok(dir.join("controls.txt")));
        assert!(app.startup_pending);
        app.command_line_cart = command_line_cart;
        app.install_bios(zero_bios(), None, "Test BIOS");
        assert!(!app.startup_pending);
        app
    }

    fn slot_crc(app: &DesktopApp, slot: usize) -> Option<u32> {
        app.system.as_ref().unwrap().bus().carts[slot]
            .as_ref()
            .map(|cart| cart.file_crc)
    }

    fn prompt_message(app: &DesktopApp) -> Option<&str> {
        app.cart_prompt
            .as_ref()
            .expect("the cartridge prompt should be open")
            .message
            .as_deref()
    }

    fn visible_text_positions(output: &egui::FullOutput, text: &str) -> Vec<egui::Pos2> {
        let mut positions: Vec<egui::Pos2> = output
            .shapes
            .iter()
            .filter_map(|shape| {
                let position = text_rect(&shape.shape, text)?.center();
                shape.clip_rect.contains(position).then_some(position)
            })
            .collect();
        positions.sort_by(|a, b| a.y.total_cmp(&b.y));
        positions
    }

    fn click_at(ctx: &egui::Context, app: &mut DesktopApp, pos: egui::Pos2) -> egui::FullOutput {
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = ui_frame(
            ctx,
            app,
            vec![egui::Event::PointerMoved(pos), pointer(true)],
        );
        ui_frame(ctx, app, vec![pointer(false)])
    }

    fn drop_file(ctx: &egui::Context, app: &mut DesktopApp, path: PathBuf) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(1100.0, 720.0),
            )),
            dropped_files: vec![egui::DroppedFile {
                path: Some(path),
                ..Default::default()
            }],
            ..Default::default()
        };
        ctx.run(input, |ctx| app.update_ui(ctx))
    }

    #[test]
    fn startup_prompt_remembers_and_auto_loads_the_cartridge() {
        let directory = test_directory("startup");
        let roms = directory.join("roms");
        let (game, crc) = write_cart(&roms, "game one.tgc", b"GAME ONE ", 0x11);
        let settings_file = directory.join(settings::FILE_NAME);

        // First launch: nothing is remembered, so the BIOS waits for a choice.
        let mut app = launch(&directory, None);
        assert_eq!(prompt_message(&app), None);
        assert!(!app.running);
        let ctx = egui::Context::default();
        let output = ui_frame(&ctx, &mut app, vec![]);
        for text in ["Choose cartridge…", "Start without cartridge", "Cancel"] {
            assert!(
                visible_text_position(&output, text).is_some(),
                "{text:?} should be offered"
            );
        }
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
        assert!(
            !app.running,
            "shortcuts must not start the BIOS behind the prompt"
        );

        // Dropping a cartridge answers the prompt and remembers it.
        let _ = drop_file(&ctx, &mut app, game.clone());
        assert!(app.cart_prompt.is_none(), "{}", app.status);
        assert!(app.running);
        assert_eq!(slot_crc(&app, 0), Some(crc));
        let remembered = RememberedCart::new(&game, crc);
        assert_eq!(app.settings.cart.as_ref(), Some(&remembered));
        assert_eq!(app.settings.recent, std::slice::from_ref(&remembered));
        assert_eq!(
            DesktopSettings::load(&settings_file).unwrap().cart,
            Some(remembered.clone())
        );

        // Ejecting does not forget the startup cartridge.
        app.eject_cart(0);
        assert_eq!(slot_crc(&app, 0), None);
        assert_eq!(app.settings.cart.as_ref(), Some(&remembered));

        // Later launches insert it automatically.
        let app = launch(&directory, None);
        assert!(app.cart_prompt.is_none(), "{}", app.status);
        assert!(app.running);
        assert_eq!(slot_crc(&app, 0), Some(crc));
        assert!(app.status.contains("GAME ONE"), "{}", app.status);
        assert_eq!(
            app.slot_files[0].as_ref().map(|(_, path)| path.clone()),
            Some(remembered.path.clone())
        );

        // A command-line cartridge skips the auto-load and is not remembered.
        let (other, other_crc) = write_cart(&roms, "other.tgc", b"OTHER    ", 0x33);
        let app = launch(&directory, Some(other.clone()));
        assert!(app.cart_prompt.is_none(), "{}", app.status);
        assert_eq!(slot_crc(&app, 0), Some(other_crc));
        assert_eq!(app.settings.cart.as_ref(), Some(&remembered));

        // A changed file falls back to the prompt, which lists it as recent.
        let (_, changed_crc) = write_cart(&roms, "game one.tgc", b"GAME ONE ", 0x22);
        let mut app = launch(&directory, None);
        assert!(
            prompt_message(&app).is_some_and(|message| message.contains("has changed")),
            "{:?}",
            prompt_message(&app)
        );
        assert!(!app.running);
        assert_eq!(slot_crc(&app, 0), None);
        let ctx = egui::Context::default();
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, prompt_message(&app).unwrap()).is_some());
        let _ = click_text(&ctx, &mut app, &output, "game one.tgc");
        assert!(app.cart_prompt.is_none(), "{}", app.status);
        assert_eq!(slot_crc(&app, 0), Some(changed_crc));
        assert_eq!(
            app.settings.cart.as_ref().map(|cart| cart.crc),
            Some(changed_crc)
        );

        // A missing file also falls back; "Start without cartridge" forgets it.
        fs::remove_file(&game).unwrap();
        let mut app = launch(&directory, None);
        assert!(
            prompt_message(&app).is_some_and(|message| message.contains("was not found")),
            "{:?}",
            prompt_message(&app)
        );
        let ctx = egui::Context::default();
        let output = ui_frame(&ctx, &mut app, vec![]);
        let _ = click_text(&ctx, &mut app, &output, "Start without cartridge");
        assert!(app.cart_prompt.is_none());
        assert!(app.running);
        assert_eq!(slot_crc(&app, 0), None);
        assert_eq!(app.settings.cart, None);
        let saved = DesktopSettings::load(&settings_file).unwrap();
        assert_eq!(saved.cart, None);
        assert_eq!(saved.recent.len(), 1, "the recent list is kept");

        // Nothing is remembered now, so the next launch asks again; Cancel boots
        // the BIOS without changing the settings.
        let mut app = launch(&directory, None);
        assert_eq!(prompt_message(&app), None);
        let ctx = egui::Context::default();
        let output = ui_frame(&ctx, &mut app, vec![]);
        let _ = click_text(&ctx, &mut app, &output, "Cancel");
        assert!(app.cart_prompt.is_none());
        assert!(app.running);
        assert_eq!(DesktopSettings::load(&settings_file).unwrap(), saved);

        // With auto-load off, a remembered cartridge is offered but not inserted.
        app.insert_cart_file(0, &other).unwrap();
        app.settings.auto_load = false;
        app.save_settings();
        let app = launch(&directory, None);
        assert_eq!(prompt_message(&app), None);
        assert_eq!(slot_crc(&app, 0), None);
        assert_eq!(app.settings.recent[0].crc, other_crc);

        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn startup_remembers_both_cartridge_slots() {
        let directory = test_directory("startup-both-slots");
        let (alpha, alpha_crc) = write_cart(&directory, "alpha.tgc", b"ALPHA    ", 0x11);
        let (beta, beta_crc) = write_cart(&directory, "beta.tgc", b"BETA     ", 0x22);
        let (other, other_crc) = write_cart(&directory, "other.tgc", b"OTHER    ", 0x33);
        let settings_file = directory.join(settings::FILE_NAME);
        let mut app = launch(&directory, None);
        app.choose_startup_cart(&alpha);
        app.insert_cart_file(1, &beta).unwrap();
        let saved = DesktopSettings::load(&settings_file).unwrap();
        assert_eq!(saved.cart, Some(RememberedCart::new(&alpha, alpha_crc)));
        assert_eq!(saved.cart2, Some(RememberedCart::new(&beta, beta_crc)));
        assert_eq!(saved.recent[0].crc, beta_crc);

        app.eject_cart(1);
        assert_eq!(slot_crc(&app, 1), None);
        assert_eq!(DesktopSettings::load(&settings_file).unwrap(), saved);
        let mut app = launch(&directory, None);
        assert!(app.cart_prompt.is_none(), "{}", app.status);
        assert!(app.running);
        assert_eq!(slot_crc(&app, 0), Some(alpha_crc));
        assert_eq!(slot_crc(&app, 1), Some(beta_crc));
        assert_eq!(app.slot_files[1], Some((beta_crc, absolute(&beta))));
        app.running = false;
        let ctx = egui::Context::default();
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "alpha.tgc").is_some());
        assert!(visible_text_position(&output, "beta.tgc").is_some());

        let app = launch(&directory, Some(other.clone()));
        assert_eq!(slot_crc(&app, 0), Some(other_crc));
        assert_eq!(slot_crc(&app, 1), Some(beta_crc));
        assert_eq!(DesktopSettings::load(&settings_file).unwrap(), saved);

        let mut disabled = saved.clone();
        disabled.auto_load = false;
        disabled.save(&settings_file).unwrap();
        let mut app = launch(&directory, None);
        assert_eq!(prompt_message(&app), None);
        assert_eq!(slot_crc(&app, 0), None);
        assert_eq!(slot_crc(&app, 1), None);
        app.resolve_cart_prompt(PromptChoice::Cancel);
        assert_eq!(DesktopSettings::load(&settings_file).unwrap(), disabled);
        let app = launch(&directory, Some(other));
        assert_eq!(slot_crc(&app, 0), Some(other_crc));
        assert_eq!(slot_crc(&app, 1), None);

        // A slot 2 cartridge can be remembered without a slot 1 cartridge.
        let mut second_only = saved.clone();
        second_only.cart = None;
        second_only.save(&settings_file).unwrap();
        let mut app = launch(&directory, None);
        assert!(app.cart_prompt.is_none(), "{}", app.status);
        assert!(app.running);
        assert_eq!(slot_crc(&app, 0), None);
        assert_eq!(slot_crc(&app, 1), Some(beta_crc));
        app.settings.auto_launch = true;
        app.boot();
        assert!(
            app.auto_launch.is_none(),
            "auto-launch still requires slot 1"
        );

        saved.save(&settings_file).unwrap();
        write_cart(&directory, "beta.tgc", b"BETA     ", 0x44);
        let mut app = launch(&directory, None);
        assert!(prompt_message(&app).unwrap().contains("has changed"));
        assert!(!app.running);
        assert_eq!(slot_crc(&app, 0), None);
        assert_eq!(slot_crc(&app, 1), None);
        app.resolve_cart_prompt(PromptChoice::Cancel);
        assert!(app.running);
        assert_eq!(DesktopSettings::load(&settings_file).unwrap(), saved);

        fs::write(&beta, [0u8; 10]).unwrap();
        let app = launch(&directory, None);
        assert!(
            prompt_message(&app)
                .unwrap()
                .contains("not a valid cartridge")
        );
        fs::remove_file(&beta).unwrap();
        let mut app = launch(&directory, None);
        assert!(prompt_message(&app).unwrap().contains("was not found"));
        app.resolve_cart_prompt(PromptChoice::WithoutCart);
        let forgotten = DesktopSettings::load(&settings_file).unwrap();
        assert_eq!(forgotten.cart, None);
        assert_eq!(forgotten.cart2, None);
        assert_eq!(forgotten.recent, saved.recent);
        assert!(app.running);
        assert_eq!(slot_crc(&app, 0), None);
        assert_eq!(slot_crc(&app, 1), None);

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn remembered_bios_paths_are_saved_and_reloaded() {
        let directory = test_directory("bios");
        fs::create_dir_all(&directory).unwrap();
        let internal = directory.join("internal.bin");
        let external = directory.join("external.bin");
        fs::write(&internal, [0u8; INTERNAL_SIZE]).unwrap();
        fs::write(&external, [0u8; KERNEL_SIZE]).unwrap();
        let mut app = launch(&directory, None);
        app.install_bios(
            zero_bios(),
            Some((internal.clone(), external.clone())),
            "BIOS loaded",
        );
        let mut app =
            DesktopApp::with_settings(None, String::new(), Ok(directory.join("controls.txt")));
        assert_eq!(app.settings.bios, Some((internal, external)));
        if std::env::var_os("GC_ROM_DIR").is_none() {
            app.load_startup_bios();
            assert!(app.system.is_some(), "{}", app.status);
            assert!(
                app.cart_prompt.is_some(),
                "the startup prompt follows the BIOS"
            );
        }
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn cartridge_panel_tracks_both_slots_and_state_loads() {
        let directory = test_directory("panel");
        let mut app = test_app(directory.join("controls.txt"));
        let ctx = egui::Context::default();
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert_eq!(visible_text_positions(&output, "Empty").len(), 2);
        assert!(visible_text_position(&output, "BIOS launches this slot").is_some());

        // Launch is disabled while slot 1 is empty.
        let _ = click_text(&ctx, &mut app, &output, "Launch cart");
        assert!(!app.cartridge_tap.active());

        let (alpha, alpha_crc) = write_cart(&directory, "alpha.tgc", b"ALPHA    ", 0x11);
        let (beta, beta_crc) = write_cart(&directory, "beta.tgc", b"BETA     ", 0x22);
        app.insert_cart_file(1, &beta).unwrap();
        app.running = false;
        let output = ui_frame(&ctx, &mut app, vec![]);
        let beta_crc_text = format!("CRC32 {beta_crc:08X}");
        for text in ["BETA", "beta.tgc", "32 KiB", beta_crc_text.as_str()] {
            assert!(
                visible_text_position(&output, text).is_some(),
                "{text:?} should be shown for slot 2"
            );
        }
        assert_eq!(visible_text_positions(&output, "Empty").len(), 1);
        assert_eq!(
            app.settings.cart, None,
            "slot 2 must not replace slot 1's startup cartridge"
        );
        assert_eq!(
            app.settings.cart2.as_ref().map(|cart| cart.crc),
            Some(beta_crc)
        );
        assert_eq!(app.settings.recent[0].crc, beta_crc);

        app.insert_cart_file(0, &alpha).unwrap();
        app.running = false;
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "ALPHA").is_some());
        assert!(visible_text_position(&output, "alpha.tgc").is_some());
        assert!(visible_text_positions(&output, "Empty").is_empty());
        assert_eq!(
            app.settings.cart.as_ref().map(|cart| cart.crc),
            Some(alpha_crc)
        );

        // Save with both slots filled, then eject slot 2 with its own button.
        let state = directory.join("both.gcs");
        app.save_state_to(&state, "test state");
        let ejects = visible_text_positions(&output, "Eject");
        assert_eq!(ejects.len(), 2);
        let _ = click_at(&ctx, &mut app, ejects[1]);
        assert_eq!(slot_crc(&app, 0), Some(alpha_crc));
        assert_eq!(slot_crc(&app, 1), None);
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert_eq!(visible_text_positions(&output, "Empty").len(), 1);
        assert!(visible_text_position(&output, "BETA").is_none());

        // The state's layout no longer matches: it is rejected with a warning.
        app.load_state_from(&state, "test state");
        assert!(app.status.contains("Could not load"), "{}", app.status);
        let warning = app.slot_warning.clone().expect("a layout warning");
        assert!(
            warning.contains(&format!("slot 2 needs CRC32 {beta_crc:08X} but has Empty")),
            "{warning}"
        );
        let _ = ui_frame(&ctx, &mut app, vec![]);
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, &warning).is_some());

        // Reinserting the cartridge makes the state load and clears the warning.
        app.insert_cart_file(1, &beta).unwrap();
        app.running = false;
        app.load_state_from(&state, "test state");
        assert!(app.status.starts_with("Loaded"), "{}", app.status);
        assert_eq!(app.slot_warning, None);
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "ALPHA").is_some());
        assert!(visible_text_position(&output, "BETA").is_some());

        // Reloading the BIOS keeps both cartridges and their files.
        app.install_bios(zero_bios(), None, "BIOS reloaded");
        app.running = false;
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "alpha.tgc").is_some());
        assert!(visible_text_position(&output, "beta.tgc").is_some());

        // Ejecting slot 1 keeps the startup cartridge.
        let ejects = visible_text_positions(&output, "Eject");
        let _ = click_at(&ctx, &mut app, ejects[0]);
        assert_eq!(slot_crc(&app, 0), None);
        assert_eq!(slot_crc(&app, 1), Some(beta_crc));
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert_eq!(visible_text_positions(&output, "Empty").len(), 1);
        assert_eq!(
            app.settings.cart.as_ref().map(|cart| cart.crc),
            Some(alpha_crc)
        );

        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn auto_launch_taps_after_the_menu_and_retries_until_cartridge_code_runs() {
        let mut system = System::new(zero_bios());
        system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
        let mut tap = CartridgeTap::default();
        let mut input = InputState::default();
        let mut auto = AutoLaunch::new();

        system.test_set_frame(AUTO_LAUNCH_FRAME - 1);
        assert_eq!(auto.frame_completed(&system, &mut tap), None);
        assert!(!tap.active());
        system.test_set_frame(AUTO_LAUNCH_FRAME);
        assert_eq!(
            auto.frame_completed(&system, &mut tap),
            Some(AutoLaunchEvent::Attempt(1))
        );
        assert!(tap.active());
        for _ in 0..CARTRIDGE_TAP_FRAMES {
            system.test_set_frame(system.frame() + 1);
            assert_eq!(auto.frame_completed(&system, &mut tap), None);
            tap.frame_completed(&mut input);
        }
        // Still in the BIOS: wait, then tap again.
        assert_eq!(auto.frame_completed(&system, &mut tap), None);
        system.test_set_frame(
            AUTO_LAUNCH_FRAME + u64::from(CARTRIDGE_TAP_FRAMES) + AUTO_LAUNCH_RETRY_FRAMES,
        );
        assert_eq!(
            auto.frame_completed(&system, &mut tap),
            Some(AutoLaunchEvent::Attempt(2))
        );

        system.cpu_mut().pc = 0x4020;
        system.bus_mut().banks[1] = gc_core::memory::Bank {
            source: BankSource::Cart(0),
            offset: 0,
        };
        assert_eq!(
            auto.frame_completed(&system, &mut tap),
            Some(AutoLaunchEvent::Launched)
        );

        let mut system = System::new(zero_bios());
        let mut tap = CartridgeTap::default();
        let mut auto = AutoLaunch::new();
        for attempt in 1..=AUTO_LAUNCH_ATTEMPTS {
            system.test_set_frame(auto.next_attempt_frame);
            assert_eq!(
                auto.frame_completed(&system, &mut tap),
                Some(AutoLaunchEvent::Attempt(attempt))
            );
            tap.cancel(&mut input);
        }
        system.test_set_frame(auto.next_attempt_frame);
        assert_eq!(
            auto.frame_completed(&system, &mut tap),
            Some(AutoLaunchEvent::GaveUp)
        );
    }

    #[test]
    fn auto_launch_setting_arms_on_slot_1_boot_and_reset_cancels_it() {
        let directory = test_directory("auto-launch");
        let (game, _) = write_cart(&directory, "game.tgc", b"GAME     ", 0x11);
        let mut app = test_app(directory.join("controls.txt"));
        app.insert_cart_file(0, &game).unwrap();
        assert!(app.auto_launch.is_none());

        app.settings.auto_launch = true;
        app.insert_cart_file(0, &game).unwrap();
        assert!(app.auto_launch.is_some());
        assert!(
            app.status.contains("launched from the BIOS menu"),
            "{}",
            app.status
        );
        app.running = false;
        let ctx = egui::Context::default();
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F2, true)]);
        assert!(app.auto_launch.is_none());

        app.eject_cart(0);
        assert!(
            app.auto_launch.is_none(),
            "an empty slot 1 cannot be launched"
        );
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn command_line_accepts_one_cartridge() {
        let args = |list: &[&str]| parse_args(list.iter().map(OsString::from));
        assert_eq!(args(&[]), Ok(None));
        assert_eq!(args(&["game.tgc"]), Ok(Some(PathBuf::from("game.tgc"))));
        assert_eq!(
            args(&["--cart", "game.tgc"]),
            Ok(Some(PathBuf::from("game.tgc")))
        );
        assert_eq!(args(&["--help"]), Err(USAGE.to_owned()));
        assert!(args(&["--cart"]).unwrap_err().contains("needs a file"));
        assert!(args(&["--fast"]).unwrap_err().contains("unknown option"));
        assert!(args(&["a.tgc", "b.tgc"]).unwrap_err().contains("only one"));
    }

    #[test]
    fn toolbar_controls_do_not_overlap_the_fps_monitor() {
        let directory = test_directory("toolbar");
        let mut app = test_app(directory.join("controls.txt"));
        let ctx = egui::Context::default();
        let output = ui_frame(&ctx, &mut app, vec![]);
        let fps_text = format!("Emu {:5.1} FPS ({:3.0}%)  UI {:5.1} FPS", 0.0, 0.0, 0.0);
        let find_rect = |text| {
            output
                .shapes
                .iter()
                .find_map(|shape| text_rect(&shape.shape, text))
                .unwrap_or_else(|| panic!("could not find UI text {text:?}"))
        };
        let states = find_rect("States (slot 1)");
        let fps = find_rect(&fps_text);
        assert!(
            !states.expand(2.0).intersects(fps),
            "toolbar overlaps FPS monitor: {states:?} and {fps:?}"
        );
        assert!(
            fps.right() <= 1100.0,
            "FPS monitor is outside the window: {fps:?}"
        );
    }

    #[test]
    fn toolbar_wraps_without_hiding_controls_on_a_small_display() {
        let directory = test_directory("small-toolbar");
        let mut app = test_app(directory.join("controls.txt"));
        app.settings.overclock = OVERCLOCK_MAX;
        app.audio_error = Some("Test audio failure".to_owned());
        let ctx = egui::Context::default();
        let output = ui_frame_at_size(&ctx, &mut app, vec![], Vec2::new(800.0, 400.0));
        let fps_text = format!("Emu {:5.1} FPS ({:3.0}%)  UI {:5.1} FPS", 0.0, 0.0, 0.0);
        let fps_rect = output
            .shapes
            .iter()
            .find_map(|shape| text_rect(&shape.shape, &fps_text))
            .unwrap();
        assert!(fps_rect.right() <= 800.0);
        for text in [
            "View",
            "System (!, 8×)",
            "Tools",
            "Cartridge",
            "States (slot 1)",
            "Run (F5)",
            "Step (F10)",
            "Reset (F2)",
            "Launch cart",
            &fps_text,
        ] {
            assert!(
                visible_text_position(&output, text).is_some(),
                "{text:?} should remain visible"
            );
            if text != fps_text {
                let rect = output
                    .shapes
                    .iter()
                    .find_map(|shape| text_rect(&shape.shape, text))
                    .unwrap();
                assert!(rect.right() <= 800.0, "{text:?} is outside the window");
                assert!(
                    !rect.expand(2.0).intersects(fps_rect),
                    "{text:?} overlaps FPS"
                );
            }
        }
    }

    #[test]
    fn system_menu_groups_settings_and_keeps_status_indicators_visible() {
        let directory = test_directory("system-menu");
        let path = directory.join("controls.txt");
        let mut app = test_app(path.clone());
        app.set_overclock(150);
        let ctx = egui::Context::default();
        let size = Vec2::new(1100.0, 720.0);
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "System (1.5×)").is_some());
        app.audio_error = Some("Test audio failure".to_owned());
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "System (!, 1.5×)").is_some());
        for text in [
            "BIOS",
            "Controls...",
            "Audio (!)",
            "Speed (1.5×)",
            "Load BIOS…",
            "GC_ROM_DIR",
        ] {
            assert!(
                visible_text_position(&output, text).is_none(),
                "{text:?} should be grouped in the System menu"
            );
        }

        click_text(&ctx, &mut app, &output, "System (!, 1.5×)");
        let output = ui_frame(&ctx, &mut app, vec![]);
        for text in ["BIOS", "Controls...", "Audio (!)", "Speed (1.5×)"] {
            assert!(
                visible_text_position(&output, text).is_some(),
                "{text:?} should be visible in the System menu"
            );
        }
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "BIOS", size);
        assert!(visible_text_position(&output, "Load BIOS…").is_some());
        assert!(visible_text_position(&output, "GC_ROM_DIR").is_some());

        let output = hover_submenu_at_size(&ctx, &mut app, &output, "Audio (!)", size);
        assert!(visible_text_position(&output, "Test audio failure").is_some());
        assert!(visible_text_position(&output, "Restart audio device").is_some());
        click_text(&ctx, &mut app, &output, "Mute");
        assert!(app.audio_muted);

        let output = ui_frame(&ctx, &mut app, vec![]);
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "Speed (1.5×)", size);
        assert!(visible_text_position(&output, "CPU speed").is_some());
        click_text(&ctx, &mut app, &output, "Real-hardware DMA timing");
        assert!(!app.system.as_ref().unwrap().dma_timing());
        assert!(
            !DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
                .unwrap()
                .dma_timing
        );

        let output = ui_frame(&ctx, &mut app, vec![]);
        let reset_rect = output
            .shapes
            .iter()
            .find_map(|shape| text_rect(&shape.shape, "Reset to stock speed (1×)"))
            .unwrap();
        let slider_y = visible_text_position(&output, "CPU speed").unwrap().y;
        let slider_width = ctx.style().spacing.slider_width;
        let start = egui::pos2(reset_rect.left() + slider_width / 6.0, slider_y);
        let end = egui::pos2(reset_rect.left() + slider_width * 0.75, slider_y);
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        ui_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(start), pointer(start, true)],
        );
        ui_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(end)]);
        ui_frame(&ctx, &mut app, vec![pointer(end, false)]);
        assert!(app.settings.overclock > 150);
        assert_eq!(
            app.system.as_ref().unwrap().overclock(),
            app.settings.overclock
        );
        assert_eq!(
            DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
                .unwrap()
                .overclock,
            app.settings.overclock
        );
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(
            visible_text_position(
                &output,
                &format!("System (!, {})", overclock_label(app.settings.overclock))
            )
            .is_some()
        );
        assert!(
            visible_text_position(&output, "Real-hardware DMA timing").is_some(),
            "changing the speed indicator must not close the submenu"
        );
        click_text(&ctx, &mut app, &output, "Reset to stock speed (1×)");
        assert_eq!(app.system.as_ref().unwrap().overclock(), OVERCLOCK_STOCK);
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "System (!)").is_some());
        app.audio_error = None;
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "System").is_some());

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn bios_submenu_loads_from_environment_or_reports_the_error() {
        let directory = test_directory("bios-menu");
        let mut app = test_app(directory.join("controls.txt"));
        let expected = match load_bios_from_env() {
            Ok(_) => "BIOS loaded; machine reset".to_owned(),
            Err(error) => error,
        };
        let ctx = egui::Context::default();
        let size = Vec2::new(1100.0, 720.0);
        let output = ui_frame(&ctx, &mut app, vec![]);
        click_text(&ctx, &mut app, &output, "System");
        let output = ui_frame(&ctx, &mut app, vec![]);
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "BIOS", size);
        click_text(&ctx, &mut app, &output, "GC_ROM_DIR");
        assert_eq!(app.status, expected);
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "Load BIOS…").is_none());
        if directory.exists() {
            fs::remove_dir_all(directory).unwrap();
        }
    }

    #[test]
    fn toolbar_quick_actions_still_control_emulation() {
        let mut app = test_app(test_directory("toolbar-actions").join("controls.txt"));
        let ctx = egui::Context::default();
        let output = ui_frame(&ctx, &mut app, vec![]);
        click_text(&ctx, &mut app, &output, "Run (F5)");
        assert!(app.running);

        let output = ui_frame(&ctx, &mut app, vec![]);
        click_text(&ctx, &mut app, &output, "Pause (F5)");
        assert!(!app.running);
        let cycles = app.system.as_ref().unwrap().cycles();
        let output = ui_frame(&ctx, &mut app, vec![]);
        click_text(&ctx, &mut app, &output, "Step (F10)");
        assert!(app.system.as_ref().unwrap().cycles() > cycles);

        app.system.as_mut().unwrap().cpu_mut().pc = 0x4321;
        let output = ui_frame(&ctx, &mut app, vec![]);
        click_text(&ctx, &mut app, &output, "Reset (F2)");
        assert_eq!(
            app.system.as_ref().unwrap().cpu().pc,
            gc_core::cpu::RESET_PC
        );
    }

    #[test]
    fn nested_menus_remain_usable_on_a_small_display() {
        let directory = test_directory("small-menus");
        let mut app = test_app(directory.join("controls.txt"));
        let ctx = egui::Context::default();
        let size = Vec2::new(800.0, 400.0);
        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        click_text_at_size(&ctx, &mut app, &output, "System", size);
        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "BIOS", size);
        assert!(visible_text_position(&output, "Load BIOS…").is_some());
        assert!(visible_text_position(&output, "GC_ROM_DIR").is_some());
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "Speed", size);
        assert!(visible_text_position(&output, "Real-hardware DMA timing").is_some());
        click_text_at_size(&ctx, &mut app, &output, "Real-hardware DMA timing", size);
        assert!(!app.system.as_ref().unwrap().dma_timing());

        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        click_text_at_size(&ctx, &mut app, &output, "Cartridge", size);
        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "Recent cartridges", size);
        assert!(visible_text_position(&output, "No recent cartridges").is_some());
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "Patches", size);
        assert!(visible_text_position(&output, "No patches for the inserted cartridges").is_some());
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "Cheats", size);
        assert!(visible_text_position(&output, "Reload cheats").is_some());
        click_text_at_size(&ctx, &mut app, &output, "Reload cheats", size);
        assert_eq!(app.status, "Cheats reloaded; all cheats are disabled");

        let (cart, crc) = write_cart(&directory, "recent.tgc", b"RECENT   ", 0x11);
        app.insert_cart_file(0, &cart).unwrap();
        app.eject_cart(0);
        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        click_text_at_size(&ctx, &mut app, &output, "Cartridge", size);
        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "Recent cartridges", size);
        click_text_at_size(&ctx, &mut app, &output, "recent.tgc", size);
        assert_eq!(slot_crc(&app, 0), Some(crc));

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn cartridge_patch_submenu_still_applies_and_saves_choices() {
        let directory = test_directory("patch-menu");
        let path = directory.join("controls.txt");
        let mut app = test_app(path.clone());
        let patch = gc_core::patches::find("lights-out/no-flicker").unwrap();
        let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
        cart.original_crc = patch.cart_crc;
        app.system.as_mut().unwrap().insert_cart(0, cart);
        let ctx = egui::Context::default();
        let size = Vec2::new(800.0, 400.0);

        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        click_text_at_size(&ctx, &mut app, &output, "Cartridge", size);
        let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        let output = hover_submenu_at_size(&ctx, &mut app, &output, "Patches", size);
        click_text_at_size(&ctx, &mut app, &output, patch.name, size);
        assert!(app.settings.patch_enabled(patch));
        assert!(
            app.system.as_ref().unwrap().bus().carts[0]
                .as_ref()
                .unwrap()
                .has_patch(patch.id)
        );
        assert!(
            DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
                .unwrap()
                .patch_enabled(patch)
        );

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn tools_menu_requires_a_loaded_bios() {
        let mut app = test_app(test_directory("tools-without-bios").join("controls.txt"));
        app.system = None;
        let ctx = egui::Context::default();
        let output = ui_frame(&ctx, &mut app, vec![]);
        let output = click_menu_item(&ctx, &mut app, &output, "Tools", "Memory...");
        assert!(!app.memory_open);
        click_text(&ctx, &mut app, &output, "Graphics...");
        app.system = Some(System::new(zero_bios()));
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(
            app.system
                .as_ref()
                .unwrap()
                .bus()
                .graphics_trace()
                .is_none()
        );
        assert!(visible_text_position(&output, "Graphics Viewer").is_none());
    }

    #[test]
    fn quick_save_and_load_use_per_game_slots() {
        let directory = test_directory("states");
        let mut app = test_app(directory.join("controls.txt"));
        let ctx = egui::Context::default();
        let _ = ui_frame(&ctx, &mut app, vec![]);

        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, true)]);
        assert!(app.status.contains("empty"), "{}", app.status);
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, false)]);

        for _ in 0..3 {
            app.system.as_mut().unwrap().run_frame();
        }
        let saved = app.system.as_ref().unwrap().save_state();
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F6, true)]);
        let slot1 = directory.join("states").join("no-cart").join("slot1.gcs");
        assert!(slot1.is_file(), "{}", app.status);
        assert_eq!(fs::read(&slot1).unwrap(), saved);
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F6, false)]);

        app.state_slot = 2;
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, true)]);
        assert!(app.status.contains("slot 2 is empty"), "{}", app.status);
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, false)]);

        app.state_slot = 1;
        for _ in 0..2 {
            app.system.as_mut().unwrap().run_frame();
        }
        app.system.as_mut().unwrap().breakpoints_mut().push(0x1234);
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, true)]);
        let system = app.system.as_ref().unwrap();
        assert_eq!(system.frame(), 3, "{}", app.status);
        assert_eq!(system.save_state(), saved);
        assert_eq!(system.breakpoints(), [0x1234]);
        assert!(app.status.contains("Loaded slot 1"), "{}", app.status);
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, false)]);

        // A state for another cartridge lives in its own folder and is
        // rejected if loaded into a different machine.
        let rom = vec![0u8; 0x8000];
        let cart = Cart::from_bytes(&rom).unwrap();
        let cart_crc = cart.file_crc;
        app.system.as_mut().unwrap().insert_cart(0, cart);
        assert!(
            game_state_key(app.system.as_ref().unwrap()).ends_with(&format!("-{cart_crc:08X}"))
        );
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, true)]);
        assert!(app.status.contains("empty"), "{}", app.status);
        app.load_state_from(&slot1, "slot 1");
        assert!(app.status.contains("Could not load"), "{}", app.status);
        assert_eq!(app.system.as_ref().unwrap().frame(), 3);

        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn state_preview_saves_exact_screen_and_timestamp_and_refreshes_slots() {
        let directory = test_directory("state-preview");
        let mut app = test_app(directory.join("controls.txt"));
        app.system.as_mut().unwrap().test_framebuffer_mut()[0] = 3;
        let expected = ColorImage::from_rgba_unmultiplied(
            [SCREEN_WIDTH, SCREEN_HEIGHT],
            &app.system
                .as_ref()
                .unwrap()
                .framebuffer_rgba_with_bios_color(app.settings.bios_color),
        );
        let before = chrono::Local::now().timestamp();
        app.quick_save();
        let path = app.slot_path().unwrap();
        let preview = state_preview::read(&path).unwrap().unwrap();
        assert_eq!(preview.image.as_ref().unwrap(), &expected);
        let date =
            chrono::DateTime::parse_from_str(&preview.saved_at, "%Y-%m-%d %H:%M:%S %:z").unwrap();
        assert!(date.timestamp() >= before);
        assert!(date.timestamp() <= chrono::Local::now().timestamp());

        let ctx = egui::Context::default();
        let output = ui_frame(&ctx, &mut app, vec![]);
        let _ = click_text(&ctx, &mut app, &output, "States (slot 1)");
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, &format!("Saved: {}", preview.saved_at)).is_some());
        let texture = app.state_preview_texture.as_ref().unwrap().id();
        assert!(
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Rect(rect)
                    if rect.brush.as_ref().is_some_and(|brush| brush.fill_texture_id == texture)
                        && shape.clip_rect.contains_rect(rect.rect))
            }),
            "saved screenshot should be drawn in the menu"
        );
        let slot2 = output
            .shapes
            .iter()
            .filter_map(|shape| text_rect(&shape.shape, "Slot 2").map(|rect| rect.center()))
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap();
        let _ = click_at(&ctx, &mut app, slot2);
        let mut output = ui_frame(&ctx, &mut app, vec![]);
        assert_eq!(app.state_slot, 2);
        if app.state_preview.is_none() {
            let _ = click_text(&ctx, &mut app, &output, "States (slot 2)");
            output = ui_frame(&ctx, &mut app, vec![]);
        }
        assert!(visible_text_position(&output, "Empty slot for this game").is_some());
        assert!(app.state_preview_texture.is_none());

        app.state_slot = 1;
        app.system.as_mut().unwrap().test_framebuffer_mut()[0] = 0;
        app.quick_save();
        assert!(app.state_preview.is_none());
        let updated = state_preview::read(&path).unwrap().unwrap();
        assert_ne!(updated.image, preview.image);
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn state_preview_handles_legacy_replaced_and_corrupt_sidecars() {
        let directory = test_directory("legacy-state-preview");
        let mut app = test_app(directory.join("controls.txt"));
        assert!(
            state_preview::read(&app.slot_path().unwrap())
                .unwrap()
                .is_none()
        );
        app.quick_save();
        let path = app.slot_path().unwrap();
        let screenshot = path.with_extension("gcs.png");

        app.system.as_mut().unwrap().run_frame();
        savestate::write_file(&path, &app.system.as_ref().unwrap().save_state()).unwrap();
        assert!(state_preview::read(&path).unwrap().unwrap().image.is_none());
        fs::remove_file(&screenshot).unwrap();
        let legacy = state_preview::read(&path).unwrap().unwrap();
        assert!(legacy.image.is_none());
        assert!(!legacy.saved_at.is_empty());
        app.quick_load();
        assert!(app.status.contains("Loaded slot 1"), "{}", app.status);

        fs::write(&screenshot, b"not a PNG").unwrap();
        assert!(
            state_preview::read(&path)
                .unwrap_err()
                .contains("Could not read")
        );
        app.quick_load();
        assert!(app.status.contains("Loaded slot 1"), "{}", app.status);

        fs::remove_file(&screenshot).unwrap();
        fs::create_dir(&screenshot).unwrap();
        app.quick_save();
        assert!(
            app.status
                .contains("Saved slot 1, but could not save screenshot"),
            "{}",
            app.status
        );
        assert_eq!(
            savestate::read_file(&path).unwrap(),
            app.system.as_ref().unwrap().save_state()
        );
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn state_slots_report_unavailable_config_directory() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut app = DesktopApp::with_settings(
            Some(System::new(bios)),
            String::new(),
            Err("no config".to_owned()),
        );
        app.quick_save();
        assert!(app.status.contains("Save state as"), "{}", app.status);
    }

    #[test]
    fn controls_window_scrolls_on_a_small_display() {
        let directory = test_directory("small-window");
        let mut app = test_app(directory.join("controls.txt"));
        app.controls_open = true;
        let ctx = egui::Context::default();
        let size = Vec2::new(800.0, 400.0);
        let mut output = ui_frame_at_size(&ctx, &mut app, vec![], size);
        if visible_text_position(&output, "Close").is_none() {
            let pos =
                visible_text_position(&output, "Select a binding, then press a key. Esc cancels.")
                    .expect("controls instructions should be visible");
            let _ = ui_frame_at_size(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)], size);
            for _ in 0..5 {
                output = ui_frame_at_size(
                    &ctx,
                    &mut app,
                    vec![egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: Vec2::new(0.0, -600.0),
                        modifiers: egui::Modifiers::NONE,
                    }],
                    size,
                );
            }
        }
        assert!(
            visible_text_position(&output, "Close").is_some(),
            "the close button should be reachable in a small window"
        );
    }

    #[test]
    fn controls_window_remaps_swaps_saves_and_restores_defaults() {
        let directory = test_directory("controls");
        let path = directory.join("controls.txt");
        let mut app = test_app(path.clone());
        let ctx = egui::Context::default();

        let _ = ui_frame(&ctx, &mut app, vec![]);
        let output = ui_frame(
            &ctx,
            &mut app,
            vec![
                key_event(egui::Key::Z, true),
                key_event(egui::Key::ArrowUp, true),
            ],
        );
        assert_eq!(buttons(&app), button::A | button::UP);

        let _ = click_menu_item(&ctx, &mut app, &output, "System", "Controls...");
        assert!(app.controls_open);
        assert_eq!(buttons(&app), 0);
        let output = ui_frame(
            &ctx,
            &mut app,
            vec![
                key_event(egui::Key::Z, false),
                key_event(egui::Key::ArrowUp, false),
            ],
        );
        let output = click_text(&ctx, &mut app, &output, "Z");
        assert_eq!(app.rebinding, Some(Control::A));
        assert_eq!(
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
            Duration::ZERO,
            "the capture prompt should repaint even when emulation is paused"
        );
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(visible_text_position(&output, "Press a key...").is_some());
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
        assert_eq!(app.rebinding, Some(Control::A));
        assert!(!app.running);
        assert!(app.controls_notice.contains("reserved"));
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, false)]);
        let output = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::X, true)]);
        assert_eq!(app.rebinding, None);
        assert_eq!(app.bindings.key(Control::A), egui::Key::X);
        assert_eq!(app.bindings.key(Control::B), egui::Key::Z);
        assert_eq!(KeyBindings::load(&path).unwrap(), app.bindings);
        assert_eq!(test_app(path.clone()).bindings, app.bindings);
        assert_eq!(buttons(&app), 0);

        let _ = click_text(&ctx, &mut app, &output, "Z");
        assert_eq!(app.rebinding, Some(Control::B));
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Escape, true)]);
        assert_eq!(app.rebinding, None);
        assert_eq!(app.bindings.key(Control::B), egui::Key::Z);
        let output = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Escape, false)]);
        let _ = click_text(&ctx, &mut app, &output, "Close");
        assert!(!app.controls_open);
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::X, true)]);
        assert_eq!(buttons(&app), 0, "a held remapping key must not leak");
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::X, false)]);
        let output = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::X, true)]);
        assert_eq!(buttons(&app), button::A);
        let output = click_menu_item(&ctx, &mut app, &output, "System", "Controls...");
        let output = click_text(&ctx, &mut app, &output, "Restore defaults");
        assert_eq!(app.bindings, KeyBindings::default());
        assert_eq!(KeyBindings::load(&path).unwrap(), KeyBindings::default());
        let _ = click_text(&ctx, &mut app, &output, "Close");
        assert!(!app.controls_open);

        fs::remove_file(path).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn debugger_shortcuts_still_work_and_do_not_repeat() {
        let directory = test_directory("shortcuts");
        let mut app = test_app(directory.join("controls.txt"));
        let system = app.system.take();
        let ctx = egui::Context::default();
        let _ = ui_frame(&ctx, &mut app, vec![]);
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
        assert!(app.running);
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
        assert!(app.running, "holding F5 must not toggle repeatedly");
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, false)]);
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
        assert!(!app.running);

        app.system = system;
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F10, true)]);
        let cycles = app.system.as_ref().unwrap().cycles();
        assert!(cycles > 0, "F10 must execute one instruction");
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F10, true)]);
        assert_eq!(app.system.as_ref().unwrap().cycles(), cycles);
        app.system.as_mut().unwrap().cpu_mut().pc = 0x4321;
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F2, true)]);
        assert_eq!(
            app.system.as_ref().unwrap().cpu().pc,
            gc_core::cpu::RESET_PC
        );
    }

    #[test]
    fn debugger_text_focus_blocks_game_and_debugger_keys() {
        let directory = test_directory("focus");
        let mut app = test_app(directory.join("controls.txt"));
        let ctx = egui::Context::default();
        app.system.as_mut().unwrap().cpu_mut().pc = 0x4321;
        let _ = ui_frame(&ctx, &mut app, vec![]);
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("breakpoint_input")));
        let _ = ui_frame(&ctx, &mut app, vec![]);
        assert!(ctx.wants_keyboard_input());

        let _ = ui_frame(
            &ctx,
            &mut app,
            vec![
                key_event(egui::Key::Z, true),
                egui::Event::Text("z".to_owned()),
                key_event(egui::Key::F5, true),
                key_event(egui::Key::F10, true),
                key_event(egui::Key::F2, true),
            ],
        );
        assert_eq!(app.breakpoint_input, "z");
        assert_eq!(buttons(&app), 0);
        assert!(!app.running);
        assert_eq!(app.system.as_ref().unwrap().cpu().pc, 0x4321);
        assert_eq!(app.system.as_ref().unwrap().cycles(), 0);

        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Enter, true)]);
        assert!(!ctx.wants_keyboard_input());
        assert_eq!(
            buttons(&app),
            0,
            "Enter must not reach the game on focus loss"
        );
    }

    #[test]
    fn save_failure_is_visible_and_keeps_session_binding() {
        let directory = test_directory("error");
        fs::create_dir(&directory).unwrap();
        let blocked = directory.join("not-a-directory");
        fs::write(&blocked, "not a directory").unwrap();
        let mut app = test_app(blocked.join("controls.txt"));
        assert!(app.bindings_error.is_some());
        app.controls_open = true;
        app.rebinding = Some(Control::A);
        let ctx = egui::Context::default();
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Q, true)]);
        assert_eq!(app.bindings.key(Control::A), egui::Key::Q);
        assert!(
            app.bindings_error
                .as_deref()
                .unwrap()
                .contains("changes last only for this session")
        );
        fs::remove_file(blocked).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn fps_counter_averages_over_window() {
        let start = Instant::now();
        let mut counter = FpsCounter::new(start);
        counter.record(20);
        counter.update(start + Duration::from_millis(250));
        assert_eq!(counter.fps, 0.0, "window not yet complete");
        counter.record(10);
        counter.update(start + Duration::from_millis(500));
        assert!((counter.fps - 60.0).abs() < 1e-9);
        counter.update(start + Duration::from_millis(1000));
        assert_eq!(counter.fps, 0.0, "no frames in the second window");
    }

    #[test]
    fn cartridge_tap_is_held_for_completed_frames_and_released() {
        let mut tap = CartridgeTap::default();
        let mut input = InputState::default();
        tap.start();
        for frame in 0..CARTRIDGE_TAP_FRAMES {
            tap.apply(&mut input);
            assert_eq!(input.stylus, Some((1, 2)));
            assert_eq!(
                tap.frame_completed(&mut input),
                frame == CARTRIDGE_TAP_FRAMES - 1
            );
        }
        assert_eq!(input.stylus, None);
        assert!(!tap.frame_completed(&mut input));

        tap.start();
        tap.apply(&mut input);
        tap.cancel(&mut input);
        assert_eq!(input.stylus, None);
        assert!(!tap.frame_completed(&mut input));
    }

    #[test]
    fn cartridge_tap_enters_real_cartridge_code() {
        let dir = std::env::var_os("GC_ROM_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .ancestors()
                    .nth(3)
                    .expect("gc-desktop must remain in the emulator/crates workspace")
                    .join("Roms")
            });
        if !dir.is_dir() {
            eprintln!(
                "skipping cartridge integration test; {} is absent",
                dir.display()
            );
            return;
        }
        let bios = match Bios::find_in_dir(&dir) {
            Ok(bios) => bios,
            Err(BiosError::NotFound { .. }) => {
                eprintln!("skipping cartridge integration test; BIOS files are absent");
                return;
            }
            Err(error) => panic!("failed to load BIOS from {}: {error}", dir.display()),
        };
        assert!(bios.info().internal_known() && bios.info().kernel_known());

        for (name, crc, offset) in [
            ("Lights Out (1997) (71-735).tgc", 0x496E_FA62, 0x8_0000),
            ("Resident Evil 2 (1998) (71-745).tgc", 0x4F09_457D, 0x4_0000),
            ("Sonic Jam (1998) (71-734).tgc", 0x8B4A_63F9, 0x4_0000),
        ] {
            let path = dir.join(name);
            if !path.exists() {
                eprintln!("skipping missing cartridge: {}", path.display());
                continue;
            }
            let cart = Cart::load(&path).expect("cartridge must load");
            assert_eq!(cart.file_crc, crc, "unexpected ROM: {name}");
            let mut system = System::new(bios.clone());
            system.insert_cart(0, cart);
            for _ in 0..1200 {
                assert_eq!(system.run_frame(), StopReason::Done);
            }

            let mut tap = CartridgeTap::default();
            tap.start();
            let mut entered = false;
            while system.frame() < 1320 {
                let frame = system.frame();
                tap.apply(system.input_mut());
                while system.frame() == frame {
                    let info = system.step();
                    if !info.halted
                        && system.cpu().last_pc == 0x4020
                        && system.bus().banks[1].source == BankSource::Cart(0)
                        && system.bus().banks[1].offset == offset
                    {
                        entered = true;
                    }
                }
                tap.frame_completed(system.input_mut());
            }
            assert!(entered, "BIOS did not enter cartridge code: {name}");
            assert_eq!(system.bus().input.stylus, None);

            if name == "Lights Out (1997) (71-735).tgc" {
                while system.frame() < 2500 {
                    if (1900..1960).contains(&system.frame()) {
                        system.bus_mut().input.set_stylus_pixel(100, 103);
                    } else {
                        system.input_mut().stylus = None;
                    }
                    assert_eq!(system.run_frame(), StopReason::Done);
                }
                assert_eq!(
                    gc_core::crc32::crc32(&system.framebuffer()[..]),
                    0x12F4_7492,
                    "Lights Out did not reach its puzzle screen"
                );
            }
        }
    }
}
