//! The pack text format: reading, parsing and writing it.

use super::*;

impl ColourPack {
    /// Reads and parses a pack file, refusing one over [`MAX_PACK_FILE`].
    pub fn read_file(path: &std::path::Path) -> Result<Self, gc_core::file::ReadError> {
        let text = gc_core::file::read_text_capped(path, MAX_PACK_FILE)?;
        Self::parse(&text).map_err(|e| {
            gc_core::file::ReadError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        })
    }

    /// Parses the text format; errors name the offending line.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines().enumerate().map(|(i, l)| (i + 1, l.trim_end()));
        let mut pack = Self::default();
        let mut seen_header = false;
        let mut seen_cart = false;
        while let Some((line_no, line)) = lines.next() {
            let line = line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let err = |msg: &str| format!("line {line_no}: {msg}");
            if !seen_header {
                if line != FORMAT_HEADER {
                    return Err(err(&format!("expected '{FORMAT_HEADER}'")));
                }
                seen_header = true;
                continue;
            }
            let (keyword, rest) = line.split_once(' ').unwrap_or((line, ""));
            let words: Vec<&str> = rest.split_whitespace().collect();
            match keyword {
                "cart" => {
                    let [crc, size] = words[..] else {
                        return Err(err("expected 'cart <crc> <size>'"));
                    };
                    pack.cart_crc =
                        u32::from_str_radix(crc, 16).map_err(|_| err("bad cartridge CRC"))?;
                    pack.cart_size = usize::from_str_radix(size, 16)
                        .ok()
                        .filter(|size| gc_core::cart::VALID_SIZES.contains(size))
                        .ok_or_else(|| err("bad cartridge size"))?;
                    seen_cart = true;
                }
                "name" => pack.name = rest.trim().to_owned(),
                "ramp" => {
                    let [index, name, colours @ ..] = &words[..] else {
                        return Err(err("expected 'ramp <index> <name> <5 colours>'"));
                    };
                    let index = single_char(index)
                        .and_then(ramp_index)
                        .ok_or_else(|| err("ramp index must be one of 1-9, A-Z, a-z"))?;
                    if colours.len() != 5 {
                        return Err(err("a ramp needs exactly 5 colours"));
                    }
                    let mut ramp = Ramp {
                        name: (*name).to_owned(),
                        colours: [[0; 3]; 5],
                    };
                    for (slot, text) in ramp.colours.iter_mut().zip(colours) {
                        *slot = parse_rgb(text).ok_or_else(|| err("colours are 'r,g,b' 0-255"))?;
                    }
                    pack.ramps.insert(index, ramp);
                }
                "region" => {
                    let [source, start, stride, width, height] = words[..] else {
                        return Err(err(
                            "expected 'region <source> <offset[.pixel]> <stride> <width> <height>'",
                        ));
                    };
                    let source = PackSource::parse(source)
                        .filter(|&s| s != PackSource::Internal)
                        .ok_or_else(|| err("region source must be cart or kernel"))?;
                    let (offset, first) = match start.split_once('.') {
                        Some((o, p)) => (o, p.parse::<usize>().ok().filter(|&p| p < 4)),
                        None => (start, Some(0)),
                    };
                    let offset =
                        usize::from_str_radix(offset, 16).map_err(|_| err("bad offset"))?;
                    let first = first.ok_or_else(|| err("pixel after '.' must be 0-3"))?;
                    let number = |text: &str| text.parse::<usize>().map_err(|_| err("bad number"));
                    let (stride, width, height) =
                        (number(stride)?, number(width)?, number(height)?);
                    let limit = pack.source_size(source);
                    if offset >= limit {
                        return Err(err(&format!("offset outside the {}", source.name())));
                    }
                    let start_pixel = offset * 4 + first;
                    for y in 0..height {
                        let (row_no, row) = lines
                            .next()
                            .ok_or_else(|| err(&format!("region needs {height} rows")))?;
                        let row = row.trim();
                        if row.chars().count() > width {
                            return Err(format!("line {row_no}: row is wider than {width}"));
                        }
                        for (x, c) in row.chars().enumerate() {
                            if c == '.' {
                                continue;
                            }
                            let ramp = ramp_index(c).ok_or_else(|| {
                                format!("line {row_no}: '{c}' is not '.' or a ramp index")
                            })?;
                            let p = y
                                .checked_mul(stride)
                                .and_then(|row| row.checked_mul(4))
                                .and_then(|row| row.checked_add(start_pixel + x))
                                .unwrap_or(usize::MAX);
                            if p / 4 >= limit {
                                return Err(format!(
                                    "line {row_no}: pixel outside the {}",
                                    source.name()
                                ));
                            }
                            // Later regions win where they overlap.
                            let size = pack.source_size(source);
                            pack.pixels.set(source, p, Some(ramp), size);
                        }
                    }
                }
                "group" => {
                    let [name, shades] = words[..] else {
                        return Err(err("expected 'group <name> <4 shades>'"));
                    };
                    if shades.chars().count() != 4 {
                        return Err(err("group shades are 4 characters, '.' or a ramp index"));
                    }
                    let mut group = Group {
                        name: name.to_owned(),
                        ..Group::default()
                    };
                    for (slot, c) in group.shades.iter_mut().zip(shades.chars()) {
                        if c != '.' {
                            *slot = Some(ramp_index(c).ok_or_else(|| {
                                err(&format!("'{c}' is not '.' or a ramp index"))
                            })?);
                        }
                    }
                    pack.groups.push(group);
                }
                "cel" => {
                    let [source, start, width, height] = words[..] else {
                        return Err(err(
                            "expected 'cel <source> <offset[.pixel]> <width> <height>'",
                        ));
                    };
                    let source = PackSource::parse(source)
                        .filter(|&s| s != PackSource::Internal)
                        .ok_or_else(|| err("cel source must be cart or kernel"))?;
                    let (offset, first) = match start.split_once('.') {
                        Some((o, p)) => (o, p.parse::<usize>().ok().filter(|&p| p < 4)),
                        None => (start, Some(0)),
                    };
                    let offset =
                        usize::from_str_radix(offset, 16).map_err(|_| err("bad offset"))?;
                    let first = first.ok_or_else(|| err("pixel after '.' must be 0-3"))?;
                    if offset >= pack.source_size(source) {
                        return Err(err(&format!("offset outside the {}", source.name())));
                    }
                    let number = |text: &str| text.parse::<u16>().map_err(|_| err("bad number"));
                    let cel = Cel {
                        source,
                        start: offset * 4 + first,
                        width: number(width)?,
                        height: number(height)?,
                    };
                    if !cel.fits(pack.source_size(source)) {
                        return Err(err(
                            "cel must be non-empty, inside the source and within one sheet row",
                        ));
                    }
                    pack.groups
                        .last_mut()
                        .ok_or_else(|| err("'cel' must follow a 'group' line"))?
                        .cels
                        .push(cel);
                }
                "writer" => {
                    let [source, offset, ramp] = words[..] else {
                        return Err(err("expected 'writer <source> <offset> <ramp>'"));
                    };
                    let source = PackSource::parse(source)
                        .ok_or_else(|| err("writer source must be cart, kernel or internal"))?;
                    let offset = usize::from_str_radix(offset, 16)
                        .ok()
                        .filter(|&offset| offset < pack.source_size(source))
                        .ok_or_else(|| err("bad offset"))?;
                    let ramp = single_char(ramp)
                        .and_then(ramp_index)
                        .ok_or_else(|| err("bad ramp index"))?;
                    pack.writers.insert(writer_key(source, offset), ramp);
                }
                _ => return Err(err(&format!("unknown keyword '{keyword}'"))),
            }
        }
        if !seen_header {
            return Err(format!("missing '{FORMAT_HEADER}' header"));
        }
        if !seen_cart {
            return Err("missing 'cart <crc> <size>' line".to_owned());
        }
        if let Some(r) = pack
            .pixels
            .used()
            .chain(pack.writers.values().copied())
            .chain(
                pack.groups
                    .iter()
                    .flat_map(|g| g.shades.iter().flatten().copied()),
            )
            .find(|r| !pack.ramps.contains_key(r))
        {
            return Err(format!("ramp '{}' is used but not defined", ramp_char(r)));
        }
        Ok(pack)
    }

    /// Bytes in `source` for this pack's cartridge.
    pub fn source_size(&self, source: PackSource) -> usize {
        match source {
            PackSource::Cart => self.cart_size,
            PackSource::Kernel => KERNEL_SIZE,
            PackSource::Internal => gc_core::bios::INTERNAL_SIZE,
        }
    }

    /// Serialises to the text format, deterministically.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(FORMAT_HEADER);
        out.push('\n');
        out.push_str(&format!(
            "cart {:08X} {:X}\n",
            self.cart_crc, self.cart_size
        ));
        if !self.name.is_empty() {
            out.push_str(&format!("name {}\n", self.name));
        }
        for (&index, ramp) in &self.ramps {
            let name = word(&ramp.name, "ramp");
            out.push_str(&format!("ramp {} {}", ramp_char(index), name));
            for [r, g, b] in ramp.colours {
                out.push_str(&format!(" {r},{g},{b}"));
            }
            out.push('\n');
        }
        // Group painted pixels into runs of consecutive SAVE_STRIDE-byte rows.
        let mut rows: BTreeMap<(PackSource, usize), BTreeMap<usize, u8>> = BTreeMap::new();
        for (source, pixel, ramp) in self.pixels.iter() {
            let row = pixel / (SAVE_STRIDE * 4);
            rows.entry((source, row))
                .or_default()
                .insert(pixel % (SAVE_STRIDE * 4), ramp);
        }
        let mut runs: Vec<(PackSource, usize, usize)> = Vec::new();
        for &(source, row) in rows.keys() {
            match runs.last_mut() {
                Some((s, start, len)) if *s == source && *start + *len == row => *len += 1,
                _ => runs.push((source, row, 1)),
            }
        }
        for (source, start, len) in runs {
            let columns = (start..start + len).flat_map(|r| rows[&(source, r)].keys().copied());
            let (min, max) = columns.fold((usize::MAX, 0), |(lo, hi), c| (lo.min(c), hi.max(c)));
            let first = start * SAVE_STRIDE * 4 + min;
            let pixel = if first.is_multiple_of(4) {
                String::new()
            } else {
                format!(".{}", first % 4)
            };
            out.push_str(&format!(
                "region {} {:06X}{pixel} {SAVE_STRIDE} {} {len}\n",
                source.name(),
                first / 4,
                max - min + 1
            ));
            for row in start..start + len {
                let painted = &rows[&(source, row)];
                let line: String = (min..=max)
                    .map(|c| painted.get(&c).map_or('.', |&r| ramp_char(r)))
                    .collect();
                out.push_str(line.trim_end_matches('.'));
                out.push('\n');
            }
        }
        for (source, offset, ramp) in self.writers() {
            out.push_str(&format!(
                "writer {} {offset:06X} {}\n",
                source.name(),
                ramp_char(ramp)
            ));
        }
        for group in self.groups.iter().filter(|g| !g.cels.is_empty()) {
            let shades: String = group
                .shades
                .iter()
                .map(|s| s.map_or('.', ramp_char))
                .collect();
            out.push_str(&format!("group {} {shades}\n", word(&group.name, "sprite")));
            for cel in &group.cels {
                let pixel = if cel.start.is_multiple_of(4) {
                    String::new()
                } else {
                    format!(".{}", cel.start % 4)
                };
                out.push_str(&format!(
                    "cel {} {:06X}{pixel} {} {}\n",
                    cel.source.name(),
                    cel.start / 4,
                    cel.width,
                    cel.height
                ));
            }
        }
        out
    }
}
