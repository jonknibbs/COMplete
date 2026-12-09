//! `link`: two consoles joined by a Compete.com cable, with an adjustable
//! delay, to see how each link game copes with latency
//! (`docs/link-play-research.md`, step 2).
//!
//! Both consoles start from the same cart, state or fixture (B can start from
//! another fixture) and run in slices of `--slice` CPU cycles. Between slices
//! the cable ([`gc_host::link::cable`]) moves bytes and handshake changes,
//! each arriving `--delay-ms` after it was sent.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use gc_core::crc32::crc32;
use gc_core::system::{CPU_HZ, REFRESH_UHZ, StopReason, vblank_cycle};
use gc_core::uart::WireEvent;
use gc_core::{SCREEN_HEIGHT, SCREEN_WIDTH, System};
use gc_host::link::cable::{Cable, Sent};
use gc_host::link::net::{NetHost, NetLink};
use gc_host::png;

use crate::args::{AnyResult, Press, StateArgs, Tap, parse_press, parse_tap};
use crate::harness::{apply_input, finish_state, start_system_with_carts};

#[derive(clap::Args)]
pub struct LinkArgs {
    /// Cartridge for both consoles (or use --fixture / --load-state).
    #[arg(long)]
    pub cart: Option<PathBuf>,
    /// Start console B from this fixture instead of A's start.
    #[arg(long, value_name = "NAME")]
    pub fixture_b: Option<String>,
    #[arg(long, default_value_t = 600)]
    pub frames: u64,
    /// Milliseconds each byte or line change takes to reach the other console.
    #[arg(long, value_name = "MS", default_value_t = 0.0)]
    pub delay_ms: f64,
    /// Join the consoles through two network link ends over a localhost TCP
    /// connection instead of the in-process cable: an end-to-end check of
    /// the link-play protocol. The delay is then the network's.
    #[arg(long, conflicts_with_all = ["delay_ms", "log"])]
    pub tcp: bool,
    /// CPU cycles each console runs between cable exchanges (553 is about
    /// one bit at the fastest BIOS rate).
    #[arg(long, value_name = "CYCLES", default_value_t = 512)]
    pub slice: u64,
    /// CPU cycles B runs ahead of A before the cable is plugged in. Two real
    /// consoles never share a frame phase; with none, both send their
    /// probes at the same moment and can both claim the master role. The
    /// default is about 0.4 frame.
    #[arg(long, value_name = "CYCLES", default_value_t = 37_000)]
    pub phase_b: u64,
    /// Scripted input for both consoles, as for `run`.
    #[arg(long, value_parser = parse_press)]
    pub press: Vec<Press>,
    /// Scripted input for console A only.
    #[arg(long, value_parser = parse_press)]
    pub press_a: Vec<Press>,
    /// Scripted input for console B only.
    #[arg(long, value_parser = parse_press)]
    pub press_b: Vec<Press>,
    /// Stylus taps for both consoles, as for `run`.
    #[arg(long, value_parser = parse_tap)]
    pub tap: Vec<Tap>,
    #[arg(long, value_parser = parse_tap)]
    pub tap_a: Vec<Tap>,
    #[arg(long, value_parser = parse_tap)]
    pub tap_b: Vec<Tap>,
    /// Write a contact sheet: A and B side by side, every --every frames.
    #[arg(long, value_name = "FILE")]
    pub sheet: Option<PathBuf>,
    #[arg(long, value_name = "N", requires = "sheet")]
    pub every: Option<u64>,
    /// A/B pairs per sheet row.
    #[arg(long, default_value_t = 2, requires = "sheet")]
    pub pairs: usize,
    /// Write every cable event to this file, one line each: A's frame, the
    /// time in ms since the cable was plugged in, the side, and the byte or
    /// the new DTR/RTS.
    #[arg(long, value_name = "FILE")]
    pub log: Option<PathBuf>,
    /// Save console B's state here at the end (--save-state saves A's).
    #[arg(long, value_name = "FILE")]
    pub save_state_b: Option<PathBuf>,
    #[command(flatten)]
    pub state: StateArgs,
}

/// Most A/B pairs a sheet holds.
const MAX_SHEET_PAIRS: usize = 32;

/// One console: its machine, the frame its script counts from, its input.
struct Console {
    sys: System,
    start: u64,
    base_cycles: u64,
    press: Vec<Press>,
    tap: Vec<Tap>,
    last_crc: u32,
    screen_changes: u64,
}

impl Console {
    fn new(sys: System, start: u64, press: Vec<Press>, tap: Vec<Tap>) -> Self {
        let last_crc = crc32(&sys.framebuffer()[..]);
        let base_cycles = sys.cycles();
        Console {
            sys,
            start,
            base_cycles,
            press,
            tap,
            last_crc,
            screen_changes: 0,
        }
    }

    /// Cycles run since the cable was plugged in.
    fn elapsed(&self) -> u64 {
        self.sys.cycles() - self.base_cycles
    }

