//! The logic of a link-port adapter (`docs/link-play-research.md` step 5):
//! a microcontroller wired to a real Game.com's link port that speaks the
//! [`protocol`](crate::protocol) to another end over the network, either an
//! emulator or another adapter.
//!
//! The board feeds the adapter what happens on the port, in the order it
//! happened: each byte its UART receives from the console, and each change
//! of the console's DTR (P3.0) and RTS (P3.1). It feeds it the bytes that
//! arrive from the network. The adapter answers through [`Board`]: bytes for
//! the network, bytes and the UART format for the console, and the levels to
//! drive on the console's CTS (P3.2) and DSR (P3.3).
//!
//! An adapter only runs in real time: a real console cannot wait, so a host
//! that asks for lockstep is refused. Its console's bytes reach the network
//! when its UART has received them whole, one byte time after they started
//! ("a byte the console started to send" arrives that much later).

use crate::protocol::{Decoder, Format, HELLO, Lines, LinkMode, Message, ProtocolError, encode};

/// What the adapter needs from the board it runs on.
pub trait Board {
    /// Sends `bytes` to the other end of the link.
    fn send(&mut self, bytes: &[u8]);
    /// Sets the UART to the console to `format`.
    fn set_format(&mut self, format: Format);
    /// Transmits `byte` to the console, on its RXD.
    fn write_console(&mut self, byte: u8);
    /// Drives the console's CTS (P3.2) from `lines.dtr` and DSR (P3.3)
    /// from `lines.rts`: the other console's outputs, crossed over as in
    /// the Compete.com cable. High is also what an unplugged cable reads.
    fn set_console_inputs(&mut self, lines: Lines);
}

/// Why the adapter ended the link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// The other end's bytes could not be read.
    Protocol(ProtocolError),
    /// The host asked for lockstep, which a real console cannot do.
    Lockstep,
    /// The other end also chose the link mode: both are hosting.
    BothHosting,
}

impl core::fmt::Display for Closed {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Closed::Protocol(e) => e.fmt(f),
            Closed::Lockstep => {
                write!(f, "the host chose lockstep; a real console needs real time")
            }
            Closed::BothHosting => write!(f, "both ends chose the link mode"),
        }
    }
}

/// One adapter's end of a link.
#[derive(Debug)]
pub struct Adapter {
    decoder: Decoder,
    hosting: bool,
    /// Whether the link runs: in real time, with this end's lines sent.
    running: bool,
    /// The console's lines as the board last reported them.
    console_lines: Lines,
    /// The console's UART format as the board last reported it; sent when
    /// the link starts, as the lines are.
    console_format: Option<Format>,
    /// The lines last sent to the other end.
    sent_lines: Option<Lines>,
    /// The other console's UART format, once it has said.
    format: Option<Format>,
    /// Bytes from the other end that came before its format.
    unformatted: u32,
    closed: Option<Closed>,
}

impl Adapter {
    /// An adapter that joins a host (an emulator or another adapter) and
    /// takes its mode, which has to be real time.
    pub fn joining() -> Self {
        Self::new(false)
    }

    /// An adapter that waits for the other end to join; it runs in real time.
    pub fn hosting() -> Self {
        Self::new(true)
    }

    fn new(hosting: bool) -> Self {
        Adapter {
            decoder: Decoder::default(),
            hosting,
            running: false,
            console_lines: Lines::default(),
            console_format: None,
            sent_lines: None,
            format: None,
            unformatted: 0,
            closed: None,
        }
    }

    /// The connection is up: sends the hello (and the mode, when hosting).
    /// The console reads an unplugged cable until the other end's lines
    /// arrive. Everything from an earlier connection is forgotten, except
    /// the console's lines and format.
    pub fn connected(&mut self, board: &mut impl Board) {
        *self = Adapter {
            console_lines: self.console_lines,
            console_format: self.console_format,
            ..Self::new(self.hosting)
        };
        board.set_console_inputs(Lines::default());
        board.send(&HELLO);
        if self.hosting {
            board.send(encode(Message::Mode(LinkMode::RealTime)).as_bytes());
            self.start(board);
        }
    }

    /// The connection ended: the console reads an unplugged cable.
    pub fn disconnected(&mut self, board: &mut impl Board) {
        self.running = false;
        board.set_console_inputs(Lines::default());
    }

    /// The board's UART received `byte` from the console.
    pub fn console_byte(&mut self, byte: u8, board: &mut impl Board) {
        if self.live() {
            board.send(encode(Message::Byte(byte)).as_bytes());
        }
    }

