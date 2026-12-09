//! `System::run_frame_sliced` runs the same frame as `run_frame`, stopping
//! between slices for a link cable.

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
fn a_sliced_frame_ends_where_a_plain_one_does() {
    let mut plain = System::new(open_bios());
    let mut sliced = System::new(open_bios());
    let slice = 5_530;
    let mut calls = 0u64;
    for _ in 0..120 {
        plain.run_frame();
        sliced.run_frame_sliced(slice, &mut |_| calls += 1);
    }
    assert_eq!(plain.save_state(), sliced.save_state());
    // One call per slice, the last one of each frame cut short.
    let per_frame = vblank_cycle(2) - vblank_cycle(1);
    let expected = 120 * per_frame.div_ceil(slice);
    assert!(
        calls.abs_diff(expected) <= 120,
        "{calls} calls, about {expected} expected"
    );
}
