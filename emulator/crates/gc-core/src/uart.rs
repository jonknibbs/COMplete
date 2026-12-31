//! SM8521 UART behind the link port (URTT/URTR/URTS/URTC, 0x2B-0x2E).
//!
//! Neither MAME nor the original emulator models it; the register behaviour
//! follows the MiSTer/Pocket FPGA core (`sm8521.v`):
//!
//! - URTC: bit 4 transmit enable, bit 3 receive enable, bit 2 no parity,
//!   bit 1 odd parity, bit 0 two stop bits.
//! - URTS: bit 0 receive buffer full (cleared by reading URTR), bit 1
//!   transmitter empty, bits 2-4 parity/framing/overrun errors (cleared by
//!   reading URTS), bit 5 receiving, bits 6-7 plain storage.
//! - Timer 0 is the baud clock: one bit lasts `TM0D x prescaler x 32`
//!   peripheral cycles, and nothing shifts while the timer is stopped. The
//!   FPGA core uses x 64 (the same /32, doubled for timer 0's output pin
//!   toggling on each compare); see `BIT_PER_COMPARE` for why this is half.
//! - A finished transmit or receive raises the UART interrupt (IR0 bit 3).
//!
//! The far end of the cable is the host: it queues bytes with
//! [`Uart::send_to_console`] and collects what the console sent from
//! [`Uart::sent`]. The host's bytes arrive back to back at the console's baud
//! rate; parity and framing are always correct.
//!
//! The cable also carries two handshake lines (the Pocket core's
//! `pocket_link.sv`): the console drives P3.0 (DTR) and P3.1 (RTS), and reads
//! the far end's DTR on P3.2 (CTS) and its RTS on P3.3 (DSR). With no cable
//! both inputs read high. The console's own levels are [`Uart::handshake`];
//! the host sets the far end's with [`Uart::set_far_handshake`].

use std::collections::VecDeque;

use crate::bus::{PERIPHERAL_HZ, TIMER_LIMIT};
use crate::regs;
use crate::system::CPU_HZ;

pub const URTS_RX_FULL: u8 = 0x01;
pub const URTS_TX_EMPTY: u8 = 0x02;
pub const URTS_ERRORS: u8 = 0x1C;
pub const URTS_OVERRUN: u8 = 0x10;
pub const URTS_RX_BUSY: u8 = 0x20;
pub const URTC_TX_ENABLE: u8 = 0x10;
pub const URTC_RX_ENABLE: u8 = 0x08;
const URTC_NO_PARITY: u8 = 0x04;
const URTC_ODD_PARITY: u8 = 0x02;
const URTC_TWO_STOP: u8 = 0x01;

/// Timer 0 compare periods in one UART bit, as a multiple of the timer's
/// step count. Assumed, not checked on hardware: the UART divides timer 0's
/// compare signal by 32. The FPGA core divides the toggled output pin
/// instead, which doubles the bit (x 64). Jeopardy!'s timing rules that out:
/// its receive loop drops a four-byte packet unless the three bytes after the
/// first arrive within 40 polls (about 18,700 CPU cycles). At its rate (BIOS
/// table entry `0F`) they take about 15,500 cycles at x 32 and about 31,000
/// at x 64, so at x 64 its two-player sign-in could never finish; the loop
/// allows at most about x 38. At x 32 the BIOS table's four plain rates are
/// about 9600, 4800, 2400 and 1200 baud. See `docs/link-play-research.md` 4.4.
const BIT_PER_COMPARE: u64 = 32;

/// Levels of one side's two handshake outputs (`true` is high).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handshake {
    /// P3.0; the other side reads it on P3.2 (CTS).
    pub dtr: bool,
    /// P3.1; the other side reads it on P3.3 (DSR).
    pub rts: bool,
}

impl Default for Handshake {
    /// Both lines high: an undriven pin, or no cable.
    fn default() -> Self {
        Handshake {
            dtr: true,
            rts: true,
        }
    }
}

