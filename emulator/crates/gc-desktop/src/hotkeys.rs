//! Help > Keyboard shortcuts: every hotkey, the console controls as bound
//! now, and the controller extras, in a window and as a printable page.

use eframe::egui;

use crate::DesktopApp;
use crate::controls::{Control, KeyBindings};
use crate::gamepad::{PadBindings, PadFamily, TAP_BUTTONS};

/// One titled table of the reference: (keys, what they do).
pub(crate) struct Section {
    pub(crate) title: &'static str,
    pub(crate) rows: Vec<(String, String)>,
}

/// Shortcuts that never change, by section.
const FIXED: [(&str, &[(&str, &str)]); 3] = [
    (
        "General",
        &[
            ("Ctrl+O", "Open cartridge"),
            ("Ctrl+L", "Game library"),
            ("F11 or Alt+Enter", "Fullscreen"),
            ("Esc", "Leave fullscreen"),
            ("Alt+F4", "Quit"),
        ],
    ),
    (
        "Emulation",
        &[
            ("F5", "Run or pause"),
            ("F2", "Reset"),
            ("F6", "Save state (current slot)"),
            ("F9", "Load state (current slot)"),
            ("Hold Backspace", "Rewind (while keyboard typing is off)"),
            ("F10", "Step one instruction (developer mode)"),
        ],
    ),
    (
        "Tools",
        &[
            ("F3", "Show the touch grid"),
            ("F7", "Colourizer"),
            ("F8", "Keyboard typing on or off"),
        ],
    ),
];

/// The whole reference, with the console controls as bound now.
pub(crate) fn reference(keys: &KeyBindings, pad: &PadBindings, family: PadFamily) -> Vec<Section> {
    let mut sections: Vec<Section> = FIXED
        .iter()
        .map(|(title, rows)| Section {
            title,
            rows: rows
                .iter()
                .map(|(keys, action)| ((*keys).to_owned(), (*action).to_owned()))
                .collect(),
        })
        .collect();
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
         <title>Game.comPLETE keyboard shortcuts</title>\n<style>\n\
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
         </style></head><body>\n<h1>Game.comPLETE keyboard shortcuts</h1>\n\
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
            &self.controls.bindings,
            &self.controls.pad,
            self.gamepads.family(),
        );
        let mut open = true;
        let mut save = false;
        egui::Window::new("Keyboard shortcuts")
            .open(&mut open)
            .resizable(false)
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
                .set_file_name("Game.comPLETE shortcuts.html")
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
                    .any(|keys| keys.split([' ', '+']).any(|word| word == key.name())),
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
