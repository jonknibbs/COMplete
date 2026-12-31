//! The library home screen (File > Game library, Ctrl+L) and how the app
//! opens, closes and launches from it, and counts play time.

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;
use egui_phosphor::regular as icon;

use super::{
    Library, LibraryEntry, PlayStats, Sort, arrange, last_played_label, play_time_label, scan,
    unix_now,
};
use super::{homebrew, thumbs};
use crate::DesktopApp;
use crate::toast::ToastKind;
use gc_core::Bios;
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// Tile size in the grid, and the thumbnail inside it (the console screen
/// at 0.8x).
const TILE_WIDTH: f32 = 176.0;
const THUMB: egui::Vec2 = egui::vec2(160.0, 128.0);

/// Something done on the home screen this frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LibraryAction {
    Launch(PathBuf),
    ToggleFavourite(u32),
    ChooseFolder,
    Rescan,
    /// Download the homebrew games into the folder.
    GetHomebrew,
    Close,
    /// Pick a PNG as the cartridge's box art.
    ChooseCover(u32),
    /// Use this PNG as the cartridge's box art.
    SetCover(u32, PathBuf),
    /// Use the game screen as the box art of slot 1's cartridge.
    CoverFromScreen(u32),
    RemoveCover(u32),
    /// Take the automatic thumbnail again.
    RetakeThumbnail(u32),
}

/// What opens, closes and launches from the home screen: these need the
/// session and the settings as well as the library.
impl DesktopApp {
    /// Reads the library folder again.
    pub(crate) fn rescan_library(&mut self) {
        let settings = &self.settings;
        let settings_path = settings.path.as_ref().ok();
        let has_pack = |crc: u32| {
            settings_path.is_some_and(|path| settings.colour_pack_file(path, crc).is_file())
        };
        self.library.rescan(settings.games_folder(), has_pack);
    }

    /// Shows the home screen in place of the game screen, pausing emulation
    /// until it closes. At startup it stands in for the cartridge prompt.
    pub(crate) fn open_library(&mut self, startup: bool) {
        if !self.library.open {
            self.library.open = true;
            self.library.startup = startup;
            self.library.resume_on_close = self.session.running && !startup;
            self.session.running = false;
        }
        if self.library.folder != self.settings.games_folder() || self.library.entries.is_empty() {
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
            self.session.running = true;
            self.session.status = "Started without a cartridge".to_owned();
        } else if std::mem::take(&mut self.library.resume_on_close) {
            self.session.running = true;
            self.session.pacing.restart(Instant::now());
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
                if let Some(folder) = self.settings.games_folder() {
                    dialog = dialog.set_directory(folder);
                }
                if let Some(folder) = dialog.pick_folder() {
                    self.settings.library_folder = Some(folder);
                    self.save_settings();
                    self.rescan_library();
                }
            }
            LibraryAction::Rescan => self.rescan_library(),
            LibraryAction::GetHomebrew => self.get_homebrew(),
            LibraryAction::Close => self.close_library(),
            LibraryAction::ChooseCover(crc) => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Box art (PNG image)")
                    .add_filter("PNG image", &["png"])
                    .pick_file()
                {
                    self.apply_library_action(LibraryAction::SetCover(crc, path));
                }
            }
            LibraryAction::SetCover(crc, path) => {
                let result = thumbs::read_png(&path).and_then(|picture| {
                    let picture = thumbs::fit_within(picture, thumbs::MAX_COVER_SIDE);
                    self.library.save_cover(crc, &picture)
                });
                self.library.message = result.err();
            }
            LibraryAction::CoverFromScreen(crc) => {
                let screen = self.session.system.as_ref().map(|system| thumbs::Picture {
                    width: SCREEN_WIDTH,
                    height: SCREEN_HEIGHT,
                    rgba: system.framebuffer_rgba_with_bios_colour(self.settings.bios_colour),
                });
                if let Some(picture) = screen {
                    self.library.message = self.library.save_cover(crc, &picture).err();
                }
            }
            LibraryAction::RemoveCover(crc) => self.library.remove_cover(crc),
            LibraryAction::RetakeThumbnail(crc) => {
                let bios = self
                    .session
                    .system
                    .as_ref()
                    .map(|system| system.bus().bios());
                self.library.retake_thumbnail(crc, bios);
            }
        }
    }

    /// Starts downloading the homebrew games into the library folder, asking
    /// for one first when none is set.
    fn get_homebrew(&mut self) {
        if self.settings.games_folder().is_none() {
            self.apply_library_action(LibraryAction::ChooseFolder);
        }
        let Some(folder) = self.settings.games_folder() else {
            return;
        };
        // Files may have been added or deleted since the last scan.
        self.rescan_library();
        let target = homebrew::Target {
            folder,
            settings_path: self.settings.path.as_ref().ok().cloned(),
            have: self.library.entries.iter().map(|entry| entry.crc).collect(),
        };
        self.library.homebrew.start(target);
    }

    /// Takes in a finished homebrew download: shows the new games, and says
    /// what was added and what failed.
    pub(crate) fn finish_homebrew(&mut self) {
        let Some(report) = self.library.homebrew.poll() else {
            return;
        };
        for update in &report.updated {
            self.settings
                .cart_replaced(&update.path, update.old_crc, update.new_crc);
            self.library.carry_over(update.old_crc, update.new_crc);
        }
        if !report.updated.is_empty() {
            self.save_settings();
            self.library.save_log();
        }
        self.rescan_library();
        if let Some(summary) = report.summary() {
            self.notify(ToastKind::Ok, summary);
        }
        if !report.failed.is_empty() {
            self.library.message = Some(report.failed.join("\n"));
        }
    }

    /// The home screen, filling the central area. Returns what was done.
    pub(crate) fn show_library(&mut self, ui: &mut egui::Ui) -> Vec<LibraryAction> {
        let bios = self
            .session
            .system
            .as_ref()
            .map(|system| system.bus().bios());
        self.library.show(ui, bios)
    }
}

