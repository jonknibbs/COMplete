//! Machine session: BIOS install and boot, cartridge slots and the insert
//! prompt, auto-launch from the BIOS menu, and save-state slots.

use super::*;
use gc_core::presentation::FrameOwner;

mod states;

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

/// Frames after power-on by which a BIOS sent straight to its cartridge
/// launch has handed over (it does at about frame 310, later after its
/// keep-data prompt). Past this it is showing something that waits for the
/// player: its two-cartridge chooser, or its menu when no cart can run.
pub(crate) const DIRECT_LAUNCH_FRAMES: u64 = 720;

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
    /// A direct launch ended on a BIOS screen that waits for the player.
    LeftToBios,
}

/// Frames after a warm power-on during which auto-launch holds A to answer
/// the BIOS "DATA FOUND.. PRESS A TO KEEP" prompt.
pub(crate) const KEEP_DATA_FRAMES: std::ops::Range<u64> = 60..120;

/// Runs the cartridge tap once the BIOS menu should be up, retrying until
/// cartridge code is seen running. With [`Self::direct`], the original BIOS
/// and the open BIOS launch the cartridge by themselves, with no tap.
#[derive(Debug)]
pub(crate) struct AutoLaunch {
    pub(crate) next_attempt_frame: u64,
    pub(crate) attempts: u8,
    /// The boot is warm: answer the BIOS's keep-data prompt with A.
    pub(crate) keep_data: bool,
    keep_held: bool,
    /// The BIOS was sent straight to its cartridge launch: no tap is needed.
    /// Ended by [`Self::release`].
    direct: Option<gc_enhance::direct_launch::DirectLaunch>,
}

impl AutoLaunch {
    pub(crate) fn new() -> Self {
        Self {
            next_attempt_frame: AUTO_LAUNCH_FRAME,
            attempts: 0,
            keep_data: false,
            keep_held: false,
            direct: None,
        }
    }

    /// Auto-launch for a machine that was just powered on.
    pub(crate) fn for_boot(system: &System) -> Self {
        Self {
            keep_data: system.battery_ram() && system.battery_ram_signed(),
            ..Self::new()
        }
    }

    /// As [`Self::for_boot`], with the BIOS sent straight to its cartridge
    /// launch (no intro, no wait on the menu) if it is the original or the
    /// open BIOS; with another the tap on its menu does the launch.
    pub(crate) fn direct(system: &mut System) -> Self {
        Self {
            direct: gc_enhance::direct_launch::arm(system),
            ..Self::for_boot(system)
        }
    }

    /// Ends a direct launch, at the hand-over or when it is abandoned: the
    /// BIOS is left as the player has it.
    pub(crate) fn release(&mut self, system: &mut System) {
        if let Some(direct) = self.direct.take() {
            direct.finish(system);
        }
    }

