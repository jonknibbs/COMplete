//! Where the game screen sits in the window: the optional device frame
//! drawn around it (Video > Device frame) and the eased move when the
//! layout changes (PLAN item 31). The screen rect stays the stylus area, so
//! touches line up with the picture whatever is drawn around it.

use eframe::egui::{self, Color32, FontId, Pos2, Rect, Stroke, Vec2};

use crate::ui::{ScreenScaling, screen_rect_in};

/// The frame's margins around the screen, in screen widths (left, right)
/// and heights (top, bottom).
const LEFT: f32 = 0.52;
const RIGHT: f32 = 0.52;
const TOP: f32 = 0.16;
const BOTTOM: f32 = 0.34;

/// How long a layout change takes to ease into place, in seconds.
pub(crate) const MOVE_SECONDS: f64 = 0.22;

/// The screen rect in `area` with the device frame around it: the screen
/// is placed by `scaling` in the room the frame leaves, and the whole body
/// is centred. `None` when the body would not fit around a 1:1 screen.
pub(crate) fn framed_screen_rect(
    area: Rect,
    scaling: ScreenScaling,
    pixels_per_point: f32,
) -> Option<Rect> {
    let body_per_screen = Vec2::new(1.0 + LEFT + RIGHT, 1.0 + TOP + BOTTOM);
    let room = Rect::from_min_size(area.min, area.size() / body_per_screen);
    let screen = screen_rect_in(room, scaling, pixels_per_point);
    let body = body_rect(screen);
    if body.width() > area.width() + 0.5 || body.height() > area.height() + 0.5 {
        return None;
    }
    let shift = (area.size() - body.size()) / 2.0 + area.min.to_vec2() - body.min.to_vec2();
    let snap = |value: f32| (value * pixels_per_point).round() / pixels_per_point;
    let min = screen.min + shift;
    Some(Rect::from_min_size(
        egui::pos2(snap(min.x), snap(min.y)),
        screen.size(),
    ))
}

/// The device body around a screen drawn in `screen`.
pub(crate) fn body_rect(screen: Rect) -> Rect {
    let (w, h) = (screen.width(), screen.height());
    Rect::from_min_max(
        egui::pos2(screen.min.x - LEFT * w, screen.min.y - TOP * h),
        egui::pos2(screen.max.x + RIGHT * w, screen.max.y + BOTTOM * h),
    )
}

/// Paints the device frame around `screen`: body, bezel, a direction pad,
/// four face buttons and three small system buttons. Our own drawing, with
/// no maker's name or logo.
pub(crate) fn paint_device_frame(painter: &egui::Painter, screen: Rect) {
    let h = screen.height();
    let body = body_rect(screen);
    let shell = Color32::from_rgb(54, 57, 62);
    let shell_light = Color32::from_rgb(78, 82, 88);
    let shell_dark = Color32::from_rgb(34, 36, 40);
    let ink = Color32::from_rgb(150, 154, 160);

    // Body with a lighter rim, like light along the top edge.
    let radius = 0.22 * h;
    painter.rect_filled(body, radius, shell);
    painter.rect_stroke(
        body.shrink(0.01 * h),
        radius,
        Stroke::new(0.012 * h, shell_light),
        egui::StrokeKind::Inside,
    );

    // Bezel: a dark glass surround a little bigger than the picture.
    let bezel = screen.expand2(Vec2::new(0.06 * h, 0.06 * h));
    painter.rect_filled(bezel, 0.05 * h, Color32::from_rgb(22, 23, 26));
    painter.rect_stroke(
        bezel,
        0.05 * h,
        Stroke::new(0.008 * h, shell_dark),
        egui::StrokeKind::Outside,
    );

    // Direction pad, left of the screen.
    let pad = Pos2::new(
        body.min.x + LEFT * screen.width() / 2.0,
        screen.center().y + 0.08 * h,
    );
    painter.circle_filled(pad, 0.24 * h, shell_dark);
    let arm = Vec2::new(0.34 * h, 0.11 * h);
    for size in [arm, Vec2::new(arm.y, arm.x)] {
        let rect = Rect::from_center_size(pad, size);
        painter.rect_filled(rect, 0.02 * h, Color32::from_rgb(28, 29, 32));
        painter.rect_stroke(
            rect,
            0.02 * h,
            Stroke::new(0.006 * h, shell_light),
            egui::StrokeKind::Inside,
        );
    }

    // Four face buttons in a diamond, right of the screen.
    let face = Pos2::new(body.max.x - RIGHT * screen.width() / 2.0, pad.y);
    let spread = 0.15 * h;
    let font = FontId::proportional(0.06 * h);
    for (label, offset) in [
        ("A", Vec2::new(-spread, 0.0)),
        ("B", Vec2::new(0.0, -spread)),
        ("C", Vec2::new(spread, 0.0)),
        ("D", Vec2::new(0.0, spread)),
    ] {
        let centre = face + offset;
        painter.circle_filled(centre, 0.075 * h, Color32::from_rgb(30, 31, 35));
        painter.circle_stroke(centre, 0.075 * h, Stroke::new(0.006 * h, shell_light));
        painter.text(
            centre,
            egui::Align2::CENTER_CENTER,
            label,
            font.clone(),
            ink,
        );
    }

    // System buttons under the screen.
    let row = bezel.max.y + (body.max.y - bezel.max.y) * 0.45;
    let small = FontId::proportional(0.045 * h);
    for (index, label) in ["MENU", "SOUND", "PAUSE"].into_iter().enumerate() {
        let centre = Pos2::new(screen.center().x + (index as f32 - 1.0) * 0.3 * h, row);
        painter.rect_filled(
            Rect::from_center_size(centre, Vec2::new(0.15 * h, 0.045 * h)),
            0.0225 * h,
            shell_dark,
        );
        painter.text(
            centre + Vec2::new(0.0, 0.065 * h),
            egui::Align2::CENTER_CENTER,
            label,
            small.clone(),
            ink,
        );
    }

    // Speaker slots, bottom right.
    let grille = Pos2::new(face.x, body.max.y - 0.16 * h);
    for slot in 0..4 {
        let x = grille.x + (slot as f32 - 1.5) * 0.045 * h;
        painter.line_segment(
            [
                Pos2::new(x - 0.03 * h, grille.y + 0.05 * h),
                Pos2::new(x + 0.03 * h, grille.y - 0.05 * h),
            ],
            Stroke::new(0.016 * h, shell_dark),
        );
    }
}

