//! The big-endian fields of the high-refresh enhancements' save-state
//! sections (Batman and Robin, Williams, Robotron): one reader and writer
//! so every section checks its bytes the same way.

/// Reads fields off the front of a section; each returns `None` when the
/// bytes run out or hold a value the field cannot have.
pub(crate) struct Reader<'a>(pub(crate) &'a [u8]);

impl Reader<'_> {
    pub(crate) fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|[b]| b)
    }

    pub(crate) fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_be_bytes)
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_be_bytes)
    }

    pub(crate) fn i32(&mut self) -> Option<i32> {
        self.take().map(i32::from_be_bytes)
    }

    pub(crate) fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_be_bytes)
    }

    /// A byte that is 0 or 1.
    pub(crate) fn flag(&mut self) -> Option<bool> {
        match self.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// As [`put_option`] writes it; an absent value must be 0.
    pub(crate) fn option(&mut self) -> Option<Option<u64>> {
        let present = self.flag()?;
        let value = self.u64()?;
        match (present, value) {
            (false, 0) => Some(None),
            (true, value) => Some(Some(value)),
            (false, _) => None,
        }
    }
}

/// A presence flag, then the value (0 when absent).
pub(crate) fn put_option(w: &mut Vec<u8>, value: Option<u64>) {
    w.push(u8::from(value.is_some()));
    w.extend_from_slice(&value.unwrap_or(0).to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_round_trip_and_bad_bytes_are_refused() {
        let mut w = Vec::new();
        put_option(&mut w, Some(7));
        put_option(&mut w, None);
        w.extend_from_slice(&0x1234u16.to_be_bytes());
        let mut r = Reader(&w);
        assert_eq!(r.option(), Some(Some(7)));
        assert_eq!(r.option(), Some(None));
        assert_eq!(r.u16(), Some(0x1234));
        assert_eq!(r.u8(), None, "out of bytes");
        assert_eq!(Reader(&[2]).flag(), None);
        assert_eq!(
            Reader(&[0, 0, 0, 0, 0, 0, 0, 0, 1]).option(),
            None,
            "absent but not 0"
        );
    }
}
