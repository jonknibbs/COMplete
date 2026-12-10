//! A Hayes-compatible modem on the link port, played by the emulator.
//!
//! The Game.com Internet cartridge (header `INTERNET`) is a dial-up ANSI
//! terminal. It drives an external modem over the link-port [`Uart`] with
//! plain AT commands, in lower case:
//!
//! - `atz\r`, then about half a second later `atdt<number>\r` (it does not
//!   wait for the `OK`);
//! - once connected, everything typed goes down the line and everything
//!   received is shown on an 80x24 terminal (about 32x18 of it visible);
//! - to hang up, `+++`, about 1.5 s of silence, then `ath\r`.
//!
//! The cart never reads the result codes itself (its matcher for
//! `CONNECT 9600/ARQ` is unused), so they are only shown on the terminal,
//! as on a real modem with echo and verbose results on.
//!
//! The far end of a call is a [`Remote`]: the built-in mock service
//! ([`crate::link::online_service::MockService`]) or anything else that answers a
//! number. The modem keeps no reference to it; it is passed to each
//! [`Modem::frame`], so the modem itself stays plain data.

use std::collections::VecDeque;

use gc_core::uart::Uart;

/// Rate reported in the `CONNECT` result (the cart offers 2400, 4800 and
/// 9600; the link itself runs at whatever rate the cart set up).
pub const CONNECT_RATE: &str = "9600/ARQ";
/// Frames from the dial command to the far end answering (ringing and the
/// carrier handshake).
pub const DIAL_FRAMES: u32 = 150;
/// Silence, in frames, needed after `+++` (and before it) for the escape to
/// command mode.
pub const ESCAPE_GUARD_FRAMES: u32 = 30;
/// Bytes kept queued in the UART ahead of the console. The UART delivers them
/// at the console's baud rate; the rest wait in the modem.
const FEED_AHEAD: usize = 32;
/// Longest command line the modem keeps.
const COMMAND_LIMIT: usize = 64;
const LOG_LIMIT: usize = 400;
/// The most bytes merged into one log entry; more data starts a new entry,
/// so a one-way stream cannot grow the log without bound.
const LOG_ENTRY_BYTES: usize = 4096;

/// The far end of a call.
pub trait Remote {
    /// The modem dialled `number`: whether the remote answers.
    fn answer(&mut self, number: &str) -> bool;
    /// A byte the Game.com sent during the call.
    fn receive(&mut self, byte: u8);
    /// Appends what the remote sends to `out`; returns true when the remote
    /// has hung up (after `out`).
    fn poll(&mut self, out: &mut Vec<u8>) -> bool;
    /// The modem hung up.
    fn hang_up(&mut self);
}

/// The state of the phone line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    OnHook,
    Dialing {
        number: String,
        frames_left: u32,
    },
    /// Connected; data passes through.
    Online {
        number: String,
    },
    /// Connected, but in command mode after `+++` (`ATO` goes back online).
    Escaped {
        number: String,
    },
}

impl Line {
    /// The number of a call in progress.
    pub fn call(&self) -> Option<&str> {
        match self {
            Line::Online { number } | Line::Escaped { number } => Some(number),
            _ => None,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Line::OnHook => "On hook".into(),
            Line::Dialing { number, .. } => format!("Dialling {number}..."),
            Line::Online { number } => format!("Connected to {number}"),
            Line::Escaped { number } => format!("Connected to {number} (command mode)"),
        }
    }
}

/// A line of the modem's log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogEntry {
    /// A command line the Game.com sent (without the CR).
    Command(String),
    /// A result code the modem answered.
    Result(String),
    /// Data the Game.com sent down the line.
    FromConsole(Vec<u8>),
    /// Data the remote sent to the Game.com.
    ToConsole(Vec<u8>),
}

