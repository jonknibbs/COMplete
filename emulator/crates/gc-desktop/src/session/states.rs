//! Save states: slot files, quick save and load, previews, rewind and the file dialogs.

use super::*;

impl DesktopApp {
    pub(crate) fn quick_save(&mut self) {
        let label = format!("slot {}", self.session.states.slot);
        match self.session.slot_path() {
            Ok(path) => {
                if let Some(dir) = path.parent()
                    && let Err(error) = std::fs::create_dir_all(dir)
                {
                    self.notify(
                        ToastKind::Error,
                        format!("Could not save {label}: {}: {error}", dir.display()),
                    );
                    return;
                }
                match self.session.keep_other_bios_state(&path) {
                    Ok(None) => self.save_state_to(&path, &label),
                    Ok(Some(kept)) => {
                        self.save_state_to(&path, &label);
                        self.notify(
                            ToastKind::Warn,
                            format!(
                                "The state in {label} was made with another BIOS. It is kept as \
                                 {}; Load state… opens it once that BIOS is loaded.",
                                kept.display()
                            ),
                        );
                    }
                    Err(error) => self.notify(
                        ToastKind::Error,
                        format!("Could not save {label}: its state from another BIOS could not be moved: {error}"),
                    ),
                }
            }
            Err(error) => self.notify(ToastKind::Error, error),
        }
    }

    pub(crate) fn quick_load(&mut self) {
        let label = format!("slot {}", self.session.states.slot);
        match self.session.slot_path() {
            Ok(path) if !path.exists() => {
                self.notify(ToastKind::Warn, format!("{label} is empty for this game"));
                // Deleted outside the app: the Save states window catches up.
                self.state_picker.stale = true;
            }
            Ok(path) => self.load_state_from(&path, &label),
            Err(error) => self.notify(ToastKind::Error, error),
        }
    }

