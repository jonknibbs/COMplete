//! Clap argument types and value parsers shared by several subcommands.

use std::path::PathBuf;

use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_enhance::patches::PatchSet;

pub type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(clap::Args, Clone)]
pub struct StateArgs {
    /// Start from this save state instead of power-on. The BIOS and --cart
    /// must be the images the state was saved with.
    #[arg(long, value_name = "FILE")]
    pub load_state: Option<PathBuf>,
    /// Write a save state of the machine when the command stops.
    #[arg(long, value_name = "FILE")]
    pub save_state: Option<PathBuf>,
    #[command(flatten)]
    pub patches: PatchArgs,
    /// Enable a built-in cheat by id (repeatable); see `cheats`.
    #[arg(long = "cheat", value_name = "ID")]
    pub cheats: Vec<String>,
    /// Add the cheat definitions in this file (the format of the desktop's
    /// `cheats.txt`) to the built-in ones, so `--cheat` can enable them.
    #[arg(long, value_name = "FILE")]
    pub cheats_file: Option<PathBuf>,
    /// Run the CPU faster than stock, keeping vblank, timers and sound at
    /// real time: a multiplier from 1 to 8, e.g. `2`, `1.5x` or `800%`.
    /// Some patches (Sonic high refresh, Frogger vblank gate, Duke Nukem 3D steady speed) override this.
    #[arg(long, value_name = "MULT", default_value = "1", value_parser = parse_overclock)]
    pub overclock: u32,
    /// Give DMA transfers an estimated hardware duration instead of
    /// completing them instantly as MAME does. Slower games such as Batman
    /// and Robin then run at their real-hardware speed.
    #[arg(long)]
    pub dma_timing: bool,
    /// Drop interrupt requests that arrive while interrupts are masked, as
    /// MAME does, instead of latching them until the CPU can take them as
    /// the hardware does. Games then run faster than on hardware.
    #[arg(long)]
    pub mame_irq: bool,
    /// Make the BIOS launch the slot 1 cartridge straight after its
    /// start-up, without its intro and menu (as the desktop's Boot into
    /// game does). Needs the original BIOS or the COMplete open BIOS, and
    /// a power-on start.
    #[arg(long, conflicts_with_all = ["load_state", "fixture"])]
    pub direct_launch: bool,
    /// Experimental: blits started with interrupts masked drop all but one
    /// request per masked timer for the transfer's estimated hardware time,
    /// as the one-request latch does on hardware.
    #[arg(long)]
    pub blit_irq_loss: bool,
    /// Start from a fixture's end state (tests/fixtures/NAME.toml), built and
    /// cached on first use. The fixture supplies the cart, patches and options.
    #[arg(long, value_name = "NAME", conflicts_with = "load_state")]
    pub fixture: Option<String>,
}

impl StateArgs {
    /// Power-on defaults: no state, patches, cheats or overclock.
    pub fn plain() -> Self {
        StateArgs {
            load_state: None,
            save_state: None,
            patches: PatchArgs {
                enable: Vec::new(),
                disable: Vec::new(),
                files: Vec::new(),
                defs: Vec::new(),
            },
            cheats: Vec::new(),
            cheats_file: None,
            overclock: gc_core::system::OVERCLOCK_STOCK,
            dma_timing: false,
            mame_irq: false,
            direct_launch: false,
            blit_irq_loss: false,
            fixture: None,
        }
    }
}

