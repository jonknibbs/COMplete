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

pub mod modem;
pub mod online_service;
pub mod web_link;

use gc_core::System;
use gc_core::uart::Uart;

/// A device on the other end of the link cable.
pub trait LinkPeer {
    /// Exchanges bytes with the console after an emulated frame.
    fn frame(&mut self, uart: &mut Uart);

    /// The cable was pulled, or the machine was reset, rewound or loaded:
    /// the console no longer knows about any session in progress.
    fn unplug(&mut self);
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

    /// After an emulated frame: unplugs `peer` if the machine went back in
    /// time, then lets it exchange bytes.
    pub fn frame_completed(&mut self, system: &mut System, peer: &mut dyn LinkPeer) {
        if self.rewound(system.frame()) {
            peer.unplug();
        }
        peer.frame(system.link_mut());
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
