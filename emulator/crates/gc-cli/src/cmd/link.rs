//! `link`: two consoles joined by a Compete.com cable, with an adjustable
//! delay, to see how each link game copes with latency
//! (`docs/link-play-research.md`, step 2). With `--consoles 3` or 4 the cable
//! is a ring (research section 7): each console reaches only the next.
//!
//! The consoles start from the same cart, state or fixture (B can start from
//! another fixture) and exchange every `--slice` CPU cycles of link time,
//! from the moment the cable is plugged in. At each exchange the cable
//! ([`gc_host::link::cable`]) moves bytes and handshake changes, each
//! arriving `--delay-ms` after it was sent. With `--tcp` two network link
//! ends ([`gc_host::link::net`]) do it over localhost instead, in real time
//! or, with `--lockstep`, with the same result as the cable at that delay.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use gc_core::crc32::crc32;
use gc_core::system::{CPU_HZ, REFRESH_UHZ, StopReason};
use gc_core::uart::{Uart, WireEvent};
use gc_core::{SCREEN_HEIGHT, SCREEN_WIDTH, System};
use gc_host::link::cable::{Cable, Sent};
use gc_host::link::clock::{LinkClock, LinkStop, PHASE};
use gc_host::link::net::{NetHost, NetLink};
use gc_host::link::protocol::LinkMode;

use super::link_adapter::{AdapterJoint, describe};
use gc_host::png;

use crate::args::{AnyResult, Press, StateArgs, Tap, parse_press, parse_tap};
use crate::harness::{apply_input, finish_state, start_system_with_carts};

#[derive(clap::Args)]
pub struct LinkArgs {
    /// Cartridge for every console (or use --fixture / --load-state).
    #[arg(long)]
    pub cart: Option<PathBuf>,
    /// Start console B from this fixture instead of A's start.
    #[arg(long, value_name = "NAME")]
    pub fixture_b: Option<String>,
    #[arg(long, default_value_t = 600)]
    pub frames: u64,
    /// Consoles on the cable: 2 is the Compete.com cable, 3 or 4 a ring in
    /// which each console's output reaches only the next (D's reaches A).
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(2..=4))]
    pub consoles: u8,
    /// Milliseconds each byte or line change takes to reach the next console.
    #[arg(long, value_name = "MS", default_value_t = 0.0)]
    pub delay_ms: f64,
    /// Join the consoles through two network link ends over a localhost TCP
    /// connection instead of the in-process cable: an end-to-end check of
    /// the link-play protocol. In real time the delay is the network's.
    #[arg(long, conflicts_with = "log")]
    pub tcp: bool,
    /// With --tcp: lockstep, exchanging every --slice cycles with the
    /// --delay-ms delay (rounded up to whole slices), whatever the network
    /// does. The consoles should end exactly as over the cable.
    #[arg(long, requires = "tcp")]
    pub lockstep: bool,
    /// Console A stands in for a real console with a link-port adapter: its
    /// port goes through the adapter's logic (`gc_link::adapter`) over a
    /// localhost socket to a real-time network link end for B.
    #[arg(long, conflicts_with_all = ["tcp", "log"])]
    pub adapter: bool,
    /// CPU cycles each console runs between cable exchanges (531 is one bit
    /// at the BIOS's 9600-baud rate, 248 at the 22-kbaud rate MKT and Joust use).
    #[arg(long, value_name = "CYCLES", default_value_t = 512)]
    pub slice: u64,
    /// CPU cycles each console runs ahead of the one before it (B of A, C
    /// of B) before the cable is plugged in. Two real consoles never share a
    /// frame phase; with none, both send their probes at the same moment and
    /// can both claim the master role. The default is about 0.4 frame, as
    /// the desktop's Play here uses.
    #[arg(long, alias = "phase-b", value_name = "CYCLES", default_value_t = PHASE)]
    pub phase: u64,
    /// Scripted input for every console, as for `run`.
    #[arg(long, value_parser = parse_press)]
    pub press: Vec<Press>,
    /// Scripted input for console A only.
    #[arg(long, value_parser = parse_press)]
    pub press_a: Vec<Press>,
    /// Scripted input for console B only.
    #[arg(long, value_parser = parse_press)]
    pub press_b: Vec<Press>,
    /// Scripted input for console C only (with --consoles 3 or 4).
    #[arg(long, value_parser = parse_press)]
    pub press_c: Vec<Press>,
    /// Scripted input for console D only (with --consoles 4).
    #[arg(long, value_parser = parse_press)]
    pub press_d: Vec<Press>,
    /// Stylus taps for every console, as for `run`.
    #[arg(long, value_parser = parse_tap)]
    pub tap: Vec<Tap>,
    #[arg(long, value_parser = parse_tap)]
    pub tap_a: Vec<Tap>,
    #[arg(long, value_parser = parse_tap)]
    pub tap_b: Vec<Tap>,
    #[arg(long, value_parser = parse_tap)]
    pub tap_c: Vec<Tap>,
    #[arg(long, value_parser = parse_tap)]
    pub tap_d: Vec<Tap>,
    /// Write a contact sheet: the consoles side by side (A|B, or A|B|C...),
    /// every --every frames.
    #[arg(long, value_name = "FILE")]
    pub sheet: Option<PathBuf>,
    #[arg(long, value_name = "N", requires = "sheet")]
    pub every: Option<u64>,
    /// Console groups (A|B, A|B|C...) per sheet row.
    #[arg(long, default_value_t = 2, requires = "sheet")]
    pub pairs: usize,
    /// Write every cable event to this file, one line each: A's frame, the
    /// time in ms since the cable was plugged in, the sending console, and
    /// the byte or the new DTR/RTS.
    #[arg(long, value_name = "FILE")]
    pub log: Option<PathBuf>,
    /// Save console B's state here at the end (--save-state saves A's).
    #[arg(long, value_name = "FILE")]
    pub save_state_b: Option<PathBuf>,
    #[command(flatten)]
    pub state: StateArgs,
}

