//! The link-play wire format: what one end of a network link cable sends
//! the other (`docs/link-play-research.md` section 5.1). It carries the
//! events a console puts on the cable as they happen; in real time neither
//! end keeps the other's clock. It is small enough for a microcontroller on
//! a real console's link port.
//!
//! Each side first sends [`HELLO`]: the bytes `G C L` and the version. Then
//! every message is one type byte and a fixed-size body:
//!
//! | Type | Body | Meaning |
//! |---|---|---|
//! | `01` | 1 byte | A byte the console started to send |
//! | `02` | 1 byte: bit 0 DTR, bit 1 RTS | The console's handshake lines changed |
//! | `03` | u32 LE | Ping with the sender's milliseconds |
//! | `04` | u32 LE | Pong: the ping's value echoed |
//! | `05` | u8 kind, u32 slice, u32 delay (LE) | The host's [`LinkMode`]: kind 0 real time, 1 lockstep |
//! | `06` | none | Lockstep: the end of the sender's next slice |
//! | `07` | u32 baud (LE), u8: bit 0 parity, bit 1 odd, bit 2 two stop bits | The console's UART [`Format`] |

/// The protocol version this end speaks.
pub const VERSION: u8 = 3;

/// The first bytes each side sends.
pub const HELLO: [u8; 4] = [b'G', b'C', b'L', VERSION];

/// The Game.com CPU clock: lockstep slices and delays count its cycles.
pub const CPU_HZ: u64 = 5_529_600;

/// Longest lockstep slice, in CPU cycles: one second.
pub const MAX_SLICE: u32 = CPU_HZ as u32;

/// Longest lockstep delay, in CPU cycles: ten seconds.
pub const MAX_DELAY_CYCLES: u64 = 10 * CPU_HZ;

/// Fastest rate a [`Format`] may give. The Game.com's fastest is far below.
pub const MAX_BAUD: u32 = 1_000_000;

/// Longest encoded message: the type byte and the mode's body.
pub const MAX_MESSAGE: usize = 10;

/// Levels of a console's two handshake outputs (`true` is high).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lines {
    /// P3.0; the other console reads it on P3.2 (CTS).
    pub dtr: bool,
    /// P3.1; the other console reads it on P3.3 (DSR).
    pub rts: bool,
}

impl Default for Lines {
    /// Both high: an undriven pin, or no cable.
    fn default() -> Self {
        Lines {
            dtr: true,
            rts: true,
        }
    }
}

/// Parity of a UART frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parity {
    None,
    Even,
    Odd,
}

/// How a console frames its bytes (always 8 data bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// Bits per second, rounded.
    pub baud: u32,
    pub parity: Parity,
    pub two_stop: bool,
}

/// How the two ends keep time; the host chooses and sends it first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkMode {
    /// Each end runs on its own clock; the network's latency is the cable's.
    RealTime,
    /// Both ends exchange every `slice` CPU cycles of link time, and each
    /// slice's events reach the other console `delay` slices later, however
    /// long the network takes: an end waits for the other rather than run
    /// ahead. Only emulators can do this; a real console cannot wait.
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
    Byte(u8),
    Lines(Lines),
    Ping(u32),
    Pong(u32),
    Mode(LinkMode),
    Tick,
    Format(Format),
}

/// Why the other end's bytes cannot be read. The link should be closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolError {
    /// The first bytes were not `G C L`: not a link-play peer.
    NotLinkPlay,
    /// A link-play peer speaking another version.
    Version(u8),
    UnknownMessage(u8),
    /// A mode message with an unknown kind or numbers out of range.
    BadMode,
    /// A format message with unknown bits or a rate out of range.
    BadFormat,
}

impl core::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ProtocolError::NotLinkPlay => {
                write!(f, "the other end is not a Game.com link-play peer")
            }
            ProtocolError::Version(v) => write!(
                f,
                "the other end speaks link-play version {v}; this one speaks {VERSION}"
            ),
            ProtocolError::UnknownMessage(t) => write!(f, "unknown link-play message type {t:02X}"),
            ProtocolError::BadMode => write!(f, "the other end asked for a link mode out of range"),
            ProtocolError::BadFormat => write!(f, "the other end sent a UART format out of range"),
        }
    }
}

