//! Game controllers: every connected pad presses the
//! console's buttons, alongside the keyboard. The default layout goes by
//! button position, so Xbox, PlayStation and Switch pads play the same way:
//! the bottom face button is A whatever its label. The Controls window can
//! rebind each control (`gamepad.txt` beside `controls.txt`).

use std::io;
use std::path::Path;

use gilrs::{Axis, Button, EventType, Gilrs};

use crate::controls::Control;
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// The file the pad bindings are kept in, beside `controls.txt`.
pub(crate) const FILE_NAME: &str = "gamepad.txt";

/// How often a paused app still reads the controllers.
pub(crate) const IDLE_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// How often the Controls window refreshes its live preview.
pub(crate) const PREVIEW_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// Whether a status message is controller news from [`Gamepads::poll`].
pub(crate) fn is_news(status: &str) -> bool {
    status.starts_with("Controller connected: ") || status.starts_with("Controller disconnected: ")
}

/// How far the left stick must lean to press a direction.
pub(crate) const STICK_THRESHOLD: f32 = 0.5;

/// Players the pads are split between: one console each in local link play
/// (`crate::local_link`).
pub(crate) const PLAYERS: usize = crate::local_link::MAX_CONSOLES;

/// The pad buttons that can be bound, with their names in `gamepad.txt`
/// (gilrs's positional names).
const BUTTONS: [(Button, &str); 19] = [
    (Button::South, "South"),
    (Button::East, "East"),
    (Button::West, "West"),
    (Button::North, "North"),
    (Button::DPadUp, "DPadUp"),
    (Button::DPadDown, "DPadDown"),
    (Button::DPadLeft, "DPadLeft"),
    (Button::DPadRight, "DPadRight"),
    (Button::LeftTrigger, "LeftTrigger"),
    (Button::RightTrigger, "RightTrigger"),
    (Button::LeftTrigger2, "LeftTrigger2"),
    (Button::RightTrigger2, "RightTrigger2"),
    (Button::Select, "Select"),
    (Button::Start, "Start"),
    (Button::Mode, "Mode"),
    (Button::LeftThumb, "LeftThumb"),
    (Button::RightThumb, "RightThumb"),
    (Button::C, "C"),
    (Button::Z, "Z"),
];

fn button_id(button: Button) -> Option<&'static str> {
    BUTTONS
        .iter()
        .find(|(known, _)| *known == button)
        .map(|(_, id)| *id)
}

fn button_from_id(id: &str) -> Option<Button> {
    BUTTONS
        .iter()
        .find(|(_, known)| *known == id)
        .map(|(button, _)| *button)
}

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

/// Which pad button presses each console control; at most one control per
/// button.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PadBindings {
    buttons: [Option<Button>; Control::ALL.len()],
}

impl Default for PadBindings {
    fn default() -> Self {
        Self {
            buttons: Control::ALL.map(default_button),
        }
    }
}

impl PadBindings {
    pub(crate) fn button(&self, control: Control) -> Option<Button> {
        self.buttons[control as usize]
    }

    /// Whether `button` presses a console control.
    pub(crate) fn is_bound(&self, button: Button) -> bool {
        self.buttons.contains(&Some(button))
    }

    /// Binds `button` to `control`. A control that had it takes the
    /// control's old button; returns that control.
    pub(crate) fn bind(&mut self, control: Control, button: Button) -> Option<Control> {
        let index = control as usize;
        let other = self.buttons.iter().position(|&b| b == Some(button));
        match other {
            Some(other) if other != index => {
                self.buttons.swap(index, other);
                Some(Control::ALL[other])
            }
            _ => {
                self.buttons[index] = Some(button);
                None
            }
        }
    }

    pub(crate) fn unassign(&mut self, control: Control) {
        self.buttons[control as usize] = None;
    }

    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        match crate::app_state::read_config_text(path) {
            Ok(contents) => Self::parse(&contents).map_err(|error| {
                format!("Invalid controller settings in {}: {error}", path.display())
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!(
                "Could not read controller settings from {}: {error}",
                path.display()
            )),
        }
    }