    /// The console's DTR and RTS are now at `lines`.
    pub fn console_lines(&mut self, lines: Lines, board: &mut impl Board) {
        self.console_lines = lines;
        if self.live() && self.sent_lines != Some(lines) {
            self.sent_lines = Some(lines);
            board.send(encode(Message::Lines(lines)).as_bytes());
        }
    }

    /// The board found the rate its console uses (for example by timing
    /// its start bits): tells the other end, which may be another adapter
    /// that has to send to its own console at that rate.
    /// Reported before the link runs, it is sent when it starts.
    pub fn console_format(&mut self, format: Format, board: &mut impl Board) {
        self.console_format = Some(format);
        if self.live() {
            board.send(encode(Message::Format(format)).as_bytes());
        }
    }

    /// Takes bytes that arrived from the other end.
    pub fn receive(&mut self, bytes: &[u8], board: &mut impl Board) -> Result<(), Closed> {
        if let Some(closed) = self.closed {
            return Err(closed);
        }
        for &byte in bytes {
            let message = match self.decoder.push(byte) {
                Ok(Some(message)) => message,
                Ok(None) => continue,
                Err(e) => return Err(self.close(Closed::Protocol(e), board)),
            };
            self.handle(message, board)?;
        }
        Ok(())
    }

    fn handle(&mut self, message: Message, board: &mut impl Board) -> Result<(), Closed> {
        match message {
            Message::Byte(byte) => match self.format {
                Some(_) => board.write_console(byte),
                None => self.unformatted = self.unformatted.saturating_add(1),
            },
            Message::Lines(lines) => board.set_console_inputs(lines),
            Message::Format(format) => {
                if self.format != Some(format) {
                    self.format = Some(format);
                    board.set_format(format);
                }
            }
            Message::Ping(t) => board.send(encode(Message::Pong(t)).as_bytes()),
            Message::Pong(_) => {}
            Message::Mode(_) if self.hosting || self.running => {
                return Err(self.close(Closed::BothHosting, board));
            }
            Message::Mode(LinkMode::RealTime) => self.start(board),
            Message::Mode(LinkMode::Lockstep { .. }) | Message::Tick => {
                return Err(self.close(Closed::Lockstep, board));
            }
        }
        Ok(())
    }

    /// The mode is real time: puts the console's format and lines on the
    /// link first.
    fn start(&mut self, board: &mut impl Board) {
        self.running = true;
        self.sent_lines = None;
        if let Some(format) = self.console_format {
            board.send(encode(Message::Format(format)).as_bytes());
        }
        self.console_lines(self.console_lines, board);
    }

    fn live(&self) -> bool {
        self.running && self.closed.is_none()
    }

    fn close(&mut self, why: Closed, board: &mut impl Board) -> Closed {
        self.closed = Some(why);
        self.disconnected(board);
        why
    }

    /// Why the adapter ended the link, if it did.
    pub fn closed(&self) -> Option<Closed> {
        self.closed
    }

    /// The other console's UART format, once it has said.
    pub fn format(&self) -> Option<Format> {
        self.format
    }