    fn run_to(&mut self, elapsed: u64) {
        let reason = self.sys.run_until(self.base_cycles + elapsed);
        if reason != StopReason::Done {
            eprintln!("stopped: {reason:?}");
        }
    }

    /// After a frame: counts the screen if it changed.
    fn frame_done(&mut self) {
        let crc = crc32(&self.sys.framebuffer()[..]);
        if crc != self.last_crc {
            self.screen_changes += 1;
            self.last_crc = crc;
        }
    }
}

pub fn run(roms: &Option<PathBuf>, args: LinkArgs) -> AnyResult<()> {
    let both = |own: &[Press]| [&args.press[..], own].concat();
    let taps = |own: &[Tap]| [&args.tap[..], own].concat();
    let (sys_a, start_a) = start_system_with_carts(roms, [args.cart.clone(), None], &args.state)?;
    let mut state_b = args.state.clone();
    state_b.save_state = args.save_state_b.clone();
    let mut cart_b = args.cart.clone();
    if let Some(fixture) = &args.fixture_b {
        // The fixture supplies B's cart, patches and state.
        state_b.fixture = Some(fixture.clone());
        state_b.load_state = None;
        state_b.patches = crate::args::PatchArgs::default();
        cart_b = None;
    }
    let (sys_b, start_b) = start_system_with_carts(roms, [cart_b, None], &state_b)?;
    let mut consoles = [
        Console::new(sys_a, start_a, both(&args.press_a), taps(&args.tap_a)),
        Console::new(sys_b, start_b, both(&args.press_b), taps(&args.tap_b)),
    ];
    let b = &mut consoles[1];
    b.run_to(args.phase_b);
    b.base_cycles = b.sys.cycles();
    let delay = (args.delay_ms.max(0.0) * CPU_HZ as f64 / 1000.0).round() as u64;
    let mut joint = if args.tcp {
        Joint::tcp()?
    } else {
        Joint::Cable(Cable::new(delay))
    };
    let mut log = String::new();
    let every = args.every.unwrap_or(args.frames / 16).max(1);
    let mut sheet: Vec<Vec<u8>> = Vec::new();

    for n in 1..=args.frames {
        for c in &mut consoles {
            apply_input(&mut c.sys, c.start, &c.press, &c.tap);
        }
        let end = vblank_cycle(consoles[0].sys.frame() + 1) - consoles[0].base_cycles;
        run_frame_linked(&mut consoles, &mut joint, end, args.slice.max(1));
        for c in &mut consoles {
            c.frame_done();
        }
        if let (Some(_), Joint::Cable(cable)) = (&args.log, &mut joint) {
            write_log(&mut log, &cable.take_log(), consoles[0].sys.frame());
        }
        if args.sheet.is_some() && n.is_multiple_of(every) && sheet.len() < 2 * MAX_SHEET_PAIRS {
            sheet.extend(consoles.iter().map(|c| c.sys.framebuffer_rgba()));
        }
    }

    print_summary(&consoles, &joint, args.frames, args.delay_ms);
    if let Some(path) = &args.log {
        std::fs::write(path, log)?;
        println!("wrote {}", path.display());
    }
    if let Some(path) = &args.sheet {
        write_sheet(path, &sheet, args.pairs, every)?;
    }
    let [a, b] = &consoles;
    finish_state(&a.sys, &args.state)?;
    finish_state(&b.sys, &state_b)
}

/// Runs both consoles to `end` (cycles since the start) in slices, moving
/// the cable's signals between slices.
fn run_frame_linked(consoles: &mut [Console; 2], joint: &mut Joint, end: u64, slice: u64) {
    while consoles[0].elapsed() < end {
        let target = (consoles[0].elapsed() + slice).min(end);
        for c in consoles.iter_mut() {
            c.run_to(target);
        }
        let [a, b] = consoles;
        joint.exchange(target, a.sys.link_mut(), b.sys.link_mut());
    }
}

/// What joins the two consoles.
enum Joint {
    Cable(Cable),
    /// Two network link ends connected over localhost.
    Tcp(Box<[NetLink; 2]>),
}

impl Joint {
    /// Two link ends, connected to each other over localhost.
    fn tcp() -> AnyResult<Self> {
        let host = NetHost::listen("127.0.0.1:0")?;
        let a = NetLink::new(std::net::TcpStream::connect(host.local_addr()?)?)?;
        let started = std::time::Instant::now();
        loop {
            if let Some(b) = host.accept()? {
                return Ok(Joint::Tcp(Box::new([a, b])));
            }
            if started.elapsed() > std::time::Duration::from_secs(5) {
                return Err("the localhost link did not connect".into());
            }
        }
    }

