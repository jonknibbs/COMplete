//! A link cable over the network (`docs/link-play-research.md`, step 3):
//! this console's end of a TCP connection to another emulator, or to an
//! adapter on a real console's link port, speaking [`super::protocol`].
//!
//! Call [`NetLink::exchange`] between short slices of emulation (see
//! `System::run_frame_sliced`). It sends what the console put on the cable
//! and replays what arrived from the other end, by the same rule as the
//! in-process cable: a handshake level is held for at least a slice, and a
//! byte that reaches a receiver that is off is lost. Both ends run on their
//! own clocks, so the network's latency is the cable's.
//!
//! The socket is non-blocking: nothing here waits for the network.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use gc_core::uart::{Handshake, Uart, WireEvent};

use super::protocol::{Decoder, HELLO, Message, encode};
use super::{Delivered, LinkPeer, deliver};

/// How often each end measures the round trip.
const PING_EVERY: Duration = Duration::from_secs(1);

/// Most received events waiting for the console. A peer that sends faster
/// than any console could is cut off.
const MAX_INBOX: usize = 64 * 1024;

/// Most encoded bytes waiting for the socket. A peer that stops reading is
/// cut off rather than let the queue grow.
const MAX_OUTBOX: usize = 256 * 1024;

/// Most bytes read from the socket in one exchange, so a flooding peer
/// cannot hold the emulation inside one call.
const MAX_READ: usize = 64 * 1024;

/// Counts for the status display.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NetStats {
    /// Bytes this console sent to the other.
    pub bytes_sent: u64,
    /// Bytes the other console sent to this one.
    pub bytes_received: u64,
    /// Received bytes lost because this console's receiver was off.
    pub dropped: u64,
}

/// One end of a network link cable.
#[derive(Debug)]
pub struct NetLink {
    stream: TcpStream,
    peer: Option<SocketAddr>,
    decoder: Decoder,
    /// Encoded messages the socket has not yet taken.
    outbox: Vec<u8>,
    /// Events from the other console not yet replayed.
    inbox: VecDeque<WireEvent>,
    /// This console's lines as last sent; `None` before the first exchange.
    sent_lines: Option<Handshake>,
    /// The other console's lines as last replayed.
    far: Handshake,
    started: Instant,
    last_ping: Option<Instant>,
    rtt: Option<Duration>,
    /// The newest ping not yet answered: one pong per exchange at most.
    ping: Option<u32>,
    stats: NetStats,
    /// Why the link ended, once it has.
    closed: Option<String>,
}

impl NetLink {
    /// Wraps a connected socket and queues the hello.
    pub fn new(stream: TcpStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        stream.set_nodelay(true)?;
        Ok(NetLink {
            peer: stream.peer_addr().ok(),
            stream,
            decoder: Decoder::default(),
            outbox: HELLO.to_vec(),
            inbox: VecDeque::new(),
            sent_lines: None,
            far: Handshake::default(),
            started: Instant::now(),
            last_ping: None,
            rtt: None,
            ping: None,
            stats: NetStats::default(),
            closed: None,
        })
    }

