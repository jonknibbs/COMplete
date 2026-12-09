//! Tools > Web Link PC: the emulator plays the PC end of the Tiger Web Link
//! cable (see `gc_host::link::web_link`).

use eframe::egui;
use gc_core::System;
use gc_host::link::web_link::{
    Command, LogEntry, MAX_NAME, MAX_TEXT, Outcome, RECORD_SIZE, Record, WebLinkPc,
};
use gc_host::link::{LinkPeer, LinkPort};
use std::path::Path;

/// Header title of the Tiger Web Link cartridge.
const WEB_LINK_TITLE: &str = "PCConnect";

#[derive(Default)]
pub(crate) struct WebLinkWindow {
    pub(crate) open: bool,
    pub(crate) pc: WebLinkPc,
    pub(crate) message: String,
    pub(crate) record_name: String,
    /// The last record list received.
    pub(crate) records: Option<Vec<Record>>,
    pub(crate) selected: Option<usize>,
    /// The last record fetched by name.
    pub(crate) fetched: Option<Record>,
    /// Result of the last finished command (or file action), and whether it failed.
    pub(crate) status: Option<(String, bool)>,
    /// Notices rewinds and resets.
    port: LinkPort,
    rect: Option<egui::Rect>,
}

impl WebLinkWindow {
    /// Exchanges link bytes after an emulated frame. With the window closed
    /// the cable is unplugged: whatever the console sends is dropped.
    pub(crate) fn frame_completed(&mut self, system: &mut System) {
        if self.port.rewound(system.frame()) {
            self.unplug();
        }
        let uart = system.link_mut();
        // The PC's lines, or no cable: high either way.
        uart.set_far_handshake(self.pc.handshake());
        if !self.open {
            uart.take_sent();
            return;
        }
        self.pc.frame(uart);
        for outcome in self.pc.take_finished() {
            self.apply(outcome);
        }
    }

    /// The machine was reset, rewound or loaded: the cart no longer knows
    /// about the link.
    pub(crate) fn unplug(&mut self) {
        let was_active = self.pc.busy() || self.pc.connected();
        self.pc.unplug();
        if was_active {
            self.status = Some((
                "Link dropped: the machine was reset or rewound".into(),
                true,
            ));
        }
    }

    fn apply(&mut self, outcome: Outcome) {
        match &outcome {
            Outcome::Records(records) => {
                self.records = Some(records.clone());
                if self.selected.is_some_and(|i| !records[i].in_use()) {
                    self.selected = None;
                }
            }
            Outcome::Record(record) => self.fetched = Some(*record),
            _ => {}
        }
        // A hello sent on the way to another command is not news.
        if outcome == Outcome::Connected && self.pc.busy() {
            return;
        }
        self.status = Some((outcome.describe(), outcome.is_error()));
    }

    pub(crate) fn send(&mut self, command: Command) {
        if let Err(error) = self.pc.queue(command) {
            self.status = Some((error, true));
        }
    }

