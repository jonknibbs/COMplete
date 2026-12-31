//! A link cable over the network (`docs/link-play-research.md`, steps 3 and
//! 4): this console's end of a TCP connection to another emulator, or to an
//! adapter on a real console's link port, speaking [`super::protocol`].
//!
//! Run the console with `System::run_frame_linked`, passing
//! [`NetLink::step`]. It sends what the console put on the cable and replays
//! what arrived from the other end, by the same rule as the in-process
//! cable: a handshake level is held for at least one exchange, and a byte
//! that reaches a receiver that is off is lost.
//!
//! The host chooses the [`LinkMode`] and the joining end adopts it:
//! - **Real time**: each end exchanges about every millisecond on its own
//!   clock, so the network's latency is the cable's.
//! - **Lockstep**: both ends exchange every `slice` cycles of link time, and
//!   each slice's events reach the other console `delay` slices later. An
//!   end that has not yet heard the other's slice waits (`step` returns
//!   `None`). The two consoles then see exactly the in-process cable with
//!   that delay, whatever the network does; a slow network slows the game
//!   down rather than breaking it.
//!
//! The socket is non-blocking: nothing here waits for the network.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use gc_core::system::CPU_HZ;
use gc_core::uart::{Handshake, Uart, WireEvent};

use super::protocol::{Decoder, HELLO, LinkMode, Message, encode};
use super::{Delivered, deliver, protocol_format, protocol_lines};

mod host;
pub use host::NetHost;

/// CPU cycles between real-time exchanges: about 1 ms, so the link adds at
/// most a millisecond to the network's latency.
pub const REAL_TIME_SLICE: u64 = CPU_HZ / 1000;

/// How often each end measures the round trip.
const PING_EVERY: Duration = Duration::from_secs(1);

/// How long a connection to a host has to greet it as a link-play peer. A
/// joining end sends its hello as soon as it is connected. It gives the host
/// [`SILENT_TIMEOUT`] instead: a host held up by a file dialog has not taken
/// the connection yet, though the system has.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a link lives without a word from the other end, which pings every
/// [`PING_EVERY`] even while its console is paused. Long enough for a program
/// held up for a while: by a file dialog, or a window the system has hidden.
const SILENT_TIMEOUT: Duration = Duration::from_secs(60);

/// Most received events waiting for the console. A peer that sends faster
/// than any console could is cut off.
const MAX_INBOX: usize = 64 * 1024;

/// Most cycles one instruction can run past the point the machine was
/// asked to stop at, with room to spare.
const MAX_OVERSHOOT: u64 = 1024;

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

/// Link time in lockstep.
#[derive(Debug)]
struct Clock {
    /// The cycle count at the last step.
    last: u64,
    /// Cycles run since the link was plugged in; it never goes back, even
    /// when the machine is reset or loaded.
    elapsed: u64,
    /// The next exchange: it is due at `next * slice` cycles.
    next: u64,
    /// Whether this console's slice for `next` has been sent.
    sent: bool,
    /// `elapsed` when the socket was last served.
    last_io: u64,
}

/// One end of a network link cable.
#[derive(Debug)]
pub struct NetLink {
    stream: TcpStream,
    peer: Option<SocketAddr>,
    decoder: Decoder,
    /// Encoded messages the socket has not yet taken.
    outbox: Vec<u8>,
    /// Events from the other console not yet replayed, each with the
    /// other end's slice it was sent in (lockstep; 0 in real time).
    inbox: VecDeque<(u64, WireEvent)>,
    /// The host's choice; `None` while a joining end waits to hear it.
    mode: Option<LinkMode>,
    /// Whether this end chose the mode.
    hosting: bool,
    /// Lockstep: the other end's slices received whole.
    ticks: u64,
    clock: Option<Clock>,
    /// Whether the last step waited for the other end.
    waiting: bool,
    /// This console's lines as last sent; `None` before the first exchange.
    sent_lines: Option<Handshake>,
    /// The other console's lines as last replayed.
    far: Handshake,
    started: Instant,
    /// When the other end last sent anything (at first, `started`).
    last_heard: Instant,
    /// [`HELLO_TIMEOUT`] and [`SILENT_TIMEOUT`], which the tests shorten.
    hello_timeout: Duration,
    silent_timeout: Duration,
    last_ping: Option<Instant>,
    rtt: Option<Duration>,
    /// The newest ping not yet answered: one pong per exchange at most.
    ping: Option<u32>,
    stats: NetStats,
    /// Why the link ended, once it has.
    closed: Option<String>,
}

