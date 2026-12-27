//! Questions for *Quiz Wiz - Cyber Trivia* (`docs/quiz-wiz-design.md`).
//!
//! The cartridge keeps each category as a chain of variable-length records
//! and a table of where each chain starts, so a category can hold any number
//! of questions. [`build`] replaces the chains of the categories a pack
//! covers and leaves the others as they are.

use super::{Category, Problems, Question};
use gc_core::crc32::crc32;

/// CRC-32 of the unpatched cartridge file.
pub const CART_CRC: u32 = 0x0E01_8F6A;

/// The categories, in the order of the start table.
pub const CATEGORIES: [&str; 5] =
    ["Sports", "Famous People", "Film and TV", "Potpourri", "General Knowledge"];

/// Five entries of a bank and a 16-bit offset in it, low byte first.
const START_TABLE: usize = 0x9_B628;
/// Set in the bank numbers of the start table; not part of the file offset.
const BANK_FLAG: u8 = 0x80;
const BANK_SHIFT: u32 = 13;

const RECORD_MARK: u8 = b'#';
const CHAIN_END: u8 = b'%';
/// Mark, 16-bit length and the correct answer's letter.
const HEADER: usize = 4;

/// Characters on a line, of a question or an answer.
const COLUMNS: usize = 21;
/// Rows the question and answers may take on the screen, with each of them
/// rounded up to an even number. The original questions use up to this many.
const MAX_ROWS: usize = 16;
/// Characters in the longest original question with its answers, counting the
/// five string ends. The game copies them to a buffer in RAM.
const MAX_CHARS: usize = 265;

/// Characters by 6-bit code. `01` marks a code with no character.
const MAIN: &[u8; 64] = b"\x01abcdefghi klmnop\"rstuvwxyz012345ABCDEFGHIJKLMNOP?RST.,W'6789\x01\x00\x00";
/// Characters by the code that follows [`ESCAPE`].
const ESCAPED: &[u8; 64] = b"\x01*_-()$&!/j:%;#\x01\x01q\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\
\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01Q\x01\x01\x01UV\x01XYZ\x01\x01\x01\x01\x01";
const NO_CHARACTER: u8 = 1;
const STRING_END: u8 = 0x3E;
const ESCAPE: u8 = 0x3F;
/// Unused code that pads the last group of a record; the game ignores it
/// after the fifth string.
const FILLER: u8 = 0x3D;
/// One 3-byte group of [`FILLER`].
const FILLER_GROUP: [u8; 3] = [0xF7, 0xDF, 0x7D];
/// Most filler groups added to a record to move the ones after it.
const MAX_SHIFTS: usize = 8;

/// A cartridge image with a pack's questions in it.
#[derive(Debug)]
pub struct Built {
    pub image: Vec<u8>,
    /// Questions now in each category, and whether they come from the pack.
    pub counts: [(usize, bool); 5],
    /// Bytes of question space the pack's categories use, and have.
    pub used: usize,
    pub available: usize,
}

/// Where one category's records are in an image.
struct Chain {
    records: Vec<usize>,
    /// Offset of the byte after the last record.
    end: usize,
}

fn check_cart(cart: &[u8]) -> Result<(), String> {
    let crc = crc32(cart);
    if crc == CART_CRC {
        Ok(())
    } else {
        Err(format!("not the original Quiz Wiz cartridge (CRC32 {crc:08X}, expected {CART_CRC:08X})"))
    }
}

/// Puts a pack's questions in the original cartridge image. Categories the
/// pack leaves out keep their questions.
pub fn build(cart: &[u8], pack: &[Category]) -> Result<Built, String> {
    check_cart(cart)?;
    replace(cart, &encode_pack(pack)?)
}

/// The questions of the original cartridge, in the form a pack is written.
pub fn export(cart: &[u8]) -> Result<Vec<Category>, String> {
    check_cart(cart)?;
    questions(cart)
}

/// The questions in an image laid out like the cartridge, built or original.
pub fn questions(image: &[u8]) -> Result<Vec<Category>, String> {
    chains(image)?
        .iter()
        .zip(CATEGORIES)
        .map(|(chain, name)| {
            let ends = chain.records.iter().skip(1).chain([&chain.end]);
            let questions = chain
                .records
                .iter()
                .zip(ends)
                .map(|(&at, &end)| decode(&image[at..end]).ok_or_else(|| format!("bad question at {at:X}")))
                .collect::<Result<_, _>>()?;
            Ok(Category { name: name.to_owned(), questions, line: 0 })
        })
        .collect()
}

/// The records of each category, or `None` for one the pack leaves out.
type Records = [Option<Vec<Vec<u8>>>; 5];

fn encode_pack(pack: &[Category]) -> Result<Records, String> {
    let mut problems = Problems::default();
    let mut out = Records::default();
    for category in pack {
        let Some(index) = CATEGORIES.iter().position(|n| n.eq_ignore_ascii_case(&category.name)) else {
            let names = CATEGORIES.join(", ");
            problems.add(category.line, format!("no category \"{}\"; there are {names}", category.name));
            continue;
        };
        if category.questions.is_empty() {
            problems.add(category.line, format!("[{}] has no questions", category.name));
        }
        // A category may be split over several headings.
        let records = out[index].get_or_insert_default();
        for question in &category.questions {
            match encode(question) {
                Ok(record) => records.push(record),
                Err(e) => problems.add(question.line, e),
            }
        }
    }
    if pack.is_empty() {
        return Err("the pack has no questions".to_owned());
    }
    problems.into_result(out)
}

