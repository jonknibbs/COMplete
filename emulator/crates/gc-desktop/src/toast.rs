//! Toast notifications (PLAN item 33): short messages for the result of
//! something the player did (a state saved, a cheat switched, an error they
//! can recover from), stacked in the bottom-right corner of the space the
//! panels leave. Each fades out on its own, sooner for good news than for
//! errors. Toasts take no pointer input, so they never block a tap on the
//! game screen, a menu or a panel under them. Ongoing state (booting, the
//! CPU speed) stays in the status bar.

use eframe::egui::{self, Align2, Color32, CornerRadius, Stroke, Vec2};
use egui_phosphor::regular as icon;

use crate::theme::{self, radius, space};

/// How a toast is coloured and how long it stays.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ToastKind {
    Ok,
    Warn,
    Error,
}

impl ToastKind {
    /// Seconds on screen.
    fn lifetime(self) -> f64 {
        match self {
            Self::Ok => 3.0,
            Self::Warn => 5.0,
            Self::Error => 8.0,
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Ok => icon::CHECK_CIRCLE,
            Self::Warn => icon::WARNING,
            Self::Error => icon::X_CIRCLE,
        }
    }

    fn colour(self, tokens: &theme::Tokens) -> Color32 {
        match self {
            Self::Ok => tokens.ok,
            Self::Warn => tokens.warn,
            Self::Error => tokens.error,
        }
    }
}

/// The most toasts shown at once; older ones make way, errors last.
const MAX_TOASTS: usize = 4;
/// Seconds a toast takes to fade out at the end of its life.
const FADE: f64 = 0.3;
/// The width of every toast; longer text wraps.
const WIDTH: f32 = 320.0;

struct Toast {
    kind: ToastKind,
    text: String,
    /// When it goes away; set the first time it is shown.
    until: Option<f64>,
}

#[derive(Default)]
pub(crate) struct Toasts {
    list: Vec<Toast>,
}

impl Toasts {
    /// Shows `text`. The same message as the newest toast restarts that
    /// toast instead of stacking a copy.
    pub(crate) fn push(&mut self, kind: ToastKind, text: impl Into<String>) {
        let text = text.into();
        if let Some(last) = self.list.last_mut()
            && last.kind == kind
            && last.text == text
        {
            last.until = None;
            return;
        }
        self.list.push(Toast {
            kind,
            text,
            until: None,
        });
        if self.list.len() > MAX_TOASTS {
            let oldest = self
                .list
                .iter()
                .position(|toast| toast.kind != ToastKind::Error)
                .unwrap_or(0);
            self.list.remove(oldest);
        }
    }

    /// The newest toast still showing.
    #[cfg(test)]
    pub(crate) fn latest(&self) -> Option<(ToastKind, &str)> {
        self.list
            .last()
            .map(|toast| (toast.kind, toast.text.as_str()))
    }

    /// Forgets every toast.
    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.list.clear();
    }

    /// Draws the toasts in the bottom-right corner of `free` (the space the
    /// panels leave) and drops the expired ones.
    pub(crate) fn show(&mut self, ctx: &egui::Context, free: egui::Rect) {
        let now = ctx.input(|input| input.time);
        for toast in &mut self.list {
            toast.until.get_or_insert(now + toast.kind.lifetime());
        }
        self.list
            .retain(|toast| toast.until.is_some_and(|until| now < until));
        if self.list.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::new("toasts"))
            // Under menus and popups, so a toast never hides a menu item.
            .order(egui::Order::Middle)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(free.right_bottom() - Vec2::splat(space::L))
            // Click-through: the game, menus and panels under a toast keep
            // their input, and a resting pointer cannot hold a toast up.
            .interactable(false)
            .show(ctx, |ui| {
                let tokens = theme::tokens(ui);
                // Oldest at the top, newest at the bottom by the corner. The
                // toasts share one width, so the area is no bigger than they are.
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = space::M;
                    for toast in &self.list {
                        let left = toast.until.map_or(0.0, |until| until - now);
                        ui.scope(|ui| {
                            ui.set_opacity((left / FADE).clamp(0.0, 1.0) as f32);
                            toast_frame(ui, tokens, toast);
                        });
                    }
                });
            });
        let next = self
            .list
            .iter()
            .filter_map(|toast| toast.until)
            .map(|until| until - FADE - now)
            .fold(f64::INFINITY, f64::min);
        if next <= 0.0 {
            ctx.request_repaint();
        } else if next.is_finite() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(next));
        }
    }
}