impl Library {
    /// Reads `folder` again (none: asks for one). `has_pack` says whether a
    /// cartridge CRC has a colour pack.
    pub(crate) fn rescan(&mut self, folder: Option<PathBuf>, has_pack: impl Fn(u32) -> bool) {
        self.folder = folder.clone();
        self.entries.clear();
        self.message = None;
        let Some(folder) = folder else {
            self.message =
                Some("Choose the folder your cartridges are in to see them here.".to_owned());
            return;
        };
        match scan(&folder, has_pack, &mut self.scan_cache) {
            Ok((entries, unreadable)) => {
                self.message = match (entries.is_empty(), unreadable) {
                    (true, 0) => Some(format!("No .tgc cartridges in {}.", folder.display())),
                    (_, 0) => None,
                    (_, count) => Some(format!(
                        "{count} .tgc file(s) in the folder could not be read as cartridges."
                    )),
                };
                self.entries = entries;
            }
            Err(error) => self.message = Some(error),
        }
    }

    fn remove_cover(&mut self, crc: u32) {
        if let Some(dir) = &self.picture_dir {
            self.message = remove_picture(&thumbs::cover_path(dir, crc)).err();
        }
        self.pictures.reload(crc);
    }

    /// Deletes the thumbnail of `crc` and asks for a new one.
    fn retake_thumbnail(&mut self, crc: u32, bios: Option<&Bios>) {
        let Some(dir) = self.picture_dir.clone() else {
            return;
        };
        self.message = remove_picture(&thumbs::thumbnail_path(&dir, crc))
            .and_then(|()| remove_picture(&thumbs::failed_path(&dir, crc)))
            .err();
        self.pictures.failed.remove(&crc);
        self.pictures.reload(crc);
        // Asked for directly: box art would hide that none is shown.
        let cart = self
            .entries
            .iter()
            .find(|entry| entry.crc == crc)
            .map(|entry| entry.path.clone());
        if let Some(cart) = cart {
            self.request_thumbnail(crc, &cart, &dir, bios);
        }
    }

    /// Writes `picture` as the box art of `crc`.
    fn save_cover(&mut self, crc: u32, picture: &thumbs::Picture) -> Result<(), String> {
        let dir = self
            .picture_dir
            .as_ref()
            .ok_or("No configuration directory was found to keep box art in")?;
        thumbs::write_png(&thumbs::cover_path(dir, crc), picture)?;
        self.pictures.reload(crc);
        Ok(())
    }

