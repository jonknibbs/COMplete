//! Groups of [`crate::DesktopApp`] state that belong together, and
//! [`ConfigFile`], a value kept in a file in the configuration directory.

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

use eframe::egui::{self, TextureHandle};

use crate::controls::{Control, KeyBindings, KeyboardState};
use crate::pacing::FramePacer;
use crate::session::{AutoLaunch, CartPrompt, CartridgeTap};
use crate::ui::FpsCounter;
use crate::{audio, rewind, state_preview};
use crate::{fullscreen, gamepad, presentation, screen_frame, typing};
use std::time::Instant;

/// The largest file read from the configuration directory. The app writes
/// these files and they stay small, so a larger one is damaged.
pub(crate) const MAX_CONFIG_FILE: u64 = 4 << 20;

/// Reads a configuration file, refusing one over [`MAX_CONFIG_FILE`]
/// without reading it. A missing file keeps its `NotFound` kind.
pub(crate) fn read_config(path: &Path) -> std::io::Result<Vec<u8>> {
    gc_core::file::read_capped(path, MAX_CONFIG_FILE).map_err(|error| match error {
        gc_core::file::ReadError::Io(error) => error,
        too_large => std::io::Error::new(std::io::ErrorKind::InvalidData, too_large.to_string()),
    })
}

/// [`read_config`] as UTF-8 text.
pub(crate) fn read_config_text(path: &Path) -> std::io::Result<String> {
    String::from_utf8(read_config(path)?)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
}

/// A value loaded from (and saved to) a file in the configuration
/// directory. It derefs to the value. `path` is an error when there is no
/// configuration directory; `error` says why the file is not in use or
/// could not be saved, for the UI.
pub(crate) struct ConfigFile<T> {
    value: T,
    pub(crate) path: Result<PathBuf, String>,
    pub(crate) error: Option<String>,
    /// Why the file on disk was not used; stays in `error` after later saves.
    load_error: Option<String>,
}

impl<T> ConfigFile<T> {
    /// Reads the file at `path` with `read`; falls back to `fallback()` when
    /// it cannot be read (or there is no path), keeping the reason in `error`.
    pub(crate) fn load(
        path: Result<PathBuf, String>,
        read: impl FnOnce(&Path) -> Result<T, String>,
        fallback: impl FnOnce() -> T,
    ) -> Self {
        let (value, error) = match &path {
            Ok(file) => match read(file) {
                Ok(value) => (value, None),
                Err(error) => (fallback(), Some(keep_bad_copy(file, error))),
            },
            Err(error) => (fallback(), Some(error.clone())),
        };
        ConfigFile {
            value,
            path,
            load_error: error.clone(),
            error,
        }
    }

    /// Records that the file loaded only in part: `message` stays shown, as
    /// a load failure does, and the file is first copied to `<file>.bad`
    /// since the next save drops what could not be read.
    pub(crate) fn loaded_in_part(&mut self, message: String) {
        let message = match &self.path {
            Ok(file) => keep_bad_copy(file, message),
            Err(_) => message,
        };
        self.load_error = Some(message.clone());
        self.error = Some(message);
    }

    /// Writes the value with `write`; a failure, described by `failed`, is
    /// kept in `error`. Without a path, `error` becomes the path's error.
    pub(crate) fn store(
        &mut self,
        write: impl FnOnce(&T, &Path) -> std::io::Result<()>,
        failed: impl FnOnce(&Path, std::io::Error) -> String,
    ) {
        self.error = match &self.path {
            Ok(path) => write(&self.value, path)
                .err()
                .map(|error| failed(path, error))
                .or_else(|| self.load_error.clone()),
            Err(error) => Some(error.clone()),
        };
    }
}

/// The next save overwrites a file that failed to load with defaults: copy
/// it to `<file>.bad` first so the user's settings can be recovered.
fn keep_bad_copy(file: &Path, error: String) -> String {
    if !file.exists() {
        return error;
    }
    // An earlier copy is never overwritten: the next free `.bad`, `.bad2`, …
    // is used, unless one already holds this very file.
    let contents = read_config(file).ok();
    let mut number = 1;
    let bad = loop {
        let mut name = file.as_os_str().to_owned();
        name.push(if number == 1 {
            ".bad".to_owned()
        } else {
            format!(".bad{number}")
        });
        let bad = PathBuf::from(name);
        if !bad.exists() {
            break bad;
        }
        if contents.is_some() && read_config(&bad).ok() == contents {
            return format!("{error} The file was kept as {}.", bad.display());
        }
        number += 1;
    };
    match std::fs::copy(file, &bad) {
        Ok(_) => format!("{error} The file was kept as {}.", bad.display()),
        Err(copy) => {
            format!("{error} It could not be copied aside ({copy}) and will be overwritten.")
        }
    }
}

impl<T> Deref for ConfigFile<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for ConfigFile<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

/// The host audio device and the user's sound options.
pub(crate) struct AudioState {
    pub(crate) output: Option<audio::AudioOutput>,
    pub(crate) error: Option<String>,
    pub(crate) muted: bool,
    pub(crate) volume: f32,
}

