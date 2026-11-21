mod controls;
mod settings;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use controls::{Capture, Control, KeyBindings, KeyboardState};
use eframe::egui;
use egui::{ColorImage, TextureHandle, TextureOptions, Vec2};
use gc_core::cpu::{decode, format_instr};
use gc_core::memory::{BankSource, InputState};
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::{Bios, Cart, StopReason, System, savestate};
use settings::{DesktopSettings, RememberedCart};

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
        if tap.active() || system.frame < self.next_attempt_frame {
            return None;
        }
        if self.attempts == AUTO_LAUNCH_ATTEMPTS {
            return Some(AutoLaunchEvent::GaveUp);
        }
        self.attempts += 1;
        tap.start();
        self.next_attempt_frame =
            system.frame + u64::from(CARTRIDGE_TAP_FRAMES) + AUTO_LAUNCH_RETRY_FRAMES;
        Some(AutoLaunchEvent::Attempt(self.attempts))
    }
}

/// Whether the CPU is executing from slot 1's ROM.
fn running_cart_code(system: &System) -> bool {
    let pc = system.cpu.pc;
    (0x2000..0xA000).contains(&pc)
        && system.bus.banks[usize::from((pc - 0x2000) >> 13)].source == BankSource::Cart(0)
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
}

struct DesktopApp {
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
    settings: DesktopSettings,
    settings_path: Result<PathBuf, String>,
    settings_error: Option<String>,
    /// The startup cartridge has not been chosen yet; happens once a BIOS is available.
    startup_pending: bool,
    command_line_cart: Option<PathBuf>,
    cart_prompt: Option<CartPrompt>,
    /// File each slot's cartridge was loaded from, with its CRC32.
    slot_files: [Option<(u32, PathBuf)>; 2],
    slot_warning: Option<String>,
    auto_launch: Option<AutoLaunch>,
}

