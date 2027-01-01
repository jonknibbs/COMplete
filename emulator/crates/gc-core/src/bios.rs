//! System ROM ("BIOS") loading and validation.
//!
//! The Game.com has two system ROMs:
//! * a 4 KiB internal ROM inside the SM8521, mapped at 0x1000-0x1FFF;
//! * a 256 KiB external "kernel" ROM, banked into 0x2000-0x9FFF via MMU values < 0x20.
//!
//! The user must supply their own dumps; nothing is bundled.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::crc32::crc32;

/// Environment variable naming the directory that holds the BIOS (and
/// usually the cartridges).
pub const ROM_DIR_ENV: &str = "GC_ROM_DIR";

/// The ROM directory to use when none is given: `$GC_ROM_DIR` if set,
/// otherwise the repository's `Roms` folder when this is a development
/// checkout that has one.
pub fn default_rom_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(ROM_DIR_ENV) {
        return Some(PathBuf::from(dir));
    }
    let repo = dev_checkout_root()?.join("Roms");
    repo.is_dir().then_some(repo)
}

/// The root of the repository this was built from (the folder holding
/// `emulator/`), so development builds find the checkout's `Roms` folder and
/// sibling repositories. `None` in packaged builds (`--cfg gc_dist`, set by
/// `tools/package.sh`), which must not carry the build machine's paths.
pub fn dev_checkout_root() -> Option<PathBuf> {
    #[cfg(gc_dist)]
    return None;
    #[cfg(not(gc_dist))]
    Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
}

pub const INTERNAL_SIZE: usize = 0x1000;
pub const KERNEL_SIZE: usize = 0x4_0000;

/// CRC-32 of the known-good internal ROM dump (matches MAME's `internal.bin`).
pub const INTERNAL_CRC: u32 = 0xA0CE_C361;
/// CRC-32 of the known-good external ROM dump (matches MAME's `external.bin`).
pub const KERNEL_CRC: u32 = 0xE235_A589;

/// Every release of the COMplete open BIOS starts kernel bank 2 with its
/// name, where the original has Tiger's copyright line.
pub const OPEN_BIOS_NAME: &[u8] = b"COMplete\0";
pub const OPEN_BIOS_NAME_AT: usize = 0x4000;

#[derive(Debug)]
pub enum BiosError {
    Io(PathBuf, std::io::Error),
    BadSize {
        what: &'static str,
        expected: usize,
        actual: usize,
    },
    NotFound {
        dir: PathBuf,
        what: &'static str,
    },
}

impl fmt::Display for BiosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BiosError::Io(p, e) => write!(f, "{}: {e}", p.display()),
            BiosError::BadSize {
                what,
                expected,
                actual,
            } => {
                write!(f, "{what} ROM must be {expected} bytes, got {actual}")
            }
            BiosError::NotFound { dir, what } => {
                write!(f, "no {what} ROM found in {}", dir.display())
            }
        }
    }
}

impl std::error::Error for BiosError {}

#[derive(Clone)]
pub struct Bios {
    pub internal: Box<[u8; INTERNAL_SIZE]>,
    pub kernel: Box<[u8; KERNEL_SIZE]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BiosInfo {
    pub internal_crc: u32,
    pub kernel_crc: u32,
}

impl BiosInfo {
    pub fn internal_known(&self) -> bool {
        self.internal_crc == INTERNAL_CRC
    }
    pub fn kernel_known(&self) -> bool {
        self.kernel_crc == KERNEL_CRC
    }
}

impl Bios {
    pub fn from_bytes(internal: &[u8], kernel: &[u8]) -> Result<Self, BiosError> {
        if internal.len() != INTERNAL_SIZE {
            return Err(BiosError::BadSize {
                what: "internal",
                expected: INTERNAL_SIZE,
                actual: internal.len(),
            });
        }
        if kernel.len() != KERNEL_SIZE {
            return Err(BiosError::BadSize {
                what: "external",
                expected: KERNEL_SIZE,
                actual: kernel.len(),
            });
        }
        let mut i = Box::new([0u8; INTERNAL_SIZE]);
        i.copy_from_slice(internal);
        let mut k = Box::new([0u8; KERNEL_SIZE]);
        k.copy_from_slice(kernel);
        Ok(Bios {
            internal: i,
            kernel: k,
        })
    }

