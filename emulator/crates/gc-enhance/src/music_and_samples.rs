//! Hear music and sampled sound together, and let cut-off samples finish.
//!
//! On the Game.com any tone channel bit in SGC silences the DAC, so games
//! switch their music off to play a voice or sound effect, and the one DAC
//! plays one sample at a time, so a new sound stops the old one. A patch
//! that keeps a game's music on while a sample plays names this
//! enhancement: the DAC is then mixed under the tone channels instead of
//! being muted by them ([`Enhancement::mixes_dac_with_tones`]), and a
//! sample the BIOS player cuts off finishes in the speaker mix
//! ([`Enhancement::overlaps_samples`]). It has no state and no CPU hooks;
//! the game-specific ROM edits stay in the patch.

use gc_core::enhance::Enhancement;

pub const ID: &str = "music-and-samples";

pub struct MusicAndSamples;

impl Enhancement for MusicAndSamples {
    fn id(&self) -> &'static str {
        ID
    }

    fn mixes_dac_with_tones(&self) -> bool {
        true
    }

    fn overlaps_samples(&self) -> bool {
        true
    }
}
