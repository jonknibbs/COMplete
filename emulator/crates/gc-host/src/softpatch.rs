//! External cartridge patch files (IPS and BPS), applied in memory.
//!
//! A patch file turns a cartridge image into a modified one (a translation,
//! hack or fix) without changing the file on disk. The result is a different
//! image with its own CRC-32, so save states, built-in patches and the
//! compatibility database treat it as a separate cartridge. Distribute patch
//! files only, never ROMs.
//!
//! - IPS: `PATCH`, then records of a 3-byte offset, 2-byte size and data (size
//!   0 means a run: 2-byte count and 1 fill byte), then `EOF` and an optional
//!   3-byte truncation size. IPS has no checksum, so it cannot tell whether
//!   it was made for this image.
//! - BPS: `BPS1` with source, target and patch CRC-32s, all checked.
//!   [`create_bps`] makes one.

use std::fmt;
use std::path::Path;

use gc_core::crc32::crc32;

/// Largest image a patch may produce (the 2 MiB cartridge space).
const MAX_TARGET: usize = 0x20_0000;

/// Largest patch file read: room for a whole replacement image plus its
/// records, with plenty to spare.
pub const MAX_PATCH_FILE: u64 = 4 * MAX_TARGET as u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Ips,
    Bps,
}

impl Format {
    /// The format of a patch file, by its magic bytes.
    pub fn detect(patch: &[u8]) -> Option<Format> {
        if patch.starts_with(b"PATCH") {
            Some(Format::Ips)
        } else if patch.starts_with(b"BPS1") {
            Some(Format::Bps)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SoftPatchError {
    UnknownFormat,
    Truncated,
    TooLarge(usize),
    /// BPS: the patch was made for another image.
    SourceMismatch { expected: u32, actual: u32, expected_size: usize, actual_size: usize },
    /// BPS: the patch file is damaged.
    PatchCrc { expected: u32, actual: u32 },
    /// BPS: the result does not match the patch's target checksum.
    TargetCrc { expected: u32, actual: u32 },
    /// BPS: an action reads outside its source or target.
    BadAction(usize),
}

impl fmt::Display for SoftPatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SoftPatchError::UnknownFormat => write!(f, "not an IPS or BPS patch"),
            SoftPatchError::Truncated => write!(f, "patch file is truncated"),
            SoftPatchError::TooLarge(n) => {
                write!(f, "patch makes a {n}-byte image, larger than a cartridge")
            }
            SoftPatchError::SourceMismatch { expected, actual, expected_size, actual_size } => {
                write!(
                    f,
                    "patch is for another image (CRC32 {expected:08X}, {expected_size} bytes), \
                     not this one (CRC32 {actual:08X}, {actual_size} bytes)"
                )
            }
            SoftPatchError::PatchCrc { expected, actual } => {
                write!(f, "patch file is damaged (CRC32 {actual:08X}, expected {expected:08X})")
            }
            SoftPatchError::TargetCrc { expected, actual } => write!(
                f,
                "patched image has CRC32 {actual:08X}, expected {expected:08X}"
            ),
            SoftPatchError::BadAction(at) => write!(f, "invalid patch action at byte {at}"),
        }
    }
}

impl std::error::Error for SoftPatchError {}

/// Applies an IPS or BPS patch to `source` and returns the new image.
pub fn apply(patch: &[u8], source: &[u8]) -> Result<Vec<u8>, SoftPatchError> {
    match Format::detect(patch) {
        Some(Format::Ips) => apply_ips(patch, source),
        Some(Format::Bps) => apply_bps(patch, source),
        None => Err(SoftPatchError::UnknownFormat),
    }
}

/// Reads `path` and applies it to `source`.
pub fn apply_file(path: &Path, source: &[u8]) -> Result<Vec<u8>, String> {
    let patch = gc_core::file::read_capped(path, MAX_PATCH_FILE)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    apply(&patch, source).map_err(|e| format!("{}: {e}", path.display()))
}