    fn exchange(&mut self, now: u64, a: &mut gc_core::uart::Uart, b: &mut gc_core::uart::Uart) {
        match self {
            Joint::Cable(cable) => cable.exchange(now, [a, b]),
            Joint::Tcp(links) => {
                links[0].exchange(a);
                links[1].exchange(b);
            }
        }
    }

    /// Bytes side `side` sent, how many were lost, and when it last sent one
    /// (the network ends do not keep times).
    fn side(&self, side: usize) -> (u64, u64, Option<u64>) {
        match self {
            Joint::Cable(c) => (c.bytes_sent(side), c.dropped(side), c.last_byte(side)),
            Joint::Tcp(links) => {
                let (own, other) = (links[side].stats(), links[1 - side].stats());
                (own.bytes_sent, other.dropped, None)
            }
        }
    }

    fn closed(&self) -> Option<&str> {
        match self {
            Joint::Cable(_) => None,
            Joint::Tcp(links) => links.iter().find_map(NetLink::closed),
        }
    }
}

/// One line per event: A's frame, ms since plug-in, side, and the byte or
/// the new DTR/RTS.
fn write_log(out: &mut String, sent: &[Sent], frame: u64) {
    for s in sent {
        let side = ["A", "B"][s.side];
        let ms = s.time as f64 * 1000.0 / CPU_HZ as f64;
        let _ = match s.event {
            WireEvent::Byte(byte) => writeln!(out, "{frame} {ms:.3} {side} {byte:02X}"),
            WireEvent::Lines(l) => {
                writeln!(
                    out,
                    "{frame} {ms:.3} {side} dtr={} rts={}",
                    l.dtr as u8, l.rts as u8
                )
            }
        };
    }
}

fn print_summary(consoles: &[Console; 2], joint: &Joint, frames: u64, delay_ms: f64) {
    let ms = |cycles: u64| cycles as f64 * 1000.0 / CPU_HZ as f64;
    match joint {
        Joint::Cable(_) => println!("delay {delay_ms} ms, {frames} frames"),
        Joint::Tcp(links) => println!(
            "localhost TCP, {frames} frames, round trip {}",
            links[0]
                .rtt()
                .map_or("not measured".to_owned(), |d| format!(
                    "{:.3} ms",
                    d.as_secs_f64() * 1000.0
                )),
        ),
    }
    if let Some(why) = joint.closed() {
        println!("link closed: {why}");
    }
    for (side, c) in consoles.iter().enumerate() {
        let (sent, lost, last) = joint.side(side);
        let last = match (joint, last) {
            (Joint::Tcp(_), _) => "time not kept".to_owned(),
            (_, Some(t)) => format!("at {:.0} ms", ms(t)),
            _ => "never".to_owned(),
        };
        let fps = REFRESH_UHZ as f64 / 1e6;
        println!(
            "{}: sent {} bytes, {} lost (receiver off), last {last}; {} screen changes ({:.1}/s); frame crc {:08X}",
            ["A", "B"][side],
            sent,
            lost,
            c.screen_changes,
            c.screen_changes as f64 * fps / frames.max(1) as f64,
            c.last_crc,
        );
    }
}

/// A sheet of A/B pairs, `pairs` pairs per row.
fn write_sheet(path: &Path, tiles: &[Vec<u8>], pairs: usize, every: u64) -> AnyResult<()> {
    let refs: Vec<&[u8]> = tiles.iter().map(|t| &t[..]).collect();
    let cols = 2 * pairs.max(1);
    let (w, h, rgba) = png::contact_sheet(SCREEN_WIDTH, SCREEN_HEIGHT, cols, &refs, [255, 0, 255]);
    std::fs::write(path, png::encode_rgba(w, h, &rgba))?;
    println!(
        "wrote {} ({w}x{h}): {} A|B pairs, every {every} frames",
        path.display(),
        tiles.len() / 2
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::test_system;

    #[test]
    fn linked_frames_end_at_a_s_vblank_with_b_out_of_phase() {
        let console = |sys: System| Console::new(sys, 0, Vec::new(), Vec::new());
        let mut consoles = [console(test_system()), console(test_system())];
        let b = &mut consoles[1];
        b.run_to(37_000);
        b.base_cycles = b.sys.cycles();
        let mut joint = Joint::Cable(Cable::new(100));
        for frame in 1..=3 {
            if frame == 2 {
                consoles[0].sys.link_mut().test_send(0x42);
            }
            let end = vblank_cycle(consoles[0].sys.frame() + 1) - consoles[0].base_cycles;
            run_frame_linked(&mut consoles, &mut joint, end, 512);
            assert_eq!(consoles[0].sys.frame(), frame);
            // Each console may overshoot by at most one instruction.
            for c in &consoles {
                assert!(
                    c.elapsed() >= end && c.elapsed() < end + 64,
                    "{}",
                    c.elapsed()
                );
            }
        }
        assert_eq!(joint.side(0).0, 1);
        assert_eq!(joint.side(0).1, 1, "B's receiver is off");
    }
}