impl Default for AudioState {
    fn default() -> Self {
        AudioState {
            output: None,
            error: None,
            muted: false,
            volume: 0.5,
        }
    }
}

/// Save-state slots, the slot preview and the rewind buffer.
pub(crate) struct SaveStates {
    pub(crate) dir: Result<PathBuf, String>,
    pub(crate) slot: u8,
    pub(crate) preview: Option<(PathBuf, Result<Option<state_preview::Preview>, String>)>,
    pub(crate) preview_texture: Option<TextureHandle>,
    /// Recent in-memory snapshots for rewinding.
    pub(crate) rewind: rewind::RewindBuffer,
    /// Set while the rewind key is held.
    pub(crate) rewind_hold: Option<rewind::Hold>,
}

impl SaveStates {
    pub(crate) fn new(dir: Result<PathBuf, String>) -> Self {
        SaveStates {
            dir,
            slot: 1,
            preview: None,
            preview_texture: None,
            rewind: rewind::RewindBuffer::default(),
            rewind_hold: None,
        }
    }
}

/// The settings and the session borrowed together, for code that needs
/// both, such as the setting widgets and the options they change: a window
/// takes this instead of the whole app, so the app's other parts stay free.
pub(crate) struct SettingsContext<'a> {
    pub(crate) settings: &'a mut ConfigFile<crate::settings::DesktopSettings>,
    pub(crate) session: &'a mut Session,
}

/// The emulated machine and what runs it: the cartridges and where they came
/// from, save states, battery RAM, audio, the frame clocks and the status line.
pub(crate) struct Session {
    pub(crate) system: Option<gc_core::System>,
    pub(crate) running: bool,
    pub(crate) carts: CartSlots,
    pub(crate) states: SaveStates,
    /// The console's battery-backed RAM file.
    pub(crate) battery: crate::battery::BatteryRam,
    pub(crate) audio: AudioState,
    /// When the next emulated frame runs.
    pub(crate) pacing: FramePacer,
    /// Fast-forward and slow motion.
    pub(crate) speed: crate::speed::GameSpeed,
    pub(crate) emu_fps: FpsCounter,
    pub(crate) status: String,
    pub(crate) cartridge_tap: CartridgeTap,
    pub(crate) cheats: ConfigFile<Vec<crate::DesktopCheat>>,
    /// The built-in patches plus those in `patches/*.toml` beside the settings.
    pub(crate) patch_set: gc_enhance::patches::PatchSet,
    /// Why the patch definition files were not loaded.
    pub(crate) patch_files_error: Option<String>,
    /// Why the BIOS files last chosen did not load, for the BIOS panel and
    /// the welcome guide.
    pub(crate) bios_problem: Option<String>,
    /// Emulation was paused because the window lost focus.
    pub(crate) auto_paused: bool,
    /// Since when (egui input time) none of the app's windows has had focus.
    pub(crate) unfocused_since: Option<f64>,
}

/// Keyboard, controllers and stylus: the bindings, what is held, and where
/// input goes.
pub(crate) struct Input {
    pub(crate) controls: ControlsState,
    /// Game controllers; none in tests.
    pub(crate) gamepads: crate::gamepad::Gamepads,
    /// The stylus cursor the right stick moves.
    pub(crate) pad_cursor: crate::gamepad::PadCursor,
    /// Whether pad input reaches the console this frame (set while reading
    /// the keyboard).
    pub(crate) pad_input_allowed: bool,
    /// Whether the console's stylus is down from a pad tap, not the mouse.
    pub(crate) pad_touching: bool,
    /// Text typed into the cartridge's on-screen keyboard.
    pub(crate) typing: crate::typing::Typing,
    /// The current mouse press must not touch the screen: it began off the
    /// screen, on something drawn over it, or while a menu was open.
    pub(crate) stylus_press_blocked: bool,
}

/// The screen picture and how it is laid out: the texture, the picture
/// adjustment, the layout animation, fullscreen and the bars drawn over it.
pub(crate) struct Display {
    pub(crate) screen: Option<TextureHandle>,
    /// Applies the picture adjustment and filter to each shown frame.
    pub(crate) presenter: crate::presentation::Presenter,
    /// Mixes the last two frames when frame blending is on.
    pub(crate) blend: crate::frame_blend::FrameBlend,
    /// Eases the screen into a new layout.
    pub(crate) screen_move: crate::screen_frame::ScreenMove,
    pub(crate) screen_rect: Option<egui::Rect>,
    pub(crate) ui_fps: FpsCounter,
    pub(crate) fullscreen: crate::fullscreen::Fullscreen,
    /// How the menu and status bars are drawn this frame.
    pub(crate) chrome: crate::fullscreen::Chrome,
}

