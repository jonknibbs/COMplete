//! The link-play wire format: what one end of a network link cable sends
//! the other (`docs/link-play-research.md`, step 3). It carries the events a
//! console puts on the cable ([`WireEvent`]) as they happen; neither end
//! keeps the other's clock. It is small enough for a microcontroller on a
//! real console's link port to speak.
//!
//! Each side first sends [`HELLO`]: the bytes `G C L` and the version. Then
//! every message is one type byte and a fixed-size body:
//!
//! | Type | Body | Meaning |
//! |---|---|---|
//! | `01` | 1 byte | A byte the console started to send |
//! | `02` | 1 byte: bit 0 DTR, bit 1 RTS | The console's handshake lines changed |
//! | `03` | 4 bytes, little-endian | Ping with the sender's milliseconds |
//! | `04` | 4 bytes, little-endian | Pong: the ping's value echoed |
//! | `05` | 1 byte kind, u32 slice, u32 delay (LE) | The host's [`LinkMode`]: kind 0 real time, 1 lockstep |
//! | `06` | none | Lockstep: the end of the sender's next slice |

use gc_core::system::CPU_HZ;
use gc_core::uart::{Handshake, WireEvent};

/// The protocol version this end speaks.
pub const VERSION: u8 = 2;

/// The first bytes each side sends.
pub const HELLO: [u8; 4] = [b'G', b'C', b'L', VERSION];

/// Most bytes a peer may have sent that are not yet decoded. A well-behaved
/// peer never gets near it; a misbehaving one is cut off.
pub const MAX_PENDING: usize = 64 * 1024;

/// Longest lockstep slice, in CPU cycles: one second.
pub const MAX_SLICE: u32 = CPU_HZ as u32;

/// Longest lockstep delay, in CPU cycles: ten seconds.
pub const MAX_DELAY_CYCLES: u64 = 10 * CPU_HZ;

/// How the two ends keep time; the host chooses and sends it first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkMode {
    /// Each end runs on its own clock; the network's latency is the cable's.
    RealTime,
    /// Both ends exchange every `slice` CPU cycles of link time, and each
    /// slice's events reach the other console `delay` slices later, however
    /// long the network takes: an end waits for the other rather than run
    /// ahead. The same as the in-process cable with a delay of
    /// `slice * delay` cycles.
    Lockstep { slice: u32, delay: u32 },
}

impl LinkMode {
    /// Whether the numbers are in range (a slice of 1..=[`MAX_SLICE`]
    /// cycles, a delay of at most [`MAX_DELAY_CYCLES`]).
    pub fn is_valid(self) -> bool {
        match self {
            LinkMode::RealTime => true,
            LinkMode::Lockstep { slice, delay } => {
                (1..=MAX_SLICE).contains(&slice)
                    && u64::from(slice) * u64::from(delay) <= MAX_DELAY_CYCLES
            }
        }
    }
}

/// One message after the hello.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    Event(WireEvent),
    Ping(u32),
    Pong(u32),
    Mode(LinkMode),
    Tick,
}

/// Why the other end's bytes cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    /// The first bytes were not `G C L`: not a link-play peer.
    NotLinkPlay,
    /// A link-play peer speaking another version.
    Version(u8),
    UnknownMessage(u8),
    /// A mode message with an unknown kind or numbers out of range.
    BadMode,
    /// More than [`MAX_PENDING`] undecoded bytes.
    TooMuchData,
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProtocolError::NotLinkPlay => {
                write!(f, "the other end is not a Game.com link-play peer")
            }
            ProtocolError::Version(v) => {
                write!(
                    f,
                    "the other end speaks link-play version {v}; this one speaks {VERSION}"
                )
            }
            ProtocolError::UnknownMessage(t) => write!(f, "unknown link-play message type {t:02X}"),
            ProtocolError::BadMode => write!(f, "the other end asked for a link mode out of range"),
            ProtocolError::TooMuchData => write!(f, "the other end sent more data than expected"),
        }
    }
}

impl std::error::Error for ProtocolError {}

/// Appends `message` to `out`.
pub fn encode(message: Message, out: &mut Vec<u8>) {
    match message {
        Message::Event(WireEvent::Byte(byte)) => out.extend_from_slice(&[0x01, byte]),
        Message::Event(WireEvent::Lines(lines)) => {
            out.extend_from_slice(&[0x02, u8::from(lines.dtr) | u8::from(lines.rts) << 1]);
        }
        Message::Ping(t) => {
            out.push(0x03);
            out.extend_from_slice(&t.to_le_bytes());
        }
        Message::Pong(t) => {
            out.push(0x04);
            out.extend_from_slice(&t.to_le_bytes());
        }
        Message::Mode(mode) => {
            let (kind, slice, delay) = match mode {
                LinkMode::RealTime => (0, 0, 0),
                LinkMode::Lockstep { slice, delay } => (1, slice, delay),
            };
            out.extend_from_slice(&[0x05, kind]);
            out.extend_from_slice(&slice.to_le_bytes());
            out.extend_from_slice(&delay.to_le_bytes());
        }
        Message::Tick => out.push(0x06),
    }
}

/// Turns the other end's bytes, as they arrive in any pieces, into messages.
#[derive(Debug, Default)]
pub struct Decoder {
    pending: Vec<u8>,
    hello_seen: bool,
}

