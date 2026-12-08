//! Desktop startup settings: remembered BIOS paths, the startup cartridges and
//! the recently used cartridge list.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gc_core::Cart;
use gc_core::cart::CartError;
use gc_core::patches::Patch;
use gc_core::system::{OVERCLOCK_MAX, OVERCLOCK_MIN, OVERCLOCK_STOCK};
use gc_host::audio_output::OutputProfile;

use crate::palettes::{self, Palette};
use crate::presentation::{Ghosting, PictureAdjust, ScreenFilter};
use crate::sibling_patch::SiblingPatchMode;
use crate::theme::ThemeChoice;
use crate::ui::ScreenScaling;

pub(crate) const FILE_NAME: &str = "desktop.txt";
pub(crate) const MAX_RECENT: usize = 8;

/// A cartridge file and the CRC32 it had when it was chosen.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RememberedCart {
    pub path: PathBuf,
    pub crc: u32,
}

impl RememberedCart {
    pub(crate) fn new(path: &Path, crc: u32) -> Self {
        Self {
            path: std::path::absolute(path).unwrap_or_else(|_| path.to_owned()),
            crc,
        }
    }

    pub(crate) fn file_name(&self) -> String {
        self.path.file_name().map_or_else(
            || self.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    /// Loads the file, requiring it to still have the remembered CRC32.
    pub(crate) fn load_verified(&self) -> Result<Cart, String> {
        let path = self.path.display();
        let cart = match Cart::load(&self.path) {
            Ok(cart) => cart,
            Err(CartError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                return Err(format!("The remembered cartridge {path} was not found."));
            }
            Err(CartError::Io(error)) => {
                return Err(format!(
                    "The remembered cartridge {path} could not be read: {error}."
                ));
            }
            Err(error) => {
                return Err(format!(
                    "The remembered cartridge {path} is not a valid cartridge: {error}."
                ));
            }
        };
        if cart.file_crc != self.crc {
            return Err(format!(
                "The remembered cartridge {path} has changed (CRC32 {:08X}, expected {:08X}).",
                cart.file_crc, self.crc
            ));
        }
        Ok(cart)
    }
}

/// Volume when none is saved, in percent.
pub(crate) const DEFAULT_VOLUME: u8 = 50;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DesktopSettings {
    /// Internal and external BIOS files last loaded.
    pub bios: Option<(PathBuf, PathBuf)>,
    /// Cartridge inserted into slot 1 at startup.
    pub cart: Option<RememberedCart>,
    /// Cartridge inserted into slot 2 at startup.
    pub cart2: Option<RememberedCart>,
    /// Most recently used first.
    pub recent: Vec<RememberedCart>,
    pub auto_load: bool,
    pub auto_launch: bool,
    pub show_touch_grid: bool,
    /// Type on the cart's on-screen keyboard with the PC keyboard (F8).
    pub keyboard_typing: bool,
    pub bios_colour: bool,
    pub disable_auto_power_off: bool,
    /// Patch ids switched away from their built-in default. Ids of patches
    /// this build does not know are kept so newer settings survive.
    pub patches: BTreeMap<String, bool>,
    /// CPU speed in percent of stock (see `System::set_overclock`).
    pub overclock: u32,
    /// Whether DMA transfers take their estimated hardware time (see
    /// `System::set_dma_timing`), so games run at real-hardware speed.
    pub dma_timing: bool,
    /// Fade in direct-DAC sample starts, which otherwise pop as on hardware
    /// (see `Audio::set_smooth_sample_starts`).
    pub smooth_sample_starts: bool,
    /// Host output stage for playback (see `gc_host::audio_output`).
    pub audio_profile: OutputProfile,
    /// System -> Audio -> Mute.
    pub muted: bool,
    /// System -> Audio -> Volume, in percent (0-100).
    pub volume: u8,
    /// Global switch for colour packs (View -> Colour Packs).
    pub colour_packs: bool,
    /// Per-cartridge (original CRC32) deviations from the default pack
    /// `colour-packs/<CRC>.gcpack`. Unknown CRCs are kept.
    pub colour_pack_choices: BTreeMap<u32, PackChoice>,
    /// Name of the palette plain frames are shown in (View -> Palette).
    pub palette: String,
    /// Palettes the user made, in the order they were added.
    pub custom_palettes: Vec<Palette>,
    /// View -> Theme.
    pub theme: ThemeChoice,
    /// Preferences > General: patch files found beside a cartridge.
    pub sibling_patches: SiblingPatchMode,
    /// Tools -> Developer mode: the debugger panel, cartridge slots, run
    /// controls and inspection tools.
    pub developer_mode: bool,
    /// Video -> Scaling: how the screen fills the window.
    pub scaling: ScreenScaling,
    /// Video -> Filter: how console pixels are smoothed when scaled.
    pub screen_filter: ScreenFilter,
    /// Video -> Picture: brightness, contrast and gamma of the shown screen.
    pub picture: PictureAdjust,
    /// Video -> LCD effects -> Pixel grid.
    pub lcd_grid: bool,
    /// Video -> LCD effects: ghosting.
    pub lcd_ghosting: Ghosting,
    /// Video -> Device frame: draw a handheld around the screen.
    pub device_frame: bool,
    /// Video -> Smooth transitions: crossfade changes of look and resets,
    /// and ease the screen into a new layout.
    pub transitions: bool,
    /// Emulation -> Pause in background.
    pub pause_in_background: bool,
    /// A cartridge opened while the app runs goes to the running window
    /// instead of starting another (see `instance`). Read at startup.
    pub single_window: bool,
    /// The folder File -> Game library shows; when unset, the startup or
    /// most recent cartridge's folder.
    pub library_folder: Option<PathBuf>,
    /// The first-run welcome has been seen. A settings file from before it
    /// existed counts as seen, so only new users get it.
    pub welcome_done: bool,
    /// Lines whose key this build does not know (from a newer build, say),
    /// written back as they were so going back to that build keeps them. A
    /// known key whose value this build rejects is not kept.
    pub unknown_lines: Vec<String>,
}

/// How a cartridge's colour pack differs from the default: turned off,
/// kept somewhere other than `colour-packs/<CRC>.gcpack`, or both.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PackChoice {
    pub off: bool,
    pub path: Option<PathBuf>,
}

impl Default for DesktopSettings {
    fn default() -> Self {
        Self {
            bios: None,
            cart: None,
            cart2: None,
            recent: Vec::new(),
            auto_load: true,
            auto_launch: false,
            show_touch_grid: false,
            keyboard_typing: false,
            bios_colour: false,
            disable_auto_power_off: false,
            patches: BTreeMap::new(),
            overclock: OVERCLOCK_STOCK,
            dma_timing: true,
            smooth_sample_starts: true,
            audio_profile: OutputProfile::Accurate,
            muted: false,
            volume: DEFAULT_VOLUME,
            colour_packs: true,
            colour_pack_choices: BTreeMap::new(),
            palette: palettes::DEFAULT_NAME.to_owned(),
            custom_palettes: Vec::new(),
            theme: ThemeChoice::System,
            sibling_patches: SiblingPatchMode::Apply,
            developer_mode: false,
            scaling: ScreenScaling::Fit,
            screen_filter: ScreenFilter::Pixels,
            picture: PictureAdjust::NEUTRAL,
            lcd_grid: false,
            lcd_ghosting: Ghosting::Off,
            device_frame: false,
            transitions: true,
            pause_in_background: false,
            single_window: true,
            library_folder: None,
            welcome_done: false,
            unknown_lines: Vec::new(),
        }
    }
}

impl DesktopSettings {
    /// The folder the game library shows: the one chosen, else the startup
    /// or most recent cartridge's folder.
    pub(crate) fn games_folder(&self) -> Option<PathBuf> {
        self.library_folder.clone().or_else(|| {
            self.cart
                .iter()
                .chain(&self.recent)
                .find_map(|cart| cart.path.parent().map(Path::to_path_buf))
        })
    }

