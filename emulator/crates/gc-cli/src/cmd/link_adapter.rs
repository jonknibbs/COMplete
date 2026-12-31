//! `link --adapter`: console A stands in for a real console with a link-port
//! adapter (`gc_link::adapter`, `docs/link-play-research.md` step 5). Its
//! UART's bytes and line changes go through the adapter's logic, as a board
//! would report them, over a localhost socket to a network link end for B;
//! what the adapter asks of the board comes back to A. The check is that the
//! adapter's logic links the games and sets its UART to the format A's own
//! game uses, from what the emulator at the other end announces.

use std::io::{self, Read, Write};
use std::net::TcpStream;

use gc_core::uart::{Handshake, Uart, WireEvent};
use gc_host::link::net::NetLink;
use gc_host::link::protocol::{self, Format, Lines};
use gc_host::link::{protocol_format, protocol_lines};
use gc_link::adapter::{Adapter, Board};

use crate::args::AnyResult;

/// What the adapter asked of the simulated board since the last exchange.
#[derive(Default)]
struct SimBoard {
    /// Bytes for the network, not yet written to the socket.
    outbox: Vec<u8>,
    /// Bytes for the console, in order.
    console: Vec<u8>,
    /// Levels to drive on the console's CTS and DSR.
    inputs: Option<Lines>,
    /// The UART format the adapter last set.
    format: Option<Format>,
}

impl Board for SimBoard {
    fn send(&mut self, bytes: &[u8]) {
        self.outbox.extend_from_slice(bytes);
    }
    fn set_format(&mut self, format: Format) {
        self.format = Some(format);
    }
    fn write_console(&mut self, byte: u8) {
        self.console.push(byte);
    }
    fn set_console_inputs(&mut self, lines: Lines) {
        self.inputs = Some(lines);
    }
}

/// Counts for the summary.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct AdapterStats {
    pub bytes_sent: u64,
    /// Bytes for console A that arrived while its receiver was off.
    pub dropped: u64,
    /// Bytes written to console A while the adapter's UART format was not
    /// the one A's game had set: a real console would have read garbage.
    pub misframed: u64,
}

/// Console A's adapter, joined over localhost to B's network link end.
pub(super) struct AdapterJoint {
    adapter: Adapter,
    board: SimBoard,
    stream: TcpStream,
    /// B's end, hosting in real time.
    pub link: NetLink,
    /// The format console A's game last set.
    own_format: Option<Format>,
    plugged: bool,
    pub stats: AdapterStats,
}

impl AdapterJoint {
    /// The adapter on `stream`, connected to B's host. Its hello goes first:
    /// `accept` waits for that before it gives B's end.
    pub(super) fn new(
        mut stream: TcpStream,
        accept: impl FnOnce() -> AnyResult<NetLink>,
    ) -> AnyResult<Self> {
        let mut board = SimBoard::default();
        let mut adapter = Adapter::joining();
        adapter.connected(&mut board);
        stream.write_all(&std::mem::take(&mut board.outbox))?;
        stream.set_nonblocking(true)?;
        stream.set_nodelay(true)?;
        let link = accept()?;
        Ok(AdapterJoint {
            adapter,
            board,
            stream,
            link,
            own_format: None,
            plugged: false,
            stats: AdapterStats::default(),
        })
    }

    /// The format the adapter set its UART to.
    pub(super) fn format(&self) -> Option<Format> {
        self.board.format
    }

    /// Bytes from B that came before its format.
    pub(super) fn unformatted(&self) -> u32 {
        self.adapter.unformatted()
    }

    /// Why the link ended, if it did.
    pub(super) fn closed(&self) -> Option<String> {
        self.adapter
            .closed()
            .map(|why| why.to_string())
            .or_else(|| self.link.closed().map(str::to_owned))
    }

    /// One exchange: A's port through the adapter, B's through its link.
    pub(super) fn exchange(&mut self, now: u64, a: &mut Uart, b: &mut Uart) -> AnyResult<()> {
        self.read_console(a);
        self.receive()?;
        self.drive_console(a);
        self.flush()?;
        self.link.step(b, now);
        Ok(())
    }

    /// What console A did, as the board reports it.
    fn read_console(&mut self, a: &mut Uart) {
        if !self.plugged {
            self.plugged = true;
            a.record_wire();
            a.take_wire();
            self.adapter
                .console_lines(protocol_lines(a.handshake()), &mut self.board);
            // A console set up before plug-in has its format already; a
            // board would learn it from the first start bits.
            if let Some(f) = a.wire_format() {
                let format = protocol_format(f);
                self.own_format = Some(format);
                self.adapter.console_format(format, &mut self.board);
            }
        }
        a.take_sent();
        for event in a.take_wire() {
            match event {
                WireEvent::Byte(byte) => {
                    self.stats.bytes_sent += 1;
                    self.adapter.console_byte(byte, &mut self.board);
                }
                WireEvent::Lines(h) => {
                    self.adapter
                        .console_lines(protocol_lines(h), &mut self.board);
                }
                // A board would time the console's start bits to learn this.
                WireEvent::Format(f) => {
                    let format = protocol_format(f);
                    self.own_format = Some(format);
                    self.adapter.console_format(format, &mut self.board);
                }
            }
        }
    }

    /// Feeds the adapter what arrived from B's end.
    fn receive(&mut self) -> AnyResult<()> {
        let mut buf = [0u8; 4096];
        loop {
            match self.stream.read(&mut buf) {
                Ok(0) => return Err("B's end closed the connection".into()),
                Ok(n) => {
                    if let Err(why) = self.adapter.receive(&buf[..n], &mut self.board) {
                        return Err(format!("the adapter ended the link: {why}").into());
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Does to console A what the adapter asked of the board.
    fn drive_console(&mut self, a: &mut Uart) {
        if let Some(inputs) = self.board.inputs.take() {
            a.set_far_handshake(Handshake {
                dtr: inputs.dtr,
                rts: inputs.rts,
            });
        }
        for byte in std::mem::take(&mut self.board.console) {
            if self.board.format != self.own_format {
                self.stats.misframed += 1;
            }
            if a.receiver_enabled() {
                a.send_to_console(&[byte]);
            } else {
                self.stats.dropped += 1;
            }
        }
    }

    fn flush(&mut self) -> AnyResult<()> {
        while !self.board.outbox.is_empty() {
            match self.stream.write(&self.board.outbox) {
                Ok(n) => {
                    self.board.outbox.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }
}

/// `9766 8N1`.
pub(super) fn describe(f: Format) -> String {
    let parity = match f.parity {
        protocol::Parity::None => 'N',
        protocol::Parity::Even => 'E',
        protocol::Parity::Odd => 'O',
    };
    format!(
        "{} baud 8{parity}{}",
        f.baud,
        if f.two_stop { 2 } else { 1 }
    )
}
