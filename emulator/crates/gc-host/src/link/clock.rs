//! Linked consoles run side by side in one process, joined by something that
//! exchanges their link traffic every `slice` CPU cycles: a [`Cable`] for
//! local play (two consoles, or a ring of more), or network ends for testing
//! (`gc-cli link`).
//!
//! Link time counts from the moment the cable is plugged in: each console's
//! cycle count then is its base, so the consoles can be out of phase with
//! each other. A linked frame runs every console to the first console's next
//! vblank, exchanging at each multiple of the slice on the way.
//!
//! [`Cable`]: super::cable::Cable

use gc_core::System;
use gc_core::system::{StopReason, vblank_cycle};
use gc_core::uart::Uart;

/// CPU cycles each console runs ahead of the one before it before the cable
/// is plugged in: about 0.4 frame, so a ring of four sits at phases 0, 0.4,
/// 0.8 and 0.2 frame. Two real consoles never share a frame phase. Started
/// from identical states with none, both send their probes at the same
/// moment when both players search on the same frame, and both can claim
/// the same role (MKT then never leaves fighter select). Offsets of 9,000
/// cycles and up avoid that; 1,000 does not.
pub const PHASE: u64 = 37_000;

/// The link time of linked consoles: where each one's was plugged in and
/// when the next exchange is due.
#[derive(Debug, Clone)]
pub struct LinkClock {
    base: Vec<u64>,
    slice: u64,
    next: u64,
}

/// Why a linked frame stopped early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkStop<E> {
    /// Console `side` stopped (a breakpoint or a CPU fault).
    Console { side: usize, reason: StopReason },
    /// The exchange failed.
    Exchange(E),
}

impl LinkClock {
    /// Plugs the cable in now, at every console's current cycle count. The
    /// caller makes the first exchange, at time 0, before any runs.
    pub fn plug_in(systems: &[&System], slice: u64) -> Self {
        let slice = slice.max(1);
        LinkClock {
            base: systems.iter().map(|s| s.cycles()).collect(),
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

    /// Runs every console to the first one's next vblank, calling `exchange`
    /// at each multiple of the slice on the way with the link time and the
    /// consoles' UARTs, in order. `systems` are the consoles the clock was
    /// plugged into, in the same order. The next exchange is counted, not
    /// worked out from where the first console stopped, so an exchange that
    /// its last instruction carried it past still happens. A console that
    /// stops early ends the frame, which the next call carries on with.
    pub fn run_frame<E>(
        &mut self,
        systems: &mut [&mut System],
        mut exchange: impl FnMut(u64, &mut [&mut Uart]) -> Result<(), E>,
    ) -> Result<(), LinkStop<E>> {
        assert_eq!(systems.len(), self.base.len(), "the consoles plugged in");
        let end = vblank_cycle(systems[0].frame() + 1) - self.base[0];
        while self.elapsed(0, systems[0]) < end {
            let target = self.next.min(end);
            for (side, system) in systems.iter_mut().enumerate() {
                let reason = system.run_until(self.base[side] + target);
                if reason != StopReason::Done {
                    return Err(LinkStop::Console { side, reason });
                }
            }
            if target == self.next {
                let mut uarts: Vec<&mut Uart> = systems.iter_mut().map(|s| s.link_mut()).collect();
                exchange(target, &mut uarts).map_err(LinkStop::Exchange)?;
                self.next += self.slice;
            }
        }
        Ok(())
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

    /// Runs `systems` linked for three frames, the first sending a byte in
    /// the second, and checks each frame ends at the first one's vblank.
    fn three_linked_frames(systems: &mut [System]) -> Cable {
        for (side, system) in systems.iter_mut().enumerate() {
            system.run_until(side as u64 * PHASE);
        }
        let mut clock = LinkClock::plug_in(&systems.iter().collect::<Vec<_>>(), 512);
        let mut cable = Cable::new(100);
        let mut linked: Vec<&mut System> = systems.iter_mut().collect();
        let mut uarts: Vec<&mut Uart> = linked.iter_mut().map(|s| s.link_mut()).collect();
        cable.exchange(0, &mut uarts);
        for frame in 1..=3 {
            if frame == 2 {
                linked[0].link_mut().test_send(0x42);
            }
            let end = vblank_cycle(linked[0].frame() + 1) - clock.base[0];
            clock
                .run_frame(&mut linked, |now, uarts| {
                    cable.exchange(now, uarts);
                    Ok::<(), ()>(())
                })
                .unwrap();
            assert_eq!(linked[0].frame(), frame);
            // Each console may overshoot by at most one instruction.
            for (side, system) in linked.iter().enumerate() {
                let elapsed = clock.elapsed(side, system);
                assert!(elapsed >= end && elapsed < end + 64, "{elapsed}");
            }
        }
        cable
    }

    #[test]
    fn linked_frames_end_at_a_s_vblank_with_b_out_of_phase() {
        let cable = three_linked_frames(&mut [system(), system()]);
        assert_eq!(cable.bytes_sent(0), 1);
        assert_eq!(cable.dropped(0), 1, "B's receiver is off");
    }

    #[test]
    fn a_ring_of_four_runs_in_four_phases() {
        let cable = three_linked_frames(&mut [system(), system(), system(), system()]);
        assert_eq!(cable.bytes_sent(0), 1);
        assert_eq!(cable.dropped(0), 1, "B's receiver is off");
    }
}
