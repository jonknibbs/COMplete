//! The far end of the link cable. The console's UART stays in `gc-core`;
//! everything that answers it lives here:
//!
//! - [`modem`]: a Hayes modem (Game.com Internet), with [`online_service`],
//!   the mock online service it dials, behind it ([`ModemPeer`] joins them)
//! - [`web_link`]: the PC end of the Tiger Web Link cable
//!
//! Every peer has the same shape ([`LinkPeer`]), and a [`LinkPort`] next to
//! it unplugs it when the machine goes back in time, so the CLI and the
//! desktop treat a reset, rewind or state load the same way.
//!
//! [`cable`] is not a peer: it joins emulated consoles directly (a
//! Compete.com cable, or a ring of them for more than two, for `gc-cli link`
//! and local link play), and [`clock`] runs those consoles' frames,
//! exchanging between slices.
//! [`net`] joins two consoles over a network instead, speaking
//! [`protocol`] (from `gc-link`, which the hardware adapter shares).

pub mod cable;
pub mod clock;
pub mod modem;
pub mod net;
pub mod online_service;
pub use gc_link::protocol;
pub mod web_link;

use gc_core::System;
use gc_core::uart::{Handshake, Uart, WireEvent};

/// A device on the other end of the link cable.
pub trait LinkPeer {
    /// Exchanges bytes with the console after an emulated frame.
    fn frame(&mut self, uart: &mut Uart);

    /// The cable was pulled, or the machine was reset, rewound or loaded:
    /// the console no longer knows about any session in progress.
    fn unplug(&mut self);

    /// The levels the device holds on its DTR and RTS lines, which the
    /// console reads as CTS (P3.2) and DSR (P3.3). Default: both high, as
    /// with no cable.
    fn handshake(&self) -> Handshake {
        Handshake::default()
    }
}

/// What became of an event from another console replayed into this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivered {
    Byte,
    /// A byte that reached a receiver that is off: lost, as on a wire.
    Dropped,
    /// New handshake levels. The caller stops replaying until the console
    /// has run a slice, so it sees every level (a short strobe is stretched,
    /// not lost).
    Lines,
    /// Nothing an emulated console takes (the other console's UART format).
    Nothing,
}

/// Replays one event from the other console into `uart`.
pub(crate) fn deliver(uart: &mut Uart, event: WireEvent) -> Delivered {
    match event {
        WireEvent::Byte(byte) if uart.receiver_enabled() => {
            uart.send_to_console(&[byte]);
            Delivered::Byte
        }
        WireEvent::Byte(_) => Delivered::Dropped,
        WireEvent::Lines(lines) => {
            uart.set_far_handshake(lines);
            Delivered::Lines
        }
        WireEvent::Format(_) => Delivered::Nothing,
    }
}

/// A console's handshake levels as the link-play protocol carries them.
pub fn protocol_lines(lines: Handshake) -> protocol::Lines {
    protocol::Lines {
        dtr: lines.dtr,
        rts: lines.rts,
    }
}

/// A console's UART format as the link-play protocol carries it.
pub fn protocol_format(format: gc_core::uart::Format) -> protocol::Format {
    use gc_core::uart::Parity;
    protocol::Format {
        baud: format.baud,
        parity: match format.parity {
            Parity::None => protocol::Parity::None,
            Parity::Even => protocol::Parity::Even,
            Parity::Odd => protocol::Parity::Odd,
        },
        two_stop: format.two_stop,
    }
}

/// Notices when the machine goes back in time between frames.
#[derive(Debug, Default, Clone)]
pub struct LinkPort {
    last_frame: Option<u64>,
}

impl LinkPort {
    /// Records `frame` and returns whether it is earlier than the frame of
    /// the previous call (a reset, rewind or state load happened).
    pub fn rewound(&mut self, frame: u64) -> bool {
        let rewound = self.last_frame.is_some_and(|last| frame < last);
        self.last_frame = Some(frame);
        rewound
    }

    /// Connects `peer` to the console before the first frame, so its
    /// handshake lines are in place from the start.
    pub fn plug(system: &mut System, peer: &dyn LinkPeer) {
        system.link_mut().set_far_handshake(peer.handshake());
    }

    /// After an emulated frame: unplugs `peer` if the machine went back in
    /// time, then lets it exchange bytes and drive its handshake lines.
    pub fn frame_completed(&mut self, system: &mut System, peer: &mut dyn LinkPeer) {
        if self.rewound(system.frame()) {
            peer.unplug();
        }
        let uart = system.link_mut();
        peer.frame(uart);
        uart.set_far_handshake(peer.handshake());
    }
}

/// A Hayes modem on the link port with the mock online service behind it.
#[derive(Default)]
pub struct ModemPeer {
    pub modem: modem::Modem,
    pub service: online_service::MockService,
    /// Every byte the console sent, when recording (the modem takes them
    /// from the UART, so they are not left there).
    pub sent: Option<Vec<u8>>,
}

impl ModemPeer {
    /// A modem that keeps every byte the console sends in [`Self::sent`].
    pub fn recording() -> Self {
        ModemPeer {
            sent: Some(Vec::new()),
            ..Self::default()
        }
    }
}

/// A powered modem holds both handshake lines low (asserted), as RS-232
/// modems assert CTS and DSR. The Internet cart reads P3.2 high as "modem no
/// response".
const MODEM_HANDSHAKE: Handshake = Handshake {
    dtr: false,
    rts: false,
};

impl LinkPeer for ModemPeer {
    fn frame(&mut self, uart: &mut Uart) {
        let from_console = uart.take_sent();
        if let Some(sent) = &mut self.sent {
            sent.extend_from_slice(&from_console);
        }
        self.modem.frame(&from_console, uart, &mut self.service);
    }

    fn unplug(&mut self) {
        self.modem.unplug(&mut self.service);
    }

    fn handshake(&self) -> Handshake {
        MODEM_HANDSHAKE
    }
}

impl LinkPeer for web_link::WebLinkPc {
    fn frame(&mut self, uart: &mut Uart) {
        let finished = self.exchange(uart);
        self.finished.extend(finished);
    }

    fn unplug(&mut self) {
        web_link::WebLinkPc::unplug(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewound_only_when_the_frame_goes_back() {
        let mut port = LinkPort::default();
        assert!(!port.rewound(10));
        assert!(!port.rewound(10));
        assert!(!port.rewound(11));
        assert!(port.rewound(3));
        assert!(!port.rewound(4));
    }
}
