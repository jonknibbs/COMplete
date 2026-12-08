//! The cartridge panel: per-slot patches and cheats, and the cartridge
//! prompt window.

use super::*;

pub(crate) enum CartAction {
    Insert(usize),
    InsertRecent(usize),
    Eject(usize),
    SetPatch(&'static Patch, bool),
    SetCheat(usize, bool),
    ReloadCheats,
}

pub(crate) struct DesktopCheat {
    pub(crate) definition: Cheat,
    pub(crate) enabled: bool,
}

pub(crate) fn disabled_cheats(definitions: Vec<Cheat>) -> Vec<DesktopCheat> {
    definitions
        .into_iter()
        .map(|definition| DesktopCheat {
            definition,
            enabled: false,
        })
        .collect()
}

/// Built-in cheats followed by any definitions in the user's file.
pub(crate) fn read_cheats(path: &Path) -> Result<Vec<DesktopCheat>, String> {
    let contents = match gc_core::file::read_text_capped(path, gc_host::cheats::MAX_FILE) {
        Ok(contents) => contents,
        Err(gc_core::file::ReadError::Io(error))
            if error.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok(disabled_cheats(gc_host::cheats::builtin()));
        }
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    gc_host::cheats::parse_with_builtin(&contents)
        .map(disabled_cheats)
        .map_err(|error| format!("Invalid cheats in {}: {error}", path.display()))
}

/// The built-in patches plus those defined in `dir/*.toml` (format in
/// `gc_host::patch_defs`), and why the file patches were not loaded; then
/// none of them are.
pub(crate) fn load_patch_files(dir: &Path) -> (PatchSet, Option<String>) {
    let mut set = PatchSet::default();
    let error = gc_host::patch_defs::load_dir(dir)
        .and_then(|patches| set.register(patches))
        .err()
        .map(|error| format!("Patch definitions not loaded: {error}"));
    (set, error)
}

impl DesktopApp {
    pub(crate) fn apply_cart_action(&mut self, action: CartAction) {
        match action {
            CartAction::Insert(slot) => self.insert_cart_dialog(slot),
            CartAction::InsertRecent(index) => {
                if let Some(cart) = self.settings.recent.get(index) {
                    let path = cart.path.clone();
                    if let Err(error) = self.insert_cart_file(0, &path) {
                        self.notify(ToastKind::Error, error);
                    }
                }
            }
            CartAction::Eject(slot) => self.eject_cart(slot),
            CartAction::SetPatch(patch, enabled) => self.set_patch(patch, enabled),
            CartAction::SetCheat(index, enabled) => self.set_cheat(index, enabled),
            CartAction::ReloadCheats => self.reload_cheats(),
        }
    }

    pub(crate) fn set_cheat(&mut self, index: usize, enabled: bool) {
        let Some(cheat) = self.session.cheats.get(index) else {
            self.notify(
                ToastKind::Error,
                "Could not change cheat: definition no longer exists",
            );
            return;
        };
        let name = cheat.definition.name.clone();
        let selected = self
            .session.cheats
            .iter()
            .enumerate()
            .filter(|(i, cheat)| if *i == index { enabled } else { cheat.enabled })
            .map(|(_, cheat)| cheat.definition.clone())
            .collect();
        let Some(system) = &mut self.session.system else {
            self.notify(ToastKind::Warn, "Load a BIOS before enabling cheats");
            return;
        };
        match system.set_cheats(selected) {
            Ok(()) => {
                self.session.cheats[index].enabled = enabled;
                self.notify(
                    ToastKind::Ok,
                    format!(
                        "Cheat {name} {}",
                        if enabled { "enabled" } else { "disabled" }
                    ),
                );
            }
            Err(error) => self.notify(ToastKind::Error, format!("Could not enable cheat: {error}")),
        }
    }

