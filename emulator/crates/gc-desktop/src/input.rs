//! The Controls window: key and controller bindings and capturing them.

use super::*;

impl DesktopApp {
    pub(crate) fn set_controls_open(&mut self, open: bool, ctx: &egui::Context) {
        if self.input.controls.open != open {
            self.input.controls.open = open;
            self.input.controls.rebinding = None;
            self.input.controls.rebinding_pad = None;
            if let Some(id) = ctx.memory(|memory| memory.focused()) {
                ctx.memory_mut(|memory| memory.surrender_focus(id));
            }
            ctx.request_repaint();
        }
    }

    pub(crate) fn save_controls(&mut self) {
        self.input.controls.bindings.store(KeyBindings::save, |path, error| {
            format!(
                "Could not save keyboard settings to {}: {error}; changes last only for this session.",
                path.display()
            )
        });
    }

    pub(crate) fn capture_controls(&mut self, ctx: &egui::Context) {
        let Some(control) = self.input.controls.rebinding else {
            return;
        };
        let captured = ctx.input_mut(|input| {
            if !input.focused {
                return None;
            }
            let captured = controls::capture_key(&input.events).or_else(|| {
                (!input.modifiers.is_none())
                    .then_some(Capture::Rejected(controls::SINGLE_KEY_REASON))
            });
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                )
            });
            captured
        });
        match captured {
            Some(Capture::Cancel) => {
                self.input.controls.rebinding = None;
                self.input.controls.notice = "Remapping cancelled.".to_owned();
            }
            Some(Capture::Rejected(reason)) => self.input.controls.notice = reason.to_owned(),
            Some(Capture::Key(key)) => {
                let previous = self.input.controls.bindings.key(control);
                match self.input.controls.bindings.bind(control, key) {
                    Ok(swapped) => {
                        self.input.controls.rebinding = None;
                        self.input.controls.notice = match swapped {
                            Some(other) => format!(
                                "{} is {}; {} was moved to {}.",
                                control.label(),
                                key.name(),
                                other.label(),
                                previous.name()
                            ),
                            None => format!("{} is {}.", control.label(), key.name()),
                        };
                        self.save_controls();
                    }
                    Err(reason) => self.input.controls.notice = reason.to_owned(),
                }
            }
            None => {}
        }
    }

    pub(crate) fn save_pad_bindings(&mut self) {
        self.input.controls
            .pad
            .store(crate::gamepad::PadBindings::save, |path, error| {
                format!(
                    "Could not save controller settings to {}: {error}; changes last only for this session.",
                    path.display()
                )
            });
    }

    /// Binds the first pad button pressed while the Controls window waits
    /// for one. Presses count only while the window is focused, and only from
    /// the frame after the wait began, so a press made just before the click,
    /// or in another app, does not bind.
    pub(crate) fn capture_pad_button(&mut self, ctx: &egui::Context, pressed: &[gilrs::Button]) {
        let Some(control) = self.input.controls.rebinding_pad else {
            return;
        };
        let pass = ctx.cumulative_pass_nr();
        let focused = ctx.input(|input| input.focused);
        let Some(&button) = pressed
            .first()
            .filter(|_| focused && pass > self.input.controls.pad_wait_from)
        else {
            return;
        };
        let family = self.input.gamepads.family();
        let previous = self.input.controls.pad.button(control);
        let swapped = self.input.controls.pad.bind(control, button);
        self.input.controls.rebinding_pad = None;
        self.input.controls.notice = match (swapped, previous) {
            (Some(other), Some(previous)) => format!(
                "{} is {}; {} was moved to {}.",
                control.label(),
                family.label(button),
                other.label(),
                family.label(previous)
            ),
            (Some(other), None) => format!(
                "{} is {}; {} now has no controller button.",
                control.label(),
                family.label(button),
                other.label()
            ),
            (None, _) => format!("{} is {}.", control.label(), family.label(button)),
        };
        self.save_pad_bindings();
    }

    /// The console controls held right now on the keyboard or a pad, for the
    /// Controls window's live preview (game input is off while it is open).
    /// Nothing is lit while the window is in the background.
    pub(crate) fn held_controls(&self, ctx: &egui::Context) -> u16 {
        let (focused, keys) = ctx.input(|input| {
            let keys = Control::ALL
                .into_iter()
                .filter(|&control| {
                    input
                        .keys_down
                        .contains(&self.input.controls.bindings.key(control))
                })
                .fold(0, |held, control| held | control.mask());
            (input.focused, keys)
        });
        if focused {
            keys | self.input.gamepads.buttons(&self.input.controls.pad)
        } else {
            0
        }
    }

    pub(crate) fn show_controls(&mut self, ctx: &egui::Context) {
        let mut open = self.input.controls.open;
        let mut close_requested = false;
        let mut restore_requested = false;
        let mut cancel_requested = false;
        let mut unassign_requested = false;
        let mut selected = None;
        let mut selected_pad = None;
        let mut profile_requested = None;
        if self.input.controls.rebinding_pad.is_some()
            && ctx.input(|input| input.key_pressed(egui::Key::Escape))
        {
            cancel_requested = true;
        }
        let held = self.held_controls(ctx);
        let family = self.input.gamepads.family();
        let pads = self.input.gamepads.connected();
        egui::Window::new("Controls")
            .open(&mut open)
            .resizable(false)
            .vscroll(true)
            .show(ctx, |ui| {
                let tokens = crate::theme::tokens(ui);
                ui.set_max_width(460.0);
                ui.label(CONTROLS_HELP);
                ui.label(match pads.first() {
                    Some(name) => format!(
                        "Controller: {name} (the left stick also moves). Controls light up \
                         while held; close this window to play."
                    ),
                    None => "No controller connected. Controls light up while held; close \
                             this window to play."
                        .to_owned(),
                });
                if let Some((_, title)) = &self.input.controls.cart
                    && self.input.controls.global_path.is_ok()
                {
                    let mut own = self.input.controls.profile;
                    let name = if title.is_empty() { "this game" } else { title };
                    if ui
                        .checkbox(&mut own, format!("Separate controls for {name}"))
                        .on_hover_text(
                            "Keep these bindings for this cartridge only; other games use the \
                             usual ones. Turning it off deletes this game's bindings.",
                        )
                        .changed()
                    {
                        profile_requested = Some(own);
                    }
                }
                ui.separator();
                egui::Grid::new("keyboard_bindings")
                    .num_columns(3)
                    .spacing([16.0, 4.0])
                    .show(ui, |ui| {
                        ui.strong("Control");
                        ui.strong("Key");
                        ui.strong("Controller");
                        ui.end_row();
                        for control in Control::ALL {
                            let name = egui::RichText::new(control.label());
                            if held & control.mask() != 0 {
                                ui.label(name.strong().color(tokens.accent))
                                    .on_hover_text("Held now");
                            } else {
                                ui.label(name);
                            }
                            let label = if self.input.controls.rebinding == Some(control) {
                                "Press a key..."
                            } else {
                                self.input.controls.bindings.key(control).name()
                            };
                            if ui
                                .add(egui::Button::new(label).min_size(Vec2::new(120.0, 0.0)))
                                .on_hover_text("Click, then press a key")
                                .clicked()
                            {
                                selected = Some(control);
                            }
                            let label = if self.input.controls.rebinding_pad == Some(control) {
                                "Press a button..."
                            } else {
                                self.input
                                    .controls
                                    .pad
                                    .button(control)
                                    .map_or("None", |button| family.label(button))
                            };
                            if ui
                                .add(egui::Button::new(label).min_size(Vec2::new(120.0, 0.0)))
                                .on_hover_text("Click, then press a button on the controller")
                                .clicked()
                            {
                                selected_pad = Some(control);
                            }
                            ui.end_row();
                        }
                    });
                if !self.input.controls.notice.is_empty() {
                    ui.label(&self.input.controls.notice);
                }
                // Both files share a folder, so a bad path is reported once.
                let pad_error =
                    self.input.controls.pad.error.as_ref().filter(|error| {
                        self.input.controls.bindings.error.as_ref() != Some(*error)
                    });
                for error in [self.input.controls.bindings.error.as_ref(), pad_error]
                    .into_iter()
                    .flatten()
                {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.horizontal(|ui| {
                    if ui.button("Restore defaults").clicked() {
                        restore_requested = true;
                    }
                    if self.input.controls.rebinding_pad.is_some()
                        && ui
                            .button("Unassign")
                            .on_hover_text("No controller button for this control")
                            .clicked()
                    {
                        unassign_requested = true;
                    }
                    if (self.input.controls.rebinding.is_some()
                        || self.input.controls.rebinding_pad.is_some())
                        && ui.button("Cancel").clicked()
                    {
                        cancel_requested = true;
                    }
                    if ui.button("Close").clicked() {
                        close_requested = true;
                    }
                });
            });

        if let Some(own) = profile_requested {
            self.set_game_profile(own);
        }
        if !open || close_requested {
            self.set_controls_open(false, ctx);
        } else if restore_requested {
            *self.input.controls.bindings = KeyBindings::default();
            *self.input.controls.pad = crate::gamepad::PadBindings::default();
            self.input.controls.rebinding = None;
            self.input.controls.rebinding_pad = None;
            self.input.controls.notice =
                "Default keyboard and controller controls restored.".to_owned();
            self.save_controls();
            self.save_pad_bindings();
        } else if unassign_requested && let Some(control) = self.input.controls.rebinding_pad {
            self.input.controls.pad.unassign(control);
            self.input.controls.rebinding_pad = None;
            self.input.controls.notice = format!("{} has no controller button.", control.label());
            self.save_pad_bindings();
        } else if cancel_requested {
            self.input.controls.rebinding = None;
            self.input.controls.rebinding_pad = None;
            self.input.controls.notice = "Remapping cancelled.".to_owned();
        } else if let Some(control) = selected {
            self.input.controls.rebinding = Some(control);
            self.input.controls.rebinding_pad = None;
            self.input.controls.notice = format!("Press a key for {}.", control.label());
        } else if let Some(control) = selected_pad {
            self.input.controls.rebinding_pad = Some(control);
            self.input.controls.pad_wait_from = ctx.cumulative_pass_nr();
            self.input.controls.rebinding = None;
            self.input.controls.notice = if pads.is_empty() {
                format!(
                    "Plug in a controller, then press a button for {}.",
                    control.label()
                )
            } else {
                format!("Press a controller button for {}.", control.label())
            };
        }
        if restore_requested
            || cancel_requested
            || unassign_requested
            || selected.is_some()
            || selected_pad.is_some()
        {
            ctx.request_repaint();
        }
    }
}

/// The Controls window's instructions.
pub(crate) const CONTROLS_HELP: &str = "Select a binding, then press a key or a controller \
    button; a binding already in use swaps. Esc cancels. Tab, F2/F3/F5/F10 and F6/F9 are \
    reserved, and key combinations are not supported.";