    /// Controls the file leaves out keep their default buttons.
    fn parse(contents: &str) -> Result<Self, String> {
        let mut bindings = Self::default();
        let mut seen = [false; Control::ALL.len()];
        let mut seen_version = false;
        for (index, line) in contents.lines().enumerate() {
            let line_no = index + 1;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (name, value) = line
                .split_once('=')
                .ok_or_else(|| format!("line {line_no} must contain '='"))?;
            let (name, value) = (name.trim(), value.trim());
            if name == "version" {
                if seen_version || value != "1" {
                    return Err(format!("line {line_no} has an invalid version"));
                }
                seen_version = true;
                continue;
            }
            let control = Control::ALL
                .into_iter()
                .find(|control| control.label() == name)
                .ok_or_else(|| format!("line {line_no} has unknown control '{name}'"))?;
            if std::mem::replace(&mut seen[control as usize], true) {
                return Err(format!("line {line_no} repeats control '{name}'"));
            }
            bindings.buttons[control as usize] = match value {
                "none" => None,
                id => Some(
                    button_from_id(id)
                        .ok_or_else(|| format!("line {line_no} has unknown button '{id}'"))?,
                ),
            };
        }
        if !seen_version {
            return Err("missing settings version".to_owned());
        }
        for (index, button) in bindings.buttons.iter().enumerate() {
            if button.is_some() && bindings.buttons[..index].contains(button) {
                return Err(format!(
                    "{} is assigned to more than one control",
                    button.and_then(button_id).unwrap_or("A button")
                ));
            }
        }
        Ok(bindings)
    }

    fn serialize(&self) -> String {
        let mut out = String::from("# Game.com controller buttons\nversion=1\n");
        for control in Control::ALL {
            let id = self.button(control).and_then(button_id).unwrap_or("none");
            out.push_str(&format!("{}={id}\n", control.label()));
        }
        out
    }

    pub(crate) fn save(&self, path: &Path) -> io::Result<()> {
        crate::settings::write_atomic(path, self.serialize().as_bytes())
    }
}

/// The maker's button names to show, guessed from the pad's name.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum PadFamily {
    #[default]
    Xbox,
    PlayStation,
    Switch,
}

impl PadFamily {
    pub(crate) fn of(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        if [
            "playstation",
            "dualshock",
            "dualsense",
            "ps3",
            "ps4",
            "ps5",
            "sony",
        ]
        .iter()
        .any(|word| name.contains(word))
            || name == "wireless controller"
        {
            Self::PlayStation
        } else if ["switch", "pro controller", "joy-con", "nintendo"]
            .iter()
            .any(|word| name.contains(word))
        {
            Self::Switch
        } else {
            Self::Xbox
        }
    }

    /// The name printed on `button` on this family's pads.
    pub(crate) fn label(self, button: Button) -> &'static str {
        use PadFamily::*;
        match (self, button) {
            (Xbox, Button::South) => "A",
            (Xbox, Button::East) => "B",
            (Xbox, Button::West) => "X",
            (Xbox, Button::North) => "Y",
            (PlayStation, Button::South) => "Cross",
            (PlayStation, Button::East) => "Circle",
            (PlayStation, Button::West) => "Square",
            (PlayStation, Button::North) => "Triangle",
            (Switch, Button::South) => "B",
            (Switch, Button::East) => "A",
            (Switch, Button::West) => "Y",
            (Switch, Button::North) => "X",
            (Xbox, Button::LeftTrigger) => "LB",
            (Xbox, Button::RightTrigger) => "RB",
            (Xbox, Button::LeftTrigger2) => "LT",
            (Xbox, Button::RightTrigger2) => "RT",
            (Xbox, Button::Select) => "View",
            (Xbox, Button::Start) => "Menu",
            (Xbox, Button::Mode) => "Guide",
            (PlayStation, Button::LeftTrigger) => "L1",
            (PlayStation, Button::RightTrigger) => "R1",
            (PlayStation, Button::LeftTrigger2) => "L2",
            (PlayStation, Button::RightTrigger2) => "R2",
            (PlayStation, Button::Select) => "Share",
            (PlayStation, Button::Start) => "Options",
            (PlayStation, Button::Mode) => "PS",
            (Switch, Button::LeftTrigger) => "L",
            (Switch, Button::RightTrigger) => "R",
            (Switch, Button::LeftTrigger2) => "ZL",
            (Switch, Button::RightTrigger2) => "ZR",
            (Switch, Button::Select) => "−",
            (Switch, Button::Start) => "+",
            (Switch, Button::Mode) => "Home",
            (_, Button::DPadUp) => "D-pad up",
            (_, Button::DPadDown) => "D-pad down",
            (_, Button::DPadLeft) => "D-pad left",
            (_, Button::DPadRight) => "D-pad right",
            (PlayStation, Button::LeftThumb) => "L3",
            (PlayStation, Button::RightThumb) => "R3",
            (_, Button::LeftThumb) => "Left stick press",
            (_, Button::RightThumb) => "Right stick press",
            (_, Button::C) => "C",
            (_, Button::Z) => "Z",
            _ => "Other button",
        }
    }
}