impl NetLink {
    /// The joining end of a connected socket: it takes the host's mode. The
    /// hello goes at once, since a host waits for it.
    pub fn new(stream: TcpStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        stream.set_nodelay(true)?;
        let now = Instant::now();
        let mut link = NetLink {
            peer: stream.peer_addr().ok(),
            stream,
            decoder: Decoder::default(),
            outbox: HELLO.to_vec(),
            inbox: VecDeque::new(),
            mode: None,
            hosting: false,
            ticks: 0,
            clock: None,
            waiting: false,
            sent_lines: None,
            far: Handshake::default(),
            started: now,
            last_heard: now,
            hello_timeout: SILENT_TIMEOUT,
            silent_timeout: SILENT_TIMEOUT,
            last_ping: None,
            rtt: None,
            ping: None,
            stats: NetStats::default(),
            closed: None,
        };
        link.flush();
        Ok(link)
    }

    /// The hosting end of a connected socket, which runs in `mode` and
    /// tells the other end so.
    pub fn host(stream: TcpStream, mode: LinkMode) -> io::Result<Self> {
        let mut link = Self::new(stream)?;
        link.mode = Some(mode);
        link.hosting = true;
        link.hello_timeout = HELLO_TIMEOUT;
        link.put(Message::Mode(mode));
        Ok(link)
    }

    /// Called by `System::run_frame_linked` with the cycle count: exchanges
    /// with the other end when an exchange is due, and returns the cycle at
    /// which to call again, or `None` to wait for the other end (lockstep).
    pub fn step(&mut self, uart: &mut Uart, now: u64) -> Option<u64> {
        self.waiting = false;
        if self.closed.is_some() {
            uart.take_wire();
            uart.take_sent();
            self.far = Handshake::default();
            uart.set_far_handshake(self.far);
            return Some(now + REAL_TIME_SLICE);
        }
        match self.mode {
            // Unplugged until the host says how to keep time.
            None => {
                self.poll();
                Some(now + REAL_TIME_SLICE)
            }
            Some(LinkMode::RealTime) => {
                self.send_console(uart);
                self.poll();
                self.replay(uart, u64::MAX);
                Some(now + REAL_TIME_SLICE)
            }
            Some(LinkMode::Lockstep { slice, delay }) => {
                let next = self.lockstep(uart, now, u64::from(slice), u64::from(delay));
                self.waiting = next.is_none();
                next
            }
        }
    }

