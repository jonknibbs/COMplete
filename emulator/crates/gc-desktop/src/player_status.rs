//! What a player sees of the emulator's state: the cartridge title and the
//! short-lived icons in the status bar (paused, fast, slow, rewinding,
//! overclocked), the paused and switched-off overlays on the screen, and pausing while the
//! window is in the background (Emulation > Pause in background).

use super::*;
use crate::hotkeys::Hotkey;
use egui_phosphor::regular as icon;

/// How long, in seconds, no window of the app may have focus before Pause in
/// background pauses.
pub(crate) const FOCUS_GRACE: f64 = 0.25;

/// Titles longer than this are cut short in the status bar.
const MAX_TITLE_CHARS: usize = 40;

/// Why emulation is paused, for the overlay.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PauseReason {
    /// Paused by the player (F5 or Emulation > Pause).
    Player,
    /// Paused because the window lost focus; resumes when it is back.
    Background,
}

impl crate::app_state::Session {
    /// The inserted cartridge's name: its file name without the extension,
    /// or the title in its header. Slot 1 first.
    pub(crate) fn cart_title(&self) -> Option<String> {
        let system = self.system.as_ref()?;
        let (slot, cart) = system
            .bus()
            .carts()
            .iter()
            .enumerate()
            .find_map(|(slot, cart)| cart.as_ref().map(|cart| (slot, cart)))?;
        let name = self.carts.files[slot]
            .as_ref()
            .and_then(|(_, path)| path.file_stem())
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| cart.title().trim().to_owned());
        Some(if name.chars().count() > MAX_TITLE_CHARS {
            let short: String = name.chars().take(MAX_TITLE_CHARS - 1).collect();
            format!("{short}…")
        } else {
            name
        })
    }

    /// Why emulation is paused, or `None` while it runs (or there is nothing
    /// to run, or a prompt or rewind has the screen).
    pub(crate) fn pause_reason(&self) -> Option<PauseReason> {
        (self.system.is_some()
            && !self.running
            && self.carts.prompt.is_none()
            && self.states.rewind_hold.is_none())
        .then_some(if self.auto_paused {
            PauseReason::Background
        } else {
            PauseReason::Player
        })
    }
}

impl DesktopApp {
    /// The cartridge title and the state icons, left of the status message,
    /// with the names of the controllers `pads` connected.
    pub(crate) fn status_badges(&self, ui: &mut egui::Ui, pads: &[String]) {
        let tokens = crate::theme::tokens(ui);
        if let Some(title) = self.session.cart_title() {
            ui.label(egui::RichText::new(format!("{}  {title}", icon::GAME_CONTROLLER)).strong())
                .on_hover_text("The cartridge inserted");
            ui.separator();
        }
        let badge = |ui: &mut egui::Ui, text: String, colour: egui::Color32, hint: &str| {
            ui.label(egui::RichText::new(text).color(colour).strong())
                .on_hover_text(hint);
        };
        for slot in 0..2 {
            if let Some(patch) = self.session.carts.sibling.applied(slot) {
                badge(
                    ui,
                    format!("{} {}", icon::BANDAIDS, patch.name),
                    tokens.warn,
                    &format!(
                        "Slot {} runs with the patch file {} applied in memory \
                         (Preferences > General > Patch files)",
                        slot + 1,
                        patch.path.display()
                    ),
                );
            }
        }
        match self.session.pause_reason() {
            Some(PauseReason::Player) => badge(
                ui,
                format!("{} Paused", icon::PAUSE),
                tokens.warn,
                &format!(
                    "Emulation is paused; {} resumes it",
                    Hotkey::RunPause.keys()
                ),
            ),
            Some(PauseReason::Background) => badge(
                ui,
                format!("{} Paused", icon::PAUSE),
                tokens.warn,
                "Paused while the window is in the background; it resumes when you come back",
            ),
            None => {}
        }
        if self.session.states.rewind_hold.is_some() {
            badge(
                ui,
                format!("{} Rewinding", icon::REWIND),
                tokens.accent,
                &format!("Rewinding while {} is held", Hotkey::Rewind.key().name()),
            );
        }
        if self.session.running && self.session.fast_launching() {
            badge(
                ui,
                format!("{} Fast", icon::FAST_FORWARD),
                tokens.accent,
                "Running unthrottled and silent to boot into the game",
            );
        }
        let speed = self.settings.game_speed;
        match self.session.speed.mode(self.link_play.remote()) {
            crate::speed::Mode::Fast => badge(
                ui,
                format!("{} Fast {}", icon::FAST_FORWARD, speed.fast.label()),
                tokens.accent,
                "Fast-forwarding, without sound (Emulation > Fast-forward)",
            ),
            crate::speed::Mode::Slow => badge(
                ui,
                format!("{} Slow {}", icon::HOURGLASS, speed.slow.label()),
                tokens.accent,
                &format!(
                    "Slow motion; {} switches it off",
                    Hotkey::SlowMotion.keys()
                ),
            ),
            crate::speed::Mode::Normal => {}
        }
        let overclock = self.session.effective_overclock(self.settings.overclock);
        if overclock != OVERCLOCK_STOCK {
            badge(
                ui,
                format!("{} {}", icon::GAUGE, overclock_label(overclock)),
                tokens.accent,
                "The CPU runs faster than stock (Emulation > Speed)",
            );
        }
        if let Some(first) = pads.first() {
            let text = match pads.len() {
                1 => format!("{} {first}", icon::JOYSTICK),
                count => format!("{} {count} controllers", icon::JOYSTICK),
            };
            let names: Vec<&str> = pads.iter().map(String::as_str).collect();
            ui.label(text)
                .on_hover_text(format!("Controllers connected: {}", names.join(", ")));
        }
    }

