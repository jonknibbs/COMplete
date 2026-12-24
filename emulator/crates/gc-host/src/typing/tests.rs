use super::*;

const W: usize = SCREEN_WIDTH;

fn blank() -> Vec<u8> {
    vec![4; SCREEN_WIDTH * SCREEN_HEIGHT]
}

/// A 4x4 marker of pen `pen` at the top-left, telling the test screens apart.
fn marked(pen: u8) -> Vec<u8> {
    let mut fb = blank();
    for y in 0..4 {
        fb[y * W..y * W + 4].fill(pen);
    }
    fb
}

fn marker(pen: u8) -> Probe {
    let fb = marked(pen);
    Probe {
        x: 0,
        y: 0,
        w: 4,
        h: 4,
        crc: region_crc(&fb, 0, 0, 4, 4).unwrap(),
    }
}

static MARK_OPEN: std::sync::LazyLock<[Probe; 1]> = std::sync::LazyLock::new(|| [marker(0)]);
static MARK_SHUT: std::sync::LazyLock<[Probe; 1]> = std::sync::LazyLock::new(|| [marker(1)]);

fn test_profile() -> &'static Profile {
    let screens: &'static [Screen] = Box::leak(Box::new([
        Screen {
            name: "open",
            detect: &MARK_OPEN[..],
            rows: &[(5, "ab\0c"), (9, "\n")],
            links: &[("shut", (6, 9))],
        },
        Screen {
            name: "shut",
            detect: &MARK_SHUT[..],
            rows: &[(9, "\n")],
            links: &[("open", (6, 9))],
        },
    ]));
    Box::leak(Box::new(Profile {
        name: "Test",
        cart_crc: 0,
        cart_size: 0,
        press_frames: 2,
        gap_frames: 3,
        settle_frames: 3,
        stable_frames: 1,
        ignored: " ",
        screens,
    }))
}

/// Steps `frames` times and returns the stylus cell at each step.
fn run(typist: &mut Typist, fb: &[u8], frames: usize) -> Vec<Option<Cell>> {
    (0..frames)
        .map(|_| {
            let mut input = InputState::default();
            typist.step(fb, &mut input);
            input.stylus
        })
        .collect()
}

#[test]
fn shipped_profiles_are_valid() {
    for profile in PROFILES {
        validate(profile).unwrap();
        assert!(
            profile
                .screens
                .iter()
                .all(|s| s.detect.iter().all(|p| p.crc != 0)),
            "{} has probes without a CRC",
            profile.name
        );
    }
}

#[test]
fn names_each_profile_once() {
    let profile = test_profile();
    assert_eq!(names(&[profile, &PROFILES[0], profile]), "Test / Game.com Internet");
}

#[test]
fn finds_cells_and_skips_gaps() {
    let screen = &test_profile().screens[0];
    assert_eq!(screen.cell_for('a'), Some((0, 5)));
    assert_eq!(screen.cell_for('c'), Some((3, 5)));
    assert_eq!(screen.cell_for('\0'), None);
    assert_eq!(screen.cell_for('z'), None);
}

#[test]
fn presses_each_key_then_releases_for_the_gap() {
    let mut typist = Typist::new(test_profile());
    typist.push_str("ab");
    let a = Some((0, 5));
    let b = Some((1, 5));
    assert_eq!(
        run(&mut typist, &marked(0), 11),
        [a, a, None, None, None, b, b, None, None, None, None]
    );
    assert!(!typist.busy());
}

#[test]
fn opens_the_keyboard_first() {
    let profile = test_profile();
    let mut typist = Typist::new(profile);
    typist.push('a');
    // Shut: tap the open link and wait the gap.
    assert_eq!(
        run(&mut typist, &marked(1), 5),
        [Some((6, 9)), Some((6, 9)), None, None, None]
    );
    // Now open: type it.
    assert_eq!(run(&mut typist, &marked(0), 1), [Some((0, 5))]);
}

#[test]
fn keys_on_the_current_screen_need_no_switch() {
    let mut typist = Typist::new(test_profile());
    typist.push_str("\r\n");
    assert_eq!(run(&mut typist, &marked(1), 1), [Some((0, 9))]);
    assert_eq!(typist.pending(), 0, "CR LF is one Enter");
}

