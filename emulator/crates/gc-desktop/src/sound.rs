//! The sound style (Preferences > Audio): Original, Enhanced (the default)
//! or Custom, and the host sound options each one turns on. None of them
//! changes the emulated machine, save states or the raw mixer output; they
//! change only what the speaker model, the renderer and the output stage
//! make of it.

use eframe::egui;
use gc_core::audio::{Audio, RenderOptions};
use gc_host::audio_output::OutputProfile;

use crate::app_state::SettingsContext;
use crate::menus::{Requests, ToolbarRequest};

/// A named set of sound options, or the player's own.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum SoundPreset {
    /// The sound chip as the console makes it, pops and all.
    Original,
    /// Every improvement that suits all games.
    #[default]
    Enhanced,
    /// The options in [`SoundSettings::custom`].
    Custom,
}

impl SoundPreset {
    pub(crate) const ALL: [SoundPreset; 3] = [Self::Original, Self::Enhanced, Self::Custom];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Enhanced => "enhanced",
            Self::Custom => "custom",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.id() == id)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Enhanced => "Enhanced",
            Self::Custom => "Custom",
        }
    }

    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::Original => {
                "The sound chip's own output, as the console makes it: \
                 including the pops and the harsh, stepped edges."
            }
            Self::Enhanced => {
                "Cleaner sound for every game: no pops or clicks, no harsh \
                 aliasing or sample whine, a little stereo, and a gentle \
                 output stage."
            }
            Self::Custom => "Choose each option yourself, starting from the style you had.",
        }
    }
}

/// The host sound options a style sets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SoundChoice {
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
    pub(crate) const ORIGINAL: Self = Self {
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
    pub(crate) const ENHANCED: Self = Self {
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
    pub(crate) fn apply(self, audio: &mut Audio) {
        audio.set_smooth_sample_starts(self.smooth_sample_starts);
        audio.set_smooth_note_edges(self.smooth_note_edges);
        audio.set_mix_dac_with_tones(self.mix_samples_with_music);
        audio.set_overlap_samples(self.overlap_samples);
        audio.set_render_options(self.render);
    }
}

/// What the settings file keeps of the sound style.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct SoundSettings {
    pub preset: SoundPreset,
    /// The options Custom uses, kept while another style is chosen.
    pub custom: SoundChoice,
}

impl SoundSettings {
    /// The options in effect.
    pub(crate) fn current(&self) -> SoundChoice {
        match self.preset {
            SoundPreset::Original => SoundChoice::ORIGINAL,
            SoundPreset::Enhanced => SoundChoice::ENHANCED,
            SoundPreset::Custom => self.custom,
        }
    }

    /// Switches to `preset`. Custom starts from the options of the style
    /// that was in use.
    pub(crate) fn choose(&mut self, preset: SoundPreset) {
        if preset == SoundPreset::Custom && self.preset != SoundPreset::Custom {
            self.custom = self.current();
        }
        self.preset = preset;
    }

    /// Reads one settings line; `None` for a name that is not the sound
    /// style's.
    pub(crate) fn read(
        &mut self,
        name: &str,
        value: &str,
        line_no: usize,
    ) -> Option<Result<(), String>> {
        let value = value.trim();
        let flag = || match value {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(format!("line {line_no} must be true or false")),
        };
        let custom = &mut self.custom;
        let result = match name {
            "sound" => SoundPreset::from_id(value)
                .map(|preset| self.preset = preset)
                .ok_or_else(|| format!("line {line_no} sound must be original, enhanced or custom")),
            "smooth_sample_starts" => flag().map(|on| custom.smooth_sample_starts = on),
            "smooth_note_edges" => flag().map(|on| custom.smooth_note_edges = on),
            "mix_samples_with_music" => flag().map(|on| custom.mix_samples_with_music = on),
            "overlap_samples" => flag().map(|on| custom.overlap_samples = on),
            "band_limited" => flag().map(|on| custom.render.band_limited = on),
            "interpolate_samples" => flag().map(|on| custom.render.interpolate_samples = on),
            "smooth_waves" => flag().map(|on| custom.render.smooth_waves = on),
            "stereo_width" => value
                .parse::<u8>()
                .ok()
                .filter(|&v| v <= 100)
                .map(|width| custom.render.stereo_width = width)
                .ok_or_else(|| format!("line {line_no} stereo_width must be 0 to 100")),
            "audio_profile" => OutputProfile::parse(value)
                .map(|output| custom.output = output)
                .ok_or_else(|| format!("line {line_no} must be accurate, speaker or clean")),
            _ => return None,
        };
        Some(result)
    }

