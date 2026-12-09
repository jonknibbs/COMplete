//! Fuzz targets: each feeds arbitrary bytes to a parser of a file the user
//! opens, or of what a link-play peer sends, and returns a short outcome
//! signature. A target must never panic;
//! the signature lets the stable runner (`src/main.rs`) keep inputs that
//! reach a new outcome. The cargo-fuzz entry points in `fuzz_targets/` call
//! the same functions.

use gc_core::bios::{INTERNAL_SIZE, KERNEL_SIZE};
use gc_core::{Bios, Cart, System};
use gc_host::colour_pack::{ColourPack, PackSource, Ramp};

/// A target: its name, the function and the seeds it starts from.
pub struct Target {
    pub name: &'static str,
    pub run: fn(&[u8]) -> String,
    pub seeds: fn() -> Vec<Vec<u8>>,
}

pub const TARGETS: &[Target] = &[
    Target { name: "savestate", run: savestate, seeds: savestate_seeds },
    Target { name: "softpatch", run: softpatch, seeds: softpatch_seeds },
    Target { name: "colour_pack", run: colour_pack, seeds: colour_pack_seeds },
    Target { name: "cheats", run: cheats, seeds: cheats_seeds },
    Target { name: "patch_defs", run: patch_defs, seeds: patch_defs_seeds },
    Target { name: "link", run: link, seeds: link_seeds },
];

/// An error message reduced to its lower-case words, without numbers, CRCs
/// or quoted input, so one kind of error with different values counts as
/// one outcome.
fn signature<T, E: ToString>(result: &Result<T, E>) -> String {
    let Err(error) = result else {
        return "ok".to_owned();
    };
    // Quoted input goes; then the first four plain lower-case words, which
    // name the kind of error ("row is wider than", "unknown key").
    let mut quoted = false;
    let unquoted: String = error
        .to_string()
        .chars()
        .filter(|&c| {
            if matches!(c, '\'' | '"' | '`') {
                quoted = !quoted;
                return false;
            }
            !quoted
        })
        .collect();
    unquoted
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|word| !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase()))
        .filter(|&word| word != "line")
        .take(4)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A copy of `data` with its CRC32 trailer (the last 4 bytes, over the rest)
/// made right, so mutations reach the checks behind the checksum.
fn with_fixed_crc(data: &[u8]) -> Option<Vec<u8>> {
    let body = data.len().checked_sub(4)?;
    let mut fixed = data.to_vec();
    let crc = gc_core::crc32::crc32(&fixed[..body]);
    fixed[body..].copy_from_slice(&crc.to_le_bytes());
    Some(fixed)
}

fn system() -> System {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).expect("zero BIOS");
    System::with_registry(bios, gc_enhance::REGISTRY)
}

/// `savestate::inspect`, then `System::load_state` on a fresh machine: the
/// input as it is, and again with its length field and CRC32 made right.
pub fn savestate(data: &[u8]) -> String {
    let raw = signature(&gc_core::savestate::inspect(data));
    let mut fixed = data.to_vec();
    if fixed.len() >= 20 {
        // Header (16 bytes, length at 12..16), body, CRC32 trailer.
        let len = (fixed.len() - 20) as u32;
        fixed[12..16].copy_from_slice(&len.to_le_bytes());
    }
    let fixed = with_fixed_crc(&fixed).unwrap_or(fixed);
    let info = gc_core::savestate::inspect(&fixed);
    let loaded = system().load_state(&fixed);
    format!("{raw}/{}/{}", signature(&info), signature(&loaded))
}

fn savestate_seeds() -> Vec<Vec<u8>> {
    let mut system = system();
    let mut seeds = vec![system.save_state()];
    for _ in 0..3 {
        system.run_frame();
    }
    seeds.push(system.save_state());
    seeds
}

/// The image patches are applied to: 4 KiB of a fixed pattern.
fn patch_source() -> Vec<u8> {
    (0..4096u32).map(|i| (i.wrapping_mul(31) >> 3) as u8).collect()
}

/// `softpatch::apply` against [`patch_source`]: the input as it is, and
/// again with its patch CRC32 made right so BPS actions run.
pub fn softpatch(data: &[u8]) -> String {
    let source = patch_source();
    let raw = signature(&gc_host::softpatch::apply(data, &source));
    let fixed = with_fixed_crc(data).map(|fixed| gc_host::softpatch::apply(&fixed, &source));
    match fixed {
        Some(result) => format!("{raw}/{}", signature(&result)),
        None => raw,
    }
}

