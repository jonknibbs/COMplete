//! The PC end of the Tiger Web Link cable, played by the emulator.
//!
//! Tiger Web Link (header name `PCConnect`) waits on its LINKING... screen for
//! commands from a PC over the link-port [`Uart`]. The PC sends a command
//! byte and its complement, then any payload and a checksum; the cart answers
//! the next command number and its complement:
//!
//! | Command | Payload sent                    | Reply                        |
//! |---------|---------------------------------|------------------------------|
//! | 01 FE   | -                               | 02 FD (link established)     |
//! | 03 FC   | -                               | 04 FB (link terminated)      |
//! | 05 FA   | -                               | 06 F9, 640 bytes, checksum   |
//! | 07 F8   | name, 01, checksum              | 08 F7, 64 bytes, checksum    |
//! | 09 F6   | 64-byte record, checksum        | 0C F3 (record overwritten)   |
//! | 0B F4   | text, 01, checksum              | 0C F3 (message shown)        |
//!
//! Errors are 0A F5 (no record with that name) and 0F F0 (payload missing or
//! checksum wrong). A payload checksum is the complement of 0xFF plus the
//! payload's byte sum; a reply checksum is the complement of the sum of every
//! reply byte before it.
//!
//! The records are the BIOS high-score table at 0xFC60-0xFEDF: ten 64-byte
//! entries, in use when bytes 0-1 (the cartridge ID) are non-zero, named by
//! bytes 3-14 (ended by 01). 07 and 09 find a record by that name; 09 can
//! only replace an existing record.
//!
//! Two quirks of the cart shape the driver:
//! - After a command's handler finishes, it reads the next command without
//!   waiting: payload bytes must already be buffered. The cart's 80-byte
//!   receive buffer limits a text message to [`MAX_TEXT`] characters.
//! - The cart keeps the count of commands it accepts in the byte it also uses
//!   as the receive checksum. Only 01 is accepted until the link is
//!   established, and a payload can leave the count too low for the next
//!   command; the driver tracks the count and sends 01 again when needed.

use std::collections::VecDeque;

use gc_core::uart::Uart;

pub const RECORD_SIZE: usize = 64;
pub const RECORD_COUNT: usize = 10;
/// Longest record name the cart reads (bytes 3-13, before the 01).
pub const MAX_NAME: usize = 11;
/// Longest text message the cart receives intact (three 26-column lines).
pub const MAX_TEXT: usize = 75;
/// Frames without a reply byte before a command is given up.
pub const REPLY_TIMEOUT_FRAMES: u32 = 120;

/// One 64-byte entry of the BIOS high-score table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record(pub [u8; RECORD_SIZE]);

impl Record {
    pub fn in_use(&self) -> bool {
        self.0[0] | self.0[1] != 0
    }

    /// The cartridge ID the BIOS files the record under.
    pub fn id(&self) -> u16 {
        u16::from_be_bytes([self.0[0], self.0[1]])
    }

    /// The name 07 and 09 look the record up by: bytes 3 onwards, up to the
    /// 01 that ends it.
    pub fn name_bytes(&self) -> &[u8] {
        let field = &self.0[3..3 + MAX_NAME + 1];
        let end = field.iter().position(|&b| b == 0x01).unwrap_or(field.len());
        &field[..end]
    }

    /// The name with anything unprintable shown as `.`.
    pub fn name(&self) -> String {
        printable(self.name_bytes())
    }
}