    /// After a whole file is read: a file from before the styles existed has
    /// no `sound` line, so one that changed any sound option keeps those
    /// options as Custom.
    pub(crate) fn finish_read(&mut self, had_style: bool) {
        if !had_style && self.custom != SoundChoice::default() {
            self.preset = SoundPreset::Custom;
        }
    }

    /// Writes the lines `read` reads: the style always (so `finish_read`
    /// can tell an older file), the custom options when not their defaults.
    pub(crate) fn serialize(&self, out: &mut String) {
        out.push_str(&format!("sound={}\n", self.preset.id()));
        let (custom, default) = (self.custom, SoundChoice::default());
        for (key, on, default) in [
            ("smooth_sample_starts", custom.smooth_sample_starts, default.smooth_sample_starts),
            ("smooth_note_edges", custom.smooth_note_edges, default.smooth_note_edges),
            ("mix_samples_with_music", custom.mix_samples_with_music, false),
            ("overlap_samples", custom.overlap_samples, false),
            ("band_limited", custom.render.band_limited, false),
            ("interpolate_samples", custom.render.interpolate_samples, false),
            ("smooth_waves", custom.render.smooth_waves, false),
        ] {
            if on != default {
                out.push_str(&format!("{key}={on}\n"));
            }
        }
        if custom.render.stereo_width != 0 {
            out.push_str(&format!("stereo_width={}\n", custom.render.stereo_width));
        }
        if custom.output != default.output {
            out.push_str(&format!("audio_profile={}\n", custom.output.id()));
        }
    }
}

impl SettingsContext<'_> {
    /// Chooses the sound style and options, applies them to the running
    /// machine and remembers them. The machine's state is untouched.
    pub(crate) fn set_sound(&mut self, sound: SoundSettings) {
        if let Some(system) = &mut self.session.system {
            sound.current().apply(system.audio_mut());
        }
        if self.settings.sound != sound {
            self.settings.sound = sound;
            self.settings.save();
        }
        self.session.status = format!("Sound: {}", sound.preset.label());
    }

    /// The three style radios, as the Audio menu and Preferences show them.
    /// Returns whether the style changed.
    pub(crate) fn sound_style_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        let mut sound = self.settings.sound;
        let mut changed = false;
        for preset in SoundPreset::ALL {
            if ui
                .radio(sound.preset == preset, preset.label())
                .on_hover_text(preset.description())
                .clicked()
                && sound.preset != preset
            {
                sound.choose(preset);
                requests.push(ToolbarRequest::SetSound(sound));
                changed = true;
            }
        }
        changed
    }

    /// The style radios and, under them, the options in effect: editable
    /// only for Custom. Returns whether anything changed.
    pub(crate) fn sound_setting(&mut self, ui: &mut egui::Ui, requests: &mut Requests) -> bool {
        ui.label("Sound style");
        if self.sound_style_setting(ui, requests) {
            return true;
        }
        let mut sound = self.settings.sound;
        let custom = sound.preset == SoundPreset::Custom;
        let mut choice = sound.current();
        let mut changed = false;
        ui.indent("sound options", |ui| {
            ui.add_enabled_ui(custom, |ui| {
                if smoothing_options(ui, &mut choice)
                    | sample_playback_options(ui, &mut choice)
                    | render_options(ui, &mut choice.render)
                    | output_options(ui, &mut choice.output)
                {
                    sound.custom = choice;
                    changed = true;
                }
            });
            if !custom {
                ui.weak("Choose Custom to change these.");
            }
        });
        ui.weak("These change only what you hear; the game and save states are unaffected.");
        if changed {
            requests.push(ToolbarRequest::SetSound(sound));
        }
        changed
    }
}