    /// The colours of the chosen palette.
    pub(crate) fn lcd_pens(&self) -> gc_core::presentation::LcdPens {
        palettes::resolve(&self.palette, &self.custom_palettes)
    }

    pub(crate) fn patch_enabled(&self, patch: &Patch) -> bool {
        self.patches
            .get(patch.id)
            .copied()
            .unwrap_or(patch.default_enabled)
    }

    pub(crate) fn set_patch(&mut self, patch: &Patch, enabled: bool) {
        if enabled == patch.default_enabled {
            self.patches.remove(patch.id);
        } else {
            self.patches.insert(patch.id.to_owned(), enabled);
        }
    }
    /// Directory of the default per-cartridge colour packs.
    pub(crate) fn colour_pack_dir(settings_path: &Path) -> PathBuf {
        settings_path
            .parent()
            .unwrap_or(Path::new("."))
            .join("colour-packs")
    }

    /// Default pack file of a cartridge.
    pub(crate) fn default_colour_pack(settings_path: &Path, crc: u32) -> PathBuf {
        Self::colour_pack_dir(settings_path).join(format!("{crc:08X}.gcpack"))
    }

    /// The pack file a cartridge loads and saves, whether or not packs are on.
    pub(crate) fn colour_pack_file(&self, settings_path: &Path, crc: u32) -> PathBuf {
        self.colour_pack_choices
            .get(&crc)
            .and_then(|choice| choice.path.clone())
            .unwrap_or_else(|| Self::default_colour_pack(settings_path, crc))
    }

    pub(crate) fn colour_pack_enabled(&self, crc: u32) -> bool {
        !self.colour_pack_choices.get(&crc).is_some_and(|c| c.off)
    }

    fn update_choice(&mut self, crc: u32, change: impl FnOnce(&mut PackChoice)) {
        let mut choice = self.colour_pack_choices.remove(&crc).unwrap_or_default();
        change(&mut choice);
        if choice != PackChoice::default() {
            self.colour_pack_choices.insert(crc, choice);
        }
    }

    /// Turns a cartridge's pack on or off; its location is kept either way.
    pub(crate) fn set_colour_pack_enabled(&mut self, crc: u32, enabled: bool) {
        self.update_choice(crc, |choice| choice.off = !enabled);
    }

    /// Records where a cartridge's pack lives; the default path is implied.
    pub(crate) fn set_colour_pack_path(&mut self, settings_path: &Path, crc: u32, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        let default = Self::default_colour_pack(settings_path, crc);
        let default = std::path::absolute(&default).unwrap_or(default);
        self.update_choice(crc, |choice| {
            choice.path = (path != default).then_some(path)
        });
    }