    /// Bytes from the other end dropped because they came before its format.
    pub fn unformatted(&self) -> u32 {
        self.unformatted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Parity;
    use std::vec::Vec;

    /// Records what the adapter asked of the board.
    #[derive(Default)]
    struct Recorder {
        sent: Vec<u8>,
        formats: Vec<Format>,
        console: Vec<u8>,
        inputs: Vec<Lines>,
    }

    impl Board for Recorder {
        fn send(&mut self, bytes: &[u8]) {
            self.sent.extend_from_slice(bytes);
        }
        fn set_format(&mut self, format: Format) {
            self.formats.push(format);
        }
        fn write_console(&mut self, byte: u8) {
            self.console.push(byte);
        }
        fn set_console_inputs(&mut self, lines: Lines) {
            self.inputs.push(lines);
        }
    }

    fn bytes(messages: &[Message]) -> Vec<u8> {
        messages
            .iter()
            .flat_map(|&m| encode(m).as_bytes().to_vec())
            .collect()
    }

    const LOW: Lines = Lines {
        dtr: false,
        rts: false,
    };
    const FORMAT: Format = Format {
        baud: 9766,
        parity: Parity::None,
        two_stop: false,
    };

    #[test]
    fn a_joining_adapter_starts_when_the_host_says_real_time() {
        let mut board = Recorder::default();
        let mut adapter = Adapter::joining();
        adapter.connected(&mut board);
        assert_eq!(board.sent, HELLO, "the hello, and nothing more yet");
        assert_eq!(board.inputs, [Lines::default()], "an unplugged cable");
        adapter.console_lines(LOW, &mut board);
        adapter.console_byte(0x11, &mut board);
        assert_eq!(
            board.sent, HELLO,
            "not running yet: the console is unplugged"
        );

        let mut stream = HELLO.to_vec();
        stream.extend(bytes(&[
            Message::Mode(LinkMode::RealTime),
            Message::Ping(9),
        ]));
        adapter.receive(&stream, &mut board).unwrap();
        // Its console's lines first, then the pong.
        assert_eq!(
            board.sent[HELLO.len()..],
            bytes(&[Message::Lines(LOW), Message::Pong(9)])[..]
        );
        board.sent.clear();
        adapter.console_byte(0x5A, &mut board);
        adapter.console_lines(LOW, &mut board);
        adapter.console_lines(Lines::default(), &mut board);
        assert_eq!(
            board.sent,
            bytes(&[Message::Byte(0x5A), Message::Lines(Lines::default())]),
            "an unchanged level is not resent"
        );
    }

    #[test]
    fn a_format_reported_before_the_link_runs_is_sent_when_it_starts() {
        let mut board = Recorder::default();
        let mut adapter = Adapter::joining();
        adapter.console_format(FORMAT, &mut board);
        adapter.connected(&mut board);
        board.sent.clear();
        let mut stream = HELLO.to_vec();
        stream.extend(bytes(&[Message::Mode(LinkMode::RealTime)]));
        adapter.receive(&stream, &mut board).unwrap();
        assert_eq!(
            board.sent,
            bytes(&[Message::Format(FORMAT), Message::Lines(Lines::default())])
        );
    }

    #[test]
    fn the_other_consoles_bytes_wait_for_its_format() {
        let mut board = Recorder::default();
        let mut adapter = Adapter::hosting();
        adapter.connected(&mut board);
        let mut stream = HELLO.to_vec();
        stream.extend(bytes(&[
            Message::Lines(LOW),
            Message::Byte(0x01),
            Message::Format(FORMAT),
            Message::Byte(0x02),
            Message::Format(FORMAT),
        ]));
        adapter.receive(&stream, &mut board).unwrap();
        assert_eq!(board.inputs, [Lines::default(), LOW]);
        assert_eq!(board.formats, [FORMAT], "set once");
        assert_eq!(board.console, [0x02]);
        assert_eq!(adapter.unformatted(), 1);
    }

    #[test]
    fn an_adapter_starts_afresh_on_each_connection() {
        let mut board = Recorder::default();
        let mut adapter = Adapter::joining();
        adapter.connected(&mut board);
        adapter.console_lines(LOW, &mut board);
        // The first peer sets a format, then breaks off mid-message.
        let mut stream = HELLO.to_vec();
        stream.extend(bytes(&[
            Message::Mode(LinkMode::RealTime),
            Message::Format(FORMAT),
        ]));
        stream.push(0x03);
        adapter.receive(&stream, &mut board).unwrap();
        adapter.disconnected(&mut board);
        // A peer that is not link play closes the adapter...
        adapter.connected(&mut board);
        assert!(adapter.receive(b"GET /", &mut board).is_err());
        // ...and the next one starts from its hello, with the format unknown.
        board.sent.clear();
        adapter.connected(&mut board);
        assert!(adapter.closed().is_none());
        assert_eq!(adapter.format(), None);
        let mut stream = HELLO.to_vec();
        stream.extend(bytes(&[Message::Mode(LinkMode::RealTime)]));
        adapter.receive(&stream, &mut board).unwrap();
        assert_eq!(
            board.sent,
            [&HELLO[..], &bytes(&[Message::Lines(LOW)])].concat(),
            "the console's lines, sent again"
        );
    }

    #[test]
    fn lockstep_and_a_second_host_are_refused() {
        for (adapter, mode, why) in [
            (
                Adapter::joining(),
                LinkMode::Lockstep {
                    slice: 512,
                    delay: 100,
                },
                Closed::Lockstep,
            ),
            (Adapter::hosting(), LinkMode::RealTime, Closed::BothHosting),
        ] {
            let mut adapter = adapter;
            let mut board = Recorder::default();
            adapter.connected(&mut board);
            let mut stream = HELLO.to_vec();
            stream.extend(bytes(&[Message::Mode(mode)]));
            assert_eq!(adapter.receive(&stream, &mut board), Err(why));
            assert_eq!(board.inputs.last(), Some(&Lines::default()), "unplugged");
            assert_eq!(adapter.receive(&[], &mut board), Err(why), "stays closed");
        }
        let mut board = Recorder::default();
        let mut adapter = Adapter::joining();
        adapter.connected(&mut board);
        assert_eq!(
            adapter.receive(b"GET /", &mut board),
            Err(Closed::Protocol(ProtocolError::NotLinkPlay))
        );
    }
}