impl Session {
    pub(crate) fn new(
        system: Option<gc_core::System>,
        status: String,
        states_dir: Result<PathBuf, String>,
        battery: crate::battery::BatteryRam,
        cheats: ConfigFile<Vec<crate::DesktopCheat>>,
        settings: &crate::settings::DesktopSettings,
    ) -> Self {
        let running = system.is_some();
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
            running,
            pacing: FramePacer::new(Instant::now()),
            speed: crate::speed::GameSpeed::default(),
            status,
            cartridge_tap: CartridgeTap::default(),
            emu_fps: FpsCounter::new(Instant::now()),
            states: SaveStates::new(states_dir),
            battery,
            cheats,
            patch_set: Default::default(),
            patch_files_error: None,
            bios_problem: None,
            auto_paused: false,
            unfocused_since: None,
        }
    }
}

impl Display {
    pub(crate) fn new() -> Self {
        Self {
            screen: None,
            presenter: presentation::Presenter::default(),
            blend: crate::frame_blend::FrameBlend::default(),
            screen_move: screen_frame::ScreenMove::default(),
            screen_rect: None,
            ui_fps: FpsCounter::new(Instant::now()),
            fullscreen: fullscreen::Fullscreen::default(),
            chrome: fullscreen::Chrome::Docked,
        }
    }
}

impl Input {
    pub(crate) fn new(
        bindings: ConfigFile<KeyBindings>,
        pad: ConfigFile<crate::gamepad::PadBindings>,
        global_path: Result<PathBuf, String>,
    ) -> Self {
        let bindings_path = global_path;
        Self {
            gamepads: gamepad::Gamepads::default(),
            pad_cursor: gamepad::PadCursor::default(),
            pad_input_allowed: false,
            pad_touching: false,
            typing: typing::Typing::default(),
            stylus_press_blocked: false,
            controls: ControlsState {
                bindings,
                pad,
                keyboard: KeyboardState::default(),
                open: false,
                rebinding: None,
                rebinding_pad: None,
                pad_wait_from: 0,
                notice: String::new(),
                global_path: bindings_path,
                cart: None,
                profile: false,
            },
        }
    }
}

/// Which cartridges are in the slots and how they got there: the startup
/// choice, prompts, the files they came from and the boot-into-game launch.
#[derive(Default)]
pub(crate) struct CartSlots {
    /// The startup cartridge has not been chosen yet; happens once a BIOS is available.
    pub(crate) startup_pending: bool,
    pub(crate) command_line: Option<PathBuf>,
    pub(crate) prompt: Option<CartPrompt>,
    /// File each slot's cartridge was loaded from, with its CRC32.
    pub(crate) files: [Option<(u32, PathBuf)>; 2],
    pub(crate) warning: Option<String>,
    pub(crate) auto_launch: Option<AutoLaunch>,
    /// Boot into game: run the BIOS boot and auto-launch unthrottled and
    /// silent while `auto_launch` is armed.
    pub(crate) fast_launch: bool,
    /// Patch files found beside the inserted cartridges.
    pub(crate) sibling: crate::sibling_patch::SiblingPatches,
}

impl CartSlots {
    /// Stops an auto-launch or Boot into game in progress; `system`
    /// carries on from where it is, as the BIOS would by itself.
    pub(crate) fn cancel_launch(&mut self, system: Option<&mut gc_core::System>) {
        match system {
            Some(system) => self.end_auto_launch(system),
            None => self.auto_launch = None,
        }
        self.fast_launch = false;
    }

    /// Drops the auto-launch, ending its direct launch if it has one (the
    /// hand-over to the cartridge, or the launch is abandoned).
    pub(crate) fn end_auto_launch(&mut self, system: &mut gc_core::System) {
        if let Some(mut auto) = self.auto_launch.take() {
            auto.release(system);
        }
    }
}

/// Keyboard and controller bindings, the keys held and the Controls window.
pub(crate) struct ControlsState {
    pub(crate) bindings: ConfigFile<KeyBindings>,
    /// Controller buttons (`gamepad.txt`).
    pub(crate) pad: ConfigFile<crate::gamepad::PadBindings>,
    pub(crate) keyboard: KeyboardState,
    pub(crate) open: bool,
    pub(crate) rebinding: Option<Control>,
    /// The control waiting for a controller button.
    pub(crate) rebinding_pad: Option<Control>,
    /// The UI pass the wait began in; presses from that pass do not count.
    pub(crate) pad_wait_from: u64,
    pub(crate) notice: String,
    /// The usual `controls.txt`, used when the game has no profile.
    pub(crate) global_path: Result<PathBuf, String>,
    /// The inserted cartridge the bindings were chosen for: the CRC-32 of
    /// its unpatched file and its title.
    pub(crate) cart: Option<(u32, String)>,
    /// Whether the bindings in use are that cartridge's own profile.
    pub(crate) profile: bool,
}

/// The debugging tools: breakpoint entry and the Memory, Graphics and CPU
/// Profiler windows.
#[derive(Default)]
pub(crate) struct Debugger {
    pub(crate) breakpoint_input: String,
    pub(crate) memory: crate::MemoryViewer,
    pub(crate) graphics: crate::graphics_viewer::GraphicsViewer,
    pub(crate) cpu: crate::cpu_window::CpuWindow,
}
