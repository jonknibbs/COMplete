//! Release version numbers (`major.minor.patch`), as in Cargo.toml and the
//! changelog's headings, and their order.

use std::fmt;

/// Longest version text accepted; longer text is not a version.
const MAX_LEN: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    /// This build's version.
    pub(crate) fn current() -> Self {
        Self::parse(crate::about::VERSION).expect("Cargo.toml version is major.minor.patch")
    }

    /// Reads `major.minor.patch`: three decimal numbers, no sign, leading
    /// zeros, suffix or spaces. Anything else is `None`.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        if text.len() > MAX_LEN {
            return None;
        }
        let mut parts = text.split('.');
        let mut number = || {
            let part = parts.next()?;
            let digits_only = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
            if !digits_only || (part.len() > 1 && part.starts_with('0')) {
                return None;
            }
            part.parse().ok()
        };
        let version = Self {
            major: number()?,
            minor: number()?,
            patch: number()?,
        };
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(major: u32, minor: u32, patch: u32) -> Version {
        Version {
            major,
            minor,
            patch,
        }
    }

    #[test]
    fn reads_and_writes_major_minor_patch() {
        assert_eq!(Version::parse("0.2.3"), Some(v(0, 2, 3)));
        assert_eq!(Version::parse("10.0.12"), Some(v(10, 0, 12)));
        assert_eq!(v(1, 20, 3).to_string(), "1.20.3");
        assert_eq!(Version::current().to_string(), crate::about::VERSION);
    }

    #[test]
    fn refuses_anything_else() {
        for text in [
            "",
            "0",
            "0.2",
            "0.2.",
            ".2.3",
            "0.2.3.4",
            "0..3",
            "v0.2.3",
            "0.2.3-beta",
            " 0.2.3",
            "0.2.3\n",
            "+1.2.3",
            "01.2.3",
            "0.2.x",
            "0.2.٣",
            "99999999999.0.0",
            "1.2.3333333333333333333333333333333333",
        ] {
            assert_eq!(Version::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn orders_by_number_not_text() {
        assert!(v(0, 2, 10) > v(0, 2, 9));
        assert!(v(0, 10, 0) > v(0, 9, 99));
        assert!(v(1, 0, 0) > v(0, 99, 99));
    }
}
