//! The library home screen (File > Game library, Ctrl+L) and how the app
//! opens, closes and launches from it, and counts play time.

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;
use egui_phosphor::regular as icon;

use super::{
    LibraryEntry, PlayStats, Sort, arrange, last_played_label, play_time_label, scan, unix_now,
};
use crate::DesktopApp;

/// Tile size in the grid, and the thumbnail inside it (the console screen
/// at 0.8x).
const TILE_WIDTH: f32 = 176.0;
const THUMB: egui::Vec2 = egui::vec2(160.0, 128.0);

/// Save the play log at least this often while playing (about a minute).
const SAVE_EVERY_FRAMES: u64 = 3600;

/// Something done on the home screen this frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LibraryAction {
    Launch(PathBuf),
    ToggleFavourite(u32),
    ChooseFolder,
    Rescan,
    Close,
}

impl DesktopApp {
    /// The folder the library shows: the one chosen, else the startup or
    /// most recent cartridge's folder.
    pub(crate) fn library_folder(&self) -> Option<PathBuf> {
        self.settings.library_folder.clone().or_else(|| {
            self.settings
                .cart
                .iter()
                .chain(&self.settings.recent)
                .find_map(|cart| cart.path.parent().map(Path::to_path_buf))
        })
    }

    /// Reads the library folder again.
    pub(crate) fn rescan_library(&mut self) {
        let folder = self.library_folder();
        let library = &mut self.library;
        library.folder = folder.clone();
        library.entries.clear();
        library.message = None;
        let Some(folder) = folder else {
            library.message =
                Some("Choose the folder your cartridges are in to see them here.".to_owned());
            return;
        };
        let settings = &self.settings;
        let settings_path = settings.path.as_ref().ok();
        let has_pack = |crc: u32| {
            settings_path.is_some_and(|path| settings.colour_pack_file(path, crc).is_file())
        };
        match scan(&folder, has_pack) {
            Ok((entries, unreadable)) => {
                library.message = match (entries.is_empty(), unreadable) {
                    (true, 0) => Some(format!("No .tgc cartridges in {}.", folder.display())),
                    (_, 0) => None,
                    (_, count) => Some(format!(
                        "{count} .tgc file(s) in the folder could not be read as cartridges."
                    )),
                };
                library.entries = entries;
            }
            Err(error) => library.message = Some(error),
        }
    }

    /// Shows the home screen in place of the game screen, pausing emulation
    /// until it closes. At startup it stands in for the cartridge prompt.
    pub(crate) fn open_library(&mut self, startup: bool) {
        if !self.library.open {
            self.library.open = true;
            self.library.startup = startup;
            self.library.resume_on_close = self.running && !startup;
            self.running = false;
        }
        if self.library.folder != self.library_folder() || self.library.entries.is_empty() {
            self.rescan_library();
        }
    }

    /// Back to the game (resuming it if the home screen paused it), or at
    /// startup, on to the BIOS without a cartridge.
    pub(crate) fn close_library(&mut self) {
        if !self.library.open {
            return;
        }
        self.library.open = false;
        if std::mem::take(&mut self.library.startup) {
            self.boot();
            self.running = true;
            self.status = "Started without a cartridge".to_owned();
        } else if std::mem::take(&mut self.library.resume_on_close) {
            self.running = true;
            self.next_frame_at = Instant::now();
        }
    }

    /// File > Game library and Ctrl+L: opens the home screen, or goes back.
    pub(crate) fn toggle_library(&mut self) {
        if self.library.open {
            self.close_library();
        } else {
            self.open_library(false);
        }
    }

    /// Puts the cartridge in slot 1 and boots straight into it (the
    /// auto-launch flow, fast-forwarded through the BIOS).
    pub(crate) fn launch_from_library(&mut self, path: &Path) {
        match self.insert_cart_file(0, path) {
            Ok(()) => {
                self.library.open = false;
                self.library.startup = false;
                self.library.resume_on_close = false;
                self.boot_into_game();
            }
            Err(error) => self.library.message = Some(error),
        }
    }

    pub(crate) fn apply_library_action(&mut self, action: LibraryAction) {
        match action {
            LibraryAction::Launch(path) => self.launch_from_library(&path),
            LibraryAction::ToggleFavourite(crc) => {
                let stats = self.library.log.stats_mut(crc);
                stats.favourite = !stats.favourite;
                self.library.save_log();
            }
            LibraryAction::ChooseFolder => {
                let mut dialog =
                    rfd::FileDialog::new().set_title("Folder with Game.com cartridges");
                if let Some(folder) = self.library_folder() {
                    dialog = dialog.set_directory(folder);
                }
                if let Some(folder) = dialog.pick_folder() {
                    self.settings.library_folder = Some(folder);
                    self.save_settings();
                    self.rescan_library();
                }
            }
            LibraryAction::Rescan => self.rescan_library(),
            LibraryAction::Close => self.close_library(),
        }
    }