#[derive(Debug, Clone)]
pub struct Modem {
    line: Line,
    echo: bool,
    /// The command line being typed (command mode).
    command: Vec<u8>,
    /// Bytes for the console not yet handed to the UART.
    to_console: VecDeque<u8>,
    /// `+` bytes held back online: the start of a possible escape.
    held_plus: u8,
    /// Frames since the console last sent a byte.
    idle_frames: u32,
    log: VecDeque<LogEntry>,
}

impl Default for Modem {
    fn default() -> Self {
        Modem {
            line: Line::OnHook,
            echo: true,
            command: Vec::new(),
            to_console: VecDeque::new(),
            held_plus: 0,
            idle_frames: ESCAPE_GUARD_FRAMES,
            log: VecDeque::new(),
        }
    }
}

impl Modem {
    pub fn line(&self) -> &Line {
        &self.line
    }

    pub fn log(&self) -> impl Iterator<Item = &LogEntry> {
        self.log.iter()
    }

    pub fn clear_log(&mut self) {
        self.log.clear();
    }

    /// The modem was unplugged or the machine reset: drops any call without
    /// telling the console, and forgets the command line and queued bytes.
    pub fn unplug(&mut self, remote: &mut dyn Remote) {
        if self.line.call().is_some() {
            remote.hang_up();
        }
        let log = std::mem::take(&mut self.log);
        *self = Modem {
            log,
            ..Modem::default()
        };
    }

    /// Hangs up from the modem's side (the carrier is lost): the console sees
    /// `NO CARRIER`.
    pub fn hang_up(&mut self, remote: &mut dyn Remote) {
        if self.line.call().is_some() {
            remote.hang_up();
            self.line = Line::OnHook;
            self.result("NO CARRIER");
        } else if matches!(self.line, Line::Dialing { .. }) {
            self.line = Line::OnHook;
            self.result("NO CARRIER");
        }
    }

    /// Exchanges bytes for one emulated frame: `from_console` is what the
    /// console transmitted during it (taken from the UART by the caller).
    pub fn frame(&mut self, from_console: &[u8], uart: &mut Uart, remote: &mut dyn Remote) {
        let quiet_before = self.idle_frames;
        for (i, &byte) in from_console.iter().enumerate() {
            let quiet = if i == 0 { quiet_before } else { 0 };
            self.console_byte(byte, quiet, remote);
        }
        if from_console.is_empty() {
            self.idle_frames = self.idle_frames.saturating_add(1);
        } else {
            self.idle_frames = 0;
        }

        if let Line::Online { number } = &self.line
            && self.held_plus == 3
            && self.idle_frames >= ESCAPE_GUARD_FRAMES
        {
            self.line = Line::Escaped {
                number: number.clone(),
            };
            self.held_plus = 0;
            self.result("OK");
        }

        if let Line::Dialing {
            number,
            frames_left,
        } = &mut self.line
        {
            *frames_left = frames_left.saturating_sub(1);
            if *frames_left == 0 {
                let number = std::mem::take(number);
                if remote.answer(&number) {
                    self.line = Line::Online { number };
                    self.result(&format!("CONNECT {CONNECT_RATE}"));
                } else {
                    self.line = Line::OnHook;
                    self.result("NO CARRIER");
                }
            }
        }

        if self.line.call().is_some() {
            let mut out = Vec::new();
            let hung_up = remote.poll(&mut out);
            // In command mode a real modem buffers what arrives; the mock
            // service only speaks when spoken to, so dropping it is enough.
            if matches!(self.line, Line::Online { .. }) && !out.is_empty() {
                self.log_data(LogEntry::ToConsole(out.clone()));
                self.to_console.extend(out);
            }
            if hung_up {
                self.line = Line::OnHook;
                self.held_plus = 0;
                self.result("NO CARRIER");
            }
        }

        while uart.pending_to_console() < FEED_AHEAD {
            let Some(byte) = self.to_console.pop_front() else {
                break;
            };
            uart.send_to_console(&[byte]);
        }
    }

