//! File > Save states…: the inserted game's state slots as
//! cards with a thumbnail, when each was saved, and Save and Load buttons.
//! The highlighted card is the slot F6 and F9 use.

use chrono::{DateTime, Local};
use eframe::egui::{self, TextureHandle, TextureOptions, Vec2};
use std::path::PathBuf;

use crate::DesktopApp;
use crate::hotkeys::Hotkey;
use crate::session::STATE_SLOTS;
use crate::state_preview::{self, Preview};
use crate::theme::{self, radius, space};

/// Thumbnails are the screen at 60% of its size.
const THUMB: Vec2 = Vec2::new(120.0, 96.0);
const COLUMNS: usize = 3;

/// One slot as last read from disk.
pub(crate) struct Card {
    preview: Result<Option<Preview>, String>,
    texture: Option<TextureHandle>,
}

#[derive(Default)]
pub(crate) struct StatePicker {
    pub(crate) open: bool,
    /// The slot files the cards were read from; they are read again when
    /// these change (another game) or after a save.
    paths: Vec<PathBuf>,
    pub(crate) cards: Vec<Card>,
    pub(crate) stale: bool,
}

/// What the player asked for in the window.
enum Request {
    Select(u8),
    Save(u8),
    Load(u8),
}

/// When a state was saved, the way people say it: "Just now", "5 min ago",
/// "Today 14:32", "Yesterday 09:05" or "3 Mar 2026 14:32".
pub(crate) fn when(saved: DateTime<Local>, now: DateTime<Local>) -> String {
    let age = now.signed_duration_since(saved);
    if age.num_seconds() < 60 && age.num_seconds() >= 0 {
        return "Just now".to_owned();
    }
    if age.num_minutes() < 60 && age.num_minutes() >= 0 {
        return format!("{} min ago", age.num_minutes());
    }
    let day = saved.date_naive();
    let time = saved.format("%H:%M");
    if day == now.date_naive() {
        format!("Today {time}")
    } else if now.date_naive().pred_opt() == Some(day) {
        format!("Yesterday {time}")
    } else {
        format!("{} {time}", saved.format("%-d %b %Y"))
    }
}

impl DesktopApp {
    /// The window, while open.
    pub(crate) fn show_state_picker(&mut self, ctx: &egui::Context) {
        if !self.state_picker.open {
            // The pictures are read again when the window reopens.
            if !self.state_picker.cards.is_empty() {
                self.state_picker.cards.clear();
                self.state_picker.paths.clear();
            }
            return;
        }
        let paths: Result<Vec<PathBuf>, String> = (1..=STATE_SLOTS)
            .map(|slot| self.session.slot_path_for(slot))
            .collect();
        let mut open = true;
        let mut request = None;
        let title = self.session.cart_title();
        let current = self.session.states.slot;
        if let Ok(paths) = &paths
            && (self.state_picker.stale || *paths != self.state_picker.paths)
        {
            self.state_picker.cards = paths
                .iter()
                .enumerate()
                .map(|(index, path)| {
                    let preview = state_preview::read(path);
                    let texture = preview
                        .as_ref()
                        .ok()
                        .and_then(Option::as_ref)
                        .and_then(|preview| preview.image.clone())
                        .map(|image| {
                            ctx.load_texture(
                                format!("state-slot-{}", index + 1),
                                image,
                                TextureOptions::NEAREST,
                            )
                        });
                    Card { preview, texture }
                })
                .collect();
            self.state_picker.paths = paths.clone();
            self.state_picker.stale = false;
        }
        let now = Local::now();
        // "5 min ago" moves on even while the game is paused.
        if self
            .state_picker
            .cards
            .iter()
            .any(|card| matches!(&card.preview, Ok(Some(_))))
        {
            ctx.request_repaint_after(std::time::Duration::from_secs(30));
        }
        egui::Window::new("Save states")
            .open(&mut open)
            .resizable(false)
            // Tall enough for all three rows; scrolls on shorter displays.
            .default_height(640.0)
            .vscroll(true)
            .collapsible(false)
            .show(ctx, |ui| {
                let tokens = theme::tokens(ui);
                ui.heading(title.as_deref().unwrap_or("No cartridge"));
                ui.label(
                    egui::RichText::new(format!(
                        "{} saves and {} loads the highlighted slot.",
                        Hotkey::SaveState.keys(),
                        Hotkey::LoadState.keys()
                    ))
                    .color(tokens.text_weak),
                );
                ui.add_space(space::M);
                if let Err(error) = &paths {
                    ui.colored_label(tokens.error, error);
                    return;
                }
                egui::Grid::new("state_slots")
                    .spacing([space::M, space::M])
                    .show(ui, |ui| {
                        for (index, card) in self.state_picker.cards.iter().enumerate() {
                            let slot = index as u8 + 1;
                            if let Some(asked) =
                                slot_card(ui, tokens, card, slot, slot == current, now)
                            {
                                request = Some(asked);
                            }
                            if (index + 1) % COLUMNS == 0 {
                                ui.end_row();
                            }
                        }
                    });
            });
        self.state_picker.open = open;
        match request {
            Some(Request::Select(slot)) => self.session.states.slot = slot,
            Some(Request::Save(slot)) => {
                self.session.states.slot = slot;
                self.quick_save();
            }
            Some(Request::Load(slot)) => {
                self.session.states.slot = slot;
                self.quick_load();
            }
            None => {}
        }
    }
}

