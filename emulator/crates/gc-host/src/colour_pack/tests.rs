//! Unit tests of the pack model and its text format.

use super::*;

fn sample() -> ColourPack {
    let mut pack = ColourPack {
        name: "Test Game".into(),
        cart_crc: 0x1234_ABCD,
        cart_size: 0x4_0000,
        ..Default::default()
    };
    pack.set_ramp(1, Ramp::from_base("sonic-blue", [40, 80, 200]))
        .unwrap();
    pack.set_ramp(36, Ramp::from_base("gold", [220, 170, 40]))
        .unwrap();
    for px in 0..4 {
        pack.set_pixel(PackSource::Cart, 0x1C340, px, Some(1));
    }
    pack.set_pixel(PackSource::Cart, 0x1C340 + 64, 1, Some(36));
    pack.set_pixel(PackSource::Cart, 0x3000, 2, Some(1));
    pack.set_pixel(PackSource::Kernel, 0x100, 0, Some(36));
    pack.set_writer(PackSource::Cart, 0x4321, Some(36));
    pack
}

#[test]
fn text_round_trips() {
    let pack = sample();
    let text = pack.to_text();
    let parsed = ColourPack::parse(&text).unwrap();
    assert_eq!(parsed, pack, "{text}");
    assert_eq!(parsed.to_text(), text);
    assert!(
        text.contains("region cart 01C340 64 4 2\n1111\n.a\n"),
        "{text}"
    );
    assert!(text.contains("region cart 003000.2 64 1 1\n1\n"), "{text}");
    assert!(text.contains("writer cart 004321 a\n"), "{text}");
}

#[test]
fn sprite_groups_round_trip_and_colour_by_shade() {
    let mut pack = sample();
    let cel = |start, width, height| Cel {
        source: PackSource::Cart,
        start,
        width,
        height,
    };
    pack.groups_mut().push(Group {
        name: "sonic run".into(),
        shades: [None, Some(1), None, Some(36)],
        cels: vec![cel(0x100 * 4 + 2, 3, 2), cel(0x8000 * 4, 40, 39)],
    });
    pack.groups_mut().push(Group::default());
    let text = pack.to_text();
    assert!(
        text.contains("group sonic-run .1.a\ncel cart 000100.2 3 2\ncel cart 008000 40 39\n"),
        "{text}"
    );
    let parsed = ColourPack::parse(&text).unwrap();
    // The empty group is not saved; names lose their spaces.
    assert_eq!(parsed.groups().len(), 1);
    assert_eq!(parsed.groups()[0].name, "sonic-run");
    assert_eq!(parsed.groups()[0].cels, pack.groups()[0].cels);
    assert_eq!(parsed.group_of(&cel(0x8000 * 4, 40, 39)), Some(0));

    // Byte 0x41 is values 1, 0, 0, 1; byte 0x42 is 3, 3, 2, 2.
    let mut bytes = vec![0u8; 0x100];
    bytes[0x41] = 0b01_00_00_01;
    bytes[0x42] = 0b11_11_10_10;
    let frame = cel(0x41 * 4, 8, 1);
    let mut pack = ColourPack::default();
    pack.set_pixel(PackSource::Cart, 0x42, 2, Some(9));
    let shades = [None, Some(1), None, Some(2)];
    assert!(pack.apply_shades(&frame, &bytes, [None; 4], shades));
    let ramps: Vec<_> = frame
        .pixels()
        .map(|(o, p)| pack.pixel_ramp(PackSource::Cart, o, p))
        .collect();
    assert_eq!(
        ramps,
        [Some(1), None, None, Some(1), Some(2), Some(2), Some(9), None]
    );
    // Clearing value 1's ramp removes it; hand-painted pixels stay.
    let cleared = [None, None, None, Some(2)];
    assert!(pack.apply_shades(&frame, &bytes, shades, cleared));
    assert!(!pack.apply_shades(&frame, &bytes, cleared, cleared));
    assert_eq!(pack.painted_pixels(), 3);

    // Removing a ramp clears it from group shades too.
    let mut pack = parsed;
    pack.remove_ramp(36);
    assert_eq!(pack.groups()[0].shades, [None, Some(1), None, None]);
}