    /// `quiet` is how many frames passed before this byte with nothing sent.
    fn console_byte(&mut self, byte: u8, quiet: u32, remote: &mut dyn Remote) {
        match &self.line {
            Line::Online { .. } => self.online_byte(byte, quiet, remote),
            Line::Dialing { .. } => {
                // Any key aborts a dial.
                self.line = Line::OnHook;
                self.result("NO CARRIER");
            }
            Line::OnHook | Line::Escaped { .. } => self.command_byte(byte, remote),
        }
    }

    fn online_byte(&mut self, byte: u8, quiet: u32, remote: &mut dyn Remote) {
        if byte == b'+' && self.held_plus < 3 {
            let starts = self.held_plus == 0 && quiet >= ESCAPE_GUARD_FRAMES;
            if starts || self.held_plus > 0 {
                self.held_plus += 1;
                return;
            }
        }
        let held = std::mem::take(&mut self.held_plus);
        let mut data = vec![b'+'; held as usize];
        data.push(byte);
        for &b in &data {
            remote.receive(b);
        }
        self.log_data(LogEntry::FromConsole(data));
    }

    fn command_byte(&mut self, byte: u8, remote: &mut dyn Remote) {
        if self.echo {
            self.to_console.push_back(byte);
        }
        match byte {
            b'\r' => {
                let line = std::mem::take(&mut self.command);
                let text: String = String::from_utf8_lossy(&line).into_owned();
                self.execute(&text, remote);
            }
            b'\n' => {}
            0x08 | 0x7F => {
                self.command.pop();
            }
            _ if self.command.len() < COMMAND_LIMIT => self.command.push(byte),
            _ => {}
        }
    }

    /// Runs one command line. Lines that do not start with `AT` are ignored,
    /// as a real modem ignores anything before the attention prefix.
    fn execute(&mut self, text: &str, remote: &mut dyn Remote) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        self.push_log(LogEntry::Command(trimmed.to_owned()));
        let upper: Vec<char> = trimmed
            .to_ascii_uppercase()
            .chars()
            .filter(|c| *c != ' ')
            .collect();
        if upper.len() < 2 || upper[0] != 'A' || upper[1] != 'T' {
            return;
        }
        let mut chars = upper[2..].iter().copied().peekable();
        while let Some(c) = chars.next() {
            match c {
                'D' => {
                    if self.line.call().is_some() {
                        self.result("ERROR");
                        return;
                    }
                    let number: String = chars
                        .by_ref()
                        .filter(|c| c.is_ascii_digit() || *c == '*' || *c == '#')
                        .collect();
                    if number.is_empty() {
                        self.result("NO CARRIER");
                        return;
                    }
                    self.line = Line::Dialing {
                        number,
                        frames_left: DIAL_FRAMES,
                    };
                    // The result comes when the far end answers.
                    return;
                }
                'Z' => {
                    number_of(&mut chars);
                    if self.line.call().is_some() {
                        remote.hang_up();
                        self.line = Line::OnHook;
                    }
                    self.echo = true;
                }
                'E' => self.echo = number_of(&mut chars) != 0,
                'H' => {
                    number_of(&mut chars);
                    if self.line.call().is_some() {
                        remote.hang_up();
                        self.line = Line::OnHook;
                    }
                }
                'O' => {
                    number_of(&mut chars);
                    match &self.line {
                        Line::Escaped { number } => {
                            self.line = Line::Online {
                                number: number.clone(),
                            };
                            self.result(&format!("CONNECT {CONNECT_RATE}"));
                        }
                        _ => self.result("NO CARRIER"),
                    }
                    return;
                }
                'A' => {
                    // Answer: nobody is calling the Game.com.
                    self.result("NO CARRIER");
                    return;
                }
                'S' => {
                    number_of(&mut chars);
                    match chars.peek() {
                        Some('=') => {
                            chars.next();
                            number_of(&mut chars);
                        }
                        Some('?') => {
                            chars.next();
                            self.reply("000");
                        }
                        _ => {}
                    }
                }
                '&' | '\\' | '%' | '+' => {
                    chars.next();
                    number_of(&mut chars);
                }
                c if c.is_ascii_alphabetic() => {
                    number_of(&mut chars);
                }
                _ => {
                    self.result("ERROR");
                    return;
                }
            }
        }
        self.result("OK");
    }

    /// Sends a verbose result code (`\r\nTEXT\r\n`) and logs it.
    fn result(&mut self, text: &str) {
        self.push_log(LogEntry::Result(text.to_owned()));
        self.reply(text);
    }

    fn reply(&mut self, text: &str) {
        self.to_console.extend(b"\r\n");
        self.to_console.extend(text.as_bytes());
        self.to_console.extend(b"\r\n");
    }

    /// Logs data, merged into the previous entry when it went the same way.
    fn log_data(&mut self, entry: LogEntry) {
        match (self.log.back_mut(), entry) {
            (Some(LogEntry::FromConsole(prev)), LogEntry::FromConsole(new))
            | (Some(LogEntry::ToConsole(prev)), LogEntry::ToConsole(new))
                if prev.len() + new.len() <= LOG_ENTRY_BYTES =>
            {
                prev.extend(new);
            }
            (_, entry) => self.push_log(entry),
        }
    }

    fn push_log(&mut self, entry: LogEntry) {
        if self.log.len() == LOG_LIMIT {
            self.log.pop_front();
        }
        self.log.push_back(entry);
    }
}

