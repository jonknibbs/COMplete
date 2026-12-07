//! Game controllers (PLAN item 32): every connected pad presses the
//! console's buttons, alongside the keyboard. The default layout goes by
//! button position, so Xbox, PlayStation and Switch pads play the same way:
//! the bottom face button is A whatever its label.

use gilrs::{Axis, Button, EventType, Gilrs};

use crate::controls::Control;

/// How often a paused app still reads the controllers.
pub(crate) const IDLE_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// Whether a status message is controller news from [`Gamepads::poll`].
pub(crate) fn is_news(status: &str) -> bool {
    status.starts_with("Controller connected: ") || status.starts_with("Controller disconnected: ")
}

/// How far the left stick must lean to press a direction.
pub(crate) const STICK_THRESHOLD: f32 = 0.5;

/// The pad button that presses each console control by default, by
/// position. Power is left off so it cannot be pressed by accident.
pub(crate) fn default_button(control: Control) -> Option<Button> {
    Some(match control {
        Control::Up => Button::DPadUp,
        Control::Down => Button::DPadDown,
        Control::Left => Button::DPadLeft,
        Control::Right => Button::DPadRight,
        Control::A => Button::South,
        Control::B => Button::East,
        Control::C => Button::West,
        Control::D => Button::North,
        Control::Menu => Button::Select,
        Control::Pause => Button::Start,
        Control::Sound => Button::LeftTrigger,
        Control::Power => return None,
    })
}

/// The console buttons held on one pad: its buttons by the default layout,
/// and the left stick as a second direction pad.
pub(crate) fn held_buttons(pressed: impl Fn(Button) -> bool, axis: impl Fn(Axis) -> f32) -> u16 {
    let (x, y) = (axis(Axis::LeftStickX), axis(Axis::LeftStickY));
    Control::ALL
        .into_iter()
        .filter(|&control| {
            let stick = match control {
                Control::Up => y >= STICK_THRESHOLD,
                Control::Down => y <= -STICK_THRESHOLD,
                Control::Left => x <= -STICK_THRESHOLD,
                Control::Right => x >= STICK_THRESHOLD,
                _ => false,
            };
            stick || default_button(control).is_some_and(&pressed)
        })
        .fold(0, |buttons, control| buttons | control.mask())
}

/// The controllers the app can read, and what they hold.
pub(crate) struct Gamepads {
    gilrs: Option<Gilrs>,
    /// Why controllers cannot be used, when they cannot.
    pub(crate) error: Option<String>,
    /// A pretend pad for tests: its name and the console buttons it holds.
    #[cfg(test)]
    pub(crate) fake: Option<(String, u16)>,
}

impl Default for Gamepads {
    /// No controllers in tests, so runs never depend on the machine's pads.
    fn default() -> Self {
        Self {
            gilrs: None,
            error: None,
            #[cfg(test)]
            fake: None,
        }
    }
}

impl Gamepads {
    /// Opens the system's controller support.
    pub(crate) fn open() -> Self {
        let mut pads = Self::default();
        match Gilrs::new() {
            Ok(gilrs) => pads.gilrs = Some(gilrs),
            Err(gilrs::Error::NotImplemented(gilrs)) => {
                pads.gilrs = Some(gilrs);
                pads.error = Some("Controllers are not supported on this system.".to_owned());
            }
            Err(error) => pads.error = Some(format!("Controllers cannot be used: {error}")),
        }
        pads
    }

    /// Reads the controllers' news since the last call. Returns messages
    /// for pads plugged in or out, for the status bar.
    pub(crate) fn poll(&mut self) -> Vec<String> {
        let Some(gilrs) = &mut self.gilrs else {
            return Vec::new();
        };
        let mut news = Vec::new();
        while let Some(event) = gilrs.next_event() {
            let name = || gilrs.gamepad(event.id).name().to_owned();
            match event.event {
                EventType::Connected => news.push(format!("Controller connected: {}", name())),
                EventType::Disconnected => {
                    news.push(format!("Controller disconnected: {}", name()));
                }
                _ => {}
            }
        }
        news
    }

    /// The console buttons held across all connected pads.
    pub(crate) fn buttons(&self) -> u16 {
        #[cfg(test)]
        if let Some((_, buttons)) = &self.fake {
            return *buttons;
        }
        let Some(gilrs) = &self.gilrs else {
            return 0;
        };
        gilrs
            .gamepads()
            .filter(|(_, pad)| pad.is_connected())
            .fold(0, |buttons, (_, pad)| {
                buttons | held_buttons(|button| pad.is_pressed(button), |axis| pad.value(axis))
            })
    }

    /// Whether controller support is open (a pad may be plugged in later).
    pub(crate) fn has_any(&self) -> bool {
        self.gilrs.is_some()
    }

    /// Names of the connected pads, for the status bar.
    pub(crate) fn connected(&self) -> Vec<String> {
        #[cfg(test)]
        if let Some((name, _)) = &self.fake {
            return vec![name.clone()];
        }
        self.gilrs.as_ref().map_or_else(Vec::new, |gilrs| {
            gilrs
                .gamepads()
                .filter(|(_, pad)| pad.is_connected())
                .map(|(_, pad)| pad.name().to_owned())
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::bus::button;

    #[test]
    fn the_default_layout_goes_by_position() {
        let held = |buttons: &[Button]| held_buttons(|b| buttons.contains(&b), |_| 0.0);
        assert_eq!(held(&[Button::South]), button::A);
        assert_eq!(held(&[Button::East]), button::B);
        assert_eq!(held(&[Button::West]), button::C);
        assert_eq!(held(&[Button::North]), button::D);
        assert_eq!(held(&[Button::Start]), Control::Pause.mask());
        assert_eq!(held(&[Button::Select]), Control::Menu.mask());
        assert_eq!(held(&[Button::LeftTrigger]), Control::Sound.mask());
        assert_eq!(
            held(&[Button::DPadUp, Button::DPadLeft]),
            button::UP | button::LEFT
        );
        // Nothing presses Power.
        assert_eq!(held(&[Button::Mode, Button::RightTrigger2]), 0);
        assert_eq!(default_button(Control::Power), None);
    }

    #[test]
    fn the_left_stick_presses_directions_past_half_way() {
        let stick = |x: f32, y: f32| {
            held_buttons(
                |_| false,
                |axis| match axis {
                    Axis::LeftStickX => x,
                    Axis::LeftStickY => y,
                    _ => 0.0,
                },
            )
        };
        assert_eq!(stick(0.0, 0.0), 0);
        assert_eq!(stick(0.4, -0.4), 0, "inside the dead zone");
        assert_eq!(stick(0.0, 0.8), button::UP, "stick y is up-positive");
        assert_eq!(stick(-0.9, -0.6), button::LEFT | button::DOWN);
    }
}