impl Handshake {
    /// The console's outputs for a P3 latch and P3C direction byte. P3C bit 1
    /// makes the P3.0/P3.1 pair outputs; as inputs the pins idle high.
    fn from_port(p3: u8, p3c: u8) -> Self {
        let output = p3c & 0x02 != 0;
        Handshake {
            dtr: !output || p3 & 0x01 != 0,
            rts: !output || p3 & 0x02 != 0,
        }
    }
}

/// Parity of a UART frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parity {
    None,
    Even,
    Odd,
}

/// How the console frames its bytes (8 data bits always): what a real UART
/// at the other end of the cable has to be set to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// Bits per second, rounded.
    pub baud: u32,
    pub parity: Parity,
    pub two_stop: bool,
}

/// Something the console put on the cable, as the wire log records it
/// ([`Uart::record_wire`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireEvent {
    /// A byte, logged when it starts to go out: the far UART then finishes
    /// receiving it when this one finishes sending it.
    Byte(u8),
    /// The console's DTR and RTS changed to these levels.
    Lines(Handshake),
    /// The console set its UART to this format (or changed it), logged
    /// before the next byte goes out. Nothing on the wire: a real UART at
    /// the far end needs it, an emulated one does not.
    Format(Format),
}

#[derive(Debug, Clone, Default)]
pub struct Uart {
    /// Byte being shifted out and the CPU cycles left until it is on the wire.
    tx: Option<(u8, u64)>,
    /// CPU cycles left for the byte now arriving (the front of `incoming`).
    rx_left: Option<u64>,
    /// Bytes the host has queued for the console.
    incoming: VecDeque<u8>,
    /// Bytes the console has transmitted, not yet collected by the host.
    outgoing: Vec<u8>,
    /// The console's DTR and RTS, from P3 and P3C.
    handshake: Handshake,
    /// The far end's DTR and RTS, which the console reads as CTS and DSR.
    far_handshake: Handshake,
    /// URTC bit 3, kept here so the far end can tell whether a byte it sends
    /// would be received at all.
    receiver_on: bool,
    /// Bytes and handshake changes in the order they happened, while a cable
    /// to another console asks for them.
    wire: Option<Vec<WireEvent>>,
    /// The format last put in the wire log.
    format: Option<Format>,
}

/// What a UART step asks of the bus.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UartEvent {
    pub interrupt: bool,
}

impl Uart {
    /// Queues bytes from the host to arrive at the console.
    pub fn send_to_console(&mut self, bytes: &[u8]) {
        self.incoming.extend(bytes);
    }

    /// Bytes the host has queued that the console has not yet received.
    pub fn pending_to_console(&self) -> usize {
        self.incoming.len()
    }

    /// Takes the bytes queued for the console that it has not received yet.
    #[cfg(any(test, feature = "test-support"))]
    pub fn take_incoming(&mut self) -> Vec<u8> {
        self.incoming.drain(..).collect()
    }

    /// Pretends the console has started sending `byte` (wire log only).
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_send(&mut self, byte: u8) {
        self.log_wire(WireEvent::Byte(byte));
    }

    /// Starts the wire log: from now on [`Self::take_wire`] returns every byte
    /// and handshake change in order. Used by a cable to another console,
    /// which needs short handshake pulses and their order with the bytes.
    pub fn record_wire(&mut self) {
        if self.wire.is_none() {
            // A new log starts with the format, at the next chance.
            self.format = None;
        }
        self.wire.get_or_insert_with(Vec::new);
    }

    /// The format the wire log last gave, which a new reader of the log
    /// needs if it discards what came before it.
    pub fn wire_format(&self) -> Option<Format> {
        self.wire.as_ref().and(self.format)
    }

    /// Stops the wire log and drops what it held: the link that read it ended.
    pub fn stop_wire(&mut self) {
        self.wire = None;
    }

    /// Takes the wire log since the last call (empty unless recording).
    pub fn take_wire(&mut self) -> Vec<WireEvent> {
        self.wire.as_mut().map(std::mem::take).unwrap_or_default()
    }

    fn log_wire(&mut self, event: WireEvent) {
        if let Some(wire) = &mut self.wire {
            wire.push(event);
        }
    }

    /// Whether the receiver is on (URTC bit 3). A byte that reaches a UART
    /// whose receiver is off is lost on a real cable.
    pub fn receiver_enabled(&self) -> bool {
        self.receiver_on
    }