    /// Makes `cart` the startup cartridge and the most recent entry.
    pub(crate) fn remember_cart(&mut self, cart: RememberedCart) {
        self.add_recent(cart.clone());
        self.cart = Some(cart);
    }

    pub(crate) fn add_recent(&mut self, cart: RememberedCart) {
        self.recent.retain(|entry| entry.path != cart.path);
        self.recent.insert(0, cart);
        self.recent.truncate(MAX_RECENT);
    }

    /// `load_reporting`, failing on the first skipped line, so tests that
    /// read back a save also check that every line written can be read.
    #[cfg(test)]
    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        let (settings, skipped) = Self::load_reporting(path)?;
        match skipped.into_iter().next() {
            Some(error) => Err(error),
            None => Ok(settings),
        }
    }

    /// Like `load`, with a description of each line that was skipped (its
    /// setting keeps its default).
    pub(crate) fn load_reporting(path: &Path) -> Result<(Self, Vec<String>), String> {
        match fs::read_to_string(path) {
            Ok(contents) => Self::read(&contents).map_err(|error| {
                format!("Invalid desktop settings in {}: {error}", path.display())
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Ok((Self::default(), Vec::new()))
            }
            Err(error) => Err(format!(
                "Could not read desktop settings from {}: {error}",
                path.display()
            )),
        }
    }

    pub(crate) fn save(&self, path: &Path) -> io::Result<()> {
        write_atomic(path, self.serialize().as_bytes())
    }

    /// `read`, failing on the first skipped line.
    #[cfg(test)]
    fn parse(contents: &str) -> Result<Self, String> {
        let (settings, skipped) = Self::read(contents)?;
        match skipped.into_iter().next() {
            Some(error) => Err(error),
            None => Ok(settings),
        }
    }

    /// Reads a settings file line by line, so one bad line costs only its
    /// own setting: it is skipped (and described in the list returned) and
    /// the rest still apply. Keys this build does not know are kept in
    /// `unknown_lines`. Only a missing or unknown version fails the file.
    fn read(contents: &str) -> Result<(Self, Vec<String>), String> {
        let mut settings = Self {
            welcome_done: true,
            ..Self::default()
        };
        let mut skipped = Vec::new();
        let mut seen_version = false;
        let mut internal = None;
        let mut external = None;
        for (index, line) in contents.lines().enumerate() {
            let line_no = index + 1;
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let Some((name, value)) = line.split_once('=') else {
                skipped.push(format!("line {line_no} must contain '='"));
                continue;
            };
            if name.trim() == "version" {
                if seen_version || value.trim() != "1" {
                    return Err(format!("line {line_no} has an invalid version"));
                }
                seen_version = true;
                continue;
            }
            if let Err(error) = settings.read_line(
                line,
                name.trim(),
                value,
                line_no,
                &mut internal,
                &mut external,
            ) {
                skipped.push(error);
            }
        }
        if !seen_version {
            return Err("missing settings version".to_owned());
        }
        settings.bios = match (internal, external) {
            (Some(internal), Some(external)) => Some((internal, external)),
            (None, None) => None,
            _ => {
                skipped.push("both BIOS paths must be given".to_owned());
                None
            }
        };
        Ok((settings, skipped))
    }

    /// Applies one `name=value` line (other than the version).
    fn read_line(
        &mut self,
        line: &str,
        name: &str,
        value: &str,
        line_no: usize,
        internal: &mut Option<PathBuf>,
        external: &mut Option<PathBuf>,
    ) -> Result<(), String> {
        let settings = self;
        let flag = |value: &str| match value.trim() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(format!("line {line_no} must be true or false")),
        };
        let path = |value: &str| {
            if value.is_empty() {
                Err(format!("line {line_no} has an empty path"))
            } else {
                Ok(PathBuf::from(value))
            }
        };
        match name {
            "auto_load" => settings.auto_load = flag(value)?,
            "auto_launch" => settings.auto_launch = flag(value)?,
            "show_touch_grid" => settings.show_touch_grid = flag(value)?,
            "keyboard_typing" => settings.keyboard_typing = flag(value)?,
            // `bios_color` is the spelling settings files used before 2026-12-05.
            "bios_colour" | "bios_color" => settings.bios_colour = flag(value)?,
            "disable_auto_power_off" => settings.disable_auto_power_off = flag(value)?,
            "dma_timing" => settings.dma_timing = flag(value)?,
            "smooth_sample_starts" => settings.smooth_sample_starts = flag(value)?,
            "muted" => settings.muted = flag(value)?,
            "developer_mode" => settings.developer_mode = flag(value)?,
            "pause_in_background" => settings.pause_in_background = flag(value)?,
            "single_window" => settings.single_window = flag(value)?,
            "library_folder" => settings.library_folder = Some(path(value)?),
            "scaling" => {
                settings.scaling = ScreenScaling::from_id(value.trim()).ok_or_else(|| {
                    format!("line {line_no} scaling must be fit, integer or stretch")
                })?;
            }
            "screen_filter" => {
                settings.screen_filter = ScreenFilter::from_id(value.trim()).ok_or_else(|| {
                    format!(
                        "line {line_no} screen_filter must be pixels, sharp-bilinear, \
                             soft or smooth-edges"
                    )
                })?;
            }
            "lcd_grid" => settings.lcd_grid = flag(value)?,
            "device_frame" => settings.device_frame = flag(value)?,
            "transitions" => settings.transitions = flag(value)?,
            "welcome_done" => settings.welcome_done = flag(value)?,
            "lcd_ghosting" => {
                settings.lcd_ghosting = Ghosting::from_id(value.trim()).ok_or_else(|| {
                    format!("line {line_no} lcd_ghosting must be off, subtle or hardware")
                })?;
            }
            "brightness" => {
                settings.picture.brightness = value
                    .trim()
                    .parse::<i8>()
                    .ok()
                    .filter(|v| PictureAdjust::BRIGHTNESS.contains(v))
                    .ok_or_else(|| format!("line {line_no} brightness must be -50 to 50"))?;
            }
            "contrast" => {
                settings.picture.contrast = value
                    .trim()
                    .parse::<u8>()
                    .ok()
                    .filter(|v| PictureAdjust::CONTRAST.contains(v))
                    .ok_or_else(|| format!("line {line_no} contrast must be 50 to 150"))?;
            }
            "gamma" => {
                settings.picture.gamma = value
                    .trim()
                    .parse::<u8>()
                    .ok()
                    .filter(|v| PictureAdjust::GAMMA.contains(v))
                    .ok_or_else(|| format!("line {line_no} gamma must be 50 to 200"))?;
            }
            "sibling_patches" => {
                settings.sibling_patches = SiblingPatchMode::from_id(value.trim()).ok_or_else(
                    || format!("line {line_no} sibling_patches must be apply, ask or ignore"),
                )?;
            }
            "theme" => {
                settings.theme = ThemeChoice::from_id(value.trim())
                    .ok_or_else(|| format!("line {line_no} theme must be system, dark or light"))?;
            }
            "volume" => {
                settings.volume = value
                    .trim()
                    .parse::<u8>()
                    .ok()
                    .filter(|&v| v <= 100)
                    .ok_or_else(|| format!("line {line_no} volume must be 0 to 100"))?;
            }
            "audio_profile" => {
                settings.audio_profile = OutputProfile::parse(value.trim())
                    .ok_or_else(|| format!("line {line_no} must be accurate, speaker or clean"))?;
            }
            "colour_packs" => settings.colour_packs = flag(value)?,
            "palette" => {
                let name = value.trim();
                if name.is_empty() {
                    return Err(format!("line {line_no} has an empty palette name"));
                }
                settings.palette = name.to_owned();
            }
            "custom_palette" => {
                let palette =
                    Palette::parse(value).map_err(|error| format!("line {line_no} {error}"))?;
                if palettes::BUILT_IN
                    .iter()
                    .any(|(name, _)| *name == palette.name)
                    || settings
                        .custom_palettes
                        .iter()
                        .any(|p| p.name == palette.name)
                {
                    return Err(format!(
                        "line {line_no} reuses the palette name '{}'",
                        palette.name
                    ));
                }
                settings.custom_palettes.push(palette);
            }
            "colour_pack" => {
                let (crc, choice) = value
                    .trim()
                    .split_once(' ')
                    .ok_or_else(|| format!("line {line_no} must be '<CRC32> off|<path>'"))?;
                let crc = u32::from_str_radix(crc, 16)
                    .ok()
                    .filter(|_| crc.len() == 8)
                    .ok_or_else(|| format!("line {line_no} has an invalid CRC32 '{crc}'"))?;
                let choice = match choice.trim() {
                    "off" => PackChoice {
                        off: true,
                        path: None,
                    },
                    other => match other.strip_prefix("off ") {
                        Some(path) => PackChoice {
                            off: true,
                            path: Some(path_value(path.trim(), line_no)?),
                        },
                        None => PackChoice {
                            off: false,
                            path: Some(path_value(other, line_no)?),
                        },
                    },
                };
                settings.colour_pack_choices.insert(crc, choice);
            }
            "patch" => {
                let (id, on) = value
                    .trim()
                    .split_once(' ')
                    .filter(|(id, _)| !id.is_empty())
                    .ok_or_else(|| format!("line {line_no} must be '<patch id> true|false'"))?;
                settings.patches.insert(id.to_owned(), flag(on)?);
            }
            "overclock" => {
                settings.overclock = value
                    .trim()
                    .parse()
                    .ok()
                    .filter(|p| (OVERCLOCK_MIN..=OVERCLOCK_MAX).contains(p))
                    .ok_or_else(|| {
                        format!(
                            "line {line_no} must be a percentage from {OVERCLOCK_MIN} to {OVERCLOCK_MAX}"
                        )
                    })?;
            }
            "bios_internal" => *internal = Some(path(value)?),
            "bios_external" => *external = Some(path(value)?),
            "cart" => settings.cart = Some(parse_cart(value, line_no)?),
            "cart2" => settings.cart2 = Some(parse_cart(value, line_no)?),
            "recent" => {
                let cart = parse_cart(value, line_no)?;
                if settings.recent.len() < MAX_RECENT
                    && !settings.recent.iter().any(|entry| entry.path == cart.path)
                {
                    settings.recent.push(cart);
                }
            }
            _ => settings.unknown_lines.push(line.to_owned()),
        }
        Ok(())
    }

