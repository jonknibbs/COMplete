//! Keyboard typing: text typed on the PC keyboard is entered through the
//! cartridge's on-screen keyboard (see `gc_host::typing`).

use eframe::egui::{self, Event, Key};
use gc_core::System;
use gc_host::typing::Typist;

use crate::hotkeys::Hotkey;

/// Characters queued beyond this are dropped, so a long paste cannot keep
/// the stylus busy for minutes.
const MAX_QUEUE: usize = 256;

#[derive(Default)]
pub(crate) struct Typing {
    typist: Option<Typist>,
    /// The stylus the typist pressed for the frame under way, if it pressed
    /// one: put back if that frame stops early and resumes (lockstep link
    /// play waiting for the other player).
    pressed: Option<Option<(u8, u8)>>,
}

impl Typing {
    /// Keeps the typist in step with the inserted cart and whether the BIOS
    /// or the cart owns the screen. Returns the keyboards' names, or `None`
    /// if typing is off or nothing on screen has a keyboard profile.
    pub(crate) fn sync(&mut self, enabled: bool, system: Option<&System>) -> Option<String> {
        let profiles = system
            .filter(|_| enabled)
            .map(gc_host::typing::profiles_on)
            .unwrap_or_default();
        let same = |t: &Typist| {
            t.profiles().len() == profiles.len()
                && t.profiles()
                    .iter()
                    .zip(&profiles)
                    .all(|(a, b)| std::ptr::eq(*a, *b))
        };
        if profiles.is_empty() {
            self.typist = None;
            return None;
        }
        let names = profiles
            .iter()
            .map(|p| p.name)
            .collect::<Vec<_>>()
            .join(" / ");
        if !self.typist.as_ref().is_some_and(same) {
            self.typist = Some(Typist::with_profiles(profiles));
        }
        Some(names)
    }

    pub(crate) fn active(&self) -> bool {
        self.typist.is_some()
    }

    /// Characters still to type.
    pub(crate) fn pending(&self) -> usize {
        self.typist.as_ref().map_or(0, Typist::pending)
    }

    /// Queues the text this UI update typed or pasted.
    pub(crate) fn collect(&mut self, input: &egui::InputState) {
        let Some(typist) = &mut self.typist else {
            return;
        };
        for event in &input.events {
            let text = match event {
                Event::Text(text) | Event::Paste(text) => text.as_str(),
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.ctrl && !modifiers.alt && !modifiers.mac_cmd => match key {
                    Key::Enter => "\n",
                    Key::Backspace => "\x08",
                    Key::Tab => "\t",
                    _ => continue,
                },
                _ => continue,
            };
            for ch in text.chars() {
                if typist.pending() < MAX_QUEUE {
                    typist.push(ch);
                }
            }
        }
    }

    /// Presses the next key, if one is due. Call just before each emulated
    /// frame; returns the user's own stylus so it can be restored afterwards.
    /// When `resuming` a frame that stopped early, the typist does not move
    /// on: the key it pressed for that frame is pressed again.
    pub(crate) fn before_frame(&mut self, system: &mut System, resuming: bool) -> Option<(u8, u8)> {
        let user = system.input_mut().stylus;
        if resuming {
            if let Some(pressed) = self.pressed {
                system.input_mut().stylus = pressed;
            }
            return user;
        }
        self.pressed = None;
        if let Some(typist) = &mut self.typist {
            gc_host::typing::step(system, typist);
            let stylus = system.input_mut().stylus;
            self.pressed = (stylus != user).then_some(stylus);
        }
        user
    }

    /// Messages about text that could not be typed.
    pub(crate) fn take_notices(&mut self) -> Vec<String> {
        self.typist
            .as_mut()
            .map(Typist::take_notices)
            .unwrap_or_default()
    }
}

impl Typing {
    /// The status message after keyboard typing is switched `on`, for the
    /// on-screen keyboard `profile` found, if any.
    pub(crate) fn switched_message(on: bool, profile: Option<String>) -> String {
        match (on, profile) {
            (false, _) => "Keyboard typing off".to_owned(),
            (true, Some(name)) => format!(
                "Keyboard typing on: keys type on the {name} on-screen keyboard (arrows still \
                 move; {} to stop)",
                Hotkey::Typing.keys()
            ),
            (true, None) => {
                "Keyboard typing on, but this cartridge has no on-screen keyboard profile"
                    .to_owned()
            }
        }
    }

    /// The status-bar label shown while keyboard typing is switched on.
    pub(crate) fn show_badge(&self, ui: &mut egui::Ui) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if self.active() {
                let pending = self.pending();
                let text = if pending > 0 {
                    format!("⌨ Typing ({pending} queued)")
                } else {
                    "⌨ Typing".to_owned()
                };
                ui.colored_label(crate::theme::tokens(ui).ok, text)
                    .on_hover_text(format!(
                        "Keys type on the cartridge's on-screen keyboard. {} to stop.",
                        Hotkey::Typing.keys()
                    ));
            } else {
                ui.weak("⌨ Typing (no keyboard for this cart)")
                    .on_hover_text(
                        "This cartridge has no on-screen keyboard profile, so keys drive the \
                     buttons as usual.",
                    );
            }
        });
    }
}

/// Keys that produce text, which go to the cart's keyboard while typing is
/// on instead of driving console buttons. Arrows, function keys and the
/// like keep working as buttons and shortcuts.
pub(crate) fn is_typing_key(key: Key) -> bool {
    !matches!(
        key,
        Key::ArrowUp
            | Key::ArrowDown
            | Key::ArrowLeft
            | Key::ArrowRight
            | Key::Escape
            | Key::Insert
            | Key::Delete
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::F1
            | Key::F2
            | Key::F3
            | Key::F4
            | Key::F5
            | Key::F6
            | Key::F7
            | Key::F8
            | Key::F9
            | Key::F10
            | Key::F11
            | Key::F12
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resumed_frame_gets_the_same_key_and_the_typist_waits() {
        let bios = gc_core::Bios::from_bytes(
            &[0; gc_core::bios::INTERNAL_SIZE],
            &[0; gc_core::bios::KERNEL_SIZE],
        )
        .unwrap();
        let mut system = System::new(bios);
        let mut typing = Typing {
            typist: None,
            pressed: Some(Some((5, 6))),
        };
        system.input_mut().stylus = Some((1, 1));
        // The frame stopped early and resumes: the key goes back down, and
        // the user's own stylus is returned to restore afterwards.
        assert_eq!(typing.before_frame(&mut system, true), Some((1, 1)));
        assert_eq!(system.input_mut().stylus, Some((5, 6)));
        // A new frame: no key due, so the user's stylus stays.
        system.input_mut().stylus = Some((1, 1));
        assert_eq!(typing.before_frame(&mut system, false), Some((1, 1)));
        assert_eq!(system.input_mut().stylus, Some((1, 1)));
        assert_eq!(typing.pressed, None);
    }
}
