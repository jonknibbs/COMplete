//! Two consoles joined by the in-process cable, playing a real link game.
//! Skipped when the BIOS or the cartridge is not in the ROM directory.

#[path = "../../gc-core/tests/common/roms.rs"]
mod roms;

use gc_core::button::{A, DOWN, RIGHT, UP};
use gc_core::uart::WireEvent;
use gc_core::{Cart, System};
use gc_host::link::cable::{Cable, Sent};
use gc_host::link::pair::PairClock;

const JEOPARDY: &str = "Jeopardy! (1998) (71-726).tgc";
const MONOPOLY: &str = "Monopoly (1999) (71-752) [!].tgc";
/// Cycles B runs ahead before the cable goes in, as `gc-cli link` does.
const PHASE_B: u64 = 37_000;

/// What a scripted input does while it is held.
#[derive(Clone, Copy)]
enum Input {
    Button(u16),
    /// A stylus tap at a screen pixel (200x160).
    Tap(u32, u32),
}

/// An input held `len` frames, `count` times `every` frames apart, from
/// `start` frames after the cable went in.
struct Press {
    start: u64,
    input: Input,
    len: u64,
    every: u64,
    count: u64,
}

const fn press(start: u64, button: u16) -> Press {
    hold(start, button, 4)
}

const fn hold(start: u64, button: u16, len: u64) -> Press {
    repeat(start, button, len, 1, 1)
}

const fn repeat(start: u64, button: u16, len: u64, every: u64, count: u64) -> Press {
    Press {
        start,
        input: Input::Button(button),
        len,
        every,
        count,
    }
}

const fn tap(start: u64, x: u32, y: u32, len: u64) -> Press {
    Press {
        start,
        input: Input::Tap(x, y),
        len,
        every: 1,
        count: 1,
    }
}

/// Sets `system`'s pad and stylus from `script` at `frame`.
fn apply(system: &mut System, script: &[Press], frame: u64) {
    let held = script.iter().filter(|p| {
        (0..p.count).any(|n| {
            let at = p.start + n * p.every;
            (at..at + p.len).contains(&frame)
        })
    });
    let input = system.input_mut();
    input.buttons = 0;
    input.stylus = None;
    for p in held {
        match p.input {
            Input::Button(button) => input.buttons |= button,
            Input::Tap(x, y) => input.set_stylus_pixel(x, y),
        }
    }
}

/// Starts B as a twin of `a`, `PHASE_B` cycles ahead, plugs the cable in
/// and runs both `frames` frames with their scripts. Returns the cable log.
fn play_linked(a: &mut System, frames: u64, scripts: [&[Press]; 2]) -> (System, Vec<Sent>) {
    let mut b = a.twin().expect("twin");
    b.run_until(b.cycles() + PHASE_B);
    let mut clock = PairClock::plug_in([&*a, &b], 512);
    let mut cable = Cable::new(0);
    cable.exchange(0, [a.link_mut(), b.link_mut()]);
    let mut log = Vec::new();
    for frame in 0..frames {
        apply(a, scripts[0], frame);
        apply(&mut b, scripts[1], frame);
        clock
            .run_frame([&mut *a, &mut b], |now, uarts| {
                cable.exchange(now, uarts);
                Ok::<(), ()>(())
            })
            .expect("linked frame");
        log.extend(cable.take_log());
    }
    (b, log)
}

/// The bytes `side` sent, in order.
fn bytes_sent(log: &[Sent], side: usize) -> Vec<u8> {
    log.iter()
        .filter(|s| s.side == side)
        .filter_map(|s| match s.event {
            WireEvent::Byte(b) => Some(b),
            _ => None,
        })
        .collect()
}

/// Whether `side` sent `pattern` as consecutive bytes.
fn sent(log: &[Sent], side: usize, pattern: &[u8]) -> bool {
    bytes_sent(log, side)
        .windows(pattern.len())
        .any(|w| w == pattern)
}

/// A console with `file` inserted (and `patches` on), or `None` to skip.
fn console(file: &str, patches: &[&str]) -> Option<System> {
    let bios = roms::known_bios()?;
    let path = roms::rom_dir().join(file);
    let Ok(cart) = Cart::load(&path) else {
        roms::skip(&format!("missing {}", path.display()));
        return None;
    };
    let patches: Vec<_> = patches
        .iter()
        .map(|id| gc_enhance::patches::find(id).expect("built-in patch"))
        .collect();
    let mut system = System::new(bios);
    system.insert_cart(0, cart.with_patches(&patches).expect("patch applies"));
    Some(system)
}

