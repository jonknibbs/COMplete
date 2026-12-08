//! Pad and stylus input: the controls window and key capture, the stylus
//! and the touch-grid overlay.

use super::*;

impl DesktopApp {
    pub(crate) fn paint_touch_grid(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        hovered: Option<(usize, usize)>,
    ) {
        let cell_rect = |column: usize, row: usize| {
            egui::Rect::from_min_max(
                egui::pos2(
                    rect.left() + rect.width() * column as f32 / GRID_COLUMNS as f32,
                    rect.top() + rect.height() * row as f32 / GRID_ROWS as f32,
                ),
                egui::pos2(
                    rect.left() + rect.width() * (column + 1) as f32 / GRID_COLUMNS as f32,
                    rect.top() + rect.height() * (row + 1) as f32 / GRID_ROWS as f32,
                ),
            )
        };

        if let Some((column, row)) = hovered {
            painter.rect_filled(
                cell_rect(column, row),
                0.0,
                egui::Color32::from_rgba_unmultiplied(48, 48, 48, 36),
            );
        }
        if let Some((column, row)) = self
            .session.system
            .as_ref()
            .and_then(|system| system.bus().input().stylus)
            .map(|(column, row)| (column as usize, row as usize))
        {
            painter.rect_filled(
                cell_rect(column, row),
                0.0,
                egui::Color32::from_rgba_unmultiplied(48, 48, 48, 96),
            );
        }

        let grid_colour = egui::Color32::from_rgba_unmultiplied(48, 48, 48, 150);
        for column in 0..=GRID_COLUMNS {
            let x = rect.left() + rect.width() * column as f32 / GRID_COLUMNS as f32;
            painter.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                egui::Stroke::new(1.0_f32, grid_colour),
            );
        }
        for row in 0..=GRID_ROWS {
            let y = rect.top() + rect.height() * row as f32 / GRID_ROWS as f32;
            painter.line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                egui::Stroke::new(1.0_f32, grid_colour),
            );
        }
    }

    pub(crate) fn hovered_touch_cell(&self, ctx: &egui::Context) -> Option<(usize, usize)> {
        let rect = self.display.screen_rect?;
        let pos = ctx.input(|input| input.pointer.hover_pos())?;
        if !rect.contains(pos) {
            return None;
        }
        let x = ((pos.x - rect.left()) * SCREEN_WIDTH as f32 / rect.width()) as u32;
        let y = ((pos.y - rect.top()) * SCREEN_HEIGHT as f32 / rect.height()) as u32;
        let mut input = InputState::default();
        input.set_stylus_pixel(
            x.min(SCREEN_WIDTH as u32 - 1),
            y.min(SCREEN_HEIGHT as u32 - 1),
        );
        input
            .stylus
            .map(|(column, row)| (column as usize, row as usize))
    }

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
                                self.input.controls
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
                let pad_error = self
                    .input.controls
                    .pad
                    .error
                    .as_ref()
                    .filter(|error| self.input.controls.bindings.error.as_ref() != Some(*error));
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
                    if (self.input.controls.rebinding.is_some() || self.input.controls.rebinding_pad.is_some())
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
            self.input.controls.notice = "Default keyboard and controller controls restored.".to_owned();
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

    pub(crate) fn update_stylus(&mut self, ctx: &egui::Context) {
        self.input.pad_touching = false;
        let Some(rect) = self.display.screen_rect else {
            return;
        };
        let (pressed, down, origin, pos) = ctx.input(|input| {
            (
                input.pointer.primary_pressed(),
                input.focused && input.pointer.primary_down(),
                input.pointer.press_origin(),
                input.pointer.interact_pos(),
            )
        });
        // A press touches the screen only if it began there, on the screen
        // itself rather than a menu or window drawn over it, and no menu was
        // open (so a click that dismisses a menu is not a tap).
        if pressed {
            self.input.stylus_press_blocked =
                menu_open(ctx) || !origin.is_some_and(|origin| screen_on_top(ctx, rect, origin));
        }
        let stylus = if down && !self.input.stylus_press_blocked {
            pos.filter(|pos| screen_on_top(ctx, rect, *pos)).map(|pos| {
                let x = ((pos.x - rect.left()) * SCREEN_WIDTH as f32 / rect.width()) as u32;
                let y = ((pos.y - rect.top()) * SCREEN_HEIGHT as f32 / rect.height()) as u32;
                (
                    x.min(SCREEN_WIDTH as u32 - 1),
                    y.min(SCREEN_HEIGHT as u32 - 1),
                )
            })
        } else {
            None
        };
        // Without the mouse on the screen, a pad's tap button touches at the
        // right-stick cursor.
        let pad = self.pad_stylus(ctx);
        let pad = pad.filter(|&(x, y)| screen_on_top(ctx, rect, pixel_centre(rect, x, y)));
        self.input.pad_touching = stylus.is_none() && pad.is_some();
        let stylus = stylus.or(pad);
        if let Some((x, y)) = stylus {
            if let Some(system) = &mut self.session.system {
                system.input_mut().set_stylus_pixel(x, y);
            }
        } else if let Some(system) = &mut self.session.system {
            system.input_mut().stylus = None;
        }
    }
}

