use super::*;
use crate::bios::{Bios, INTERNAL_SIZE, KERNEL_SIZE};
use crate::cart::Cart;
use crate::cpu::{Irq, decode, disasm};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const CODE: u16 = 0x1020;
/// Launch state and owner bytes.
const LAUNCH_LEN: usize = 2;
/// Version 11 adds the per-loop native tick to version 10's timing clocks.
const TIMING_TAIL_LEN: usize = 39;
const FRAME_TAIL_LEN: usize = LAUNCH_LEN + 20 + 9 + 8 + TIMING_TAIL_LEN;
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
    sys.bus.input.buttons = crate::button::A | crate::button::LEFT;
    sys.bus.input.stylus = Some((4, 7));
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
        a.bus.write(addr, value);
    }
    a.bus.audio.set_capture(true);
    for _ in 0..913 {
        a.step();
    }
    assert_ne!(a.bus.audio.state.sample_phase, 0);
    let saved = a.save_state();
    a.bus.audio.clear_samples();
    let mut b = fixture();
    b.bus.audio.set_capture(true);
    b.bus.audio.tick(3000, &b.bus.ram);
    b.load_state(&saved).unwrap();
    assert_eq!(b.bus.audio.drain_samples().count(), 0);
    assert_lockstep(&mut a, &mut b, 20_000);
    assert_eq!(
        a.bus.audio.drain_samples().collect::<Vec<_>>(),
        b.bus.audio.drain_samples().collect::<Vec<_>>()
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

/// Steps both machines in lockstep and requires identical behaviour.
fn assert_lockstep(a: &mut System, b: &mut System, steps: usize) {
    for n in 0..steps {
        let ia = a.step();
        let ib = b.step();
        assert_eq!(ia, ib, "step {n}");
        assert_eq!(
            (a.cpu.pc, a.cycles, a.frame, a.cpu.iflags),
            (b.cpu.pc, b.cycles, b.frame, b.cpu.iflags),
            "step {n}"
        );
    }
    assert!(
        without_launch(&a.save_state()) == without_launch(&b.save_state()),
        "final machine state differs"
    );
    assert_eq!(a.framebuffer, b.framebuffer);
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
    while sys.frame < 90 {
        sys.step();
        halted |= sys.cpu.halted;
        if let Some(s) = sys.bus.selected_cart {
            slots[s] = true;
        }
    }
    for &(vector, counter) in &COUNTERS {
        assert_ne!(sys.bus.ram[counter as usize], 0, "vector {vector:04X}");
    }
    assert!(halted);
    assert_eq!(slots, [true, true]);
    assert!(sys.bus.timers.iter().all(|t| t.enabled));
    assert!(sys.bus.clock_timer_period.is_some());
    assert!(sys.bus.vram.iter().any(|&b| b != 0));
    assert!(sys.framebuffer.iter().any(|&p| p != 4));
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
    b.bus.input = InputState::default();
    b.load_state(&state).unwrap();
    assert!(b.save_state() == state, "save after load must round-trip");
    assert_eq!(b.bus.input, a.bus.input);
    assert_eq!(b.framebuffer, a.framebuffer);
    assert_lockstep(&mut a, &mut b, 400_000);
}

#[test]
fn sonic_fixed_point_physics_round_trips_and_version_6_defaults_it() {
    let mut source = fixture();
    source.run_frame();
    source.sonic_physics = crate::sonic_physics::State {
        horizontal_velocity: 1234,
        horizontal_position_fraction: 17,
        horizontal_initialized: true,
        horizontal_last_emitted: 5,
        vertical_velocity: -1000,
        vertical_position_fraction: 23,
        vertical_initialized: true,
        vertical_last_emitted: 0x1A,
        ..Default::default()
    };
    source.last_paced_frame = Some(source.frame);
    let current = source.save_state();

    let mut restored = fixture();
    restored.load_state(&current).unwrap();
    assert_eq!(restored.sonic_physics, source.sonic_physics);
    assert_eq!(restored.last_paced_frame, source.last_paced_frame);
    assert_eq!(restored.save_state(), current);

    let mut version_6 =
        current[..current.len() - TRAILER_LEN - FRAME_TAIL_LEN + LAUNCH_LEN].to_vec();
    version_6[8..12].copy_from_slice(&6u32.to_le_bytes());
    let payload_len = (version_6.len() - HEADER_LEN) as u32;
    version_6[12..16].copy_from_slice(&payload_len.to_le_bytes());
    version_6.extend_from_slice(&crc32(&version_6).to_le_bytes());

    let mut legacy = fixture();
    legacy.load_state(&version_6).unwrap();
    assert_eq!(legacy.sonic_physics, crate::sonic_physics::State::default());
    assert_eq!(legacy.last_paced_frame, None);
    assert_eq!(legacy.frame, source.frame);
}

#[test]
fn version_7_sonic_state_drops_unbounded_vertical_physics() {
    let mut source = fixture();
    source.run_frame();
    source.sonic_physics = crate::sonic_physics::State {
        horizontal_velocity: 1234,
        horizontal_position_fraction: 17,
        horizontal_initialized: true,
        horizontal_last_emitted: 5,
        vertical_initialized: true,
        vertical_last_emitted: 0x64,
        ..Default::default()
    };
    source.last_paced_frame = Some(source.frame);
    let current = source.save_state();

    // Version 7 has no last-emitted byte; its fall speed was uncapped.
    let version_8 = as_version_8(&current);
    let tail = version_8.len() - TRAILER_LEN - 9;
    let mut version_7 = version_8[..tail - 9].to_vec();
    version_7.extend_from_slice(&90_340i32.to_le_bytes());
    version_7.extend_from_slice(&0i32.to_le_bytes());
    version_7.extend_from_slice(&version_8[tail..version_8.len() - TRAILER_LEN]);
    version_7[8..12].copy_from_slice(&7u32.to_le_bytes());
    let payload_len = (version_7.len() - HEADER_LEN) as u32;
    version_7[12..16].copy_from_slice(&payload_len.to_le_bytes());
    version_7.extend_from_slice(&crc32(&version_7).to_le_bytes());

    let mut legacy = fixture();
    legacy.load_state(&version_7).unwrap();
    assert_eq!(
        legacy.sonic_physics,
        crate::sonic_physics::State {
            vertical_initialized: false,
            vertical_last_emitted: 0,
            ..source.sonic_physics
        }
    );
    assert_eq!(legacy.last_paced_frame, source.last_paced_frame);
}

#[test]
fn invalid_sonic_physics_accumulators_are_rejected_without_mutation() {
    let mut system = fixture();
    system.run_frame();
    system.sonic_physics = crate::sonic_physics::State {
        horizontal_velocity: 512,
        horizontal_position_fraction: 12,
        horizontal_initialized: true,
        horizontal_last_emitted: 2,
        ..Default::default()
    };
    let before = system.save_state();
    let mut invalid_state = before.clone();
    let horizontal_fraction = invalid_state.len() - TRAILER_LEN - FRAME_TAIL_LEN + LAUNCH_LEN + 11;
    invalid_state[horizontal_fraction..horizontal_fraction + 4]
        .copy_from_slice(&256i32.to_le_bytes());
    assert!(matches!(
        system.load_state(&reseal(invalid_state)),
        Err(StateError::Invalid(_))
    ));
    assert_eq!(system.save_state(), before);
}

#[test]
fn frame_boundary_state_replays_identically() {
    let mut a = fixture();
    for _ in 0..31 {
        a.run_frame();
    }
    // VRAM has moved on since the last vblank; the saved frame must not be re-rendered.
    a.bus.vram[0] ^= 0xFF;
    let shown = a.framebuffer.clone();
    let mut b = fixture();
    b.load_state(&a.save_state()).unwrap();
    assert_eq!(b.framebuffer, shown);
    for _ in 0..10 {
        assert_eq!(a.run_frame(), b.run_frame());
        assert_eq!(a.framebuffer, b.framebuffer);
        assert_eq!(a.cycles, b.cycles);
    }
    assert!(a.save_state() == b.save_state());
}

#[test]
fn halted_state_with_pending_dma_interrupt_replays_identically() {
    let mut a = fixture();
    for _ in 0..5 {
        a.run_frame();
    }
    while !a.cpu.halted {
        a.step();
    }
    // The halted step runs the DMA; stop right after it with the IRQ pending.
    a.step();
    assert!(a.cpu.halted);
    assert_ne!(a.cpu.iflags, 0);
    assert!(a.bus.timers.iter().any(|t| t.prescale_count != 0));
    let mut b = fixture();
    b.load_state(&a.save_state()).unwrap();
    assert!(b.cpu.halted);
    assert_lockstep(&mut a, &mut b, 200_000);
}

/// Byte offset of the interrupt nesting depth in a version 6 state.
fn irq_depth_offset(state: &[u8]) -> usize {
    state.len() - TRAILER_LEN - FRAME_TAIL_LEN - FRAMEBUFFER_LEN - 16 - 1
}

/// Byte offset of the outstanding DMA transfer time in a version 6 state.
fn dma_busy_offset(state: &[u8]) -> usize {
    irq_depth_offset(state) - 4
}

/// A state without its launch tracking and CRC, for comparing a current
/// state with one restored from an older version.
fn without_launch(state: &[u8]) -> &[u8] {
    &state[..state.len() - TRAILER_LEN - FRAME_TAIL_LEN]
}

/// Re-labels a current state as `version`, dropping the interrupt nesting
/// depth and the launch tracking.
fn as_version_4_or_3(state: &[u8], version: u32) -> Vec<u8> {
    let at = irq_depth_offset(state);
    let mut old = [
        &state[..at],
        without_launch(state)[at + 1..].as_ref(),
        &state[state.len() - TRAILER_LEN..],
    ]
    .concat();
    old[8..12].copy_from_slice(&version.to_le_bytes());
    let len = (old.len() - HEADER_LEN - TRAILER_LEN) as u32;
    old[12..16].copy_from_slice(&len.to_le_bytes());
    reseal(old)
}

/// Runs to the first halt of the fixture, then through the step that starts
/// its DMA; returns the cycle count before that step.
fn start_fixture_dma(sys: &mut System) -> u64 {
    for _ in 0..5 {
        sys.run_frame();
    }
    while !sys.cpu.halted {
        sys.step();
    }
    let start = sys.cycles;
    sys.step();
    start
}

#[test]
fn timed_dma_wakes_at_once_and_charges_bus_contention() {
    // 17 x 17 pixels at 1 cycle each, halved at 2x (rounded down).
    for (overclock, expected) in [(100, 289), (200, 144)] {
        let mut sys = fixture();
        sys.set_overclock(overclock);
        sys.set_dma_timing(true);
        let start = start_fixture_dma(&mut sys);
        // The halted step that ran the transfer absorbed its own cycles.
        let first_step = (sys.cycles - start) as u32;
        assert_eq!(
            sys.bus.dma_busy + first_step,
            expected,
            "overclock {overclock}"
        );
        let mut instant = fixture();
        instant.set_overclock(overclock);
        start_fixture_dma(&mut instant);
        assert_eq!(instant.bus.dma_busy, 0);
        // Same pixels, and the completion interrupt is pending in both.
        assert_eq!(sys.bus.vram, instant.bus.vram);
        assert_eq!(sys.cpu.iflags, instant.cpu.iflags);
        assert_ne!(sys.cpu.iflags, 0);

        // A running CPU is slowed by the outstanding time until it is paid.
        let mut stalled = 0;
        while sys.bus.dma_busy != 0 {
            let owed = sys.bus.dma_busy;
            let before = sys.cycles;
            let info = sys.step();
            let took = (sys.cycles - before) as u32;
            let main_level = sys.cpu.irq_depth == 0;
            if main_level && !info.halted && owed >= info.cycles && overclock == 100 {
                assert_eq!(took, info.cycles * 2, "stalled step at {owed} owed");
            }
            stalled += 1;
        }
        assert!(stalled > 1, "contention paid in {stalled} steps");
    }
}

#[test]
fn interrupt_handlers_run_at_full_speed_during_dma_contention() {
    let mut sys = fixture();
    sys.set_dma_timing(true);
    start_fixture_dma(&mut sys);
    let mut handler_steps = 0;
    while sys.bus.dma_busy != 0 {
        let owed = sys.bus.dma_busy;
        let before = sys.cycles;
        let info = sys.step();
        if sys.cpu.irq_depth != 0 && !info.halted {
            assert_eq!(sys.bus.dma_busy, owed, "handler paid DMA time");
            assert_eq!((sys.cycles - before) as u32, info.cycles);
            handler_steps += 1;
        }
    }
    assert!(handler_steps > 0, "no handler ran during the transfer");
}

#[test]
fn state_inside_an_interrupt_handler_keeps_its_depth() {
    let mut a = fixture();
    a.set_dma_timing(true);
    for _ in 0..5 {
        a.run_frame();
    }
    while a.cpu.irq_depth == 0 {
        a.step();
    }
    let state = a.save_state();
    assert_eq!(state[irq_depth_offset(&state)], a.cpu.irq_depth);
    let mut b = fixture();
    b.set_dma_timing(true);
    b.load_state(&state).unwrap();
    assert_eq!(b.cpu.irq_depth, a.cpu.irq_depth);
    assert_lockstep(&mut a, &mut b, 200_000);

    // Older states have no depth and load at main level.
    let mut c = fixture();
    c.load_state(&as_version_4_or_3(&state, 4)).unwrap();
    assert_eq!(c.cpu.irq_depth, 0);
}

#[test]
fn dma_timing_off_matches_instant_dma() {
    let mut a = fixture();
    let mut b = fixture();
    b.set_dma_timing(true);
    b.set_dma_timing(false);
    assert_eq!(b.bus.dma_cycles_per_kilopixel, 0);
    assert_lockstep(&mut a, &mut b, 300_000);
}

#[test]
fn disabling_dma_timing_drops_the_outstanding_time() {
    let mut sys = fixture();
    sys.set_dma_timing(true);
    start_fixture_dma(&mut sys);
    assert_ne!(sys.bus.dma_busy, 0);
    sys.set_dma_timing(false);
    assert_eq!(sys.bus.dma_busy, 0);
}

#[test]
fn mid_dma_state_replays_identically() {
    let mut a = fixture();
    a.set_dma_timing(true);
    start_fixture_dma(&mut a);
    for _ in 0..20 {
        a.step();
    }
    assert_ne!(a.bus.dma_busy, 0);
    let state = a.save_state();
    assert_eq!(
        u32::from_le_bytes(state[dma_busy_offset(&state)..][..4].try_into().unwrap()),
        a.bus.dma_busy
    );
    let mut b = fixture();
    b.set_dma_timing(true);
    b.load_state(&state).unwrap();
    assert_eq!(b.bus.dma_busy, a.bus.dma_busy);
    assert_lockstep(&mut a, &mut b, 200_000);

    // Without DMA timing the outstanding time is dropped on load.
    let mut c = fixture();
    c.load_state(&state).unwrap();
    assert_eq!(c.bus.dma_busy, 0);
}

#[test]
fn version_3_state_in_a_transfer_raises_its_completion_interrupt() {
    let mut a = fixture();
    a.set_dma_timing(true);
    start_fixture_dma(&mut a);
    a.step();
    assert_ne!(a.bus.dma_busy, 0);
    let v3 = as_version_4_or_3(&a.save_state(), 3);
    let mut b = fixture();
    b.set_dma_timing(true);
    b.load_state(&v3).unwrap();
    assert_eq!(b.bus.dma_busy, a.bus.dma_busy);
    assert_ne!(b.bus.irq_requests & 1 << Irq::Dma as u8, 0);
}

#[test]
fn version_2_state_loads_with_no_dma_in_flight() {
    let mut a = fixture();
    for _ in 0..12 {
        a.run_frame();
    }
    let current = a.save_state();
    let at = dma_busy_offset(&current);
    let mut v2 = [
        &current[..at],
        without_launch(&current)[at + 5..].as_ref(),
        &current[current.len() - TRAILER_LEN..],
    ]
    .concat();
    v2[8..12].copy_from_slice(&2u32.to_le_bytes());
    let len = (v2.len() - HEADER_LEN - TRAILER_LEN) as u32;
    v2[12..16].copy_from_slice(&len.to_le_bytes());
    let v2 = reseal(v2);
    assert_eq!(inspect(&v2).unwrap().version, 2);
    let mut b = fixture();
    b.load_state(&v2).unwrap();
    assert_eq!(b.frame_owner(), crate::presentation::FrameOwner::Unknown);
    assert!(without_launch(&b.save_state()) == without_launch(&current));
    assert_lockstep(&mut a, &mut b, 100_000);
}

#[test]
fn oversized_dma_time_is_rejected() {
    let mut sys = fixture();
    let before = sys.save_state();
    let mut bad = before.clone();
    let at = dma_busy_offset(&bad);
    bad[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        sys.load_state(&reseal(bad)),
        Err(StateError::Invalid(_))
    ));
    assert!(sys.save_state() == before);
}