/// Most console groups a sheet holds.
const MAX_SHEET_GROUPS: usize = 32;

/// The consoles' names, in cable order.
const NAMES: [&str; 4] = ["A", "B", "C", "D"];

/// One console: its machine, the frame its script counts from, its input.
struct Console {
    sys: System,
    start: u64,
    press: Vec<Press>,
    tap: Vec<Tap>,
    last_crc: u32,
    screen_changes: u64,
}

impl Console {
    fn new(sys: System, start: u64, press: Vec<Press>, tap: Vec<Tap>) -> Self {
        let last_crc = crc32(&sys.framebuffer()[..]);
        Console {
            sys,
            start,
            press,
            tap,
            last_crc,
            screen_changes: 0,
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
    if args.consoles > 2 && (args.tcp || args.adapter) {
        return Err("--tcp and --adapter join two consoles; a ring of more uses the cable".into());
    }
    let scripted = |press: &[Press], tap: &[Tap]| !press.is_empty() || !tap.is_empty();
    if (args.consoles < 3 && scripted(&args.press_c, &args.tap_c))
        || (args.consoles < 4 && scripted(&args.press_d, &args.tap_d))
    {
        return Err("--press-c/--tap-c need --consoles 3 or 4, and --press-d/--tap-d --consoles 4".into());
    }
    let (mut consoles, states) = start_consoles(roms, &args)?;
    let delay = (args.delay_ms.max(0.0) * CPU_HZ as f64 / 1000.0).round() as u64;
    let slice = args.slice.max(1);
    let mut joint = Joint::new(&args, delay, slice)?;
    // The cable is plugged in: the first exchange, before any console runs.
    let mut clock = LinkClock::plug_in(&consoles.iter().map(|c| &c.sys).collect::<Vec<_>>(), slice);
    let mut uarts: Vec<_> = consoles.iter_mut().map(|c| c.sys.link_mut()).collect();
    joint.exchange(0, &mut uarts)?;
    let mut log = String::new();
    let every = args.every.unwrap_or(args.frames / 16).max(1);
    let mut sheet: Vec<Vec<u8>> = Vec::new();

    for n in 1..=args.frames {
        for c in &mut consoles {
            apply_input(&mut c.sys, c.start, &c.press, &c.tap);
        }
        let mut systems: Vec<_> = consoles.iter_mut().map(|c| &mut c.sys).collect();
        match clock.run_frame(&mut systems, |now, uarts| joint.exchange(now, uarts)) {
            Ok(()) => {}
            Err(LinkStop::Console { side, reason }) => {
                eprintln!("{} stopped: {reason:?}", NAMES[side]);
            }
            Err(LinkStop::Exchange(error)) => return Err(error),
        }
        for c in &mut consoles {
            c.frame_done();
        }
        if let (Some(_), Joint::Cable(cable)) = (&args.log, &mut joint) {
            write_log(&mut log, &cable.take_log(), consoles[0].sys.frame());
        }
        if args.sheet.is_some()
            && n.is_multiple_of(every)
            && sheet.len() < consoles.len() * MAX_SHEET_GROUPS
        {
            sheet.extend(consoles.iter().map(|c| c.sys.framebuffer_rgba()));
        }
    }

    print_summary(&consoles, &joint, args.frames, args.delay_ms);
    if let Some(path) = &args.log {
        std::fs::write(path, log)?;
        println!("wrote {}", path.display());
    }
    if let Some(path) = &args.sheet {
        write_sheet(path, &sheet, consoles.len(), args.pairs, every)?;
    }
    for (c, state) in consoles.iter().zip(&states) {
        finish_state(&c.sys, state)?;
    }
    Ok(())
}

/// Starts `--consoles` consoles, each `--phase` cycles ahead of the one
/// before it, with the state options each one ends with. All start as A
/// does, except that B can start from `--fixture-b` and save its state to
/// `--save-state-b`; C and D save nothing.
fn start_consoles(
    roms: &Option<PathBuf>,
    args: &LinkArgs,
) -> AnyResult<(Vec<Console>, Vec<StateArgs>)> {
    let own = [
        (&args.press_a, &args.tap_a),
        (&args.press_b, &args.tap_b),
        (&args.press_c, &args.tap_c),
        (&args.press_d, &args.tap_d),
    ];
    let mut consoles = Vec::new();
    let mut states = Vec::new();
    for (side, (press, tap)) in own.into_iter().enumerate().take(usize::from(args.consoles)) {
        let mut state = args.state.clone();
        let mut cart = args.cart.clone();
        if side > 0 {
            state.save_state = (side == 1).then(|| args.save_state_b.clone()).flatten();
        }
        if let (1, Some(fixture)) = (side, &args.fixture_b) {
            // The fixture supplies B's cart, patches and state.
            state.fixture = Some(fixture.clone());
            state.load_state = None;
            state.patches = crate::args::PatchArgs::default();
            cart = None;
        }
        let (mut sys, start) = start_system_with_carts(roms, [cart, None], &state)?;
        let reason = sys.run_until(sys.cycles() + side as u64 * args.phase);
        if reason != StopReason::Done {
            eprintln!("{} stopped: {reason:?}", NAMES[side]);
        }
        let press = [&args.press[..], press].concat();
        let tap = [&args.tap[..], tap].concat();
        consoles.push(Console::new(sys, start, press, tap));
        states.push(state);
    }
    Ok((consoles, states))
}

/// How long the localhost link may take to connect or to answer.
const LOCALHOST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// What joins the two consoles.
enum Joint {
    Cable(Cable),
    /// Two network link ends connected over localhost.
    Tcp(Box<[NetLink; 2]>),
    /// A's adapter joined over localhost to B's link end.
    Adapter(Box<AdapterJoint>),
}

impl Joint {
    /// What `--adapter`, `--tcp` and `--lockstep` ask for, with the cable's
    /// `delay` and `slice` in CPU cycles.
    fn new(args: &LinkArgs, delay: u64, slice: u64) -> AnyResult<Self> {
        if args.adapter {
            if delay > 0 {
                return Err(
                    "an adapter link has the network's delay; --delay-ms does not apply".into(),
                );
            }
            return Joint::adapter();
        }
        if !args.tcp {
            return Ok(Joint::Cable(Cable::new(delay)));
        }
        if !args.lockstep && delay > 0 {
            return Err(
                "a real-time network link has the network's delay; add --lockstep to set one"
                    .into(),
            );
        }
        let mode = if args.lockstep {
            LinkMode::Lockstep {
                slice: u32::try_from(slice)?,
                delay: u32::try_from(delay.div_ceil(slice))?,
            }
        } else {
            LinkMode::RealTime
        };
        if !mode.is_valid() {
            return Err("--slice or --delay-ms is out of range for lockstep".into());
        }
        Joint::tcp(mode)
    }

    /// Two link ends connected to each other over localhost, B hosting in
    /// `mode`, once A has heard the mode.
    fn tcp(mode: LinkMode) -> AnyResult<Self> {
        let host = NetHost::listen("127.0.0.1:0", mode)?;
        let a = NetLink::new(std::net::TcpStream::connect(host.local_addr()?)?)?;
        let started = std::time::Instant::now();
        let mut links = loop {
            if let Some(b) = host.accept()? {
                break [a, b];
            }
            if started.elapsed() > LOCALHOST_TIMEOUT {
                return Err("the localhost link did not connect".into());
            }
        };
        while links[0].mode().is_none() {
            links[1].poll();
            links[0].poll();
            if let Some(why) = links.iter().find_map(NetLink::closed) {
                return Err(why.into());
            }
            if started.elapsed() > LOCALHOST_TIMEOUT {
                return Err("the localhost link never agreed on a mode".into());
            }
        }
        Ok(Joint::Tcp(Box::new(links)))
    }

    /// The exchange at `now` cycles of link time; in lockstep, both ends
    /// wait for each other. The network and the adapter join two consoles,
    /// which `run` has checked.
    fn exchange(&mut self, now: u64, uarts: &mut [&mut Uart]) -> AnyResult<()> {
        let links = match self {
            Joint::Cable(cable) => {
                cable.exchange(now, uarts);
                return Ok(());
            }
            Joint::Tcp(links) => links,
            Joint::Adapter(joint) => {
                let [a, b] = uarts else {
                    return Err("the adapter joins two consoles".into());
                };
                return joint.exchange(now, a, b);
            }
        };
        let started = std::time::Instant::now();
        let mut done = [false; 2];
        while done != [true; 2] {
            for side in 0..2 {
                if !done[side] {
                    done[side] = links[side].step(uarts[side], now).is_some();
                }
            }
            if let Some(why) = links.iter().find_map(NetLink::closed) {
                return Err(format!("the link closed: {why}").into());
            }
            if started.elapsed() > LOCALHOST_TIMEOUT {
                return Err("the lockstep link stalled".into());
            }
        }
        Ok(())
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
            Joint::Adapter(joint) => {
                let (adapter, b) = (joint.stats, joint.link.stats());
                match side {
                    0 => (adapter.bytes_sent, b.dropped, None),
                    _ => (b.bytes_sent, adapter.dropped, None),
                }
            }
        }
    }

    fn closed(&self) -> Option<String> {
        match self {
            Joint::Cable(_) => None,
            Joint::Tcp(links) => links.iter().find_map(NetLink::closed).map(str::to_owned),
            Joint::Adapter(joint) => joint.closed(),
        }
    }

    /// A's adapter joined over localhost to B's end, hosting in real time.
    fn adapter() -> AnyResult<Self> {
        let host = NetHost::listen("127.0.0.1:0", LinkMode::RealTime)?;
        let stream = std::net::TcpStream::connect(host.local_addr()?)?;
        let started = std::time::Instant::now();
        loop {
            if let Some(b) = host.accept()? {
                return Ok(Joint::Adapter(Box::new(AdapterJoint::new(stream, b)?)));
            }
            if started.elapsed() > LOCALHOST_TIMEOUT {
                return Err("the localhost link did not connect".into());
            }
        }
    }
}

/// One line per event: A's frame, ms since plug-in, side, and the byte or
/// the new DTR/RTS.
fn write_log(out: &mut String, sent: &[Sent], frame: u64) {
    for s in sent {
        let side = NAMES[s.side];
        let ms = s.time as f64 * 1000.0 / CPU_HZ as f64;
        let _ = match s.event {
            WireEvent::Byte(byte) => writeln!(out, "{frame} {ms:.3} {side} {byte:02X}"),
            WireEvent::Format(f) => writeln!(
                out,
                "{frame} {ms:.3} {side} format {} baud, parity {:?}, {} stop",
                f.baud,
                f.parity,
                if f.two_stop { 2 } else { 1 }
            ),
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

fn print_summary(consoles: &[Console], joint: &Joint, frames: u64, delay_ms: f64) {
    let ms = |cycles: u64| cycles as f64 * 1000.0 / CPU_HZ as f64;
    match joint {
        Joint::Cable(_) => println!("delay {delay_ms} ms, {frames} frames"),
        Joint::Tcp(links) => println!(
            "localhost TCP{}, {frames} frames, round trip {}",
            match links[0].mode() {
                Some(LinkMode::Lockstep { slice, delay }) => format!(
                    " lockstep (exchange every {slice} cycles, delay {delay} exchanges = {:.2} ms)",
                    f64::from(slice) * f64::from(delay) * 1000.0 / CPU_HZ as f64
                ),
                _ => String::new(),
            },
            links[0]
                .rtt()
                .map_or("not measured".to_owned(), |d| format!(
                    "{:.3} ms",
                    d.as_secs_f64() * 1000.0
                )),
        ),
        Joint::Adapter(joint) => println!(
            "adapter on A, localhost TCP, {frames} frames; adapter UART {}; {} bytes for A \
             sent in another format, {} before any format",
            joint.format().map_or("never set".to_owned(), describe),
            joint.stats.misframed,
            joint.unformatted(),
        ),
    }
    if let Some(why) = joint.closed() {
        println!("link closed: {why}");
    }
    for (side, c) in consoles.iter().enumerate() {
        let (sent, lost, last) = joint.side(side);
        let last = match (joint, last) {
            (Joint::Tcp(_) | Joint::Adapter(_), _) => "time not kept".to_owned(),
            (_, Some(t)) => format!("at {:.0} ms", ms(t)),
            _ => "never".to_owned(),
        };
        let fps = REFRESH_UHZ as f64 / 1e6;
        println!(
            "{}: sent {} bytes, {} lost (receiver off), last {last}; {} screen changes ({:.1}/s); frame crc {:08X}",
            NAMES[side],
            sent,
            lost,
            c.screen_changes,
            c.screen_changes as f64 * fps / frames.max(1) as f64,
            c.last_crc,
        );
    }
}

/// A sheet of console groups (one screen per console), `groups` per row.
fn write_sheet(
    path: &Path,
    tiles: &[Vec<u8>],
    consoles: usize,
    groups: usize,
    every: u64,
) -> AnyResult<()> {
    let refs: Vec<&[u8]> = tiles.iter().map(|t| &t[..]).collect();
    let cols = consoles * groups.max(1);
    let (w, h, rgba) = png::contact_sheet(SCREEN_WIDTH, SCREEN_HEIGHT, cols, &refs, [255, 0, 255]);
    std::fs::write(path, png::encode_rgba(w, h, &rgba))?;
    println!(
        "wrote {} ({w}x{h}): {} {} groups, every {every} frames",
        path.display(),
        tiles.len() / consoles,
        NAMES[..consoles].join("|"),
    );
    Ok(())
}
