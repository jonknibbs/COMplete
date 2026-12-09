//! The stylus: the mouse and a pad's right-stick cursor touching the screen,
//! and the touch-grid overlay.

use super::*;

/// The touch grid over the screen in `rect`, shading the `hovered` cell and
/// the `touched` one, where the console's stylus is down.
pub(crate) fn paint_touch_grid(
    painter: &egui::Painter,
    rect: egui::Rect,
    hovered: Option<(usize, usize)>,
    touched: Option<(usize, usize)>,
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
    if let Some((column, row)) = touched {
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

/// The touch-grid cell under the mouse on the screen drawn in `rect`.
pub(crate) fn hovered_touch_cell(ctx: &egui::Context, rect: egui::Rect) -> Option<(usize, usize)> {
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

impl crate::app_state::Input {
    /// Puts the console's stylus where the mouse, or a pad's tap button,
    /// touches the screen drawn in `screen`; leaves it alone with no screen.
    pub(crate) fn update_stylus(
        &mut self,
        ctx: &egui::Context,
        screen: Option<egui::Rect>,
        system: Option<&mut System>,
    ) {
        self.pad_touching = false;
        let Some(rect) = screen else {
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
        if pressed {
            self.stylus_press_blocked = press_blocked(ctx, rect, origin);
        }
        let stylus = if down && !self.stylus_press_blocked {
            pos.filter(|pos| screen_on_top(ctx, rect, *pos))
                .map(|pos| screen_pixel(rect, pos))
        } else {
            None
        };
        // Without the mouse on the screen, a pad's tap button touches at the
        // right-stick cursor.
        let pad = self.pad_stylus(ctx);
        let pad = pad.filter(|&(x, y)| screen_on_top(ctx, rect, pixel_centre(rect, x, y)));
        self.pad_touching = stylus.is_none() && pad.is_some();
        let stylus = stylus.or(pad);
        if let Some(system) = system {
            match stylus {
                Some((x, y)) => system.input_mut().set_stylus_pixel(x, y),
                None => system.input_mut().stylus = None,
            }
        }
    }

    /// Moves the right-stick cursor and returns where a pad's tap button
    /// touches, if one is held. Only while pad buttons reach the console
    /// (the window is focused, no menu is open and no text field has the
    /// keyboard).
    fn pad_stylus(&mut self, ctx: &egui::Context) -> Option<(u32, u32)> {
        let (now, dt) = ctx.input(|input| (input.time, input.stable_dt));
        if !self.pad_input_allowed || menu_open(ctx) {
            self.pad_cursor.update((0.0, 0.0), false, dt, now);
            return None;
        }
        let tapping = self.gamepads.tapping(&self.controls.pad);
        let stick = self.gamepads.right_stick();
        if self.pad_cursor.update(stick, tapping, dt, now) {
            ctx.request_repaint();
        } else if let Some(seconds) = self.pad_cursor.hides_in(now) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(seconds.max(0.0)));
        }
        self.pad_cursor.touch()
    }

    /// The right-stick cursor over the screen in `rect`, while in use.
    pub(crate) fn paint_pad_cursor(&self, ui: &egui::Ui, rect: egui::Rect) {
        let now = ui.ctx().input(|input| input.time);
        let Some((x, y)) = self.pad_cursor.visible(now) else {
            return;
        };
        let pixel = rect.size() / Vec2::new(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32);
        let centre = pixel_centre(rect, x, y);
        let radius = (pixel.min_elem() * 2.5).max(5.0);
        let painter = ui.painter();
        if self.pad_touching {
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

/// Whether a press that began at `origin` must not touch the screen at
/// `rect`: it began off the screen, on something drawn over it, or while a
/// menu was open (so a click that dismisses a menu is not a tap). Decided
/// once, when the press begins.
pub(crate) fn press_blocked(
    ctx: &egui::Context,
    rect: egui::Rect,
    origin: Option<egui::Pos2>,
) -> bool {
    menu_open(ctx) || !origin.is_some_and(|origin| screen_on_top(ctx, rect, origin))
}

/// The console pixel under `pos` on a screen drawn at `rect`.
pub(crate) fn screen_pixel(rect: egui::Rect, pos: egui::Pos2) -> (u32, u32) {
    let x = ((pos.x - rect.left()) * SCREEN_WIDTH as f32 / rect.width()) as u32;
    let y = ((pos.y - rect.top()) * SCREEN_HEIGHT as f32 / rect.height()) as u32;
    (
        x.min(SCREEN_WIDTH as u32 - 1),
        y.min(SCREEN_HEIGHT as u32 - 1),
    )
}

/// The centre of console pixel (`x`, `y`) on the screen drawn in `rect`.
pub(crate) fn pixel_centre(rect: egui::Rect, x: u32, y: u32) -> egui::Pos2 {
    let pixel = rect.size() / Vec2::new(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32);
    rect.min + Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * pixel
}

/// Whether `pos` is on the game screen and nothing is drawn over it there.
pub(crate) fn screen_on_top(ctx: &egui::Context, screen: egui::Rect, pos: egui::Pos2) -> bool {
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