    /// Between slices: sends what the console put on the cable and replays
    /// what arrived, up to the next handshake change.
    ///
    /// A reset, rewind, state load or new machine needs no notice: each call
    /// (re)starts the console's wire log, sends its lines if they are not
    /// what the other end last heard, and puts the other end's lines back.
    pub fn exchange(&mut self, uart: &mut Uart) {
        if self.closed.is_some() {
            uart.take_wire();
            uart.take_sent();
            self.far = Handshake::default();
            uart.set_far_handshake(self.far);
            return;
        }
        uart.record_wire();
        let mut events = uart.take_wire();
        // The wire log carries the bytes: the host's copy is not needed.
        uart.take_sent();
        if self.sent_lines.is_none() {
            // Anything logged before this link (an earlier one) is stale.
            events = vec![WireEvent::Lines(uart.handshake())];
        }
        for event in events {
            self.send(event);
        }
        if self.sent_lines != Some(uart.handshake()) {
            // The machine changed under the link without a logged change.
            self.send(WireEvent::Lines(uart.handshake()));
        }
        if let Some(t) = self.ping.take() {
            encode(Message::Pong(t), &mut self.outbox);
        }
        if self.last_ping.is_none_or(|t| t.elapsed() >= PING_EVERY) {
            self.last_ping = Some(Instant::now());
            encode(Message::Ping(self.millis()), &mut self.outbox);
        }
        if self.outbox.len() > MAX_OUTBOX {
            return self.close("the other end stopped reading");
        }
        self.flush();
        self.receive();
        while let Some(event) = self.inbox.pop_front() {
            match deliver(uart, event) {
                Delivered::Byte => self.stats.bytes_received += 1,
                Delivered::Dropped => {
                    self.stats.bytes_received += 1;
                    self.stats.dropped += 1;
                }
                Delivered::Lines => {
                    if let WireEvent::Lines(lines) = event {
                        self.far = lines;
                    }
                    break;
                }
            }
        }
        uart.set_far_handshake(self.far);
    }

    fn send(&mut self, event: WireEvent) {
        match event {
            WireEvent::Byte(_) => self.stats.bytes_sent += 1,
            WireEvent::Lines(lines) => self.sent_lines = Some(lines),
        }
        encode(Message::Event(event), &mut self.outbox);
    }

    fn millis(&self) -> u32 {
        self.started.elapsed().as_millis() as u32
    }

