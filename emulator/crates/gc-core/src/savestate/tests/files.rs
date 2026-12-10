//! State files: round trips, and refusing damaged or mismatched ones.

use super::*;

#[test]
fn state_survives_a_file_round_trip_into_a_new_machine() {
    let dir = temp_dir("file");
    let path = dir.join("slot1.gcs");
    let mut a = fixture();
    for _ in 0..45 {
        a.run_frame();
    }
    write_file(&path, &a.save_state()).unwrap();
    drop(a);

    let data = read_file(&path).unwrap();
    let info = inspect(&data).unwrap();
    assert_eq!(info.frame, 45);
    let mut b = fixture();
    b.load_state(&data).unwrap();
    let mut c = fixture();
    c.load_state(&data).unwrap();
    assert_eq!(info.machine, b.machine_id());
    assert_lockstep(&mut b, &mut c, 100_000);

    // Overwrite in place; no temporary files are left behind.
    write_file(&path, &b.save_state()).unwrap();
    assert!(read_file(&path).unwrap() == b.save_state());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn keeps_debugger_settings_and_clears_watch_hit() {
    let mut a = fixture();
    a.run_frame();
    let state = a.save_state();
    let mut b = fixture();
    b.breakpoints = vec![0x1234];
    b.break_on_unknown = true;
    b.set_write_watches(vec![(0xA000, 0xDFFF)]);
    crate::cpu::Bus::write(&mut b.machine.bus, 0xA000, 1);
    assert!(b.watch_hit().is_some());
    b.load_state(&state).unwrap();
    assert_eq!(b.breakpoints, vec![0x1234]);
    assert!(b.break_on_unknown);
    assert_eq!(b.write_watches(), [(0xA000, 0xDFFF)]);
    assert_eq!(b.watch_hit(), None);
}

#[test]
fn migrates_legacy_timer_units() {
    let mut source = fixture();
    source.run_frame();
    assert_eq!(source.machine.bus.timers[1].prescale_max, 1024 * 3456);
    for (legacy_max, expected_count) in [(512, 201 * 2 * 3456), (1024, 201 * 3456)] {
        source.machine.bus.timers[1].prescale_max = legacy_max;
        source.machine.bus.timers[1].prescale_count = 201;
        let legacy_state = source.save_state();

        let mut restored = fixture();
        restored.load_state(&legacy_state).unwrap();
        assert_eq!(restored.machine.bus.timers[1].prescale_max, 1024 * 3456);
        assert_eq!(
            restored.machine.bus.timers[1].prescale_count,
            expected_count
        );
    }
}

type Check = fn(&StateError) -> bool;

#[test]
fn rejects_bad_files_without_touching_the_machine() {
    let mut src = fixture();
    for _ in 0..3 {
        src.run_frame();
    }
    let good = src.save_state();
    let mut sys = fixture();
    for _ in 0..7 {
        sys.run_frame();
    }
    let before = sys.save_state();

    let mut cases: Vec<(&str, Vec<u8>, Check)> = vec![
        ("empty", vec![], |e| matches!(e, StateError::NotAState)),
        ("short magic", MAGIC[..3].to_vec(), |e| {
            matches!(e, StateError::Truncated)
        }),
        ("header only", good[..HEADER_LEN].to_vec(), |e| {
            matches!(e, StateError::Truncated)
        }),
        ("truncated", good[..good.len() - 1].to_vec(), |e| {
            matches!(e, StateError::Truncated)
        }),
        ("garbage", b"P6\n200 160\n255\n".to_vec(), |e| {
            matches!(e, StateError::NotAState)
        }),
    ];
    let mut flipped = good.clone();
    flipped[HEADER_LEN + 100] ^= 0x01;
    cases.push(("flipped", flipped, |e| matches!(e, StateError::Corrupt)));
    let mut version = good.clone();
    version[8] = 1;
    cases.push(("version", version, |e| {
        matches!(e, StateError::UnsupportedVersion(1))
    }));
    let mut huge = good.clone();
    huge[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    cases.push(("huge", huge, |e| matches!(e, StateError::TooLarge(_))));
    let mut trailing = good.clone();
    trailing.push(0);
    cases.push(("trailing", trailing, |e| {
        matches!(e, StateError::Invalid(_))
    }));
    let mut pen = good.clone();
    let fb = pen.len() - TRAILER_LEN - FRAME_TAIL_LEN - 1;
    pen[fb] = 9;
    cases.push(("pen", reseal(pen), |e| matches!(e, StateError::Invalid(_))));
    for at in 0..LAUNCH_LEN {
        let mut launch = good.clone();
        let offset = launch.len() - TRAILER_LEN - FRAME_TAIL_LEN + at;
        launch[offset] = 3;
        cases.push(("launch tracking", reseal(launch), |e| {
            matches!(e, StateError::Invalid(_))
        }));
    }
    let mut frame = good.clone();
    let frame_at = good.len() - TRAILER_LEN - FRAME_TAIL_LEN - FRAMEBUFFER_LEN - 8;
    frame[frame_at..frame_at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    cases.push(("frame", reseal(frame), |e| {
        matches!(e, StateError::Invalid(_))
    }));
    let mut short_len = good.clone();
    let len = u32::from_le_bytes(good[12..16].try_into().unwrap()) - 1;
    short_len[12..16].copy_from_slice(&len.to_le_bytes());
    short_len.remove(HEADER_LEN);
    cases.push(("short payload", reseal(short_len), |e| {
        matches!(e, StateError::Invalid(_))
    }));

    for (name, data, expected) in cases {
        let err = sys.load_state(&data).expect_err(name);
        assert!(expected(&err), "{name}: unexpected error {err:?}");
        assert!(!err.to_string().is_empty());
        assert!(sys.save_state() == before, "{name}: machine changed");
    }
    sys.load_state(&good).unwrap();
}

#[test]
fn rejects_states_for_other_images_or_slot_layouts() {
    let mut src = fixture();
    src.run_frame();
    let state = src.save_state();

    let mut other_bios = System::new(bios(0xAA));
    other_bios.insert_cart(0, cart(3));
    other_bios.insert_cart(1, cart(5));
    let mut swapped = System::new(bios(0));
    swapped.insert_cart(0, cart(5));
    swapped.insert_cart(1, cart(3));
    let mut empty_slot = System::new(bios(0));
    empty_slot.insert_cart(0, cart(3));
    let mut no_carts = System::new(bios(0));

    let cases: [(&mut System, Check); 4] = [
        (&mut other_bios, |e| {
            matches!(e, StateError::BiosMismatch { .. })
        }),
        (&mut swapped, |e| {
            matches!(e, StateError::CartMismatch { slot: 0, .. })
        }),
        (&mut empty_slot, |e| {
            matches!(
                e,
                StateError::CartMismatch {
                    slot: 1,
                    current: None,
                    ..
                }
            )
        }),
        (&mut no_carts, |e| {
            matches!(e, StateError::CartMismatch { slot: 0, .. })
        }),
    ];
    for (sys, check) in cases {
        let before = sys.save_state();
        let err = sys.load_state(&state).unwrap_err();
        assert!(check(&err), "unexpected error {err}");
        assert!(sys.save_state() == before);
    }

    // A state from an empty slot also refuses a machine that has a cart there.
    let mut bare = System::new(bios(0));
    bare.run_frame();
    let mut with_cart = fixture();
    assert!(matches!(
        with_cart.load_state(&bare.save_state()),
        Err(StateError::CartMismatch {
            slot: 0,
            state: None,
            ..
        })
    ));
}

#[test]
fn ejected_cart_banks_still_round_trip() {
    let mut sys = fixture();
    for _ in 0..3 {
        sys.run_frame();
    }
    sys.eject_cart(1);
    for _ in 0..3 {
        sys.run_frame();
    }
    let state = sys.save_state();
    let mut other = System::new(bios(0));
    other.insert_cart(0, cart(3));
    other.load_state(&state).unwrap();
    assert_lockstep(&mut sys, &mut other, 50_000);
}

#[test]
fn failed_writes_and_oversized_reads_are_reported() {
    let dir = temp_dir("write");
    let path = dir.join("keep.gcs");
    let mut sys = fixture();
    sys.run_frame();
    let original = sys.save_state();
    write_file(&path, &original).unwrap();

    // The target is a directory: the save fails and nothing else changes.
    let blocked = dir.join("blocked.gcs");
    fs::create_dir(&blocked).unwrap();
    assert!(write_file(&blocked, &original).is_err());
    assert!(blocked.is_dir());
    // The parent does not exist.
    assert!(write_file(&dir.join("missing").join("x.gcs"), &original).is_err());
    assert!(fs::read(&path).unwrap() == original);
    assert_eq!(
        fs::read_dir(&dir).unwrap().count(),
        2,
        "temporary file left behind"
    );

    let big = dir.join("big.gcs");
    fs::write(&big, vec![0u8; MAX_STATE_SIZE as usize + 1]).unwrap();
    assert!(matches!(read_file(&big), Err(StateError::TooLarge(_))));
    assert!(matches!(
        read_file(&dir.join("absent.gcs")),
        Err(StateError::Io(_))
    ));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn state_size_is_well_below_the_limit() {
    let len = fixture().save_state().len() as u64;
    assert!(len < MAX_STATE_SIZE / 2, "{len}");
}