    /// Makes `ram`, battery RAM taken during the launch, what the player has.
    pub(crate) fn put_settings_back(&self, ram: &mut battery::ExtRam) {
        if let Some(direct) = &self.direct {
            direct.put_settings_back(ram);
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
        // The BIOS handed over (a direct launch needs no tap), or its
        // Cartridge application is calling the cart after a tap.
        if system.frame_owner() == FrameOwner::Cartridge
            || (self.attempts > 0 && running_cart_code(system))
        {
            return Some(AutoLaunchEvent::Launched);
        }
        if self.direct.is_some() {
            return (system.frame() >= DIRECT_LAUNCH_FRAMES)
                .then_some(AutoLaunchEvent::LeftToBios);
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
    // Startup only comes here with a folder; File > BIOS > Load from GC_ROM_DIR may not.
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

impl crate::app_state::Session {
    /// Sets the next frame's input from the cartridge tap and auto-launch,
    /// and returns the machine to run it on.
    pub(crate) fn prepare_frame(&mut self) -> Option<&mut System> {
        let system = self.system.as_mut()?;
        self.cartridge_tap.apply(system.input_mut());
        if let Some(auto) = &mut self.carts.auto_launch {
            let frame = system.frame();
            auto.apply(frame, system.input_mut());
        }
        Some(system)
    }

    /// Emulation > Launch cartridge: selects Cartridge on the BIOS menu.
    pub(crate) fn launch_from_bios_menu(&mut self) {
        self.carts.cancel_launch(self.system.as_mut());
        self.cartridge_tap.start();
        self.running = true;
        self.pacing.restart(Instant::now());
        self.status = "Selecting Cartridge on the BIOS menu".to_owned();
    }

    /// Whether Boot into game is still fast-forwarding: until the BIOS has
    /// jumped into the cartridge and the cartridge draws the frame. (Auto-launch
    /// already counts the BIOS probing the cartridge as success, but the BIOS
    /// still plays its own cartridge animation after that.)
    pub(crate) fn fast_launching(&self) -> bool {
        self.carts.fast_launch
            && self.system.as_ref().is_some_and(|system| {
                system.frame_owner() != FrameOwner::Cartridge
                    && system.frame() < FAST_LAUNCH_FRAME_LIMIT
            })
    }

    /// Holds the BIOS until the prompt is answered.
    pub(crate) fn open_cart_prompt(&mut self, message: Option<String>) {
        self.running = false;
        self.status = message
            .clone()
            .unwrap_or_else(|| "Choose a cartridge to start".to_owned());
        self.carts.prompt = Some(CartPrompt { message });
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
            .session
            .system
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
        self.settings.configure_system(&mut system);
        let cheats = self
            .session
            .cheats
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
        if let Some(error) = &self.session.battery.load_error {
            self.session.status = format!("{}; {error}", self.session.status);
        }
    }

    /// Power-cycles the machine and arms auto-launch for a slot 1 cartridge.
    pub(crate) fn power_cycle(&mut self) {
        if let Some(audio) = &self.session.audio.output {
            self.session.audio.error = audio.clear().err();
        }
        let Some(system) = &mut self.session.system else {
            return;
        };
        // Switching off: what the batteries keep is saved first, without
        // what an unfinished direct launch changed.
        self.session.carts.end_auto_launch(system);
        if let Some(error) = self.session.battery.save(system) {
            self.toasts.push(ToastKind::Error, error);
        }
        system.power_on();
        self.web_link.unplug();
        self.modem.unplug();
        self.session.states.rewind.clear();
        self.debugger.memory.heatmap.reset();
        self.session.cartridge_tap.cancel(system.input_mut());
        let start = match system.bus().carts()[0] {
            Some(_) => self.settings.cart_start,
            None => CartStart::Menu,
        };
        self.session.carts.auto_launch = match start {
            CartStart::Menu => None,
            CartStart::Select => Some(AutoLaunch::for_boot(system)),
            CartStart::Direct => Some(AutoLaunch::direct(system)),
        };
        self.session.carts.fast_launch = start == CartStart::Direct;
        self.session.pacing.restart(Instant::now());
        // A new start belongs on the game screen, not behind the home screen.
        self.library.open = false;
        self.library.startup = false;
        self.library.resume_on_close = false;
    }

    /// Power-cycles and has the BIOS launch the slot 1 cartridge without its
    /// intro and menu, fast-forwarding silently through what is left (its
    /// start-up and cartridge animation), so play starts at the cartridge's
    /// own start.
    pub(crate) fn boot_into_game(&mut self) {
        if !self
            .session
            .system
            .as_ref()
            .is_some_and(|system| system.bus().carts()[0].is_some())
        {
            self.session.status = "Insert a cartridge into slot 1 to boot into it".to_owned();
            return;
        }
        self.boot();
        // With the startup setting, the power-on has done this already.
        if !self.session.carts.fast_launch
            && let Some(system) = &mut self.session.system
        {
            self.session.carts.end_auto_launch(system);
            self.session.carts.auto_launch = Some(AutoLaunch::direct(system));
            self.session.carts.fast_launch = true;
        }
        self.session.running = true;
        self.session.status = "Booting into the cartridge…".to_owned();
    }

    /// Runs frames unthrottled for up to `budget` while Boot into game is in
    /// progress; once the cartridge has taken over (or auto-launch gives up),
    /// normal pacing resumes from now with a clean audio buffer.
    pub(crate) fn run_fast_launch(&mut self, budget: Duration) {
        let started = Instant::now();
        while self.session.running
            && self.session.carts.sibling.question().is_none()
            && self.session.fast_launching()
            && started.elapsed() < budget
        {
            self.run_one_frame();
        }
        if self.session.carts.fast_launch && !self.session.fast_launching() {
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
            self.session.pacing.restart(Instant::now());
        }
    }

    /// Runs one emulated frame, its input already set; `user_stylus` is the
    /// player's own stylus, put back afterwards.
    pub(crate) fn emulate_frame(&mut self, user_stylus: Option<(u8, u8)>) {
        let Some(system) = &mut self.session.system else {
            return;
        };
        let previous_frame = system.frame();
        let reason = self
            .link_play
            .run_frame(system)
            .unwrap_or_else(|| system.run_frame());
        // The typist's key is held one frame at a time; the user's own
        // stylus (set once per UI update) carries on to the next frame.
        system.input_mut().stylus = user_stylus;
        self.session
            .emu_fps
            .record(system.frame().saturating_sub(previous_frame) as u32);
        if system.frame() != previous_frame {
            if self
                .session
                .cartridge_tap
                .frame_completed(system.input_mut())
                && self.session.carts.auto_launch.is_none()
            {
                self.session.status =
                    "Cartridge selection sent; if still in the BIOS menu, try again".to_owned();
            }
            let event = self
                .session
                .carts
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
                    self.session.carts.end_auto_launch(system);
                    if !self.session.carts.fast_launch {
                        self.session.status = "Cartridge launched".to_owned();
                    }
                }
                Some(AutoLaunchEvent::GaveUp) => {
                    self.session.carts.cancel_launch(Some(system));
                    self.session.status =
                        "Auto-launch did not start the cartridge; choose Emulation > Launch cartridge on the BIOS menu"
                            .to_owned();
                }
                Some(AutoLaunchEvent::LeftToBios) => {
                    self.session.carts.cancel_launch(Some(system));
                    self.session.status =
                        "The BIOS is waiting for a choice before it starts a cartridge".to_owned();
                }
                None => {}
            }
            if self.modem.open {
                self.modem.frame_completed(system);
            } else if !self.link_play.connected() {
                // The Web Link PC, or no cable.
                self.web_link.frame_completed(system);
            }
            let cart = self.session.carts.files[0]
                .as_ref()
                .map(|(_, path)| path.as_path());
            self.debugger.cpu.frame_completed(system, cart);
            if system.frame() % battery::SAVE_EVERY_FRAMES == 0
                && let Some(error) = self.session.battery.save(system)
            {
                self.toasts.push(ToastKind::Error, error);
            }
            self.session.capture_rewind();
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
                        format!(
                            "Could not load the cartridge: {}",
                            explain::cart(path, &error)
                        )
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
                    self.session.open_cart_prompt(Some(message));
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
            self.session.open_cart_prompt(None);
        }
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
                self.library.mark_played(file_crc);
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
            format!(
                "Could not load the cartridge: {}",
                explain::cart(path, &error)
            )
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
            (0, true) if self.session.carts.fast_launch => {
                format!("Loaded {title} into slot 1; booting into it…")
            }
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
            choose_files = ui
                .add(primary)
                .on_hover_text("Pick the internal BIOS, then the external one (two dialogs)")
                .clicked();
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