    /// The picture of a cartridge, asking the worker for a thumbnail when
    /// there is none yet.
    fn entry_picture(
        &mut self,
        ctx: &egui::Context,
        crc: u32,
        path: &Path,
        bios: Option<&Bios>,
    ) -> Option<egui::TextureHandle> {
        let dir = self.picture_dir.clone()?;
        let texture = self.pictures.texture(ctx, &dir, crc);
        if texture.is_none() && self.auto_thumbnails && !self.pictures.failed.contains_key(&crc) {
            self.request_thumbnail(crc, path, &dir, bios);
        }
        texture
    }

    /// Asks the worker (started on first use) for a thumbnail of `cart`.
    /// Needs the BIOS to start it; with none (no machine yet) it waits.
    fn request_thumbnail(&mut self, crc: u32, cart: &Path, dir: &Path, bios: Option<&Bios>) {
        let pictures = &mut self.pictures;
        if pictures.worker.is_none() {
            let Some(bios) = bios else {
                return;
            };
            pictures.worker = Some(thumbs::ThumbnailWorker::start(bios.clone()));
        }
        let Some(worker) = &mut pictures.worker else {
            return;
        };
        if !worker.request(crc, cart, dir) {
            pictures.worker = None;
            pictures
                .failed
                .insert(crc, "The thumbnail thread stopped".to_owned());
        }
    }

    /// Takes in thumbnails the worker finished; returns how many are left.
    fn poll_thumbnails(&mut self, ctx: &egui::Context) -> usize {
        let pictures = &mut self.pictures;
        let Some(worker) = &mut pictures.worker else {
            return 0;
        };
        for done in worker.finished() {
            match done.result {
                Ok(()) => pictures.reload(done.crc),
                Err(error) => {
                    pictures.failed.insert(done.crc, error);
                }
            }
        }
        let left = pictures
            .worker
            .as_ref()
            .map_or(0, |worker| worker.pending.len());
        if left > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        left
    }

    /// The right-click menu of a cartridge: its box art and thumbnail.
    fn picture_menu(&self, ui: &mut egui::Ui, crc: u32, actions: &mut Vec<LibraryAction>) {
        let has_cover = self
            .picture_dir
            .as_ref()
            .is_some_and(|dir| thumbs::cover_path(dir, crc).is_file());
        if ui.button("Choose box art…").clicked() {
            actions.push(LibraryAction::ChooseCover(crc));
            ui.close_menu();
        }
        if ui
            .add_enabled(
                self.playing == Some(crc),
                egui::Button::new("Use the game screen as box art"),
            )
            .on_disabled_hover_text("Play the cartridge first, then use its screen")
            .clicked()
        {
            actions.push(LibraryAction::CoverFromScreen(crc));
            ui.close_menu();
        }
        if has_cover && ui.button("Remove box art").clicked() {
            actions.push(LibraryAction::RemoveCover(crc));
            ui.close_menu();
        }
        let failed = self.pictures.failed.get(&crc);
        if ui
            .button("Take thumbnail again")
            .on_hover_text(failed.map_or(
                "Boot the cartridge again to its title screen",
                String::as_str,
            ))
            .clicked()
        {
            actions.push(LibraryAction::RetakeThumbnail(crc));
            ui.close_menu();
        }
    }

    /// Records that slot 1's cartridge (CRC `crc`) was just put in.
    pub(crate) fn mark_played(&mut self, crc: u32) {
        self.playing = Some(crc);
        self.log.stats_mut(crc).last_played = Some(unix_now());
        self.save_log();
    }