#[test]
fn drops_characters_without_a_key() {
    let mut typist = Typist::new(test_profile());
    typist.push_str("za");
    assert_eq!(run(&mut typist, &marked(0), 2), [None, Some((0, 5))]);
    let notices = typist.take_notices();
    assert_eq!(notices, ["Test has no key for 'z'"]);
}

#[test]
fn waits_for_a_new_screen_to_hold_still() {
    let profile: &'static Profile = Box::leak(Box::new(Profile {
        stable_frames: 3,
        ..*test_profile()
    }));
    let mut typist = Typist::new(profile);
    typist.push('a');
    assert_eq!(run(&mut typist, &blank(), 2), [None, None]);
    assert_eq!(run(&mut typist, &marked(0), 3), [None, None, Some((0, 5))]);
}

#[test]
fn uses_the_other_case_here_when_no_screen_has_the_exact_key_in_reach() {
    // "shut" has only Enter; "open" (unreachable from a capitals-only
    // screen in real carts) is modelled by typing 'A' on "open" itself.
    let mut typist = Typist::new(test_profile());
    typist.push('B');
    assert_eq!(run(&mut typist, &marked(0), 1), [Some((1, 5))]);
}

#[test]
fn types_on_whichever_profile_is_showing() {
    static MARK_PAD: std::sync::LazyLock<[Probe; 1]> = std::sync::LazyLock::new(|| [marker(2)]);
    let screens: &'static [Screen] = Box::leak(Box::new([Screen {
        name: "pad",
        detect: &MARK_PAD[..],
        rows: &[(4, "\0\0x")],
        links: &[],
    }]));
    let pad: &'static Profile = Box::leak(Box::new(Profile {
        name: "Pad",
        screens,
        ..*test_profile()
    }));
    let mut typist = Typist::with_profiles(vec![test_profile(), pad]);
    typist.push_str("x");
    assert_eq!(run(&mut typist, &marked(2), 1), [Some((2, 4))]);
    typist.push_str("a");
    // The rest of the x press and its gap, then a on the other profile.
    let x = Some((2, 4));
    let a = Some((0, 5));
    assert_eq!(run(&mut typist, &marked(0), 6), [x, None, None, None, a, a]);
    assert!(typist.take_notices().is_empty());
}

#[test]
fn folds_case_when_only_the_other_case_has_a_key() {
    let mut typist = Typist::new(test_profile());
    typist.push_str("A");
    assert_eq!(run(&mut typist, &marked(0), 1), [Some((0, 5))]);
}

#[test]
fn drops_ignored_characters_quietly() {
    let mut typist = Typist::new(test_profile());
    typist.push_str(" a");
    assert_eq!(run(&mut typist, &marked(0), 2), [None, Some((0, 5))]);
    assert!(typist.take_notices().is_empty());
}

#[test]
fn gives_up_when_no_keyboard_shows() {
    let mut typist = Typist::new(test_profile());
    typist.push_str("ab");
    let presses = run(&mut typist, &blank(), STALL_FRAMES as usize);
    assert!(presses.iter().all(Option::is_none));
    assert_eq!(typist.pending(), 0);
    assert_eq!(typist.take_notices().len(), 1);
}

#[test]
fn stops_switching_screens_after_too_many_hops() {
    // Detection never changes, so every hop lands back on "shut".
    let mut typist = Typist::new(test_profile());
    typist.push('a');
    let frames = (MAX_HOPS as usize + 1) * 5;
    let presses = run(&mut typist, &marked(1), frames);
    assert_eq!(
        presses.iter().filter(|p| p.is_some()).count(),
        MAX_HOPS as usize * 2
    );
    assert_eq!(typist.pending(), 0);
    assert_eq!(typist.take_notices().len(), 1);
}

#[test]
fn region_crc_rejects_rectangles_off_screen() {
    let fb = blank();
    assert!(region_crc(&fb, 190, 0, 10, 1).is_some());
    assert!(region_crc(&fb, 191, 0, 10, 1).is_none());
    assert!(region_crc(&fb, 0, 159, 1, 2).is_none());
}