    pub(crate) fn reload_cheats(&mut self) {
        let result = self
            .session.cheats
            .path
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|path| read_cheats(path));
        match result {
            Ok(cheats) => {
                if let Some(system) = &mut self.session.system {
                    system
                        .set_cheats(Vec::new())
                        .expect("empty cheat list is valid");
                }
                *self.session.cheats = cheats;
                self.session.cheats.error = None;
                self.notify(ToastKind::Ok, "Cheats reloaded; all cheats are disabled");
            }
            Err(error) => {
                self.notify(
                    ToastKind::Error,
                    format!("Could not reload cheats; previous cheats remain active: {error}"),
                );
                self.session.cheats.error = Some(error);
            }
        }
    }

    /// Switches a patch in the settings and on any inserted cartridge it
    /// targets. Display-only patches take effect at once; ROM edits power-cycle.
    pub(crate) fn set_patch(&mut self, patch: &'static Patch, enabled: bool) {
        self.settings.set_patch(patch, enabled);
        self.save_settings();
        let state = if enabled { "enabled" } else { "disabled" };
        let Some(system) = &mut self.session.system else {
            return;
        };
        let mut swapped = false;
        for slot in 0..2 {
            let Some(cart) = &system.bus().carts()[slot] else {
                continue;
            };
            if !self.session.patch_set.available(cart).any(|p| p.id == patch.id) {
                continue;
            }
            let chosen: Vec<_> = self
                .session.patch_set
                .available(cart)
                .filter(|p| self.settings.patch_enabled(p))
                .collect();
            match cart.with_patches(&chosen) {
                Ok(cart) => {
                    if let Some((crc, _)) = &mut self.session.carts.files[slot] {
                        *crc = cart.file_crc;
                    }
                    system.insert_cart(slot, cart);
                    swapped = true;
                }
                Err(error) => {
                    // Keep the setting as it was, so the next load is not refused too.
                    self.settings.set_patch(patch, !enabled);
                    self.save_settings();
                    self.notify(ToastKind::Error, format!("Could not apply {}: {error}", patch.id));
                    return;
                }
            }
        }
        let message = if !swapped {
            format!(
                "Patch {} {state}; it applies when {} is inserted",
                patch.id, patch.game
            )
        } else if patch.changes_rom() {
            self.boot();
            self.session.running = true;
            format!("Patch {} {state}; the machine was power-cycled", patch.id)
        } else {
            format!("Patch {} {state}", patch.id)
        };
        self.notify(ToastKind::Ok, message);
    }

    /// Applies the patches enabled in the settings to a freshly loaded
    /// cartridge. A patch that cannot be applied (its expected bytes differ,
    /// or it edits the same bytes as one before it, which patch files make
    /// possible) is left out; the others still apply. Returns a note naming
    /// the patches left out.
    pub(crate) fn with_enabled_patches(&self, cart: Cart) -> (Cart, Option<String>) {
        let mut kept: Vec<&'static Patch> = Vec::new();
        let mut refused = Vec::new();
        for patch in self
            .session.patch_set
            .available(&cart)
            .filter(|p| self.settings.patch_enabled(p))
        {
            kept.push(patch);
            if let Err(error) = cart.with_patches(&kept) {
                kept.pop();
                refused.push(error.to_string());
            }
        }
        let note = (!refused.is_empty()).then(|| format!("patch left out: {}", refused.join("; ")));
        if kept.is_empty() {
            return (cart, note);
        }
        match cart.with_patches(&kept) {
            Ok(patched) => (patched, note),
            Err(_) => (cart, note),
        }
    }

