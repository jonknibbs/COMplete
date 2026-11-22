//! Cartridge-specific, opt-in RAM freezes.

use std::collections::HashSet;

use crate::cart::VALID_SIZES;

/// A byte to enforce before each instruction executed from the matching cartridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cheat {
    pub id: String,
    pub name: String,
    pub cart_crc: u32,
    pub cart_size: usize,
    pub address: u16,
    pub value: u8,
}

/// Definitions shipped with the emulator, each verified against the exact
/// cartridge image named in its comment. Uses the same format as `parse`.
pub const BUILTIN: &str = "\
# Batman and Robin (1997) (71-709): health at 02C0 counts down to 00 from
# 14 (full); lives are at 02C1. See docs/batman-and-robin-design.md.
batman-and-robin/no-damage|B336E530|200000|02C0|14|No damage (Batman and Robin)
batman-and-robin/infinite-lives|B336E530|200000|02C1|03|Infinite lives (Batman and Robin)
";

/// The built-in definitions.
pub fn builtin() -> Vec<Cheat> {
    parse(BUILTIN).expect("built-in cheats are valid")
}

/// Look up built-in cheats by id, rejecting unknown ids.
pub fn resolve(ids: &[String]) -> Result<Vec<Cheat>, String> {
    let all = builtin();
    ids.iter()
        .map(|id| {
            all.iter()
                .find(|cheat| cheat.id == *id)
                .cloned()
                .ok_or_else(|| format!("unknown cheat '{id}'"))
        })
        .collect()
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

/// Parse pipe-separated definitions: id|CRC32|size|address|value|name.
/// All numeric fields are hexadecimal. Empty lines and # comments are ignored.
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
            .ok()
            .filter(|address| (0x0080..=0x03ff).contains(address) || *address >= 0xe000)
            .ok_or_else(|| error("address must be RAM 0080-03FF or E000-FFFF"))?;
        let value = u8::from_str_radix(fields[4], 16)
            .map_err(|_| error("value must be a hexadecimal byte"))?;
        if fields[5].is_empty() {
            return Err(error("name must not be empty"));
        }
        cheats.push(Cheat {
            id: id.to_owned(),
            name: fields[5].to_owned(),
            cart_crc: crc,
            cart_size: size,
            address,
            value,
        });
    }
    Ok(cheats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_definitions() {
        let cheats =
            parse("# comment\nsample/lives|1234ABCD|8000|E123|09|Infinite lives\n").unwrap();
        assert_eq!(cheats[0].address, 0xe123);
        assert_eq!(cheats[0].value, 9);
        for invalid in [
            "id|1234ABCD|8000|0020|09|Registers",
            "id|1234ABCD|8000|A000|09|VRAM",
            "id|1234ABCD|8000|E123|100|Bad byte",
            "id|1234ABCD|1234|E123|01|Bad size",
            "id|1234ABC|8000|E123|01|Bad CRC",
            "id|1234ABCD|8000|E123|01|",
            "id|1234ABCD|8000|E123|01|One\nid|1234ABCD|8000|E124|02|Two",
        ] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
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
