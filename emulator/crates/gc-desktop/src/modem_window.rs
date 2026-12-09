//! Tools > Modem: a Hayes modem on the link port, with the mock online
//! service answering every number (see `gc_host::link::modem` and
//! `gc_host::link::online_service`), for the Game.com Internet cartridge.

use eframe::egui;
use gc_core::System;
use gc_host::link::modem::{Line, LogEntry};
use gc_host::link::{LinkPeer, LinkPort, ModemPeer};

/// Header title of the Game.com Internet cartridge.
const INTERNET_TITLE: &str = "INTERNET";

#[derive(Default)]
pub(crate) struct ModemWindow {
    pub(crate) open: bool,
    /// The modem and the mock service behind it.
    pub(crate) link: ModemPeer,
    /// Something the user should know that the line state does not show.
    pub(crate) notice: Option<String>,
    /// Notices rewinds and resets.
    port: LinkPort,
    rect: Option<egui::Rect>,
}

impl ModemWindow {
    /// Exchanges link bytes and drives the handshake lines after an emulated
    /// frame. The caller calls this only while the window is open (the modem
    /// is plugged in) and hands the link port to the Web Link PC otherwise.
    pub(crate) fn frame_completed(&mut self, system: &mut System) {
        if self.port.rewound(system.frame()) {
            self.unplug();
        }
        let uart = system.link_mut();
        self.link.frame(uart);
        uart.set_far_handshake(self.link.handshake());
    }

    /// The machine was reset, rewound or loaded: the cart no longer knows
    /// about the call.
    pub(crate) fn unplug(&mut self) {
        if *self.link.modem.line() != Line::OnHook {
            self.notice = Some("Call dropped: the machine was reset or rewound".into());
        }
        self.link.unplug();
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.link.unplug();
        self.rect = None;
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
        let internet_inserted = system.is_some_and(|system| {
            system.bus().carts().iter().flatten().any(|cart| {
                cart.header
                    .as_ref()
                    .is_some_and(|h| h.title.trim() == INTERNET_TITLE)
            })
        });
        let mut open = self.open;
        self.rect = egui::Window::new("Modem")
            .open(&mut open)
            .default_width(420.0)
            .show(ctx, |ui| self.ui(ui, internet_inserted))
            .map(|response| response.response.rect);
        if !open {
            self.close();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, internet_inserted: bool) {
        ui.label(
            "A Hayes modem is plugged into the link port. In the Game.com Internet \
             cartridge, choose Connect To Delphi (or Connect To Other Service) and dial: \
             any number reaches the built-in mock online service, and any username and \
             password work. Nothing goes out to the real internet.",
        );
        if !internet_inserted {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Game.com Internet is not inserted; nothing will dial.",
            );
        }
        ui.separator();

        let line = self.link.modem.line().clone();
        ui.horizontal(|ui| {
            let dot = match line {
                Line::Online { .. } | Line::Escaped { .. } => crate::theme::tokens(ui).ok,
                Line::Dialing { .. } => ui.visuals().warn_fg_color,
                Line::OnHook => ui.visuals().weak_text_color(),
            };
            ui.colored_label(dot, "●");
            ui.label(line.describe());
            if matches!(line, Line::Dialing { .. }) {
                ui.spinner();
            }
        });
        if !self.link.service.user().is_empty() && line.call().is_some() {
            ui.label(format!("Logged in as {}", self.link.service.user()));
        }
        if let Some(notice) = &self.notice {
            ui.colored_label(ui.visuals().error_fg_color, notice);
        }
        if ui
            .add_enabled(line != Line::OnHook, egui::Button::new("Hang up"))
            .on_hover_text("Drop the carrier: the Game.com sees NO CARRIER")
            .clicked()
        {
            self.link.modem.hang_up(&mut self.link.service);
            self.notice = None;
        }

        ui.separator();
        egui::CollapsingHeader::new(format!("Mailbox ({})", self.link.service.mail().len()))
            .id_salt("modem-mailbox")
            .show(ui, |ui| {
                ui.weak("Kept until the emulator closes, across calls.");
                for mail in self.link.service.mail() {
                    let flag = if mail.unread { "*" } else { " " };
                    ui.monospace(format!("{flag} {:<16} {}", mail.from, mail.subject));
                }
            });
        egui::CollapsingHeader::new("Line log")
            .id_salt("modem-line-log")
            .default_open(true)
            .show(ui, |ui| {
                if ui.small_button("Clear").clicked() {
                    self.link.modem.clear_log();
                }
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for entry in self.link.modem.log() {
                            match entry {
                                LogEntry::Command(command) => {
                                    ui.monospace(format!("Game.com → modem: {command}"));
                                }
                                LogEntry::Result(result) => {
                                    ui.monospace(format!("modem → Game.com: {result}"));
                                }
                                LogEntry::FromConsole(bytes) => {
                                    ui.monospace(format!("typed: {}", typed_text(bytes)));
                                }
                                LogEntry::ToConsole(bytes) => {
                                    for line in screen_text(bytes).lines() {
                                        ui.monospace(format!("  {line}"));
                                    }
                                }
                            }
                        }
                    });
            });
    }
}

/// What the Game.com sent, with control keys spelled out.
pub(crate) fn typed_text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            b'\r' => "⏎".to_owned(),
            0x08 | 0x7F => "⌫".to_owned(),
            0x1B => "Esc".to_owned(),
            0x20..=0x7E => (b as char).to_string(),
            _ => format!("<{b:02X}>"),
        })
        .collect()
}

/// Terminal output as plain text: escape sequences, CRs and other control
/// bytes removed, blank lines dropped.
pub(crate) fn screen_text(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut iter = bytes.iter().copied().peekable();
    while let Some(b) = iter.next() {
        match b {
            0x1B => {
                if iter.peek() == Some(&b'[') {
                    iter.next();
                    for b in iter.by_ref() {
                        if (0x40..=0x7E).contains(&b) {
                            break;
                        }
                    }
                } else {
                    iter.next();
                }
            }
            b'\n' => out.push('\n'),
            0x20..=0x7E => out.push(b as char),
            _ => {}
        }
    }
    out.lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}