/// Parses an overclock multiplier into a whole percentage of stock speed.
pub fn parse_overclock(s: &str) -> Result<u32, String> {
    use gc_core::system::{OVERCLOCK_MAX, OVERCLOCK_MIN};
    let t = s.trim().to_ascii_lowercase();
    let percent = if let Some(p) = t.strip_suffix('%') {
        p.trim().parse::<f64>().ok()
    } else {
        t.strip_suffix('x')
            .unwrap_or(&t)
            .trim()
            .parse::<f64>()
            .ok()
            .map(|m| m * 100.0)
    }
    .filter(|p| p.is_finite())
    .ok_or_else(|| format!("bad overclock '{s}': use e.g. 2, 1.5x or 250%"))?
    .round();
    if !(f64::from(OVERCLOCK_MIN)..=f64::from(OVERCLOCK_MAX)).contains(&percent) {
        return Err(format!(
            "overclock '{s}' is outside {}x-{}x",
            OVERCLOCK_MIN / 100,
            OVERCLOCK_MAX / 100
        ));
    }
    Ok(percent as u32)
}

#[derive(clap::Args, Clone, Default)]
pub struct PatchArgs {
    /// Enable a built-in cartridge patch by id (repeatable); see `patches`.
    #[arg(long = "patch", value_name = "ID")]
    pub enable: Vec<String>,
    /// Disable a patch that is on by default (repeatable).
    #[arg(long = "no-patch", value_name = "ID")]
    pub disable: Vec<String>,
    /// Apply an IPS or BPS patch file to the --cart image in memory
    /// (repeatable, applied in order). The result is a separate image with
    /// its own CRC32; built-in patches for the original no longer apply.
    #[arg(long = "patch-file", value_name = "FILE")]
    pub files: Vec<std::path::PathBuf>,
    /// Load patch definitions from a TOML file (repeatable), adding them to
    /// the built-in patches so --patch can enable them; format in
    /// `gc_host::patch_defs`.
    #[arg(long = "patch-defs", value_name = "FILE")]
    pub defs: Vec<std::path::PathBuf>,
}

impl PatchArgs {
    /// The built-in patches plus those in the --patch-defs files.
    pub fn load_defs(&self) -> Result<PatchSet, String> {
        load_patch_defs(&self.defs)
    }
}

/// The built-in patches plus those in the given definition files.
pub fn load_patch_defs(files: &[std::path::PathBuf]) -> Result<PatchSet, String> {
    let mut set = PatchSet::default();
    for file in files {
        let patches = gc_host::patch_defs::load_file(file)?;
        set.register(patches).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(set)
}

/// A button held for `frames` frames from `frame`, repeated `count` times
/// `every` frames apart (once when `count` is 1).
#[derive(Clone, Copy)]
pub struct Press {
    pub frame: u64,
    pub buttons: u16,
    pub frames: u64,
    pub every: u64,
    pub count: u64,
}

/// A press that does not repeat prints as it did before repeats existed:
/// `smoke` hashes this text into its baseline's input fingerprint.
impl std::fmt::Debug for Press {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("Press");
        d.field("frame", &self.frame)
            .field("buttons", &self.buttons)
            .field("frames", &self.frames);
        if self.count > 1 {
            d.field("every", &self.every).field("count", &self.count);
        }
        d.finish()
    }
}

impl Press {
    /// Whether the button is down at frame `f` of the script.
    pub fn held(&self, f: u64) -> bool {
        if f < self.frame {
            return false;
        }
        let since = f - self.frame;
        if self.count <= 1 || self.every == 0 {
            return since < self.frames;
        }
        since / self.every < self.count && since % self.every < self.frames
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tap {
    pub frame: u64,
    pub x: u32,
    pub y: u32,
    pub frames: u64,
}

/// Text typed on the cart's on-screen keyboard from a frame on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeText {
    pub frame: u64,
    pub text: String,
}

/// `FRAME:TEXT`; TEXT may use `\n` (Enter), `\t`, `\b` (Backspace) and `\\`.
pub fn parse_type(s: &str) -> Result<TypeText, String> {
    let (frame, raw) = s
        .split_once(':')
        .ok_or(format!("'{s}' is not FRAME:TEXT"))?;
    let frame = frame
        .trim()
        .parse()
        .map_err(|_| format!("bad frame in '{s}'"))?;
    let mut text = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            text.push(c);
            continue;
        }
        text.push(match chars.next() {
            Some('n') => '\n',
            Some('t') => '\t',
            Some('b') => '\x08',
            Some('\\') => '\\',
            other => {
                return Err(format!(
                    "unknown escape \\{} in '{s}'",
                    other.unwrap_or(' ')
                ));
            }
        });
    }
    Ok(TypeText { frame, text })
}

