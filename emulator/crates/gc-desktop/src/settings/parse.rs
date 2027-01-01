//! Reading the settings file: each `name=value` line, checked on its own.

use super::*;

impl DesktopSettings {
    /// Reads a settings file line by line, so one bad line costs only its
    /// own setting: it is skipped (and described in the list returned) and
    /// the rest still apply. Keys this build does not know are kept in
    /// `unknown_lines`. Only a missing or unknown version fails the file.
    pub(super) fn read(contents: &str) -> Result<(Self, Vec<String>), String> {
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
        let had_style = contents
            .lines()
            .any(|line| line.split_once('=').is_some_and(|(name, _)| name.trim() == "sound"));
        settings.sound.finish_read(had_style);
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

    /// Applies a setting chosen from a list or a range; returns false for a
    /// name it does not know.
    fn read_choice(&mut self, name: &str, value: &str, line_no: usize) -> Result<bool, String> {
        match name {
            "scaling" => {
                self.scaling = ScreenScaling::from_id(value.trim()).ok_or_else(|| {
                    format!("line {line_no} scaling must be fit, integer or stretch")
                })?;
            }
            "screen_filter" => {
                self.screen_filter = ScreenFilter::from_id(value.trim()).ok_or_else(|| {
                    format!(
                        "line {line_no} screen_filter must be pixels, sharp-bilinear, \
                             soft or smooth-edges"
                    )
                })?;
            }
            "lcd_ghosting" => {
                self.lcd_ghosting = Ghosting::from_id(value.trim()).ok_or_else(|| {
                    format!("line {line_no} lcd_ghosting must be off, subtle or hardware")
                })?;
            }
            "sibling_patches" => {
                self.sibling_patches = SiblingPatchMode::from_id(value.trim()).ok_or_else(
                    || format!("line {line_no} sibling_patches must be apply, ask or ignore"),
                )?;
            }
            "theme" => {
                self.theme = ThemeChoice::from_id(value.trim())
                    .ok_or_else(|| format!("line {line_no} theme must be system, dark or light"))?;
            }
            "volume" => {
                self.volume = value
                    .trim()
                    .parse::<u8>()
                    .ok()
                    .filter(|&v| v <= 100)
                    .ok_or_else(|| format!("line {line_no} volume must be 0 to 100"))?;
            }
            "overclock" => {
                self.overclock = value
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
            _ => return Ok(false),
        }
        Ok(true)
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
        if let Some(result) = self.updates.read(name, value, line_no) {
            return result;
        }
        if let Some(result) = self.sound.read(name, value, line_no) {
            return result;
        }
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
            "ask_keep_data" => settings.ask_keep_data = flag(value)?,
            "auto_load" => settings.auto_load = flag(value)?,
            "auto_launch" => {
                settings.cart_start = CartStart::from_id(value.trim()).ok_or_else(|| {
                    format!("line {line_no} auto_launch must be true, false or direct")
                })?;
            }
            "show_touch_grid" => settings.show_touch_grid = flag(value)?,
            "keyboard_typing" => settings.keyboard_typing = flag(value)?,
            // `bios_color` is the spelling settings files used before 2026-12-05.
            "bios_colour" | "bios_color" => settings.bios_colour = flag(value)?,
            "disable_auto_power_off" => settings.disable_auto_power_off = flag(value)?,
            "dma_timing" => settings.dma_timing = flag(value)?,
            "muted" => settings.muted = flag(value)?,
            "developer_mode" => settings.developer_mode = flag(value)?,
            "pause_in_background" => settings.pause_in_background = flag(value)?,
            "fast_forward" | "slow_motion" => {
                let speed = &mut settings.game_speed;
                let read = if name == "fast_forward" {
                    speed.parse_fast(value)
                } else {
                    speed.parse_slow(value)
                };
                read.map_err(|error| format!("line {line_no} {error}"))?;
            }
            "single_window" => settings.single_window = flag(value)?,
            "library_folder" => settings.library_folder = Some(path(value)?),
            "lcd_grid" => settings.lcd_grid = flag(value)?,
            "device_frame" => settings.device_frame = flag(value)?,
            "transitions" => settings.transitions = flag(value)?,
            "display_sync" => settings.display_sync = flag(value)?,
            "frame_blending" => settings.frame_blending = flag(value)?,
            "welcome_done" => settings.welcome_done = flag(value)?,
            "last_seen_version" => {
                let version = Version::parse(value.trim())
                    .ok_or_else(|| format!("line {line_no} has an invalid last_seen_version"))?;
                settings.last_seen_version = Some(version);
            }
            "brightness" | "contrast" | "gamma" => {
                read_picture(&mut settings.picture, name, value, line_no)?;
            }
            "colour_packs" => settings.colour_packs = flag(value)?,
            "palette" => {
                let name = value.trim();
                if name.is_empty() {
                    return Err(format!("line {line_no} has an empty palette name"));
                }
                settings.palette = name.to_owned();
            }
            "custom_palette" => settings.add_custom_palette(value, line_no)?,
            "colour_pack" => {
                let (crc, choice) = parse_pack_choice(value, line_no)?;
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
            "open_bios" => settings.open_bios = flag(value)?,
            "bios_internal" => *internal = Some(path(value)?),
            "bios_external" => *external = Some(path(value)?),
            "cart" => settings.cart = Some(parse_cart(value, line_no)?),
            "cart2" => settings.cart2 = Some(parse_cart(value, line_no)?),
            "recent" => settings.append_recent(parse_cart(value, line_no)?),
            _ => {
                if !settings.read_choice(name, value, line_no)? {
                    settings.unknown_lines.push(line.to_owned());
                }
            }
        }
        Ok(())
    }

    /// Adds a cart to the end of the recent list, unless it is full or has the cart already.
    fn append_recent(&mut self, cart: RememberedCart) {
        if self.recent.len() < MAX_RECENT
            && !self.recent.iter().any(|entry| entry.path == cart.path)
        {
            self.recent.push(cart);
        }
    }

    /// Adds the custom palette on settings line `line_no`.
    fn add_custom_palette(&mut self, value: &str, line_no: usize) -> Result<(), String> {
        let palette =
            Palette::parse(value).map_err(|error| format!("line {line_no} {error}"))?;
        if palettes::BUILT_IN
            .iter()
            .any(|(name, _)| *name == palette.name)
            || self
                .custom_palettes
                .iter()
                .any(|p| p.name == palette.name)
        {
            return Err(format!(
                "line {line_no} reuses the palette name '{}'",
                palette.name
            ));
        }
        self.custom_palettes.push(palette);
        Ok(())
    }
}

/// A `brightness`, `contrast` or `gamma` (`name`) settings line.
fn read_picture(
    picture: &mut PictureAdjust,
    name: &str,
    value: &str,
    line_no: usize,
) -> Result<(), String> {
    match name {
        "brightness" => {
            picture.brightness = value
                .trim()
                .parse::<i8>()
                .ok()
                .filter(|v| PictureAdjust::BRIGHTNESS.contains(v))
                .ok_or_else(|| format!("line {line_no} brightness must be -50 to 50"))?;
        }
        "contrast" => {
            picture.contrast = value
                .trim()
                .parse::<u8>()
                .ok()
                .filter(|v| PictureAdjust::CONTRAST.contains(v))
                .ok_or_else(|| format!("line {line_no} contrast must be 50 to 150"))?;
        }
        "gamma" => {
            picture.gamma = value
                .trim()
                .parse::<u8>()
                .ok()
                .filter(|v| PictureAdjust::GAMMA.contains(v))
                .ok_or_else(|| format!("line {line_no} gamma must be 50 to 200"))?;
        }
        _ => unreachable!("not a picture setting"),
    }
    Ok(())
}

/// A `colour_pack` line's value: `<CRC32> off`, `<CRC32> <path>` or
/// `<CRC32> off <path>`.
fn parse_pack_choice(value: &str, line_no: usize) -> Result<(u32, PackChoice), String> {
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
    Ok((crc, choice))
}

fn path_value(value: &str, line_no: usize) -> Result<PathBuf, String> {
    if value.is_empty() {
        Err(format!("line {line_no} has an empty path"))
    } else {
        Ok(PathBuf::from(value))
    }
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
