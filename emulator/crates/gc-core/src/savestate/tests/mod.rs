use super::*;
use std::fs;
use crate::bios::{Bios, INTERNAL_SIZE, KERNEL_SIZE};
use crate::cart::Cart;
use crate::cpu::{Irq, decode, disasm};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

mod dma;
mod files;
mod overclock;
mod sections;

const CODE: u16 = 0x1020;
/// Launch state and owner bytes.
const LAUNCH_LEN: usize = 2;
/// Overclock and its sub-cycle remainder (version 13).
const OVERCLOCK_LEN: usize = 4;
/// Undo log and blit shift flags, both empty (version 14).
const UNDO_LEN: usize = 2;
/// Key-matrix select lines and latched input (version 15).
const LATCH_LEN: usize = 7;
/// The open blit interrupt-loss window: cycles, lines, passed (version 16).
const WINDOW_LEN: usize = 8;
/// Section count byte of a state with no enhancement sections.
const SECTIONS_LEN: usize = 1;
/// Everything after the framebuffer in a state without enhancements.
const FRAME_TAIL_LEN: usize =
    LAUNCH_LEN + OVERCLOCK_LEN + UNDO_LEN + LATCH_LEN + WINDOW_LEN + SECTIONS_LEN;
/// (vector, RAM counter incremented by its handler).
const COUNTERS: [(u16, u16); 5] = [
    (0x1000, 0x80), // DMA
    (0x1002, 0x81), // TIM0
    (0x100E, 0x82), // LCDC
    (0x1012, 0x83), // TIM1
    (0x1016, 0x84), // CK
];

/// Test program: copies cartridge bytes to VRAM, and every 256 iterations
/// starts a DMA, halts until it completes, flips the LCD page and swaps the
/// selected cartridge slot. Both timers, the clock timer and vblank interrupts
/// are enabled.
fn program() -> Vec<u8> {
    let mut rom = vec![0xFF; INTERNAL_SIZE];
    let handlers = 0x1100u16;
    for (i, &(vector, counter)) in COUNTERS.iter().enumerate() {
        let handler = handlers + 3 * i as u16;
        let v = (vector - 0x1000) as usize;
        rom[v..v + 2].copy_from_slice(&handler.to_be_bytes());
        let h = (handler - 0x1000) as usize;
        rom[h..h + 3].copy_from_slice(&[0x08, counter as u8, 0xF9]); // inc $counter ; iret
    }

    let mut code: Vec<u8> = vec![
        0x58, 0x40, 0x19, // mov SYS,#$40
        0x4B, 0x1C, 0x03, 0x00, // movw SP,#$0300
        0x58, 0x83, 0x50, // mov TM0C,#$83
        0x58, 0x05, 0x51, // mov TM0D,#$05
        0x58, 0x81, 0x52, // mov TM1C,#$81
        0x58, 0x07, 0x53, // mov TM1D,#$07
        0x58, 0x80, 0x54, // mov CLKT,#$80
        0xC8, 0xC1, // mov IE0,#$C1
        0xC9, 0x50, // mov IE1,#$50
        0x58, 0x80, 0x30, // mov LCDC,#$80
        0x58, 0x40, 0x17, // mov P3,#$40
        0x58, 0x21, 0x25, // mov MMU1,#$21
        0x7A, 0x00, 0x00, // movw rr2,#$0000
        0xFD, // ei
    ];
    let lp = CODE + code.len() as u16;
    code.extend_from_slice(&[
        0x38, 0x8A, 0x20, 0x00, // mov r1,$2000(rr2)
        0x39, 0x8A, 0xA0, 0x00, // mov $A000(rr2),r1
        0x18, 0x02, // incw rr2
        0x6D, 0x02, 0x0F, 0xFF, // andw rr2,#$0FFF
        0x08, 0x00, // inc r0
    ]);
    let rel = |code: &Vec<u8>| (lp as i32 - (CODE as i32 + code.len() as i32 + 2)) as i8 as u8;
    let r = rel(&code);
    code.extend_from_slice(&[0xDE, r]); // br nz,loop
    code.extend_from_slice(&[
        0x58, 0x10, 0x37, // mov DMDX,#$10
        0x58, 0x10, 0x38, // mov DMDY,#$10
        0x58, 0x08, 0x39, // mov DMX2,#$08
        0x58, 0x04, 0x3A, // mov DMY2,#$04
        0x58, 0xE4, 0x3B, // mov DMPL,#$E4
        0x58, 0x02, 0x3D, // mov DMVP,#$02
        0x58, 0x81, 0x34, // mov DMC,#$81
        0xF1, // halt
        0x57, 0x40, 0x30, // xor LCDC,#$40
        0x57, 0xC0, 0x17, // xor P3,#$C0
        0x58, 0x21, 0x25, // mov MMU1,#$21
    ]);
    let r = rel(&code);
    code.extend_from_slice(&[0xD8, r]); // br loop
    let start = (CODE - 0x1000) as usize;
    rom[start..start + code.len()].copy_from_slice(&code);
    rom
}

