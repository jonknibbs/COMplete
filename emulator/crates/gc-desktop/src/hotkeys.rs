//! Help > Keyboard shortcuts: every hotkey, the console controls as bound
//! now, and the controller extras, in a window and as a printable page.

use eframe::egui;

use crate::DesktopApp;
use crate::controls::{Control, KeyBindings};
use crate::gamepad::{
    FAST_FORWARD_BUTTON, PadBindings, PadFamily, SLOW_MOTION_BUTTON, TAP_BUTTONS,
};

/// One titled table of the reference: (keys, what they do).
pub(crate) struct Section {
    pub(crate) title: &'static str,
    pub(crate) rows: Vec<(String, String)>,
}

/// A shortcut that never changes: one table for the menus, tooltips, the
/// key handling and the reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hotkey {
    OpenCart,
    Library,
    Preferences,
    Fullscreen,
    LeaveFullscreen,
    Quit,
    RunPause,
    Reset,
    SaveState,
    LoadState,
    Rewind,
    FastForward,
    SlowMotion,
    FrameAdvance,
    Step,
    TouchGrid,
    Colourize,
    Typing,
}

impl Hotkey {
    /// In reference order.
    pub(crate) const ALL: [Hotkey; 18] = [
        Hotkey::OpenCart,
        Hotkey::Library,
        Hotkey::Preferences,
        Hotkey::Fullscreen,
        Hotkey::LeaveFullscreen,
        Hotkey::Quit,
        Hotkey::RunPause,
        Hotkey::Reset,
        Hotkey::SaveState,
        Hotkey::LoadState,
        Hotkey::Rewind,
        Hotkey::FastForward,
        Hotkey::SlowMotion,
        Hotkey::FrameAdvance,
        Hotkey::Step,
        Hotkey::TouchGrid,
        Hotkey::Colourize,
        Hotkey::Typing,
    ];

    /// The key that triggers it (with Ctrl for Ctrl+ shortcuts).
    pub(crate) const fn key(self) -> egui::Key {
        match self {
            Hotkey::OpenCart => egui::Key::O,
            Hotkey::Library => egui::Key::L,
            Hotkey::Preferences => egui::Key::Comma,
            Hotkey::Fullscreen => egui::Key::F11,
            Hotkey::LeaveFullscreen => egui::Key::Escape,
            Hotkey::Quit => egui::Key::F4,
            Hotkey::RunPause => egui::Key::F5,
            Hotkey::Reset => egui::Key::F2,
            Hotkey::SaveState => egui::Key::F6,
            Hotkey::LoadState => egui::Key::F9,
            Hotkey::Rewind => egui::Key::Backspace,
            Hotkey::FastForward => egui::Key::Backtick,
            Hotkey::SlowMotion => egui::Key::F1,
            Hotkey::FrameAdvance => egui::Key::F12,
            Hotkey::Step => egui::Key::F10,
            Hotkey::TouchGrid => egui::Key::F3,
            Hotkey::Colourize => egui::Key::F7,
            Hotkey::Typing => egui::Key::F8,
        }
    }