/// The patch files next to a cartridge that frontends apply automatically:
/// `<stem>.bps`, then `<stem>.ips`, whichever exists first.
pub fn sibling(cart: &Path) -> Option<std::path::PathBuf> {
    ["bps", "ips", "BPS", "IPS"]
        .iter()
        .map(|ext| cart.with_extension(ext))
        .find(|p| p.is_file())
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], SoftPatchError> {
        let end = self.pos.checked_add(n).ok_or(SoftPatchError::Truncated)?;
        let out = self.data.get(self.pos..end).ok_or(SoftPatchError::Truncated)?;
        self.pos = end;
        Ok(out)
    }

    fn be(&mut self, n: usize) -> Result<usize, SoftPatchError> {
        Ok(self.bytes(n)?.iter().fold(0, |acc, &b| acc << 8 | usize::from(b)))
    }

    /// BPS variable-length number.
    fn number(&mut self) -> Result<usize, SoftPatchError> {
        let mut data: u64 = 0;
        let mut shift: u64 = 1;
        loop {
            let x = u64::from(self.bytes(1)?[0]);
            data = data
                .checked_add((x & 0x7F).checked_mul(shift).ok_or(SoftPatchError::Truncated)?)
                .ok_or(SoftPatchError::Truncated)?;
            if x & 0x80 != 0 {
                break;
            }
            shift = shift.checked_mul(128).ok_or(SoftPatchError::Truncated)?;
            data = data.checked_add(shift).ok_or(SoftPatchError::Truncated)?;
        }
        usize::try_from(data).map_err(|_| SoftPatchError::Truncated)
    }
}

fn apply_ips(patch: &[u8], source: &[u8]) -> Result<Vec<u8>, SoftPatchError> {
    let mut r = Reader { data: patch, pos: 5 };
    let mut out = source.to_vec();
    let write = |out: &mut Vec<u8>, offset: usize, data: &[u8]| {
        let end = offset.checked_add(data.len()).ok_or(SoftPatchError::TooLarge(usize::MAX))?;
        if end > MAX_TARGET {
            return Err(SoftPatchError::TooLarge(end));
        }
        if out.len() < end {
            out.resize(end, 0);
        }
        out[offset..end].copy_from_slice(data);
        Ok(())
    };
    loop {
        let head = r.bytes(3)?;
        if head == b"EOF" {
            break;
        }
        let offset = head.iter().fold(0, |acc, &b| acc << 8 | usize::from(b));
        let size = r.be(2)?;
        if size == 0 {
            let count = r.be(2)?;
            let value = r.bytes(1)?[0];
            write(&mut out, offset, &vec![value; count])?;
        } else {
            let data = r.bytes(size)?;
            write(&mut out, offset, data)?;
        }
    }
    // Lunar IPS truncation extension.
    if let Ok(size) = r.be(3) {
        out.truncate(size);
    }
    Ok(out)
}

fn apply_bps(patch: &[u8], source: &[u8]) -> Result<Vec<u8>, SoftPatchError> {
    if patch.len() < 4 + 12 {
        return Err(SoftPatchError::Truncated);
    }
    let footer = &patch[patch.len() - 12..];
    let le = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let (source_crc, target_crc, patch_crc) = (le(&footer[0..]), le(&footer[4..]), le(&footer[8..]));
    let actual = crc32(&patch[..patch.len() - 4]);
    if actual != patch_crc {
        return Err(SoftPatchError::PatchCrc { expected: patch_crc, actual });
    }
    let mut r = Reader { data: &patch[..patch.len() - 12], pos: 4 };
    let source_size = r.number()?;
    let target_size = r.number()?;
    let metadata = r.number()?;
    r.bytes(metadata)?;
    let actual = crc32(source);
    if source_size != source.len() || actual != source_crc {
        return Err(SoftPatchError::SourceMismatch {
            expected: source_crc,
            actual,
            expected_size: source_size,
            actual_size: source.len(),
        });
    }
    if target_size > MAX_TARGET {
        return Err(SoftPatchError::TooLarge(target_size));
    }
    let mut out: Vec<u8> = Vec::with_capacity(target_size);
    let (mut source_rel, mut target_rel) = (0usize, 0usize);
    let offset = |base: usize, r: &mut Reader, at: usize| -> Result<usize, SoftPatchError> {
        let data = r.number()?;
        let delta = data >> 1;
        if data & 1 != 0 {
            base.checked_sub(delta).ok_or(SoftPatchError::BadAction(at))
        } else {
            base.checked_add(delta).ok_or(SoftPatchError::BadAction(at))
        }
    };
    while r.pos < r.data.len() {
        let at = r.pos;
        let data = r.number()?;
        let len = (data >> 2) + 1;
        let bad = || SoftPatchError::BadAction(at);
        if out.len().checked_add(len).is_none_or(|end| end > target_size) {
            return Err(SoftPatchError::BadAction(at));
        }
        match data & 3 {
            0 => {
                let start = out.len();
                let end = start.checked_add(len).ok_or_else(bad)?;
                let bytes = source.get(start..end).ok_or_else(bad)?;
                out.extend_from_slice(bytes);
            }
            1 => out.extend_from_slice(r.bytes(len)?),
            2 => {
                source_rel = offset(source_rel, &mut r, at)?;
                let end = source_rel.checked_add(len).ok_or_else(bad)?;
                let bytes = source.get(source_rel..end).ok_or_else(bad)?;
                out.extend_from_slice(bytes);
                source_rel = end;
            }
            _ => {
                target_rel = offset(target_rel, &mut r, at)?;
                // May overlap the bytes being written: copy one at a time.
                for _ in 0..len {
                    let b = *out.get(target_rel).ok_or_else(bad)?;
                    out.push(b);
                    target_rel += 1;
                }
            }
        }
    }
    if out.len() != target_size {
        return Err(SoftPatchError::Truncated);
    }
    let actual = crc32(&out);
    if actual != target_crc {
        return Err(SoftPatchError::TargetCrc { expected: target_crc, actual });
    }
    Ok(out)
}