    fn lockstep(&mut self, uart: &mut Uart, now: u64, slice: u64, delay: u64) -> Option<u64> {
        let clock = self.clock.get_or_insert(Clock {
            last: now,
            elapsed: 0,
            next: 0,
            sent: false,
            last_io: 0,
        });
        // Between two calls the machine runs at most to the next exchange
        // (plus an instruction). More is a jump (a state load), not link
        // time: counting it would make this end send empty slices until the
        // other had emulated the whole jump.
        let ran = now.saturating_sub(clock.last);
        if ran <= slice + MAX_OVERSHOOT {
            clock.elapsed += ran;
        }
        clock.last = now;
        let due = clock.next * slice;
        if clock.elapsed < due {
            // A machine just reset or replaced logs and hears the cable
            // before the next exchange too.
            uart.record_wire();
            uart.set_far_handshake(self.far);
            return Some(now + (due - clock.elapsed));
        }
        let (next, sent) = (clock.next, clock.sent);
        // The socket is served about once a millisecond of link time, or
        // when this end has to wait, not at every slice.
        let io_due = clock.elapsed - clock.last_io >= REAL_TIME_SLICE;
        clock.sent = true;
        if io_due {
            clock.last_io = clock.elapsed;
        }
        if !sent {
            self.send_console(uart);
            self.put(Message::Tick);
        }
        // The other end's slice `next - delay` arrives at this exchange.
        let arriving = next.checked_sub(delay);
        if io_due || arriving.is_some_and(|slice| self.ticks <= slice) {
            self.poll();
        }
        if let Some(arriving) = arriving {
            if self.ticks <= arriving {
                return None;
            }
            self.replay(uart, arriving);
        } else {
            uart.set_far_handshake(self.far);
        }
        let clock = self.clock.as_mut()?;
        clock.next += 1;
        clock.sent = false;
        Some(now + (clock.next * slice).saturating_sub(clock.elapsed))
    }

    /// Puts what the console sent since the last call on the network.
    ///
    /// A reset, rewind, state load or new machine needs no notice: each call
    /// (re)starts the console's wire log and sends its lines if they are not
    /// what the other end last heard.
    fn send_console(&mut self, uart: &mut Uart) {
        uart.record_wire();
        let mut events = uart.take_wire();
        // The wire log carries the bytes: the host's copy is not needed.
        uart.take_sent();
        if self.sent_lines.is_none() {
            // Anything logged before this link (an earlier one) is stale,
            // but the format it gave still holds and is not given again.
            events = vec![WireEvent::Lines(uart.handshake())];
            events.extend(uart.wire_format().map(WireEvent::Format));
        }
        for event in events {
            self.send(event);
        }
        if self.sent_lines != Some(uart.handshake()) {
            // The machine changed under the link without a logged change.
            self.send(WireEvent::Lines(uart.handshake()));
        }
    }