/// A BPS variable-length number.
fn bps_number(mut n: usize, out: &mut Vec<u8>) {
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

fn softpatch_seeds() -> Vec<Vec<u8>> {
    let source = patch_source();
    let mut ips = b"PATCH".to_vec();
    ips.extend_from_slice(&[0, 0, 2, 0, 3, 0xA, 0xB, 0xC]);
    ips.extend_from_slice(&[0, 0, 8, 0, 0, 0, 4, 0xEE]);
    ips.extend_from_slice(b"EOF");
    ips.extend_from_slice(&[0, 0x10, 0]);

    // SourceRead 4, TargetRead 2, SourceCopy, TargetCopy.
    let mut target = source[..4].to_vec();
    target.extend_from_slice(&[0x55, 0x66]);
    target.extend_from_slice(&source[100..110]);
    target.extend_from_within(0..3);
    let mut p = b"BPS1".to_vec();
    bps_number(source.len(), &mut p);
    bps_number(target.len(), &mut p);
    bps_number(0, &mut p);
    bps_number((4 - 1) << 2, &mut p);
    bps_number(((2 - 1) << 2) | 1, &mut p);
    p.extend_from_slice(&[0x55, 0x66]);
    bps_number(((10 - 1) << 2) | 2, &mut p);
    bps_number(100 << 1, &mut p);
    bps_number(((3 - 1) << 2) | 3, &mut p);
    bps_number(0, &mut p);
    p.extend_from_slice(&gc_core::crc32::crc32(&source).to_le_bytes());
    p.extend_from_slice(&gc_core::crc32::crc32(&target).to_le_bytes());
    let crc = gc_core::crc32::crc32(&p);
    p.extend_from_slice(&crc.to_le_bytes());
    debug_assert_eq!(gc_host::softpatch::apply(&p, &source), Ok(target));
    vec![ips, p]
}

/// `ColourPack::parse` on the bytes as text.
pub fn colour_pack(data: &[u8]) -> String {
    signature(&ColourPack::parse(&String::from_utf8_lossy(data)))
}

fn colour_pack_seeds() -> Vec<Vec<u8>> {
    let mut rom = vec![0u8; 0x8000];
    rom[5..14].copy_from_slice(gc_core::cart::HEADER_MAGIC);
    let cart = Cart::from_bytes(&rom).expect("32 KiB cart");
    let mut pack = ColourPack::for_cart(&cart);
    pack.set_ramp(1, Ramp::from_base("red", [200, 40, 40])).expect("ramp 1");
    pack.set_ramp(2, Ramp::from_base("blue", [40, 40, 200])).expect("ramp 2");
    for offset in 0x100..0x140 {
        pack.set_pixel(PackSource::Cart, offset, (offset & 3) as u8, Some(1));
    }
    pack.set_pixel(PackSource::Kernel, 0x2000, 1, Some(2));
    vec![pack.to_text().into_bytes()]
}

/// `cheats::parse` on the bytes as text.
pub fn cheats(data: &[u8]) -> String {
    signature(&gc_host::cheats::parse(&String::from_utf8_lossy(data)))
}

fn cheats_seeds() -> Vec<Vec<u8>> {
    vec![gc_host::cheats::BUILTIN.as_bytes().to_vec()]
}

/// `patch_defs::parse` on the bytes as text.
pub fn patch_defs(data: &[u8]) -> String {
    signature(&gc_host::patch_defs::parse(&String::from_utf8_lossy(data)))
}

fn patch_defs_seeds() -> Vec<Vec<u8>> {
    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/scenarios/patch-defs/lights-out-slow-title.toml");
    std::fs::read(example).map(|data| vec![data]).unwrap_or_default()
}

/// Does nothing with what the adapter asks of it.
struct NullBoard;

impl gc_link::adapter::Board for NullBoard {
    fn send(&mut self, _: &[u8]) {}
    fn set_format(&mut self, _: gc_link::protocol::Format) {}
    fn write_console(&mut self, _: u8) {}
    fn set_console_inputs(&mut self, _: gc_link::protocol::Lines) {}
}

/// What a link-play peer sends, as a joining adapter receives it: the
/// protocol decoder and the adapter's handling of every message.
pub fn link(data: &[u8]) -> String {
    let mut adapter = gc_link::adapter::Adapter::joining();
    adapter.connected(&mut NullBoard);
    signature(&adapter.receive(data, &mut NullBoard))
}

fn link_seeds() -> Vec<Vec<u8>> {
    use gc_link::protocol::{Format, HELLO, Lines, LinkMode, Message, Parity, encode};
    let mut stream = HELLO.to_vec();
    for message in [
        Message::Mode(LinkMode::RealTime),
        Message::Lines(Lines { dtr: false, rts: true }),
        Message::Format(Format { baud: 11161, parity: Parity::None, two_stop: false }),
        Message::Byte(0x5A),
        Message::Ping(1),
        Message::Pong(2),
    ] {
        stream.extend_from_slice(encode(message).as_bytes());
    }
    let mut lockstep = HELLO.to_vec();
    lockstep.extend_from_slice(encode(Message::Mode(LinkMode::Lockstep { slice: 512, delay: 9 })).as_bytes());
    lockstep.extend_from_slice(encode(Message::Tick).as_bytes());
    vec![stream, lockstep]
}
