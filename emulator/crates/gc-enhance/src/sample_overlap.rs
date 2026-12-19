//! Let a sample that a game cuts off finish under the one that replaced it.
//!
//! The console plays one sample at a time, so a new sound stops the old one
//! mid-word. A patch that changes a game to start sounds it would otherwise
//! skip names this enhancement, so the cut-off sample keeps playing in the
//! emulator's speaker mix. The enhancement has no state and no CPU hooks; it
//! only sets [`Enhancement::overlaps_samples`].

use gc_core::enhance::Enhancement;

pub const ID: &str = "sample-overlap";

pub struct SampleOverlap;

impl Enhancement for SampleOverlap {
    fn id(&self) -> &'static str {
        ID
    }

    fn overlaps_samples(&self) -> bool {
        true
    }
}
