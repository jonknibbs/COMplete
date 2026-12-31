//! Small CRC-32 (IEEE 802.3, reflected, poly 0xEDB88320) used to identify ROM images.

/// `TABLES[0]` is the usual byte table. `TABLES[k][b]` is the CRC of byte `b`
/// followed by `k` zero bytes, which lets eight bytes be taken in at once
/// ("slicing by 8"): several times faster on a 2 MiB cartridge image.
const fn make_tables() -> [[u32; 256]; 8] {
    let mut tables = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        tables[0][i] = c;
        i += 1;
    }
    let mut k = 1;
    while k < 8 {
        let mut i = 0;
        while i < 256 {
            let before = tables[k - 1][i];
            tables[k][i] = tables[0][(before & 0xFF) as usize] ^ (before >> 8);
            i += 1;
        }
        k += 1;
    }
    tables
}

static TABLES: [[u32; 256]; 8] = make_tables();

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = Crc32::default();
    crc.update(data);
    crc.finish()
}

/// A CRC-32 of data that arrives in pieces.
#[derive(Clone, Copy, Debug)]
pub struct Crc32(u32);

impl Default for Crc32 {
    fn default() -> Self {
        Crc32(0xFFFF_FFFF)
    }
}

impl Crc32 {
    pub fn update(&mut self, data: &[u8]) {
        let (eights, rest) = data.as_chunks::<8>();
        for &[a, b, c, d, e, f, g, h] in eights {
            let low = self.0 ^ u32::from_le_bytes([a, b, c, d]);
            self.0 = TABLES[7][(low & 0xFF) as usize]
                ^ TABLES[6][(low >> 8 & 0xFF) as usize]
                ^ TABLES[5][(low >> 16 & 0xFF) as usize]
                ^ TABLES[4][(low >> 24) as usize]
                ^ TABLES[3][usize::from(e)]
                ^ TABLES[2][usize::from(f)]
                ^ TABLES[1][usize::from(g)]
                ^ TABLES[0][usize::from(h)];
        }
        for &b in rest {
            self.0 = TABLES[0][((self.0 ^ b as u32) & 0xFF) as usize] ^ (self.0 >> 8);
        }
    }

    /// The CRC of everything so far.
    pub fn finish(self) -> u32 {
        self.0 ^ 0xFFFF_FFFF
    }
}

#[cfg(test)]
mod tests {
    use super::{Crc32, crc32};

    #[test]
    fn known_vectors() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    /// Eight bytes at a time gives what one byte at a time gives, for every
    /// length around the eights and wherever the pieces are cut.
    #[test]
    fn eight_at_a_time_matches_one_at_a_time() {
        let mut seed = 0x2545_F491_u32;
        let data: Vec<u8> = (0..300)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed >> 8) as u8
            })
            .collect();
        let by_byte = |bytes: &[u8]| {
            let mut crc = Crc32::default();
            bytes.iter().for_each(|b| crc.update(&[*b]));
            crc.finish()
        };
        for len in 0..data.len() {
            assert_eq!(crc32(&data[..len]), by_byte(&data[..len]), "length {len}");
            let mut cut = Crc32::default();
            cut.update(&data[..len / 3]);
            cut.update(&data[len / 3..len]);
            assert_eq!(cut.finish(), by_byte(&data[..len]), "length {len}, cut");
        }
    }

    #[test]
    fn pieces_give_the_crc_of_the_whole() {
        let mut crc = Crc32::default();
        assert_eq!(crc.finish(), 0);
        crc.update(b"1234");
        crc.update(b"");
        crc.update(b"56789");
        assert_eq!(crc.finish(), 0xCBF4_3926);
    }
}