/// From Jeopardy!'s first menu: OPTIONS, NUMBER OF PLAYERS 2, EXIT,
/// JEOPARDY!, a contestant each (B moves to another), one letter each, then
/// down and right to END on the sign-in keyboard; A signs in first.
const JEOPARDY_A: [Press; 12] = [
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
const JEOPARDY_B: [Press; 13] = [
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

/// Each console acknowledges the other's sign-in packet (`E4 0C`, answered
/// `E4 FF 0C`). The receiving loop drops a packet whose four bytes take
/// longer than about 16,000 cycles, so this needs the UART's real rate: at
/// half of it the sign-in ended in LINKAGE ERROR whatever the players did.
#[test]
fn jeopardy_consoles_acknowledge_each_other_s_sign_in() {
    let Some(mut a) = console(JEOPARDY, &[]) else {
        return;
    };
    // As the `jeopardy-menu` fixture: launch the cart from the BIOS menu.
    roms::run_bios_tap(&mut a, &[(700, 30, 40)], 2200);
    let (_, log) = play_linked(&mut a, 2450, [&JEOPARDY_A, &JEOPARDY_B]);
    for (side, name) in [(0, "A"), (1, "B")] {
        assert!(sent(&log, side, &[0xE4, 0x0C]), "{name} signs in");
        assert!(
            sent(&log, side, &[0xE4, 0xFF, 0x0C]),
            "{name} acknowledges the other's sign-in"
        );
    }
}

/// From Monopoly's title, with `monopoly/compete-menu`: START and
/// COMPETE.COM on each (B 30 frames after A, so A's wait runs out first and A
/// receives; `monopoly_consoles_choosing_together_connect` covers the race), then on A
/// alone 2 players, HUMAN twice, a name each, a token each and the dice.
/// The dice follow the inputs' timing to the frame: player one rolls 2 and
/// 2 to Income Tax, and B answers PAY 10% OR $200.
const MONOPOLY_A: [Press; 10] = [
    tap(20, 105, 115, 6),
    tap(100, 95, 121, 6),
    repeat(520, A, 6, 100, 5),
    tap(1030, 97, 88, 6),
    tap(1130, 40, 36, 6),
    tap(1230, 97, 88, 6),
    hold(1350, A, 6),
    hold(1450, RIGHT, 6),
    hold(1550, A, 6),
    tap(1900, 100, 45, 6),
];
const MONOPOLY_B: [Press; 3] = [
    tap(20, 105, 115, 6),
    tap(130, 95, 121, 6),
    tap(2550, 118, 59, 20),
];
/// Player records: 0x11 bytes each from here, for up to six players.
const PLAYERS: u16 = 0x0200;
const PLAYER_LEN: u16 = 0x11;
/// The one byte of a record that differs between the consoles by design.
const PLAYER_LOCAL: u16 = 6;
/// Player one's square on the board (0 is GO, 4 Income Tax).
const PLAYER_ONE_SQUARE: u16 = PLAYERS + 9;
/// The game's state; `0x29` waits at PAY 10% OR $200.
const GAME_STATE: u16 = 0x00E8;
const STATE_PAY_TAX: u8 = 0x29;

/// The hidden Compete.com game (docs/link-play-research.md 4.3): the
/// consoles connect, the receiver's (A's) input sets the game up and rolls,
/// the host's (B's) pays the tax, and both end with the same game.
#[test]
fn monopoly_consoles_play_one_game() {
    let Some(mut a) = console(MONOPOLY, &["monopoly/compete-menu"]) else {
        return;
    };
    // Launch the cart and wait for its title to take START.
    roms::run_bios_tap(&mut a, &[(700, 30, 40)], 2000);
    let (b, log) = play_linked(&mut a, 2700, [&MONOPOLY_A, &MONOPOLY_B]);
    let records = |s: &System| -> Vec<u8> {
        (0..PLAYER_LEN * 6)
            .filter(|i| i % PLAYER_LEN != PLAYER_LOCAL)
            .map(|i| s.peek(PLAYERS + i))
            .collect()
    };
    // B hosts: its packets start A6 (then its key, $E9, flags, a checksum).
    assert!(bytes_sent(&log, 1).contains(&0xA6), "B sends host packets");
    for (s, name) in [(&a, "A"), (&b, "B")] {
        assert_eq!(
            s.peek(PLAYER_ONE_SQUARE),
            4,
            "{name}: player one on Income Tax"
        );
        assert_ne!(s.peek(GAME_STATE), STATE_PAY_TAX, "{name}: tax paid");
    }
    assert_eq!(records(&a), records(&b), "both consoles hold the same game");
    assert_eq!(
        a.framebuffer(),
        b.framebuffer(),
        "both show the same screen"
    );
}

/// Both consoles' COMPETE.COM waits run out in the same frame (B chooses a
/// frame before A, and runs 0.4 frame ahead). Unpatched, both then took the
/// receiver role and nothing was sent; `monopoly/compete-menu` reads the
/// lines before the countdown, so A sees B's DTR drop and becomes the host.
#[test]
fn monopoly_consoles_choosing_together_connect() {
    let Some(mut a) = console(MONOPOLY, &["monopoly/compete-menu"]) else {
        return;
    };
    roms::run_bios_tap(&mut a, &[(700, 30, 40)], 2000);
    let a_script = [tap(20, 105, 115, 6), tap(100, 95, 121, 6)];
    let b_script = [tap(20, 105, 115, 6), tap(99, 95, 121, 6)];
    let (b, log) = play_linked(&mut a, 450, [&a_script, &b_script]);
    // `$CF` bit 3 marks the receiver: exactly one console has it.
    let receiver = |s: &System| s.peek(0x00CF) & 0x08 != 0;
    assert!(!receiver(&a), "A hosts");
    assert!(receiver(&b), "B receives");
    assert!(bytes_sent(&log, 0).contains(&0xA6), "A sends host packets");
}