/// Bytes as ASCII text, unprintable bytes shown as `.`.
pub fn printable(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| {
            if (0x20..0x7F).contains(&b) {
                b as char
            } else {
                '.'
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Hello,
    Hangup,
    List,
    /// Fetch the record with this name.
    Get(Vec<u8>),
    /// Replace the record that has the same name.
    Overwrite(Record),
    /// Show a text message on the Game.com.
    Text(Vec<u8>),
}

impl Command {
    /// Position in the cart's command table (the cart accepts the first
    /// `count` entries).
    fn index(&self) -> u8 {
        match self {
            Command::Hello => 0,
            Command::Hangup => 1,
            Command::List => 2,
            Command::Get(_) => 3,
            Command::Overwrite(_) => 4,
            Command::Text(_) => 5,
        }
    }

    fn code(&self) -> u8 {
        self.index() * 2 + 1
    }

    /// First reply byte on success (09 answers 0C, not 0A, which means
    /// "not found").
    fn success_code(&self) -> u8 {
        match self {
            Command::Overwrite(_) => 0x0C,
            command => command.code() + 1,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Command::Hello => "hello".into(),
            Command::Hangup => "hang up".into(),
            Command::List => "list records".into(),
            Command::Get(name) => format!("get record \"{}\"", printable(name)),
            Command::Overwrite(record) => format!("overwrite record \"{}\"", record.name()),
            Command::Text(text) => format!("text message \"{}\"", printable(text)),
        }
    }

    /// Bytes after the command pair that the cart adds into its receive
    /// checksum, if any.
    fn payload(&self) -> Option<Vec<u8>> {
        match self {
            Command::Get(name) | Command::Text(name) => {
                let mut bytes = name.clone();
                bytes.push(0x01);
                Some(bytes)
            }
            Command::Overwrite(record) => Some(record.0.to_vec()),
            _ => None,
        }
    }

    /// The bytes the PC sends.
    pub fn packet(&self) -> Vec<u8> {
        let code = self.code();
        let mut bytes = vec![code, !code];
        if let Some(payload) = self.payload() {
            bytes.extend_from_slice(&payload);
            bytes.push(!receive_sum(&payload));
        }
        bytes
    }

    /// Checks a command before it is queued.
    pub fn validate(&self) -> Result<(), String> {
        let check_text = |bytes: &[u8], max: usize, what: &str| {
            if bytes.is_empty() {
                Err(format!("The {what} is empty"))
            } else if bytes.len() > max {
                Err(format!("The {what} is longer than {max} characters"))
            } else if bytes.contains(&0x01) {
                Err(format!("The {what} cannot contain byte 01"))
            } else {
                Ok(())
            }
        };
        match self {
            Command::Get(name) => check_text(name, MAX_NAME, "record name"),
            Command::Text(text) => check_text(text, MAX_TEXT, "message"),
            Command::Overwrite(record) if !record.in_use() => {
                Err("The record is empty (cartridge ID 0000)".into())
            }
            Command::Overwrite(record) => check_text(record.name_bytes(), MAX_NAME, "record name"),
            _ => Ok(()),
        }
    }

    /// Reply length on success.
    fn reply_len(&self) -> usize {
        match self {
            Command::List => 2 + RECORD_SIZE * RECORD_COUNT + 1,
            Command::Get(_) => 2 + RECORD_SIZE + 1,
            _ => 2,
        }
    }

    /// The command count the cart holds after accepting this command.
    fn count_after(&self) -> u8 {
        match self {
            Command::Hello => 6,
            Command::Hangup => 1,
            command => command.payload().map_or(0xFF, |p| receive_sum(&p)),
        }
    }
}

/// The cart's receive checksum after `payload`: 0xFF plus the byte sum.
fn receive_sum(payload: &[u8]) -> u8 {
    payload.iter().fold(0xFF, |sum: u8, &b| sum.wrapping_add(b))
}

/// What a finished command produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Connected,
    Disconnected,
    Records(Vec<Record>),
    Record(Record),
    Overwritten,
    TextShown,
    /// 0A F5: no record has that name.
    NotFound,
    /// 0F F0: the cart did not get the whole payload or its checksum was wrong.
    TransferError,
    /// The reply's checksum did not match its bytes.
    BadChecksum,
    /// The cart did not answer (not on the LINKING... screen?).
    NoReply,
    /// A reply this driver does not recognise.
    Unexpected(Vec<u8>),
}

impl Outcome {
    pub fn is_error(&self) -> bool {
        matches!(
            self,
            Outcome::NotFound
                | Outcome::TransferError
                | Outcome::BadChecksum
                | Outcome::NoReply
                | Outcome::Unexpected(_)
        )
    }

    pub fn describe(&self) -> String {
        match self {
            Outcome::Connected => "Link established".into(),
            Outcome::Disconnected => "Link terminated".into(),
            Outcome::Records(records) => format!(
                "Received the record list ({} in use)",
                records.iter().filter(|r| r.in_use()).count()
            ),
            Outcome::Record(record) => format!("Received record \"{}\"", record.name()),
            Outcome::Overwritten => "Record overwritten".into(),
            Outcome::TextShown => "Message shown".into(),
            Outcome::NotFound => "No record with that name (0A F5)".into(),
            Outcome::TransferError => "The cart reported a transfer error (0F F0)".into(),
            Outcome::BadChecksum => "The reply's checksum is wrong".into(),
            Outcome::NoReply => "No reply; is Tiger Web Link on its LINKING... screen?".into(),
            Outcome::Unexpected(bytes) => {
                format!("Unexpected reply {}", gc_core::hex::spaced(bytes))
            }
        }
    }
}

/// A line of the traffic log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogEntry {
    /// Bytes the PC sent, with what they were.
    Sent(String, Vec<u8>),
    /// Bytes the Game.com sent.
    Received(Vec<u8>),
    /// A finished command.
    Finished(Outcome),
}