fn cart(seed: u8) -> Cart {
    let data: Vec<u8> = (0..0x8000u32)
        .map(|i| (i as u8).wrapping_mul(seed) ^ (i >> 8) as u8 ^ seed)
        .collect();
    Cart::from_bytes(&data).unwrap()
}

fn bios(kernel_fill: u8) -> Bios {
    Bios::from_bytes(&program(), &vec![kernel_fill; KERNEL_SIZE]).unwrap()
}

fn fixture() -> System {
    let mut sys = System::new(bios(0));
    sys.insert_cart(0, cart(3));
    sys.insert_cart(1, cart(5));
    sys.machine.bus.input.buttons = crate::button::A | crate::button::LEFT;
    sys.machine.bus.input.stylus = Some((4, 7));
    sys
}

#[test]
fn audio_continues_exactly_after_mid_sample_load() {
    use crate::cpu::Bus;
    use crate::regs;
    let mut a = fixture();
    for (addr, value) in [
        (regs::SG0L, 12),
        (regs::SG1L, 10),
        (regs::SG2L, 8),
        (regs::SG0TH, 1),
        (regs::SG0TL, 37),
        (regs::SG1TH, 2),
        (regs::SG1TL, 91),
        (regs::SG2TH, 1),
        (regs::SG2TL, 19),
        (regs::SG0W0, 0x78),
        (regs::SG1W0, 0x97),
        (regs::SGC, 0x87),
    ] {
        a.machine.bus.write(addr, value);
    }
    a.machine.bus.audio.set_capture(true);
    for _ in 0..913 {
        a.step();
    }
    assert_ne!(a.machine.bus.audio.state.sample_phase, 0);
    let saved = a.save_state();
    a.machine.bus.audio.clear_samples();
    let mut b = fixture();
    b.machine.bus.audio.set_capture(true);
    b.machine.bus.audio.tick(3000, &b.machine.bus.ram);
    b.load_state(&saved).unwrap();
    assert_eq!(b.machine.bus.audio.drain_samples().count(), 0);
    assert_lockstep(&mut a, &mut b, 20_000);
    assert_eq!(
        a.machine.bus.audio.drain_samples().collect::<Vec<_>>(),
        b.machine.bus.audio.drain_samples().collect::<Vec<_>>()
    );
}