impl DesktopApp {
    /// Moves the right-stick cursor and returns where a pad's tap button
    /// touches, if one is held. Only while pad buttons reach the console
    /// (the window is focused, no menu is open and no text field has the
    /// keyboard).
    fn pad_stylus(&mut self, ctx: &egui::Context) -> Option<(u32, u32)> {
        let (now, dt) = ctx.input(|input| (input.time, input.stable_dt));
        if !self.input.pad_input_allowed || menu_open(ctx) {
            self.input.pad_cursor.update((0.0, 0.0), false, dt, now);
            return None;
        }
        let tapping = self.input.gamepads.tapping(&self.input.controls.pad);
        let stick = self.input.gamepads.right_stick();
        if self.input.pad_cursor.update(stick, tapping, dt, now) {
            ctx.request_repaint();
        } else if let Some(seconds) = self.input.pad_cursor.hides_in(now) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(seconds.max(0.0)));
        }
        self.input.pad_cursor.touch()
    }

    /// The right-stick cursor over the screen in `rect`, while in use.
    pub(crate) fn paint_pad_cursor(&self, ui: &egui::Ui, rect: egui::Rect) {
        let now = ui.ctx().input(|input| input.time);
        let Some((x, y)) = self.input.pad_cursor.visible(now) else {
            return;
        };
        let pixel = rect.size() / Vec2::new(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32);
        let centre = pixel_centre(rect, x, y);
        let radius = (pixel.min_elem() * 2.5).max(5.0);
        let painter = ui.painter();
        if self.input.pad_touching {
            painter.circle_filled(centre, radius, egui::Color32::from_white_alpha(140));
        }
        painter.circle_stroke(
            centre,
            radius + 1.0,
            egui::Stroke::new(1.0_f32, egui::Color32::BLACK),
        );
        painter.circle_stroke(
            centre,
            radius,
            egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
        );
    }
}

/// The centre of console pixel (`x`, `y`) on the screen drawn in `rect`.
pub(crate) fn pixel_centre(rect: egui::Rect, x: u32, y: u32) -> egui::Pos2 {
    let pixel = rect.size() / Vec2::new(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32);
    rect.min + Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * pixel
}

/// Whether `pos` is on the game screen and nothing is drawn over it there.
fn screen_on_top(ctx: &egui::Context, screen: egui::Rect, pos: egui::Pos2) -> bool {
    screen.contains(pos)
        && ctx
            .layer_id_at(pos)
            .is_none_or(|layer| layer.order == egui::Order::Background)
}

/// Whether a drop-down menu or popup is showing (egui draws them in the
/// foreground layer).
pub(crate) fn menu_open(ctx: &egui::Context) -> bool {
    ctx.memory(|memory| {
        memory
            .areas()
            .visible_layer_ids()
            .iter()
            .any(|layer| layer.order == egui::Order::Foreground)
    })
}

/// The Controls window's instructions.
pub(crate) const CONTROLS_HELP: &str = "Select a binding, then press a key or a controller \
    button; a binding already in use swaps. Esc cancels. Tab, F2/F3/F5/F10 and F6/F9 are \
    reserved, and key combinations are not supported.";