impl DesktopApp {
    fn new(cc: &eframe::CreationContext<'_>, command_line_cart: Option<PathBuf>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut app = Self::with_settings(None, String::new(), controls::settings_path());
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
        Self {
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
            settings,
            settings_path,
            settings_error,
            command_line_cart: None,
            cart_prompt: None,
            slot_files: [None, None],
            slot_warning: None,
            auto_launch: None,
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
        self.status = match savestate::write_file(path, &system.save_state()) {
            Ok(()) => format!("Saved {label} at frame {}", system.frame),
            Err(error) => format!("Could not save {label} to {}: {error}", path.display()),
        };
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
                self.cartridge_tap.cancel(&mut system.bus.input);
                self.auto_launch = None;
                self.next_frame_at = Instant::now();
                format!("Loaded {label} at frame {}", system.frame)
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
            .map(|system| system.bus.carts.clone())
            .unwrap_or([None, None]);
        let mut system = System::new(bios);
        for (slot, cart) in carts.into_iter().enumerate() {
            if let Some(cart) = cart {
                system.insert_cart(slot, cart);
            }
        }
        self.system = Some(system);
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
        let Some(system) = &mut self.system else {
            return;
        };
        system.power_on();
        self.cartridge_tap.cancel(&mut system.bus.input);
        self.auto_launch =
            (self.settings.auto_launch && system.bus.carts[0].is_some()).then(AutoLaunch::new);
        self.next_frame_at = Instant::now();
    }

    /// Inserts the command-line or remembered cartridge, or asks for one.
    fn begin_startup(&mut self) {
        self.startup_pending = false;
        if let Some(path) = self.command_line_cart.take() {
            match Cart::load(&path) {
                Ok(cart) => {
                    self.put_cart(0, cart, &path);
                    self.boot();
                    self.running = true;
                    self.status = format!("Loaded {} from the command line", path.display());
                }
                Err(error) => self
                    .open_cart_prompt(Some(format!("Could not load {}: {error}", path.display()))),
            }
            return;
        }
        match self.settings.cart.clone() {
            Some(remembered) if self.settings.auto_load => match remembered.load_verified() {
                Ok(cart) => {
                    let title = cart.title().to_owned();
                    self.put_cart(0, cart, &remembered.path);
                    self.boot();
                    self.running = true;
                    self.status = format!(
                        "Loaded the last cartridge, {title} ({})",
                        remembered.file_name()
                    );
                }
                Err(message) => self.open_cart_prompt(Some(message)),
            },
            _ => self.open_cart_prompt(None),
        }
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
        if let Some(system) = &mut self.system {
            self.slot_files[slot] = Some((cart.file_crc, absolute(path)));
            system.insert_cart(slot, cart);
            self.slot_warning = None;
        }
    }

    /// Loads a cartridge file into `slot` and power-cycles. Slot 1 cartridges
    /// become the startup cartridge; both slots update the recent list.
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
            self.settings.add_recent(remembered);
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
                if forget && self.settings.cart.take().is_some() {
                    self.save_settings();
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
                    "Tab, F2/F5/F10 and F6/F9 (save states) are reserved; modifiers and combinations are not supported.",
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
        let (down, pos) =
            ctx.input(|input| (input.pointer.primary_down(), input.pointer.interact_pos()));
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
                system.bus.input.set_stylus_pixel(x, y);
            }
        } else if let Some(system) = &mut self.system {
            system.bus.input.stylus = None;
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
                    if !system.breakpoints.contains(&address) {
                        system.breakpoints.push(address);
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
        .bus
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
                if ui.button("Controls...").clicked() {
                    self.set_controls_open(!self.controls_open, ctx);
                }
                if ui.button("Load BIOS…").clicked() {
                    self.load_bios_dialog();
                }
                if ui.button("GC_ROM_DIR").clicked() {
                    self.load_bios_from_env();
                }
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
                            .is_some_and(|system| system.bus.carts[slot].is_some());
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
                });
                let cart_loaded = self
                    .system
                    .as_ref()
                    .is_some_and(|system| system.bus.carts[0].is_some());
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
                ui.menu_button(format!("States (slot {})", self.state_slot), |ui| {
                    for slot in 1..=STATE_SLOTS {
                        ui.radio_value(&mut self.state_slot, slot, format!("Slot {slot}"));
                    }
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
                ui.monospace(format!(
                    "Emu {:5.1} FPS ({:3.0}%)  UI {:5.1} FPS",
                    self.emu_fps.fps,
                    self.emu_fps.fps / TARGET_FPS * 100.0,
                    self.ui_fps.fps
                ))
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
                        system.frame, system.cycles
                    ));
                    ui.monospace(format!(
                        "PC {:04X}   SP {:04X}\nPS0 {:02X}   PS1 {:02X}   SYS {:02X}",
                        system.cpu.pc,
                        system.cpu.sp,
                        system.cpu.ps0,
                        system.cpu.ps1,
                        system.cpu.sys
                    ));
                    ui.separator();
                    ui.label("Registers");
                    egui::Grid::new("registers").num_columns(4).show(ui, |ui| {
                        for row in 0..8 {
                            for col in 0..2 {
                                let reg = row + col * 8;
                                ui.monospace(format!("r{reg:X}"));
                                ui.monospace(format!("{:02X}", system.cpu.r(reg as u8)));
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
                    for &address in &system.breakpoints {
                        ui.horizontal(|ui| {
                            ui.monospace(format!("{address:04X}"));
                            if ui.small_button("Remove").clicked() {
                                remove_breakpoint = Some(address);
                            }
                        });
                    }
                    ui.separator();
                    ui.label("Disassembly");
                    let mut address = system.cpu.pc;
                    for _ in 0..12 {
                        let instr = decode(address, |at| system.cpu.peek_byte(&system.bus, at));
                        let text = format!("{:04X}: {}", address, format_instr(&instr));
                        if address == system.cpu.pc {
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
                ui.label("Choose Controls... to view or change keyboard bindings.");
                ui.label("Hold the left mouse button on the screen to use the stylus.");
                ui.label("At the BIOS menu, use Launch cart or hold the Cartridge icon.");
            });
        if add_breakpoint {
            self.add_breakpoint();
        }
        if let (Some(address), Some(system)) = (remove_breakpoint, &mut self.system) {
            system
                .breakpoints
                .retain(|&breakpoint| breakpoint != address);
        }

        let keyboard_enabled = !controls_were_open
            && !self.controls_open
            && self.cart_prompt.is_none()
            && !keyboard_was_focused
            && !ctx.wants_keyboard_input();
        let (buttons, toggle_key, step_key, reset_key, save_key, load_key) = ctx.input(|input| {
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
            )
        });
        if save_key {
            self.quick_save();
        }
        if load_key {
            self.quick_load();
        }
        if let Some(system) = &mut self.system {
            system.bus.input.buttons = buttons;
        }
        if controls_were_open || self.controls_open || self.cart_prompt.is_some() {
            if let Some(system) = &mut self.system {
                system.bus.input.stylus = None;
            }
        } else {
            self.update_stylus(ctx);
        }

        if toggle_requested || toggle_key {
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
            self.cartridge_tap.cancel(&mut system.bus.input);
            self.auto_launch = None;
            self.status = "Machine reset".to_owned();
        }

        if step_requested {
            if let Some(system) = &mut self.system {
                system.step();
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
                self.cartridge_tap.apply(&mut system.bus.input);
                let previous_frame = system.frame;
                let reason = system.run_frame();
                self.emu_fps
                    .record(system.frame.saturating_sub(previous_frame) as u32);
                if system.frame != previous_frame {
                    if self.cartridge_tap.frame_completed(&mut system.bus.input)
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
                        &system.framebuffer_rgba(),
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
        }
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
                            .and_then(|system| system.bus.carts[slot].as_ref());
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
        let pos = visible_text_position(output, text)
            .unwrap_or_else(|| panic!("could not find UI text {text:?}"));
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

    fn buttons(app: &DesktopApp) -> u16 {
        app.system.as_ref().unwrap().bus.input.buttons
    }

    fn zero_bios() -> Bios {
        Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap()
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
        app.system.as_ref().unwrap().bus.carts[slot]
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
            "slot 2 is not the startup cartridge"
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

        system.frame = AUTO_LAUNCH_FRAME - 1;
        assert_eq!(auto.frame_completed(&system, &mut tap), None);
        assert!(!tap.active());
        system.frame = AUTO_LAUNCH_FRAME;
        assert_eq!(
            auto.frame_completed(&system, &mut tap),
            Some(AutoLaunchEvent::Attempt(1))
        );
        assert!(tap.active());
        for _ in 0..CARTRIDGE_TAP_FRAMES {
            system.frame += 1;
            assert_eq!(auto.frame_completed(&system, &mut tap), None);
            tap.frame_completed(&mut input);
        }
        // Still in the BIOS: wait, then tap again.
        assert_eq!(auto.frame_completed(&system, &mut tap), None);
        system.frame =
            AUTO_LAUNCH_FRAME + u64::from(CARTRIDGE_TAP_FRAMES) + AUTO_LAUNCH_RETRY_FRAMES;
        assert_eq!(
            auto.frame_completed(&system, &mut tap),
            Some(AutoLaunchEvent::Attempt(2))
        );

        system.cpu.pc = 0x4020;
        system.bus.banks[1] = gc_core::memory::Bank {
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
            system.frame = auto.next_attempt_frame;
            assert_eq!(
                auto.frame_completed(&system, &mut tap),
                Some(AutoLaunchEvent::Attempt(attempt))
            );
            tap.cancel(&mut input);
        }
        system.frame = auto.next_attempt_frame;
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
        let ctx = egui::Context::default();
        let output = ui_frame_at_size(&ctx, &mut app, vec![], Vec2::new(800.0, 400.0));
        let fps_text = format!("Emu {:5.1} FPS ({:3.0}%)  UI {:5.1} FPS", 0.0, 0.0, 0.0);
        for text in [
            "Run (F5)",
            "Step (F10)",
            "Reset (F2)",
            "Controls...",
            "Load BIOS…",
            "GC_ROM_DIR",
            "Cartridge",
            "Launch cart",
            "States (slot 1)",
            &fps_text,
        ] {
            assert!(
                visible_text_position(&output, text).is_some(),
                "{text:?} should remain visible"
            );
        }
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
        app.system.as_mut().unwrap().breakpoints.push(0x1234);
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, true)]);
        let system = app.system.as_ref().unwrap();
        assert_eq!(system.frame, 3, "{}", app.status);
        assert_eq!(system.save_state(), saved);
        assert_eq!(system.breakpoints, [0x1234]);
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
        assert_eq!(app.system.as_ref().unwrap().frame, 3);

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

        let _ = click_text(&ctx, &mut app, &output, "Controls...");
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
        let output = click_text(&ctx, &mut app, &output, "Controls...");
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
        let cycles = app.system.as_ref().unwrap().cycles;
        assert!(cycles > 0, "F10 must execute one instruction");
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F10, true)]);
        assert_eq!(app.system.as_ref().unwrap().cycles, cycles);
        app.system.as_mut().unwrap().cpu.pc = 0x4321;
        let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F2, true)]);
        assert_eq!(app.system.as_ref().unwrap().cpu.pc, gc_core::cpu::RESET_PC);
    }

    #[test]
    fn debugger_text_focus_blocks_game_and_debugger_keys() {
        let directory = test_directory("focus");
        let mut app = test_app(directory.join("controls.txt"));
        let ctx = egui::Context::default();
        app.system.as_mut().unwrap().cpu.pc = 0x4321;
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
        assert_eq!(app.system.as_ref().unwrap().cpu.pc, 0x4321);
        assert_eq!(app.system.as_ref().unwrap().cycles, 0);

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
            while system.frame < 1320 {
                let frame = system.frame;
                tap.apply(&mut system.bus.input);
                while system.frame == frame {
                    let info = system.step();
                    if !info.halted
                        && system.cpu.last_pc == 0x4020
                        && system.bus.banks[1].source == BankSource::Cart(0)
                        && system.bus.banks[1].offset == offset
                    {
                        entered = true;
                    }
                }
                tap.frame_completed(&mut system.bus.input);
            }
            assert!(entered, "BIOS did not enter cartridge code: {name}");
            assert_eq!(system.bus.input.stylus, None);

            if name == "Lights Out (1997) (71-735).tgc" {
                while system.frame < 2500 {
                    if (1900..1960).contains(&system.frame) {
                        system.bus.input.set_stylus_pixel(100, 103);
                    } else {
                        system.bus.input.stylus = None;
                    }
                    assert_eq!(system.run_frame(), StopReason::Done);
                }
                assert_eq!(
                    gc_core::crc32::crc32(&system.framebuffer[..]),
                    0x12F4_7492,
                    "Lights Out did not reach its puzzle screen"
                );
            }
        }
    }
}