/// Whether digitised sound is muted while a music channel is on, or mixed
/// with the music; and whether a cut-off sample finishes.
fn sample_playback_options(ui: &mut egui::Ui, choice: &mut SoundChoice) -> bool {
    let mix = &mut choice.mix_samples_with_music;
    ui.label("Sample playback");
    let choices = [
        (
            false,
            "Muted while music plays",
            "Digitised sound (voices, effects) is silent whenever a music \
             channel is switched on. This is the usual emulation of the \
             hardware, but it is unverified: Defender in Williams Arcade \
             Classics plays its sound effects this way and is silent.",
        ),
        (
            true,
            "Mixed with music",
            "Digitised sound plays on top of the music channels. Defender's \
             sound effects become audible. Games that switch their music off \
             for samples sound the same either way.",
        ),
    ];
    let mut changed = false;
    for (value, label, hover) in choices {
        if ui.radio(*mix == value, label).on_hover_text(hover).clicked() && *mix != value {
            *mix = value;
            changed = true;
        }
    }
    changed
        | ui.checkbox(&mut choice.overlap_samples, "Let cut-off samples finish (experimental)")
            .on_hover_text(
                "The console plays one sample at a time, so a new voice or \
                 effect stops the one playing mid-word. This lets the old one \
                 finish under the new one. It adds sound the game itself \
                 stopped; the game is unaffected.",
            )
            .changed()
}

/// Smooth sample starts and Smooth note edges.
fn smoothing_options(ui: &mut egui::Ui, choice: &mut SoundChoice) -> bool {
    let starts = ui
        .checkbox(&mut choice.smooth_sample_starts, "Smooth sample starts")
        .on_hover_text(
            "Ease digitised sounds in from silence. Many start far from it \
             and pop, as they do on hardware.",
        )
        .changed();
    let notes = ui
        .checkbox(&mut choice.smooth_note_edges, "Smooth note edges")
        .on_hover_text(
            "Some games' music cuts each note to silence and restarts it at \
             full volume in a single step (Duke Nukem 3D's does this between \
             every note). The sound chip's output jumps at that instant, which \
             makes a faint pop after each note; the real console pops too. \
             With this on, the jump is hidden and its level fades out over \
             about a tenth of a second, too slowly to hear: notes keep their \
             timing and volume, and the pop goes.",
        )
        .changed();
    starts | notes
}

/// The enhanced rendering options.
fn render_options(ui: &mut egui::Ui, render: &mut RenderOptions) -> bool {
    let band = ui
        .checkbox(&mut render.band_limited, "Band-limited")
        .on_hover_text(
            "Renders the sound chip at four times the output rate and filters \
             it down, so high notes and sharp edges no longer fold back as \
             harsh, out-of-tune noise. Adds 0.25 ms of delay.",
        )
        .changed();
    let samples = ui
        .checkbox(&mut render.interpolate_samples, "Smooth samples")
        .on_hover_text(
            "Plays digitised sound (voices, effects, Lost World's music) along \
             a smooth curve through its values instead of a staircase, which \
             removes most of its whine and hiss. The sound runs about 0.25 ms \
             later.",
        )
        .changed();
    let waves = ui
        .checkbox(&mut render.smooth_waves, "Smooth music waves (experimental)")
        .on_hover_text(
            "Glides the two music channels between their 32 wave steps for \
             rounder tones. Some games rely on the stepped sound, so this can \
             make them duller; Enhanced leaves it off.",
        )
        .changed();
    let width = ui
        .add(egui::Slider::new(&mut render.stereo_width, 0..=100).text("Stereo width"))
        .on_hover_text(
            "Spreads the two music channels left and right; the noise channel \
             and digitised sound stay in the middle. The console itself is \
             mono. 0 plays mono.",
        )
        .changed();
    band | samples | waves | width
}