/// The console buttons held on one pad: its buttons by `bindings`, and the
/// left stick as a second direction pad.
pub(crate) fn held_buttons(
    pressed: impl Fn(Button) -> bool,
    axis: impl Fn(Axis) -> f32,
    bindings: &PadBindings,
) -> u16 {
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
            stick || bindings.button(control).is_some_and(&pressed)
        })
        .fold(0, |buttons, control| buttons | control.mask())
}

/// How far the right stick moves the stylus cursor at full lean, in console
/// pixels a second: about a screen width a second.
pub(crate) const CURSOR_SPEED: f32 = 220.0;
/// Right-stick lean ignored, so a resting stick does not drift.
pub(crate) const CURSOR_DEAD_ZONE: f32 = 0.2;
/// How long the cursor stays drawn after the stick or tap button was last used.
pub(crate) const CURSOR_SHOW_SECONDS: f64 = 3.0;
/// The buttons that tap the stylus at the cursor, when no console control
/// uses them: RB/R1/R, and pressing the right stick.
pub(crate) const TAP_BUTTONS: [Button; 2] = [Button::RightTrigger, Button::RightThumb];

/// Fast-forwards while held (RT), unless bound to a console control.
pub(crate) const FAST_FORWARD_BUTTON: Button = Button::RightTrigger2;

/// Switches slow motion on or off at a press (LT), unless bound to a console
/// control.
pub(crate) const SLOW_MOTION_BUTTON: Button = Button::LeftTrigger2;

/// The stylus cursor the right stick moves over the screen, in console
/// pixels.
#[derive(Default)]
pub(crate) struct PadCursor {
    pos: Option<(f32, f32)>,
    last_used: f64,
    /// Whether a tap button was held last update.
    tap_held: bool,
    /// Whether the held tap began while the cursor was hidden, so it only
    /// shows the cursor instead of touching somewhere unseen.
    tap_blocked: bool,
}

impl PadCursor {
    /// Moves the cursor by the stick's lean over `dt` seconds. The cursor
    /// appears at the screen's centre the first time it is used. Returns
    /// whether it moved.
    pub(crate) fn update(&mut self, (x, y): (f32, f32), tapping: bool, dt: f32, now: f64) -> bool {
        let lean = x.hypot(y);
        let moving = lean > CURSOR_DEAD_ZONE;
        if tapping && !self.tap_held {
            self.tap_blocked = self.visible(now).is_none();
        }
        self.tap_held = tapping;
        if !moving && !tapping {
            return false;
        }
        self.last_used = now;
        let (width, height) = (SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32);
        let pos = self.pos.get_or_insert((width / 2.0, height / 2.0));
        if moving {
            // Gentle near the centre for aiming, quick at full lean.
            let strength = ((lean - CURSOR_DEAD_ZONE) / (1.0 - CURSOR_DEAD_ZONE)).min(1.0);
            let step = CURSOR_SPEED * strength * strength * dt.clamp(0.0, 0.1) / lean;
            // Stick y is up-positive; screen y grows downward.
            pos.0 = (pos.0 + x * step).clamp(0.0, width - 1.0);
            pos.1 = (pos.1 - y * step).clamp(0.0, height - 1.0);
        }
        moving
    }