/// The plain form of characters that word processors put in.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201c}' | '\u{201d}' => '"',
            '\u{2013}' | '\u{2014}' => '-',
            _ => c,
        })
        .collect()
}

/// Breaks text into lines as the cartridge stores them: every line but the
/// last is padded to the full width, and the space at a break is dropped.
fn wrap(text: &str) -> Result<Vec<String>, String> {
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let width = word.chars().count();
        if width > COLUMNS {
            return Err(format!("\"{word}\" is longer than a line ({COLUMNS} characters)"));
        }
        let used = line.chars().count();
        if used > 0 && used + 1 + width > COLUMNS {
            lines.push(format!("{line:<COLUMNS$}"));
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    lines.push(line);
    Ok(lines)
}

fn encode(question: &Question) -> Result<Vec<u8>, String> {
    let (mut rows, mut chars) = (0, 0);
    let mut codes = Vec::new();
    for text in std::iter::once(&question.text).chain(&question.answers) {
        let lines = wrap(&plain(text))?;
        rows += lines.len().next_multiple_of(2);
        for c in lines.iter().flat_map(|line| line.chars()) {
            chars += 1;
            push_codes(c, &mut codes)?;
        }
        chars += 1;
        codes.push(STRING_END);
    }
    if rows > MAX_ROWS {
        return Err(format!(
            "too long for the screen: {rows} rows, {MAX_ROWS} at most (a row is {COLUMNS} characters, \
             and the question and each answer take an even number of rows)"
        ));
    }
    if chars > MAX_CHARS {
        return Err(format!("too long: {chars} characters with line padding, {MAX_CHARS} at most"));
    }
    codes.resize(codes.len().next_multiple_of(4), FILLER);
    let mut record = vec![RECORD_MARK, 0, 0, b'A' + question.correct as u8];
    for c in codes.as_chunks::<4>().0 {
        record.extend_from_slice(&[c[0] << 2 | c[1] >> 4, c[1] << 4 | c[2] >> 2, c[2] << 6 | c[3]]);
    }
    set_length(&mut record);
    Ok(record)
}

fn push_codes(c: char, codes: &mut Vec<u8>) -> Result<(), String> {
    let find = |table: &[u8; 64]| {
        table.iter().position(|&b| b > NO_CHARACTER && char::from(b) == c).map(|code| code as u8)
    };
    if let Some(code) = find(MAIN) {
        codes.push(code);
    } else if let Some(code) = find(ESCAPED) {
        codes.extend_from_slice(&[ESCAPE, code]);
    } else {
        return Err(format!("the game has no character \"{c}\""));
    }
    Ok(())
}

fn set_length(record: &mut [u8]) {
    // At most `MAX_CHARS` characters of two codes each: far below 64 KB.
    let length = (record.len() as u16).to_le_bytes();
    record[1..3].copy_from_slice(&length);
}

/// Reads a record back, with its line breaks turned into spaces.
fn decode(record: &[u8]) -> Option<Question> {
    let correct = usize::from(record.get(3)?.checked_sub(b'A')?);
    let mut strings: Vec<String> = Vec::new();
    let (mut text, mut table) = (String::new(), MAIN);
    let codes = record[HEADER..]
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|b| [b[0] >> 2, (b[0] & 3) << 4 | b[1] >> 4, (b[1] & 15) << 2 | b[2] >> 6, b[2] & 63]);
    for code in codes {
        if code == ESCAPE {
            table = ESCAPED;
            continue;
        }
        match std::mem::replace(&mut table, MAIN)[usize::from(code)] {
            0 => strings.push(std::mem::take(&mut text)),
            c => text.push(char::from(c)),
        }
        if strings.len() == 5 {
            break;
        }
    }
    let mut strings = strings.iter().map(|s| {
        let lines: Vec<&str> = s.as_bytes().chunks(COLUMNS).filter_map(|l| std::str::from_utf8(l).ok()).collect();
        lines.join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
    });
    let text = strings.next()?;
    let answers = [strings.next()?, strings.next()?, strings.next()?, strings.next()?];
    (correct < 4).then_some(Question { text, answers, correct, line: 0 })
}