#[test]
fn state_survives_a_file_round_trip_into_a_new_machine() {
    let dir = temp_dir("file");
    let path = dir.join("slot1.gcs");
    let mut a = fixture();
    for _ in 0..45 {
        a.run_frame();
    }
    write_file(&path, &a.save_state()).unwrap();
    drop(a);

    let data = read_file(&path).unwrap();
    let info = inspect(&data).unwrap();
    assert_eq!(info.frame, 45);
    let mut b = fixture();
    b.load_state(&data).unwrap();
    let mut c = fixture();
    c.load_state(&data).unwrap();
    assert_eq!(info.machine, b.machine_id());
    assert_lockstep(&mut b, &mut c, 100_000);

    // Overwrite in place; no temporary files are left behind.
    write_file(&path, &b.save_state()).unwrap();
    assert!(read_file(&path).unwrap() == b.save_state());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn keeps_debugger_settings_and_clears_watch_hit() {
    let mut a = fixture();
    a.run_frame();
    let state = a.save_state();
    let mut b = fixture();
    b.breakpoints = vec![0x1234];
    b.break_on_unknown = true;
    b.bus.write_watches = vec![(0xA000, 0xDFFF)];
    b.bus.watch_hit = Some(crate::memory::WatchHit {
        addr: 0xA000,
        value: 1,
    });
    b.load_state(&state).unwrap();
    assert_eq!(b.breakpoints, vec![0x1234]);
    assert!(b.break_on_unknown);
    assert_eq!(b.bus.write_watches, vec![(0xA000, 0xDFFF)]);
    assert_eq!(b.bus.watch_hit, None);
}

#[test]
fn migrates_legacy_timer_units() {
    let mut source = fixture();
    source.run_frame();
    assert_eq!(source.bus.timers[1].prescale_max, 1024 * 3456);
    for (legacy_max, expected_count) in [(512, 201 * 2 * 3456), (1024, 201 * 3456)] {
        source.bus.timers[1].prescale_max = legacy_max;
        source.bus.timers[1].prescale_count = 201;
        let legacy_state = source.save_state();

        let mut restored = fixture();
        restored.load_state(&legacy_state).unwrap();
        assert_eq!(restored.bus.timers[1].prescale_max, 1024 * 3456);
        assert_eq!(restored.bus.timers[1].prescale_count, expected_count);
    }
}

fn reseal(mut data: Vec<u8>) -> Vec<u8> {
    let body = data.len() - TRAILER_LEN;
    let crc = crc32(&data[..body]);
    data[body..].copy_from_slice(&crc.to_le_bytes());
    data
}

fn as_version_8(state: &[u8]) -> Vec<u8> {
    let state = as_version_9(state);
    let tail = state.len() - TRAILER_LEN - (FRAME_TAIL_LEN - TIMING_TAIL_LEN);
    let horizontal_remainder = tail + LAUNCH_LEN + 1 + 4;
    let vertical_remainder = horizontal_remainder + 4 + 4 + 1 + 1 + 4;
    let mut version_8 = [
        &state[..horizontal_remainder],
        &state[horizontal_remainder + 4..vertical_remainder],
        &state[vertical_remainder + 4..],
    ]
    .concat();
    version_8[8..12].copy_from_slice(&8u32.to_le_bytes());
    let payload_len = (version_8.len() - HEADER_LEN - TRAILER_LEN) as u32;
    version_8[12..16].copy_from_slice(&payload_len.to_le_bytes());
    reseal(version_8)
}

fn as_version_9(state: &[u8]) -> Vec<u8> {
    let mut version_9 = state[..state.len() - TRAILER_LEN - TIMING_TAIL_LEN].to_vec();
    version_9[8..12].copy_from_slice(&9u32.to_le_bytes());
    let payload_len = (version_9.len() - HEADER_LEN) as u32;
    version_9[12..16].copy_from_slice(&payload_len.to_le_bytes());
    version_9.extend_from_slice(&crc32(&version_9).to_le_bytes());
    version_9
}

type Check = fn(&StateError) -> bool;

#[test]
fn rejects_bad_files_without_touching_the_machine() {
    let mut src = fixture();
    for _ in 0..3 {
        src.run_frame();
    }
    let good = src.save_state();
    let mut sys = fixture();
    for _ in 0..7 {
        sys.run_frame();
    }
    let before = sys.save_state();

    let mut cases: Vec<(&str, Vec<u8>, Check)> = vec![
        ("empty", vec![], |e| matches!(e, StateError::NotAState)),
        ("short magic", MAGIC[..3].to_vec(), |e| {
            matches!(e, StateError::Truncated)
        }),
        ("header only", good[..HEADER_LEN].to_vec(), |e| {
            matches!(e, StateError::Truncated)
        }),
        ("truncated", good[..good.len() - 1].to_vec(), |e| {
            matches!(e, StateError::Truncated)
        }),
        ("garbage", b"P6\n200 160\n255\n".to_vec(), |e| {
            matches!(e, StateError::NotAState)
        }),
    ];
    let mut flipped = good.clone();
    flipped[HEADER_LEN + 100] ^= 0x01;
    cases.push(("flipped", flipped, |e| matches!(e, StateError::Corrupt)));
    let mut version = good.clone();
    version[8] = 1;
    cases.push(("version", version, |e| {
        matches!(e, StateError::UnsupportedVersion(1))
    }));
    let mut huge = good.clone();
    huge[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    cases.push(("huge", huge, |e| matches!(e, StateError::TooLarge(_))));
    let mut trailing = good.clone();
    trailing.push(0);
    cases.push(("trailing", trailing, |e| {
        matches!(e, StateError::Invalid(_))
    }));
    let mut pen = good.clone();
    let fb = pen.len() - TRAILER_LEN - FRAME_TAIL_LEN - 1;
    pen[fb] = 9;
    cases.push(("pen", reseal(pen), |e| matches!(e, StateError::Invalid(_))));
    for at in 0..LAUNCH_LEN {
        let mut launch = good.clone();
        let offset = launch.len() - TRAILER_LEN - FRAME_TAIL_LEN + at;
        launch[offset] = 3;
        cases.push(("launch tracking", reseal(launch), |e| {
            matches!(e, StateError::Invalid(_))
        }));
    }
    let mut frame = good.clone();
    let frame_at = good.len() - TRAILER_LEN - FRAME_TAIL_LEN - FRAMEBUFFER_LEN - 8;
    frame[frame_at..frame_at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    cases.push(("frame", reseal(frame), |e| {
        matches!(e, StateError::Invalid(_))
    }));
    let mut short_len = good.clone();
    let len = u32::from_le_bytes(good[12..16].try_into().unwrap()) - 1;
    short_len[12..16].copy_from_slice(&len.to_le_bytes());
    short_len.remove(HEADER_LEN);
    cases.push(("short payload", reseal(short_len), |e| {
        matches!(e, StateError::Invalid(_))
    }));

    for (name, data, expected) in cases {
        let err = sys.load_state(&data).expect_err(name);
        assert!(expected(&err), "{name}: unexpected error {err:?}");
        assert!(!err.to_string().is_empty());
        assert!(sys.save_state() == before, "{name}: machine changed");
    }
    sys.load_state(&good).unwrap();
}

#[test]
fn rejects_states_for_other_images_or_slot_layouts() {
    let mut src = fixture();
    src.run_frame();
    let state = src.save_state();

    let mut other_bios = System::new(bios(0xAA));
    other_bios.insert_cart(0, cart(3));
    other_bios.insert_cart(1, cart(5));
    let mut swapped = System::new(bios(0));
    swapped.insert_cart(0, cart(5));
    swapped.insert_cart(1, cart(3));
    let mut empty_slot = System::new(bios(0));
    empty_slot.insert_cart(0, cart(3));
    let mut no_carts = System::new(bios(0));

    let cases: [(&mut System, Check); 4] = [
        (&mut other_bios, |e| {
            matches!(e, StateError::BiosMismatch { .. })
        }),
        (&mut swapped, |e| {
            matches!(e, StateError::CartMismatch { slot: 0, .. })
        }),
        (&mut empty_slot, |e| {
            matches!(
                e,
                StateError::CartMismatch {
                    slot: 1,
                    current: None,
                    ..
                }
            )
        }),
        (&mut no_carts, |e| {
            matches!(e, StateError::CartMismatch { slot: 0, .. })
        }),
    ];
    for (sys, check) in cases {
        let before = sys.save_state();
        let err = sys.load_state(&state).unwrap_err();
        assert!(check(&err), "unexpected error {err}");
        assert!(sys.save_state() == before);
    }

    // A state from an empty slot also refuses a machine that has a cart there.
    let mut bare = System::new(bios(0));
    bare.run_frame();
    let mut with_cart = fixture();
    assert!(matches!(
        with_cart.load_state(&bare.save_state()),
        Err(StateError::CartMismatch {
            slot: 0,
            state: None,
            ..
        })
    ));
}

#[test]
fn ejected_cart_banks_still_round_trip() {
    let mut sys = fixture();
    for _ in 0..3 {
        sys.run_frame();
    }
    sys.eject_cart(1);
    for _ in 0..3 {
        sys.run_frame();
    }
    let state = sys.save_state();
    let mut other = System::new(bios(0));
    other.insert_cart(0, cart(3));
    other.load_state(&state).unwrap();
    assert_lockstep(&mut sys, &mut other, 50_000);
}

#[test]
fn failed_writes_and_oversized_reads_are_reported() {
    let dir = temp_dir("write");
    let path = dir.join("keep.gcs");
    let mut sys = fixture();
    sys.run_frame();
    let original = sys.save_state();
    write_file(&path, &original).unwrap();

    // The target is a directory: the save fails and nothing else changes.
    let blocked = dir.join("blocked.gcs");
    fs::create_dir(&blocked).unwrap();
    assert!(write_file(&blocked, &original).is_err());
    assert!(blocked.is_dir());
    // The parent does not exist.
    assert!(write_file(&dir.join("missing").join("x.gcs"), &original).is_err());
    assert!(fs::read(&path).unwrap() == original);
    assert_eq!(
        fs::read_dir(&dir).unwrap().count(),
        2,
        "temporary file left behind"
    );

    let big = dir.join("big.gcs");
    fs::write(&big, vec![0u8; MAX_STATE_SIZE as usize + 1]).unwrap();
    assert!(matches!(read_file(&big), Err(StateError::TooLarge(_))));
    assert!(matches!(
        read_file(&dir.join("absent.gcs")),
        Err(StateError::Io(_))
    ));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn state_size_is_well_below_the_limit() {
    let len = fixture().save_state().len() as u64;
    assert!(len < MAX_STATE_SIZE / 2, "{len}");
}

#[test]
fn substep_remainders_round_trip_and_version_8_defaults_them() {
    let mut source = fixture();
    source.sonic_physics = crate::sonic_physics::State {
        horizontal_initialized: true,
        horizontal_velocity: 2 * crate::sonic_physics::SCALE,
        horizontal_velocity_remainder: 123,
        horizontal_position_fraction: 17,
        horizontal_last_emitted: 2,
        vertical_initialized: true,
        vertical_velocity: -crate::sonic_physics::SCALE,
        vertical_velocity_remainder: 87,
        vertical_position_fraction: 31,
        vertical_last_emitted: source.bus.ram[0xE4],
    };
    let current = source.save_state();
    let mut restored = fixture();
    restored.load_state(&current).unwrap();
    assert_eq!(restored.sonic_physics, source.sonic_physics);

    let version_8 = as_version_8(&current);
    let mut restored = fixture();
    restored.load_state(&version_8).unwrap();
    assert_eq!(restored.sonic_physics.horizontal_velocity_remainder, 0);
    assert_eq!(restored.sonic_physics.vertical_velocity_remainder, 0);
    assert_eq!(
        restored.sonic_physics.horizontal_velocity,
        source.sonic_physics.horizontal_velocity
    );
    assert_eq!(
        restored.sonic_physics.vertical_velocity,
        source.sonic_physics.vertical_velocity
    );
}

#[test]
fn sonic_timing_round_trips_and_version_9_defaults_it() {
    let mut source = fixture();
    source.run_frame();
    source.sonic_timing = crate::sonic_physics::Timing {
        last_update_cycles: Some(source.cycles - 10),
        timestep: 37,
        timestep_remainder: 123456,
        last_animation_frame: Some(source.frame),
        horizontal_fraction: 123,
        vertical_fraction: 87,
        native_tick: false,
    };
    let current = source.save_state();
    let mut restored = fixture();
    restored.load_state(&current).unwrap();
    assert_eq!(restored.sonic_timing, source.sonic_timing);
    assert_eq!(restored.save_state(), current);
    let mut version_10 = current[..current.len() - TRAILER_LEN - 1].to_vec();
    version_10[8..12].copy_from_slice(&10u32.to_le_bytes());
    let payload_len = (version_10.len() - HEADER_LEN) as u32;
    version_10[12..16].copy_from_slice(&payload_len.to_le_bytes());
    version_10.extend_from_slice(&[0; TRAILER_LEN]);
    restored.load_state(&reseal(version_10)).unwrap();
    assert!(restored.sonic_timing.native_tick);
    assert_eq!(restored.sonic_timing.timestep, source.sonic_timing.timestep);
    restored.load_state(&as_version_9(&current)).unwrap();
    assert_eq!(
        restored.sonic_timing,
        crate::sonic_physics::Timing::default()
    );
}

#[test]
fn invalid_sonic_timing_is_rejected_without_mutation() {
    let mut system = fixture();
    system.run_frame();
    let before = system.save_state();
    let tail = before.len() - TRAILER_LEN - TIMING_TAIL_LEN;
    let mut cases = Vec::new();
    let mut bad_tick = before.clone();
    bad_tick[tail + 38] = 2;
    cases.push(bad_tick);
    let mut future_update = before.clone();
    future_update[tail] = 1;
    future_update[tail + 1..tail + 9].copy_from_slice(&(system.cycles + 1).to_le_bytes());
    cases.push(future_update);
    let mut bad_timestep = before.clone();
    bad_timestep[tail + 9..tail + 13]
        .copy_from_slice(&(crate::sonic_physics::MAX_TIMESTEP + 1).to_le_bytes());
    cases.push(bad_timestep);
    let mut bad_remainder = before.clone();
    bad_remainder[tail + 13..tail + 21]
        .copy_from_slice(&crate::sonic_physics::TIMESTEP_DENOMINATOR.to_le_bytes());
    cases.push(bad_remainder);
    let mut future_animation = before.clone();
    future_animation[tail + 21] = 1;
    future_animation[tail + 22..tail + 30].copy_from_slice(&(system.frame + 1).to_le_bytes());
    cases.push(future_animation);
    for offset in [30, 34] {
        let mut bad_fraction = before.clone();
        bad_fraction[tail + offset..tail + offset + 4].copy_from_slice(&256i32.to_le_bytes());
        cases.push(bad_fraction);
    }
    for invalid in cases {
        assert!(matches!(
            system.load_state(&reseal(invalid)),
            Err(StateError::Invalid(_))
        ));
        assert_eq!(system.save_state(), before);
    }
}

/// Steps until `frames` vblanks have passed, returning (non-halted CPU cycles,
/// halted cycles).
fn run_counting(sys: &mut System, frames: u64) -> (u64, u64) {
    let (mut cpu, mut halted) = (0, 0);
    while sys.frame < frames {
        let info = sys.step();
        if info.halted {
            halted += u64::from(info.cycles);
        } else {
            cpu += u64::from(info.cycles);
        }
    }
    (cpu, halted)
}

#[test]
fn overclock_converts_cpu_cycles_exactly() {
    for percent in [125, 200, 300, 400, 600, 800] {
        let mut sys = fixture();
        sys.set_overclock(percent);
        let (cpu, halted) = run_counting(&mut sys, 6);
        assert!(halted > 0, "fixture should halt for DMA");
        let expected = halted + cpu * 100 / u64::from(percent);
        assert!(
            sys.cycles == expected || sys.cycles == expected + 1,
            "{percent}%: {} vs {expected}",
            sys.cycles
        );
    }
}

#[test]
fn overclock_speeds_cpu_but_keeps_machine_clock() {
    let mut stock = fixture();
    let mut fast = fixture();
    fast.set_overclock(250);
    let (stock_cpu, _) = run_counting(&mut stock, 8);
    let (fast_cpu, _) = run_counting(&mut fast, 8);
    assert!(fast_cpu * 10 >= stock_cpu * 24, "{fast_cpu} vs {stock_cpu}");
    assert_eq!(stock.frame, fast.frame);
    assert!(stock.cycles.abs_diff(fast.cycles) < 64);
    // Peripheral interrupts advance with machine time, not CPU speed; the
    // program-driven DMA count (0x80) rises with CPU speed.
    for (_, counter) in COUNTERS.into_iter().filter(|&(_, c)| c != 0x80) {
        let a = stock.bus.ram[counter as usize];
        let b = fast.bus.ram[counter as usize];
        assert!(
            (a.wrapping_sub(b) as i8).abs() <= 1,
            "counter {counter:02X}: {a} vs {b}"
        );
    }
    assert!(fast.bus.ram[0x80] > stock.bus.ram[0x80]);
    assert_eq!(stock.bus.ram[0x82], fast.bus.ram[0x82], "vblank count");
}

#[test]
fn stock_overclock_is_bit_identical() {
    let mut plain = fixture();
    let mut toggled = fixture();
    toggled.set_overclock(330);
    toggled.set_overclock(100);
    for _ in 0..5 {
        plain.run_frame();
        toggled.run_frame();
    }
    assert_eq!(plain.cycles, toggled.cycles);
    assert!(plain.save_state() == toggled.save_state());
}

#[test]
fn eightfold_overclock_keeps_peripherals_at_machine_speed() {
    let mut stock = fixture();
    let mut fast = fixture();
    fast.set_overclock(800);
    assert_eq!(fast.overclock(), 800);
    stock.bus.audio.set_capture(true);
    fast.bus.audio.set_capture(true);
    let (stock_cpu, _) = run_counting(&mut stock, 8);
    let (fast_cpu, _) = run_counting(&mut fast, 8);
    assert!(fast_cpu > stock_cpu);
    assert_eq!(stock.frame, fast.frame);
    assert!(stock.cycles.abs_diff(fast.cycles) < 64);
    for (_, counter) in COUNTERS.into_iter().filter(|&(_, c)| c != 0x80) {
        let a = stock.bus.ram[counter as usize];
        let b = fast.bus.ram[counter as usize];
        assert!(
            (a.wrapping_sub(b) as i8).abs() <= 1,
            "counter {counter:02X}: {a} vs {b}"
        );
    }
    let stock_samples = stock.bus.audio.drain_samples().count();
    let fast_samples = fast.bus.audio.drain_samples().count();
    assert!(stock_samples > 0);
    assert!(stock_samples.abs_diff(fast_samples) <= 1);
}

#[test]
fn host_settings_are_kept_across_power_on_and_loads() {
    let mut sys = fixture();
    sys.set_overclock(1000);
    assert_eq!(sys.overclock(), crate::system::OVERCLOCK_MAX);
    sys.set_overclock(50);
    assert_eq!(sys.overclock(), crate::system::OVERCLOCK_MIN);
    assert!(!sys.auto_power_off_disable_supported());
    sys.set_auto_power_off_disabled(true);
    sys.bus.ram[0x012F] = 0;
    sys.step();
    assert_eq!(sys.bus.ram[0x012F], 0);
    sys.run_frame();
    let state = sys.save_state();
    sys.set_overclock(175);
    sys.set_auto_power_off_disabled(false);
    sys.load_state(&state).unwrap();
    assert_eq!(sys.overclock(), 175);
    assert!(!sys.auto_power_off_disabled());
    sys.set_auto_power_off_disabled(true);
    sys.power_on();
    sys.reset();
    assert_eq!(sys.overclock(), 175);
    assert!(sys.auto_power_off_disabled());
}