    /// Always-visible summary of both cartridge slots, read from the running machine.
    pub(crate) fn show_cartridge_panel(&mut self, ctx: &egui::Context) -> Option<CartAction> {
        let mut action = None;
        egui::TopBottomPanel::bottom("cartridges").show(ctx, |ui| {
            egui::Grid::new("cartridge_slots")
                .num_columns(7)
                .spacing([12.0, 2.0])
                .show(ui, |ui| {
                    for slot in 0..2 {
                        let cart = self
                            .session.system
                            .as_ref()
                            .and_then(|system| system.bus().carts()[slot].as_ref());
                        let name = format!("Slot {}", slot + 1);
                        if slot == 0 {
                            ui.strong(name).on_hover_text(
                                "The BIOS Cartridge icon and Emulation > Launch cartridge start this slot",
                            );
                        } else {
                            ui.label(name);
                        }
                        match cart {
                            Some(cart) => {
                                let title = ui.label(cart.title());
                                match gc_enhance::compat::for_cart(cart) {
                                    Some(entry) => {
                                        let mut text = format!("Pacing: {}", entry.pacing.label());
                                        for note in entry.notes {
                                            text.push('\n');
                                            text.push_str(note);
                                        }
                                        title.on_hover_text(text);
                                    }
                                    None => {
                                        title.on_hover_text("Not in the compatibility database");
                                    }
                                }
                                let file = self.session.carts.files[slot]
                                    .as_ref()
                                    .filter(|(crc, _)| *crc == cart.file_crc)
                                    .map(|(_, path)| path);
                                match file {
                                    Some(path) => {
                                        ui.label(
                                            path.file_name().map_or_else(String::new, |name| {
                                                name.to_string_lossy().into_owned()
                                            }),
                                        )
                                        .on_hover_text(path.display().to_string());
                                    }
                                    None => {
                                        ui.weak("(unknown file)");
                                    }
                                }
                                ui.label(format_size(cart.file_size));
                                ui.monospace(format!("CRC32 {:08X}", cart.file_crc));
                            }
                            None => {
                                ui.weak("Empty");
                                ui.label("");
                                ui.label("");
                                ui.label("");
                            }
                        }
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(self.session.system.is_some(), egui::Button::new("Insert…"))
                                .on_hover_text(format!("Insert a cartridge into slot {}", slot + 1))
                                .clicked()
                            {
                                action = Some(CartAction::Insert(slot));
                            }
                            if ui
                                .add_enabled(cart.is_some(), egui::Button::new("Eject"))
                                .on_hover_text(format!("Eject slot {}", slot + 1))
                                .clicked()
                            {
                                action = Some(CartAction::Eject(slot));
                            }
                        });
                        if slot == 0 {
                            ui.weak("BIOS launches this slot");
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });
            if let Some(warning) = &self.session.carts.warning {
                ui.colored_label(ui.visuals().warn_fg_color, warning);
            }
        });
        action
    }

    pub(crate) fn show_cart_prompt(&self, ctx: &egui::Context) -> Option<PromptChoice> {
        let prompt = self.session.carts.prompt.as_ref()?;
        let mut choice = None;
        let response = egui::Modal::new(egui::Id::new("cartridge_prompt")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.heading("Choose a cartridge");
            if let Some(message) = &prompt.message {
                ui.colored_label(ui.visuals().warn_fg_color, message);
            }
            ui.label("The cartridge is inserted into slot 1 before the BIOS starts.");
            if ui
                .button("Choose cartridge…")
                .on_hover_text("Pick a cartridge file (.tgc)")
                .clicked()
            {
                choice = Some(PromptChoice::Choose);
            }
            if !self.settings.recent.is_empty() {
                ui.separator();
                ui.label("Recent cartridges");
                egui::ScrollArea::vertical()
                    .max_height(200.0)
                    .show(ui, |ui| {
                        for (index, cart) in self.settings.recent.iter().enumerate() {
                            if ui
                                .button(cart.file_name())
                                .on_hover_text(format!(
                                    "{}\nCRC32 {:08X}",
                                    cart.path.display(),
                                    cart.crc
                                ))
                                .clicked()
                            {
                                choice = Some(PromptChoice::Recent(index));
                            }
                        }
                    });
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .button("Start without cartridge")
                    .on_hover_text("Boot the BIOS only and forget the startup cartridge")
                    .clicked()
                {
                    choice = Some(PromptChoice::WithoutCart);
                }
                if ui
                    .button("Cancel")
                    .on_hover_text("Boot the BIOS without a cartridge this time")
                    .clicked()
                {
                    choice = Some(PromptChoice::Cancel);
                }
            });
        });
        choice.or_else(|| response.should_close().then_some(PromptChoice::Cancel))
    }
}
