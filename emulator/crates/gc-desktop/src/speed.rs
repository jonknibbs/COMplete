//! Game speed: fast-forward, slow motion and frame advance.
//!
//! Fast-forward and slow motion change how often emulated frames run
//! ([`crate::pacing::FramePacer::set_rate`]); the machine itself runs as
//! always, so save states, rewind and timing inside the game are unaffected.
//! Fast-forward is silent; slow motion plays its sound at the slower speed.
//! Neither applies while linked to another machine, which must stay in step.
//! (Emulation > Speed is something else: the CPU overclock.)

use eframe::egui;

use crate::hotkeys::Hotkey;
use crate::menus::{Requests, ToolbarRequest};

/// How fast fast-forward runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FastRate {
    X2,
    X3,
    #[default]
    X4,
    X8,
}

impl FastRate {
    pub(crate) const ALL: [FastRate; 4] = [FastRate::X2, FastRate::X3, FastRate::X4, FastRate::X8];

    /// Game speed in percent of real time.
    pub(crate) const fn percent(self) -> u32 {
        match self {
            FastRate::X2 => 200,
            FastRate::X3 => 300,
            FastRate::X4 => 400,
            FastRate::X8 => 800,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            FastRate::X2 => "2×",
            FastRate::X3 => "3×",
            FastRate::X4 => "4×",
            FastRate::X8 => "8×",
        }
    }

    pub(crate) const fn hint(self) -> &'static str {
        "How fast the game runs while fast-forwarding (a slow computer may not reach it)"
    }
}

/// How slow slow motion runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SlowRate {
    #[default]
    Half,
    Quarter,
}

impl SlowRate {
    pub(crate) const ALL: [SlowRate; 2] = [SlowRate::Half, SlowRate::Quarter];

    /// Game speed in percent of real time.
    pub(crate) const fn percent(self) -> u32 {
        match self {
            SlowRate::Half => 50,
            SlowRate::Quarter => 25,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            SlowRate::Half => "½×",
            SlowRate::Quarter => "¼×",
        }
    }

    pub(crate) const fn hint(self) -> &'static str {
        "How fast the game runs in slow motion"
    }
}

/// The stored speeds (`fast_forward=` and `slow_motion=` in `desktop.txt`,
/// in percent).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SpeedSettings {
    pub(crate) fast: FastRate,
    pub(crate) slow: SlowRate,
}

impl SpeedSettings {
    /// The settings-file lines for the speeds that are not the default.
    pub(crate) fn serialize(self) -> String {
        let mut out = String::new();
        if self.fast != FastRate::default() {
            out.push_str(&format!("fast_forward={}\n", self.fast.percent()));
        }
        if self.slow != SlowRate::default() {
            out.push_str(&format!("slow_motion={}\n", self.slow.percent()));
        }
        out
    }

    /// Reads a `fast_forward=` value.
    pub(crate) fn parse_fast(&mut self, value: &str) -> Result<(), &'static str> {
        self.fast = FastRate::ALL
            .into_iter()
            .find(|rate| value.trim().parse() == Ok(rate.percent()))
            .ok_or("fast_forward must be 200, 300, 400 or 800")?;
        Ok(())
    }

    /// Reads a `slow_motion=` value.
    pub(crate) fn parse_slow(&mut self, value: &str) -> Result<(), &'static str> {
        self.slow = SlowRate::ALL
            .into_iter()
            .find(|rate| value.trim().parse() == Ok(rate.percent()))
            .ok_or("slow_motion must be 50 or 25")?;
        Ok(())
    }
}

/// What the game speed is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Normal,
    Fast,
    Slow,
}

/// The session's game speed: what the player has switched on or holds.
#[derive(Default)]
pub(crate) struct GameSpeed {
    /// The fast-forward key is held.
    held: bool,
    /// Emulation > Fast-forward is ticked.
    fast: bool,
    /// Slow motion is on.
    slow: bool,
}

impl GameSpeed {
    /// Fast-forward (held or ticked) wins over slow motion. `remote_link`
    /// (linked to another machine) keeps the speed normal.
    pub(crate) fn mode(&self, remote_link: bool) -> Mode {
        if remote_link {
            Mode::Normal
        } else if self.held || self.fast {
            Mode::Fast
        } else if self.slow {
            Mode::Slow
        } else {
            Mode::Normal
        }
    }

    /// Game speed against real time: 1 is normal.
    pub(crate) fn rate(&self, settings: SpeedSettings, remote_link: bool) -> f64 {
        let percent = match self.mode(remote_link) {
            Mode::Normal => 100,
            Mode::Fast => settings.fast.percent(),
            Mode::Slow => settings.slow.percent(),
        };
        f64::from(percent) / 100.0
    }

    /// Whether sound is off for the speed (fast-forward is silent).
    pub(crate) fn silent(&self, remote_link: bool) -> bool {
        self.mode(remote_link) == Mode::Fast
    }

    /// The fast-forward key went down or up.
    pub(crate) fn hold(&mut self, held: bool) {
        self.held = held;
    }