#[test]
fn rejects_bad_cart_sizes_and_offsets_without_panicking() {
    let pack = |body: &str| ColourPack::parse(&format!("{FORMAT_HEADER}
{body}"));
    assert!(pack("cart 0 FFFFFFFFFFFFFFF
").is_err());
    assert!(pack("cart 0 1234
").is_err());
    assert!(pack("cart 0 8000
").is_ok());
    for body in [
        "region cart 4000000000000000 64 1 1
1
",
        "region cart 8000 1 1 1
1
",
        "region cart 0 4611686018427387904 1 2
.
1
",
        "group g ....
cel cart 4000000000000000 1 1
",
        "writer cart 40000000 1
",
        "writer cart 8000 1
",
    ] {
        assert!(pack(&format!("cart 0 8000
{body}")).is_err(), "{body}");
    }
}

#[test]
fn group_errors_name_their_line() {
    let head = "gc-colour-pack 1\ncart 1 8000\nramp 1 x 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0\n";
    for (rest, expected) in [
        ("cel cart 0 1 1\n", "line 4: 'cel' must follow a 'group'"),
        ("group g ..1\n", "line 4: group shades are 4"),
        ("group g ...2\ncel cart 0 1 1\n", "ramp '2' is used but not defined"),
        ("group g ...1\ncel cart 0.2 255 1\n", "line 5: cel must be"),
        ("group g ...1\ncel cart 7FC0 1 2\n", "line 5: cel must be"),
    ] {
        let error = ColourPack::parse(&format!("{head}{rest}")).unwrap_err();
        assert!(error.contains(expected), "{error:?} lacks {expected:?}");
    }
}

#[test]
fn hand_written_regions_use_their_own_stride() {
    let text = "gc-colour-pack 1\ncart 1234ABCD 40000\nramp 2 red 1,0,0 2,0,0 3,0,0 4,0,0 5,0,0\n\
                region cart 000010.1 2 3 2\n2.2\n.2\n";
    let pack = ColourPack::parse(text).unwrap();
    assert_eq!(pack.pixel_ramp(PackSource::Cart, 0x10, 1), Some(2));
    assert_eq!(pack.pixel_ramp(PackSource::Cart, 0x10, 3), Some(2));
    // Row 1 starts 2 bytes later: pixel 1 + 8 + 1 = byte 0x12, pixel 2.
    assert_eq!(pack.pixel_ramp(PackSource::Cart, 0x12, 2), Some(2));
    assert_eq!(pack.painted_pixels(), 3);
}

#[test]
fn errors_name_their_line() {
    let cases = [
        ("nope\n", "line 1"),
        (
            "gc-colour-pack 1\ncart 1 40000\nbogus\n",
            "line 3: unknown keyword",
        ),
        (
            "gc-colour-pack 1\ncart 1 40000\nramp 1 x 1,2,3\n",
            "line 3: a ramp needs exactly 5",
        ),
        (
            "gc-colour-pack 1\ncart 1 40000\nregion cart 0 64 2 1\n1\n",
            "ramp '1' is used but not defined",
        ),
        (
            "gc-colour-pack 1\ncart 1 8000\nramp 1 x 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0\nregion cart 8000 64 1 1\n1\n",
            "line 4: offset outside the cart",
        ),
        (
            "gc-colour-pack 1\ncart 1 8000\nregion cart 0 64 1 2\n.\n",
            "line 3: region needs 2 rows",
        ),
        ("gc-colour-pack 1\nname x\n", "missing 'cart"),
    ];
    for (text, expected) in cases {
        let error = ColourPack::parse(text).unwrap_err();
        assert!(error.contains(expected), "{error:?} lacks {expected:?}");
    }
}

#[test]
fn removing_a_ramp_erases_its_paint() {
    let mut pack = sample();
    assert_eq!(pack.ramp_usage(36), (2, 1));
    pack.remove_ramp(36);
    assert_eq!(pack.ramp_usage(36), (0, 0));
    assert_eq!(pack.painted_pixels(), 5);
    assert!(ColourPack::parse(&pack.to_text()).is_ok());
    assert_eq!(pack.free_ramp(), Some(2));
}

/// [`ColourPack::apply`] resolves artwork in blocks; it must colour every
/// pixel as resolving its own tag does, across mirrors, unbacked space, other
/// carts, block edges and the end of the painted artwork.
#[test]
fn applying_matches_resolving_each_tag() {
    for size in [0x8000, 0x4_0000, 0x1C_0000] {
        let cart = Cart::from_bytes(&vec![1; size]).unwrap();
        let other = Cart::from_bytes(&vec![2; size]).unwrap();
        let mut pack = ColourPack::for_cart(&cart);
        for ramp in 1..=3 {
            pack.set_ramp(ramp, Ramp::from_base("r", [ramp * 60, 90, 200 - ramp * 40])).unwrap();
        }
        // Ramp 4 is painted but not defined; the kernel's paint ends early.
        let mut random = 1u32;
        let mut next = |below: usize| {
            random = hash(random.wrapping_add(0x9E37_79B9));
            random as usize % below
        };
        for _ in 0..size {
            let (offset, pixel, ramp) = (next(size), next(4) as u8, next(4) as u8 + 1);
            pack.set_pixel(PackSource::Cart, offset, pixel, Some(ramp));
            pack.set_pixel(PackSource::Kernel, next(0x1234), pixel, Some(ramp));
            pack.set_writer(PackSource::Cart, next(size) & !0xFF, Some(ramp));
        }
        pack.set_writer(PackSource::Internal, 0x10, Some(2));

        // Runs of tags from every kind (two unused), both slots and all of
        // the payload range a cartridge can have, plus some beyond it.
        let mut tags = Vec::new();
        for _ in 0..20_000 {
            let (kind, slot) = (next(8) as u32, next(2) as u32);
            let range = [size * 4, 0x90_0000][next(2)];
            let start = next(range) as u32 & if next(2) == 0 { !0xFF } else { !0 };
            tags.extend((0..next(12) as u32).map(|i| kind << 29 | slot << 28 | (start + i)));
        }
        tags.extend((0x3FF0..0x4010).map(|payload| 1 << 29 | payload));
        tags.push(5 << 29 | 0x10);
        let pens: Vec<u8> = tags.iter().map(|_| next(6) as u8).collect();
        let carts = [Some(cart), Some(other)];

        let plain = vec![0xEE; tags.len() * 4];
        let mut expected = plain.clone();
        for ((&tag, &pen), out) in tags.iter().zip(&pens).zip(expected.as_chunks_mut::<4>().0) {
            if let Some(ramp) = pack.tag_ramp(tag, &carts).and_then(|r| pack.ramp(r)) {
                out[..3].copy_from_slice(&ramp.colours[usize::from(pen.min(4))]);
            }
        }
        let coloured = expected.as_chunks::<4>().0.iter().filter(|p| p[0] != 0xEE).count();
        assert!(coloured > 500, "{coloured} pixels coloured");
        let mut rgba = plain;
        pack.apply(&mut rgba, &pens, &tags, &carts);
        assert!(rgba == expected, "cart size {size:X}");
    }
}