/// `X,Y,W,H` screen rectangle.
pub fn parse_rect(s: &str) -> Result<(u8, u8, u8, u8), String> {
    let v: Vec<usize> = s
        .split(',')
        .map(|n| n.trim().parse().map_err(|_| format!("bad number in '{s}'")))
        .collect::<Result<_, _>>()?;
    let [x, y, w, h] = v[..] else {
        return Err(format!("'{s}' is not X,Y,W,H"));
    };
    let inside = |start: usize, len: usize, max: usize| {
        len > 0 && start.checked_add(len).is_some_and(|end| end <= max)
    };
    if !inside(x, w, SCREEN_WIDTH) || !inside(y, h, SCREEN_HEIGHT) {
        return Err(format!(
            "'{s}' is not inside {SCREEN_WIDTH}x{SCREEN_HEIGHT}"
        ));
    }
    Ok((x as u8, y as u8, w as u8, h as u8))
}

pub fn button_from_name(name: &str) -> Option<u16> {
    use gc_core::button::*;
    Some(match name.to_ascii_lowercase().as_str() {
        "up" => UP,
        "down" => DOWN,
        "left" => LEFT,
        "right" => RIGHT,
        "menu" => MENU,
        "pause" => PAUSE,
        "sound" => SOUND,
        "a" => A,
        "b" => B,
        "c" => C,
        "d" => D,
        "power" => POWER,
        _ => return None,
    })
}

pub fn parse_press(s: &str) -> Result<Press, String> {
    let mut it = s.split(':');
    let frame = it
        .next()
        .and_then(|f| f.parse().ok())
        .ok_or(format!("bad frame in '{s}'"))?;
    let name = it.next().ok_or(format!("missing button in '{s}'"))?;
    let buttons = button_from_name(name).ok_or(format!("unknown button '{name}'"))?;
    let frames = match it.next() {
        Some(n) => n.parse().map_err(|_| format!("bad duration in '{s}'"))?,
        None => 5,
    };
    let (every, count) = match (it.next(), it.next()) {
        (None, _) => (0, 1),
        (Some(e), Some(c)) => {
            let every: u64 = e
                .parse()
                .map_err(|_| format!("bad repeat interval in '{s}'"))?;
            let count: u64 = c
                .parse()
                .map_err(|_| format!("bad repeat count in '{s}'"))?;
            if every == 0 || count == 0 {
                return Err(format!(
                    "repeat interval and count must be above 0 in '{s}'"
                ));
            }
            (every, count)
        }
        (Some(_), None) => return Err(format!("a repeat needs EVERY:COUNT in '{s}'")),
    };
    if it.next().is_some() {
        return Err(format!("too many fields in '{s}'"));
    }
    Ok(Press {
        frame,
        buttons,
        frames,
        every,
        count,
    })
}

/// Bytes the link-port host sends at the start of a frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkSend {
    pub frame: u64,
    pub bytes: Vec<u8>,
}

/// Parses hex bytes, ignoring spaces: `"01 FE"` or `"01FE"`.
pub fn parse_hex_bytes(s: &str) -> Result<Vec<u8>, String> {
    let digits: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    if !digits.iter().all(u8::is_ascii_hexdigit) {
        return Err(format!("bad hex in '{s}'"));
    }
    if digits.is_empty() || !digits.len().is_multiple_of(2) {
        return Err(format!("'{s}' is not whole hex bytes"));
    }
    // Every byte is an ASCII hex digit, so each one has a value.
    let nibble = |c: u8| char::from(c).to_digit(16).unwrap_or(0) as u8;
    Ok(digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[hi, lo]| nibble(hi) << 4 | nibble(lo))
        .collect())
}

