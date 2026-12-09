//! Cheat definitions: the text format, its parser and the built-in list
//! (which names games). The core applies a [`Cheat`] (`System::set_cheats`).

use std::collections::HashSet;

use gc_core::cart::VALID_SIZES;
pub use gc_core::cheats::Cheat;

/// Definitions shipped with the emulator, each verified against the exact
/// cartridge image named in its comment. Uses the same format as `parse`.
pub const BUILTIN: &str = "\
# Batman and Robin (1997) (71-709): health at 02C0 counts down to 00 from
# 14 (full); lives are at 02C1. See docs/batman-and-robin-design.md.
batman-and-robin/no-damage|B336E530|200000|02C0|14|No damage (Batman and Robin)
batman-and-robin/infinite-lives|B336E530|200000|02C1|03|Infinite lives (Batman and Robin)
# CastleVania - Symphony of the Night (Prototype): Alucard's HP at 0273, 64
# (100) full.
castlevania-sotn/no-damage|EEC4E8E3|200000|0273|64|No damage (CastleVania)
# Duke Nukem 3D (1997) (71-712): health as decimal digits, units at 0208,
# tens at 0209, hundreds at 020A (ammo digits follow); 100 is 00 00 01.
duke-nukem-3d/no-damage|884568D1|200000|0208|000001|No damage (Duke Nukem 3D)
# Fighters MegaMix (1998) (71-739): player 1's health at 0233, 40 full; 0234
# is the bar, which follows it.
fighters-megamix/no-damage|061E943F|200000|0233|40|No damage, player 1 (Fighters MegaMix)
# Mortal Kombat Trilogy (1997) (71-711): player 1's health at 0272, 3F full;
# it goes below zero on a knockout.
mortal-kombat-trilogy/no-damage|72893A77|1C0000|0272|3F|No damage, player 1 (Mortal Kombat Trilogy)
# The Lost World: Jurassic Park (1997) (71-704): damage taken at 0214; a life
# is lost when it reaches 64 (100).
lost-world/no-damage|B422C5F8|200000|0214|00|No damage (The Lost World)
# Resident Evil 2 (1998) (71-745): health at 0238, 64 (100) full.
resident-evil-2/no-damage|4F09457D|1C0000|0238|64|No damage (Resident Evil 2)
# Sonic Jam (1998) (71-734): lives at 0210, 03 at the start.
sonic-jam/infinite-lives|8B4A63F9|200000|0210|03|Infinite lives (Sonic Jam)
# Centipede (1999) (71-755): lives at 00D8, 03 at the start.
centipede/infinite-lives|1A041FF0|40000|00D8|03|Infinite lives (Centipede)
# Frogger (1999) (71-756): lives at 020B, 03 at the start.
frogger/infinite-lives|10E4C5CD|100000|020B|03|Infinite lives (Frogger)
# Williams Arcade Classics (1997) (71-722): the games keep lives at different
# addresses, and a cheat applies to every game on the cartridge, so turn on
# only the one for the game being played. Each holds 03, the starting lives.
williams-arcade-classics/joust-robotron-lives|F894065D|100000|00C6|03|Infinite lives, Joust and Robotron only (Williams Arcade Classics)
williams-arcade-classics/defender-lives|F894065D|100000|00DB|03|Infinite lives, Defender and Defender II only (Williams Arcade Classics)
williams-arcade-classics/sinistar-lives|F894065D|100000|00D5|03|Infinite lives, Sinistar only (Williams Arcade Classics)
";

/// Largest cheats file read; real ones are a few kilobytes.
pub const MAX_FILE: u64 = 1 << 20;

/// The built-in definitions.
pub fn builtin() -> Vec<Cheat> {
    parse(BUILTIN).expect("built-in cheats are valid")
}

/// Look up built-in cheats by id, rejecting unknown ids.
pub fn resolve(ids: &[String]) -> Result<Vec<Cheat>, String> {
    resolve_in(&builtin(), ids)
}

/// Look up cheats by id in `all`, rejecting unknown ids.
pub fn resolve_in(all: &[Cheat], ids: &[String]) -> Result<Vec<Cheat>, String> {
    ids.iter()
        .map(|id| {
            all.iter()
                .find(|cheat| cheat.id == *id)
                .cloned()
                .ok_or_else(|| format!("unknown cheat '{id}'"))
        })
        .collect()
}

/// The built-in definitions followed by those in the file at `path` (read up
/// to [`MAX_FILE`]). With `missing_ok`, a file that does not exist gives the
/// built-in definitions alone.
pub fn load_file_with_builtin(path: &std::path::Path, missing_ok: bool) -> Result<Vec<Cheat>, String> {
    let text = match gc_core::file::read_text_capped(path, MAX_FILE) {
        Ok(text) => text,
        Err(gc_core::file::ReadError::Io(error))
            if missing_ok && error.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok(builtin());
        }
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    parse_with_builtin(&text).map_err(|e| format!("Invalid cheats in {}: {e}", path.display()))
}

/// The built-in definitions followed by user definitions parsed from
/// `contents`. User ids must not reuse a built-in id.
pub fn parse_with_builtin(contents: &str) -> Result<Vec<Cheat>, String> {
    let mut cheats = builtin();
    for cheat in parse(contents)? {
        if cheats.iter().any(|other| other.id == cheat.id) {
            return Err(format!(
                "cheat id '{}' is already used by a built-in cheat",
                cheat.id
            ));
        }
        cheats.push(cheat);
    }
    Ok(cheats)
}

/// Most bytes one definition may freeze.
pub const MAX_BYTES: usize = 16;