/// Shortest run of unchanged or repeated bytes that gets its own action.
const MIN_RUN: usize = 8;

/// Makes the BPS patch that turns `source` into `target`. Bytes that match
/// the source at the same offset are referred to, not copied (except for a
/// few between changes), so the patch holds the changes only.
pub fn create_bps(source: &[u8], target: &[u8]) -> Vec<u8> {
    let mut actions = Vec::new();
    // Bytes from `literal` to `at` are waiting to be written out.
    let (mut at, mut literal) = (0, 0);
    // Where the last target copy ended.
    let mut target_rel = 0;
    let flush = |actions: &mut Vec<u8>, from: usize, to: usize| {
        if from < to {
            number((to - from - 1) << 2 | 1, actions);
            actions.extend_from_slice(&target[from..to]);
        }
    };
    while at < target.len() {
        let rest = &target[at..];
        let same = rest.iter().zip(source.iter().skip(at)).take_while(|(a, b)| a == b).count();
        let repeat = rest.iter().take_while(|&&b| b == rest[0]).count();
        if same >= MIN_RUN || same == rest.len() {
            flush(&mut actions, literal, at);
            number((same - 1) << 2, &mut actions);
            at += same;
            literal = at;
        } else if repeat > MIN_RUN {
            // The first byte, then a copy that overlaps itself.
            flush(&mut actions, literal, at + 1);
            number((repeat - 2) << 2 | 3, &mut actions);
            number((at - target_rel) << 1, &mut actions);
            target_rel = at + repeat - 1;
            at += repeat;
            literal = at;
        } else {
            at += 1;
        }
    }
    flush(&mut actions, literal, at);

    let mut patch = b"BPS1".to_vec();
    for n in [source.len(), target.len(), 0] {
        number(n, &mut patch);
    }
    patch.extend_from_slice(&actions);
    patch.extend_from_slice(&crc32(source).to_le_bytes());
    patch.extend_from_slice(&crc32(target).to_le_bytes());
    let crc = crc32(&patch);
    patch.extend_from_slice(&crc.to_le_bytes());
    patch
}

