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
//! - Timer 0 is the baud clock: one bit lasts `TM0D x prescaler x 64`
//!   peripheral cycles, and nothing shifts while the timer is stopped.
//! - A finished transmit or receive raises the UART interrupt (IR0 bit 3).
//!
//! The far end of the cable is the host: it queues bytes with
//! [`Uart::send_to_console`] and collects what the console sent from
//! [`Uart::sent`]. The host's bytes arrive back to back at the console's baud
//! rate; parity and framing are always correct.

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
const URTC_TWO_STOP: u8 = 0x01;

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

    /// Takes the bytes the console has transmitted since the last call.
    pub fn take_sent(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.outgoing)
    }

    /// Bytes the console has transmitted and the host has not yet taken.
    pub fn sent(&self) -> &[u8] {
        &self.outgoing
    }

    /// Clears in-flight transfers and both queues (power-on).
    pub fn reset(&mut self) {
        *self = Uart::default();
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
        let busy = ram[regs::URTS as usize] & URTS_TX_EMPTY == 0;
        let enabled = ram[regs::URTC as usize] & URTC_TX_ENABLE != 0;
        self.tx = (busy && enabled).then(|| (ram[regs::URTT as usize], u64::MAX));
    }

    /// CPU cycles one frame (start, 8 data, parity, stop bits) takes at the
    /// baud rate timer 0 sets, or `None` while timer 0 is stopped.
    fn frame_cycles(ram: &[u8], tm0_reload: u8) -> Option<u64> {
        let tm0c = ram[regs::TM0C as usize];
        if tm0c & 0x80 == 0 {
            return None;
        }
        let urtc = ram[regs::URTC as usize];
        let bits = 10 + u64::from(urtc & URTC_NO_PARITY == 0) + u64::from(urtc & URTC_TWO_STOP);
        let steps = u64::from(tm0_reload.max(1));
        let peripheral = steps * u64::from(TIMER_LIMIT[(tm0c & 7) as usize]) * 64;
        Some((bits * peripheral * CPU_HZ / PERIPHERAL_HZ).max(1))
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
                if data & URTC_RX_ENABLE == 0 {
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
