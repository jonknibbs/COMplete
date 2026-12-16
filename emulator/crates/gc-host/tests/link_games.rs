//! Two consoles joined by the in-process cable, playing a real link game.
//! Skipped when the BIOS or the cartridge is not in the ROM directory.

#[path = "../../gc-core/tests/common/roms.rs"]
mod roms;

use gc_core::button::{A, DOWN, RIGHT, UP};
use gc_core::uart::WireEvent;
use gc_core::{Cart, System};
use gc_host::link::cable::Cable;
use gc_host::link::pair::PairClock;

const JEOPARDY: &str = "Jeopardy! (1998) (71-726).tgc";
/// Cycles B runs ahead before the cable goes in, as `gc-cli link` does.
const PHASE_B: u64 = 37_000;

/// A press held `len` frames, `count` times `every` frames apart, from
/// `start` frames after the cable went in.
struct Press {
    start: u64,
    button: u16,
    len: u64,
    every: u64,
    count: u64,
}

const fn press(start: u64, button: u16) -> Press {
    repeat(start, button, 4, 1, 1)
}

const fn repeat(start: u64, button: u16, len: u64, every: u64, count: u64) -> Press {
    Press {
        start,
        button,
        len,
        every,
        count,
    }
}

fn buttons(script: &[Press], frame: u64) -> u16 {
    script
        .iter()
        .filter(|p| {
            (0..p.count).any(|n| {
                let at = p.start + n * p.every;
                (at..at + p.len).contains(&frame)
            })
        })
        .fold(0, |held, p| held | p.button)
}

/// From Jeopardy!'s first menu: OPTIONS, NUMBER OF PLAYERS 2, EXIT,
/// JEOPARDY!, a contestant each (B moves to another), one letter each, then
/// down and right to END on the sign-in keyboard; A signs in first.
const SCRIPT_A: [Press; 12] = [
    press(30, DOWN),
    press(80, A),
    press(160, A),
    repeat(230, DOWN, 3, 10, 3),
    press(320, A),
    press(400, UP),
    press(450, A),
    press(900, A),
    press(1500, A),
    repeat(2000, DOWN, 4, 6, 12),
    repeat(2100, RIGHT, 4, 7, 12),
    press(2250, A),
];
const SCRIPT_B: [Press; 13] = [
    press(36, DOWN),
    press(90, A),
    press(175, A),
    repeat(240, DOWN, 3, 10, 3),
    press(330, A),
    press(410, UP),
    press(470, A),
    press(940, RIGHT),
    press(1000, A),
    press(1520, A),
    repeat(2030, DOWN, 4, 6, 12),
    repeat(2130, RIGHT, 4, 7, 12),
    press(2400, A),
];

/// Whether `side` sent `pattern` as consecutive bytes.
fn sent(log: &[gc_host::link::cable::Sent], side: usize, pattern: &[u8]) -> bool {
    let bytes: Vec<u8> = log
        .iter()
        .filter(|s| s.side == side)
        .filter_map(|s| match s.event {
            WireEvent::Byte(b) => Some(b),
            _ => None,
        })
        .collect();
    bytes.windows(pattern.len()).any(|w| w == pattern)
}

/// Each console acknowledges the other's sign-in packet (`E4 0C`, answered
/// `E4 FF 0C`). The receiving loop drops a packet whose four bytes take
/// longer than about 16,000 cycles, so this needs the UART's real rate: at
/// half of it the sign-in ended in LINKAGE ERROR whatever the players did.
#[test]
fn jeopardy_consoles_acknowledge_each_other_s_sign_in() {
    let Some(bios) = roms::known_bios() else {
        return;
    };
    let path = roms::rom_dir().join(JEOPARDY);
    let Ok(cart) = Cart::load(&path) else {
        roms::skip(&format!("missing {}", path.display()));
        return;
    };
    let mut a = System::new(bios);
    a.insert_cart(0, cart);
    // As the `jeopardy-menu` fixture: launch the cart from the BIOS menu.
    roms::run_bios_tap(&mut a, &[(700, 30, 40)], 2200);
    let mut b = a.twin().expect("twin");
    b.run_until(b.cycles() + PHASE_B);

    let mut clock = PairClock::plug_in([&a, &b], 512);
    let mut cable = Cable::new(0);
    cable.exchange(0, [a.link_mut(), b.link_mut()]);
    let mut log = Vec::new();
    for frame in 0..2450 {
        a.bus_mut().input_mut().buttons = buttons(&SCRIPT_A, frame);
        b.bus_mut().input_mut().buttons = buttons(&SCRIPT_B, frame);
        clock
            .run_frame([&mut a, &mut b], |now, uarts| {
                cable.exchange(now, uarts);
                Ok::<(), ()>(())
            })
            .expect("linked frame");
        log.extend(cable.take_log());
    }
    for (side, name) in [(0, "A"), (1, "B")] {
        assert!(sent(&log, side, &[0xE4, 0x0C]), "{name} signs in");
        assert!(
            sent(&log, side, &[0xE4, 0xFF, 0x0C]),
            "{name} acknowledges the other's sign-in"
        );
    }
}
