//! Machine session: BIOS install and boot, cartridge slots and the insert
//! prompt, auto-launch from the BIOS menu, and save-state slots.

use super::*;
use gc_core::presentation::FrameOwner;

pub(crate) const CARTRIDGE_TAP_FRAMES: u8 = 60;

/// Frames after power-on by which the BIOS main menu accepts the Cartridge icon.
pub(crate) const AUTO_LAUNCH_FRAME: u64 = 1200;

/// Frames to watch for cartridge code after a tap before tapping again.
pub(crate) const AUTO_LAUNCH_RETRY_FRAMES: u64 = 240;

pub(crate) const AUTO_LAUNCH_ATTEMPTS: u8 = 3;

pub(crate) const STATE_SLOTS: u8 = 9;

/// Wall-clock time spent fast-forwarding per UI update during Boot into game,
/// so the window stays responsive while the BIOS boot runs unthrottled.
pub(crate) const FAST_LAUNCH_BUDGET: Duration = Duration::from_millis(25);

/// Boot into game stops fast-forwarding by this frame even if no cartridge
/// launch was seen, so a cart the BIOS will not start cannot spin forever.
pub(crate) const FAST_LAUNCH_FRAME_LIMIT: u64 = 3600;

#[derive(Default)]
pub(crate) struct CartridgeTap {
    pub(crate) frames_left: u8,
}

impl CartridgeTap {
    pub(crate) fn start(&mut self) {
        self.frames_left = CARTRIDGE_TAP_FRAMES;
    }

    pub(crate) fn apply(&self, input: &mut InputState) {
        if self.frames_left > 0 {
            input.set_stylus_pixel(30, 40);
        }
    }

    pub(crate) fn cancel(&mut self, input: &mut InputState) {
        if self.frames_left > 0 {
            input.stylus = None;
            self.frames_left = 0;
        }
    }

