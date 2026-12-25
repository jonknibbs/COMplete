//! The host sound options and the two named sets of them, Original and
//! Enhanced. The desktop's sound styles and `gc-cli bench` share them, so the
//! bench times what players hear.

use gc_core::audio::{Audio, RenderOptions};

use crate::audio_output::OutputProfile;

/// The host sound options a style sets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SoundChoice {
    /// Ease direct-DAC sample starts in (see `Audio::set_smooth_sample_starts`).
    pub smooth_sample_starts: bool,
    /// Absorb the clicks of one-step volume changes (see
    /// `Audio::set_smooth_note_edges`).
    pub smooth_note_edges: bool,
    /// Hear digitised sound mixed with the music channels instead of muted
    /// by them (see `Audio::set_mix_dac_with_tones`).
    pub mix_samples_with_music: bool,
    /// Let a sample the game cuts off finish under the new one (see
    /// `Audio::set_overlap_samples`).
    pub overlap_samples: bool,
    /// The host output stage (see `gc_host::audio_output`).
    pub output: OutputProfile,
    /// Enhanced rendering (see `Audio::set_render_options`).
    pub render: RenderOptions,
}

impl Default for SoundChoice {
    /// What a settings file means by leaving the custom keys out: the
    /// options' defaults from before the styles existed.
    fn default() -> Self {
        Self { smooth_sample_starts: true, ..Self::ORIGINAL }
    }
}

impl SoundChoice {
    pub const ORIGINAL: Self = Self {
        smooth_sample_starts: false,
        smooth_note_edges: false,
        mix_samples_with_music: false,
        overlap_samples: false,
        output: OutputProfile::Accurate,
        render: RenderOptions {
            band_limited: false,
            interpolate_samples: false,
            smooth_waves: false,
            stereo_width: 0,
        },
    };

    /// Smooth music waves stays off: some games rely on the stepped sound.
    /// Mixing samples with music only adds sound games would otherwise mute
    /// (Defender's effects); games that stop their music for samples sound
    /// the same. Overlapping samples stays off while it is experimental:
    /// it adds sound the game itself stopped.
    pub const ENHANCED: Self = Self {
        smooth_sample_starts: true,
        smooth_note_edges: true,
        mix_samples_with_music: true,
        overlap_samples: false,
        output: OutputProfile::Clean,
        render: RenderOptions {
            band_limited: true,
            interpolate_samples: true,
            smooth_waves: false,
            stereo_width: 50,
        },
    };

    /// Sets the machine-side options on `audio` (the output stage is the
    /// host's, read at playback).
    pub fn apply(self, audio: &mut Audio) {
        audio.set_smooth_sample_starts(self.smooth_sample_starts);
        audio.set_smooth_note_edges(self.smooth_note_edges);
        audio.set_mix_dac_with_tones(self.mix_samples_with_music);
        audio.set_overlap_samples(self.overlap_samples);
        audio.set_render_options(self.render);
    }
}