    fn close(&mut self, why: impl Into<String>) {
        if self.closed.is_none() {
            self.closed = Some(why.into());
            let _ = self.stream.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Writes as much of the outbox as the socket takes now.
    fn flush(&mut self) {
        while !self.outbox.is_empty() {
            match self.stream.write(&self.outbox) {
                Ok(0) => return self.close("the connection closed"),
                Ok(n) => {
                    self.outbox.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return self.close(format!("sending failed: {e}")),
            }
        }
    }

    /// Reads everything the socket has and decodes it.
    fn receive(&mut self) {
        let mut buf = [0u8; 4096];
        let mut read = 0;
        while read < MAX_READ {
            match self.stream.read(&mut buf) {
                Ok(0) => return self.close("the other end disconnected"),
                Ok(n) => {
                    read += n;
                    let messages = match self.decoder.push(&buf[..n]) {
                        Ok(messages) => messages,
                        Err(e) => return self.close(e.to_string()),
                    };
                    for message in messages {
                        self.handle(message);
                    }
                    if self.inbox.len() > MAX_INBOX {
                        return self.close("the other end sent more than a console can");
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return self.close(format!("receiving failed: {e}")),
            }
        }
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Event(event) => self.inbox.push_back(event),
            Message::Ping(t) => self.ping = Some(t),
            Message::Pong(t) => {
                let ms = self.millis().wrapping_sub(t);
                self.rtt = Some(Duration::from_millis(u64::from(ms)));
            }
        }
    }

    /// Ends the link; the console sees an unplugged cable at the next exchange.
    pub fn disconnect(&mut self) {
        self.close("disconnected");
    }

    /// Why the link ended, if it has.
    pub fn closed(&self) -> Option<&str> {
        self.closed.as_deref()
    }

    /// The other end's address.
    pub fn peer(&self) -> Option<SocketAddr> {
        self.peer
    }

    /// The last measured round trip.
    pub fn rtt(&self) -> Option<Duration> {
        self.rtt
    }

    pub fn stats(&self) -> NetStats {
        self.stats
    }
}

impl LinkPeer for NetLink {
    fn frame(&mut self, uart: &mut Uart) {
        self.exchange(uart);
    }

    /// The other machine keeps running and [`NetLink::exchange`] notices
    /// the change by itself: nothing to do.
    fn unplug(&mut self) {}

    fn handshake(&self) -> Handshake {
        if self.closed.is_some() {
            Handshake::default()
        } else {
            self.far
        }
    }
}

/// Waits for the other end to connect.
#[derive(Debug)]
pub struct NetHost {
    listener: TcpListener,
}

impl NetHost {
    /// Listens on `addr`, for example `0.0.0.0:7457`.
    pub fn listen(addr: &str) -> io::Result<Self> {
        let listener = TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        Ok(NetHost { listener })
    }

    /// The address actually bound (port 0 picks a free port).
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// The link, once the other end has connected.
    pub fn accept(&self) -> io::Result<Option<NetLink>> {
        match self.listener.accept() {
            Ok((stream, _)) => {
                // The listener's non-blocking flag may carry over; NetLink
                // sets it again either way.
                NetLink::new(stream).map(Some)
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::regs;

    fn console() -> Uart {
        let mut uart = Uart::default();
        let mut ram = vec![0u8; 0x400];
        ram[regs::P3 as usize] = 0x03;
        ram[regs::P3C as usize] = 0xA2;
        ram[regs::TM0C as usize] = 0x80;
        uart.port3_written(&ram);
        uart.write(&mut ram, 0x0F, regs::URTC, 0x1C);
        uart
    }

    /// Exchanges on both ends until `done` or two seconds pass.
    fn pump(
        links: &mut [NetLink; 2],
        uarts: &mut [Uart; 2],
        done: impl Fn(&[NetLink; 2], &[Uart; 2]) -> bool,
    ) {
        let start = Instant::now();
        while !done(links, uarts) && start.elapsed() < Duration::from_secs(2) {
            for (link, uart) in links.iter_mut().zip(uarts.iter_mut()) {
                link.exchange(uart);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Two link ends connected over localhost.
    fn pair() -> [NetLink; 2] {
        let host = NetHost::listen("127.0.0.1:0").unwrap();
        let client = NetLink::new(TcpStream::connect(host.local_addr().unwrap()).unwrap()).unwrap();
        let start = Instant::now();
        loop {
            if let Some(server) = host.accept().unwrap() {
                return [client, server];
            }
            assert!(start.elapsed() < Duration::from_secs(2), "no connection");
        }
    }

    /// RAM in which P3/P3C drive DTR low and RTS high.
    fn dtr_low() -> Vec<u8> {
        let mut ram = vec![0u8; 0x400];
        ram[regs::P3 as usize] = 0x02;
        ram[regs::P3C as usize] = 0xA2;
        ram
    }

    #[test]
    fn a_new_machine_under_the_link_gets_both_ends_lines() {
        let mut links = pair();
        let mut uarts = [console(), console()];
        let ram = dtr_low();
        uarts[0].port3_written(&ram);
        pump(&mut links, &mut uarts, |_, u| {
            u[1].read_p3(&ram) & 0x04 == 0
        });
        // B is replaced (a new machine): it hears A's lines without A changing them.
        uarts[1] = console();
        links[1].exchange(&mut uarts[1]);
        assert_eq!(
            uarts[1].read_p3(&ram) & 0x04,
            0,
            "A's DTR still low on B's CTS"
        );
        // A is replaced by one with both lines high: B hears that, unlogged.
        uarts[0] = console();
        pump(&mut links, &mut uarts, |_, u| {
            u[1].read_p3(&ram) & 0x04 != 0
        });
        assert_eq!(uarts[1].read_p3(&ram) & 0x0C, 0x0C, "A's lines high again");
    }

    #[test]
    fn two_ends_carry_bytes_lines_and_measure_the_round_trip() {
        let mut links = pair();
        let mut uarts = [console(), console()];
        // Both hellos, both ends' lines and a ping each way.
        pump(&mut links, &mut uarts, |l, _| {
            l[0].rtt().is_some() && l[1].rtt().is_some()
        });
        uarts[0].test_send(0x5A);
        let ram = dtr_low();
        uarts[0].port3_written(&ram); // A drops DTR
        pump(&mut links, &mut uarts, |_, u| {
            u[1].pending_to_console() > 0 && u[1].read_p3(&ram) & 0x04 == 0
        });
        assert_eq!(
            uarts[1].read_p3(&ram) & 0x0C,
            0x08,
            "A's DTR low on B's CTS"
        );
        assert_eq!(uarts[1].take_incoming(), vec![0x5A]);
        assert_eq!(links[0].stats().bytes_sent, 1);
        assert_eq!(links[1].stats().bytes_received, 1);
        links[0].disconnect();
        pump(&mut links, &mut uarts, |l, _| l[1].closed().is_some());
        assert!(links[1].closed().is_some(), "the other end notices");
        assert_eq!(
            links[1].handshake(),
            Handshake::default(),
            "an unplugged cable"
        );
    }

    #[test]
    fn a_byte_reaching_a_receiver_that_is_off_is_lost() {
        let mut links = pair();
        let mut uarts = [console(), Uart::default()];
        pump(&mut links, &mut uarts, |l, _| {
            l[0].rtt().is_some() && l[1].rtt().is_some()
        });
        uarts[0].test_send(0x42);
        pump(&mut links, &mut uarts, |l, _| {
            l[1].stats().bytes_received > 0
        });
        assert_eq!(links[1].stats().dropped, 1);
        assert!(uarts[1].take_incoming().is_empty());
    }

    #[test]
    fn a_new_link_does_not_send_what_the_console_did_before_it() {
        let mut uart = console();
        let mut first = pair();
        first[0].exchange(&mut uart);
        first[0].disconnect();
        drop(first);
        // The link has ended but the log still records, as it would until
        // the frontend stops it: the next link must not send that.
        uart.test_send(0x99);
        let mut links = pair();
        let mut uarts = [uart, console()];
        pump(&mut links, &mut uarts, |l, _| {
            l[0].rtt().is_some() && l[1].rtt().is_some()
        });
        assert_eq!(links[0].stats().bytes_sent, 0);
        assert!(uarts[1].take_incoming().is_empty());
    }

    #[test]
    fn a_flooding_peer_is_answered_once_per_exchange_and_cut_off_if_it_never_reads() {
        let host = NetHost::listen("127.0.0.1:0").unwrap();
        let mut flood = TcpStream::connect(host.local_addr().unwrap()).unwrap();
        let start = Instant::now();
        let mut link = loop {
            if let Some(link) = host.accept().unwrap() {
                break link;
            }
            assert!(start.elapsed() < Duration::from_secs(2));
        };
        let mut pings = HELLO.to_vec();
        for t in 0..20_000u32 {
            encode(Message::Ping(t), &mut pings);
        }
        flood.write_all(&pings).unwrap();
        let mut uart = console();
        for _ in 0..50 {
            link.exchange(&mut uart);
        }
        assert!(link.closed().is_none());
        assert!(
            link.outbox.len() < 1024,
            "one pong per exchange, not one per ping"
        );
        link.outbox.resize(MAX_OUTBOX + 1, 0);
        link.exchange(&mut uart);
        assert_eq!(link.closed(), Some("the other end stopped reading"));
    }

    #[test]
    fn a_peer_that_is_not_link_play_is_cut_off() {
        let host = NetHost::listen("127.0.0.1:0").unwrap();
        let mut stranger = TcpStream::connect(host.local_addr().unwrap()).unwrap();
        stranger.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        let start = Instant::now();
        let mut link = loop {
            if let Some(link) = host.accept().unwrap() {
                break link;
            }
            assert!(start.elapsed() < Duration::from_secs(2));
        };
        let mut uart = console();
        while link.closed().is_none() && start.elapsed() < Duration::from_secs(2) {
            link.exchange(&mut uart);
        }
        assert_eq!(
            link.closed(),
            Some("the other end is not a Game.com link-play peer")
        );
    }
}
