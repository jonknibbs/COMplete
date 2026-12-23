//! A Compete.com cable between emulated consoles, with an adjustable delay,
//! for measuring how much latency each link game tolerates
//! (`docs/link-play-research.md`, step 2).
//!
//! With two consoles it is the original crossover cable. With more it is a
//! ring (research section 7): each console's TXD, DTR and RTS reach only the
//! next console's RXD, CTS and DSR, and the last console's reach the first.
//! A ring of two is exactly the crossover, so both are one model.
//!
//! The cable carries events, not line levels: each console's wire log
//! ([`Uart::record_wire`]) gives its bytes, as they start to go out, and its
//! DTR/RTS changes, in order. Each event reaches the next console `delay`
//! after the exchange that collected it. The caller runs the consoles in
//! short slices and calls [`Cable::exchange`] between them, so a zero delay is
//! as good as the slice length.
//!
//! Two details keep it close to a wire:
//! - After a handshake change is delivered, delivery stops until the next
//!   exchange, so the far console sees every level for at least one slice
//!   (a strobe shorter than a slice is stretched, not lost).
//! - A byte that arrives while the far receiver is off is dropped.

use std::collections::VecDeque;

use gc_core::uart::{Uart, WireEvent};

/// A wire event as it was sent: when, and by which side (console index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sent {
    pub time: u64,
    pub side: usize,
    pub event: WireEvent,
}

/// Events travelling from one console to the next.
#[derive(Debug, Default)]
struct Direction {
    /// Each event with the time it arrives.
    in_flight: VecDeque<(u64, WireEvent)>,
    /// Whether the sender's current lines have been put on the cable.
    plugged: bool,
    bytes: u64,
    last_byte: Option<u64>,
    /// Bytes that reached the far console while its receiver was off.
    dropped: u64,
}

/// A ring of consoles: each one's TXD to the next one's RXD, DTR to CTS and
/// RTS to DSR. With two consoles, the crossover cable.
#[derive(Debug, Default)]
pub struct Cable {
    delay: u64,
    /// One per console, from it to the next; sized when plugged in.
    directions: Vec<Direction>,
    log: Vec<Sent>,
}

impl Cable {
    /// A cable whose events take `delay` time units (whatever the caller's
    /// clock counts, such as CPU cycles) to reach the next console. The
    /// first exchange decides how many consoles it joins.
    pub fn new(delay: u64) -> Self {
        Cable {
            delay,
            ..Cable::default()
        }
    }

    /// At time `now`: takes what each console put on the cable since the
    /// last call and hands each console what has arrived for it from the
    /// console before it. The first call plugs the cable in: it starts every
    /// wire log and sends every console's current lines. Every later call
    /// must pass the same number of consoles, at least two.
    pub fn exchange(&mut self, now: u64, consoles: &mut [&mut Uart]) {
        let n = consoles.len();
        assert!(n >= 2, "a cable joins at least two consoles");
        if self.directions.is_empty() {
            self.directions.resize_with(n, Direction::default);
        }
        assert_eq!(
            n,
            self.directions.len(),
            "the cable was plugged into {} consoles",
            self.directions.len()
        );
        for (side, uart) in consoles.iter_mut().enumerate() {
            self.collect(now, side, uart);
        }
        for (side, uart) in consoles.iter_mut().enumerate() {
            Self::deliver(now, &mut self.directions[(side + n - 1) % n], uart);
        }
    }

    fn collect(&mut self, now: u64, side: usize, uart: &mut Uart) {
        let arrives = now.saturating_add(self.delay);
        let direction = &mut self.directions[side];
        let mut events = uart.take_wire();
        // The wire log carries the bytes: the host's copy is not needed.
        uart.take_sent();
        if !direction.plugged {
            direction.plugged = true;
            uart.record_wire();
            events.insert(0, WireEvent::Lines(uart.handshake()));
        }
        for event in events {
            if matches!(event, WireEvent::Byte(_)) {
                direction.bytes += 1;
                direction.last_byte = Some(now);
            }
            direction.in_flight.push_back((arrives, event));
            self.log.push(Sent {
                time: now,
                side,
                event,
            });
        }
    }

    fn deliver(now: u64, direction: &mut Direction, uart: &mut Uart) {
        while let Some(&(arrives, event)) = direction.in_flight.front() {
            if arrives > now {
                break;
            }
            direction.in_flight.pop_front();
            match super::deliver(uart, event) {
                super::Delivered::Byte | super::Delivered::Nothing => {}
                super::Delivered::Dropped => direction.dropped += 1,
                // Hold this level until the far console has run a slice.
                super::Delivered::Lines => break,
            }
        }
    }

    /// Bytes side `side` has sent so far (none before it is plugged in).
    pub fn bytes_sent(&self, side: usize) -> u64 {
        self.directions.get(side).map_or(0, |d| d.bytes)
    }

    /// When side `side` last sent a byte.
    pub fn last_byte(&self, side: usize) -> Option<u64> {
        self.directions.get(side).and_then(|d| d.last_byte)
    }

    /// Bytes from side `side` that arrived while the next receiver was off.
    pub fn dropped(&self, side: usize) -> u64 {
        self.directions.get(side).map_or(0, |d| d.dropped)
    }

