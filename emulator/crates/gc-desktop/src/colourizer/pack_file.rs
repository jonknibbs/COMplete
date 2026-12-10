//! The Colourizer's pack-file buttons: Save, Revert, Save As and Open.

use super::*;

impl Colourizer {
    /// Save, Revert, Save As and Open for the pack file.
    pub(super) fn file_buttons(
        &mut self,
        ui: &mut egui::Ui,
        settings: &mut DesktopSettings,
        settings_path: Option<&Path>,
        crc: u32,
        outcome: &mut Outcome,
    ) {
        if ui
            .add_enabled(self.dirty && self.pack.is_some(), egui::Button::new("Save"))
            .clicked()
            && let Some(path) = self.path.clone()
        {
            self.message = Some(match self.save_to(&path) {
                Ok(()) => format!("Saved {}", path.display()),
                Err(error) => error,
            });
        }
        if ui
            .add_enabled(self.dirty, egui::Button::new("Revert"))
            .clicked()
        {
            self.revert(settings, settings_path);
            self.installed = None;
            self.message = Some("Reverted to the saved pack".to_owned());
        }
        if ui
            .add_enabled(self.pack.is_some(), egui::Button::new("Save As..."))
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Colour pack", &["gcpack"])
                .set_file_name(format!("{crc:08X}.gcpack"))
                .save_file()
        {
            match self.save_to(&path) {
                Ok(()) => {
                    if let Some(settings_path) = settings_path {
                        settings.set_colour_pack_path(settings_path, crc, &path);
                        outcome.settings_changed = true;
                    }
                    self.message = Some(format!("Saved {}", path.display()));
                }
                Err(error) => self.message = Some(error),
            }
        }
        if ui.button("Open...").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Colour pack", &["gcpack"])
                .pick_file()
        {
            match read_pack(&path, crc, self.key.map_or(0, |(_, size)| size)) {
                Ok(Some(pack)) => {
                    // A new file starts a new history, as loading a cart's
                    // pack does: undoing into the old pack would save it
                    // over this file.
                    self.undo.clear();
                    self.redo.clear();
                    self.pack = Some(pack);
                    self.path = Some(path.clone());
                    self.dirty = false;
                    self.revision += 1;
                    if let Some(settings_path) = settings_path {
                        settings.set_colour_pack_path(settings_path, crc, &path);
                        outcome.settings_changed = true;
                    }
                    self.message = Some(format!("Opened {}", path.display()));
                }
                Ok(None) => self.message = Some(format!("{}: not found", path.display())),
                Err(error) => self.message = Some(error),
            }
        }
    }
}