/// `FRAME:HEX`, e.g. `100:01FE` or `100:01 FE`.
pub fn parse_link_send(s: &str) -> Result<LinkSend, String> {
    let (frame, hex) = s.split_once(':').ok_or(format!("'{s}' is not FRAME:HEX"))?;
    Ok(LinkSend {
        frame: frame
            .trim()
            .parse()
            .map_err(|_| format!("bad frame in '{s}'"))?,
        bytes: parse_hex_bytes(hex)?,
    })
}

pub fn parse_tap(s: &str) -> Result<Tap, String> {
    let mut it = s.split(':');
    let frame = it
        .next()
        .and_then(|f| f.parse().ok())
        .ok_or(format!("bad frame in '{s}'"))?;
    let x = it
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or(format!("bad x coordinate in '{s}'"))?;
    let y = it
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or(format!("bad y coordinate in '{s}'"))?;
    if x >= SCREEN_WIDTH as u32 || y >= SCREEN_HEIGHT as u32 {
        return Err(format!(
            "stylus coordinates must be within 200x160 pixels in '{s}'"
        ));
    }
    let frames = match it.next() {
        Some(n) => n.parse().map_err(|_| format!("bad duration in '{s}'"))?,
        None => 1,
    };
    if it.next().is_some() {
        return Err(format!("too many fields in '{s}'"));
    }
    Ok(Tap {
        frame,
        x,
        y,
        frames,
    })
}

pub fn parse_hex(s: &str) -> Result<u32, String> {
    let t = s
        .trim_start_matches('$')
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    u32::from_str_radix(t, 16).map_err(|e| format!("invalid hex number '{s}': {e}"))
}

/// A 16-bit CPU address in hex, such as a breakpoint.
pub fn parse_addr(s: &str) -> Result<u16, String> {
    let a = parse_hex(s)?;
    u16::try_from(a).map_err(|_| format!("address '{s}' is above FFFF"))
}

pub fn parse_range(s: &str) -> Result<(u16, u16), String> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    let lo = parse_hex(a)?;
    let hi = parse_hex(b)?;
    if lo > 0xFFFF || hi > 0xFFFF || lo > hi {
        return Err(format!("invalid address range '{s}'"));
    }
    Ok((lo as u16, hi as u16))
}

/// Parses RAM addresses and ranges for `ram-trace`: on-chip RAM 0000-03FF
/// or extended RAM E000-FFFF (a range may not span both).
pub fn parse_ram_addresses(s: &str) -> Result<Vec<u16>, String> {
    let mut addresses = Vec::new();
    let mut seen = vec![false; 0x1_0000];
    for part in s.split(',') {
        let (lo, hi) = parse_range(part.trim())?;
        let on_chip = usize::from(hi) < gc_core::bus::RAM_SIZE;
        if !on_chip && lo < 0xE000 {
            return Err(format!(
                "RAM address range '{part}' must be within 0000-03FF or E000-FFFF"
            ));
        }
        for address in lo..=hi {
            if seen[usize::from(address)] {
                return Err(format!("RAM address {address:04X} appears more than once"));
            }
            seen[usize::from(address)] = true;
            addresses.push(address);
        }
    }
    if addresses.is_empty() {
        return Err("at least one RAM address is required".to_owned());
    }
    Ok(addresses)
}