    pub(crate) fn save_state_to(&mut self, path: &std::path::Path, label: &str) {
        let Some(system) = &self.session.system else {
            self.notify(ToastKind::Warn, "Load a BIOS before using save states");
            return;
        };
        let state = system.save_state();
        let screenshot = state_preview::encode(
            &system.framebuffer_rgba_with_bios_colour(self.settings.bios_colour),
            &state,
        );
        self.session.states.preview = None;
        self.state_picker.stale = true;
        let (kind, message) = match savestate::write_file(path, &state) {
            Ok(()) => {
                let image_path = path.with_extension("gcs.png");
                let result = screenshot
                    .map_err(std::io::Error::other)
                    .and_then(|data| gc_core::file::write_atomic(&image_path, &data));
                match result {
                    Ok(()) => (
                        ToastKind::Ok,
                        format!("Saved {label} at frame {}", system.frame()),
                    ),
                    Err(error) => {
                        let cleanup = match std::fs::remove_file(&image_path) {
                            Ok(()) => String::new(),
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                                String::new()
                            }
                            Err(error) => format!("; could not remove old screenshot: {error}"),
                        };
                        (
                            ToastKind::Warn,
                            format!(
                                "Saved {label}, but could not save screenshot to {}: {error}{cleanup}",
                                image_path.display()
                            ),
                        )
                    }
                }
            }
            Err(error) => (
                ToastKind::Error,
                format!("Could not save {label} to {}: {error}", path.display()),
            ),
        };
        self.notify(kind, message);
    }

    pub(crate) fn load_state_file(&mut self, path: &std::path::Path, label: &str) -> bool {
        let Some(system) = &mut self.session.system else {
            self.notify(ToastKind::Warn, "Load a BIOS before using save states");
            return false;
        };
        let data = savestate::read_file(path);
        // A warning from an earlier load does not describe this file.
        self.session.carts.warning = data
            .as_ref()
            .ok()
            .and_then(|data| savestate::inspect(data).ok())
            .and_then(|info| slot_layout_warning(&info.machine.carts, &system.machine_id().carts));
        let mut ram_before = Box::new(*system.bus().ext_ram());
        if let Some(auto) = &self.session.carts.auto_launch {
            auto.put_settings_back(&mut ram_before);
        }
        let result = data.and_then(|data| system.load_state(&data));
        let loaded = result.is_ok();
        let (tell_of_copy, ram_error) = match loaded {
            true => self.session.battery.state_loaded(ram_before, system),
            false => (false, None),
        };
        let (kind, message) = match result {
            Ok(()) => {
                self.session.states.rewind.clear();
                self.state_restored();
                let note = if tell_of_copy {
                    format!(
                        ". High scores and phone book went back too; the ones from before are kept in the {} folder",
                        crate::battery::COPIES_DIR
                    )
                } else {
                    String::new()
                };
                (
                    ToastKind::Ok,
                    format!(
                        "Loaded {label} at frame {}{note}",
                        self.session.system.as_ref().unwrap().frame()
                    ),
                )
            }
            Err(error) => {
                self.state_picker.stale = true;
                (
                    ToastKind::Error,
                    format!("Could not load {label}: {}", explain::state(&error)),
                )
            }
        };
        self.notify(kind, message);
        if let Some(error) = ram_error {
            self.notify(ToastKind::Error, error);
        }
        loaded
    }

    /// Resets what depends on the running machine after a state is loaded.
    fn state_restored(&mut self) {
        self.debugger.memory.heatmap.reset();
        self.web_link.unplug();
        self.modem.unplug();
        if let Some(audio) = &self.session.audio.output {
            self.session.audio.error = audio.clear().err();
        }
        if let Some(system) = &mut self.session.system {
            self.session.cartridge_tap.cancel(system.input_mut());
        }
        self.session
            .carts
            .cancel_launch(self.session.system.as_mut());
        self.session.pacing.restart(Instant::now());
    }

    /// Steps back to the previous rewind snapshot.
    pub(crate) fn rewind(&mut self) {
        let Some(system) = &mut self.session.system else {
            return;
        };
        let now = system.frame();
        let Some(snapshot) = self.session.states.rewind.rewind(now) else {
            self.notify(ToastKind::Warn, "Nothing to rewind to yet");
            return;
        };
        let target = snapshot.frame;
        // Keep the current buttons held: the snapshot's input is stale.
        let input = *system.input_mut();
        match system.load_state(&snapshot.state) {
            Ok(()) => {
                *system.input_mut() = input;
                self.state_restored();
                self.session.status = format!(
                    "Rewound {:.1} s ({:.0} s of history left)",
                    (now - target) as f64 / TARGET_FPS,
                    self.session
                        .states
                        .rewind
                        .seconds_available(target, TARGET_FPS)
                );
            }
            Err(error) => {
                self.session.states.rewind.clear();
                self.notify(ToastKind::Error, format!("Could not rewind: {error}"));
            }
        }
    }

    /// Rewinds continuously while `held`: one snapshot straight away, then
    /// one every [`rewind::HOLD_STEP`]. Emulation waits until it is released.
    pub(crate) fn update_rewind_hold(&mut self, held: bool, now: Instant) {
        if !held {
            if self.session.states.rewind_hold.take().is_some() {
                self.session.pacing.restart(Instant::now());
            }
            return;
        }
        let Some(frame) = self.session.system.as_ref().map(System::frame) else {
            return;
        };
        let hold = self.session.states.rewind_hold.get_or_insert(rewind::Hold {
            start_frame: frame,
            next_step: now,
        });
        if now >= hold.next_step {
            hold.next_step = now + rewind::HOLD_STEP;
            self.rewind();
        }
    }

    pub(crate) fn save_state_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save state as")
            .add_filter("Game.com save state", &[savestate::EXTENSION])
            .set_file_name(format!("state.{}", savestate::EXTENSION))
            .save_file()
        else {
            return;
        };
        let label = path.display().to_string();
        self.save_state_to(&path, &label);
    }

    pub(crate) fn load_state_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Load state")
            .add_filter("Game.com save state", &[savestate::EXTENSION])
            .pick_file()
        else {
            return;
        };
        let label = path.display().to_string();
        self.load_state_from(&path, &label);
    }
}