    /// The keys as the reference lists them.
    pub(crate) const fn keys(self) -> &'static str {
        match self {
            Hotkey::OpenCart => "Ctrl+O",
            Hotkey::Library => "Ctrl+L",
            Hotkey::Preferences => "Ctrl+,",
            Hotkey::Fullscreen => "F11 or Alt+Enter",
            Hotkey::LeaveFullscreen => "Esc",
            Hotkey::Quit => "Alt+F4",
            Hotkey::RunPause => "F5",
            Hotkey::Reset => "F2",
            Hotkey::SaveState => "F6",
            Hotkey::LoadState => "F9",
            Hotkey::Rewind => "Hold Backspace",
            Hotkey::FastForward => "Hold `",
            Hotkey::SlowMotion => "F1",
            Hotkey::FrameAdvance => "F12",
            Hotkey::Step => "F10",
            Hotkey::TouchGrid => "F3",
            Hotkey::Colourize => "F7",
            Hotkey::Typing => "F8",
        }
    }

    /// The main keys alone, for menu items: "F11" rather than
    /// "F11 or Alt+Enter".
    pub(crate) fn menu_keys(self) -> &'static str {
        self.keys().split(" or ").next().unwrap_or_default()
    }

    /// `text` with the keys in brackets, for tooltips and labels.
    pub(crate) fn hint(self, text: &str) -> String {
        format!("{text} ({})", self.keys())
    }

    fn action(self) -> &'static str {
        match self {
            Hotkey::OpenCart => "Open cartridge",
            Hotkey::Library => "Game library",
            Hotkey::Preferences => "Preferences",
            Hotkey::Fullscreen => "Fullscreen",
            Hotkey::LeaveFullscreen => "Leave fullscreen",
            Hotkey::Quit => "Quit",
            Hotkey::RunPause => "Run or pause",
            Hotkey::Reset => "Reset",
            Hotkey::SaveState => "Save state (current slot)",
            Hotkey::LoadState => "Load state (current slot)",
            Hotkey::Rewind => "Rewind (while keyboard typing is off)",
            Hotkey::FastForward => "Fast-forward (while keyboard typing is off)",
            Hotkey::SlowMotion => "Slow motion on or off",
            Hotkey::FrameAdvance => "Pause and advance one frame",
            Hotkey::Step => "Step one instruction (developer mode)",
            Hotkey::TouchGrid => "Show the touch grid",
            Hotkey::Colourize => "Colourizer",
            Hotkey::Typing => "Keyboard typing on or off",
        }
    }

    fn section(self) -> &'static str {
        match self {
            Hotkey::OpenCart
            | Hotkey::Library
            | Hotkey::Preferences
            | Hotkey::Fullscreen
            | Hotkey::LeaveFullscreen
            | Hotkey::Quit => "General",
            Hotkey::RunPause
            | Hotkey::Reset
            | Hotkey::SaveState
            | Hotkey::LoadState
            | Hotkey::Rewind
            | Hotkey::FastForward
            | Hotkey::SlowMotion
            | Hotkey::FrameAdvance
            | Hotkey::Step => "Emulation",
            Hotkey::TouchGrid | Hotkey::Colourize | Hotkey::Typing => "Tools",
        }
    }
}

/// The whole reference, with the console controls as bound now.
pub(crate) fn reference(keys: &KeyBindings, pad: &PadBindings, family: PadFamily) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    for hotkey in Hotkey::ALL {
        let row = (hotkey.keys().to_owned(), hotkey.action().to_owned());
        match sections.last_mut() {
            Some(section) if section.title == hotkey.section() => section.rows.push(row),
            _ => sections.push(Section {
                title: hotkey.section(),
                rows: vec![row],
            }),
        }
    }
    sections.push(Section {
        title: "Console controls",
        rows: Control::ALL
            .iter()
            .map(|&control| {
                let key = keys.key(control).name();
                let keys = match pad.button(control) {
                    Some(button) => format!("{key} / {}", family.label(button)),
                    None => key.to_owned(),
                };
                (keys, control.label().to_owned())
            })
            .collect(),
    });
    let taps: Vec<&str> = TAP_BUTTONS
        .iter()
        .filter(|button| !pad.is_bound(**button))
        .map(|&button| family.label(button))
        .collect();
    let mut controller = vec![
        ("Left stick".to_owned(), "D-pad".to_owned()),
        (
            "Right stick".to_owned(),
            "Move the stylus cursor".to_owned(),
        ),
    ];
    if !taps.is_empty() {
        controller.push((taps.join(" or "), "Tap at the stylus cursor".to_owned()));
    }
    for (button, action) in [
        (FAST_FORWARD_BUTTON, "Fast-forward (while held)"),
        (SLOW_MOTION_BUTTON, "Slow motion on or off"),
    ] {
        if !pad.is_bound(button) {
            controller.push((family.label(button).to_owned(), action.to_owned()));
        }
    }
    sections.push(Section {
        title: "Controller",
        rows: controller,
    });
    sections
}