const LOG_LIMIT: usize = 200;

#[derive(Debug, Clone)]
struct InFlight {
    command: Command,
    reply: Vec<u8>,
    idle_frames: u32,
}

/// The emulated PC: queue [`Command`]s, call [`WebLinkPc::exchange`] after
/// each emulated frame and collect [`Outcome`]s (or drive it as a
/// [`LinkPeer`](crate::link::LinkPeer) and take them from
/// [`WebLinkPc::take_finished`]).
#[derive(Debug, Clone, Default)]
pub struct WebLinkPc {
    queue: VecDeque<Command>,
    in_flight: Option<InFlight>,
    /// Commands the cart accepts (its table prefix length; 0 means all), if
    /// known.
    accepts: Option<u8>,
    connected: bool,
    log: VecDeque<LogEntry>,
    /// Outcomes of frames run as a [`LinkPeer`](crate::link::LinkPeer), not yet taken.
    pub(crate) finished: Vec<Outcome>,
}

impl WebLinkPc {
    /// Queues a command; it is sent once earlier commands have finished.
    pub fn queue(&mut self, command: Command) -> Result<(), String> {
        command.validate()?;
        self.queue.push_back(command);
        Ok(())
    }

    /// A command is queued or waiting for its reply.
    pub fn busy(&self) -> bool {
        self.in_flight.is_some() || !self.queue.is_empty()
    }

    /// The command waiting for its reply, if any.
    pub fn current(&self) -> Option<&Command> {
        self.in_flight.as_ref().map(|f| &f.command)
    }

    /// The cart has answered the hello and not hung up since.
    pub fn connected(&self) -> bool {
        self.connected
    }

    pub fn log(&self) -> impl Iterator<Item = &LogEntry> {
        self.log.iter()
    }

    pub fn clear_log(&mut self) {
        self.log.clear();
    }

    /// The cable was pulled (or the machine rewound): drops queued and
    /// in-flight commands and forgets the cart's state.
    pub fn unplug(&mut self) {
        self.queue.clear();
        self.in_flight = None;
        self.accepts = None;
        self.connected = false;
    }

    fn push_log(&mut self, entry: LogEntry) {
        if self.log.len() == LOG_LIMIT {
            self.log.pop_front();
        }
        self.log.push_back(entry);
    }

    /// Outcomes finished since the last call, from frames run as a
    /// [`LinkPeer`](crate::link::LinkPeer).
    pub fn take_finished(&mut self) -> Vec<Outcome> {
        std::mem::take(&mut self.finished)
    }