    /// Records that slot 1's cartridge (CRC `crc`) was just put in.
    pub(crate) fn mark_played(&mut self, crc: u32) {
        self.library.playing = Some(crc);
        self.library.log.stats_mut(crc).last_played = Some(unix_now());
        self.library.save_log();
    }

    /// Adds `frames` emulated frames to slot 1's cartridge's play time,
    /// saving the log about once a minute.
    pub(crate) fn record_play(&mut self, frames: u64) {
        let Some(crc) = self.library.playing else {
            return;
        };
        if frames == 0 {
            return;
        }
        self.library.log.stats_mut(crc).frames += frames;
        self.library.unsaved_frames += frames;
        if self.library.unsaved_frames >= SAVE_EVERY_FRAMES {
            self.library.save_log();
        }
    }

    /// The home screen, filling the central area. Returns what was done.
    pub(crate) fn show_library(&mut self, ui: &mut egui::Ui) -> Vec<LibraryAction> {
        let mut actions = Vec::new();
        self.library_header(ui, &mut actions);
        ui.separator();
        let shown = arrange(
            &self.library.entries,
            &self.library.log,
            &self.library.filter,
            self.library.sort,
        );
        if shown.is_empty() {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.weak(if self.library.entries.is_empty() {
                    "No cartridges to show."
                } else {
                    "No cartridges match the search and filters."
                })
            });
        }
        let now = unix_now();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                if self.library.grid {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                        for &index in &shown {
                            self.library_tile(ui, index, now, &mut actions);
                        }
                    });
                } else {
                    self.library_list(ui, &shown, now, &mut actions);
                }
            });
        actions
    }

    /// Title, search, sort, filters, view and folder.
    fn library_header(&mut self, ui: &mut egui::Ui, actions: &mut Vec<LibraryAction>) {
        let library = &mut self.library;
        ui.horizontal(|ui| {
            ui.heading("Game library");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (label, hint) = if library.startup {
                    (
                        "Start without a cartridge",
                        "Boot the BIOS with no cartridge inserted",
                    )
                } else {
                    ("Back to game", "Return to the game (Ctrl+L)")
                };
                if ui.button(label).on_hover_text(hint).clicked() {
                    actions.push(LibraryAction::Close);
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut library.filter.search)
                    .id(egui::Id::new("library_search"))
                    .hint_text(format!("{} Search", icon::MAGNIFYING_GLASS))
                    .desired_width(200.0),
            );
            egui::ComboBox::from_id_salt("library_sort")
                .selected_text(format!("Sort: {}", library.sort.label()))
                .show_ui(ui, |ui| {
                    for sort in Sort::ALL {
                        ui.selectable_value(&mut library.sort, sort, sort.label());
                    }
                });
            ui.separator();
            ui.toggle_value(
                &mut library.filter.favourites,
                format!("{} Favourites", icon::STAR),
            );
            ui.toggle_value(
                &mut library.filter.listed,
                format!("{} In compatibility list", icon::CHECK_CIRCLE),
            )
            .on_hover_text("Only cartridges the emulator's compatibility list knows");
            ui.toggle_value(
                &mut library.filter.colour_pack,
                format!("{} Colour pack", icon::PALETTE),
            );
            ui.separator();
            ui.selectable_value(
                &mut library.grid,
                true,
                format!("{} Grid", icon::SQUARES_FOUR),
            );
            ui.selectable_value(&mut library.grid, false, format!("{} List", icon::LIST));
        });
        ui.horizontal(|ui| {
            let folder = library.folder.as_ref().map_or_else(
                || "No folder chosen".to_owned(),
                |folder| folder.display().to_string(),
            );
            ui.weak(format!("{} {folder}", icon::FOLDER));
            if ui.small_button("Change folder…").clicked() {
                actions.push(LibraryAction::ChooseFolder);
            }
            if ui.small_button("Rescan").clicked() {
                actions.push(LibraryAction::Rescan);
            }
        });
        for message in library.message.iter().chain(&library.log.error) {
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
    }

    /// One cartridge as a tile: thumbnail, title, icons, last played and
    /// play time. Double-click launches it.
    fn library_tile(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        now: u64,
        actions: &mut Vec<LibraryAction>,
    ) {
        let entry = &self.library.entries[index];
        let stats = self.library.log.stats(entry.crc);
        let selected = self.library.selected == Some(entry.crc);
        let tokens = crate::theme::tokens(ui);
        let response = ui
            .allocate_ui(egui::vec2(TILE_WIDTH, 0.0), |ui| {
                ui.set_width(TILE_WIDTH);
                egui::Frame::NONE
                    .inner_margin(8.0)
                    .corner_radius(crate::theme::radius::WINDOW)
                    .fill(if selected {
                        tokens.raised
                    } else {
                        tokens.surface
                    })
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            let (thumb, _) = ui.allocate_exact_size(THUMB, egui::Sense::hover());
                            paint_placeholder(ui, thumb, entry);
                            ui.add(
                                egui::Label::new(egui::RichText::new(entry.title()).strong())
                                    .truncate(),
                            )
                            .on_hover_text(entry.path.display().to_string());
                            ui.horizontal(|ui| {
                                entry_icons(ui, entry);
                                ui.weak(play_time_label(&stats));
                            });
                            ui.weak(last_played_label(stats.last_played, now));
                        });
                    })
                    .response
            })
            .inner;
        let response = ui.interact(
            response.rect,
            egui::Id::new(("library_tile", entry.crc)),
            egui::Sense::click(),
        );
        let star = favourite_star(ui, response.rect, &stats);
        if star.clicked() {
            actions.push(LibraryAction::ToggleFavourite(entry.crc));
        } else if response.double_clicked() {
            actions.push(LibraryAction::Launch(entry.path.clone()));
        } else if response.clicked() {
            self.library.selected = Some(entry.crc);
        }
        response.on_hover_text("Double-click to play");
    }

    /// The cartridges as a table.
    fn library_list(
        &mut self,
        ui: &mut egui::Ui,
        shown: &[usize],
        now: u64,
        actions: &mut Vec<LibraryAction>,
    ) {
        egui::Grid::new("library_list")
            .striped(true)
            .num_columns(5)
            .spacing(egui::vec2(16.0, 6.0))
            .show(ui, |ui| {
                ui.label("");
                ui.strong("Title");
                ui.strong("");
                ui.strong("Last played");
                ui.strong("Play time");
                ui.end_row();
                for &index in shown {
                    let entry = &self.library.entries[index];
                    let stats = self.library.log.stats(entry.crc);
                    let colour = if stats.favourite {
                        crate::theme::tokens(ui).accent
                    } else {
                        crate::theme::tokens(ui).text_weak
                    };
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new(icon::STAR).color(colour))
                                .frame(false),
                        )
                        .on_hover_text("Favourite")
                        .clicked()
                    {
                        actions.push(LibraryAction::ToggleFavourite(entry.crc));
                    }
                    let title = ui
                        .selectable_label(self.library.selected == Some(entry.crc), entry.title())
                        .on_hover_text(format!("{}\nDouble-click to play", entry.path.display()));
                    if title.double_clicked() {
                        actions.push(LibraryAction::Launch(entry.path.clone()));
                    } else if title.clicked() {
                        self.library.selected = Some(entry.crc);
                    }
                    ui.horizontal(|ui| entry_icons(ui, entry));
                    ui.label(last_played_label(stats.last_played, now));
                    ui.label(play_time_label(&stats));
                    ui.end_row();
                }
            });
    }
}