    /// Takes the events sent since the last call, in the order sent.
    pub fn take_log(&mut self) -> Vec<Sent> {
        std::mem::take(&mut self.log)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::regs;
    use gc_core::uart::Handshake;

    /// Both lines at these levels.
    fn lines(dtr: bool, rts: bool) -> WireEvent {
        WireEvent::Lines(Handshake { dtr, rts })
    }

    /// RAM for a console with the BIOS port setup and P3 = `p3`, receiver on.
    fn ram(p3: u8) -> Vec<u8> {
        let mut ram = vec![0u8; 0x400];
        ram[regs::P3 as usize] = p3;
        ram[regs::P3C as usize] = 0xA2;
        ram[regs::TM0C as usize] = 0x80;
        ram
    }

    fn console(p3: u8) -> Uart {
        let mut uart = Uart::default();
        let mut ram = ram(p3);
        uart.port3_written(&ram);
        uart.write(&mut ram, 0x0F, regs::URTC, 0x1C);
        uart
    }

    #[test]
    fn events_arrive_after_the_delay_and_cross_over() {
        let mut cable = Cable::new(100);
        let (mut a, mut b) = (console(0x01), console(0x03)); // A: DTR high, RTS low
        cable.exchange(0, &mut [&mut a, &mut b]);
        a.test_send(0x55);
        cable.exchange(1, &mut [&mut a, &mut b]);
        cable.exchange(100, &mut [&mut a, &mut b]); // A's lines arrive; delivery pauses
        assert_eq!(
            b.read_p3(&ram(0x03)) & 0x0C,
            0x04,
            "A's DTR on B's CTS, RTS on DSR"
        );
        assert_eq!(b.pending_to_console(), 0);
        cable.exchange(101, &mut [&mut a, &mut b]);
        assert_eq!(b.take_incoming(), vec![0x55]);
        assert_eq!((cable.bytes_sent(0), cable.bytes_sent(1)), (1, 0));
        assert_eq!(cable.last_byte(0), Some(1));
    }

    #[test]
    fn a_pulse_inside_one_slice_reaches_the_far_side_in_order() {
        let mut cable = Cable::new(0);
        let (mut a, mut b) = (console(0x03), console(0x03));
        cable.exchange(0, &mut [&mut a, &mut b]);
        cable.exchange(1, &mut [&mut a, &mut b]);
        // In one slice A sends a byte, drops DTR and raises it again.
        a.test_send(0x5A);
        a.port3_written(&ram(0x02));
        a.port3_written(&ram(0x03));
        cable.exchange(2, &mut [&mut a, &mut b]);
        assert_eq!(b.take_incoming(), vec![0x5A], "the byte went out first");
        assert_eq!(
            b.read_p3(&ram(0x03)) & 0x04,
            0,
            "B sees the low level for a slice"
        );
        cable.exchange(3, &mut [&mut a, &mut b]);
        assert_eq!(b.read_p3(&ram(0x03)) & 0x04, 0x04, "then high again");
        let sent: Vec<_> = cable
            .take_log()
            .into_iter()
            .filter(|s| s.time == 2)
            .map(|s| s.event)
            .collect();
        assert_eq!(
            sent,
            vec![WireEvent::Byte(0x5A), lines(false, true), lines(true, true)]
        );
    }

    #[test]
    fn a_ring_carries_each_console_only_to_the_next() {
        let mut cable = Cable::new(0);
        // A drops DTR; B and C keep both lines high.
        let (mut a, mut b, mut c) = (console(0x02), console(0x03), console(0x03));
        cable.exchange(0, &mut [&mut a, &mut b, &mut c]);
        cable.exchange(1, &mut [&mut a, &mut b, &mut c]);
        a.test_send(0xA0);
        b.test_send(0xB0);
        c.test_send(0xC0);
        cable.exchange(2, &mut [&mut a, &mut b, &mut c]);
        assert_eq!(a.take_incoming(), vec![0xC0], "the last wraps to the first");
        assert_eq!(b.take_incoming(), vec![0xA0]);
        assert_eq!(c.take_incoming(), vec![0xB0]);
        assert_eq!(b.read_p3(&ram(0x03)) & 0x0C, 0x08, "A's DTR on B's CTS");
        assert_eq!(c.read_p3(&ram(0x03)) & 0x0C, 0x0C, "but not on C's");
        assert_eq!(a.read_p3(&ram(0x03)) & 0x0C, 0x0C);
    }

    #[test]
    fn an_unplugged_cable_has_sent_nothing() {
        let cable = Cable::new(0);
        assert_eq!((cable.bytes_sent(1), cable.dropped(1), cable.last_byte(1)), (0, 0, None));
    }

    #[test]
    #[should_panic(expected = "plugged into 2 consoles")]
    fn the_number_of_consoles_is_fixed_when_plugged_in() {
        let mut cable = Cable::new(0);
        let (mut a, mut b, mut c) = (console(0x03), console(0x03), console(0x03));
        cable.exchange(0, &mut [&mut a, &mut b]);
        cable.exchange(1, &mut [&mut a, &mut b, &mut c]);
    }

    #[test]
    fn bytes_reaching_a_receiver_that_is_off_are_dropped() {
        let mut cable = Cable::new(0);
        let (mut a, mut b) = (console(0x03), Uart::default());
        cable.exchange(0, &mut [&mut a, &mut b]);
        cable.exchange(1, &mut [&mut a, &mut b]);
        a.test_send(1);
        cable.exchange(2, &mut [&mut a, &mut b]);
        assert_eq!(b.pending_to_console(), 0);
        assert_eq!(cable.dropped(0), 1);
    }
}
