//! The homebrew ring demo (`demo/carts/ring.tgc`; its source is the studio's
//! `examples/asm/ring/ring.s`) on a ring of two, three and four consoles:
//! discovery, seats, and a lockstep game, at several per-hop delays and
//! phases (`docs/link-play-research.md` 7.4 and 7.5). It runs on the open
//! BIOS in `demo/`, so it needs no ROM dumps.

use gc_core::button::{A, DOWN, LEFT, RIGHT, UP};
use gc_core::system::CPU_HZ;
use gc_core::{Bios, Cart, System};
use gc_host::link::cable::Cable;
use gc_host::link::clock::{LinkClock, PHASE};

/// The cart's status block (the first lines of its RAM, kept there for
/// these tests).
const STATE: u16 = 0xF400;
const SEAT: u16 = 0xF401;
const PLAYERS: u16 = 0xF402;
const FRAME: u16 = 0xF403;
const WAITS: u16 = 0xF405;
const BAD: u16 = 0xF407;
const DESYNCS: u16 = 0xF409;
/// One 12-byte object per player: in play, x, y, ...
const OBJECTS: u16 = 0xF40B;
const OBJECT_SIZE: u16 = 12;
const PLAYING: u8 = 2;
/// Frames between an input being sent and run.
const DELAY: u16 = 4;
/// Where each player starts.
const START: [(u8, u8); 4] = [(24, 64), (72, 64), (120, 64), (168, 64)];

/// The open BIOS boots to its menu, up by frame 300, where A (held from
/// `MENU_PRESS`) starts the cart. Its start screen follows, and the cart
/// waits for A from about frame 700. The first console runs alone for
/// `BOOT_FRAMES` before the cable goes in.
const MENU_PRESS: u64 = 300;
const BOOT_FRAMES: u64 = 760;
/// Linked frames in each run. Every console has joined by about frame 70,
/// the last input ends at frame 330, and the run goes on long enough for
/// a slow ring to catch up.
const FRAMES: u64 = 700;

fn open_bios() -> Bios {
    Bios::from_bytes(
        include_bytes!("../../../demo/open-internal.bin"),
        include_bytes!("../../../demo/open-kernel.bin"),
    )
    .expect("the open BIOS")
}

/// Console `i`'s pad at linked frame `frame`: A to join (each on its own
/// frame, as players would; consoles that join on the very same frame from
/// identical states pick the same id), then a direction held for a while.
fn pad(i: usize, frame: u64) -> u16 {
    let join = 20 + 9 * i as u64;
    let walk = 150 + 30 * i as u64;
    let direction = [RIGHT, DOWN, LEFT, UP][i];
    if (join..join + 4).contains(&frame) {
        A
    } else if (walk..walk + 90).contains(&frame) {
        direction
    } else {
        0
    }
}

/// What a console shows once the run is over.
#[derive(Debug, PartialEq)]
struct Status {
    state: u8,
    seat: u8,
    players: u8,
    frame: u16,
    waits: u16,
    bad: u16,
    desyncs: u16,
    /// In play, x and y of each player.
    objects: Vec<[u8; 3]>,
}

fn word(system: &System, addr: u16) -> u16 {
    u16::from_be_bytes([system.peek(addr), system.peek(addr + 1)])
}

fn status(system: &System) -> Status {
    Status {
        state: system.peek(STATE),
        seat: system.peek(SEAT),
        players: system.peek(PLAYERS),
        frame: word(system, FRAME),
        waits: word(system, WAITS),
        bad: word(system, BAD),
        desyncs: word(system, DESYNCS),
        objects: (0..4)
            .map(|p| {
                let at = OBJECTS + p * OBJECT_SIZE;
                [system.peek(at), system.peek(at + 1), system.peek(at + 2)]
            })
            .collect(),
    }
}