/// The reference as a standalone HTML page laid out for printing.
pub(crate) fn printable_page(sections: &[Section]) -> String {
    let mut page = String::from(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n\
         <title>COMplete keyboard shortcuts</title>\n<style>\n\
         body { font: 11pt system-ui, sans-serif; margin: 2em; color: #111; }\n\
         h1 { font-size: 16pt; margin: 0 0 0.5em; }\n\
         .sections { columns: 2; column-gap: 2em; }\n\
         section { break-inside: avoid; margin-bottom: 1.2em; }\n\
         h2 { font-size: 12pt; margin: 0 0 0.3em; border-bottom: 1px solid #999; }\n\
         table { border-collapse: collapse; width: 100%; }\n\
         td { padding: 2px 6px 2px 0; vertical-align: top; }\n\
         td:first-child { white-space: nowrap; width: 40%; }\n\
         kbd { font: 10pt ui-monospace, monospace; border: 1px solid #aaa; \
         border-radius: 3px; padding: 0 3px; }\n\
         @media print { body { margin: 0; } }\n\
         </style></head><body>\n<h1>COMplete keyboard shortcuts</h1>\n\
         <div class=\"sections\">\n",
    );
    for section in sections {
        page.push_str(&format!(
            "<section><h2>{}</h2><table>\n",
            escape(section.title)
        ));
        for (keys, action) in &section.rows {
            page.push_str(&format!(
                "<tr><td><kbd>{}</kbd></td><td>{}</td></tr>\n",
                escape(keys),
                escape(action)
            ));
        }
        page.push_str("</table></section>\n");
    }
    page.push_str("</div>\n</body></html>\n");
    page
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Opens `path` in the system's default app (a browser, for a page).
fn open_with_system(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut command = {
        // Explorer opens the file in its default app with no shell parsing
        // of the path (cmd's `start` would split it at `&`).
        let mut command = std::process::Command::new("explorer.exe");
        command.arg(path);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg(path);
        command
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(path);
        command
    };
    command.spawn().map(drop)
}

/// The Keyboard shortcuts window's state.
#[derive(Default)]
pub(crate) struct HotkeyWindow {
    pub(crate) open: bool,
    message: Option<String>,
}

impl DesktopApp {
    /// Help > Keyboard shortcuts.
    pub(crate) fn show_hotkeys(&mut self, ctx: &egui::Context) {
        if !self.hotkeys.open {
            return;
        }
        let sections = reference(
            &self.input.controls.bindings,
            &self.input.controls.pad,
            self.input.gamepads.family(),
        );
        let mut open = true;
        let mut save = false;
        egui::Window::new("Keyboard shortcuts")
            .open(&mut open)
            .resizable(false)
            .default_height(640.0)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                for section in &sections {
                    ui.strong(section.title);
                    egui::Grid::new(("hotkeys", section.title))
                        .num_columns(2)
                        .spacing([16.0, 2.0])
                        .show(ui, |ui| {
                            for (keys, action) in &section.rows {
                                ui.monospace(keys);
                                ui.label(action);
                                ui.end_row();
                            }
                        });
                    ui.add_space(6.0);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    save = ui
                        .button("Save printable page…")
                        .on_hover_text("Save this list as a web page and open it to print")
                        .clicked();
                    if let Some(message) = &self.hotkeys.message {
                        ui.label(message);
                    }
                });
            });
        self.hotkeys.open = open;
        if save
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Web page", &["html"])
                .set_file_name("COMplete shortcuts.html")
                .save_file()
        {
            self.hotkeys.message = Some(
                match std::fs::write(&path, printable_page(&sections))
                    .and_then(|()| open_with_system(&path))
                {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(error) => format!("Could not save or open {}: {error}", path.display()),
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gilrs::Button;

    #[test]
    fn every_hotkey_is_listed_once_with_its_key() {
        let sections = reference(&KeyBindings::default(), &PadBindings::default(), PadFamily::Xbox);
        for hotkey in Hotkey::ALL {
            let rows = sections
                .iter()
                .flat_map(|section| &section.rows)
                .filter(|(keys, _)| keys == hotkey.keys())
                .count();
            assert_eq!(rows, 1, "{hotkey:?}");
            // The text names the key that is read (Esc is short for Escape).
            let key = hotkey.key();
            if hotkey != Hotkey::LeaveFullscreen {
                assert!(
                    hotkey.keys().contains(key.name()) || hotkey.keys().contains(key.symbol_or_name()),
                    "{hotkey:?}"
                );
            }
        }
    }

    #[test]
    fn single_key_hotkeys_cannot_be_bound_to_console_controls() {
        for hotkey in Hotkey::ALL {
            let keys = hotkey.keys();
            let combination = keys.starts_with("Ctrl+") || keys.starts_with("Alt+");
            if !combination {
                assert!(
                    crate::controls::unavailable_key_reason(hotkey.key()).is_some(),
                    "{hotkey:?}"
                );
            }
        }
    }

    #[test]
    fn menus_show_the_main_keys_only() {
        assert_eq!(Hotkey::Fullscreen.menu_keys(), "F11");
        assert_eq!(Hotkey::Rewind.menu_keys(), "Hold Backspace");
        assert_eq!(Hotkey::RunPause.hint("Run"), "Run (F5)");
    }

    #[test]
    fn the_reference_shows_the_bindings_in_use() {
        let mut keys = KeyBindings::default();
        let mut pad = PadBindings::default();
        pad.bind(Control::B, Button::RightTrigger);
        keys.bind(Control::A, egui::Key::Z).unwrap();
        let sections = reference(&keys, &pad, PadFamily::of("Xbox Wireless Controller"));
        let row = |title: &str, action: &str| {
            sections
                .iter()
                .find(|section| section.title == title)
                .and_then(|section| section.rows.iter().find(|row| row.1 == action))
                .map(|row| row.0.clone())
        };
        assert_eq!(row("Console controls", "A").as_deref(), Some("Z / A"));
        assert_eq!(row("Controller", "D-pad").as_deref(), Some("Left stick"));
        assert_eq!(
            row("Console controls", "B")
                .as_deref()
                .map(|r| r.ends_with("/ RB")),
            Some(true)
        );
        // RB is now a console button, so only the stick press taps.
        assert_eq!(
            row("Controller", "Tap at the stylus cursor").as_deref(),
            Some("Right stick press")
        );
        assert_eq!(row("General", "Open cartridge").as_deref(), Some("Ctrl+O"));
        let page = printable_page(&sections);
        assert!(page.starts_with("<!DOCTYPE html>"));
        assert!(page.contains("<kbd>F11 or Alt+Enter</kbd>"));
    }

    #[test]
    fn every_reserved_key_is_listed() {
        let sections = reference(
            &KeyBindings::default(),
            &PadBindings::default(),
            PadFamily::Xbox,
        );
        let listed: Vec<&str> = sections
            .iter()
            .flat_map(|section| section.rows.iter().map(|row| row.0.as_str()))
            .collect();
        // Escape and Tab belong to the interface; Copy/Cut/Paste are not keys.
        let skip = [
            egui::Key::Escape,
            egui::Key::Tab,
            egui::Key::Copy,
            egui::Key::Cut,
            egui::Key::Paste,
        ];
        for key in egui::Key::ALL {
            if skip.contains(key) || crate::controls::unavailable_key_reason(*key).is_none() {
                continue;
            }
            assert!(
                listed
                    .iter()
                    .any(|keys| keys
                        .split([' ', '+'])
                        .any(|word| word == key.name() || word == key.symbol_or_name())),
                "{} is reserved but not in the reference",
                key.name()
            );
        }
    }

    #[test]
    fn the_page_escapes_text() {
        let page = printable_page(&[Section {
            title: "A & B",
            rows: vec![("<".to_owned(), "\"x\"".to_owned())],
        }]);
        assert!(
            page.contains("A &amp; B") && page.contains("&lt;") && page.contains("&quot;x&quot;")
        );
    }
}