impl crate::app_state::Session {
    /// Slot files live in a per-game folder so slot numbers are not shared
    /// between cartridges.
    pub(crate) fn slot_path(&self) -> Result<PathBuf, String> {
        self.slot_path_for(self.states.slot)
    }

    /// The file of state slot `slot` for the inserted game.
    pub(crate) fn slot_path_for(&self, slot: u8) -> Result<PathBuf, String> {
        let system = self
            .system
            .as_ref()
            .ok_or("Load a BIOS before using save states")?;
        let dir = self.states.dir.as_ref().map_err(Clone::clone)?;
        Ok(dir
            .join(game_state_key(system))
            .join(format!("slot{slot}.{}", savestate::EXTENSION)))
    }

    /// Moves the state at `path` aside if it was made with another BIOS: it
    /// loads only with that one, so a save must not replace it. Returns where
    /// it went.
    fn keep_other_bios_state(&self, path: &Path) -> std::io::Result<Option<PathBuf>> {
        let Some(system) = &self.system else {
            return Ok(None);
        };
        // A missing or damaged state is no one's to keep.
        let Some(state) = savestate::read_file(path)
            .ok()
            .and_then(|data| savestate::inspect(&data).ok())
        else {
            return Ok(None);
        };
        let current = system.machine_id();
        let made_with = |id: &savestate::MachineId| (id.internal_crc, id.kernel_crc);
        if made_with(&state.machine) == made_with(&current) {
            return Ok(None);
        }
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        // Switching back and forth keeps each state, not only the last.
        let kept = crate::battery::unused_path(
            path.parent().unwrap_or(Path::new("")),
            &format!("{name}-bios-{:08X}", state.machine.kernel_crc),
            savestate::EXTENSION,
        );
        std::fs::rename(path, &kept)?;
        // Only a picture: a state without one still loads.
        let _ = std::fs::rename(
            path.with_extension("gcs.png"),
            kept.with_extension("gcs.png"),
        );
        Ok(Some(kept))
    }

    pub(crate) fn show_state_preview(&mut self, ui: &mut egui::Ui) {
        let path = match self.slot_path() {
            Ok(path) => path,
            Err(error) => {
                ui.label(error);
                return;
            }
        };
        if self
            .states
            .preview
            .as_ref()
            .is_none_or(|(cached, _)| cached != &path)
        {
            let preview = state_preview::read(&path);
            self.states.preview_texture = preview
                .as_ref()
                .ok()
                .and_then(|preview| preview.as_ref())
                .and_then(|preview| preview.image.clone())
                .map(|image| {
                    ui.ctx()
                        .load_texture("state-preview", image, TextureOptions::NEAREST)
                });
            self.states.preview = Some((path, preview));
        }
        match &self.states.preview.as_ref().unwrap().1 {
            Ok(Some(preview)) => {
                ui.label(format!("Saved: {}", preview.saved_at));
                if let Some(texture) = &self.states.preview_texture {
                    ui.image((
                        texture.id(),
                        Vec2::new(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32),
                    ));
                } else {
                    ui.label("No screenshot available");
                }
            }
            Ok(None) => {
                ui.label("Empty slot for this game");
            }
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        }
    }

    /// Takes a rewind snapshot when one is due.
    pub(super) fn capture_rewind(&mut self) {
        if self.fast_launching() {
            return;
        }
        let Some(system) = &self.system else {
            return;
        };
        let frame = system.frame();
        if self.states.rewind.due(frame) {
            self.states.rewind.push(frame, system.save_state());
        }
    }
}