    pub(crate) fn frame_completed(&mut self, input: &mut InputState) -> bool {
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

    pub(crate) fn active(&self) -> bool {
        self.frames_left > 0
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AutoLaunchEvent {
    Attempt(u8),
    Launched,
    GaveUp,
}

/// Frames after a warm power-on during which auto-launch holds A to answer
/// the BIOS "DATA FOUND.. PRESS A TO KEEP" prompt.
pub(crate) const KEEP_DATA_FRAMES: std::ops::Range<u64> = 60..120;

/// Runs the cartridge tap once the BIOS menu should be up, retrying until
/// cartridge code is seen running.
#[derive(Debug)]
pub(crate) struct AutoLaunch {
    pub(crate) next_attempt_frame: u64,
    pub(crate) attempts: u8,
    /// The boot is warm: answer the BIOS's keep-data prompt with A.
    pub(crate) keep_data: bool,
    keep_held: bool,
}

impl AutoLaunch {
    pub(crate) fn new() -> Self {
        Self {
            next_attempt_frame: AUTO_LAUNCH_FRAME,
            attempts: 0,
            keep_data: false,
            keep_held: false,
        }
    }

    /// Auto-launch for a machine that was just powered on.
    pub(crate) fn for_boot(system: &System) -> Self {
        Self {
            keep_data: system.battery_ram() && system.battery_ram_signed(),
            ..Self::new()
        }
    }

    /// Holds A through [`KEEP_DATA_FRAMES`] on a warm boot, then lets go.
    pub(crate) fn apply(&mut self, frame: u64, input: &mut InputState) {
        let hold = self.keep_data && KEEP_DATA_FRAMES.contains(&frame);
        if hold {
            input.buttons |= gc_core::button::A;
        } else if self.keep_held {
            input.buttons &= !gc_core::button::A;
        }
        self.keep_held = hold;
    }

    pub(crate) fn frame_completed(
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
pub(crate) fn running_cart_code(system: &System) -> bool {
    let pc = system.cpu().pc;
    (0x2000..0xA000).contains(&pc)
        && system.bus().banks()[usize::from((pc - 0x2000) >> 13)].source == BankSource::Cart(0)
}

/// The startup cartridge prompt; `message` explains why it is shown.
pub(crate) struct CartPrompt {
    pub(crate) message: Option<String>,
}

pub(crate) enum PromptChoice {
    Choose,
    Recent(usize),
    WithoutCart,
    Cancel,
}

/// Loads the BIOS from `$GC_ROM_DIR`, or else the repository's `Roms` folder
/// (see [`gc_core::bios::default_rom_dir`]).
pub(crate) fn load_bios_from_env() -> Result<(Bios, (PathBuf, PathBuf)), String> {
    // Startup only comes here with a folder; File > BIOS > GC_ROM_DIR may not.
    let Some(path) = gc_core::bios::default_rom_dir() else {
        return Err(format!(
            "{} is not set. Choose the BIOS files, or a folder that holds both.",
            gc_core::bios::ROM_DIR_ENV
        ));
    };
    Bios::find_paths_in_dir(&path)
        .and_then(|(internal, external)| {
            Bios::load(&internal, &external).map(|bios| (bios, (internal, external)))
        })
        .map_err(|error| format!("Could not load the BIOS: {}", explain::bios(&error, None)))
}

/// Why no BIOS was loaded at startup: the default folder's error and the
/// remembered files' error, each a whole sentence or more.
pub(crate) fn startup_bios_message(env: Option<String>, remembered: Option<String>) -> String {
    match (env, remembered) {
        (Some(env), Some(remembered)) => format!("{env} {remembered}"),
        (Some(error), None) | (None, Some(error)) => error,
        (None, None) => NO_BIOS.to_owned(),
    }
}

/// The status and BIOS panel message when no BIOS has been chosen yet.
pub(crate) const NO_BIOS: &str = "Choose the BIOS files to start";

pub(crate) fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

/// Describes how a save state's cartridge slots differ from the inserted ones.
pub(crate) fn slot_layout_warning(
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

pub(crate) fn format_size(bytes: usize) -> String {
    if bytes >= 1 << 20 {
        format!("{} MiB", bytes as f64 / (1 << 20) as f64)
    } else {
        format!("{} KiB", bytes / 1024)
    }
}

/// Folder name for a machine's state slots, e.g. `LIGHTS OUT-496EFA62`.
pub(crate) fn game_state_key(system: &System) -> String {
    let parts: Vec<String> = system
        .bus()
        .carts()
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
    /// Loads the BIOS from `GC_ROM_DIR` (or the repository's `Roms` folder),
    /// falling back to the remembered paths.
    pub(crate) fn load_startup_bios(&mut self) {
        let env_error = match gc_core::bios::default_rom_dir() {
            Some(dir) => match load_bios_from_env() {
                Ok((bios, paths)) => {
                    let from = if std::env::var_os(gc_core::bios::ROM_DIR_ENV).is_some() {
                        "GC_ROM_DIR".to_owned()
                    } else {
                        dir.display().to_string()
                    };
                    self.install_bios(bios, Some(paths), &format!("BIOS loaded from {from}"));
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
                    "Could not load the last used BIOS: {}",
                    explain::bios(&error, Some((&internal, &external)))
                )),
            },
            None => None,
        };
        self.session.status = startup_bios_message(env_error, remembered_error);
        self.session.bios_problem = Some(self.session.status.clone());
    }

    /// Slot files live in a per-game folder so slot numbers are not shared
    /// between cartridges.
    pub(crate) fn slot_path(&self) -> Result<PathBuf, String> {
        self.slot_path_for(self.session.states.slot)
    }

    /// The file of state slot `slot` for the inserted game.
    pub(crate) fn slot_path_for(&self, slot: u8) -> Result<PathBuf, String> {
        let system = self
            .session.system
            .as_ref()
            .ok_or("Load a BIOS before using save states")?;
        let dir = self.session.states.dir.as_ref().map_err(Clone::clone)?;
        Ok(dir
            .join(game_state_key(system))
            .join(format!("slot{slot}.{}", savestate::EXTENSION)))
    }

    pub(crate) fn quick_save(&mut self) {
        let label = format!("slot {}", self.session.states.slot);
        match self.slot_path() {
            Ok(path) => {
                if let Some(dir) = path.parent()
                    && let Err(error) = std::fs::create_dir_all(dir)
                {
                    self.notify(
                        ToastKind::Error,
                        format!("Could not save {label}: {}: {error}", dir.display()),
                    );
                    return;
                }
                self.save_state_to(&path, &label);
            }
            Err(error) => self.notify(ToastKind::Error, error),
        }
    }

    pub(crate) fn quick_load(&mut self) {
        let label = format!("slot {}", self.session.states.slot);
        match self.slot_path() {
            Ok(path) if !path.exists() => {
                self.notify(ToastKind::Warn, format!("{label} is empty for this game"));
                // Deleted outside the app: the Save states window catches up.
                self.state_picker.stale = true;
            }
            Ok(path) => self.load_state_from(&path, &label),
            Err(error) => self.notify(ToastKind::Error, error),
        }
    }

    pub(crate) fn save_state_to(&mut self, path: &std::path::Path, label: &str) {
        let Some(system) = &self.session.system else {
            self.notify(ToastKind::Warn, "Load a BIOS before using save states");
            return;
        };
        let state = system.save_state();
        let screenshot = state_preview::encode(
            &system.framebuffer_rgba_with_bios_colour(self.settings.bios_colour),
            &state,
        );
        self.session.states.preview = None;
        self.state_picker.stale = true;
        let (kind, message) = match savestate::write_file(path, &state) {
            Ok(()) => {
                let image_path = path.with_extension("gcs.png");
                let result = screenshot
                    .map_err(std::io::Error::other)
                    .and_then(|data| savestate::write_file(&image_path, &data));
                match result {
                    Ok(()) => (ToastKind::Ok, format!("Saved {label} at frame {}", system.frame())),
                    Err(error) => {
                        let cleanup = match std::fs::remove_file(&image_path) {
                            Ok(()) => String::new(),
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                                String::new()
                            }
                            Err(error) => format!("; could not remove old screenshot: {error}"),
                        };
                        (
                            ToastKind::Warn,
                            format!(
                                "Saved {label}, but could not save screenshot to {}: {error}{cleanup}",
                                image_path.display()
                            ),
                        )
                    }
                }
            }
            Err(error) => (
                ToastKind::Error,
                format!("Could not save {label} to {}: {error}", path.display()),
            ),
        };
        self.notify(kind, message);
    }

    pub(crate) fn show_state_preview(&mut self, ui: &mut egui::Ui) {
        let path = match self.slot_path() {
            Ok(path) => path,
            Err(error) => {
                ui.label(error);
                return;
            }
        };
        if self
            .session.states
            .preview
            .as_ref()
            .is_none_or(|(cached, _)| cached != &path)
        {
            let preview = state_preview::read(&path);
            self.session.states.preview_texture = preview
                .as_ref()
                .ok()
                .and_then(|preview| preview.as_ref())
                .and_then(|preview| preview.image.clone())
                .map(|image| {
                    ui.ctx()
                        .load_texture("state-preview", image, TextureOptions::NEAREST)
                });
            self.session.states.preview = Some((path, preview));
        }
        match &self.session.states.preview.as_ref().unwrap().1 {
            Ok(Some(preview)) => {
                ui.label(format!("Saved: {}", preview.saved_at));
                if let Some(texture) = &self.session.states.preview_texture {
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
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        }
    }

    pub(crate) fn load_state_from(&mut self, path: &std::path::Path, label: &str) {
        let Some(system) = &mut self.session.system else {
            self.notify(ToastKind::Warn, "Load a BIOS before using save states");
            return;
        };
        let data = savestate::read_file(path);
        if let Ok(data) = &data
            && let Ok(info) = savestate::inspect(data)
        {
            self.session.carts.warning =
                slot_layout_warning(&info.machine.carts, &system.machine_id().carts);
        }
        let result = data.and_then(|data| system.load_state(&data));
        let (kind, message) = match result {
            Ok(()) => {
                self.display.presenter.invalidate();
                self.session.states.rewind.clear();
                self.state_restored();
                (
                    ToastKind::Ok,
                    format!(
                        "Loaded {label} at frame {}",
                        self.session.system.as_ref().unwrap().frame()
                    ),
                )
            }
            Err(error) => {
                self.state_picker.stale = true;
                (
                    ToastKind::Error,
                    format!("Could not load {label}: {}", explain::state(&error)),
                )
            }
        };
        self.notify(kind, message);
    }

    /// Resets what depends on the running machine after a state is loaded.
    fn state_restored(&mut self) {
        self.debugger.memory.heatmap.reset();
        self.web_link.unplug();
        self.modem.unplug();
        if let Some(audio) = &self.session.audio.output {
            self.session.audio.error = audio.clear().err();
        }
        if let Some(system) = &mut self.session.system {
            self.session.cartridge_tap.cancel(system.input_mut());
        }
        self.session.carts.auto_launch = None;
        self.session.carts.fast_launch = false;
        self.session.next_frame_at = Instant::now();
    }

    /// Steps back to the previous rewind snapshot.
    pub(crate) fn rewind(&mut self) {
        let Some(system) = &mut self.session.system else {
            return;
        };
        let now = system.frame();
        let Some(snapshot) = self.session.states.rewind.rewind(now) else {
            self.notify(ToastKind::Warn, "Nothing to rewind to yet");
            return;
        };
        let target = snapshot.frame;
        // Keep the current buttons held: the snapshot's input is stale.
        let input = *system.input_mut();
        match system.load_state(&snapshot.state) {
            Ok(()) => {
                *system.input_mut() = input;
                self.state_restored();
                self.session.status = format!(
                    "Rewound {:.1} s ({:.0} s of history left)",
                    (now - target) as f64 / TARGET_FPS,
                    self.session.states.rewind.seconds_available(target, TARGET_FPS)
                );
            }
            Err(error) => {
                self.session.states.rewind.clear();
                self.notify(ToastKind::Error, format!("Could not rewind: {error}"));
            }
        }
    }

    /// Rewinds continuously while `held`: one snapshot straight away, then
    /// one every [`rewind::HOLD_STEP`]. Emulation waits until it is released.
    pub(crate) fn update_rewind_hold(&mut self, held: bool, now: Instant) {
        if !held {
            if self.session.states.rewind_hold.take().is_some() {
                self.session.next_frame_at = Instant::now();
            }
            return;
        }
        let Some(frame) = self.session.system.as_ref().map(System::frame) else {
            return;
        };
        let hold = self.session.states.rewind_hold.get_or_insert(rewind::Hold {
            start_frame: frame,
            next_step: now,
        });
        if now >= hold.next_step {
            hold.next_step = now + rewind::HOLD_STEP;
            self.rewind();
        }
    }

    /// Takes a rewind snapshot when one is due.
    fn capture_rewind(&mut self) {
        if self.fast_launching() {
            return;
        }
        let Some(system) = &self.session.system else {
            return;
        };
        let frame = system.frame();
        if self.session.states.rewind.due(frame) {
            self.session.states.rewind.push(frame, system.save_state());
        }
    }

    pub(crate) fn save_state_dialog(&mut self) {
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

    pub(crate) fn load_state_dialog(&mut self) {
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
    pub(crate) fn install_bios(
        &mut self,
        bios: Bios,
        paths: Option<(PathBuf, PathBuf)>,
        status: &str,
    ) {
        self.session.bios_problem = None;
        let carts = self
            .session.system
            .as_ref()
            .map(|system| system.bus().carts().clone())
            .unwrap_or([None, None]);
        let mut system = System::with_registry(bios, gc_enhance::REGISTRY);
        // The console's RAM outlives a BIOS change, and the last session.
        system.set_battery_ram(true);
        let kept = match &self.session.system {
            Some(previous) => Some(Box::new(*previous.ext_ram())),
            None => self.session.battery.load(),
        };
        if let Some(ram) = kept {
            system.load_ext_ram(&ram);
        }
        system.set_overclock(self.settings.overclock);
        system.set_dma_timing(self.settings.dma_timing);
        system
            .audio_mut()
            .set_smooth_sample_starts(self.settings.smooth_sample_starts);
        system.set_auto_power_off_disabled(self.settings.disable_auto_power_off);
        system.set_lcd_pens(self.settings.lcd_pens());
        let cheats = self
            .session.cheats
            .iter()
            .filter(|cheat| cheat.enabled)
            .map(|cheat| cheat.definition.clone())
            .collect();
        if let Err(error) = system.set_cheats(cheats) {
            self.session.cheats.error = Some(error);
            for cheat in self.session.cheats.iter_mut() {
                cheat.enabled = false;
            }
        }
        system.audio_mut().set_capture(true);
        for (slot, cart) in carts.into_iter().enumerate() {
            if let Some(cart) = cart {
                system.insert_cart(slot, cart);
            }
        }
        self.session.system = Some(system);
        self.session.states.rewind.clear();
        self.debugger.graphics.clear_capture();
        self.debugger.memory.heatmap.reset();
        // The new System has no write watches: make the viewer reinstall them.
        self.debugger.memory.watch_game = None;
        self.session.cartridge_tap = CartridgeTap::default();
        if let Some((internal, external)) = paths {
            let paths = Some((absolute(&internal), absolute(&external)));
            if self.settings.bios != paths {
                self.settings.bios = paths;
                self.save_settings();
            }
        }
        self.session.status = status.to_owned();
        if self.session.carts.startup_pending {
            self.begin_startup();
        } else {
            self.boot();
            self.session.running = true;
        }
        if let Some(error) = &self.session.battery.error {
            self.session.status = format!("{}; {error}", self.session.status);
        }
    }

    /// Power-cycles the machine and arms auto-launch for a slot 1 cartridge.
    pub(crate) fn boot(&mut self) {
        if let Some(audio) = &self.session.audio.output {
            self.session.audio.error = audio.clear().err();
        }
        let Some(system) = &mut self.session.system else {
            return;
        };
        // Switching off: what the batteries keep is saved first.
        self.session.battery.save(system);
        system.power_on();
        // A new picture appears at once, not out of the last game's.
        self.display.presenter.restart();
        self.web_link.unplug();
        self.modem.unplug();
        self.session.states.rewind.clear();
        self.debugger.memory.heatmap.reset();
        self.session.cartridge_tap.cancel(system.input_mut());
        self.session.carts.auto_launch = (self.settings.auto_launch && system.bus().carts()[0].is_some())
            .then(|| AutoLaunch::for_boot(system));
        self.session.carts.fast_launch = false;
        self.session.next_frame_at = Instant::now();
        // A new start belongs on the game screen, not behind the home screen.
        self.library.open = false;
        self.library.startup = false;
        self.library.resume_on_close = false;
    }

    /// Power-cycles and fast-forwards silently through the BIOS boot and the
    /// Cartridge selection, so play starts at the slot 1 cartridge's own start.
    pub(crate) fn boot_into_game(&mut self) {
        if !self
            .session.system
            .as_ref()
            .is_some_and(|system| system.bus().carts()[0].is_some())
        {
            self.session.status = "Insert a cartridge into slot 1 to boot into it".to_owned();
            return;
        }
        self.boot();
        self.session.carts.auto_launch = self.session.system.as_ref().map(AutoLaunch::for_boot);
        self.session.carts.fast_launch = true;
        self.session.running = true;
        self.session.status = "Booting into the cartridge…".to_owned();
    }

    /// Whether Boot into game is still fast-forwarding: until the BIOS has
    /// jumped into the cartridge and the cartridge draws the frame. (Auto-launch
    /// already counts the BIOS probing the cartridge as success, but the BIOS
    /// still plays its own cartridge animation after that.)
    pub(crate) fn fast_launching(&self) -> bool {
        self.session.carts.fast_launch
            && self.session.system.as_ref().is_some_and(|system| {
                system.frame_owner() != FrameOwner::Cartridge
                    && system.frame() < FAST_LAUNCH_FRAME_LIMIT
            })
    }

    /// Runs frames unthrottled for up to `budget` while Boot into game is in
    /// progress; once the cartridge has taken over (or auto-launch gives up),
    /// normal pacing resumes from now with a clean audio buffer.
    pub(crate) fn run_fast_launch(&mut self, budget: Duration) {
        let started = Instant::now();
        while self.session.running
            && self.session.carts.sibling.question().is_none()
            && self.fast_launching()
            && started.elapsed() < budget
        {
            self.run_one_frame();
        }
        if self.session.carts.fast_launch && !self.fast_launching() {
            self.session.carts.fast_launch = false;
            if let Some(system) = &self.session.system
                && system.frame_owner() == FrameOwner::Cartridge
            {
                self.session.status = "Booted into the cartridge".to_owned();
            }
            if let Some(system) = &mut self.session.system {
                system.audio_mut().clear_samples();
            }
            if let Some(audio) = &self.session.audio.output {
                self.session.audio.error = audio.clear().err();
            }
            self.session.next_frame_at = Instant::now();
        }
    }

    /// Runs one emulated frame with the cartridge tap and auto-launch applied.
    pub(crate) fn run_one_frame(&mut self) {
        let Some(system) = &mut self.session.system else {
            return;
        };
        self.session.cartridge_tap.apply(system.input_mut());
        if let Some(auto) = &mut self.session.carts.auto_launch {
            let frame = system.frame();
            auto.apply(frame, system.input_mut());
        }
        let user_stylus = self.input.typing.before_frame(system);
        let previous_frame = system.frame();
        let reason = system.run_frame();
        // The typist's key is held one frame at a time; the user's own
        // stylus (set once per UI update) carries on to the next frame.
        system.input_mut().stylus = user_stylus;
        self.session.emu_fps
            .record(system.frame().saturating_sub(previous_frame) as u32);
        if system.frame() != previous_frame {
            if self.session.cartridge_tap.frame_completed(system.input_mut())
                && self.session.carts.auto_launch.is_none()
            {
                self.session.status =
                    "Cartridge selection sent; if still in the BIOS menu, try again".to_owned();
            }
            let event = self
                .session.carts
                .auto_launch
                .as_mut()
                .and_then(|auto| auto.frame_completed(system, &mut self.session.cartridge_tap));
            match event {
                Some(AutoLaunchEvent::Attempt(attempt)) => {
                    if !self.session.carts.fast_launch {
                        self.session.status = format!(
                            "Auto-launching the cartridge from the BIOS menu (attempt {attempt} of {AUTO_LAUNCH_ATTEMPTS})"
                        );
                    }
                }
                Some(AutoLaunchEvent::Launched) => {
                    self.session.carts.auto_launch = None;
                    if !self.session.carts.fast_launch {
                        self.session.status = "Cartridge launched".to_owned();
                    }
                }
                Some(AutoLaunchEvent::GaveUp) => {
                    self.session.carts.auto_launch = None;
                    self.session.carts.fast_launch = false;
                    self.session.status =
                        "Auto-launch did not start the cartridge; choose Emulation > Launch cartridge on the BIOS menu"
                            .to_owned();
                }
                None => {}
            }
            if self.modem.open {
                self.modem.frame_completed(system);
            } else {
                self.web_link.frame_completed(system);
            }
            let cart = self.session.carts.files[0].as_ref().map(|(_, path)| path.as_path());
            self.debugger.cpu.frame_completed(system, cart);
            if system.frame() % battery::SAVE_EVERY_FRAMES == 0 {
                self.session.battery.save(system);
            }
            self.capture_rewind();
        }
        match reason {
            StopReason::Done => {}
            reason => {
                self.session.running = false;
                self.session.status = format!("Execution stopped: {reason:?}");
            }
        }
    }

    /// Inserts the command-line or remembered cartridges, or asks for one.
    pub(crate) fn begin_startup(&mut self) {
        self.session.carts.startup_pending = false;
        let command_line = self.session.carts.command_line.take();
        let mut carts = [None, None];
        let remembered = [self.settings.cart.clone(), self.settings.cart2.clone()];
        for (slot, remembered) in remembered.into_iter().enumerate() {
            let loaded = if slot == 0
                && let Some(path) = &command_line
            {
                Cart::load(path)
                    .map(|cart| Some((cart, path.clone())))
                    .map_err(|error| {
                        format!("Could not load the cartridge: {}", explain::cart(path, &error))
                    })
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
            self.open_home_or_prompt();
            return;
        }
        let mut descriptions = Vec::new();
        let mut notes = Vec::new();
        for (slot, cart) in carts.into_iter().enumerate() {
            if let Some((cart, path)) = cart {
                descriptions.push(format!(
                    "{} ({}) in slot {}",
                    cart.title(),
                    path.display(),
                    slot + 1
                ));
                notes.extend(self.put_cart(slot, cart, &path));
            }
        }
        self.boot();
        self.session.running = true;
        self.session.status = if let Some(path) = command_line {
            format!("Loaded {} from the command line", path.display())
        } else {
            format!("Loaded the last cartridges: {}", descriptions.join("; "))
        };
        for note in notes {
            self.session.status = format!("{}; {note}", self.session.status);
        }
    }

    /// With no cartridge to start: the home screen when the library has carts,
    /// otherwise the cartridge prompt.
    pub(crate) fn open_home_or_prompt(&mut self) {
        self.open_library(true);
        if self.library.entries.is_empty() {
            self.library.open = false;
            self.library.startup = false;
            self.open_cart_prompt(None);
        }
    }

    /// Holds the BIOS until the prompt is answered.
    pub(crate) fn open_cart_prompt(&mut self, message: Option<String>) {
        self.session.running = false;
        self.session.status = message
            .clone()
            .unwrap_or_else(|| "Choose a cartridge to start".to_owned());
        self.session.carts.prompt = Some(CartPrompt { message });
    }

    /// Inserts `cart`, loaded from `path`, after applying a patch file found
    /// next to it (see [`crate::sibling_patch`]) and the enabled patches. Returns a
    /// note about the patch file, or about enabled patches left out.
    pub(crate) fn put_cart(&mut self, slot: usize, cart: Cart, path: &Path) -> Option<String> {
        // The library keys play time by the file as it is on disk.
        let file_crc = cart.file_crc;
        let mode = self.settings.sibling_patches;
        let (cart, note) = self.session.carts.sibling.apply(mode, slot, cart, path);
        let (cart, patch_note) = self.with_enabled_patches(cart);
        let note = match (note, patch_note) {
            (Some(a), Some(b)) => Some(format!("{a}; {b}")),
            (a, b) => a.or(b),
        };
        if let Some(system) = &mut self.session.system {
            self.session.carts.files[slot] = Some((cart.file_crc, absolute(path)));
            system.insert_cart(slot, cart);
            self.session.carts.warning = None;
            if slot == 0 {
                self.mark_played(file_crc);
            }
        }
        note
    }

    /// Loads a cartridge file into `slot` and power-cycles. Both slots remember
    /// their startup cartridge and update the recent list.
    pub(crate) fn insert_cart_file(&mut self, slot: usize, path: &Path) -> Result<(), String> {
        if self.session.system.is_none() {
            return Err("Load a BIOS before inserting a cartridge".to_owned());
        }
        let cart = Cart::load(path).map_err(|error| {
            format!("Could not load the cartridge: {}", explain::cart(path, &error))
        })?;
        let remembered = RememberedCart::new(path, cart.file_crc);
        let title = cart.title().to_owned();
        let note = self.put_cart(slot, cart, path);
        if slot == 0 {
            self.settings.remember_cart(remembered);
        } else {
            self.settings.add_recent(remembered.clone());
            self.settings.cart2 = Some(remembered);
        }
        self.save_settings();
        self.boot();
        self.session.running = true;
        self.session.status = match (slot, self.session.carts.auto_launch.is_some()) {
            (0, true) => {
                format!("Loaded {title} into slot 1; it will be launched from the BIOS menu")
            }
            (0, false) => format!(
                "Loaded {title} into slot 1; wait for the BIOS menu, then choose Emulation > Launch cartridge"
            ),
            _ => format!("Loaded {title} into slot {}", slot + 1),
        };
        if let Some(note) = note {
            self.session.status = format!("{}; {note}", self.session.status);
        }
        Ok(())
    }

    pub(crate) fn pick_cart_file(slot: usize) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title(format!("Select a Game.com cartridge for slot {}", slot + 1))
            .add_filter("Game.com cartridge", &["tgc"])
            .pick_file()
    }

    pub(crate) fn insert_cart_dialog(&mut self, slot: usize) {
        if let Some(path) = Self::pick_cart_file(slot)
            && let Err(error) = self.insert_cart_file(slot, &path)
        {
            self.notify(ToastKind::Error, error);
        }
    }

    pub(crate) fn eject_cart(&mut self, slot: usize) {
        let Some(system) = &mut self.session.system else {
            return;
        };
        if system.eject_cart(slot).is_none() {
            return;
        }
        self.session.carts.files[slot] = None;
        self.session.carts.sibling.clear(slot);
        self.session.carts.warning = None;
        if slot == 0 {
            self.library.playing = None;
        }
        // Slot 1 stays remembered as the startup cartridge; an ejected
        // slot 2 cartridge stays out on the next launch.
        if slot == 1 && self.settings.cart2.take().is_some() {
            self.save_settings();
        }
        self.boot();
        self.session.status = format!("Cartridge ejected from slot {}", slot + 1);
    }

    /// Inserts a cartridge chosen in the prompt, a recent list or by
    /// drag-and-drop into slot 1, closing the prompt on success.
    pub(crate) fn choose_startup_cart(&mut self, path: &Path) {
        match self.insert_cart_file(0, path) {
            Ok(()) => self.session.carts.prompt = None,
            Err(error) => {
                if let Some(prompt) = &mut self.session.carts.prompt {
                    prompt.message = Some(error.clone());
                }
                self.notify(ToastKind::Error, error);
            }
        }
    }

    pub(crate) fn resolve_cart_prompt(&mut self, choice: PromptChoice) {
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
                self.session.carts.prompt = None;
                self.boot();
                self.session.running = true;
                self.session.status = if forget {
                    "Started without a cartridge".to_owned()
                } else {
                    "Cartridge prompt cancelled; started without a cartridge".to_owned()
                };
            }
        }
    }

    pub(crate) fn load_bios_dialog(&mut self) {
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
            Err(error) => self.bios_failed(format!(
                "Could not load the BIOS: {}",
                explain::bios(&error, Some((&internal, &kernel)))
            )),
        }
    }

    pub(crate) fn load_bios_from_env(&mut self) {
        match load_bios_from_env() {
            Ok((bios, paths)) => self.install_bios(bios, Some(paths), "BIOS loaded; machine reset"),
            Err(error) => self.bios_failed(error),
        }
    }

    /// Asks for a folder and loads the two BIOS files found in it by size.
    pub(crate) fn load_bios_folder_dialog(&mut self) {
        if let Some(dir) = rfd::FileDialog::new()
            .set_title("Choose the folder with the BIOS files")
            .pick_folder()
        {
            self.load_bios_folder(&dir);
        }
    }

    pub(crate) fn load_bios_folder(&mut self, dir: &Path) {
        let found = Bios::find_paths_in_dir(dir).and_then(|(internal, external)| {
            Bios::load(&internal, &external).map(|bios| (bios, (internal, external)))
        });
        match found {
            Ok((bios, paths)) => self.install_bios(
                bios,
                Some(paths),
                &format!("BIOS loaded from {}", dir.display()),
            ),
            Err(error) => {
                let reason = explain::bios(&error, None);
                self.bios_failed(format!("Could not load the BIOS: {reason}"))
            }
        }
    }

    /// Reports a BIOS that could not be loaded; without a BIOS yet, the BIOS
    /// panel shows why too.
    fn bios_failed(&mut self, message: String) {
        if self.session.system.is_none() {
            self.session.bios_problem = Some(message.clone());
        }
        self.notify(ToastKind::Error, message);
    }

    /// The main window without a BIOS: what is missing, why, and the two
    /// ways to add it.
    pub(crate) fn show_bios_needed(&mut self, ui: &mut egui::Ui) {
        use crate::theme::space;
        let tokens = crate::theme::tokens(ui);
        let mut choose_files = false;
        let mut choose_folder = false;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.25).max(space::XL));
            ui.set_max_width(440.0);
            ui.heading("BIOS needed");
            ui.add_space(space::M);
            ui.label(
                "The Game.com's built-in software, its BIOS, does not come with the \
                 emulator. Choose the two BIOS files from your console (the 4 KiB internal \
                 ROM and the 256 KiB external ROM), or a folder that holds both.",
            );
            if let Some(problem) = &self.session.bios_problem
                && problem != NO_BIOS
            {
                ui.add_space(space::S);
                ui.label(egui::RichText::new(problem).color(tokens.text_weak));
            }
            ui.add_space(space::L);
            let primary = egui::Button::new(
                egui::RichText::new("Choose BIOS files…").color(tokens.on_accent),
            )
            .fill(tokens.accent);
            choose_files = ui.add(primary).on_hover_text("Pick the internal BIOS, then the external one (two dialogs)").clicked();
            ui.add_space(space::S);
            choose_folder = ui
                .button("Choose a folder…")
                .on_hover_text("A folder that holds both BIOS images")
                .clicked();
        });
        if choose_files {
            self.load_bios_dialog();
        }
        if choose_folder {
            self.load_bios_folder_dialog();
        }
    }
}