impl core::error::Error for ProtocolError {}

/// An encoded message.
#[derive(Debug, Clone, Copy)]
pub struct Encoded {
    bytes: [u8; MAX_MESSAGE],
    len: usize,
}

impl Encoded {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// The bytes of `message`.
pub fn encode(message: Message) -> Encoded {
    let mut out = Encoded {
        bytes: [0; MAX_MESSAGE],
        len: 0,
    };
    let mut put = |bytes: &[u8]| {
        out.bytes[out.len..out.len + bytes.len()].copy_from_slice(bytes);
        out.len += bytes.len();
    };
    match message {
        Message::Byte(byte) => put(&[0x01, byte]),
        Message::Lines(lines) => put(&[0x02, u8::from(lines.dtr) | u8::from(lines.rts) << 1]),
        Message::Ping(t) => {
            put(&[0x03]);
            put(&t.to_le_bytes());
        }
        Message::Pong(t) => {
            put(&[0x04]);
            put(&t.to_le_bytes());
        }
        Message::Mode(mode) => {
            let (kind, slice, delay) = match mode {
                LinkMode::RealTime => (0, 0, 0),
                LinkMode::Lockstep { slice, delay } => (1, slice, delay),
            };
            put(&[0x05, kind]);
            put(&slice.to_le_bytes());
            put(&delay.to_le_bytes());
        }
        Message::Tick => put(&[0x06]),
        Message::Format(format) => {
            put(&[0x07]);
            put(&format.baud.to_le_bytes());
            let parity = match format.parity {
                Parity::None => 0,
                Parity::Even => 1,
                Parity::Odd => 3,
            };
            put(&[parity | u8::from(format.two_stop) << 2]);
        }
    }
    out
}

/// The body length of a message type.
fn body_len(kind: u8) -> Result<usize, ProtocolError> {
    match kind {
        0x06 => Ok(0),
        0x01 | 0x02 => Ok(1),
        0x03 | 0x04 => Ok(4),
        0x07 => Ok(5),
        0x05 => Ok(9),
        other => Err(ProtocolError::UnknownMessage(other)),
    }
}

/// Turns the other end's bytes, one at a time, into messages. It holds at
/// most one message, so it needs no allocation and no limit.
#[derive(Debug, Default)]
pub struct Decoder {
    /// Bytes of the hello seen so far.
    hello: usize,
    message: [u8; MAX_MESSAGE],
    len: usize,
}

impl Decoder {
    /// Whether the other end's whole [`HELLO`] has arrived: it is a
    /// link-play peer of this version.
    pub fn greeted(&self) -> bool {
        self.hello == HELLO.len()
    }

