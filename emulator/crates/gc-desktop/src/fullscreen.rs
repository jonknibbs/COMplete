//! Borderless fullscreen (F11 or Alt+Enter; Esc leaves it). In fullscreen
//! the cursor hides until the mouse moves, and the menu and status bars
//! come over the picture only when the mouse goes to the top or bottom edge
//! of the display, so they do not cover the screen's edge rows otherwise.

use std::time::{Duration, Instant};

use eframe::egui;

use crate::hotkeys::Hotkey;

/// How long the cursor stays after the mouse stops moving, and how long the
/// bars show on entering fullscreen.
pub(crate) const HIDE_DELAY: Duration = Duration::from_secs(2);

/// How close to the display's top or bottom edge, in points, the mouse
/// brings up the bars.
pub(crate) const EDGE: f32 = 4.0;

/// How the menu bar and status bar are drawn this frame.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Chrome {
    /// In a window: panels beside the screen.
    #[default]
    Docked,
    /// Fullscreen, called up: drawn over the picture's edges, so the
    /// picture does not move when they come and go.
    Overlay,
    /// Fullscreen: not drawn.
    Hidden,
}

/// A fullscreen key pressed this frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FullscreenKey {
    Toggle,
    Leave,
}

#[derive(Default)]
pub(crate) struct Fullscreen {
    /// Whether the window is (or has been asked to be) fullscreen.
    pub(crate) on: bool,
    /// The fullscreen state the window last reported, to notice changes
    /// made outside the app (eframe restoring it at start, the OS leaving it).
    reported: Option<bool>,
    /// When the mouse last moved with no button held.
    last_motion: Option<Instant>,
    /// Until when the bars show regardless of the mouse (just after
    /// entering fullscreen, so it is clear how to get back).
    bars_until: Option<Instant>,
    /// A close was put off to leave fullscreen first.
    close_pending: bool,
}

/// What is left of `delay` since `since`, if anything.
fn left(since: Option<Instant>, delay: Duration, now: Instant) -> Option<Duration> {
    since
        .and_then(|at| delay.checked_sub(now.saturating_duration_since(at)))
        .filter(|left| !left.is_zero())
}

impl Fullscreen {
    /// Asks the window to enter or leave fullscreen.
    pub(crate) fn set(&mut self, ctx: &egui::Context, on: bool) {
        if self.on != on {
            self.on = on;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
            let now = Instant::now();
            self.last_motion = Some(now);
            self.bars_until = Some(now);
        }
    }

    /// Follows the window's reported state, then works out how the bars are
    /// drawn this frame, and hides the cursor once the mouse is idle.
    pub(crate) fn chrome(&mut self, ctx: &egui::Context, menu_open: bool, now: Instant) -> Chrome {
        let (reported, moved, hover, display) = ctx.input(|input| {
            (
                input.viewport().fullscreen,
                input.pointer.delta() != egui::Vec2::ZERO && !input.pointer.any_down(),
                input.pointer.hover_pos(),
                input.screen_rect(),
            )
        });
        if reported != self.reported {
            self.reported = reported;
            if let Some(on) = reported {
                self.on = on;
            }
        }
        if !self.on {
            return Chrome::Docked;
        }
        if moved {
            self.last_motion = Some(now);
        }
        let cursor_left = left(self.last_motion, HIDE_DELAY, now);
        let bars_left = left(self.bars_until, HIDE_DELAY, now);
        if let Some(wait) = cursor_left.into_iter().chain(bars_left).min() {
            ctx.request_repaint_after(wait);
        }
        // Over the bars or a tool window, or with a menu open, they stay.
        let over_area = hover
            .and_then(|pos| ctx.layer_id_at(pos))
            .is_some_and(|layer| layer.order != egui::Order::Background);
        let at_edge = hover
            .is_some_and(|pos| pos.y <= display.top() + EDGE || pos.y >= display.bottom() - EDGE);
        if cursor_left.is_none() && !over_area && !menu_open {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        }
        if bars_left.is_some() || at_edge || over_area || menu_open {
            Chrome::Overlay
        } else {
            Chrome::Hidden
        }
    }

    /// Leaves fullscreen before the window closes, so eframe saves the
    /// windowed size and position rather than the display's.
    pub(crate) fn leave_before_close(&mut self, ctx: &egui::Context) {
        let (close, reported) = ctx.input(|input| {
            (
                input.viewport().close_requested(),
                input.viewport().fullscreen,
            )
        });
        if close && self.on {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.set(ctx, false);
            self.close_pending = true;
        } else if self.close_pending && reported != Some(true) {
            self.close_pending = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// Takes this frame's fullscreen key presses out of the input, so Alt+Enter
/// does not also press the console's Menu button (Enter by default).
/// Esc is taken only while fullscreen and no menu is open.
pub(crate) fn take_key(
    ctx: &egui::Context,
    fullscreen: bool,
    menu_open: bool,
) -> Option<FullscreenKey> {
    ctx.input_mut(|input| {
        let mut found = None;
        input.events.retain(|event| {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            let alt_only =
                modifiers.alt && !modifiers.ctrl && !modifiers.shift && !modifiers.mac_cmd;
            let action = match key {
                key if *key == Hotkey::Fullscreen.key() && modifiers.is_none() => Some(FullscreenKey::Toggle),
                egui::Key::Enter if alt_only => Some(FullscreenKey::Toggle),
                key if *key == Hotkey::LeaveFullscreen.key() && fullscreen && !menu_open && modifiers.is_none() => {
                    Some(FullscreenKey::Leave)
                }
                _ => None,
            };
            match action {
                Some(action) => {
                    // Held keys repeat: act on the first press only.
                    if let egui::Event::Key { repeat: false, .. } = event {
                        found.get_or_insert(action);
                    }
                    false
                }
                None => true,
            }
        });
        found
    })
}

/// A bar drawn over the top or bottom edge of the display, full width, in
/// `frame`. Its layer is above the screen but below menus, so the stylus
/// still reaches the screen around it.
pub(crate) fn overlay_bar(
    ctx: &egui::Context,
    id: &str,
    top: bool,
    frame: egui::Frame,
    add: impl FnOnce(&mut egui::Ui),
) {
    let width = ctx.screen_rect().width() - frame.total_margin().sum().x;
    let anchor = if top {
        egui::Align2::LEFT_TOP
    } else {
        egui::Align2::LEFT_BOTTOM
    };
    egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Middle)
        .anchor(anchor, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(width);
                add(ui);
            });
        });
}

#[cfg(test)]
impl Fullscreen {
    /// As if the mouse had been still for longer than [`HIDE_DELAY`] and
    /// fullscreen had been entered longer ago than that.
    pub(crate) fn forget_motion(&mut self) {
        self.last_motion = None;
        self.bars_until = None;
    }
}