/// Runs `n` consoles on a ring with `delay_ms` on each hop, each started
/// `phase` cycles after the one before, and returns each one's status at
/// the end and its wait count 100 frames before.
fn run_ring(n: usize, delay_ms: u64, phase: u64) -> Vec<(Status, u16)> {
    let mut first = System::new(open_bios());
    let cart = Cart::from_bytes(include_bytes!("../../../demo/carts/ring.tgc")).expect("cart");
    first.insert_cart(0, cart);
    for frame in 0..BOOT_FRAMES {
        let menu = (MENU_PRESS..MENU_PRESS + 8).contains(&frame);
        first.input_mut().buttons = if menu { A } else { 0 };
        first.run_frame();
    }
    let mut consoles = vec![first];
    for i in 1..n {
        let mut twin = consoles[0].twin().expect("twin");
        twin.run_until(twin.cycles() + i as u64 * phase);
        consoles.push(twin);
    }
    let mut clock = LinkClock::plug_in(&consoles.iter().collect::<Vec<_>>(), 512);
    let mut cable = Cable::new(delay_ms * CPU_HZ / 1000);
    let mut linked: Vec<&mut System> = consoles.iter_mut().collect();
    cable.exchange(0, &mut linked.iter_mut().map(|s| s.link_mut()).collect::<Vec<_>>());
    let mut waits_before = vec![0; n];
    for frame in 0..FRAMES {
        for (i, system) in linked.iter_mut().enumerate() {
            system.input_mut().buttons = pad(i, frame);
        }
        clock
            .run_frame(&mut linked, |now, uarts| {
                cable.exchange(now, uarts);
                Ok::<(), ()>(())
            })
            .expect("linked frame");
        if frame == FRAMES - 100 {
            for (i, system) in linked.iter().enumerate() {
                waits_before[i] = word(system, WAITS);
            }
        }
    }
    linked
        .iter()
        .zip(waits_before)
        .map(|(system, waits)| (status(system), waits))
        .collect()
}

/// Checks a run: every console plays, each in its own seat, none saw a bad
/// packet or a desync, all ran the same frames (within the input delay) to
/// the same positions, and the players moved. With `steady`, the ring kept
/// up with its consoles' ticks for the last 100 frames (no waits) and ran
/// most of the run's frames; a slow ring runs at least half of them.
fn check_ring(n: usize, delay_ms: u64, phase: u64, steady: bool) {
    let run = run_ring(n, delay_ms, phase);
    let summary: Vec<String> = run
        .iter()
        .map(|(s, _)| {
            format!(
                "seat {} of {}, frame {}, waits {}, bad {}, desyncs {}",
                s.seat, s.players, s.frame, s.waits, s.bad, s.desyncs
            )
        })
        .collect();
    let context = format!("{n} consoles, {delay_ms} ms a hop, phase {phase}: {summary:#?}");
    let mut seats: Vec<u8> = run.iter().map(|(s, _)| s.seat).collect();
    seats.sort_unstable();
    assert_eq!(seats, (0..n as u8).collect::<Vec<_>>(), "{context}");
    for (s, waits_before) in &run {
        assert_eq!(s.state, PLAYING, "{context}");
        assert_eq!(usize::from(s.players), n, "{context}");
        assert_eq!((s.bad, s.desyncs), (0, 0), "{context}");
        if steady {
            assert_eq!(s.waits, *waits_before, "waits late in the run: {context}");
        }
    }
    let frames: Vec<u16> = run.iter().map(|(s, _)| s.frame).collect();
    let (low, high) = (frames.iter().min().unwrap(), frames.iter().max().unwrap());
    assert!(high - low <= DELAY, "{context}");
    let least = if steady { 400 } else { 300 };
    assert!(*low > least, "{context}");
    let objects = &run[0].0.objects;
    assert!(run.iter().all(|(s, _)| &s.objects == objects), "{context}");
    for (p, object) in objects.iter().enumerate() {
        assert_eq!(object[0] != 0, p < n, "player {p} in play: {context}");
    }
    let moved = (0..n).filter(|&p| (objects[p][1], objects[p][2]) != START[p]);
    assert_eq!(moved.count(), n, "every player moved: {context}");
}

#[test]
fn two_consoles_play_in_lockstep() {
    check_ring(2, 0, PHASE, true);
}

#[test]
fn three_consoles_play_in_lockstep() {
    check_ring(3, 0, PHASE, true);
}

#[test]
fn four_consoles_play_in_lockstep() {
    check_ring(4, 0, PHASE, true);
}

#[test]
fn four_consoles_keep_up_with_a_delay_on_every_hop() {
    check_ring(4, 10, PHASE, true);
}

/// Three hops of 30 ms is more than the input delay covers, so the ring
/// slows to wait for its inputs (to about 0.8 of full speed), but it stays
/// in step.
#[test]
fn a_slow_ring_waits_but_stays_in_step() {
    check_ring(4, 30, PHASE, false);
}

#[test]
fn consoles_in_phase_and_far_out_of_phase_both_link() {
    check_ring(3, 5, 0, true);
    check_ring(3, 5, 80_000, true);
}