/// Reads a decimal parameter (0 when absent).
fn number_of(chars: &mut std::iter::Peekable<impl Iterator<Item = char>>) -> u32 {
    let mut n = 0u32;
    while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
        n = n.saturating_mul(10).saturating_add(d);
        chars.next();
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A remote that answers numbers starting with 1 and echoes in capitals.
    #[derive(Default)]
    struct Echo {
        out: Vec<u8>,
        hang_up_after: Option<u8>,
        hung_up: bool,
        answered: Option<String>,
    }

    impl Remote for Echo {
        fn answer(&mut self, number: &str) -> bool {
            self.answered = Some(number.to_owned());
            number.starts_with('1')
        }
        fn receive(&mut self, byte: u8) {
            self.out.push(byte.to_ascii_uppercase());
            if self.hang_up_after == Some(byte) {
                self.hung_up = true;
            }
        }
        fn poll(&mut self, out: &mut Vec<u8>) -> bool {
            out.append(&mut self.out);
            self.hung_up
        }
        fn hang_up(&mut self) {
            self.hung_up = true;
        }
    }

    /// Runs frames and returns everything the console was sent.
    fn run(modem: &mut Modem, uart: &mut Uart, remote: &mut Echo, input: &[u8], frames: u32) {
        modem.frame(input, uart, remote);
        for _ in 1..frames {
            modem.frame(&[], uart, remote);
        }
    }

    /// Everything sent towards the console so far (UART queue, then modem).
    fn drain(modem: &mut Modem, uart: &mut Uart) -> String {
        let mut bytes = uart.take_incoming();
        bytes.extend(modem.to_console.drain(..));
        String::from_utf8_lossy(&bytes).into_owned()
    }

    #[test]
    fn answers_at_commands_with_echo_and_ok() {
        let (mut modem, mut uart, mut remote) =
            (Modem::default(), Uart::default(), Echo::default());
        modem.frame(b"atz\r", &mut uart, &mut remote);
        assert_eq!(drain(&mut modem, &mut uart), "atz\r\r\nOK\r\n");
        // E0 turns echo off after its own line has been echoed.
        modem.frame(b"ATE0 S0=0 &C1\r", &mut uart, &mut remote);
        assert_eq!(drain(&mut modem, &mut uart), "ATE0 S0=0 &C1\r\r\nOK\r\n");
        modem.frame(b"at!\r", &mut uart, &mut remote);
        assert_eq!(drain(&mut modem, &mut uart), "\r\nERROR\r\n");
        modem.frame(b"hello\r", &mut uart, &mut remote);
        assert_eq!(drain(&mut modem, &mut uart), "");
    }

    #[test]
    fn dials_connects_and_passes_data() {
        let (mut modem, mut uart, mut remote) =
            (Modem::default(), Uart::default(), Echo::default());
        run(
            &mut modem,
            &mut uart,
            &mut remote,
            b"atdt 1-555\r",
            DIAL_FRAMES - 1,
        );
        assert!(matches!(modem.line(), Line::Dialing { .. }));
        modem.frame(&[], &mut uart, &mut remote);
        assert_eq!(remote.answered.as_deref(), Some("1555"));
        assert_eq!(
            modem.line(),
            &Line::Online {
                number: "1555".into()
            }
        );
        modem.frame(b"hi", &mut uart, &mut remote);
        assert!(
            modem
                .log()
                .any(|e| e == &LogEntry::ToConsole(b"HI".to_vec()))
        );
        assert!(
            modem
                .log()
                .any(|e| e == &LogEntry::Result("CONNECT 9600/ARQ".into()))
        );
    }

    #[test]
    fn unanswered_dial_is_no_carrier() {
        let (mut modem, mut uart, mut remote) =
            (Modem::default(), Uart::default(), Echo::default());
        run(
            &mut modem,
            &mut uart,
            &mut remote,
            b"ATDT555\r",
            DIAL_FRAMES,
        );
        assert_eq!(modem.line(), &Line::OnHook);
        assert!(
            modem
                .log()
                .any(|e| e == &LogEntry::Result("NO CARRIER".into()))
        );
    }

    fn online() -> (Modem, Uart, Echo) {
        let (mut modem, mut uart, mut remote) =
            (Modem::default(), Uart::default(), Echo::default());
        run(
            &mut modem,
            &mut uart,
            &mut remote,
            b"ATDT1\r",
            DIAL_FRAMES + ESCAPE_GUARD_FRAMES,
        );
        (modem, uart, remote)
    }

    #[test]
    fn escape_needs_guard_time_then_ath_hangs_up() {
        let (mut modem, mut uart, mut remote) = online();
        // Inside text, +++ passes through.
        run(
            &mut modem,
            &mut uart,
            &mut remote,
            b"a+++",
            ESCAPE_GUARD_FRAMES + 1,
        );
        assert!(matches!(modem.line(), Line::Online { .. }));
        // Held pluses are released by the next byte.
        modem.frame(b"b", &mut uart, &mut remote);
        let sent: Vec<u8> = modem
            .log()
            .filter_map(|e| match e {
                LogEntry::FromConsole(d) => Some(d.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(sent, b"a+++b");
        // After silence, +++ and silence escape.
        run(&mut modem, &mut uart, &mut remote, &[], ESCAPE_GUARD_FRAMES);
        modem.frame(b"+", &mut uart, &mut remote);
        modem.frame(b"+", &mut uart, &mut remote);
        run(
            &mut modem,
            &mut uart,
            &mut remote,
            b"+",
            ESCAPE_GUARD_FRAMES + 1,
        );
        assert!(matches!(modem.line(), Line::Escaped { .. }));
        modem.frame(b"ath\r", &mut uart, &mut remote);
        assert_eq!(modem.line(), &Line::OnHook);
        assert!(remote.hung_up);
    }

    #[test]
    fn remote_hang_up_is_no_carrier() {
        let (mut modem, mut uart, mut remote) = online();
        remote.hang_up_after = Some(b'q');
        modem.frame(b"q", &mut uart, &mut remote);
        assert_eq!(modem.line(), &Line::OnHook);
        assert_eq!(
            modem.log().last(),
            Some(&LogEntry::Result("NO CARRIER".into()))
        );
    }

    #[test]
    fn feeds_the_uart_a_little_at_a_time() {
        let (mut modem, mut uart, mut remote) = online();
        let big = vec![b'x'; 200];
        modem.frame(&big, &mut uart, &mut remote);
        assert_eq!(uart.pending_to_console(), FEED_AHEAD);
        assert!(modem.to_console.len() > 100);
    }
}