impl Decoder {
    /// Adds received bytes and returns every message now complete. After an
    /// error the link should be closed: the rest of the stream is not read.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Message>, ProtocolError> {
        if self.pending.len().saturating_add(bytes.len()) > MAX_PENDING {
            return Err(ProtocolError::TooMuchData);
        }
        self.pending.extend_from_slice(bytes);
        let mut at = 0;
        if !self.hello_seen {
            let Some(hello) = self.pending.get(..HELLO.len()) else {
                return match self.pending.iter().zip(&HELLO).all(|(a, b)| a == b) {
                    true => Ok(Vec::new()),
                    false => Err(ProtocolError::NotLinkPlay),
                };
            };
            if hello[..3] != HELLO[..3] {
                return Err(ProtocolError::NotLinkPlay);
            }
            if hello[3] != VERSION {
                return Err(ProtocolError::Version(hello[3]));
            }
            self.hello_seen = true;
            at = HELLO.len();
        }
        let mut messages = Vec::new();
        while let Some(&kind) = self.pending.get(at) {
            let len = match kind {
                0x06 => 0,
                0x01 | 0x02 => 1,
                0x03 | 0x04 => 4,
                0x05 => 9,
                other => return Err(ProtocolError::UnknownMessage(other)),
            };
            let Some(body) = self.pending.get(at + 1..at + 1 + len) else {
                break;
            };
            messages.push(match kind {
                0x01 => Message::Event(WireEvent::Byte(body[0])),
                0x02 => Message::Event(WireEvent::Lines(Handshake {
                    dtr: body[0] & 1 != 0,
                    rts: body[0] & 2 != 0,
                })),
                0x03 => Message::Ping(le32(body)),
                0x04 => Message::Pong(le32(body)),
                0x05 => Message::Mode(mode(body)?),
                _ => Message::Tick,
            });
            at += 1 + len;
        }
        self.pending.drain(..at);
        Ok(messages)
    }
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// A mode message's body: the kind, then the slice and delay.
fn mode(body: &[u8]) -> Result<LinkMode, ProtocolError> {
    let mode = match body[0] {
        0 => LinkMode::RealTime,
        1 => LinkMode::Lockstep {
            slice: le32(&body[1..5]),
            delay: le32(&body[5..9]),
        },
        _ => return Err(ProtocolError::BadMode),
    };
    if mode.is_valid() {
        Ok(mode)
    } else {
        Err(ProtocolError::BadMode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_kinds() -> Vec<Message> {
        vec![
            Message::Event(WireEvent::Byte(0xA5)),
            Message::Event(WireEvent::Lines(Handshake {
                dtr: false,
                rts: true,
            })),
            Message::Ping(0x1234_5678),
            Message::Pong(7),
            Message::Mode(LinkMode::RealTime),
            Message::Mode(LinkMode::Lockstep {
                slice: 512,
                delay: 300,
            }),
            Message::Tick,
        ]
    }

    #[test]
    fn messages_survive_any_split() {
        let mut stream = HELLO.to_vec();
        for m in all_kinds() {
            encode(m, &mut stream);
        }
        for cut in 0..=stream.len() {
            let mut decoder = Decoder::default();
            let mut got = decoder.push(&stream[..cut]).unwrap();
            got.extend(decoder.push(&stream[cut..]).unwrap());
            assert_eq!(got, all_kinds(), "split at {cut}");
        }
        let mut decoder = Decoder::default();
        let one_by_one: Vec<_> = stream
            .iter()
            .flat_map(|b| decoder.push(&[*b]).unwrap())
            .collect();
        assert_eq!(one_by_one, all_kinds());
    }

    #[test]
    fn corrupt_streams_are_refused() {
        assert_eq!(
            Decoder::default().push(b"GET /"),
            Err(ProtocolError::NotLinkPlay)
        );
        assert_eq!(
            Decoder::default().push(b"X"),
            Err(ProtocolError::NotLinkPlay)
        );
        assert_eq!(
            Decoder::default().push(b"GCL\x09"),
            Err(ProtocolError::Version(9))
        );
        let mut d = Decoder::default();
        assert_eq!(d.push(b"GC"), Ok(Vec::new()), "a partial hello waits");
        assert_eq!(
            d.push(b"L\x02\x7F"),
            Err(ProtocolError::UnknownMessage(0x7F))
        );
        let mut d = Decoder::default();
        assert_eq!(d.push(&HELLO).unwrap(), Vec::new());
        assert_eq!(
            d.push(&[0x03, 1, 2]).unwrap(),
            Vec::new(),
            "a truncated ping waits"
        );
        for body in [
            [2, 0, 2, 0, 0, 0, 0, 0, 0],             // unknown kind
            [1, 0, 0, 0, 0, 1, 0, 0, 0],             // a zero slice
            [1, 0, 2, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF], // a delay of hours
        ] {
            let mut d = Decoder::default();
            let mut stream = HELLO.to_vec();
            stream.push(0x05);
            stream.extend_from_slice(&body);
            assert_eq!(d.push(&stream), Err(ProtocolError::BadMode), "{body:?}");
        }
        let flood = vec![0x03; MAX_PENDING + 1];
        assert_eq!(
            Decoder::default().push(&flood),
            Err(ProtocolError::TooMuchData)
        );
    }
}