    /// Replays the other end's events from slices up to `upto`, stopping
    /// after a handshake change so the console sees each level for at least
    /// one exchange; then puts the other end's lines on the console.
    fn replay(&mut self, uart: &mut Uart, upto: u64) {
        while let Some(&(slice, event)) = self.inbox.front() {
            if slice > upto {
                break;
            }
            self.inbox.pop_front();
            match deliver(uart, event) {
                Delivered::Byte => self.stats.bytes_received += 1,
                Delivered::Nothing => {}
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

    /// Talks to the other end without touching the console: pings, sends
    /// what is queued and reads what has arrived. [`Self::step`] does this
    /// itself; call it while the console is not running (paused, or a
    /// joining end waiting to hear the mode).
    pub fn poll(&mut self) {
        if self.closed.is_some() {
            return;
        }
        if let Some(t) = self.ping.take() {
            self.put(Message::Pong(t));
        }
        if self.last_ping.is_none_or(|t| t.elapsed() >= PING_EVERY) {
            self.last_ping = Some(Instant::now());
            self.put(Message::Ping(self.millis()));
        }
        if self.outbox.len() > MAX_OUTBOX {
            return self.close("the other end stopped reading");
        }
        self.flush();
        self.receive();
        self.check_silence();
    }

    /// Closes a link whose other end has said nothing for too long. Called
    /// after reading: if this program was held up itself, what the other end
    /// sent meanwhile is waiting in the socket.
    fn check_silence(&mut self) {
        let silent = self.silent_for();
        if !self.decoder.greeted() {
            if silent >= self.hello_timeout {
                self.close("the other end did not answer as a link-play game");
            }
        } else if silent >= self.silent_timeout {
            self.close(format!("the other end stopped responding for {} s", silent.as_secs()));
        }
    }

    fn send(&mut self, event: WireEvent) {
        let message = match event {
            WireEvent::Byte(byte) => {
                self.stats.bytes_sent += 1;
                Message::Byte(byte)
            }
            WireEvent::Lines(lines) => {
                self.sent_lines = Some(lines);
                Message::Lines(protocol_lines(lines))
            }
            // For an adapter on a real console at the other end.
            WireEvent::Format(format) => Message::Format(protocol_format(format)),
        };
        self.put(message);
    }

    fn put(&mut self, message: Message) {
        self.outbox.extend_from_slice(encode(message).as_bytes());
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

    /// Reads what the socket has (up to [`MAX_READ`]) and decodes it.
    fn receive(&mut self) {
        let mut buf = [0u8; 4096];
        let mut read = 0;
        while read < MAX_READ && self.closed.is_none() {
            match self.stream.read(&mut buf) {
                Ok(0) => return self.close("the other end disconnected"),
                Ok(n) => {
                    read += n;
                    if self.decoder.greeted() {
                        self.last_heard = Instant::now();
                    }
                    for &byte in &buf[..n] {
                        match self.decoder.push(byte) {
                            Ok(Some(message)) => self.handle(message),
                            Ok(None) => {}
                            Err(e) => return self.close(e.to_string()),
                        }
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
            Message::Byte(byte) => self.inbox.push_back((self.ticks, WireEvent::Byte(byte))),
            Message::Lines(lines) => {
                let lines = Handshake {
                    dtr: lines.dtr,
                    rts: lines.rts,
                };
                self.inbox.push_back((self.ticks, WireEvent::Lines(lines)));
            }
            // An emulated console receives at any rate.
            Message::Format(_) => {}
            Message::Tick => self.ticks += 1,
            Message::Ping(t) => self.ping = Some(t),
            Message::Pong(t) => {
                let ms = self.millis().wrapping_sub(t);
                self.rtt = Some(Duration::from_millis(u64::from(ms)));
            }
            Message::Mode(_) if self.hosting || self.mode.is_some() => {
                self.close("both ends chose the link mode");
            }
            Message::Mode(mode) => self.mode = Some(mode),
        }
    }

    /// Blocks until the other end has sent something or `timeout` passes.
    /// An end waiting in lockstep calls it between steps, so it wakes as
    /// soon as the other end's slice arrives. A plain sleep would depend on
    /// the system's timer: macOS runners stretch a 250 µs sleep to about
    /// 1.5 ms, which slowed a short lockstep delay to about half speed.
    pub fn wait_for_data(&mut self, timeout: Duration) {
        if self.closed.is_some() || timeout.is_zero() {
            return;
        }
        if let Err(e) = self
            .stream
            .set_nonblocking(false)
            .and_then(|()| self.stream.set_read_timeout(Some(timeout)))
        {
            return self.close(format!("waiting failed: {e}"));
        }
        // Returns at once if bytes are waiting or the other end has closed
        // (the next step reads either); otherwise when the timeout passes.
        let _ = self.stream.peek(&mut [0u8; 1]);
        // Everything else here assumes a non-blocking socket.
        if let Err(e) = self.stream.set_nonblocking(true) {
            self.close(format!("waiting failed: {e}"));
        }
    }

    /// Ends the link; the console sees an unplugged cable at the next step.
    pub fn disconnect(&mut self) {
        self.close("disconnected");
    }

    /// Why the link ended, if it has.
    pub fn closed(&self) -> Option<&str> {
        self.closed.as_deref()
    }

    /// The mode the host chose, once this end knows it.
    pub fn mode(&self) -> Option<LinkMode> {
        self.mode
    }

    /// Whether the last step waited for the other end (lockstep).
    pub fn waiting(&self) -> bool {
        self.waiting
    }

    /// How long ago the other end last sent anything. It pings every second,
    /// so more than a few seconds means it is held up or gone.
    pub fn silent_for(&self) -> Duration {
        self.last_heard.elapsed()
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use crate::link::cable::Cable;
    use gc_core::regs;

    fn console() -> Uart {
        console_and_ram().0
    }

    /// A console with both lines high and its UART at 10417 baud 8N1.
    fn console_and_ram() -> (Uart, Vec<u8>) {
        let mut uart = Uart::default();
        let mut ram = vec![0u8; 0x400];
        ram[regs::P3 as usize] = 0x03;
        ram[regs::P3C as usize] = 0xA2;
        ram[regs::TM0C as usize] = 0x80;
        uart.port3_written(&ram);
        ram[regs::URTC as usize] = uart.write(&mut ram, 0x0F, regs::URTC, 0x1C);
        (uart, ram)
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
                link.step(uart, 0);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Two link ends connected over localhost.
    fn pair() -> [NetLink; 2] {
        let mut host = NetHost::listen("127.0.0.1:0", LinkMode::RealTime).unwrap();
        let client = NetLink::new(TcpStream::connect(host.local_addr().unwrap()).unwrap()).unwrap();
        let server = accept(&mut host);
        [client, server]
    }

    /// The link to the peer that has connected to `host` and said hello.
    pub(super) fn accept(host: &mut NetHost) -> NetLink {
        let start = Instant::now();
        loop {
            if let Some(link) = host.accept().unwrap() {
                return link;
            }
            assert!(start.elapsed() < Duration::from_secs(2), "no connection");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A peer that says hello and then nothing.
    pub(super) fn quiet_joiner(host: &NetHost) -> TcpStream {
        let mut stream = TcpStream::connect(host.local_addr().unwrap()).unwrap();
        stream.write_all(&HELLO).unwrap();
        stream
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
        links[1].step(&mut uarts[1], 0);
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
        links[1].step(&mut uarts[1], 0);
        assert_eq!(uarts[1].read_p3(&ram) & 0x0C, 0x0C, "an unplugged cable");
    }

    /// RAM in which P3/P3C drive DTR and RTS from `p3`'s low bits.
    fn port(p3: u8) -> Vec<u8> {
        let mut ram = vec![0u8; 0x400];
        ram[regs::P3 as usize] = p3;
        ram[regs::P3C as usize] = 0xA2;
        ram
    }

    /// What each console received at each exchange: bytes, then the far
    /// lines it reads on P3.
    type Trace = Vec<[(Vec<u8>, u8); 2]>;

    /// Runs `exchanges` exchanges `slice` cycles apart; between them each
    /// console sends bytes and changes its lines by a fixed pseudo-random
    /// script. `exchange(k, now, uarts)` performs exchange `k`.
    fn scripted(
        exchanges: u64,
        slice: u64,
        mut exchange: impl FnMut(u64, &mut [Uart; 2]),
    ) -> Trace {
        let mut uarts = [console(), console()];
        let mut seed = 0x1234_5678u32;
        let mut trace = Trace::new();
        for k in 0..exchanges {
            exchange(k * slice, &mut uarts);
            trace.push(
                [0, 1].map(|i| (uarts[i].take_incoming(), uarts[i].read_p3(&port(3)) & 0x0C)),
            );
            for uart in &mut uarts {
                for _ in 0..3 {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    match seed >> 28 {
                        0..=5 => uart.test_send((seed >> 16) as u8),
                        6..=7 => uart.port3_written(&port((seed >> 20) as u8 & 3)),
                        _ => {}
                    }
                }
            }
        }
        trace
    }

    #[test]
    fn lockstep_over_the_network_is_the_in_process_cable_with_that_delay() {
        let slice = 100;
        for delay in [0u32, 1, 3] {
            let mut cable = Cable::new(slice * u64::from(delay));
            let expected = scripted(300, slice, |now, [a, b]| cable.exchange(now, &mut [a, b]));

            let mut host = NetHost::listen(
                "127.0.0.1:0",
                LinkMode::Lockstep {
                    slice: slice as u32,
                    delay,
                },
            )
            .unwrap();
            let client =
                NetLink::new(TcpStream::connect(host.local_addr().unwrap()).unwrap()).unwrap();
            let start = Instant::now();
            let server = accept(&mut host);
            let mut links = [client, server];
            while links[0].mode().is_none() {
                assert!(start.elapsed() < Duration::from_secs(2), "no mode");
                links[1].poll();
                links[0].poll();
            }
            let got = scripted(300, slice, |now, uarts| {
                let mut done = [false; 2];
                while done != [true; 2] {
                    assert!(start.elapsed() < Duration::from_secs(10), "stuck at {now}");
                    for i in 0..2 {
                        if !done[i] {
                            done[i] = links[i].step(&mut uarts[i], now).is_some();
                        }
                    }
                }
            });
            assert!(got.iter().any(|[a, _]| !a.0.is_empty()), "bytes crossed");
            assert_eq!(got, expected, "delay {delay}");
        }
    }

    #[test]
    fn a_jump_in_cycles_is_not_link_time() {
        let mut host = NetHost::listen(
            "127.0.0.1:0",
            LinkMode::Lockstep {
                slice: 100,
                delay: 2,
            },
        )
        .unwrap();
        let _joiner = quiet_joiner(&host);
        let mut link = accept(&mut host);
        let mut uart = console();
        assert_eq!(link.step(&mut uart, 0), Some(100));
        // A state from ten seconds on is loaded: the next exchange is still
        // a slice of running away, and the wait comes as before.
        let later = 10 * CPU_HZ;
        assert_eq!(link.step(&mut uart, later), Some(later + 100));
        assert_eq!(link.step(&mut uart, later + 100), Some(later + 200));
        assert_eq!(link.step(&mut uart, later + 200), None);
        // Going back (a rewind or reset) is not link time either.
        assert_eq!(link.step(&mut uart, 50), None, "still the same exchange");
    }

    #[test]
    fn a_lockstep_end_waits_for_the_other_and_never_runs_ahead() {
        let mut host = NetHost::listen(
            "127.0.0.1:0",
            LinkMode::Lockstep {
                slice: 100,
                delay: 2,
            },
        )
        .unwrap();
        let _joiner = quiet_joiner(&host);
        let mut link = accept(&mut host);
        let mut uart = console();
        // The other end never runs: two exchanges of slack, then a wait.
        assert_eq!(link.step(&mut uart, 0), Some(100));
        assert_eq!(link.step(&mut uart, 100), Some(200));
        assert_eq!(link.step(&mut uart, 200), None);
        assert!(link.waiting());
        assert_eq!(
            link.step(&mut uart, 200),
            None,
            "still waiting, nothing resent"
        );
        assert_eq!(link.stats().bytes_sent, 0);
    }

    #[test]
    fn waiting_for_data_wakes_when_it_arrives_and_leaves_the_socket_non_blocking() {
        let mut host = NetHost::listen("127.0.0.1:0", LinkMode::RealTime).unwrap();
        let mut joiner = quiet_joiner(&host);
        let mut link = accept(&mut host);
        // Nothing sent: the wait lasts its timeout, and reading after it
        // does not block.
        let start = Instant::now();
        link.wait_for_data(Duration::from_millis(20));
        assert!(
            start.elapsed() >= Duration::from_millis(15),
            "{:?}",
            start.elapsed()
        );
        link.poll();
        assert!(link.closed().is_none());

        // Bytes sent a little later end a long wait.
        let sender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            joiner.write_all(encode(Message::Ping(1)).as_bytes()).unwrap();
            joiner
        });
        let start = Instant::now();
        link.wait_for_data(Duration::from_secs(5));
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
        let _joiner = sender.join().unwrap();
        link.poll();
        link.poll();
        assert!(link.closed().is_none(), "{:?}", link.closed());
    }

    #[test]
    fn the_protocol_counts_the_cores_cycles() {
        assert_eq!(crate::link::protocol::CPU_HZ, CPU_HZ);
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
        // The host knows the mode at once, so it starts the wire log.
        first[1].step(&mut uart, 0);
        first[1].disconnect();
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
    fn a_new_link_gives_the_format_before_the_first_byte() {
        let (mut uart, mut ram) = console_and_ram();
        let mut first = pair();
        first[1].step(&mut uart, 0);
        // Logged while the first link is ending; the next link discards it.
        ram[regs::URTC as usize] = uart.write(&mut ram, 0x0F, regs::URTC, 0x1C);
        first[1].disconnect();
        drop(first);
        let mut host = NetHost::listen("127.0.0.1:0", LinkMode::RealTime).unwrap();
        let mut peer = quiet_joiner(&host);
        let mut link = accept(&mut host);
        link.step(&mut uart, 0);
        uart.test_send(0x5A);
        link.step(&mut uart, 0);
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut decoder = Decoder::default();
        let mut seen = Vec::new();
        let mut buf = [0u8; 64];
        while !seen.iter().any(|m| matches!(m, Message::Byte(_))) {
            let n = peer.read(&mut buf).unwrap();
            assert!(n > 0, "the link closed");
            for &byte in &buf[..n] {
                seen.extend(decoder.push(byte).unwrap());
            }
        }
        let format = seen.iter().position(|m| matches!(m, Message::Format(_)));
        let byte = seen.iter().position(|m| matches!(m, Message::Byte(_)));
        assert!(format.is_some() && format < byte, "{seen:?}");
    }

    #[test]
    fn a_flooding_peer_is_answered_once_per_exchange_and_cut_off_if_it_never_reads() {
        let mut host = NetHost::listen("127.0.0.1:0", LinkMode::RealTime).unwrap();
        let mut flood = quiet_joiner(&host);
        let mut link = accept(&mut host);
        let mut pings = Vec::new();
        for t in 0..20_000u32 {
            pings.extend_from_slice(encode(Message::Ping(t)).as_bytes());
        }
        flood.write_all(&pings).unwrap();
        let mut uart = console();
        for _ in 0..50 {
            link.step(&mut uart, 0);
        }
        assert!(link.closed().is_none());
        assert!(
            link.outbox.len() < 1024,
            "one pong per exchange, not one per ping"
        );
        link.outbox.resize(MAX_OUTBOX + 1, 0);
        link.step(&mut uart, 0);
        assert_eq!(link.closed(), Some("the other end stopped reading"));
    }

    #[test]
    fn a_joining_end_gives_up_on_a_host_that_never_says_hello() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let mut link = NetLink::new(stream).unwrap();
        link.poll();
        assert_eq!(link.closed(), None);
        assert_eq!(link.hello_timeout, SILENT_TIMEOUT, "the host may be busy");
        link.hello_timeout = Duration::ZERO;
        link.poll();
        assert!(link.closed().unwrap().contains("did not answer"));
    }

    #[test]
    fn a_link_ends_when_the_other_end_stops_responding() {
        let mut host = NetHost::listen(
            "127.0.0.1:0",
            LinkMode::Lockstep {
                slice: 100,
                delay: 0,
            },
        )
        .unwrap();
        let mut joiner = quiet_joiner(&host);
        let mut link = accept(&mut host);
        let mut uart = console();
        assert_eq!(link.step(&mut uart, 0), None, "waits for the other end");
        assert_eq!(link.closed(), None);

        // What arrived while this end was held up counts before the limit.
        link.silent_timeout = Duration::from_millis(200);
        std::thread::sleep(Duration::from_millis(250));
        joiner.write_all(encode(Message::Ping(1)).as_bytes()).unwrap();
        link.wait_for_data(Duration::from_secs(2));
        link.poll();
        assert_eq!(link.closed(), None);
        assert!(link.silent_for() < Duration::from_millis(200));

        // Then nothing: the waiting console is let go.
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(link.step(&mut uart, 0), None);
        assert!(link.closed().unwrap().contains("stopped responding"));
        assert!(link.step(&mut uart, 0).is_some(), "an unplugged cable");
    }
}