/// Eases the screen from where it was to its new place when the layout
/// changes (scaling mode, device frame), but not when the window is
/// resized, so dragging a window edge stays immediate.
#[derive(Default)]
pub(crate) struct ScreenMove {
    layout: Option<(ScreenScaling, bool)>,
    shown: Option<Rect>,
    moving: Option<(Rect, f64)>,
}

impl ScreenMove {
    /// Where to draw the screen this frame, given where it belongs and the
    /// layout that put it there. `animate` false moves at once.
    pub(crate) fn place(
        &mut self,
        target: Rect,
        layout: (ScreenScaling, bool),
        now: f64,
        animate: bool,
    ) -> Rect {
        if self.layout.is_some_and(|old| old != layout)
            && animate
            && let Some(shown) = self.shown
        {
            self.moving = Some((shown, now));
        }
        self.layout = Some(layout);
        let rect = match self.moving {
            Some((from, start)) if animate && now - start < MOVE_SECONDS => {
                let t = ((now - start) / MOVE_SECONDS).clamp(0.0, 1.0) as f32;
                let eased = t * t * (3.0 - 2.0 * t);
                Rect::from_min_max(
                    from.min.lerp(target.min, eased),
                    from.max.lerp(target.max, eased),
                )
            }
            _ => {
                self.moving = None;
                target
            }
        };
        self.shown = Some(rect);
        rect
    }

    /// Whether the screen is still on its way.
    pub(crate) fn moving(&self) -> bool {
        self.moving.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

    #[test]
    fn the_framed_screen_leaves_room_for_the_body_and_is_centred() {
        let area = Rect::from_min_size(egui::pos2(10.0, 20.0), Vec2::new(1100.0, 700.0));
        for scaling in ScreenScaling::ALL {
            let screen = framed_screen_rect(area, scaling, 1.0).unwrap();
            let body = body_rect(screen);
            assert!(
                area.expand(0.5).contains_rect(body),
                "{scaling:?}: {body:?}"
            );
            if scaling != ScreenScaling::Stretch {
                let ratio = screen.width() / screen.height();
                let native = SCREEN_WIDTH as f32 / SCREEN_HEIGHT as f32;
                assert!((ratio - native).abs() < 0.01, "{scaling:?} keeps the shape");
            }
            let centre = body.center() - area.center();
            assert!(centre.length() < 1.0, "{scaling:?} centred: {centre:?}");
        }
        let integer = framed_screen_rect(area, ScreenScaling::Integer, 1.0).unwrap();
        assert_eq!(integer.width() % SCREEN_WIDTH as f32, 0.0);
        // Too small for the body around a 1:1 screen: no frame.
        let tiny = Rect::from_min_size(Pos2::ZERO, Vec2::new(250.0, 200.0));
        assert_eq!(framed_screen_rect(tiny, ScreenScaling::Fit, 1.0), None);
    }

    #[test]
    fn layout_changes_ease_but_resizes_do_not() {
        let small = Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 160.0));
        let big = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 480.0));
        let fit = (ScreenScaling::Fit, false);
        let integer = (ScreenScaling::Integer, false);
        let mut screen = ScreenMove::default();
        assert_eq!(screen.place(small, fit, 0.0, true), small);
        // A resize with the same layout jumps.
        assert_eq!(screen.place(big, fit, 0.1, true), big);
        assert!(!screen.moving());
        // A layout change starts from where the screen was.
        assert_eq!(screen.place(small, integer, 1.0, true), big);
        let halfway = screen.place(small, integer, 1.0 + MOVE_SECONDS / 2.0, true);
        assert!(halfway.width() < 600.0 && halfway.width() > 200.0);
        assert!(screen.moving());
        assert_eq!(
            screen.place(small, integer, 1.0 + MOVE_SECONDS + 0.01, true),
            small
        );
        assert!(!screen.moving());
        // With transitions off it jumps.
        assert_eq!(screen.place(big, fit, 2.0, false), big);
    }
}