    /// Takes the bytes the console has transmitted since the last call.
    pub fn take_sent(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.outgoing)
    }

    /// Whether nothing is being sent or waiting to arrive, so that
    /// [`Self::tick`] does nothing.
    pub(crate) fn idle(&self) -> bool {
        self.tx.is_none() && self.incoming.is_empty()
    }

    /// Bytes the console has transmitted and the host has not yet taken.
    pub fn sent(&self) -> &[u8] {
        &self.outgoing
    }

    /// The console's own handshake outputs (DTR on P3.0, RTS on P3.1).
    pub fn handshake(&self) -> Handshake {
        self.handshake
    }

    /// Sets the far end's DTR and RTS, which the console reads on P3.2 and
    /// P3.3. `Handshake::default()` (both high) is an unplugged cable.
    pub fn set_far_handshake(&mut self, far: Handshake) {
        self.far_handshake = far;
    }

    /// Clears in-flight transfers and both queues (power-on). The far end is
    /// another machine: its handshake lines stay as they are.
    pub fn reset(&mut self) {
        *self = Uart {
            far_handshake: self.far_handshake,
            wire: self.wire.as_ref().map(|_| Vec::new()),
            ..Uart::default()
        };
    }

    /// A CPU write to P3 or P3C: updates the console's handshake outputs.
    pub fn port3_written(&mut self, ram: &[u8]) {
        let lines = Handshake::from_port(ram[regs::P3 as usize], ram[regs::P3C as usize]);
        if lines != self.handshake {
            self.handshake = lines;
            self.log_wire(WireEvent::Lines(lines));
        }
    }

    /// What the CPU reads from P3, given the port latch. While P3C makes the
    /// P3.2/P3.3 pair inputs (bit 3 clear), they show the far end's DTR and
    /// RTS. Other bits read back the latch, as in MAME.
    pub fn read_p3(&self, ram: &[u8]) -> u8 {
        let latch = ram[regs::P3 as usize];
        if ram[regs::P3C as usize] & 0x08 != 0 {
            return latch;
        }
        let far = self.far_handshake;
        (latch & !0x0C) | (u8::from(far.dtr) << 2) | (u8::from(far.rts) << 3)
    }

    /// After a state load. In-flight transfers are not saved: a transmit the
    /// registers show as under way starts again from its first bit. The cable
    /// is treated as reconnected: bytes either side had queued are dropped.
    pub fn restore(&mut self, ram: &mut [u8]) {
        self.rx_left = None;
        // The byte that was arriving is gone with the queues.
        ram[regs::URTS as usize] &= !URTS_RX_BUSY;
        self.incoming.clear();
        self.outgoing.clear();
        self.take_wire();
        self.receiver_on = ram[regs::URTC as usize] & URTC_RX_ENABLE != 0;
        let busy = ram[regs::URTS as usize] & URTS_TX_EMPTY == 0;
        let enabled = ram[regs::URTC as usize] & URTC_TX_ENABLE != 0;
        self.tx = (busy && enabled).then(|| (ram[regs::URTT as usize], u64::MAX));
        self.port3_written(ram);
    }

    /// CPU cycles one frame (start, 8 data, parity, stop bits) takes at the
    /// baud rate timer 0 sets, or `None` while timer 0 is stopped.
    fn frame_cycles(ram: &[u8], tm0_reload: u8) -> Option<u64> {
        let per_bit = Self::bit_clocks(ram, tm0_reload)?;
        let urtc = ram[regs::URTC as usize];
        let bits = 10 + u64::from(urtc & URTC_NO_PARITY == 0) + u64::from(urtc & URTC_TWO_STOP);
        Some((bits * per_bit * CPU_HZ / PERIPHERAL_HZ).max(1))
    }

    /// Peripheral clocks per bit at the rate timer 0 sets, or `None` while
    /// timer 0 is stopped.
    fn bit_clocks(ram: &[u8], tm0_reload: u8) -> Option<u64> {
        let tm0c = ram[regs::TM0C as usize];
        if tm0c & 0x80 == 0 {
            return None;
        }
        let steps = u64::from(tm0_reload.max(1));
        Some(steps * u64::from(TIMER_LIMIT[(tm0c & 7) as usize]) * BIT_PER_COMPARE)
    }

    /// A CPU write to URTT, URTS or URTC. Returns the value to store.
    pub fn write(&mut self, ram: &mut [u8], tm0_reload: u8, addr: u16, data: u8) -> u8 {
        let urts = regs::URTS as usize;
        match addr {
            // A byte only becomes pending while the transmitter is enabled.
            // (The FPGA core also marks it pending while disabled; then the
            // CPU reset's URTT write would leave URTS at 0x40 instead of
            // MAME's 0x42, which changes the BIOS Solitaire deal.)
            regs::URTT if ram[regs::URTC as usize] & URTC_TX_ENABLE != 0 => {
                ram[urts] &= !URTS_TX_EMPTY;
                if self.tx.is_none() {
                    self.start_tx(ram, tm0_reload, data);
                }
                data
            }
            regs::URTS => (ram[urts] & 0x3F) | (data & 0xC0),
            regs::URTC => {
                ram[regs::URTC as usize] = data;
                if data & URTC_TX_ENABLE == 0 {
                    self.tx = None;
                    ram[urts] |= URTS_TX_EMPTY;
                } else if self.tx.is_none() && ram[urts] & URTS_TX_EMPTY == 0 {
                    let byte = ram[regs::URTT as usize];
                    self.start_tx(ram, tm0_reload, byte);
                }
                self.receiver_on = data & URTC_RX_ENABLE != 0;
                if data & (URTC_TX_ENABLE | URTC_RX_ENABLE) != 0 {
                    self.note_format(ram, tm0_reload);
                }
                if !self.receiver_on {
                    self.rx_left = None;
                    ram[urts] &= !URTS_RX_BUSY;
                }
                data
            }
            _ => data,
        }
    }

    fn start_tx(&mut self, ram: &[u8], tm0_reload: u8, byte: u8) {
        // With timer 0 stopped the frame time is unknown; the first tick
        // with it running clamps the countdown to one frame.
        let left = Self::frame_cycles(ram, tm0_reload).unwrap_or(u64::MAX);
        self.tx = Some((byte, left));
        self.note_format(ram, tm0_reload);
        self.log_wire(WireEvent::Byte(byte));
    }

    /// Logs the UART's format if it changed since it was last logged.
    fn note_format(&mut self, ram: &[u8], tm0_reload: u8) {
        if self.wire.is_none() {
            return;
        }
        let Some(format) = Self::format_of(ram, tm0_reload) else {
            return;
        };
        if self.format != Some(format) {
            self.format = Some(format);
            self.log_wire(WireEvent::Format(format));
        }
    }

    /// The format URTC and timer 0 set, or `None` while timer 0 is stopped.
    fn format_of(ram: &[u8], tm0_reload: u8) -> Option<Format> {
        let per_bit = Self::bit_clocks(ram, tm0_reload)?;
        let urtc = ram[regs::URTC as usize];
        Some(Format {
            // At least 1 baud: the slowest timer settings round to 0.
            baud: ((PERIPHERAL_HZ + per_bit / 2) / per_bit).max(1) as u32,
            parity: match (urtc & URTC_NO_PARITY != 0, urtc & URTC_ODD_PARITY != 0) {
                (true, _) => Parity::None,
                (false, false) => Parity::Even,
                (false, true) => Parity::Odd,
            },
            two_stop: urtc & URTC_TWO_STOP != 0,
        })
    }

    /// Side effects of a CPU read of a UART register.
    pub fn read(ram: &mut [u8], addr: u16) {
        match addr {
            regs::URTR => ram[regs::URTS as usize] &= !URTS_RX_FULL,
            regs::URTS => ram[regs::URTS as usize] &= !URTS_ERRORS,
            _ => {}
        }
    }

    /// Advances transfers by `cycles` CPU cycles.
    pub fn tick(&mut self, ram: &mut [u8], tm0_reload: u8, cycles: u32) -> UartEvent {
        let mut event = UartEvent::default();
        if self.tx.is_none() && self.incoming.is_empty() {
            return event;
        }
        let Some(frame) = Self::frame_cycles(ram, tm0_reload) else {
            return event;
        };
        let cycles = u64::from(cycles);
        let urts = regs::URTS as usize;

        if let Some((byte, left)) = &mut self.tx {
            *left = (*left).min(frame);
            if *left <= cycles {
                self.outgoing.push(*byte);
                self.tx = None;
                ram[urts] |= URTS_TX_EMPTY;
                event.interrupt = true;
            } else {
                *left -= cycles;
            }
        }

        if ram[regs::URTC as usize] & URTC_RX_ENABLE != 0 {
            if self.rx_left.is_none() && !self.incoming.is_empty() {
                self.rx_left = Some(frame);
                ram[urts] |= URTS_RX_BUSY;
            }
            if let Some(left) = &mut self.rx_left {
                if *left <= cycles {
                    self.rx_left = None;
                    ram[urts] &= !URTS_RX_BUSY;
                    let byte = self.incoming.pop_front().unwrap_or(0xFF);
                    if ram[urts] & URTS_RX_FULL != 0 {
                        ram[urts] |= URTS_OVERRUN;
                    } else {
                        ram[regs::URTR as usize] = byte;
                        ram[urts] |= URTS_RX_FULL;
                    }
                    event.interrupt = true;
                } else {
                    *left -= cycles;
                }
            }
        }
        event
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ram_8n1() -> Vec<u8> {
        let mut ram = vec![0u8; 0x400];
        ram[regs::TM0C as usize] = 0x80;
        ram[regs::URTS as usize] = URTS_TX_EMPTY;
        ram
    }

    #[test]
    fn transmits_a_byte_after_one_frame_and_interrupts() {
        let mut ram = ram_8n1();
        let mut uart = Uart::default();
        ram[regs::URTC as usize] = uart.write(&mut ram, 0x0F, regs::URTC, 0x1C);
        uart.write(&mut ram, 0x0F, regs::URTT, 0x5A);
        assert_eq!(ram[regs::URTS as usize] & URTS_TX_EMPTY, 0);
        let frame = Uart::frame_cycles(&ram, 0x0F).unwrap();
        assert!(!uart.tick(&mut ram, 0x0F, (frame - 1) as u32).interrupt);
        assert!(uart.tick(&mut ram, 0x0F, 1).interrupt);
        assert_eq!(uart.take_sent(), vec![0x5A]);
        assert_ne!(ram[regs::URTS as usize] & URTS_TX_EMPTY, 0);
    }

    #[test]
    fn the_wire_log_gives_the_format_before_the_bytes_it_frames() {
        let mut ram = ram_8n1();
        let mut uart = Uart::default();
        uart.record_wire();
        ram[regs::URTC as usize] = uart.write(&mut ram, 0x0F, regs::URTC, 0x1C);
        uart.write(&mut ram, 0x0F, regs::URTT, 0x5A);
        let n81 = Format {
            baud: 10417, // 5 MHz / (15 * 32)
            parity: Parity::None,
            two_stop: false,
        };
        assert_eq!(
            uart.take_wire(),
            vec![WireEvent::Format(n81), WireEvent::Byte(0x5A)]
        );
        // The same format again is not repeated; a change is.
        ram[regs::URTC as usize] = uart.write(&mut ram, 0x0F, regs::URTC, 0x1C);
        assert_eq!(uart.take_wire(), vec![]);
        ram[regs::URTC as usize] = uart.write(&mut ram, 0x0F, regs::URTC, 0x1B);
        let o82 = Format {
            parity: Parity::Odd,
            two_stop: true,
            ..n81
        };
        assert_eq!(uart.take_wire(), vec![WireEvent::Format(o82)]);
    }

    #[test]
    fn the_format_is_inside_what_the_link_protocol_carries() {
        // The fastest and slowest timer 0 settings.
        for (tm0c, reload, baud) in [(0x80, 1, 156_250), (0x87, 255, 1)] {
            let mut ram = ram_8n1();
            ram[regs::TM0C as usize] = tm0c;
            ram[regs::URTC as usize] = 0x1C;
            assert_eq!(Uart::format_of(&ram, reload).unwrap().baud, baud);
        }
    }

    #[test]
    fn receives_queued_bytes_and_reading_urtr_clears_full() {
        let mut ram = ram_8n1();
        let mut uart = Uart::default();
        ram[regs::URTC as usize] = uart.write(&mut ram, 0x0F, regs::URTC, 0x1C);
        uart.send_to_console(&[0x01, 0xFE]);
        let frame = Uart::frame_cycles(&ram, 0x0F).unwrap() as u32;
        assert!(uart.tick(&mut ram, 0x0F, frame).interrupt);
        assert_eq!(ram[regs::URTR as usize], 0x01);
        Uart::read(&mut ram, regs::URTR);
        assert_eq!(ram[regs::URTS as usize] & URTS_RX_FULL, 0);
        assert!(uart.tick(&mut ram, 0x0F, frame).interrupt);
        assert_eq!(ram[regs::URTR as usize], 0xFE);
        assert_eq!(uart.pending_to_console(), 0);
    }

    #[test]
    fn handshake_outputs_follow_p3_only_while_p3c_makes_them_outputs() {
        let mut ram = ram_8n1();
        let mut uart = Uart::default();
        ram[regs::P3 as usize] = 0x02; // DTR low, RTS high
        uart.port3_written(&ram);
        assert_eq!(uart.handshake(), Handshake::default(), "inputs idle high");
        ram[regs::P3C as usize] = 0xA2; // the BIOS setting: P3.0/P3.1 outputs
        uart.port3_written(&ram);
        assert_eq!(
            uart.handshake(),
            Handshake {
                dtr: false,
                rts: true
            }
        );
    }

    #[test]
    fn p3_reads_the_far_lines_while_p32_p33_are_inputs() {
        let mut ram = ram_8n1();
        let mut uart = Uart::default();
        ram[regs::P3 as usize] = 0x73;
        ram[regs::P3C as usize] = 0xA2;
        assert_eq!(uart.read_p3(&ram), 0x7F, "no cable: both high");
        uart.set_far_handshake(Handshake {
            dtr: false,
            rts: true,
        });
        assert_eq!(uart.read_p3(&ram), 0x7B, "far DTR is CTS on P3.2");
        uart.set_far_handshake(Handshake {
            dtr: true,
            rts: false,
        });
        assert_eq!(uart.read_p3(&ram), 0x77, "far RTS is DSR on P3.3");
        ram[regs::P3C as usize] = 0xAA; // P3.2/P3.3 as outputs: the latch
        assert_eq!(uart.read_p3(&ram), 0x73);
    }

    #[test]
    fn two_consoles_cross_their_lines_and_reset_keeps_the_far_end() {
        let (mut a, mut b) = (Uart::default(), Uart::default());
        let mut ram = ram_8n1();
        ram[regs::P3C as usize] = 0xA2;
        ram[regs::P3 as usize] = 0x01; // A: DTR high, RTS low
        a.port3_written(&ram);
        b.set_far_handshake(a.handshake());
        assert_eq!(b.read_p3(&ram) & 0x0C, 0x04);
        b.reset();
        assert_eq!(b.read_p3(&ram) & 0x0C, 0x04, "the cable is still in");
    }

    #[test]
    fn unread_byte_is_overrun_and_nothing_moves_with_timer0_stopped() {
        let mut ram = ram_8n1();
        let mut uart = Uart::default();
        ram[regs::URTC as usize] = uart.write(&mut ram, 0x0F, regs::URTC, 0x1C);
        uart.send_to_console(&[1, 2]);
        let frame = Uart::frame_cycles(&ram, 0x0F).unwrap() as u32;
        uart.tick(&mut ram, 0x0F, frame);
        uart.tick(&mut ram, 0x0F, frame);
        assert_eq!(ram[regs::URTR as usize], 1);
        assert_ne!(ram[regs::URTS as usize] & URTS_OVERRUN, 0);

        ram[regs::TM0C as usize] = 0;
        uart.send_to_console(&[3]);
        assert!(!uart.tick(&mut ram, 0x0F, 1_000_000).interrupt);
        assert_eq!(uart.pending_to_console(), 1);
    }
}