/// One toast: a surface card with a coloured bar on the left, the kind's
/// icon and the text.
fn toast_frame(ui: &mut egui::Ui, tokens: &theme::Tokens, toast: &Toast) {
    let colour = toast.kind.colour(tokens);
    let frame = egui::Frame::new()
        .fill(tokens.surface)
        .stroke(Stroke::new(1.0_f32, tokens.border))
        .corner_radius(CornerRadius::same(radius::WINDOW))
        .inner_margin(egui::Margin {
            left: (space::L + 3.0) as i8,
            right: space::L as i8,
            top: space::M as i8,
            bottom: space::M as i8,
        })
        .shadow(ui.visuals().popup_shadow)
        .show(ui, |ui| {
            // One width for every toast, so the stack has a straight edge.
            ui.set_min_width(WIDTH);
            let row = Vec2::new(WIDTH, ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(
                row,
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(
                        egui::RichText::new(toast.kind.icon())
                            .color(colour)
                            .size(16.0),
                    );
                    ui.add(
                        egui::Label::new(egui::RichText::new(&toast.text).color(tokens.text))
                            .wrap(),
                    );
                },
            );
        });
    // The bar along the left edge, inside the rounded corners.
    let rect = frame.response.rect;
    let bar = egui::Rect::from_min_size(
        rect.min + Vec2::new(1.0, 1.0),
        Vec2::new(3.0, rect.height() - 2.0),
    );
    ui.painter().rect_filled(
        bar,
        CornerRadius {
            nw: radius::WINDOW,
            sw: radius::WINDOW,
            ne: 0,
            se: 0,
        },
        colour,
    );
}

impl crate::DesktopApp {
    /// Shows `text` as a toast.
    pub(crate) fn notify(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.toasts.push(kind, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toasts_stack_dedupe_and_expire() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        let frame = |toasts: &mut Toasts, time: f64| {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| toasts.show(ctx, ctx.screen_rect()));
        };
        toasts.push(ToastKind::Ok, "Saved");
        toasts.push(ToastKind::Ok, "Saved");
        assert_eq!(toasts.list.len(), 1, "a repeat restarts the toast");
        toasts.push(ToastKind::Error, "Could not load");
        frame(&mut toasts, 0.0);
        // The good news goes first; the error stays longer.
        frame(&mut toasts, 4.0);
        assert_eq!(toasts.latest(), Some((ToastKind::Error, "Could not load")));
        assert_eq!(toasts.list.len(), 1);
        frame(&mut toasts, 8.5);
        assert_eq!(toasts.latest(), None);
        // Only the newest few are kept.
        for n in 0..6 {
            toasts.push(ToastKind::Warn, format!("{n}"));
        }
        assert_eq!(toasts.list.len(), MAX_TOASTS);
        assert_eq!(toasts.latest(), Some((ToastKind::Warn, "5")));
        // An error outlasts newer good news in a full stack.
        toasts.clear();
        toasts.push(ToastKind::Error, "Could not reload cheats");
        for n in 0..6 {
            toasts.push(ToastKind::Ok, format!("Saved {n}"));
        }
        assert_eq!(toasts.list[0].text, "Could not reload cheats");
        assert_eq!(toasts.list.len(), MAX_TOASTS);
    }
}
