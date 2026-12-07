//! The status bar's input indicator: which console buttons are held and where
//! the stylus touches, as the console sees them this frame (keyboard, typing
//! and stylus combined). Like the joystick indicator in emulators such as VICE.

use eframe::egui::{self, Align2, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use gc_core::bus::{GRID_COLUMNS, GRID_ROWS, InputState, button};

use crate::theme::{self, Tokens};

/// A part of the indicator that lights up.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Part {
    Button(u16),
    Stylus,
}

/// The D-pad arms: button and (column, row) in the 3×3 cross.
const DPAD: [(u16, (u8, u8)); 4] = [
    (button::UP, (1, 0)),
    (button::LEFT, (0, 1)),
    (button::RIGHT, (2, 1)),
    (button::DOWN, (1, 2)),
];

const FACE: [(u16, &str); 4] = [
    (button::A, "A"),
    (button::B, "B"),
    (button::C, "C"),
    (button::D, "D"),
];

const SYSTEM: [(u16, &str, &str); 3] = [
    (button::MENU, egui_phosphor::regular::LIST, "Menu"),
    (button::PAUSE, egui_phosphor::regular::PAUSE, "Pause"),
    (button::SOUND, egui_phosphor::regular::SPEAKER_HIGH, "Sound"),
];

const DPAD_CELL: f32 = 5.0;
const FACE_SIZE: f32 = 13.0;
const SYSTEM_WIDTH: f32 = 17.0;
const GROUP_GAP: f32 = 8.0;
const ITEM_GAP: f32 = 2.0;
const HEIGHT: f32 = 15.0;
/// The stylus grid is drawn at 2 points per column.
const GRID_WIDTH: f32 = 2.0 * GRID_COLUMNS as f32;

/// The parts lit by `input`, in drawing order.
#[cfg(test)]
pub(crate) fn lit_parts(input: InputState) -> Vec<Part> {
    let pressed = |mask: u16| input.buttons & mask != 0;
    let mut parts: Vec<Part> = DPAD
        .iter()
        .map(|&(mask, _)| mask)
        .chain(FACE.iter().map(|&(mask, _)| mask))
        .chain(SYSTEM.iter().map(|&(mask, _, _)| mask))
        .filter(|&mask| pressed(mask))
        .map(Part::Button)
        .collect();
    if input.stylus.is_some() {
        parts.push(Part::Stylus);
    }
    parts
}

/// Names of what is pressed, for the tooltip.
fn describe(input: InputState) -> String {
    let mut names: Vec<String> = Vec::new();
    for (mask, name) in [
        (button::UP, "Up"),
        (button::DOWN, "Down"),
        (button::LEFT, "Left"),
        (button::RIGHT, "Right"),
    ] {
        if input.buttons & mask != 0 {
            names.push(name.to_owned());
        }
    }
    for (mask, name) in FACE {
        if input.buttons & mask != 0 {
            names.push(name.to_owned());
        }
    }
    for (mask, _, name) in SYSTEM {
        if input.buttons & mask != 0 {
            names.push(name.to_owned());
        }
    }
    if input.buttons & button::POWER != 0 {
        names.push("Power".to_owned());
    }
    if let Some((column, row)) = input.stylus {
        names.push(format!("stylus at column {}, row {}", column + 1, row + 1));
    }
    if names.is_empty() {
        "Console input: nothing pressed".to_owned()
    } else {
        format!("Console input: {}", names.join(", "))
    }
}

/// Draws the indicator for `input`.
pub(crate) fn show(ui: &mut egui::Ui, input: InputState) -> egui::Response {
    let width = 3.0 * DPAD_CELL
        + GROUP_GAP
        + 4.0 * FACE_SIZE
        + 3.0 * ITEM_GAP
        + GROUP_GAP
        + 3.0 * SYSTEM_WIDTH
        + 2.0 * ITEM_GAP
        + GROUP_GAP
        + GRID_WIDTH;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, HEIGHT), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint(ui, rect, input);
    }
    response.on_hover_text(describe(input))
}

fn paint(ui: &egui::Ui, rect: Rect, input: InputState) {
    let t: &Tokens = theme::tokens(ui);
    let painter = ui.painter_at(rect.expand(1.0));
    let pressed = |mask: u16| input.buttons & mask != 0;
    let fill = |lit: bool| if lit { t.accent } else { t.raised };
    let ink = |lit: bool| if lit { t.on_accent } else { t.text_weak };
    let radius = CornerRadius::same(2);
    let mut x = rect.left();

    // D-pad: a cross of five cells, the arms lit when held.
    let dpad_top = rect.center().y - 1.5 * DPAD_CELL;
    let cell = |column: u8, row: u8, x: f32| {
        Rect::from_min_size(
            Pos2::new(
                x + f32::from(column) * DPAD_CELL,
                dpad_top + f32::from(row) * DPAD_CELL,
            ),
            Vec2::splat(DPAD_CELL),
        )
    };
    painter.rect_filled(cell(1, 1, x), 0.0, t.raised);
    for (mask, (column, row)) in DPAD {
        painter.rect_filled(cell(column, row, x), 0.0, fill(pressed(mask)));
    }
    x += 3.0 * DPAD_CELL + GROUP_GAP;

    // A-D: round buttons with their letters.
    let font = FontId::proportional(9.0);
    for (mask, label) in FACE {
        let lit = pressed(mask);
        let centre = Pos2::new(x + FACE_SIZE / 2.0, rect.center().y);
        painter.circle_filled(centre, FACE_SIZE / 2.0, fill(lit));
        painter.text(centre, Align2::CENTER_CENTER, label, font.clone(), ink(lit));
        x += FACE_SIZE + ITEM_GAP;
    }
    x += GROUP_GAP - ITEM_GAP;

    // Menu, Pause, Sound: small pills with icons.
    let icon_font = FontId::proportional(11.0);
    for (mask, icon, _) in SYSTEM {
        let lit = pressed(mask);
        let pill = Rect::from_center_size(
            Pos2::new(x + SYSTEM_WIDTH / 2.0, rect.center().y),
            Vec2::new(SYSTEM_WIDTH, FACE_SIZE),
        );
        painter.rect_filled(pill, radius, fill(lit));
        painter.text(
            pill.center(),
            Align2::CENTER_CENTER,
            icon,
            icon_font.clone(),
            ink(lit),
        );
        x += SYSTEM_WIDTH + ITEM_GAP;
    }
    x += GROUP_GAP - ITEM_GAP;

    // Stylus: a miniature touch grid in the LCD colour, the touched cell lit.
    let grid = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(GRID_WIDTH, HEIGHT));
    let screen = t
        .lcd
        .gamma_multiply(if input.stylus.is_some() { 0.8 } else { 0.45 });
    painter.rect_filled(grid, radius, screen);
    painter.rect_stroke(
        grid,
        radius,
        Stroke::new(1.0_f32, t.border),
        egui::StrokeKind::Outside,
    );
    if let Some((column, row)) = input.stylus {
        let size = Vec2::new(GRID_WIDTH / GRID_COLUMNS as f32, HEIGHT / GRID_ROWS as f32);
        let min = grid.min + Vec2::new(f32::from(column) * size.x, f32::from(row) * size.y);
        painter.rect_filled(Rect::from_min_size(min, size).expand(0.75), 0.0, t.accent);
    }
}