/// The output stage radios.
fn output_options(ui: &mut egui::Ui, output: &mut OutputProfile) -> bool {
    ui.label("Output");
    let mut changed = false;
    for profile in OutputProfile::ALL {
        if ui
            .radio(*output == profile, profile.label())
            .on_hover_text(profile.description())
            .clicked()
            && *output != profile
        {
            *output = profile;
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(lines: &str) -> Result<SoundSettings, String> {
        let mut sound = SoundSettings::default();
        let mut had_style = false;
        for (index, line) in lines.lines().enumerate() {
            let (name, value) = line.split_once('=').unwrap();
            had_style |= name == "sound";
            sound.read(name, value, index + 1).expect("a sound key")?;
        }
        sound.finish_read(had_style);
        Ok(sound)
    }

    #[test]
    fn enhanced_is_the_default_and_original_is_the_plain_chip() {
        let sound = SoundSettings::default();
        assert_eq!(sound.preset, SoundPreset::Enhanced);
        assert_eq!(sound.current(), SoundChoice::ENHANCED);
        let original = SoundChoice::ORIGINAL;
        assert!(!original.render.any());
        assert!(!original.smooth_sample_starts);
        assert!(!original.mix_samples_with_music, "muted, as usually emulated");
        assert_eq!(original.output, OutputProfile::Accurate);
    }

    #[test]
    fn custom_starts_from_the_style_in_use_and_keeps_its_options() {
        let mut sound = SoundSettings::default();
        sound.choose(SoundPreset::Custom);
        assert_eq!(sound.current(), SoundChoice::ENHANCED);
        sound.custom.render.stereo_width = 0;
        sound.choose(SoundPreset::Custom);
        assert_eq!(sound.custom.render.stereo_width, 0, "already Custom");
        sound.choose(SoundPreset::Original);
        assert_eq!(sound.current(), SoundChoice::ORIGINAL);
        assert_eq!(sound.custom.render.stereo_width, 0, "kept for later");
    }

    #[test]
    fn settings_round_trip_through_the_file_lines() {
        for preset in SoundPreset::ALL {
            let mut sound = SoundSettings { preset, custom: SoundChoice::ENHANCED };
            sound.custom.output = OutputProfile::Speaker;
            sound.custom.render.smooth_waves = true;
            sound.custom.overlap_samples = true;
            let mut out = String::new();
            sound.serialize(&mut out);
            assert_eq!(read(out.trim_end()), Ok(sound), "{out}");
        }
        let mut out = String::new();
        SoundSettings::default().serialize(&mut out);
        assert_eq!(out, "sound=enhanced\n");
    }

    #[test]
    fn older_files_keep_their_changed_options_as_custom() {
        // Untouched options: the new default style.
        assert_eq!(read("smooth_sample_starts=true").unwrap().preset, SoundPreset::Enhanced);
        assert_eq!(read("mix_samples_with_music=true").unwrap().preset, SoundPreset::Custom);
        let old = read("audio_profile=speaker\nband_limited=true").unwrap();
        assert_eq!(old.preset, SoundPreset::Custom);
        assert_eq!(old.current().output, OutputProfile::Speaker);
        assert!(old.current().render.band_limited);
        assert!(old.current().smooth_sample_starts, "the old default");
        // A file that names its style keeps it.
        assert_eq!(read("sound=original\nband_limited=true").unwrap().preset, SoundPreset::Original);
    }

    #[test]
    fn bad_values_are_reported() {
        assert!(read("sound=loud").unwrap_err().contains("original, enhanced or custom"));
        assert!(read("stereo_width=101").unwrap_err().contains("0 to 100"));
        assert!(read("audio_profile=loud").unwrap_err().contains("accurate, speaker or clean"));
        assert!(read("smooth_waves=on").unwrap_err().contains("true or false"));
    }
}