/// Follows each category's records from the start table.
fn chains(image: &[u8]) -> Result<Vec<Chain>, String> {
    let table = image.get(START_TABLE..START_TABLE + 15).ok_or("image is too small")?;
    table
        .as_chunks::<3>()
        .0
        .iter()
        .map(|e| {
            let bank = usize::from(e[0] & !BANK_FLAG);
            let mut at = (bank << BANK_SHIFT) + usize::from(u16::from_le_bytes([e[1], e[2]]));
            let mut records = Vec::new();
            while image.get(at) == Some(&RECORD_MARK) {
                let bad = || format!("bad question record at {at:X}");
                let header = image.get(at..at + HEADER).ok_or_else(bad)?;
                let length = usize::from(u16::from_le_bytes([header[1], header[2]]));
                if length <= HEADER || !(length - HEADER).is_multiple_of(3) || at + length > image.len() {
                    return Err(bad());
                }
                records.push(at);
                at += length;
            }
            if records.is_empty() || at >= image.len() {
                return Err(format!("no questions at {at:X}"));
            }
            Ok(Chain { records, end: at })
        })
        .collect()
}

/// Replaces the chains of the categories in `new`, inside the space those
/// categories had, and points the start table at them.
fn replace(cart: &[u8], new: &Records) -> Result<Built, String> {
    let old = chains(cart)?;
    let mut image = cart.to_vec();
    // The space of each replaced category runs to the next category (or the
    // end of the cartridge, which is empty). Neighbours merge.
    let mut order: Vec<usize> = (0..old.len()).collect();
    order.sort_by_key(|&i| old[i].records[0]);
    let mut free: Vec<std::ops::Range<usize>> = Vec::new();
    for (n, &i) in order.iter().enumerate() {
        if new[i].is_none() {
            continue;
        }
        let start = old[i].records[0];
        let end = order.get(n + 1).map_or(image.len(), |&next| old[next].records[0]);
        match free.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => free.push(start..end),
        }
        image[start..end].fill(0);
    }
    let available = free.iter().map(|r| r.len()).sum();

    // A player's saved position is a record of the original cartridge.
    let saved: Vec<(usize, usize)> = (0..old.len())
        .filter(|&i| new[i].is_some())
        .flat_map(|i| old[i].records.iter().map(move |&at| (at, i)))
        .collect();
    let mut counts = [(0, false); 5];
    let mut used = 0;
    // Largest first, so that the small ones fill what is left.
    let mut replaced: Vec<(usize, &Vec<Vec<u8>>)> =
        new.iter().enumerate().filter_map(|(i, r)| Some((i, r.as_ref()?))).collect();
    replaced.sort_by_key(|(_, records)| std::cmp::Reverse(records.iter().map(Vec::len).sum::<usize>()));
    for (i, records) in replaced {
        let mut placed = None;
        for space in &mut free {
            let (start, bytes) = lay_out(records, space.start, i, &saved)?;
            let end = start + bytes.len();
            if end <= space.end {
                used += end - space.start;
                space.start = end;
                placed = Some((start, bytes));
                break;
            }
        }
        let Some((start, bytes)) = placed else {
            return Err(format!(
                "too many questions: [{}] takes {} bytes, and must fit in one piece in the space of \
                 the categories this pack replaces, where the largest piece left is {} bytes",
                CATEGORIES[i],
                records.iter().map(Vec::len).sum::<usize>() + 1,
                free.iter().map(|space| space.len()).max().unwrap_or(0)
            ));
        };
        image[start..start + bytes.len()].copy_from_slice(&bytes);
        let [low, high] = ((start & ((1 << BANK_SHIFT) - 1)) as u16).to_le_bytes();
        let entry = [BANK_FLAG | (start >> BANK_SHIFT) as u8, low, high];
        image[START_TABLE + 3 * i..][..3].copy_from_slice(&entry);
    }
    for (i, chain) in chains(&image)?.iter().enumerate() {
        counts[i] = (chain.records.len(), new[i].is_some());
    }
    Ok(Built { image, counts, used, available })
}

/// Lays out a category's records from `at`, with the end mark, and returns
/// where they start.
///
/// The game keeps each player's place in a category in its save, and only
/// checks that it finds a `#` there. A `#` inside a new record would be read
/// as a record of any length, which can hang the game; one that starts a
/// record of another category would show that category's questions. So no `#`
/// may land on an original record's offset, except a record of the same
/// category: filler before it moves the record along.
fn lay_out(
    records: &[Vec<u8>],
    mut at: usize,
    category: usize,
    saved: &[(usize, usize)],
) -> Result<(usize, Vec<u8>), String> {
    let clashes = |record: &[u8], at: usize| {
        saved.iter().any(|&(place, owner)| {
            let inside = place.checked_sub(at).and_then(|n| Some((n, *record.get(n)?)));
            matches!(inside, Some((n, RECORD_MARK)) if n != 0 || owner != category)
        })
    };
    let mut out: Vec<u8> = Vec::new();
    let mut previous = 0;
    for record in records {
        let mut shifts = 0;
        while clashes(record, at + out.len()) {
            shifts += 1;
            if shifts > MAX_SHIFTS {
                return Err("could not keep the questions clear of saved positions".to_owned());
            }
            if out.is_empty() {
                at += 1;
            } else {
                out.extend_from_slice(&FILLER_GROUP);
                set_length(&mut out[previous..]);
            }
        }
        previous = out.len();
        out.extend_from_slice(record);
    }
    out.push(CHAIN_END);
    Ok((at, out))
}

#[cfg(test)]
#[path = "quiz_wiz_tests.rs"]
mod tests;