    /// The pixel to draw the cursor on, while it has been used recently.
    pub(crate) fn visible(&self, now: f64) -> Option<(u32, u32)> {
        self.pixel()
            .filter(|_| now - self.last_used < CURSOR_SHOW_SECONDS)
    }

    /// The console pixel the cursor is on.
    pub(crate) fn pixel(&self) -> Option<(u32, u32)> {
        self.pos.map(|(x, y)| (x as u32, y as u32))
    }

    /// The pixel a held tap button touches: none if the tap began while
    /// the cursor was hidden.
    pub(crate) fn touch(&self) -> Option<(u32, u32)> {
        (self.tap_held && !self.tap_blocked)
            .then(|| self.pixel())
            .flatten()
    }

    /// Seconds until the cursor hides, if it is showing.
    pub(crate) fn hides_in(&self, now: f64) -> Option<f64> {
        self.visible(now)
            .map(|_| CURSOR_SHOW_SECONDS - (now - self.last_used))
    }
}

/// What happened on the pads since the last poll.
#[derive(Default)]
pub(crate) struct PadNews {
    /// Pads plugged in or out, for the status bar.
    pub(crate) messages: Vec<String>,
    /// Buttons pressed down, in order, for binding in the Controls window.
    pub(crate) pressed: Vec<Button>,
}

/// The controllers the app can read, and what they hold.
pub(crate) struct Gamepads {
    gilrs: Option<Gilrs>,
    /// Why controllers cannot be used, when they cannot.
    pub(crate) error: Option<String>,
    /// A pretend pad for tests: its name and the buttons it holds.
    #[cfg(test)]
    pub(crate) fake: Option<(String, Vec<Button>)>,
    /// Buttons the pretend pad reports pressed at the next poll.
    #[cfg(test)]
    pub(crate) fake_pressed: Vec<Button>,
    /// The pretend pad's right stick.
    #[cfg(test)]
    pub(crate) fake_stick: (f32, f32),
    /// Consoles linked here: only the first pad moves and taps the stylus
    /// cursor (the others play the other consoles).
    pub(crate) first_pad_stylus: bool,
}

