//! Interrupt requests lost while a blit runs with lines masked (opt-in, see
//! [`crate::System::set_blit_irq_loss`]).
//!
//! The kernel's blit routine (`34AE`) masks every interrupt except DMA, starts
//! the transfer and halts until it ends. On hardware the transfer takes time,
//! and a masked line latches only one request in `IR0`/`IR1`, so a fast timer
//! (Fighters MegaMix streams samples from Timer1 at 24 kHz) loses every
//! request but one during a large blit. Transfers here finish at once, so
//! this models the loss instead: a blit started with lines masked opens a
//! window as long as the transfer, and in it each masked timer line passes its
//! first request and drops the rest. The first request is not delayed to the
//! end of the window: delaying Timer1 moved Batman and Robin's non-re-entrant
//! Timer1 handler out of phase and froze the game (technical reference §6.2).
//!
//! Only the periodic timer lines are gated. A one-off event (UART transmit
//! empty or receive complete) stays latched on hardware and is taken after the
//! blit, so dropping it would lose the event, not just rate. A line blocked
//! by the `PS0` priority level rather than `IE0`/`IE1` or the I flag opens no
//! window; no cartridge is known to blit that way.

use crate::cpu::Irq;
use crate::regs;

/// The periodic lines a blit's window gates.
const GATED: [Irq; 3] = [Irq::Tim0, Irq::Tim1, Irq::Ck];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BlitMask {
    /// Window length in machine cycles per 1000 pixels; 0 turns the model off.
    pub(crate) cycles_per_kilopixel: u32,
    /// Machine cycles left in the open window; 0 when none is open.
    remaining: u32,
    /// Lines that were masked when the window opened (bit n = [`Irq`] n).
    lines: u16,
    /// Masked lines that have passed their one request in this window.
    passed: u16,
}

impl BlitMask {
    /// Opens a window for a blit of `pixels`, or extends the open one (blits
    /// run back to back on hardware), gating the timer lines that `ie0`,
    /// `ie1` and the I flag in `ps1` leave disabled.
    pub(crate) fn open(&mut self, pixels: u32, ie0: u8, ie1: u8, ps1: u8) {
        let length = pixels.saturating_mul(self.cycles_per_kilopixel) / 1000;
        let all_masked = ps1 & 0x01 == 0;
        let lines = GATED
            .iter()
            .filter(|line| {
                // IE0/IE1 use the same bits as the IR0/IR1 requests.
                line.request_bit().is_some_and(|(ir, bit)| {
                    let enabled = if ir == regs::IR0 { ie0 } else { ie1 };
                    all_masked || enabled & bit == 0
                })
            })
            .fold(0u16, |acc, &line| acc | 1 << line as u8);
        if length == 0 || lines == 0 {
            return;
        }
        // On hardware each blit is its own masked window, and the request a
        // line latched is taken between them, so every blit passes one more.
        self.passed = 0;
        self.lines |= lines;
        self.remaining = self.remaining.saturating_add(length).min(super::MAX_DMA_BUSY);
    }

    /// Whether a request on `line` reaches the CPU: false for a masked line's
    /// second and later requests in the open window.
    pub(crate) fn admit(&mut self, line: Irq) -> bool {
        let bit = 1u16 << line as u8;
        if self.remaining == 0 || self.lines & bit == 0 {
            return true;
        }
        let first = self.passed & bit == 0;
        self.passed |= bit;
        first
    }

    /// Lets `cycles` machine cycles of the window pass.
    pub(crate) fn elapse(&mut self, cycles: u32) {
        self.remaining = self.remaining.saturating_sub(cycles);
        if self.remaining == 0 {
            self.lines = 0;
            self.passed = 0;
        }
    }

    /// Closes any open window.
    pub(crate) fn clear(&mut self) {
        self.elapse(u32::MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kernel_blit_mask() -> BlitMask {
        let mut mask = BlitMask {
            cycles_per_kilopixel: 1000,
            ..BlitMask::default()
        };
        // The kernel routine: DMA only, interrupts disabled.
        mask.open(1000, 0x80, 0x00, 0x00);
        mask
    }

    #[test]
    fn a_masked_line_passes_one_request_per_window() {
        let mut mask = kernel_blit_mask();
        assert!(mask.admit(Irq::Tim1));
        assert!(!mask.admit(Irq::Tim1));
        assert!(mask.admit(Irq::Tim0), "each line keeps its own request");
        assert!(mask.admit(Irq::Dma), "DMA is never masked by its own blit");
        assert!(mask.admit(Irq::Uart) && mask.admit(Irq::Uart), "one-off events are kept");
        mask.elapse(1000);
        assert!(mask.admit(Irq::Tim1));
        assert!(mask.admit(Irq::Tim1), "no window, nothing dropped");
    }

    #[test]
    fn enabled_lines_and_the_off_setting_drop_nothing() {
        let mut mask = BlitMask {
            cycles_per_kilopixel: 1000,
            ..BlitMask::default()
        };
        mask.open(1000, 0xFF, 0xFF, 0x01);
        assert!(mask.admit(Irq::Tim1) && mask.admit(Irq::Tim1));
        let mut off = BlitMask::default();
        off.open(1000, 0x80, 0x00, 0x00);
        assert!(off.admit(Irq::Tim1) && off.admit(Irq::Tim1));
    }

    #[test]
    fn back_to_back_blits_each_pass_one_request() {
        let mut mask = kernel_blit_mask();
        assert!(mask.admit(Irq::Tim1));
        mask.elapse(600);
        mask.open(1000, 0x80, 0x00, 0x00);
        mask.elapse(600);
        assert!(mask.admit(Irq::Tim1), "the second blit's request");
        assert!(!mask.admit(Irq::Tim1), "the window runs on to 2000 cycles");
        mask.elapse(799);
        assert!(!mask.admit(Irq::Tim1));
        mask.clear();
        assert!(mask.admit(Irq::Tim1) && mask.admit(Irq::Tim1));
    }
}