/// Writes a BPS variable-length number.
fn number(mut n: usize, out: &mut Vec<u8>) {
    loop {
        let x = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 {
            out.push(0x80 | x);
            return;
        }
        out.push(x);
        n -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A BPS patch built from `actions` (already encoded).
    fn bps(source: &[u8], target: &[u8], actions: &[u8]) -> Vec<u8> {
        let mut p = b"BPS1".to_vec();
        number(source.len(), &mut p);
        number(target.len(), &mut p);
        number(0, &mut p);
        p.extend_from_slice(actions);
        p.extend_from_slice(&crc32(source).to_le_bytes());
        p.extend_from_slice(&crc32(target).to_le_bytes());
        let crc = crc32(&p);
        p.extend_from_slice(&crc.to_le_bytes());
        p
    }

    #[test]
    fn ips_records_runs_growth_and_truncation() {
        let source = vec![0u8; 16];
        let mut p = b"PATCH".to_vec();
        p.extend_from_slice(&[0, 0, 2, 0, 3, 0xA, 0xB, 0xC]); // write 3 bytes at 2
        p.extend_from_slice(&[0, 0, 8, 0, 0, 0, 4, 0xEE]); // run of 4 at 8
        p.extend_from_slice(&[0, 0, 18, 0, 1, 0x77]); // grow to 19
        p.extend_from_slice(b"EOF");
        let out = apply(&p, &source).unwrap();
        assert_eq!(out.len(), 19);
        assert_eq!(&out[2..5], &[0xA, 0xB, 0xC]);
        assert_eq!(&out[8..12], &[0xEE; 4]);
        assert_eq!(out[18], 0x77);
        p.extend_from_slice(&[0, 0, 10]);
        assert_eq!(apply(&p, &source).unwrap().len(), 10);
        assert_eq!(apply(&p[..p.len() - 9], &source), Err(SoftPatchError::Truncated));
    }

    #[test]
    fn bps_actions_and_checksums() {
        let source: Vec<u8> = (0..32).collect();
        let mut target = source.clone();
        target[4..7].copy_from_slice(&[0xAA, 0xBB, 0xCC]);
        target.extend_from_slice(&[29, 30, 31, 29, 30]); // overlapping copy
        target.extend_from_slice(&source[0..2]);
        let mut a = Vec::new();
        number((4 - 1) << 2, &mut a); // SourceRead 4
        number(((3 - 1) << 2) | 1, &mut a); // TargetRead 3
        a.extend_from_slice(&[0xAA, 0xBB, 0xCC]);
        number(((25 - 1) << 2) | 2, &mut a); // SourceCopy 25 from 7
        number(7 << 1, &mut a);
        number(((5 - 1) << 2) | 3, &mut a); // TargetCopy 5 from 29
        number(29 << 1, &mut a);
        number(((2 - 1) << 2) | 2, &mut a); // SourceCopy 2 from 0 (back 32)
        number((32 << 1) | 1, &mut a);
        let p = bps(&source, &target, &a);
        assert_eq!(apply(&p, &source).unwrap(), target);

        let mut other = source.clone();
        other[0] = 9;
        assert!(matches!(apply(&p, &other), Err(SoftPatchError::SourceMismatch { .. })));
        let mut damaged = p.clone();
        damaged[6] ^= 1;
        assert!(matches!(apply(&damaged, &source), Err(SoftPatchError::PatchCrc { .. })));
        assert_eq!(apply(b"nope", &source), Err(SoftPatchError::UnknownFormat));
    }

    #[test]
    fn created_patches_apply_and_hold_only_the_changes() {
        let source: Vec<u8> = (0..4000u32).map(|n| ((n * n) >> 3) as u8).collect();
        let mut target = source.clone();
        target[100..103].copy_from_slice(b"new");
        target[107] ^= 1; // too close to the last change for its own copy
        target[1000..2000].fill(0);
        target[2500..2600].fill(0xFF);
        let patch = create_bps(&source, &target);
        assert_eq!(apply(&patch, &source).unwrap(), target);
        assert!(patch.len() < 80, "{} bytes", patch.len());
        for other in [&source[..], &source[..3000], &[], &[7; 5000], b"ab"] {
            assert_eq!(apply(&create_bps(&source, other), &source).unwrap(), other);
        }
    }

    #[test]
    fn bps_offsets_near_the_top_of_memory_are_rejected() {
        let source: Vec<u8> = (0..8).collect();
        let target = source[..4].to_vec();
        for delta in [usize::MAX >> 2, (usize::MAX >> 1) - 1, usize::MAX >> 1] {
            for action in [2, 3] {
                let mut a = Vec::new();
                number(((4 - 1) << 2) | action, &mut a); // copy 4
                number(delta << 1, &mut a); // forward by `delta`
                let p = bps(&source, &target, &a);
                assert!(apply(&p, &source).is_err(), "delta {delta:#x} action {action}");
            }
        }
        // A forward step, then a second huge step: the sum must not wrap.
        let mut a = Vec::new();
        number(2, &mut a); // SourceCopy 1
        number((usize::MAX >> 1) << 1, &mut a);
        number(2, &mut a); // SourceCopy 1
        number((usize::MAX >> 1) << 1, &mut a);
        let p = bps(&source, &target, &a);
        assert!(apply(&p, &source).is_err());
    }

    #[test]
    fn apply_file_refuses_an_oversized_patch() {
        let path = std::env::temp_dir().join(format!("gc-host-big-{}.ips", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_PATCH_FILE + 1).unwrap();
        drop(file);
        let result = apply_file(&path, &[0; 16]);
        std::fs::remove_file(&path).unwrap();
        assert!(result.unwrap_err().contains("limit"));
    }
}
