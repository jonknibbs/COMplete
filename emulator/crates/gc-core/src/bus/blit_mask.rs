//! Interrupt requests lost while a blit runs with lines masked (off unless the
//! host or a patch's enhancement turns it on, see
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

/// How long a blit keeps its masked timer lines down, in machine cycles per
/// 1000 pixels (0.3 cycles per pixel, about one VRAM byte of four pixels per
/// cycle). Fitted to Fighters MegaMix's round timer: about 59 frames per tick
/// over the first ten ticks of a fight, against about 57 over the hardware
/// recording's first ticks (about 55 overall, 46-62); 200 gives 52 and 500
/// over 100. Shorter than [`crate::system::DMA_CYCLES_PER_KILOPIXEL`], which
/// no game constrains well.
pub const BLIT_MASK_CYCLES_PER_KILOPIXEL: u32 = 300;

/// The periodic lines a blit's window gates.
const GATED: [Irq; 3] = [Irq::Tim0, Irq::Tim1, Irq::Ck];
const GATED_BITS: u16 = 1 << Irq::Tim0 as u8 | 1 << Irq::Tim1 as u8 | 1 << Irq::Ck as u8;

/// An open window as saved in a state: cycles left, masked lines, lines that
/// have passed their request.
pub(crate) type Window = (u32, u16, u16);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BlitMask {
    /// The host setting ([`crate::System::set_blit_irq_loss`]).
    host: bool,
    /// An active enhancement asks for it.
    requested: bool,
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
        if !self.active() {
            return;
        }
        let length = pixels.saturating_mul(BLIT_MASK_CYCLES_PER_KILOPIXEL) / 1000;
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

    /// Whether the model runs: the host setting or an enhancement's request.
    pub(crate) fn active(&self) -> bool {
        self.host || self.requested
    }

    pub(crate) fn host(&self) -> bool {
        self.host
    }

    pub(crate) fn set_host(&mut self, on: bool) {
        self.host = on;
        self.close_if_inactive();
    }

    pub(crate) fn set_requested(&mut self, on: bool) {
        self.requested = on;
        self.close_if_inactive();
    }

    fn close_if_inactive(&mut self) {
        if !self.active() {
            self.clear();
        }
    }

    /// The open window, for a save state.
    pub(crate) fn window(&self) -> Window {
        (self.remaining, self.lines, self.passed)
    }

    /// Checks a window read from a save state.
    pub(crate) fn check_window((remaining, lines, passed): Window) -> Result<(), String> {
        if remaining > super::MAX_DMA_BUSY {
            return Err(format!("blit window {remaining} exceeds the longest transfer"));
        }
        if (lines | passed) & !GATED_BITS != 0 || passed & !lines != 0 {
            return Err(format!("blit window lines {lines:04X}/{passed:04X} are not timer lines"));
        }
        Ok(())
    }

    /// Restores a saved window (already checked); none when the model is off.
    pub(crate) fn restore(&mut self, (remaining, lines, passed): Window) {
        (self.remaining, self.lines, self.passed) = (remaining, lines, passed);
        self.close_if_inactive();
        if self.remaining == 0 {
            self.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pixels that open a 1000-cycle window.
    const PX: u32 = 1000 * 1000 / BLIT_MASK_CYCLES_PER_KILOPIXEL + 1;

    fn on() -> BlitMask {
        let mut mask = BlitMask::default();
        mask.set_host(true);
        mask
    }

    fn kernel_blit_mask() -> BlitMask {
        let mut mask = on();
        // The kernel routine: DMA only, interrupts disabled.
        mask.open(PX, 0x80, 0x00, 0x00);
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
        let mut mask = on();
        mask.open(PX, 0xFF, 0xFF, 0x01);
        assert!(mask.admit(Irq::Tim1) && mask.admit(Irq::Tim1));
        let mut off = BlitMask::default();
        off.open(PX, 0x80, 0x00, 0x00);
        assert!(off.admit(Irq::Tim1) && off.admit(Irq::Tim1));
    }

    #[test]
    fn back_to_back_blits_each_pass_one_request() {
        let mut mask = kernel_blit_mask();
        assert!(mask.admit(Irq::Tim1));
        mask.elapse(600);
        mask.open(PX, 0x80, 0x00, 0x00);
        mask.elapse(600);
        assert!(mask.admit(Irq::Tim1), "the second blit's request");
        assert!(!mask.admit(Irq::Tim1), "the window runs on to 2000 cycles");
        mask.elapse(799);
        assert!(!mask.admit(Irq::Tim1));
        mask.clear();
        assert!(mask.admit(Irq::Tim1) && mask.admit(Irq::Tim1));
    }

    #[test]
    fn a_request_or_the_host_turns_it_on_and_turning_off_closes_the_window() {
        let mut mask = BlitMask::default();
        mask.set_requested(true);
        mask.open(PX, 0x80, 0x00, 0x00);
        assert!(mask.admit(Irq::Tim1) && !mask.admit(Irq::Tim1));
        mask.set_host(true);
        mask.set_requested(false);
        assert!(!mask.admit(Irq::Tim1), "the host keeps it on");
        mask.set_host(false);
        assert_eq!(mask.window(), (0, 0, 0));
        assert!(mask.admit(Irq::Tim1) && mask.admit(Irq::Tim1));
    }

    #[test]
    fn saved_windows_round_trip_and_bad_ones_are_rejected() {
        let mask = kernel_blit_mask();
        let mut mask2 = kernel_blit_mask();
        mask2.admit(Irq::Tim1);
        let saved = mask2.window();
        assert!(BlitMask::check_window(saved).is_ok());
        let mut restored = on();
        restored.restore(saved);
        assert_eq!(restored, mask2);
        assert_ne!(restored, mask);
        let mut off = BlitMask::default();
        off.restore(saved);
        assert_eq!(off.window(), (0, 0, 0), "no window while the model is off");
        assert!(BlitMask::check_window((u32::MAX, 0, 0)).is_err());
        assert!(BlitMask::check_window((10, 1 << Irq::Uart as u8, 0)).is_err());
        assert!(BlitMask::check_window((10, 0, 1 << Irq::Tim1 as u8)).is_err());
    }
}
