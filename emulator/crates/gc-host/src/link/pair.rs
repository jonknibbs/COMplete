//! Two consoles run side by side in one process, joined by something that
//! exchanges their link traffic every `slice` CPU cycles: a [`Cable`]
//! for local play, or network ends for testing (`gc-cli link`).
//!
//! Link time counts from the moment the cable is plugged in: each console's
//! cycle count then is its base, so B can be out of phase with A. A linked
//! frame runs both consoles to A's next vblank, exchanging at each multiple
//! of the slice on the way.
//!
//! [`Cable`]: super::cable::Cable

use gc_core::System;
use gc_core::system::{StopReason, vblank_cycle};
use gc_core::uart::Uart;

/// The link time of two consoles: where each one's was plugged in and when
/// the next exchange is due.
#[derive(Debug, Clone)]
pub struct PairClock {
    base: [u64; 2],
    slice: u64,
    next: u64,
}

/// Why a linked frame stopped early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairStop<E> {
    /// Console `side` stopped (a breakpoint or a CPU fault).
    Console { side: usize, reason: StopReason },
    /// The exchange failed.
    Exchange(E),
}

impl PairClock {
    /// Plugs the cable in now, at both consoles' current cycle counts. The
    /// caller makes the first exchange, at time 0, before either runs.
    pub fn plug_in(systems: [&System; 2], slice: u64) -> Self {
        let slice = slice.max(1);
        PairClock {
            base: systems.map(System::cycles),
            slice,
            next: slice,
        }
    }

    /// Cycles `system` (side `side`) has run since the cable was plugged in.
    pub fn elapsed(&self, side: usize, system: &System) -> u64 {
        system.cycles().saturating_sub(self.base[side])
    }

    /// CPU cycles between exchanges.
    pub fn slice(&self) -> u64 {
        self.slice
    }

    /// Runs both consoles to A's next vblank, calling `exchange` at each
    /// multiple of the slice on the way with the link time and both UARTs.
    /// The next exchange is counted, not worked out from where A stopped,
    /// so an exchange that A's last instruction carried it past still
    /// happens. A console that stops early ends the frame, which the next
    /// call carries on with.
    pub fn run_frame<E>(
        &mut self,
        systems: [&mut System; 2],
        mut exchange: impl FnMut(u64, [&mut Uart; 2]) -> Result<(), E>,
    ) -> Result<(), PairStop<E>> {
        let [a, b] = systems;
        let end = vblank_cycle(a.frame() + 1) - self.base[0];
        while self.elapsed(0, a) < end {
            let target = self.next.min(end);
            for (side, system) in [&mut *a, &mut *b].into_iter().enumerate() {
                let reason = system.run_until(self.base[side] + target);
                if reason != StopReason::Done {
                    return Err(PairStop::Console { side, reason });
                }
            }
            if target == self.next {
                exchange(target, [a.link_mut(), b.link_mut()]).map_err(PairStop::Exchange)?;
                self.next += self.slice;
            }
        }
        Ok(())
    }

    /// The machines' cycle counts jumped (a reset or state load): link time
    /// carries on from where it was, so the far end does not emulate the gap.
    pub fn rebase(&mut self, systems: [&System; 2], now: u64) {
        for (side, system) in systems.into_iter().enumerate() {
            self.base[side] = system.cycles().saturating_sub(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::cable::Cable;
    use gc_core::{Bios, System};

    fn system() -> System {
        let internal = vec![0; gc_core::bios::INTERNAL_SIZE];
        let kernel = vec![0; gc_core::bios::KERNEL_SIZE];
        System::new(Bios::from_bytes(&internal, &kernel).unwrap())
    }

    #[test]
    fn linked_frames_end_at_a_s_vblank_with_b_out_of_phase() {
        let (mut a, mut b) = (system(), system());
        b.run_until(37_000);
        let mut clock = PairClock::plug_in([&a, &b], 512);
        let mut cable = Cable::new(100);
        cable.exchange(0, [a.link_mut(), b.link_mut()]);
        for frame in 1..=3 {
            if frame == 2 {
                a.link_mut().test_send(0x42);
            }
            let end = vblank_cycle(a.frame() + 1) - clock.base[0];
            clock
                .run_frame([&mut a, &mut b], |now, uarts| {
                    cable.exchange(now, uarts);
                    Ok::<(), ()>(())
                })
                .unwrap();
            assert_eq!(a.frame(), frame);
            // Each console may overshoot by at most one instruction.
            for (side, system) in [&a, &b].into_iter().enumerate() {
                let elapsed = clock.elapsed(side, system);
                assert!(elapsed >= end && elapsed < end + 64, "{elapsed}");
            }
        }
        assert_eq!(cable.bytes_sent(0), 1);
        assert_eq!(cable.dropped(0), 1, "B's receiver is off");
    }

    #[test]
    fn rebasing_keeps_link_time() {
        let (mut a, mut b) = (system(), system());
        let mut clock = PairClock::plug_in([&a, &b], 512);
        a.run_until(10_000);
        b.run_until(10_000);
        a.run_until(50_000);
        clock.rebase([&a, &b], 10_000);
        assert_eq!(clock.elapsed(0, &a), 10_000);
        assert_eq!(clock.elapsed(1, &b), 10_000);
    }
}