    /// Takes the next received byte; returns the message it completes. After
    /// an error the link should be closed: the rest of the stream is not read.
    pub fn push(&mut self, byte: u8) -> Result<Option<Message>, ProtocolError> {
        if self.hello < HELLO.len() {
            if self.hello == HELLO.len() - 1 && byte != VERSION {
                return Err(ProtocolError::Version(byte));
            }
            if self.hello < HELLO.len() - 1 && byte != HELLO[self.hello] {
                return Err(ProtocolError::NotLinkPlay);
            }
            self.hello += 1;
            return Ok(None);
        }
        let need = 1 + body_len(if self.len == 0 { byte } else { self.message[0] })?;
        self.message[self.len] = byte;
        self.len += 1;
        if self.len < need {
            return Ok(None);
        }
        self.len = 0;
        parse(&self.message[..need]).map(Some)
    }
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// A whole message: its type byte and body.
fn parse(message: &[u8]) -> Result<Message, ProtocolError> {
    let body = &message[1..];
    Ok(match message[0] {
        0x01 => Message::Byte(body[0]),
        0x02 => Message::Lines(Lines {
            dtr: body[0] & 1 != 0,
            rts: body[0] & 2 != 0,
        }),
        0x03 => Message::Ping(le32(body)),
        0x04 => Message::Pong(le32(body)),
        0x05 => Message::Mode(mode(body)?),
        0x07 => Message::Format(format(body)?),
        _ => Message::Tick,
    })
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

/// A format message's body: the rate, then the framing bits.
fn format(body: &[u8]) -> Result<Format, ProtocolError> {
    let baud = le32(body);
    let bits = body[4];
    let parity = match bits & 3 {
        0 => Parity::None,
        1 => Parity::Even,
        3 => Parity::Odd,
        _ => return Err(ProtocolError::BadFormat),
    };
    if bits & !7 != 0 || !(1..=MAX_BAUD).contains(&baud) {
        return Err(ProtocolError::BadFormat);
    }
    Ok(Format {
        baud,
        parity,
        two_stop: bits & 4 != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn all_kinds() -> Vec<Message> {
        std::vec![
            Message::Byte(0xA5),
            Message::Lines(Lines {
                dtr: false,
                rts: true,
            }),
            Message::Ping(0x1234_5678),
            Message::Pong(7),
            Message::Mode(LinkMode::RealTime),
            Message::Mode(LinkMode::Lockstep {
                slice: 512,
                delay: 300,
            }),
            Message::Tick,
            Message::Format(Format {
                baud: 9766,
                parity: Parity::Odd,
                two_stop: true,
            }),
            Message::Format(Format {
                baud: 1200,
                parity: Parity::None,
                two_stop: false,
            }),
        ]
    }

    /// Every message in `bytes`, or the first error.
    fn decode(decoder: &mut Decoder, bytes: &[u8]) -> Result<Vec<Message>, ProtocolError> {
        let mut out = Vec::new();
        for &byte in bytes {
            out.extend(decoder.push(byte)?);
        }
        Ok(out)
    }

    #[test]
    fn messages_survive_any_split() {
        let mut stream = HELLO.to_vec();
        for m in all_kinds() {
            stream.extend_from_slice(encode(m).as_bytes());
        }
        for cut in 0..=stream.len() {
            let mut decoder = Decoder::default();
            let mut got = decode(&mut decoder, &stream[..cut]).unwrap();
            got.extend(decode(&mut decoder, &stream[cut..]).unwrap());
            assert_eq!(got, all_kinds(), "split at {cut}");
        }
    }

    #[test]
    fn corrupt_streams_are_refused() {
        let refused = |bytes: &[u8]| decode(&mut Decoder::default(), bytes).unwrap_err();
        assert_eq!(refused(b"GET /"), ProtocolError::NotLinkPlay);
        assert_eq!(refused(b"X"), ProtocolError::NotLinkPlay);
        assert_eq!(refused(b"GCL\x09"), ProtocolError::Version(9));
        let mut d = Decoder::default();
        assert_eq!(
            decode(&mut d, b"GC"),
            Ok(Vec::new()),
            "a partial hello waits"
        );
        assert_eq!(
            decode(&mut d, &[b'L', VERSION, 0x7F]),
            Err(ProtocolError::UnknownMessage(0x7F))
        );
        let mut d = Decoder::default();
        assert_eq!(decode(&mut d, &HELLO), Ok(Vec::new()));
        assert_eq!(
            decode(&mut d, &[0x03, 1, 2]),
            Ok(Vec::new()),
            "a truncated ping waits"
        );
        for body in [
            [2, 0, 2, 0, 0, 0, 0, 0, 0],             // unknown kind
            [1, 0, 0, 0, 0, 1, 0, 0, 0],             // a zero slice
            [1, 0, 2, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF], // a delay of hours
        ] {
            let mut stream = HELLO.to_vec();
            stream.push(0x05);
            stream.extend_from_slice(&body);
            assert_eq!(refused(&stream), ProtocolError::BadMode, "{body:?}");
        }
        for body in [
            [0x80, 0x25, 0, 0, 2],    // parity bits 10
            [0x80, 0x25, 0, 0, 8],    // an unknown bit
            [0, 0, 0, 0, 0],          // zero baud
            [0xFF, 0xFF, 0xFF, 0, 0], // 16M baud
        ] {
            let mut stream = HELLO.to_vec();
            stream.push(0x07);
            stream.extend_from_slice(&body);
            assert_eq!(refused(&stream), ProtocolError::BadFormat, "{body:?}");
        }
    }
}