#[test]
fn invalid_audio_state_is_rejected_without_mutation() {
    let mut sys = fixture();
    let before = sys.save_state();
    let mut invalid = before.clone();
    let audio_start = invalid.len() - TRAILER_LEN - FRAME_TAIL_LEN - FRAMEBUFFER_LEN - 16 - 4 - 44;
    invalid[audio_start..audio_start + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    let invalid = reseal(invalid);
    assert!(matches!(
        sys.load_state(&invalid),
        Err(StateError::Invalid(_))
    ));
    assert_eq!(sys.save_state(), before);
}

#[test]
fn a_state_mixing_a_sample_over_three_loud_tones_loads() {
    use crate::cpu::Bus;
    use crate::regs;
    let mut a = fixture();
    a.machine.bus.audio.set_mix_dac_with_tones(true);
    let ram = &mut a.machine.bus.ram;
    // The lowest level of every channel, for the whole of each waveform.
    ram[regs::SG0W0 as usize..][..16].fill(0x88);
    ram[regs::SG1W0 as usize..][..16].fill(0x88);
    for (addr, value) in [
        (regs::SG0L, 31),
        (regs::SG1L, 31),
        (regs::SG2L, 31),
        (regs::SG0TL, 100),
        (regs::SG1TL, 100),
        (regs::SG2TL, 100),
        (regs::SGDA, 0),
        (regs::SGC, 0x8F),
    ] {
        a.machine.bus.write(addr, value);
    }
    // Noise is at its lowest for part of the time; find such a sample.
    let mut b = fixture();
    let mut loudest = 0;
    for _ in 0..5_000 {
        a.machine.bus.audio.tick(7, &a.machine.bus.ram);
        let state = &a.machine.bus.audio.state;
        if let Some(level) = state.integral.unsigned_abs().checked_div(state.sample_phase) {
            loudest = loudest.max(level);
        }
        b.load_state(&a.save_state()).unwrap();
    }
    assert!(loudest > 744, "louder than the tones alone reach: {loudest}");
}

#[test]
fn a_frame_number_near_the_end_of_the_cycle_range_is_rejected() {
    use crate::system::vblank_cycle;
    let mut sys = fixture();
    let before = sys.save_state();
    let at_frame = |frame: u64| {
        let mut state = before.clone();
        let start = state.len() - TRAILER_LEN - FRAME_TAIL_LEN - FRAMEBUFFER_LEN - 16;
        state[start..start + 8].copy_from_slice(&vblank_cycle(frame).to_le_bytes());
        state[start + 8..start + 16].copy_from_slice(&frame.to_le_bytes());
        reseal(state)
    };
    // The last frame whose end fits in 64 bits, and the first past the limit.
    for frame in [199_266_452_592_618, parse::MAX_FRAME + 1] {
        assert!(matches!(
            sys.load_state(&at_frame(frame)),
            Err(StateError::Invalid(_))
        ));
    }
    assert_eq!(sys.save_state(), before);
    sys.load_state(&at_frame(parse::MAX_FRAME)).unwrap();
    sys.run_frame();
    assert_eq!(sys.frame(), parse::MAX_FRAME + 1);
}

/// Steps both machines in lockstep and requires identical behaviour.
fn assert_lockstep(a: &mut System, b: &mut System, steps: usize) {
    for n in 0..steps {
        let ia = a.step();
        let ib = b.step();
        assert_eq!(ia, ib, "step {n}");
        assert_eq!(
            (
                a.machine.cpu.pc,
                a.machine.cycles,
                a.machine.frame,
                a.machine.cpu.iflags
            ),
            (
                b.machine.cpu.pc,
                b.machine.cycles,
                b.machine.frame,
                b.machine.cpu.iflags
            ),
            "step {n}"
        );
    }
    assert!(
        without_launch(&a.save_state()) == without_launch(&b.save_state()),
        "final machine state differs"
    );
    assert_eq!(a.machine.framebuffer, b.machine.framebuffer);
}

fn temp_dir(name: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "gamecom-state-{name}-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn fixture_program_is_encoded_as_intended() {
    let rom = program();
    let at = |addr: u16| disasm(&decode(addr, |a| rom[(a - 0x1000) as usize]));
    assert_eq!(at(0x1100), "inc $80");
    assert_eq!(at(0x1102), "iret");
    let mut addr = CODE;
    let mut lines = Vec::new();
    for _ in 0..32 {
        let instr = decode(addr, |a| rom[(a - 0x1000) as usize]);
        lines.push(disasm(&instr));
        addr = instr.next_addr();
    }
    for expected in [
        "mov SYS, #$40",
        "movw SP, #$0300",
        "mov r1, $2000(rr2)",
        "mov $A000(rr2), r1",
        "andw rr2, #$0FFF",
        "mov DMC, #$81",
        "halt",
        "xor P3, #$C0",
    ] {
        assert!(
            lines.iter().any(|l| l == expected),
            "{expected} in {lines:?}"
        );
    }
}

#[test]
fn fixture_exercises_peripherals_and_both_slots() {
    let mut sys = fixture();
    let mut slots = [false; 2];
    let mut halted = false;
    while sys.machine.frame < 90 {
        sys.step();
        halted |= sys.machine.cpu.halted;
        if let Some(s) = sys.machine.bus.selected_cart {
            slots[s] = true;
        }
    }
    for &(vector, counter) in &COUNTERS {
        assert_ne!(
            sys.machine.bus.ram[counter as usize], 0,
            "vector {vector:04X}"
        );
    }
    assert!(halted);
    assert_eq!(slots, [true, true]);
    assert!(sys.machine.bus.timers.iter().all(|t| t.enabled));
    assert!(sys.machine.bus.clock_timer_period.is_some());
    assert!(sys.machine.bus.vram.iter().any(|&b| b != 0));
    assert!(sys.machine.framebuffer.iter().any(|&p| p != 4));
}

#[test]
fn mid_frame_state_replays_identically() {
    let mut a = fixture();
    for _ in 0..20 {
        a.run_frame();
    }
    for _ in 0..12_345 {
        a.step();
    }
    let state = a.save_state();
    let mut b = fixture();
    b.machine.bus.input = InputState::default();
    b.load_state(&state).unwrap();
    assert!(b.save_state() == state, "save after load must round-trip");
    assert_eq!(b.machine.bus.input, a.machine.bus.input);
    assert_eq!(b.machine.framebuffer, a.machine.framebuffer);
    assert_lockstep(&mut a, &mut b, 400_000);
}

#[test]
fn overclocked_state_replays_identically() {
    let mut a = fixture();
    a.set_overclock(125);
    for _ in 0..20 {
        a.run_frame();
    }
    // Step until the sub-cycle remainder is non-zero, so the test covers it.
    for _ in 0..12_345 {
        a.step();
    }
    while a.overclock_remainder == 0 {
        a.step();
    }
    let state = a.save_state();
    let mut b = fixture();
    b.set_overclock(125);
    b.load_state(&state).unwrap();
    assert_eq!(b.overclock_remainder, a.overclock_remainder);
    assert!(b.save_state() == state, "save after load must round-trip");
    assert_lockstep(&mut a, &mut b, 400_000);

    // At another overclock the remainder does not apply.
    let mut c = fixture();
    c.set_overclock(150);
    c.load_state(&state).unwrap();
    assert_eq!(c.overclock_remainder, 0);
}

#[test]
fn rejects_a_remainder_outside_its_overclock() {
    let mut sys = fixture();
    sys.set_overclock(125);
    let mut state = sys.save_state();
    // The remainder is the u16 before the undo flags and section list.
    let at = state.len() - TRAILER_LEN - SECTIONS_LEN - WINDOW_LEN - LATCH_LEN - UNDO_LEN - 2;
    state[at..at + 2].copy_from_slice(&125u16.to_le_bytes());
    let state = reseal(state);
    assert!(matches!(sys.load_state(&state), Err(StateError::Invalid(_))));
}

/// Replaces a current state's (empty) undo log and blit shift fields.
fn with_undo_fields(state: &[u8], fields: &[u8]) -> Vec<u8> {
    let at = state.len() - TRAILER_LEN - SECTIONS_LEN - WINDOW_LEN - LATCH_LEN - UNDO_LEN;
    let mut out = [&state[..at], fields, &state[at + UNDO_LEN..]].concat();
    let len = (out.len() - HEADER_LEN - TRAILER_LEN) as u32;
    out[12..16].copy_from_slice(&len.to_le_bytes());
    reseal(out)
}

#[test]
fn undo_log_and_blit_shift_are_validated() {
    let mut sys = fixture();
    let state = sys.save_state();
    let log = |entries: &[(u16, u8)]| {
        let mut out = vec![1];
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for &(addr, old) in entries {
            out.extend_from_slice(&addr.to_le_bytes());
            out.push(old);
        }
        out
    };
    let good = [log(&[(0x0080, 1), (0xE000, 2)]), vec![1, 3, 0, 0xFD, 0xFF]].concat();
    assert!(parse(&with_undo_fields(&state, &good)).is_ok());
    let bad = [
        [log(&[(0x0040, 1)]), vec![0]].concat(),                // not general RAM
        [log(&[(0xA000, 1)]), vec![0]].concat(),                // VRAM
        [log(&[(0xE000, 1), (0x0080, 2)]), vec![0]].concat(),   // out of order
        [log(&[(0x0080, 1), (0x0080, 2)]), vec![0]].concat(),   // repeated
        vec![1, 0xFF, 0xFF, 0],                                 // too long
        vec![2, 0],                                             // bad flag
        vec![0, 1, 0x01, 0x02, 0, 0],                           // shift too far
    ];
    for (i, fields) in bad.iter().enumerate() {
        let state = with_undo_fields(&state, fields);
        assert!(matches!(sys.load_state(&state), Err(StateError::Invalid(_))), "case {i}");
    }
    // Without a draw-only call to resume, a loaded log is dropped.
    sys.load_state(&with_undo_fields(&state, &good)).unwrap();
    assert!(!sys.machine.bus.undo_recording());
    assert_eq!(sys.machine.bus.dma_shift, None);
}

#[test]
fn undo_snapshot_keeps_the_oldest_value_of_each_address() {
    let mut sys = fixture();
    // A raw log as the bus records it: every write, repeats included.
    sys.machine.bus.restore_undo(Some(vec![(0xE001, 5), (0x0090, 1), (0xE001, 6), (0x0090, 2)]));
    assert_eq!(
        sys.machine.bus.undo_snapshot(),
        Some(vec![(0x0090, 1), (0xE001, 5)])
    );
}

#[test]
fn key_matrix_select_and_latch_survive_a_load() {
    use crate::bus::button;
    use crate::cpu::Bus;
    let mut a = fixture();
    // Select the button row while B is held: the latch writes B into P1's
    // low bits, so RAM no longer holds the select value 0x7FFF.
    a.machine.bus.input.buttons = button::B;
    a.poke(crate::regs::P1, 0xFF);
    a.poke(crate::regs::P2, 0x7F);
    assert_ne!(a.machine.bus.ram[crate::regs::P1 as usize], 0xFF);
    // Input changes after the last latch, before the game reads P0 again.
    a.machine.bus.input.buttons = button::B | button::A;
    let state = a.save_state();
    let mut b = fixture();
    b.load_state(&state).unwrap();
    assert_eq!(b.machine.bus.input_mux, 0x7FFF);
    assert_eq!(b.machine.bus.latched_input, a.machine.bus.latched_input);
    assert!(b.save_state() == state, "save after load must round-trip");
    let read = |sys: &mut System| sys.machine.bus.read(crate::regs::P0);
    assert_eq!(read(&mut b), read(&mut a), "P0 after the input change");
    assert_lockstep(&mut a, &mut b, 100_000);
}

#[test]
fn version_14_state_rebuilds_the_key_matrix_select_from_ram() {
    let mut a = fixture();
    a.machine.bus.input.buttons = crate::button::A;
    a.poke(crate::regs::P1, 0xFF);
    a.poke(crate::regs::P2, 0x7F);
    let v14 = with_tail(&a.save_state(), 14, &[0]);
    let mut b = fixture();
    b.load_state(&v14).unwrap();
    let ram = &b.machine.bus.ram;
    let from_ram = ram[crate::regs::P1 as usize] as u16 | (ram[crate::regs::P2 as usize] as u16) << 8;
    assert_eq!(b.machine.bus.input_mux, from_ram);
    assert_eq!(b.machine.bus.latched_input, b.machine.bus.input);
}

#[test]
fn frame_boundary_state_replays_identically() {
    let mut a = fixture();
    for _ in 0..31 {
        a.run_frame();
    }
    // VRAM has moved on since the last vblank; the saved frame must not be re-rendered.
    a.machine.bus.vram[0] ^= 0xFF;
    let shown = a.machine.framebuffer.clone();
    let mut b = fixture();
    b.load_state(&a.save_state()).unwrap();
    assert_eq!(b.machine.framebuffer, shown);
    for _ in 0..10 {
        assert_eq!(a.run_frame(), b.run_frame());
        assert_eq!(a.machine.framebuffer, b.machine.framebuffer);
        assert_eq!(a.machine.cycles, b.machine.cycles);
    }
    assert!(a.save_state() == b.save_state());
}

#[test]
fn halted_state_with_pending_dma_interrupt_replays_identically() {
    let mut a = fixture();
    for _ in 0..5 {
        a.run_frame();
    }
    while !a.machine.cpu.halted {
        a.step();
    }
    // The halted step runs the DMA; stop right after it with the IRQ pending.
    a.step();
    assert!(a.machine.cpu.halted);
    assert_ne!(a.machine.cpu.iflags, 0);
    assert!(a.machine.bus.timers.iter().any(|t| t.prescale_count != 0));
    let mut b = fixture();
    b.load_state(&a.save_state()).unwrap();
    assert!(b.machine.cpu.halted);
    assert_lockstep(&mut a, &mut b, 200_000);
}

/// A state without its launch tracking and CRC, for comparing a current
/// state with one restored from an older version.
fn without_launch(state: &[u8]) -> &[u8] {
    &state[..state.len() - TRAILER_LEN - FRAME_TAIL_LEN]
}

fn reseal(mut data: Vec<u8>) -> Vec<u8> {
    let body = data.len() - TRAILER_LEN;
    let crc = crc32(&data[..body]);
    data[body..].copy_from_slice(&crc.to_le_bytes());
    data
}

/// Replaces a state's trailing section list with `tail` and relabels it as
/// `version` (dropping the fields newer than it: overclock from 13, undo
/// log and blit shift from 14, input latch from 15, blit window from 16).
fn with_tail(state: &[u8], version: u32, tail: &[u8]) -> Vec<u8> {
    let newer = match version {
        ..13 => OVERCLOCK_LEN + UNDO_LEN + LATCH_LEN + WINDOW_LEN,
        13 => UNDO_LEN + LATCH_LEN + WINDOW_LEN,
        14 => LATCH_LEN + WINDOW_LEN,
        15 => WINDOW_LEN,
        _ => 0,
    };
    let body = &state[..state.len() - TRAILER_LEN - SECTIONS_LEN - newer];
    let mut out = [body, tail, &[0; TRAILER_LEN]].concat();
    out[8..12].copy_from_slice(&version.to_le_bytes());
    let len = (out.len() - HEADER_LEN - TRAILER_LEN) as u32;
    out[12..16].copy_from_slice(&len.to_le_bytes());
    reseal(out)
}