    pub fn load(internal: &Path, kernel: &Path) -> Result<Self, BiosError> {
        let i = read_part(internal, "internal", INTERNAL_SIZE)?;
        let k = read_part(kernel, "external", KERNEL_SIZE)?;
        Self::from_bytes(&i, &k)
    }

    /// Finds the two BIOS files in a directory by size, preferring known-good CRCs.
    /// See [`default_rom_dir`] for where frontends look by default.
    pub fn find_in_dir(dir: &Path) -> Result<Self, BiosError> {
        let (internal, kernel) = Self::find_paths_in_dir(dir)?;
        Self::load(&internal, &kernel)
    }

    /// Paths of the internal and external BIOS files [`Bios::find_in_dir`] would load.
    pub fn find_paths_in_dir(dir: &Path) -> Result<(PathBuf, PathBuf), BiosError> {
        let entries = std::fs::read_dir(dir).map_err(|e| BiosError::Io(dir.to_owned(), e))?;
        let mut internal: Option<(bool, PathBuf)> = None;
        let mut kernel: Option<(bool, PathBuf)> = None;
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for path in paths {
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let len = meta.len() as usize;
            let is_cart = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("tgc"));
            if is_cart || (len != INTERNAL_SIZE && len != KERNEL_SIZE) {
                continue;
            }
            let Ok(data) = crate::file::read_capped(&path, len as u64) else {
                continue;
            };
            let crc = crc32(&data);
            if len == INTERNAL_SIZE {
                let good = crc == INTERNAL_CRC;
                if internal.as_ref().is_none_or(|(g, _)| !*g && good) {
                    internal = Some((good, path));
                }
            } else {
                let good = crc == KERNEL_CRC;
                if kernel.as_ref().is_none_or(|(g, _)| !*g && good) {
                    kernel = Some((good, path));
                }
            }
        }
        let internal = internal.ok_or_else(|| BiosError::NotFound {
            dir: dir.to_owned(),
            what: "4 KiB internal",
        })?;
        let kernel = kernel.ok_or_else(|| BiosError::NotFound {
            dir: dir.to_owned(),
            what: "256 KiB external",
        })?;
        Ok((internal.1, kernel.1))
    }

    /// Whether this is the COMplete open BIOS, in any release.
    pub fn is_open(&self) -> bool {
        self.kernel[OPEN_BIOS_NAME_AT..].starts_with(OPEN_BIOS_NAME)
    }

    pub fn info(&self) -> BiosInfo {
        BiosInfo {
            internal_crc: crc32(&self.internal[..]),
            kernel_crc: crc32(&self.kernel[..]),
        }
    }
}

/// Reads one BIOS file, refusing anything larger than its `size`.
fn read_part(path: &Path, what: &'static str, size: usize) -> Result<Vec<u8>, BiosError> {
    crate::file::read_capped(path, size as u64).map_err(|e| match e {
        crate::file::ReadError::Io(e) => BiosError::Io(path.to_owned(), e),
        crate::file::ReadError::TooLarge { len, .. } => BiosError::BadSize {
            what,
            expected: size,
            actual: usize::try_from(len).unwrap_or(usize::MAX),
        },
    })
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_refuses_an_oversized_file_without_reading_it_all() {
        let dir = std::env::temp_dir().join(format!("gc-core-bios-big-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (internal, kernel) = (dir.join("internal.bin"), dir.join("external.bin"));
        std::fs::write(&internal, vec![0u8; INTERNAL_SIZE + 1]).unwrap();
        std::fs::write(&kernel, vec![0u8; KERNEL_SIZE]).unwrap();
        let result = Bios::load(&internal, &kernel);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(
            result,
            Err(BiosError::BadSize { what: "internal", actual, .. }) if actual == INTERNAL_SIZE + 1
        ));
    }
}
