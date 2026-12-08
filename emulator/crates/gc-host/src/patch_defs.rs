//! Patch definition files: built-in style cartridge patches (ROM edits with
//! the bytes they expect, and display holds) written in TOML, so that new
//! patches can be shared without rebuilding the emulator. A frontend parses
//! them here and adds them to its `gc_enhance::patches::PatchSet`, after
//! which they are listed and enabled like built-in patches.
//!
//! ```toml
//! [[patch]]
//! id = "lights-out/slow-title"          # unique; must not reuse a built-in id
//! game = "Lights Out"
//! name = "Slower title animation"
//! description = "Doubles the title animation's timer."   # optional
//! cart_crc = 0x496EFA62                 # CRC32 of the unpatched cartridge file
//! cart_size = 0x8000                    # its size in bytes
//! default_enabled = false               # optional, default false
//! experimental = true                   # optional, default false
//! overclock = 150                       # optional CPU speed (percent) it needs
//!
//! [[patch.rom_edit]]
//! offset = 0x0317                       # file offset in the cartridge image
//! original = "78 00 02"                 # bytes expected there (hex)
//! patched = "78 00 04"                  # bytes written instead (same length)
//!
//! [[patch.display_hold]]                # keep the last frame while a routine runs
//! mmu = 0x40
//! entry = 0x55D0
//! ```
//!
//! Numbers may be decimal or `0x` hexadecimal. A patch whose expected bytes
//! do not match the cartridge is refused when it is enabled, as with built-in
//! patches. Enhancements (code in `gc-enhance`) cannot be named from a file.
//! Files hold offsets and bytes only: distribute patches, never ROMs.
//!
//! Parsed patches are given `'static` lifetime (leaked), since the patch
//! registry keeps them for the life of the process.

use std::path::Path;

use gc_core::patches::{DisplayHold, Patch, RomEdit};
use toml_edit::{DocumentMut, Item, TableLike};

/// Largest definition file read; real ones are a few kilobytes.
pub const MAX_FILE: u64 = 1 << 20;

/// Reads and parses one definition file.
pub fn load_file(path: &Path) -> Result<Vec<Patch>, String> {
    let text = gc_core::file::read_text_capped(path, MAX_FILE)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Reads every `*.toml` file in `dir`, in file-name order. A missing
/// directory holds no patches.
pub fn load_dir(dir: &Path) -> Result<Vec<Patch>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    files.sort();
    let mut patches = Vec::new();
    for file in files {
        patches.extend(load_file(&file)?);
    }
    Ok(patches)
}

/// Parses definitions. Each patch is checked with [`Patch::check`]; unknown
/// keys are refused so that typing mistakes are not silently ignored.
pub fn parse(text: &str) -> Result<Vec<Patch>, String> {
    let doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    let root = doc.as_table();
    if let Some((key, _)) = root.iter().find(|(key, _)| *key != "patch") {
        return Err(format!(
            "unknown key '{key}' (patches go in [[patch]] tables)"
        ));
    }
    let Some(item) = root.get("patch") else {
        return Ok(Vec::new());
    };
    let mut patches: Vec<Patch> = Vec::new();
    for (index, table) in tables(item, "patch")?.into_iter().enumerate() {
        let patch = parse_patch(table).map_err(|e| format!("patch {}: {e}", index + 1))?;
        patch.check()?;
        if patches.iter().any(|p| p.id == patch.id) {
            return Err(format!("patch id '{}' is defined twice", patch.id));
        }
        patches.push(patch);
    }
    Ok(patches)
}