/// Keeps keyboard focus off a card's controls, so Enter or Space (the
/// console's Menu and Pause keys by default) never saves or loads, and
/// the game keeps the keyboard.
fn keep_focus_off(response: &egui::Response) {
    if response.has_focus() {
        response.surrender_focus();
    }
}

/// One slot's card. Returns what was asked of it.
fn slot_card(
    ui: &mut egui::Ui,
    tokens: &theme::Tokens,
    card: &Card,
    slot: u8,
    current: bool,
    now: DateTime<Local>,
) -> Option<Request> {
    let mut request = None;
    let saved = matches!(card.preview, Ok(Some(_)));
    let stroke = if current {
        egui::Stroke::new(2.0_f32, tokens.accent)
    } else {
        egui::Stroke::new(1.0_f32, tokens.border)
    };
    egui::Frame::new()
        .fill(tokens.surface)
        .stroke(stroke)
        .corner_radius(radius::WINDOW)
        .inner_margin(space::M)
        .show(ui, |ui| {
            // Grid cells lay out in a row; a card is a column.
            ui.vertical(|ui| {
                ui.set_width(THUMB.x);
                let (rect, response) = ui.allocate_exact_size(THUMB, egui::Sense::click());
                match &card.texture {
                    Some(texture) => {
                        egui::Image::new((texture.id(), THUMB)).paint_at(ui, rect);
                    }
                    None => {
                        ui.painter()
                            .rect_filled(rect, radius::WIDGET, tokens.raised);
                        let text = match &card.preview {
                            Ok(Some(_)) => "No picture",
                            Ok(None) => "Empty",
                            Err(_) => "Unreadable",
                        };
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            text,
                            egui::TextStyle::Body.resolve(ui.style()),
                            tokens.text_weak,
                        );
                    }
                }
                let response = response.on_hover_text(match &card.preview {
                    Err(error) => error.clone(),
                    _ => format!(
                        "Make this the slot {} and {} use",
                        Hotkey::SaveState.keys(),
                        Hotkey::LoadState.keys()
                    ),
                });
                keep_focus_off(&response);
                if response.clicked() {
                    request = Some(Request::Select(slot));
                }
                let heading = egui::RichText::new(format!("Slot {slot}")).strong();
                ui.label(if current {
                    heading.color(tokens.accent)
                } else {
                    heading
                });
                let detail = match &card.preview {
                    Ok(Some(preview)) => when(preview.saved, now),
                    Ok(None) => "Empty".to_owned(),
                    Err(_) => "Could not read".to_owned(),
                };
                ui.label(egui::RichText::new(detail).color(tokens.text_weak));
                ui.horizontal(|ui| {
                    let text = if saved {
                        "Replace this save with the game as it is now"
                    } else {
                        "Save the game as it is now"
                    };
                    let save = ui.button("Save").on_hover_text(if current {
                        Hotkey::SaveState.hint(text)
                    } else {
                        text.to_owned()
                    });
                    keep_focus_off(&save);
                    if save.clicked() {
                        request = Some(Request::Save(slot));
                    }
                    let text = "Go back to the game as saved here";
                    let load = ui
                        .add_enabled(saved, egui::Button::new("Load"))
                        .on_hover_text(if current {
                            Hotkey::LoadState.hint(text)
                        } else {
                            text.to_owned()
                        })
                        .on_disabled_hover_text("Nothing saved in this slot yet");
                    keep_focus_off(&load);
                    if load.clicked() {
                        request = Some(Request::Load(slot));
                    }
                });
            });
        });
    request
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn save_times_read_naturally() {
        let now = Local.with_ymd_and_hms(2026, 3, 5, 14, 30, 0).unwrap();
        let ago = |seconds| now - chrono::Duration::seconds(seconds);
        assert_eq!(when(ago(20), now), "Just now");
        assert_eq!(when(ago(5 * 60), now), "5 min ago");
        assert_eq!(when(ago(3 * 3600), now), "Today 11:30");
        assert_eq!(when(ago(20 * 3600), now), "Yesterday 18:30");
        assert_eq!(when(ago(3 * 86400), now), "2 Mar 2026 14:30");
        // A clock set back shows the date, not a negative age.
        assert_eq!(when(now + chrono::Duration::hours(1), now), "Today 15:30");
    }
}
