//! The timing models a host can switch: DMA transfer time, interrupt
//! requests lost during masked blits, and interrupt request latching.

use super::{DMA_CYCLES_PER_KILOPIXEL, OVERCLOCK_STOCK, System};

impl System {
    /// Whether DMA transfers take time (see [`Self::set_dma_timing`]).
    pub fn dma_timing(&self) -> bool {
        self.dma_timing
    }

    /// Gives each DMA transfer an estimated hardware cost
    /// ([`DMA_CYCLES_PER_KILOPIXEL`]) instead of making it free as in MAME.
    /// The transfer still completes and raises its interrupt at once, so the
    /// halted CPU wakes without delay; the cost is then paid as bus
    /// contention, slowing the CPU to half speed until it has been absorbed
    /// (a halted CPU absorbs it without slowing). Keeping the wait out of the
    /// interrupt-masked blit routine means latched timer requests are taken
    /// promptly, as games such as Batman and Robin require. The overclock
    /// shortens the cost in proportion. Disabling it drops any outstanding
    /// cost. The setting survives resets and save-state loads.
    pub fn set_dma_timing(&mut self, enabled: bool) {
        self.dma_timing = enabled;
        self.update_dma_cost();
        if !enabled {
            self.machine.bus.dma_busy = 0;
        }
    }

    pub(super) fn update_dma_cost(&mut self) {
        self.machine.bus.dma_cycles_per_kilopixel = if self.dma_timing {
            DMA_CYCLES_PER_KILOPIXEL * OVERCLOCK_STOCK / self.overclock
        } else {
            0
        };
    }

    /// Whether blits drop masked interrupt requests: the host setting or an
    /// active enhancement asks for it (see [`Self::set_blit_irq_loss`]).
    pub fn blit_irq_loss(&self) -> bool {
        self.machine.bus.blit_mask.active()
    }

    /// The host setting for [`Self::blit_irq_loss`].
    pub fn blit_irq_loss_setting(&self) -> bool {
        self.machine.bus.blit_mask.host()
    }

    /// Off by default; a patch's enhancement can also ask for it (Fighters
    /// MegaMix's round-timer patch does). Each blit started with interrupt lines
    /// masked (as the kernel blit routine masks all but DMA) opens a window
    /// as long as the transfer's estimated hardware time
    /// ([`crate::system::BLIT_MASK_CYCLES_PER_KILOPIXEL`], not shortened by the overclock), in
    /// which each masked timer line passes one request and drops the rest, as its
    /// one-request latch does on hardware. Nothing is delayed. Fighters
    /// MegaMix's round timer, paced by a 24 kHz Timer1, runs about 13% fast
    /// without it. Independent of [`Self::set_dma_timing`]; survives resets
    /// and state loads, and save states keep an open window. Turning it off
    /// closes the window.
    pub fn set_blit_irq_loss(&mut self, enabled: bool) {
        self.machine.bus.blit_mask.set_host(enabled);
    }

    /// Whether interrupt requests latch as on hardware (see [`Self::set_irq_latch`]).
    pub fn irq_latch(&self) -> bool {
        self.machine.cpu.irq_latch
    }

    /// Latches maskable interrupt requests in IR0/IR1 until the CPU can
    /// accept them, as the SM8521 does, instead of dropping requests that
    /// arrive while interrupts are masked (MAME).
    pub fn set_irq_latch(&mut self, enabled: bool) {
        self.machine.cpu.irq_latch = enabled;
        self.machine.bus.irq_latch = enabled;
    }
}