    /// Exchanges bytes for one emulated frame; returns the commands that
    /// finished.
    pub fn exchange(&mut self, uart: &mut Uart) -> Vec<Outcome> {
        let mut outcomes = Vec::new();
        let received = uart.take_sent();
        if !received.is_empty() {
            self.push_log(LogEntry::Received(received.clone()));
        }
        match &mut self.in_flight {
            Some(flight) => {
                if received.is_empty() {
                    flight.idle_frames += 1;
                } else {
                    flight.idle_frames = 0;
                    flight.reply.extend_from_slice(&received);
                }
                if let Some(outcome) = self.check_reply() {
                    self.finish(outcome, &mut outcomes);
                }
            }
            None if !received.is_empty() => {
                outcomes.push(Outcome::Unexpected(received.clone()));
                self.push_log(LogEntry::Finished(Outcome::Unexpected(received)));
            }
            None => {}
        }
        if self.in_flight.is_none() {
            self.start_next(uart);
        }
        outcomes
    }

    fn start_next(&mut self, uart: &mut Uart) {
        let Some(command) = self.queue.pop_front() else {
            return;
        };
        let accepted = |count: u8| count == 0 || command.index() < count;
        let command = if command != Command::Hello && !self.accepts.is_some_and(accepted) {
            // The cart would ignore this command, and then read its payload as
            // commands: establish the link (again) first.
            self.queue.push_front(command);
            Command::Hello
        } else {
            command
        };
        let packet = command.packet();
        uart.send_to_console(&packet);
        self.push_log(LogEntry::Sent(command.label(), packet));
        self.in_flight = Some(InFlight {
            command,
            reply: Vec::new(),
            idle_frames: 0,
        });
    }

    /// The finished command's outcome, or `None` while the reply is still coming.
    fn check_reply(&self) -> Option<Outcome> {
        let flight = self.in_flight.as_ref()?;
        let reply = &flight.reply;
        let code = flight.command.success_code();
        match reply.get(..2) {
            Some([0x0A, 0xF5]) => return Some(Outcome::NotFound),
            Some([0x0F, 0xF0]) => return Some(Outcome::TransferError),
            Some(head) if head != [code, !code] => {
                return Some(Outcome::Unexpected(reply.clone()));
            }
            _ => {}
        }
        if reply.len() < flight.command.reply_len() {
            return (flight.idle_frames >= REPLY_TIMEOUT_FRAMES).then_some(if reply.is_empty() {
                Outcome::NoReply
            } else {
                Outcome::Unexpected(reply.clone())
            });
        }
        // Parse only the expected length: bytes past it (a misbehaving or
        // homebrew cart) must not shift the checksum or overflow the record.
        let reply = &reply[..flight.command.reply_len()];
        let (body, checksum) = reply.split_at(reply.len() - 1);
        let checked = || {
            let sum = body.iter().fold(0u8, |s, &b| s.wrapping_add(b));
            !sum == checksum[0]
        };
        Some(match &flight.command {
            Command::Hello => Outcome::Connected,
            Command::Hangup => Outcome::Disconnected,
            Command::Overwrite(_) => Outcome::Overwritten,
            Command::Text(_) => Outcome::TextShown,
            Command::List if !checked() => Outcome::BadChecksum,
            Command::List => Outcome::Records(
                body[2..]
                    .as_chunks::<RECORD_SIZE>()
                    .0
                    .iter()
                    .map(|&chunk| Record(chunk))
                    .collect(),
            ),
            Command::Get(_) if !checked() => Outcome::BadChecksum,
            Command::Get(_) => Outcome::Record(Record(
                body[2..].try_into().expect("reply holds one record"),
            )),
        })
    }

