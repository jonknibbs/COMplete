//! Hear sampled sound and music together.
//!
//! On the Game.com any tone channel bit in SGC silences the DAC, so games
//! switch their music off to play a voice or sound effect. A patch that
//! changes a game to leave its music on while a sample plays names this
//! enhancement, so the DAC is mixed under the tone channels instead of
//! being muted by them. The enhancement has no state and no CPU hooks; it
//! only sets [`Enhancement::mixes_dac_with_tones`]. Game-specific work (the
//! ROM edits that keep the music running) stays in the patch.

use gc_core::enhance::Enhancement;

pub const ID: &str = "dac-mix";

pub struct DacMix;

impl Enhancement for DacMix {
    fn id(&self) -> &'static str {
        ID
    }

    fn mixes_dac_with_tones(&self) -> bool {
        true
    }
}