impl Default for Gamepads {
    /// No controllers in tests, so runs never depend on the machine's pads.
    fn default() -> Self {
        Self {
            gilrs: None,
            error: None,
            #[cfg(test)]
            fake: None,
            #[cfg(test)]
            fake_pressed: Vec::new(),
            #[cfg(test)]
            fake_stick: (0.0, 0.0),
            first_pad_stylus: false,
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

    /// Reads the controllers' news since the last call.
    pub(crate) fn poll(&mut self) -> PadNews {
        let mut news = PadNews::default();
        #[cfg(test)]
        news.pressed.append(&mut self.fake_pressed);
        let Some(gilrs) = &mut self.gilrs else {
            return news;
        };
        while let Some(event) = gilrs.next_event() {
            let name = || gilrs.gamepad(event.id).name().to_owned();
            match event.event {
                EventType::Connected => {
                    news.messages
                        .push(format!("Controller connected: {}", name()));
                }
                EventType::Disconnected => {
                    news.messages
                        .push(format!("Controller disconnected: {}", name()));
                }
                EventType::ButtonPressed(button, _) if button != Button::Unknown => {
                    news.pressed.push(button);
                }
                _ => {}
            }
        }
        news
    }

    /// The console buttons held across all connected pads.
    pub(crate) fn buttons(&self, bindings: &PadBindings) -> u16 {
        self.buttons_per_player(bindings)
            .iter()
            .fold(0, |all, &held| all | held)
    }

    /// The console buttons held on each of the first three connected pads,
    /// and across the rest: players 1 to 4's in local link play.
    pub(crate) fn buttons_per_player(&self, bindings: &PadBindings) -> [u16; PLAYERS] {
        let mut buttons = [0; PLAYERS];
        #[cfg(test)]
        if let Some((_, held)) = &self.fake {
            buttons[0] = held_buttons(|button| held.contains(&button), |_| 0.0, bindings);
            return buttons;
        }
        let Some(gilrs) = &self.gilrs else {
            return buttons;
        };
        let connected = gilrs.gamepads().filter(|(_, pad)| pad.is_connected());
        for (n, (_, pad)) in connected.enumerate() {
            buttons[n.min(PLAYERS - 1)] |= held_buttons(
                |button| pad.is_pressed(button),
                |axis| pad.value(axis),
                bindings,
            );
        }
        buttons
    }

    /// The right stick leaning furthest across the connected pads.
    pub(crate) fn right_stick(&self) -> (f32, f32) {
        #[cfg(test)]
        if self.fake.is_some() {
            return self.fake_stick;
        }
        let Some(gilrs) = &self.gilrs else {
            return (0.0, 0.0);
        };
        gilrs
            .gamepads()
            .filter(|(_, pad)| pad.is_connected())
            .take(self.stylus_pads())
            .map(|(_, pad)| (pad.value(Axis::RightStickX), pad.value(Axis::RightStickY)))
            .fold((0.0, 0.0), |best: (f32, f32), stick| {
                if stick.0.hypot(stick.1) > best.0.hypot(best.1) {
                    stick
                } else {
                    best
                }
            })
    }

    /// Whether a tap button is held on any pad. A tap button bound to a
    /// console control presses that control instead.
    pub(crate) fn tapping(&self, bindings: &PadBindings) -> bool {
        self.holding(&TAP_BUTTONS, bindings, self.stylus_pads())
    }

    /// Whether the fast-forward button is held on any pad, and whether the
    /// slow-motion button is among those just `pressed`. A button bound to a
    /// console control presses that control instead.
    pub(crate) fn speed_buttons(&self, bindings: &PadBindings, pressed: &[Button]) -> (bool, bool) {
        (
            self.holding(&[FAST_FORWARD_BUTTON], bindings, usize::MAX),
            !bindings.is_bound(SLOW_MOTION_BUTTON) && pressed.contains(&SLOW_MOTION_BUTTON),
        )
    }

    /// Whether one of `buttons` that no console control uses is held on one
    /// of the first `pads` connected pads.
    fn holding(&self, buttons: &[Button], bindings: &PadBindings, pads: usize) -> bool {
        let free = |button: &&Button| !bindings.is_bound(**button);
        #[cfg(test)]
        if let Some((_, held)) = &self.fake {
            return buttons.iter().filter(free).any(|b| held.contains(b));
        }
        let Some(gilrs) = &self.gilrs else {
            return false;
        };
        gilrs
            .gamepads()
            .filter(|(_, pad)| pad.is_connected())
            .take(pads)
            .any(|(_, pad)| buttons.iter().filter(free).any(|&b| pad.is_pressed(b)))
    }

    /// How many pads, in connection order, work the stylus cursor.
    fn stylus_pads(&self) -> usize {
        if self.first_pad_stylus { 1 } else { usize::MAX }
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

    /// Whose button names to show: the first connected pad's.
    pub(crate) fn family(&self) -> PadFamily {
        self.connected()
            .first()
            .map_or_else(PadFamily::default, |name| PadFamily::of(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::bus::button;

    fn held(buttons: &[Button]) -> u16 {
        held_buttons(|b| buttons.contains(&b), |_| 0.0, &PadBindings::default())
    }

    #[test]
    fn the_default_layout_goes_by_position() {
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
                &PadBindings::default(),
            )
        };
        assert_eq!(stick(0.0, 0.0), 0);
        assert_eq!(stick(0.4, -0.4), 0, "inside the dead zone");
        assert_eq!(stick(0.0, 0.8), button::UP, "stick y is up-positive");
        assert_eq!(stick(-0.9, -0.6), button::LEFT | button::DOWN);
    }

    #[test]
    fn binding_a_used_button_swaps_and_files_round_trip() {
        let mut bindings = PadBindings::default();
        // B's button goes to A, and A's to B.
        assert_eq!(bindings.bind(Control::A, Button::East), Some(Control::B));
        assert_eq!(bindings.button(Control::A), Some(Button::East));
        assert_eq!(bindings.button(Control::B), Some(Button::South));
        // A free button just binds.
        assert_eq!(bindings.bind(Control::Power, Button::Mode), None);
        bindings.unassign(Control::Sound);
        let held_with = |bindings: &PadBindings, buttons: &[Button]| {
            held_buttons(|b| buttons.contains(&b), |_| 0.0, bindings)
        };
        assert_eq!(held_with(&bindings, &[Button::East]), button::A);
        assert_eq!(held_with(&bindings, &[Button::LeftTrigger]), 0);

        let parsed = PadBindings::parse(&bindings.serialize()).unwrap();
        assert_eq!(parsed, bindings);
        // Controls left out keep their defaults.
        let partial = PadBindings::parse("version=1\nA=North\nD=South\n").unwrap();
        assert_eq!(partial.button(Control::A), Some(Button::North));
        assert_eq!(partial.button(Control::Up), Some(Button::DPadUp));
        for (contents, error) in [
            ("A=South\n", "missing settings version"),
            ("version=1\nA=Jump\n", "unknown button"),
            ("version=1\nFire=South\n", "unknown control"),
            ("version=1\nA=East\n", "more than one control"),
            ("version=1\nA=South\nA=South\n", "repeats control"),
        ] {
            let result = PadBindings::parse(contents).unwrap_err();
            assert!(result.contains(error), "{contents:?}: {result}");
        }
    }

    #[test]
    fn the_right_stick_moves_the_cursor_with_a_dead_zone() {
        let mut cursor = PadCursor::default();
        assert!(!cursor.update((0.1, 0.1), false, 0.016, 0.0), "dead zone");
        assert_eq!(cursor.visible(0.0), None);
        // A tenth of a second at full lean moves CURSOR_SPEED / 10 pixels.
        cursor.update((1.0, 0.0), false, 0.1, 0.0);
        assert_eq!(cursor.visible(0.0), Some((122, 80)));
        // Half a second more runs into the edge.
        for step in 0..30 {
            cursor.update((1.0, 0.0), false, 1.0 / 60.0, step as f64 / 60.0);
        }
        assert_eq!(cursor.visible(0.5), Some((199, 80)), "clamped at the edge");
        // Up on the stick is up on the screen; half lean is slower.
        let before = cursor.pixel().unwrap().1;
        cursor.update((0.0, 0.6), false, 0.1, 1.0);
        let after = cursor.pixel().unwrap().1;
        assert!(after < before && before - after < 10, "{before} -> {after}");
        // It hides a while after it was last used.
        assert!(cursor.visible(1.0 + CURSOR_SHOW_SECONDS - 0.1).is_some());
        assert_eq!(cursor.visible(1.0 + CURSOR_SHOW_SECONDS), None);
        // A tap while hidden only shows the cursor; the next one touches.
        let later = 10.0;
        cursor.update((0.0, 0.0), true, 0.016, later);
        assert_eq!(cursor.touch(), None, "no unseen tap");
        assert!(cursor.visible(later).is_some());
        cursor.update((0.0, 0.0), false, 0.016, later + 0.1);
        cursor.update((0.0, 0.0), true, 0.016, later + 0.2);
        assert_eq!(cursor.touch(), cursor.pixel());
    }

    #[test]
    fn button_names_follow_the_pad() {
        assert_eq!(PadFamily::of("Xbox Wireless Controller"), PadFamily::Xbox);
        assert_eq!(
            PadFamily::of("DualSense Wireless Controller"),
            PadFamily::PlayStation
        );
        assert_eq!(PadFamily::of("Wireless Controller"), PadFamily::PlayStation);
        assert_eq!(
            PadFamily::of("Nintendo Switch Pro Controller"),
            PadFamily::Switch
        );
        assert_eq!(PadFamily::of("Generic USB Gamepad"), PadFamily::Xbox);
        // The bottom button by each maker's name.
        assert_eq!(PadFamily::Xbox.label(Button::South), "A");
        assert_eq!(PadFamily::PlayStation.label(Button::South), "Cross");
        assert_eq!(PadFamily::Switch.label(Button::South), "B");
        assert_eq!(PadFamily::Switch.label(Button::LeftTrigger2), "ZL");
        // Every bindable button has a name in each family.
        for family in [PadFamily::Xbox, PadFamily::PlayStation, PadFamily::Switch] {
            for (button, _) in BUTTONS {
                assert_ne!(
                    family.label(button),
                    "Other button",
                    "{family:?} {button:?}"
                );
            }
        }
    }
}