/// Icons for being in the compatibility list and having a colour pack.
fn entry_icons(ui: &mut egui::Ui, entry: &LibraryEntry) {
    let tokens = crate::theme::tokens(ui);
    if let Some(compat) = entry.compat {
        let mut hint = format!(
            "In the compatibility list ({} pacing)",
            compat.pacing.label()
        );
        for note in compat.notes {
            hint.push_str("\n• ");
            hint.push_str(note);
        }
        ui.colored_label(tokens.ok, icon::CHECK_CIRCLE)
            .on_hover_text(hint);
    }
    if entry.has_colour_pack {
        ui.colored_label(tokens.accent, icon::PALETTE)
            .on_hover_text("Has a colour pack (Video > Colour packs)");
    }
}

/// The favourite star in a tile's top-right corner.
fn favourite_star(ui: &mut egui::Ui, tile: egui::Rect, stats: &PlayStats) -> egui::Response {
    let rect = egui::Rect::from_min_size(
        tile.right_top() + egui::vec2(-34.0, 10.0),
        egui::vec2(24.0, 24.0),
    );
    let text = icon::STAR;
    let hint = if stats.favourite {
        "Remove from favourites"
    } else {
        "Add to favourites"
    };
    let colour = if stats.favourite {
        crate::theme::tokens(ui).accent
    } else {
        egui::Color32::from_black_alpha(140)
    };
    ui.put(
        rect,
        egui::Button::new(egui::RichText::new(text).size(18.0).color(colour)).frame(false),
    )
    .on_hover_text(hint)
}

/// Until a thumbnail exists: the LCD colour with the header title.
fn paint_placeholder(ui: &egui::Ui, rect: egui::Rect, entry: &LibraryEntry) {
    let painter = ui.painter_at(rect);
    let tokens = crate::theme::tokens(ui);
    painter.rect_filled(rect, crate::theme::radius::WIDGET, tokens.lcd);
    let galley = painter.layout(
        entry.header_title.clone(),
        egui::FontId::monospace(14.0),
        egui::Color32::from_rgb(0x2A, 0x30, 0x24),
        rect.width() - 16.0,
    );
    painter.galley(
        rect.center() - galley.size() / 2.0,
        galley,
        egui::Color32::from_rgb(0x2A, 0x30, 0x24),
    );
}
