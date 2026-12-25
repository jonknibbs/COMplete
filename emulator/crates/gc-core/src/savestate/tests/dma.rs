//! DMA timing and transfers in flight across a save state.

use super::*;

/// Byte offset of the interrupt nesting depth in a version 6 state.
fn irq_depth_offset(state: &[u8]) -> usize {
    state.len() - TRAILER_LEN - FRAME_TAIL_LEN - FRAMEBUFFER_LEN - 16 - 1
}

/// Byte offset of the outstanding DMA transfer time in a version 6 state.
fn dma_busy_offset(state: &[u8]) -> usize {
    irq_depth_offset(state) - 4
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
    while !sys.machine.cpu.halted {
        sys.step();
    }
    let start = sys.machine.cycles;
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
        let first_step = (sys.machine.cycles - start) as u32;
        assert_eq!(
            sys.machine.bus.dma_busy + first_step,
            expected,
            "overclock {overclock}"
        );
        let mut instant = fixture();
        instant.set_overclock(overclock);
        start_fixture_dma(&mut instant);
        assert_eq!(instant.machine.bus.dma_busy, 0);
        // Same pixels, and the completion interrupt is pending in both.
        assert_eq!(sys.machine.bus.vram, instant.machine.bus.vram);
        assert_eq!(sys.machine.cpu.iflags, instant.machine.cpu.iflags);
        assert_ne!(sys.machine.cpu.iflags, 0);

        // A running CPU is slowed by the outstanding time until it is paid.
        let mut stalled = 0;
        while sys.machine.bus.dma_busy != 0 {
            let owed = sys.machine.bus.dma_busy;
            let before = sys.machine.cycles;
            let info = sys.step();
            let took = (sys.machine.cycles - before) as u32;
            let main_level = sys.machine.cpu.irq_depth == 0;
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
    while sys.machine.bus.dma_busy != 0 {
        let owed = sys.machine.bus.dma_busy;
        let before = sys.machine.cycles;
        let info = sys.step();
        if sys.machine.cpu.irq_depth != 0 && !info.halted {
            assert_eq!(sys.machine.bus.dma_busy, owed, "handler paid DMA time");
            assert_eq!((sys.machine.cycles - before) as u32, info.cycles);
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
    while a.machine.cpu.irq_depth == 0 {
        a.step();
    }
    let state = a.save_state();
    assert_eq!(state[irq_depth_offset(&state)], a.machine.cpu.irq_depth);
    let mut b = fixture();
    b.set_dma_timing(true);
    b.load_state(&state).unwrap();
    assert_eq!(b.machine.cpu.irq_depth, a.machine.cpu.irq_depth);
    assert_lockstep(&mut a, &mut b, 200_000);

    // Older states have no depth and load at main level.
    let mut c = fixture();
    c.load_state(&as_version_4_or_3(&state, 4)).unwrap();
    assert_eq!(c.machine.cpu.irq_depth, 0);
}

#[test]
fn dma_timing_off_matches_instant_dma() {
    let mut a = fixture();
    let mut b = fixture();
    b.set_dma_timing(true);
    b.set_dma_timing(false);
    assert_eq!(b.machine.bus.dma_cycles_per_kilopixel, 0);
    assert_lockstep(&mut a, &mut b, 300_000);
}

#[test]
fn disabling_dma_timing_drops_the_outstanding_time() {
    let mut sys = fixture();
    sys.set_dma_timing(true);
    start_fixture_dma(&mut sys);
    assert_ne!(sys.machine.bus.dma_busy, 0);
    sys.set_dma_timing(false);
    assert_eq!(sys.machine.bus.dma_busy, 0);
}

#[test]
fn mid_dma_state_replays_identically() {
    let mut a = fixture();
    a.set_dma_timing(true);
    start_fixture_dma(&mut a);
    for _ in 0..20 {
        a.step();
    }
    assert_ne!(a.machine.bus.dma_busy, 0);
    let state = a.save_state();
    assert_eq!(
        u32::from_le_bytes(state[dma_busy_offset(&state)..][..4].try_into().unwrap()),
        a.machine.bus.dma_busy
    );
    let mut b = fixture();
    b.set_dma_timing(true);
    b.load_state(&state).unwrap();
    assert_eq!(b.machine.bus.dma_busy, a.machine.bus.dma_busy);
    assert_lockstep(&mut a, &mut b, 200_000);

    // Without DMA timing the outstanding time is dropped on load.
    let mut c = fixture();
    c.load_state(&state).unwrap();
    assert_eq!(c.machine.bus.dma_busy, 0);
}

#[test]
fn version_3_state_in_a_transfer_raises_its_completion_interrupt() {
    let mut a = fixture();
    a.set_dma_timing(true);
    start_fixture_dma(&mut a);
    a.step();
    assert_ne!(a.machine.bus.dma_busy, 0);
    let v3 = as_version_4_or_3(&a.save_state(), 3);
    let mut b = fixture();
    b.set_dma_timing(true);
    b.load_state(&v3).unwrap();
    assert_eq!(b.machine.bus.dma_busy, a.machine.bus.dma_busy);
    assert_ne!(b.machine.bus.irq_requests & 1 << Irq::Dma as u8, 0);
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

/// Byte offset of the blit interrupt-loss window in a current state.
fn blit_window_offset(state: &[u8]) -> usize {
    state.len() - TRAILER_LEN - SECTIONS_LEN - WINDOW_LEN
}

#[test]
fn an_open_blit_window_survives_a_save_state() {
    let mut sys = fixture();
    sys.set_blit_irq_loss(true);
    let tim1 = 1 << Irq::Tim1 as u8;
    sys.machine.bus.blit_mask.restore((5000, tim1, tim1));
    let state = sys.save_state();
    let mut other = fixture();
    other.set_blit_irq_loss(true);
    other.load_state(&state).unwrap();
    assert_eq!(other.machine.bus.blit_mask.window(), (5000, tim1, tim1));
    assert_eq!(other.save_state(), state);
    // With the model off here, the window is dropped.
    let mut off = fixture();
    off.load_state(&state).unwrap();
    assert_eq!(off.machine.bus.blit_mask.window(), (0, 0, 0));
}

#[test]
fn rejects_a_corrupt_blit_window_and_loads_older_states_without_one() {
    let mut sys = fixture();
    sys.set_blit_irq_loss(true);
    let good = sys.save_state();
    let at = blit_window_offset(&good);
    let corrupt = |bytes: [u8; 8]| {
        let mut state = good.clone();
        state[at..at + 8].copy_from_slice(&bytes);
        reseal(state)
    };
    let uart = 1u16 << Irq::Uart as u8;
    for bad in [
        [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0],
        [10, 0, 0, 0, uart as u8, (uart >> 8) as u8, 0, 0],
        [10, 0, 0, 0, 0, 0, 1 << Irq::Tim1 as u8, 0],
    ] {
        assert!(matches!(sys.load_state(&corrupt(bad)), Err(StateError::Invalid(_))));
    }
    let truncated = reseal(good[..good.len() - 6].to_vec());
    assert!(sys.load_state(&truncated).is_err());
    let v15 = with_tail(&good, 15, &[0]);
    sys.machine.bus.blit_mask.restore((5000, 1 << Irq::Tim1 as u8, 0));
    sys.load_state(&v15).unwrap();
    assert_eq!(sys.machine.bus.blit_mask.window(), (0, 0, 0));
}