    /// The home screen, filling the central area, with `bios` to take
    /// thumbnails. Returns what was done.
    fn show(&mut self, ui: &mut egui::Ui, bios: Option<&Bios>) -> Vec<LibraryAction> {
        let mut actions = Vec::new();
        let left = self.poll_thumbnails(ui.ctx());
        self.header(ui, &mut actions);
        if left > 0 {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(format!(
                    "Taking thumbnails from title screens… {left} to go"
                ));
            });
        }
        ui.separator();
        let shown = arrange(&self.entries, &self.log, &self.filter, self.sort);
        if shown.is_empty() {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.weak(if self.entries.is_empty() {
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
                if self.grid {
                    // Top-aligned rows: `horizontal_wrapped` centres items
                    // vertically, and a tile allocated at height 0 grows from
                    // the row's centre line, so each one landed lower than the
                    // last.
                    let rows = egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true);
                    ui.with_layout(rows, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                        for &index in &shown {
                            self.tile(ui, index, now, bios, &mut actions);
                        }
                    });
                } else {
                    self.list(ui, &shown, now, &mut actions);
                }
            });
        actions
    }

    /// Title, search, sort, filters, view and folder.
    fn header(&mut self, ui: &mut egui::Ui, actions: &mut Vec<LibraryAction>) {
        let library = self;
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
            let change = egui::Button::new("Change folder…").small();
            if ui
                .add_enabled(!library.homebrew.is_running(), change)
                .clicked()
            {
                actions.push(LibraryAction::ChooseFolder);
            }
            if ui.small_button("Rescan").clicked() {
                actions.push(LibraryAction::Rescan);
            }
            if library.homebrew.button(ui) {
                actions.push(LibraryAction::GetHomebrew);
            }
            // Truncated, last: a long path would otherwise widen the panel
            // past a narrow window, and the grid would not wrap.
            ui.add(
                egui::Label::new(egui::RichText::new(format!("{} {folder}", icon::FOLDER)).weak())
                    .truncate(),
            )
            .on_hover_text(folder.as_str());
        });
        for message in library.message.iter().chain(&library.log.error) {
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
    }

    /// One cartridge as a tile: thumbnail, title, icons, last played and
    /// play time. Double-click launches it.
    fn tile(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        now: u64,
        bios: Option<&Bios>,
        actions: &mut Vec<LibraryAction>,
    ) {
        let (crc, path) = {
            let entry = &self.entries[index];
            (entry.crc, entry.path.clone())
        };
        let picture = self.entry_picture(ui.ctx(), crc, &path, bios);
        let entry = &self.entries[index];
        let stats = self.log.stats(entry.crc);
        let selected = self.selected.as_ref() == Some(&entry.path);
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
                            match &picture {
                                Some(texture) => paint_picture(ui, thumb, texture),
                                None => paint_placeholder(ui, thumb, entry),
                            }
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
            // By file, not CRC: the folder may hold copies of a cartridge.
            egui::Id::new(("library_tile", &entry.path)),
            egui::Sense::click(),
        );
        let star = favourite_star(ui, response.rect, &stats);
        if star.clicked() {
            actions.push(LibraryAction::ToggleFavourite(entry.crc));
        } else if response.double_clicked() {
            actions.push(LibraryAction::Launch(entry.path.clone()));
        } else if response.clicked() {
            self.selected = Some(entry.path.clone());
        }
        response
            .on_hover_text("Double-click to play; right-click for box art")
            .context_menu(|ui| self.picture_menu(ui, crc, actions));
    }

    /// The cartridges as a table.
    fn list(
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
                    let entry = &self.entries[index];
                    let stats = self.log.stats(entry.crc);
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
                        .selectable_label(self.selected.as_ref() == Some(&entry.path), entry.title())
                        .on_hover_text(format!("{}\nDouble-click to play", entry.path.display()));
                    let crc = entry.crc;
                    title.context_menu(|ui| self.picture_menu(ui, crc, actions));
                    if title.double_clicked() {
                        actions.push(LibraryAction::Launch(entry.path.clone()));
                    } else if title.clicked() {
                        self.selected = Some(entry.path.clone());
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
        ui.colored_label(tokens.ok, icon::CHECK_CIRCLE)
            .on_hover_text(format!("In the compatibility list\n{}", compat.summary()));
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
    // A child UI, not `ui.put`: the star sits over the tile without moving
    // the layout cursor, which would start the next tile lower.
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(
        egui::Layout::centered_and_justified(egui::Direction::TopDown),
    ))
    .add(egui::Button::new(egui::RichText::new(text).size(18.0).color(colour)).frame(false))
    .on_hover_text(hint)
}

/// Deletes a picture file; one already gone is fine.
fn remove_picture(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not remove {}: {error}", path.display())),
    }
}

/// A thumbnail or box art, as large as fits in `rect` keeping its shape.
fn paint_picture(ui: &egui::Ui, rect: egui::Rect, texture: &egui::TextureHandle) {
    let size = texture.size_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    let shown = egui::Rect::from_center_size(rect.center(), size * scale);
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        crate::theme::radius::WIDGET,
        crate::theme::tokens(ui).bg,
    );
    painter.image(
        texture.id(),
        shown,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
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