    /// Emulation > Fast-forward; returns the status message.
    pub(crate) fn toggle_fast(&mut self, settings: SpeedSettings) -> String {
        self.fast = !self.fast;
        if self.fast {
            self.slow = false;
            format!("Fast-forward on ({})", settings.fast.label())
        } else {
            "Fast-forward off".to_owned()
        }
    }

    /// Emulation > Slow motion; returns the status message.
    pub(crate) fn toggle_slow(&mut self, settings: SpeedSettings) -> String {
        self.slow = !self.slow;
        if self.slow {
            self.fast = false;
            format!("Slow motion on ({})", settings.slow.label())
        } else {
            "Slow motion off".to_owned()
        }
    }

    /// The Emulation menu's items; `available` is false with no machine or
    /// while linked to another machine.
    pub(crate) fn menu(
        &self,
        ui: &mut egui::Ui,
        settings: SpeedSettings,
        available: bool,
        requests: &mut Requests,
    ) {
        let unavailable = "Not while linked to another machine, or with no BIOS loaded";
        if ui
            .add_enabled(
                available,
                egui::Button::new(format!("Fast-forward ({})", settings.fast.label()))
                    .selected(self.fast)
                    .shortcut_text(Hotkey::FastForward.menu_keys()),
            )
            .on_hover_text(format!(
                "Run the game faster, without sound, until switched off; or hold {} \
                 (with keyboard typing off) or a controller's right trigger to \
                 fast-forward only while it is held",
                Hotkey::FastForward.key().name()
            ))
            .on_disabled_hover_text(unavailable)
            .clicked()
        {
            requests.push(ToolbarRequest::ToggleFastForward);
            ui.close_menu();
        }
        if ui
            .add_enabled(
                available,
                egui::Button::new(format!("Slow motion ({})", settings.slow.label()))
                    .selected(self.slow)
                    .shortcut_text(Hotkey::SlowMotion.menu_keys()),
            )
            .on_hover_text(
                "Run the game slower until switched off (a controller's left trigger switches it too)",
            )
            .on_disabled_hover_text(unavailable)
            .clicked()
        {
            requests.push(ToolbarRequest::ToggleSlowMotion);
            ui.close_menu();
        }
        if ui
            .add_enabled(
                available,
                egui::Button::new("Advance one frame")
                    .shortcut_text(Hotkey::FrameAdvance.menu_keys()),
            )
            .on_hover_text("Pause, then run one frame at each press; hold the key to keep stepping")
            .on_disabled_hover_text(unavailable)
            .clicked()
        {
            // The menu stays open for the next press.
            requests.push(ToolbarRequest::FrameAdvance);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_forward_wins_and_a_remote_link_keeps_normal_speed() {
        let settings = SpeedSettings::default();
        let mut speed = GameSpeed::default();
        assert_eq!(speed.rate(settings, false), 1.0);
        assert_eq!(speed.toggle_slow(settings), "Slow motion on (½×)");
        assert_eq!(speed.rate(settings, false), 0.5);
        assert!(!speed.silent(false));
        speed.hold(true);
        assert_eq!(speed.rate(settings, false), 4.0);
        assert!(speed.silent(false));
        assert_eq!(speed.rate(settings, true), 1.0);
        assert!(!speed.silent(true));
        speed.hold(false);
        assert_eq!(speed.mode(false), Mode::Slow, "slow motion carries on after the hold");
    }

    #[test]
    fn switching_one_on_switches_the_other_off() {
        let settings = SpeedSettings {
            fast: FastRate::X8,
            slow: SlowRate::Quarter,
        };
        let mut speed = GameSpeed::default();
        speed.toggle_slow(settings);
        assert_eq!(speed.toggle_fast(settings), "Fast-forward on (8×)");
        assert_eq!(speed.toggle_fast(settings), "Fast-forward off");
        assert_eq!(speed.mode(false), Mode::Normal);
        speed.toggle_fast(settings);
        speed.toggle_slow(settings);
        assert_eq!(speed.rate(settings, false), 0.25);
    }

    #[test]
    fn the_speeds_round_trip_and_bad_values_are_refused() {
        assert_eq!(SpeedSettings::default().serialize(), "");
        for fast in FastRate::ALL {
            for slow in SlowRate::ALL {
                let settings = SpeedSettings { fast, slow };
                let mut read = SpeedSettings::default();
                for line in settings.serialize().lines() {
                    let (key, value) = line.split_once('=').unwrap();
                    match key {
                        "fast_forward" => read.parse_fast(value).unwrap(),
                        "slow_motion" => read.parse_slow(value).unwrap(),
                        other => panic!("{other}"),
                    }
                }
                assert_eq!(read, settings);
            }
        }
        let mut settings = SpeedSettings::default();
        for bad in ["", "100", "4x", "-200", "99999999999"] {
            assert!(settings.parse_fast(bad).is_err(), "{bad:?}");
            assert!(settings.parse_slow(bad).is_err(), "{bad:?}");
        }
        assert_eq!(settings, SpeedSettings::default());
    }
}