fn parse_patch(table: &dyn TableLike) -> Result<Patch, String> {
    const KEYS: &[&str] = &[
        "id",
        "game",
        "name",
        "description",
        "cart_crc",
        "cart_size",
        "default_enabled",
        "experimental",
        "overclock",
        "rom_edit",
        "display_hold",
    ];
    known_keys(table, KEYS)?;
    let id = leak(string(table, "id")?);
    let in_patch = |e: String| format!("'{id}': {e}");
    let mut rom_edits = Vec::new();
    if let Some(item) = table.get("rom_edit") {
        for edit in tables(item, "rom_edit").map_err(in_patch)? {
            known_keys(edit, &["offset", "original", "patched"]).map_err(in_patch)?;
            rom_edits.push(RomEdit {
                offset: integer(edit, "offset", SIZE_MAX).map_err(in_patch)? as usize,
                original: bytes(edit, "original").map_err(in_patch)?,
                patched: bytes(edit, "patched").map_err(in_patch)?,
            });
        }
    }
    let mut display_holds = Vec::new();
    if let Some(item) = table.get("display_hold") {
        for hold in tables(item, "display_hold").map_err(in_patch)? {
            known_keys(hold, &["mmu", "entry"]).map_err(in_patch)?;
            display_holds.push(DisplayHold {
                mmu: integer(hold, "mmu", 0xFF).map_err(in_patch)? as u8,
                entry: integer(hold, "entry", 0xFFFF).map_err(in_patch)? as u16,
            });
        }
    }
    Ok(Patch {
        id,
        game: leak(string(table, "game").map_err(in_patch)?),
        name: leak(string(table, "name").map_err(in_patch)?),
        description: match table.get("description") {
            Some(_) => leak(string(table, "description").map_err(in_patch)?),
            None => "",
        },
        cart_crc: integer(table, "cart_crc", u32::MAX.into()).map_err(in_patch)? as u32,
        cart_size: integer(table, "cart_size", SIZE_MAX).map_err(in_patch)? as usize,
        default_enabled: flag(table, "default_enabled").map_err(in_patch)?,
        experimental: flag(table, "experimental").map_err(in_patch)?,
        rom_edits: rom_edits.leak(),
        display_holds: display_holds.leak(),
        enhancement: None,
        runtime: false,
        overclock: match table.get("overclock") {
            Some(_) => Some(integer(table, "overclock", u32::MAX.into()).map_err(in_patch)? as u32),
            None => None,
        },
    })
}

/// The largest offset or size accepted (cartridges are at most 2 MiB).
const SIZE_MAX: i64 = 0x7FFF_FFFF;

fn leak(s: String) -> &'static str {
    s.leak()
}

/// `[[key]]` tables or an array of inline tables.
fn tables<'a>(item: &'a Item, key: &str) -> Result<Vec<&'a dyn TableLike>, String> {
    if let Some(array) = item.as_array_of_tables() {
        return Ok(array.iter().map(|t| t as &dyn TableLike).collect());
    }
    if let Some(array) = item.as_array() {
        return array
            .iter()
            .map(|value| {
                value
                    .as_inline_table()
                    .map(|t| t as &dyn TableLike)
                    .ok_or_else(|| format!("'{key}' must be a list of tables"))
            })
            .collect();
    }
    Err(format!("'{key}' must be a list of tables ([[{key}]])"))
}

fn known_keys(table: &dyn TableLike, keys: &[&str]) -> Result<(), String> {
    match table.iter().find(|(key, _)| !keys.contains(key)) {
        Some((key, _)) => Err(format!("unknown key '{key}'")),
        None => Ok(()),
    }
}

fn string(table: &dyn TableLike, key: &str) -> Result<String, String> {
    match table.get(key) {
        None => Err(format!("'{key}' is missing")),
        Some(item) => item
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("'{key}' must be a string")),
    }
}

fn integer(table: &dyn TableLike, key: &str, max: i64) -> Result<i64, String> {
    let value = table
        .get(key)
        .ok_or_else(|| format!("'{key}' is missing"))?
        .as_integer()
        .ok_or_else(|| format!("'{key}' must be a number"))?;
    if (0..=max).contains(&value) {
        Ok(value)
    } else {
        Err(format!("'{key}' = {value} is out of range (0 to {max:#X})"))
    }
}

fn flag(table: &dyn TableLike, key: &str) -> Result<bool, String> {
    match table.get(key) {
        None => Ok(false),
        Some(item) => item
            .as_bool()
            .ok_or_else(|| format!("'{key}' must be true or false")),
    }
}