    /// Paths that cannot be stored on one line of UTF-8 are left out.
    fn serialize(&self) -> String {
        let mut out = String::from("# Game.com desktop settings\nversion=1\n");
        out.push_str(&format!("auto_load={}\n", self.auto_load));
        out.push_str(&format!("auto_launch={}\n", self.auto_launch));
        out.push_str(&format!("show_touch_grid={}\n", self.show_touch_grid));
        if self.keyboard_typing {
            out.push_str("keyboard_typing=true\n");
        }
        if self.bios_colour {
            out.push_str("bios_colour=true\n");
        }
        if self.disable_auto_power_off {
            out.push_str("disable_auto_power_off=true\n");
        }
        out.push_str(&format!("dma_timing={}\n", self.dma_timing));
        if !self.smooth_sample_starts {
            out.push_str("smooth_sample_starts=false\n");
        }
        if self.audio_profile != OutputProfile::Accurate {
            out.push_str(&format!("audio_profile={}\n", self.audio_profile.id()));
        }
        if self.muted {
            out.push_str("muted=true\n");
        }
        if self.volume != DEFAULT_VOLUME {
            out.push_str(&format!("volume={}\n", self.volume));
        }
        if !self.colour_packs {
            out.push_str("colour_packs=false\n");
        }
        if let Some(folder) = self.library_folder.as_deref().and_then(storable) {
            out.push_str("library_folder=");
            out.push_str(folder);
            out.push('\n');
        }
        if self.pause_in_background {
            out.push_str("pause_in_background=true\n");
        }
        if !self.single_window {
            out.push_str("single_window=false\n");
        }
        if !self.welcome_done {
            out.push_str("welcome_done=false\n");
        }
        if self.developer_mode {
            out.push_str("developer_mode=true\n");
        }
        if self.scaling != ScreenScaling::Fit {
            out.push_str(&format!("scaling={}\n", self.scaling.id()));
        }
        if self.screen_filter != ScreenFilter::Pixels {
            out.push_str(&format!("screen_filter={}\n", self.screen_filter.id()));
        }
        if self.lcd_grid {
            out.push_str("lcd_grid=true\n");
        }
        if self.device_frame {
            out.push_str("device_frame=true\n");
        }
        if !self.transitions {
            out.push_str("transitions=false\n");
        }
        if self.lcd_ghosting != Ghosting::Off {
            out.push_str(&format!("lcd_ghosting={}\n", self.lcd_ghosting.id()));
        }
        let picture = self.picture;
        if picture.brightness != PictureAdjust::NEUTRAL.brightness {
            out.push_str(&format!("brightness={}\n", picture.brightness));
        }
        if picture.contrast != PictureAdjust::NEUTRAL.contrast {
            out.push_str(&format!("contrast={}\n", picture.contrast));
        }
        if picture.gamma != PictureAdjust::NEUTRAL.gamma {
            out.push_str(&format!("gamma={}\n", picture.gamma));
        }
        if self.theme != ThemeChoice::System {
            out.push_str(&format!("theme={}\n", self.theme.id()));
        }
        if self.sibling_patches != SiblingPatchMode::Apply {
            out.push_str(&format!("sibling_patches={}\n", self.sibling_patches.id()));
        }
        if self.palette != palettes::DEFAULT_NAME {
            out.push_str(&format!("palette={}\n", one_line(&self.palette)));
        }
        for palette in &self.custom_palettes {
            out.push_str(&format!(
                "custom_palette={}\n",
                one_line(&palette.serialize())
            ));
        }
        for (crc, choice) in &self.colour_pack_choices {
            let path = choice.path.as_deref().and_then(storable);
            let value = match (choice.off, path) {
                (true, None) => "off".to_owned(),
                (true, Some(path)) => format!("off {path}"),
                (false, Some(path)) => path.to_owned(),
                (false, None) => continue,
            };
            out.push_str(&format!("colour_pack={crc:08X} {value}\n"));
        }
        if self.overclock != OVERCLOCK_STOCK {
            out.push_str(&format!("overclock={}\n", self.overclock));
        }
        for (id, on) in &self.patches {
            out.push_str(&format!("patch={id} {on}\n"));
        }
        if let Some((internal, external)) = &self.bios
            && let (Some(internal), Some(external)) = (storable(internal), storable(external))
        {
            out.push_str(&format!(
                "bios_internal={internal}\nbios_external={external}\n"
            ));
        }
        let mut cart_line = |key: &str, cart: &RememberedCart| {
            if let Some(path) = storable(&cart.path) {
                out.push_str(&format!("{key}={:08X} {path}\n", cart.crc));
            }
        };
        if let Some(cart) = &self.cart {
            cart_line("cart", cart);
        }
        if let Some(cart) = &self.cart2 {
            cart_line("cart2", cart);
        }
        for cart in &self.recent {
            cart_line("recent", cart);
        }
        for line in &self.unknown_lines {
            out.push_str(line);
            out.push('\n');
        }
        out
    }
}

