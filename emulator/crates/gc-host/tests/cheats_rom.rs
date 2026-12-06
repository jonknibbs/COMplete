//! ROM integration test of the built-in cheats.

#[path = "../../gc-core/tests/common/roms.rs"]
mod roms;

use gc_core::enhance::Registry;
use gc_core::StopReason;
use roms::*;

#[test]
fn batman_cheats_keep_health_and_lives() {
    let Some(mut system) = batman_route(Registry::NONE, false) else {
        return;
    };
    const HEALTH: usize = 0x02C0;
    const LIVES: usize = 0x02C1;
    assert_eq!(system.bus().ram()[LIVES], 3);
    let start = system.save_state();

    // Standing still beside the first enemy drains health and loses a life
    // (after about 1750 frames).
    for _ in 0..2000 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(system.bus().ram()[LIVES], 2);

    system.load_state(&start).unwrap();
    let cheats = gc_host::cheats::resolve(&["batman-and-robin/no-damage".to_owned()]).unwrap();
    system.set_cheats(cheats).unwrap();
    for _ in 0..2500 {
        assert_eq!(system.run_frame(), StopReason::Done);
        assert_eq!(system.bus().ram()[LIVES], 3);
    }
    assert_eq!(system.bus().ram()[HEALTH], 0x14);

    // Infinite lives alone: health still drains and refills on each death.
    system.load_state(&start).unwrap();
    let cheats = gc_host::cheats::resolve(&["batman-and-robin/infinite-lives".to_owned()]).unwrap();
    system.set_cheats(cheats).unwrap();
    let mut health_lost = false;
    for _ in 0..2500 {
        assert_eq!(system.run_frame(), StopReason::Done);
        assert_eq!(system.bus().ram()[LIVES], 3);
        health_lost |= system.bus().ram()[HEALTH] == 0;
    }
    assert!(health_lost, "Batman never lost a life to test against");
}