    /// The paused overlay: the picture dimmed, with a label saying how to
    /// resume. In Developer mode only the label shows, so the frame stays
    /// readable for debugging. Drawn on the window only, never into the
    /// emulated frame, save states or captures.
    pub(crate) fn paint_paused_overlay(&self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(reason) = self.session.pause_reason() else {
            return;
        };
        if !self.settings.developer_mode {
            ui.painter_at(rect)
                .rect_filled(rect, 0.0, egui::Color32::from_black_alpha(110));
        }
        let hint = match reason {
            PauseReason::Player => format!("{} to resume", Hotkey::RunPause.keys()),
            PauseReason::Background => "Resumes when the window is active".to_owned(),
        };
        self.paint_screen_card(ui, rect, format!("{}  Paused", icon::PAUSE), hint);
    }

    /// Over the black screen of a console that is switched off: the key that
    /// switches it on, which is the only thing that does.
    pub(crate) fn paint_off_overlay(&self, ui: &egui::Ui, rect: egui::Rect) {
        let off = self.session.running
            && self.session.carts.prompt.is_none()
            && self.session.states.rewind_hold.is_none()
            && self.session.system.as_ref().is_some_and(System::switched_off);
        if off {
            let key = self.input.controls.bindings.key(Control::Power).name();
            self.paint_screen_card(
                ui,
                rect,
                format!("{}  The console is off", icon::POWER),
                format!("Press {key} to switch it on"),
            );
        }
    }

    /// A card with `title` and `hint` in the middle of the screen, or out of
    /// the way in Developer mode.
    fn paint_screen_card(&self, ui: &egui::Ui, rect: egui::Rect, title: String, hint: String) {
        let painter = ui.painter_at(rect);
        let tokens = crate::theme::tokens(ui);
        let title = painter.layout_no_wrap(
            title,
            egui::FontId {
                size: 22.0,
                ..egui::TextStyle::Heading.resolve(ui.style())
            },
            tokens.text,
        );
        let hint = painter.layout_no_wrap(hint, egui::FontId::proportional(13.0), tokens.text_weak);
        let gap = 4.0;
        let padding = egui::vec2(16.0, 10.0);
        let size = egui::vec2(
            title.size().x.max(hint.size().x),
            title.size().y + gap + hint.size().y,
        ) + padding * 2.0;
        let centre = if self.settings.developer_mode {
            // Out of the way: the top-left corner.
            rect.min + size / 2.0 + egui::vec2(8.0, 8.0)
        } else {
            rect.center()
        };
        let card = egui::Rect::from_center_size(centre, size);
        painter.rect_filled(
            card,
            crate::theme::radius::MENU,
            tokens.panel.gamma_multiply(0.92),
        );
        let mut y = card.top() + padding.y;
        painter.galley(
            egui::pos2(card.center().x - title.size().x / 2.0, y),
            title.clone(),
            tokens.text,
        );
        y += title.size().y + gap;
        painter.galley(
            egui::pos2(card.center().x - hint.size().x / 2.0, y),
            hint,
            tokens.text_weak,
        );
    }

    /// With Emulation > Pause in background on, pauses once none of the
    /// app's windows has had focus for [`FOCUS_GRACE`] (focus passes through
    /// no window while moving between the main window and a tool window)
    /// and resumes when one has it again, if it did the pausing. Returns
    /// whether to toggle running this frame. A player's own pause or resume,
    /// or anything else that starts emulation, takes over from it.
    pub(crate) fn background_pause(&mut self, ctx: &egui::Context, player_toggled: bool) -> bool {
        let (focused, now) = ctx.input(|input| {
            let any_window = input
                .raw
                .viewports
                .values()
                .any(|viewport| viewport.focused == Some(true));
            (input.focused || any_window, input.time)
        });
        if focused {
            self.session.unfocused_since = None;
        } else {
            self.session.unfocused_since.get_or_insert(now);
        }
        if player_toggled || (self.session.auto_paused && self.session.running) {
            self.session.auto_paused = false;
            return false;
        }
        if self.session.system.is_none() {
            return false;
        }
        if focused {
            let resume = self.session.auto_paused;
            self.session.auto_paused = false;
            resume
        } else if self.settings.pause_in_background
            && self.session.running
            && !self.session.auto_paused
        {
            let since = self.session.unfocused_since.unwrap_or(now);
            if now - since >= FOCUS_GRACE {
                self.session.auto_paused = true;
                true
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(FOCUS_GRACE - (now - since)));
                false
            }
        } else {
            false
        }
    }
}
