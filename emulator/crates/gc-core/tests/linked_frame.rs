//! `System::run_frame_linked` runs the same frame as `run_frame`, stopping
//! where a link cable asks, and can wait for the other machine mid-frame.

use gc_core::system::vblank_cycle;
use gc_core::{Bios, System};

fn open_bios() -> Bios {
    Bios::from_bytes(
        include_bytes!("../../../demo/open-internal.bin"),
        include_bytes!("../../../demo/open-kernel.bin"),
    )
    .unwrap()
}

#[test]
fn a_linked_frame_ends_where_a_plain_one_does() {
    let mut plain = System::new(open_bios());
    let mut linked = System::new(open_bios());
    let slice = 5_530;
    let mut calls = 0u64;
    for _ in 0..120 {
        plain.run_frame();
        linked.run_frame_linked(&mut |_, now| {
            calls += 1;
            Some(now + slice)
        });
    }
    assert_eq!(plain.save_state(), linked.save_state());
    // One call per slice, the last one of each frame cut short.
    let per_frame = vblank_cycle(2) - vblank_cycle(1);
    let expected = 120 * per_frame.div_ceil(slice);
    assert!(
        calls.abs_diff(expected) <= 120,
        "{calls} calls, about {expected} expected"
    );
}

#[test]
fn a_frame_that_waits_for_the_link_carries_on_where_it_stopped() {
    let mut plain = System::new(open_bios());
    let mut linked = System::new(open_bios());
    let mut calls = 0;
    let mut stops = 0;
    while linked.frame() < 30 {
        let before = linked.frame();
        linked.run_frame_linked(&mut |_, now| {
            calls += 1;
            // Every seventh call the other machine is not ready yet.
            (calls % 7 != 0).then_some(now + 3_000)
        });
        if linked.frame() == before {
            stops += 1;
        }
    }
    for _ in 0..30 {
        plain.run_frame();
    }
    assert!(stops > 20, "{stops} waits");
    assert_eq!(plain.save_state(), linked.save_state());
}
