use super::*;
use crate::question_pack::{parse, to_text};

fn question(text: &str, correct: usize) -> Question {
    Question { text: text.to_owned(), answers: ["one", "two", "three", "four"].map(str::to_owned), correct, line: 7 }
}

fn category(index: usize, count: usize) -> Category {
    let questions = (0..count).map(|n| question(&format!("Question {index}-{n}?"), n % 4)).collect();
    Category { name: CATEGORIES[index].to_owned(), questions, line: 1 }
}

/// A 1 MiB image laid out like the cartridge, with `count` questions each.
fn cart(count: usize) -> Vec<u8> {
    let mut image = vec![0; 0x10_0000];
    let mut at = START_TABLE + 15;
    for i in 0..5 {
        let entry = [BANK_FLAG | (at >> 13) as u8, at as u8, (at >> 8) as u8 & 0x1F];
        image[START_TABLE + 3 * i..][..3].copy_from_slice(&entry);
        for q in &category(i, count).questions {
            let record = encode(q).unwrap();
            image[at..at + record.len()].copy_from_slice(&record);
            at += record.len();
        }
        image[at] = CHAIN_END;
        at += 1;
    }
    image
}

fn plain_questions(category: &Category) -> Vec<(&str, usize)> {
    category.questions.iter().map(|q| (q.text.as_str(), q.correct)).collect()
}

#[test]
fn wraps_as_the_cartridge_does() {
    // Stored text of the first original question's form: the break falls on
    // the last column, so its space is dropped.
    assert_eq!(wrap("aaa bbbbbbbb ccc dddd ee").unwrap().concat(), "aaa bbbbbbbb ccc ddddee");
    assert_eq!(wrap("aaaaaaaaaa bbbbbbbbbbb c").unwrap().concat(), "aaaaaaaaaa           bbbbbbbbbbb c");
    assert!(wrap(&"x".repeat(22)).is_err());
}

#[test]
fn records_decode_to_what_was_encoded() {
    let mut q = question("Quick jive (\u{201c}XYZ\u{201d}) - 50% & $9; it\u{2019}s #1!", 3);
    q.answers[1] = "a second line is needed here".to_owned();
    let record = encode(&q).unwrap();
    assert_eq!(usize::from(u16::from_le_bytes([record[1], record[2]])), record.len());
    let back = decode(&record).unwrap();
    assert_eq!(back.text, "Quick jive (\"XYZ\") - 50% & $9; it's #1!");
    assert_eq!((back.answers, back.correct), (q.answers, 3));
    let groups = [FILLER << 2 | FILLER >> 4, (FILLER << 4) | FILLER >> 2, FILLER << 6 | FILLER];
    assert_eq!(FILLER_GROUP, groups);
}

#[test]
fn refuses_what_the_console_cannot_show() {
    let error = |text: &str| encode(&question(text, 0)).unwrap_err();
    assert!(error("Who sang D\u{e9}j\u{e0} Vu?").contains('\u{e9}'));
    assert!(encode(&question(&"twenty characters ok ".repeat(8), 0)).is_ok());
    assert!(error(&"twenty characters ok ".repeat(9)).contains("18 rows"));
    let mut long = question(&"twenty characters ok ".repeat(6), 0);
    long.answers = [(); 4].map(|()| "twenty characters ok twenty characters ok".to_owned());
    assert!(encode(&long).unwrap_err().contains("characters"));
    let pack = [Category { name: "Music".to_owned(), ..category(0, 1) }];
    assert!(encode_pack(&pack).unwrap_err().contains("no category \"Music\""));
    assert!(encode_pack(&[category(0, 0)]).unwrap_err().contains("no questions"));
    assert!(encode_pack(&[]).is_err());
    assert!(build(&cart(2), &[category(0, 1)]).unwrap_err().contains("not the original"));
}

#[test]
fn replaces_some_categories_and_keeps_the_rest() {
    let cart = cart(20);
    // More Sports than before; Film and TV shrinks. They are not neighbours.
    let pack = [category(0, 15), category(2, 5), category(0, 4)];
    let built = replace(&cart, &encode_pack(&pack).unwrap()).unwrap();
    assert_eq!(built.counts, [(19, true), (20, false), (5, true), (20, false), (20, false)]);
    assert!(built.used <= built.available);
    let all = questions(&built.image).unwrap();
    assert_eq!(plain_questions(&all[2]), plain_questions(&category(2, 5)));
    for i in [1, 3, 4] {
        assert_eq!(plain_questions(&all[i]), plain_questions(&category(i, 20)));
    }
    assert_eq!(parse(&to_text(&all)).unwrap().len(), 5);
    let error = replace(&cart, &encode_pack(&[category(0, 40)]).unwrap()).unwrap_err();
    assert!(error.contains("too many questions: [Sports]"), "{error}");
}

#[test]
fn no_stray_mark_lands_on_a_saved_position() {
    // Records with a `#` byte in their packed text, at every place a saved
    // position could be.
    let record = |n: usize| {
        let mut r = encode(&question("Filler text here?", 0)).unwrap();
        r[HEADER + n % 20] = RECORD_MARK;
        r
    };
    let records: Vec<Vec<u8>> = (0..60).map(record).collect();
    let base = 1000;
    for step in 11..60 {
        let saved: Vec<(usize, usize)> = (0..100).map(|n| (base + n * step, n % 2)).collect();
        let Ok((start, bytes)) = lay_out(&records, base, 0, &saved) else {
            panic!("step {step}");
        };
        let mut starts = Vec::new();
        let mut at = 0;
        while bytes[at] == RECORD_MARK {
            starts.push(start + at);
            at += usize::from(u16::from_le_bytes([bytes[at + 1], bytes[at + 2]]));
        }
        assert_eq!((starts.len(), at), (60, bytes.len() - 1));
        for (place, owner) in saved {
            let byte = place.checked_sub(start).and_then(|n| bytes.get(n));
            if byte == Some(&RECORD_MARK) {
                assert!(owner == 0 && starts.contains(&place), "step {step}, {place}");
            }
        }
    }
}

#[test]
fn damaged_images_are_refused() {
    let good = cart(2);
    assert!(chains(&good[..START_TABLE + 10]).is_err());
    assert!(chains(&good[..START_TABLE + 40]).is_err());
    let first = START_TABLE + 15;
    for length in [0u16, 3, 4, 6, 0xFFFF] {
        let mut bad = good.clone();
        bad[first + 1..first + 3].copy_from_slice(&length.to_le_bytes());
        assert!(chains(&bad).is_err(), "length {length}");
    }
    let mut bad = good.clone();
    bad[START_TABLE] = 0xFF;
    assert!(questions(&bad).is_err());
    let mut bad = good;
    bad[first + 3] = b'Z';
    assert!(questions(&bad).is_err());
}