/// Hex bytes such as `"78 00 02"` or `"780002"`.
fn bytes(table: &dyn TableLike, key: &str) -> Result<&'static [u8], String> {
    let text = string(table, key)?;
    let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.is_empty()
        || !digits.len().is_multiple_of(2)
        || !digits.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(format!(
            "'{key}' must be whole hex bytes, such as \"78 00 02\""
        ));
    }
    let parsed: Result<Vec<u8>, _> = (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16))
        .collect();
    parsed
        .map(Vec::leak)
        .map(|b| &*b)
        .map_err(|_| format!("'{key}' must be whole hex bytes, such as \"78 00 02\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
[[patch]]
id = "test/slow-title"
game = "Lights Out"
name = "Slower title"
cart_crc = 0x496EFA62
cart_size = 0x8000
experimental = true
overclock = 150

[[patch.rom_edit]]
offset = 0x0317
original = "78 00 02"
patched = "780004"

[[patch.display_hold]]
mmu = 0x40
entry = 0x55D0

[[patch]]
id = "test/inline"
game = "Lights Out"
name = "Inline edits"
description = "Uses inline tables."
cart_crc = 1232009826
cart_size = 32768
rom_edit = [{ offset = 0x10, original = "FF", patched = "00" }]
"#;

    #[test]
    fn parses_the_documented_format() {
        let patches = parse(EXAMPLE).unwrap();
        assert_eq!(patches.len(), 2);
        let p = &patches[0];
        assert_eq!(
            (p.id, p.game, p.name, p.description),
            ("test/slow-title", "Lights Out", "Slower title", "")
        );
        assert_eq!((p.cart_crc, p.cart_size), (0x496E_FA62, 0x8000));
        assert!(p.experimental && !p.default_enabled && !p.runtime);
        assert_eq!(p.overclock, Some(150));
        assert_eq!(
            p.rom_edits,
            &[RomEdit {
                offset: 0x317,
                original: &[0x78, 0, 2],
                patched: &[0x78, 0, 4]
            }]
        );
        assert_eq!(
            p.display_holds,
            &[DisplayHold {
                mmu: 0x40,
                entry: 0x55D0
            }]
        );
        assert_eq!(patches[1].cart_crc, 0x496E_FA62);
        assert_eq!(patches[1].rom_edits[0].offset, 0x10);
        assert_eq!(patches[1].description, "Uses inline tables.");
        assert!(parse("").unwrap().is_empty());
    }

    fn error_of(text: &str) -> String {
        parse(text).unwrap_err()
    }

    const HEAD: &str =
        "[[patch]]\nid = \"t/x\"\ngame = \"G\"\nname = \"N\"\ncart_crc = 1\ncart_size = 0x8000\n";

    #[test]
    fn refuses_bad_definitions() {
        let edit = |o: &str, p: &str| {
            format!("{HEAD}[[patch.rom_edit]]\noffset = 0\noriginal = \"{o}\"\npatched = \"{p}\"\n")
        };
        assert!(error_of(&edit("01 02", "03")).contains("as many"));
        assert!(error_of(&edit("0", "1")).contains("hex bytes"));
        assert!(error_of(&edit("zz", "01")).contains("hex bytes"));
        assert!(error_of(&edit("aé1", "0102")).contains("hex bytes"));
        assert!(error_of(HEAD).contains("changes nothing"));
        assert!(
            error_of(&format!("{HEAD}enhancement = \"x\"\n")).contains("unknown key 'enhancement'")
        );
        assert!(error_of("[patches]\n").contains("unknown key 'patches'"));
        assert!(error_of(&HEAD.replace("0x8000", "0x9000")).contains("cartridge size"));
        assert!(error_of(&HEAD.replace("cart_crc = 1", "cart_crc = -1")).contains("out of range"));
        assert!(error_of(&HEAD.replace("name = \"N\"\n", "")).contains("'name' is missing"));
        let hold = format!("{HEAD}[[patch.display_hold]]\nmmu = 0x10\nentry = 0x4000\n");
        assert!(error_of(&hold).contains("cartridge bank"));
        let past_end = edit("01", "02").replace("offset = 0", "offset = 0x8000");
        assert!(error_of(&past_end).contains("past the end"));
        let twice = format!("{}{}", edit("01", "02"), edit("01", "02"));
        assert!(error_of(&twice).contains("defined twice"));
        let overlap = format!(
            "{}[[patch.rom_edit]]\noffset = 1\noriginal = \"01\"\npatched = \"02\"\n",
            edit("01 02", "03 04")
        );
        assert!(error_of(&overlap).contains("overlap"));
    }

    #[test]
    fn load_file_refuses_an_oversized_file() {
        let path = std::env::temp_dir().join(format!("gc-host-defs-big-{}.toml", std::process::id()));
        std::fs::File::create(&path).unwrap().set_len(MAX_FILE + 1).unwrap();
        let result = load_file(&path);
        std::fs::remove_file(&path).unwrap();
        assert!(result.unwrap_err().contains("limit"));
    }
}
