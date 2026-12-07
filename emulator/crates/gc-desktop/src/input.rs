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
            .system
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
        let rect = self.screen_rect?;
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
        if self.controls.open != open {
            self.controls.open = open;
            self.controls.rebinding = None;
            if let Some(id) = ctx.memory(|memory| memory.focused()) {
                ctx.memory_mut(|memory| memory.surrender_focus(id));
            }
            ctx.request_repaint();
        }
    }

    pub(crate) fn save_controls(&mut self) {
        self.controls.bindings.store(KeyBindings::save, |path, error| {
            format!(
                "Could not save keyboard settings to {}: {error}; changes last only for this session.",
                path.display()
            )
        });
    }

    pub(crate) fn capture_controls(&mut self, ctx: &egui::Context) {
        let Some(control) = self.controls.rebinding else {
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
                self.controls.rebinding = None;
                self.controls.notice = "Remapping cancelled.".to_owned();
            }
            Some(Capture::Rejected(reason)) => self.controls.notice = reason.to_owned(),
            Some(Capture::Key(key)) => {
                let previous = self.controls.bindings.key(control);
                match self.controls.bindings.bind(control, key) {
                    Ok(swapped) => {
                        self.controls.rebinding = None;
                        self.controls.notice = match swapped {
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
                    Err(reason) => self.controls.notice = reason.to_owned(),
                }
            }
            None => {}
        }
    }

    pub(crate) fn show_controls(&mut self, ctx: &egui::Context) {
        let mut open = self.controls.open;
        let mut close_requested = false;
        let mut restore_requested = false;
        let mut cancel_requested = false;
        let mut selected = None;
        egui::Window::new("Keyboard controls")
            .open(&mut open)
            .resizable(false)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.label("Select a binding, then press a key. Esc cancels.");
                ui.label(
                    "Tab, F2/F3/F5/F10 and F6/F9 (save states) are reserved; modifiers and combinations are not supported.",
                );
                ui.label("If a key is already assigned, the two bindings are swapped.");
                ui.label(
                    "Close this window to use game inputs. Emulation continues unless paused.",
                );
                ui.separator();
                egui::Grid::new("keyboard_bindings")
                    .num_columns(2)
                    .spacing([16.0, 4.0])
                    .show(ui, |ui| {
                        for control in Control::ALL {
                            ui.label(control.label());
                            let label = if self.controls.rebinding == Some(control) {
                                "Press a key..."
                            } else {
                                self.controls.bindings.key(control).name()
                            };
                            if ui
                                .add(egui::Button::new(label).min_size(Vec2::new(120.0, 0.0)))
                                .clicked()
                            {
                                selected = Some(control);
                            }
                            ui.end_row();
                        }
                    });
                if !self.controls.notice.is_empty() {
                    ui.label(&self.controls.notice);
                }
                if let Some(error) = &self.controls.bindings.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.horizontal(|ui| {
                    if ui.button("Restore defaults").clicked() {
                        restore_requested = true;
                    }
                    if self.controls.rebinding.is_some() && ui.button("Cancel").clicked() {
                        cancel_requested = true;
                    }
                    if ui.button("Close").clicked() {
                        close_requested = true;
                    }
                });
            });

        if !open || close_requested {
            self.set_controls_open(false, ctx);
        } else if restore_requested {
            *self.controls.bindings = KeyBindings::default();
            self.controls.rebinding = None;
            self.controls.notice = "Default keyboard controls restored.".to_owned();
            self.save_controls();
        } else if cancel_requested {
            self.controls.rebinding = None;
            self.controls.notice = "Remapping cancelled.".to_owned();
        } else if let Some(control) = selected {
            self.controls.rebinding = Some(control);
            self.controls.notice = format!("Press a key for {}.", control.label());
        }
        if restore_requested || cancel_requested || selected.is_some() {
            ctx.request_repaint();
        }
    }

    pub(crate) fn update_stylus(&mut self, ctx: &egui::Context) {
        let Some(rect) = self.screen_rect else {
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
            self.stylus_press_blocked =
                menu_open(ctx) || !origin.is_some_and(|origin| screen_on_top(ctx, rect, origin));
        }
        let stylus = if down && !self.stylus_press_blocked {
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
        if let Some((x, y)) = stylus {
            if let Some(system) = &mut self.system {
                system.input_mut().set_stylus_pixel(x, y);
            }
        } else if let Some(system) = &mut self.system {
            system.input_mut().stylus = None;
        }
    }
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