    pub(crate) fn blocks_pointer(&self, ctx: &egui::Context) -> bool {
        self.open
            && self.rect.is_some_and(|rect| {
                ctx.input(|input| {
                    input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| rect.contains(pos))
                })
            })
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, system: Option<&System>) {
        if !self.open {
            self.rect = None;
            return;
        }
        let web_link_inserted = system.is_some_and(|system| {
            system.bus().carts().iter().flatten().any(|cart| {
                cart.header
                    .as_ref()
                    .is_some_and(|h| h.title.trim() == WEB_LINK_TITLE)
            })
        });
        let mut open = self.open;
        self.rect = egui::Window::new("Web Link PC")
            .open(&mut open)
            .default_width(460.0)
            .show(ctx, |ui| self.ui(ui, web_link_inserted))
            .map(|response| response.response.rect);
        if !open {
            self.close();
        }
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.pc.unplug();
        self.rect = None;
    }

    fn ui(&mut self, ui: &mut egui::Ui, web_link_inserted: bool) {
        ui.label(
            "The emulator plays the PC at the other end of the link cable. Start Tiger Web \
             Link and press Start so it shows LINKING..., then connect.",
        );
        if !web_link_inserted {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Tiger Web Link is not inserted; nothing will answer.",
            );
        }
        ui.separator();

        self.connection_ui(ui);
        ui.separator();
        ui.strong("Text message");
        let message = egui::TextEdit::singleline(&mut self.message)
            .char_limit(MAX_TEXT)
            .hint_text("Shown at the top of the Game.com screen")
            .desired_width(f32::INFINITY);
        let response = ui.add(message);
        ui.horizontal(|ui| {
            let submitted = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Send message").clicked() || submitted) && !self.message.is_empty() {
                self.send(Command::Text(to_game_text(&self.message)));
            }
            ui.weak(format!("{}/{MAX_TEXT}", self.message.chars().count()));
        });

        ui.separator();
        self.records_ui(ui);
        ui.separator();
        self.log_ui(ui);
    }

    /// Whether the link is up, what is being sent, the last outcome, and
    /// Connect and Hang up.
    fn connection_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (dot, text) = if self.pc.connected() {
                (crate::theme::tokens(ui).ok, "Connected")
            } else {
                (ui.visuals().weak_text_color(), "Not connected")
            };
            ui.colored_label(dot, "●");
            ui.label(text);
            if let Some(command) = self.pc.current() {
                ui.spinner();
                ui.label(format!("Sending: {}", command.label()));
            }
        });
        if let Some((text, error)) = &self.status {
            let colour = if *error {
                ui.visuals().error_fg_color
            } else {
                ui.visuals().text_color()
            };
            ui.colored_label(colour, text);
        }
        ui.horizontal(|ui| {
            if ui.button("Connect").clicked() {
                self.send(Command::Hello);
            }
            if ui
                .add_enabled(self.pc.connected(), egui::Button::new("Hang up"))
                .clicked()
            {
                self.send(Command::Hangup);
            }
        });

    }

    /// The high-score records: the list, saving one, overwriting one from
    /// a file and getting one by name.
    fn records_ui(&mut self, ui: &mut egui::Ui) {
        ui.strong("High-score records");
        ui.weak(
            "The BIOS keeps one record per game played, in battery-backed RAM the emulator \
             keeps between sessions. Fetch the list, save a record to a file, or replace a \
             record with one from a file.",
        );
        if ui.button("Get list").clicked() {
            self.send(Command::List);
        }
        self.records_table(ui);
        ui.horizontal(|ui| {
            let selected = self
                .selected
                .and_then(|i| self.records.as_ref().map(|records| records[i]));
            if ui
                .add_enabled(selected.is_some(), egui::Button::new("Save selected…"))
                .clicked()
                && let Some(record) = selected
            {
                self.save_record_dialog(&record);
            }
            if ui
                .button("Overwrite from file…")
                .on_hover_text(
                    "Sends a saved 64-byte record; the Game.com replaces its record with the same name",
                )
                .clicked()
            {
                self.overwrite_dialog();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Get by name:");
            ui.add(
                egui::TextEdit::singleline(&mut self.record_name)
                    .char_limit(MAX_NAME)
                    .desired_width(120.0),
            );
            if ui
                .add_enabled(!self.record_name.is_empty(), egui::Button::new("Get"))
                .clicked()
            {
                self.send(Command::Get(to_game_text(&self.record_name)));
            }
        });
        if let Some(record) = self.fetched {
            ui.horizontal(|ui| {
                ui.monospace(format!("{:04X}  {}", record.id(), record.name()));
                if ui.small_button("Save…").clicked() {
                    self.save_record_dialog(&record);
                }
            });
        }

    }

    /// Every message sent and received, and what came of each command.
    fn log_ui(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Traffic log").show(ui, |ui| {
            if ui.small_button("Clear").clicked() {
                self.pc.clear_log();
            }
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for entry in self.pc.log() {
                        let line = match entry {
                            LogEntry::Sent(what, bytes) => {
                                format!("PC → {what}: {}", short_hex(bytes))
                            }
                            LogEntry::Received(bytes) => format!("Game.com → {}", short_hex(bytes)),
                            LogEntry::Finished(outcome) => format!("  = {}", outcome.describe()),
                        };
                        ui.monospace(line);
                    }
                });
        });
    }

    fn records_table(&mut self, ui: &mut egui::Ui) {
        let Some(records) = &self.records else {
            ui.weak("No list fetched yet.");
            return;
        };
        if !records.iter().any(Record::in_use) {
            ui.weak("All 10 records are empty.");
            return;
        }
        egui::Grid::new("web-link-records")
            .striped(true)
            .num_columns(3)
            .show(ui, |ui| {
                ui.strong("#");
                ui.strong("Cart ID");
                ui.strong("Name");
                ui.end_row();
                for (i, record) in records.iter().enumerate().filter(|(_, r)| r.in_use()) {
                    let selected = self.selected == Some(i);
                    if ui
                        .selectable_label(selected, format!("{}", i + 1))
                        .clicked()
                    {
                        self.selected = Some(i);
                    }
                    ui.monospace(format!("{:04X}", record.id()));
                    ui.label(record.name());
                    ui.end_row();
                }
            });
    }

    fn save_record_dialog(&mut self, record: &Record) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save high-score record")
            .add_filter("Web Link record", &["bin"])
            .set_file_name(format!("{}.bin", file_stem(&record.name())))
            .save_file()
        else {
            return;
        };
        self.status = Some(match std::fs::write(&path, record.0) {
            Ok(()) => (format!("Saved {}", path.display()), false),
            Err(error) => (format!("Could not save {}: {error}", path.display()), true),
        });
    }

    fn overwrite_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Send a high-score record")
            .add_filter("Web Link record", &["bin"])
            .pick_file()
        else {
            return;
        };
        match read_record(&path) {
            Ok(record) => self.send(Command::Overwrite(record)),
            Err(error) => self.status = Some((error, true)),
        }
    }
}

/// Text as the cart's font shows it: printable ASCII (upper and lower case
/// and symbols), anything else as `?`.
pub(crate) fn to_game_text(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| {
            if (' '..='~').contains(&c) {
                c as u8
            } else {
                b'?'
            }
        })
        .collect()
}

pub(crate) fn read_record(path: &Path) -> Result<Record, String> {
    let bytes = gc_core::file::read_capped(path, RECORD_SIZE as u64).map_err(|e| match e {
        gc_core::file::ReadError::TooLarge { .. } => {
            format!("{} is larger than a record ({RECORD_SIZE} bytes)", path.display())
        }
        gc_core::file::ReadError::Io(e) => format!("Could not read {}: {e}", path.display()),
    })?;
    let bytes: [u8; RECORD_SIZE] = bytes.try_into().map_err(|b: Vec<u8>| {
        format!(
            "{} is {} bytes; a record is {RECORD_SIZE}",
            path.display(),
            b.len()
        )
    })?;
    Ok(Record(bytes))
}

fn file_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if stem.is_empty() {
        "record".into()
    } else {
        stem
    }
}

/// Hex for the log, long replies shortened.
fn short_hex(bytes: &[u8]) -> String {
    const SHOWN: usize = 16;
    if bytes.len() <= SHOWN {
        gc_core::hex::spaced(bytes)
    } else {
        format!(
            "{} … ({} bytes)",
            gc_core::hex::spaced(&bytes[..SHOWN]),
            bytes.len()
        )
    }
}
