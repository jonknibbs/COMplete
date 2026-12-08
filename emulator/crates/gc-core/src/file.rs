//! Reading files the user chooses, with a size limit.
//!
//! A cartridge, patch or record the user opens may be any file, so readers
//! check its size before reading it and never read past their limit, even if
//! the file grows while it is read.

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    /// The file is larger than the reader's limit (`len` is at least `limit + 1`).
    TooLarge { len: u64, limit: u64 },
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Io(e) => write!(f, "{e}"),
            ReadError::TooLarge { len, limit } => {
                write!(f, "file is {len} bytes; the limit is {limit}")
            }
        }
    }
}

impl std::error::Error for ReadError {}

impl From<io::Error> for ReadError {
    fn from(e: io::Error) -> Self {
        ReadError::Io(e)
    }
}

/// Reads all of `path`, refusing a file larger than `limit` bytes.
pub fn read_capped(path: &Path, limit: u64) -> Result<Vec<u8>, ReadError> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    if len > limit {
        return Err(ReadError::TooLarge { len, limit });
    }
    let mut data = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    file.take(limit.saturating_add(1)).read_to_end(&mut data)?;
    let read = data.len() as u64;
    if read > limit {
        return Err(ReadError::TooLarge { len: read, limit });
    }
    Ok(data)
}

/// Reads all of `path` as UTF-8 text, refusing a file larger than `limit`
/// bytes.
pub fn read_text_capped(path: &Path, limit: u64) -> Result<String, ReadError> {
    String::from_utf8(read_capped(path, limit)?)
        .map_err(|e| ReadError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("gc-core-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn reads_up_to_the_limit() {
        let path = temp("exact", &[7; 16]);
        assert_eq!(read_capped(&path, 16).unwrap(), vec![7; 16]);
        assert_eq!(read_capped(&path, u64::MAX).unwrap().len(), 16);
    }

    #[test]
    fn refuses_a_larger_file() {
        let path = temp("over", &[7; 17]);
        assert!(matches!(
            read_capped(&path, 16),
            Err(ReadError::TooLarge { len: 17, limit: 16 })
        ));
        assert!(matches!(read_capped(&path, 0), Err(ReadError::TooLarge { .. })));
    }

    #[test]
    fn text_must_be_utf8() {
        let path = temp("text", b"caf\xC3\xA9");
        assert_eq!(read_text_capped(&path, 16).unwrap(), "caf\u{e9}");
        let path = temp("not-text", &[0xFF, 0xFE, 0x00]);
        assert!(matches!(read_text_capped(&path, 16), Err(ReadError::Io(_))));
    }

    #[test]
    fn missing_file_is_an_io_error() {
        let path = std::env::temp_dir().join("gc-core-file-does-not-exist.bin");
        assert!(matches!(read_capped(&path, 16), Err(ReadError::Io(_))));
    }
}