pub fn parse_point(text: &str) -> Result<(usize, usize), String> {
    let (x, y) = text.split_once(',').ok_or("expected X,Y")?;
    let x: usize = x.trim().parse().map_err(|_| "bad X")?;
    let y: usize = y.trim().parse().map_err(|_| "bad Y")?;
    if x >= SCREEN_WIDTH || y >= SCREEN_HEIGHT {
        return Err(format!(
            "point must be within {SCREEN_WIDTH}x{SCREEN_HEIGHT}"
        ));
    }
    Ok((x, y))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_bytes_reject_bad_input_without_panicking() {
        assert_eq!(parse_hex_bytes("01 fe"), Ok(vec![0x01, 0xFE]));
        for bad in ["", "1", "aé0", "é", "0g", "+1", "0x01"] {
            assert!(parse_hex_bytes(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn addresses_and_rects_are_range_checked() {
        assert_eq!(parse_addr("$FFFF"), Ok(0xFFFF));
        assert!(parse_addr("12345").is_err());
        assert_eq!(parse_rect("0,0,2,1"), Ok((0, 0, 2, 1)));
        assert!(parse_rect("18446744073709551615,0,2,1").is_err());
        assert!(parse_rect("0,0,0,1").is_err());
    }

    #[test]
    fn press_repeats_every_n_frames() {
        let once = parse_press("10:d:4").unwrap();
        assert!(!once.held(9) && once.held(10) && once.held(13) && !once.held(14));
        assert!(!once.held(110));
        let repeated = parse_press("10:d:4:20:3").unwrap();
        let held: Vec<u64> = (0..100).filter(|&f| repeated.held(f)).collect();
        assert_eq!(held, [10, 11, 12, 13, 30, 31, 32, 33, 50, 51, 52, 53]);
        // The smoke baseline hashes this text.
        let text = format!("{once:?}");
        assert!(
            text.starts_with("Press { frame: 10, buttons: ") && text.ends_with(", frames: 4 }")
        );
        for bad in [
            "10:d:4:20",
            "10:d:4:0:3",
            "10:d:4:20:0",
            "10:d:4:20:3:1",
            "10:d:4:x:3",
        ] {
            assert!(parse_press(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_stylus_tap_with_default_duration() {
        assert_eq!(
            parse_tap("1200:199:159").unwrap(),
            Tap {
                frame: 1200,
                x: 199,
                y: 159,
                frames: 1
            }
        );
    }

    #[test]
    fn parses_overclock_multipliers() {
        assert_eq!(parse_overclock("1").unwrap(), 100);
        assert_eq!(parse_overclock("1.5x").unwrap(), 150);
        assert_eq!(parse_overclock("2.25X").unwrap(), 225);
        assert_eq!(parse_overclock("250%").unwrap(), 250);
        assert_eq!(parse_overclock(" 4 ").unwrap(), 400);
        assert_eq!(parse_overclock("4.01").unwrap(), 401);
        assert_eq!(parse_overclock("5x").unwrap(), 500);
        assert_eq!(parse_overclock("8x").unwrap(), 800);
        assert_eq!(parse_overclock("800%").unwrap(), 800);
        for bad in ["0.5", "8.01", "9x", "fast", "", "NaN", "inf", "-2"] {
            assert!(parse_overclock(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_out_of_range_stylus_coordinates() {
        assert!(parse_tap("1:200:0").is_err());
        assert!(parse_tap("1:0:160").is_err());
        assert!(parse_tap("1:0:0:2:extra").is_err());
    }

    #[test]
    fn parses_link_send() {
        let send = parse_link_send("100:01 fe").unwrap();
        assert_eq!((send.frame, send.bytes), (100, vec![0x01, 0xFE]));
        assert!(parse_link_send("100:1").is_err());
        assert!(parse_link_send("01FE").is_err());
    }

    #[test]
    fn parses_ram_trace_addresses_and_ranges() {
        assert_eq!(
            parse_ram_addresses("E1-E3,FC").unwrap(),
            [0xE1, 0xE2, 0xE3, 0xFC]
        );
        assert_eq!(
            parse_ram_addresses("3FF,E000-E001,FFFF").unwrap(),
            [0x3FF, 0xE000, 0xE001, 0xFFFF]
        );
        for invalid in ["", "400", "3FF-400", "E3-E1", "E1,E1", "DFFF", "3FF-E000"] {
            assert!(parse_ram_addresses(invalid).is_err(), "{invalid}");
        }
    }
}