/// Parse pipe-separated definitions: id|CRC32|size|address|value|name.
/// All numeric fields are hexadecimal. The value is one byte, or up to
/// [`MAX_BYTES`] bytes written from the address upward (`000001` freezes
/// `00`, `00`, `01`). Empty lines and # comments are ignored.
pub fn parse(contents: &str) -> Result<Vec<Cheat>, String> {
    let mut cheats = Vec::new();
    let mut ids = HashSet::new();
    for (index, line) in contents.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let error = |message: &str| format!("line {}: {message}", index + 1);
        let fields: Vec<_> = line.split('|').map(str::trim).collect();
        if fields.len() != 6 {
            return Err(error("expected id|CRC32|size|address|value|name"));
        }
        let id = fields[0];
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/'))
        {
            return Err(error(
                "id must contain only letters, digits, '-', '_' or '/'",
            ));
        }
        if !ids.insert(id.to_owned()) {
            return Err(error("duplicate cheat id"));
        }
        let crc = u32::from_str_radix(fields[1], 16)
            .ok()
            .filter(|_| fields[1].len() == 8)
            .ok_or_else(|| error("CRC32 must be exactly eight hexadecimal digits"))?;
        let size = usize::from_str_radix(fields[2], 16)
            .ok()
            .filter(|size| VALID_SIZES.contains(size))
            .ok_or_else(|| error("size must be a supported cartridge size in hexadecimal"))?;
        let address = u16::from_str_radix(fields[3], 16)
            .map_err(|_| error("address must be four hexadecimal digits at most"))?;
        let bytes = parse_bytes(fields[4]).ok_or_else(|| {
            error("value must be 1 to 16 bytes, as an even number of hexadecimal digits")
        })?;
        if fields[5].is_empty() {
            return Err(error("name must not be empty"));
        }
        let cheat = Cheat {
            id: id.to_owned(),
            name: fields[5].to_owned(),
            cart_crc: crc,
            cart_size: size,
            address,
            bytes,
        };
        if cheat.writes().is_none() {
            return Err(error(
                "address and value must stay within RAM 0080-03FF or E000-FFFF",
            ));
        }
        cheats.push(cheat);
    }
    Ok(cheats)
}

/// A cheat's bytes as its value field shows them, e.g. `000001`.
pub fn value_text(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// The bytes of a hexadecimal value field, two digits each.
fn parse_bytes(text: &str) -> Option<Vec<u8>> {
    if text.is_empty()
        || !text.len().is_multiple_of(2)
        || text.len() / 2 > MAX_BYTES
        || !text.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_definitions() {
        let cheats =
            parse("# comment\nsample/lives|1234ABCD|8000|E123|09|Infinite lives\n").unwrap();
        assert_eq!(cheats[0].address, 0xe123);
        assert_eq!(cheats[0].bytes, [9]);
        let digits = parse("d/health|1234ABCD|8000|0208|000001|Digits").unwrap();
        assert_eq!(digits[0].bytes, [0, 0, 1]);
        for invalid in [
            "id|1234ABCD|8000|0020|09|Registers",
            "id|1234ABCD|8000|A000|09|VRAM",
            "id|1234ABCD|8000|E123|100|Odd digits",
            "id|1234ABCD|8000|E123||No value",
            "id|1234ABCD|8000|E123|0G|Not hex",
            "id|1234ABCD|8000|E123|+1|Sign",
            "id|1234ABCD|8000|E123|000102030405060708090A0B0C0D0E0F10|Too long",
            "id|1234ABCD|8000|03FF|0102|Past on-chip RAM",
            "id|1234ABCD|8000|FFFF|0102|Past the end",
            "id|1234ABCD|8000|10000|01|Address too big",
            "id|1234ABCD|8000|E123|é1|Not ASCII",
            "id|1234ABCD|1234|E123|01|Bad size",
            "id|1234ABC|8000|E123|01|Bad CRC",
            "id|1234ABCD|8000|E123|01|",
            "id|1234ABCD|8000|E123|01|One\nid|1234ABCD|8000|E124|02|Two",
        ] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn cheats_file_is_capped_and_a_missing_one_is_optional() {
        let dir = std::env::temp_dir().join(format!("gc-cheats-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing.txt");
        assert_eq!(load_file_with_builtin(&missing, true).unwrap(), builtin());
        assert!(load_file_with_builtin(&missing, false).is_err());

        let file = dir.join("cheats.txt");
        std::fs::write(&file, "x/y|1234ABCD|8000|E123|0001|Two bytes\n").unwrap();
        let loaded = load_file_with_builtin(&file, false).unwrap();
        assert_eq!(loaded.last().unwrap().bytes, [0, 1]);
        std::fs::write(&file, "x/y|1234ABCD|8000|E123|0|Truncated").unwrap();
        assert!(load_file_with_builtin(&file, true).unwrap_err().starts_with("Invalid cheats"));
        std::fs::File::create(&file).unwrap().set_len(MAX_FILE + 1).unwrap();
        assert!(load_file_with_builtin(&file, true).unwrap_err().starts_with("Could not read"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn builtin_cheats_merge_with_user_definitions() {
        let builtin = builtin();
        assert!(!builtin.is_empty());
        let merged =
            parse_with_builtin("sample/lives|1234ABCD|8000|E123|09|Infinite lives").unwrap();
        assert_eq!(merged.len(), builtin.len() + 1);
        assert_eq!(merged[..builtin.len()], builtin[..]);
        let reused = format!("{}|1234ABCD|8000|E123|09|Clash", builtin[0].id);
        assert!(parse_with_builtin(&reused).is_err());
        assert_eq!(
            resolve(&[builtin[0].id.clone()]).unwrap(),
            vec![builtin[0].clone()]
        );
        assert!(resolve(&["missing".to_owned()]).is_err());
    }
}