fn path_value(value: &str, line_no: usize) -> Result<PathBuf, String> {
    if value.is_empty() {
        Err(format!("line {line_no} has an empty path"))
    } else {
        Ok(PathBuf::from(value))
    }
}

/// `text` with line breaks replaced, so it fits on one settings line.
fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

fn storable(path: &Path) -> Option<&str> {
    path.to_str()
        .filter(|path| !path.is_empty() && !path.contains(['\n', '\r']))
}

fn parse_cart(value: &str, line_no: usize) -> Result<RememberedCart, String> {
    let (crc, path) = value
        .split_once(' ')
        .ok_or_else(|| format!("line {line_no} must be '<CRC32> <path>'"))?;
    let crc = u32::from_str_radix(crc, 16)
        .ok()
        .filter(|_| crc.len() == 8)
        .ok_or_else(|| format!("line {line_no} has an invalid CRC32 '{crc}'"))?;
    if path.is_empty() {
        return Err(format!("line {line_no} has an empty path"));
    }
    Ok(RememberedCart {
        path: PathBuf::from(path),
        crc,
    })
}

/// Writes through a temporary file in the same directory and renames it, so a
/// failed write leaves any existing file untouched.
pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(0);

    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| io::Error::other("settings path has no parent directory"))?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("settings path has no file name"))?;
    fs::create_dir_all(parent)?;

    let mut temp_name = name.to_os_string();
    temp_name.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed)
    ));
    let temp_path = parent.join(temp_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp_path)?;
    let result = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temp_path, path));
    if let Err(error) = result {
        if let Err(cleanup) = fs::remove_file(&temp_path)
            && cleanup.kind() != io::ErrorKind::NotFound
        {
            return Err(io::Error::other(format!(
                "{error}; could not remove temporary file {}: {cleanup}",
                temp_path.display()
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_directory(name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "gamecom-settings-{name}-{}-{unique}",
            std::process::id()
        ))
    }

    #[test]
    fn settings_round_trip() {
        let directory = test_directory("round-trip");
        let path = directory.join(FILE_NAME);
        assert_eq!(
            DesktopSettings::load(&path).unwrap(),
            DesktopSettings::default()
        );

        let mut settings = DesktopSettings {
            bios: Some((
                directory.join("internal = 1.bin"),
                directory.join("external.bin"),
            )),
            auto_load: false,
            auto_launch: true,
            show_touch_grid: true,
            keyboard_typing: true,
            bios_colour: true,
            disable_auto_power_off: true,
            patches: BTreeMap::from([
                ("lights-out/no-flicker".to_owned(), true),
                ("future/patch".to_owned(), false),
            ]),
            overclock: 275,
            dma_timing: false,
            smooth_sample_starts: false,
            audio_profile: OutputProfile::Speaker,
            muted: true,
            volume: 25,
            theme: ThemeChoice::Light,
            developer_mode: true,
            scaling: ScreenScaling::Integer,
            screen_filter: ScreenFilter::SmoothEdges,
            picture: PictureAdjust {
                brightness: -12,
                contrast: 130,
                gamma: 180,
            },
            lcd_grid: true,
            lcd_ghosting: Ghosting::Hardware,
            device_frame: true,
            transitions: false,
            pause_in_background: true,
            single_window: false,
            library_folder: Some(directory.join("my = games")),
            palette: "My palette".to_owned(),
            custom_palettes: vec![Palette {
                name: "My palette".to_owned(),
                pens: [[0x12, 0x34, 0x56]; 5],
            }],
            ..Default::default()
        };
        for index in 0..MAX_RECENT + 2 {
            settings.remember_cart(RememberedCart::new(
                &directory.join(format!("game {index}.tgc")),
                index as u32 * 0x1111_1111,
            ));
        }
        settings.remember_cart(RememberedCart::new(
            &directory.join("game 5.tgc"),
            0xDEAD_BEEF,
        ));
        assert_eq!(settings.recent.len(), MAX_RECENT);
        assert_eq!(settings.recent[0], settings.cart.clone().unwrap());
        assert_eq!(
            settings
                .recent
                .iter()
                .filter(|cart| cart.file_name() == "game 5.tgc")
                .count(),
            1
        );
        settings.cart2 = Some(RememberedCart::new(
            &directory.join("second = game.tgc"),
            0x1234_ABCD,
        ));
        settings.save(&path).unwrap();
        assert_eq!(DesktopSettings::load(&path).unwrap(), settings);
        settings.cart2 = None;
        settings.save(&path).unwrap();
        assert_eq!(DesktopSettings::load(&path).unwrap(), settings);

        settings.cart = None;
        settings.save(&path).unwrap();
        assert_eq!(DesktopSettings::load(&path).unwrap(), settings);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn colour_pack_choices_store_only_deviations_and_round_trip() {
        let directory = test_directory("colour-packs");
        let path = directory.join(FILE_NAME);
        let mut settings = DesktopSettings::default();
        assert!(!settings.serialize().contains("colour_pack"));
        let default = DesktopSettings::default_colour_pack(&path, 0x8B4A_63F9);
        assert_eq!(settings.colour_pack_file(&path, 0x8B4A_63F9), default);

        // The default location is implied; another path is remembered.
        settings.set_colour_pack_path(&path, 0x8B4A_63F9, &default);
        assert!(settings.colour_pack_choices.is_empty());
        let custom = directory.join("my packs").join("sonic.gcpack");
        settings.set_colour_pack_path(&path, 0x8B4A_63F9, &custom);
        settings.set_colour_pack_enabled(0x0000_1234, false);
        assert!(!settings.colour_pack_enabled(0x0000_1234));
        // Turning a pack off keeps where it lives.
        settings.set_colour_pack_path(&path, 0x0000_1234, &custom);
        settings.set_colour_pack_enabled(0x0000_1234, false);
        assert_eq!(settings.colour_pack_file(&path, 0x0000_1234), custom);
        settings.set_colour_pack_enabled(0x8B4A_63F9, true);
        assert_eq!(settings.colour_pack_file(&path, 0x8B4A_63F9), custom);
        settings.colour_packs = false;

        settings.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("colour_packs=false\n"), "{text}");
        assert!(text.contains("colour_pack=00001234 off "), "{text}");
        assert!(text.contains("colour_pack=8B4A63F9 "), "{text}");
        assert_eq!(DesktopSettings::load(&path).unwrap(), settings);

        settings.set_colour_pack_enabled(0x0000_1234, true);
        assert!(settings.colour_pack_enabled(0x0000_1234));
        assert_eq!(
            settings.colour_pack_choices[&0x0000_1234],
            PackChoice {
                off: false,
                path: Some(std::path::absolute(&custom).unwrap()),
            }
        );
        settings.set_colour_pack_path(
            &path,
            0x0000_1234,
            &default.with_file_name("00001234.gcpack"),
        );
        assert!(!settings.colour_pack_choices.contains_key(&0x0000_1234));
        for (contents, error) in [
            ("version=1\ncolour_pack=1234\n", "<CRC32> off|<path>"),
            ("version=1\ncolour_pack=12 off\n", "invalid CRC32"),
            ("version=1\ncolour_packs=maybe\n", "true or false"),
        ] {
            let message = DesktopSettings::parse(contents).unwrap_err();
            assert!(message.contains(error), "{message:?} lacks {error:?}");
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn invalid_settings_are_reported() {
        assert!(
            !DesktopSettings::parse("version=1\n")
                .unwrap()
                .show_touch_grid
        );
        assert!(!DesktopSettings::parse("version=1\n").unwrap().bios_colour);
        assert!(
            !DesktopSettings::parse("version=1\n")
                .unwrap()
                .disable_auto_power_off
        );
        assert!(DesktopSettings::parse("version=1\n").unwrap().dma_timing);
        assert!(
            DesktopSettings::parse("version=1\n")
                .unwrap()
                .smooth_sample_starts
        );
        assert_eq!(
            DesktopSettings::parse("version=1\n").unwrap().audio_profile,
            OutputProfile::Accurate
        );
        assert_eq!(DesktopSettings::parse("version=1\n").unwrap().cart2, None);
        for (contents, error) in [
            ("auto_load=true\n", "missing settings version"),
            ("version=1\nauto_load=maybe\n", "true or false"),
            ("version=1\ncart=XYZ C:\\a.tgc\n", "invalid CRC32"),
            ("version=1\ncart=1234ABCD\n", "<CRC32> <path>"),
            ("version=1\ncart2=XYZ C:\\b.tgc\n", "invalid CRC32"),
            ("version=1\ncart2=1234ABCD\n", "<CRC32> <path>"),
            ("version=1\nbios_internal=a.bin\n", "both BIOS paths"),
            ("version=1\ntheme=sepia\n", "system, dark or light"),
            ("version=1\nscaling=zoom\n", "fit, integer or stretch"),
            ("version=1\nscreen_filter=crt\n", "pixels, sharp-bilinear"),
            ("version=1\nbrightness=51\n", "-50 to 50"),
            ("version=1\nlcd_grid=yes\n", "true or false"),
            ("version=1\ndevice_frame=yes\n", "true or false"),
            ("version=1\ntransitions=no\n", "true or false"),
            ("version=1\nlcd_ghosting=heavy\n", "off, subtle or hardware"),
            ("version=1\nbrightness=bright\n", "-50 to 50"),
            ("version=1\ncontrast=49\n", "50 to 150"),
            ("version=1\ngamma=201\n", "50 to 200"),
            ("version=1\npatch=lights-out/no-flicker\n", "<patch id>"),
            (
                "version=1\npatch=lights-out/no-flicker yes\n",
                "true or false",
            ),
            ("version=1\noverclock=99\n", "percentage from 100 to 800"),
            ("version=1\noverclock=801\n", "percentage from 100 to 800"),
            ("version=1\noverclock=2x\n", "percentage from 100 to 800"),
            ("version=1\ndma_timing=on\n", "true or false"),
            ("version=1\nsmooth_sample_starts=on\n", "true or false"),
            (
                "version=1\naudio_profile=loud\n",
                "accurate, speaker or clean",
            ),
            ("version=1\nbios_colour=on\n", "true or false"),
            ("version=1\ndisable_auto_power_off=on\n", "true or false"),
            ("version=1\npalette= \n", "empty palette name"),
            (
                "version=1\ncustom_palette=000000 Short\n",
                "exactly 5 colours",
            ),
            (
                "version=1\ncustom_palette=000000,111111,222222,333333,444444 Amber\n",
                "reuses the palette name",
            ),
        ] {
            let result = DesktopSettings::parse(contents).unwrap_err();
            assert!(result.contains(error), "{contents:?}: {result}");
        }
    }

    #[test]
    fn a_bad_line_costs_only_its_own_setting_and_unknown_keys_are_kept() {
        let contents = "version=1\nvolume=25\nscaling=zoom\nno equals sign\n\
                        future_setting=42\nbios_internal=a.bin\ntheme=light\n";
        let (settings, skipped) = DesktopSettings::read(contents).unwrap();
        assert_eq!(settings.volume, 25);
        assert_eq!(settings.theme, ThemeChoice::Light);
        assert_eq!(
            settings.scaling,
            ScreenScaling::Fit,
            "a bad value keeps the default"
        );
        assert_eq!(settings.bios, None);
        assert_eq!(skipped.len(), 3, "{skipped:?}");
        assert!(skipped[0].contains("line 3") && skipped[0].contains("fit, integer"));
        assert!(skipped[1].contains("line 4") && skipped[1].contains("'='"));
        assert!(skipped[2].contains("both BIOS paths"));
        // A key from a newer build survives a save by this one.
        assert_eq!(settings.unknown_lines, ["future_setting=42"]);
        let saved = settings.serialize();
        assert!(saved.contains("\nfuture_setting=42\n"), "{saved}");
        let (again, skipped) = DesktopSettings::read(&saved).unwrap();
        assert!(skipped.is_empty());
        assert_eq!(again, settings);
        // Only the version can fail the whole file.
        assert!(DesktopSettings::read("volume=25\n").is_err());
        assert!(DesktopSettings::read("version=2\n").is_err());
    }

    #[test]
    fn reads_the_earlier_bios_color_spelling() {
        let settings = DesktopSettings::parse("version=1\nbios_color=true\n").unwrap();
        assert!(settings.bios_colour);
        assert!(settings.serialize().contains("bios_colour=true"));
    }

    #[test]
    fn extended_overclock_values_round_trip() {
        for overclock in [100, 400, 401, 600, 800] {
            let settings = DesktopSettings {
                overclock,
                ..Default::default()
            };
            assert_eq!(
                DesktopSettings::parse(&settings.serialize())
                    .unwrap()
                    .overclock,
                overclock
            );
        }
    }

    #[test]
    fn patch_overrides_only_store_changes_from_default() {
        let patch = gc_enhance::patches::find("lights-out/no-flicker").unwrap();
        let mut settings = DesktopSettings::default();
        assert_eq!(settings.patch_enabled(patch), patch.default_enabled);
        settings.set_patch(patch, !patch.default_enabled);
        assert_eq!(settings.patch_enabled(patch), !patch.default_enabled);
        assert_eq!(settings.patches.len(), 1);
        settings.set_patch(patch, patch.default_enabled);
        assert!(settings.patches.is_empty());
    }

    #[test]
    fn failed_save_keeps_existing_file() {
        let directory = test_directory("failed-save");
        let path = directory.join(FILE_NAME);
        let settings = DesktopSettings {
            auto_launch: true,
            ..Default::default()
        };
        settings.save(&path).unwrap();
        let before = fs::read(&path).unwrap();
        // A directory in the way of the rename makes the write fail.
        let blocked = directory.join("blocked");
        fs::create_dir_all(blocked.join(FILE_NAME)).unwrap();
        assert!(
            DesktopSettings::default()
                .save(&blocked.join(FILE_NAME))
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(
            fs::read_dir(&blocked).unwrap().count(),
            1,
            "the temporary file must be removed"
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn remembered_cart_detects_missing_and_changed_files() {
        let directory = test_directory("verify");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("game.tgc");
        let rom = vec![0x11u8; 0x8000];
        fs::write(&path, &rom).unwrap();
        let crc = Cart::from_bytes(&rom).unwrap().file_crc;
        let remembered = RememberedCart::new(&path, crc);
        assert_eq!(remembered.load_verified().unwrap().file_crc, crc);

        fs::write(&path, vec![0x22u8; 0x8000]).unwrap();
        let error = remembered.load_verified().err().unwrap();
        assert!(error.contains("has changed"), "{error}");

        fs::write(&path, [0u8; 10]).unwrap();
        let error = remembered.load_verified().err().unwrap();
        assert!(error.contains("not a valid cartridge"), "{error}");

        // Larger than any cartridge: refused without reading it all.
        fs::File::create(&path).unwrap().set_len(64 << 20).unwrap();
        let error = remembered.load_verified().err().unwrap();
        assert!(error.contains("not a valid cartridge"), "{error}");

        fs::remove_file(&path).unwrap();
        let error = remembered.load_verified().err().unwrap();
        assert!(error.contains("was not found"), "{error}");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn the_welcome_guide_counts_as_seen_only_for_old_settings_files() {
        // A file from before the guide existed belongs to an existing user.
        assert!(DesktopSettings::parse("version=1\n").unwrap().welcome_done);
        // A new user's settings, even saved before the guide was finished,
        // still get it.
        let new = DesktopSettings::default();
        assert!(!new.welcome_done);
        assert!(
            !DesktopSettings::parse(&new.serialize())
                .unwrap()
                .welcome_done
        );
        let done = DesktopSettings {
            welcome_done: true,
            ..DesktopSettings::default()
        };
        assert!(
            DesktopSettings::parse(&done.serialize())
                .unwrap()
                .welcome_done
        );
    }
}