    fn finish(&mut self, outcome: Outcome, outcomes: &mut Vec<Outcome>) {
        let flight = self.in_flight.take().expect("a command was in flight");
        self.accepts = match &outcome {
            // The cart received the payload in full; only the lookup failed.
            Outcome::NotFound => Some(flight.command.count_after()),
            outcome if outcome.is_error() => None,
            _ => Some(flight.command.count_after()),
        };
        match &outcome {
            Outcome::Connected => self.connected = true,
            Outcome::Disconnected => self.connected = false,
            Outcome::NoReply => {
                self.connected = false;
                // Whatever was queued behind it would also go unanswered.
                self.queue.clear();
            }
            _ => {}
        }
        self.push_log(LogEntry::Finished(outcome.clone()));
        outcomes.push(outcome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_carry_the_cart_checksum() {
        assert_eq!(Command::Hello.packet(), [0x01, 0xFE]);
        assert_eq!(Command::List.packet(), [0x05, 0xFA]);
        // "HELLO FROM THE PC!" was accepted by the cart with checksum 62.
        let text = Command::Text(b"HELLO FROM THE PC!".to_vec()).packet();
        assert_eq!(&text[..2], [0x0B, 0xF4]);
        assert_eq!(text[text.len() - 2..], [0x01, 0x62]);
    }

    #[test]
    fn validates_lengths_and_terminators() {
        assert!(Command::Text(vec![b'A'; MAX_TEXT]).validate().is_ok());
        assert!(Command::Text(vec![b'A'; MAX_TEXT + 1]).validate().is_err());
        assert!(Command::Text(b"a\x01b".to_vec()).validate().is_err());
        assert!(Command::Get(Vec::new()).validate().is_err());
        assert!(
            Command::Overwrite(Record([0; RECORD_SIZE]))
                .validate()
                .is_err()
        );
    }

    #[test]
    fn record_name_stops_at_its_terminator() {
        let mut bytes = [0; RECORD_SIZE];
        bytes[0] = 0x12;
        bytes[3..9].copy_from_slice(b"SONIC\x01");
        let record = Record(bytes);
        assert!(record.in_use());
        assert_eq!(record.id(), 0x1200);
        assert_eq!(record.name(), "SONIC");
    }

    #[test]
    fn sends_hello_first_and_again_when_the_cart_would_refuse() {
        let mut pc = WebLinkPc::default();
        let mut uart = Uart::default();
        pc.queue(Command::List).unwrap();
        pc.exchange(&mut uart);
        assert_eq!(pc.current(), Some(&Command::Hello));
        assert!(pc.busy());
        assert!(
            pc.log()
                .any(|e| matches!(e, LogEntry::Sent(_, b) if b == &[0x01, 0xFE]))
        );

        // A payload that leaves the cart accepting 3 commands blocks Get (index 3).
        pc.accepts = Some(3);
        pc.in_flight = None;
        pc.queue.clear();
        pc.queue(Command::Get(b"X".to_vec())).unwrap();
        pc.exchange(&mut uart);
        assert_eq!(pc.current(), Some(&Command::Hello));
    }

    #[test]
    fn bytes_past_the_expected_reply_are_ignored() {
        for command in [Command::Get(b"SONIC".to_vec()), Command::List] {
            let code = command.success_code();
            let len = command.reply_len();
            let mut reply = vec![code, !code];
            reply.resize(len - 1, 0x20);
            let sum = reply.iter().fold(0u8, |s, &b| s.wrapping_add(b));
            reply.push(!sum);
            reply.extend([0x55; 70]);
            let pc = WebLinkPc {
                in_flight: Some(InFlight {
                    command,
                    reply,
                    idle_frames: 0,
                }),
                ..WebLinkPc::default()
            };
            let outcome = pc.check_reply().expect("reply is complete");
            assert!(
                matches!(outcome, Outcome::Record(_) | Outcome::Records(_)),
                "{outcome:?}"
            );
        }
    }

    #[test]
    fn times_out_without_a_reply() {
        let mut pc = WebLinkPc::default();
        let mut uart = Uart::default();
        pc.queue(Command::Hello).unwrap();
        pc.queue(Command::List).unwrap();
        let mut outcomes = Vec::new();
        for _ in 0..=REPLY_TIMEOUT_FRAMES {
            outcomes.extend(pc.exchange(&mut uart));
        }
        assert_eq!(outcomes, [Outcome::NoReply]);
        assert!(!pc.busy());
    }
}
