//! Tools > Link play > Play both here: a second console on this computer,
//! joined to the first by an in-process Compete.com cable
//! (`gc_host::link::cable`) and drawn on the right of the main screen
//! (`docs/local-link-play.md`).
//!
//! Console B starts as a twin of A (same cartridges, patches, colour pack
//! and state), so both are at the same menu. Clicking a screen gives it the
//! keyboard; the first controller plays A and the second plays B. B is
//! silent, and its battery RAM is not saved.

use std::convert::Infallible;

use eframe::egui;
use gc_core::System;
use gc_core::system::StopReason;
use gc_host::link::cable::Cable;
use gc_host::link::pair::{PHASE_B, PairClock, PairStop};

use crate::presentation::{Look, Presenter};
use crate::ui::{ScreenStyle, whole_device_scale};

/// CPU cycles between cable exchanges (about 0.09 ms, a fifth of a byte at
/// the fastest BIOS rate), as `gc-cli link` and network lockstep use.
const SLICE: u64 = 512;

/// The space between the two screens, in points.
const GAP: f32 = 8.0;

/// Which console the keyboard plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    A,
    B,
}

pub(crate) struct LocalLink {
    /// Console B.
    system: System,
    clock: PairClock,
    cable: Cable,
    /// A's cycle count after the last linked frame. Any other count at the
    /// next frame means A was reset or loaded a state: the cable is then
    /// plugged in afresh, as if pulled out and back.
    a_cycles: u64,
    selected: Side,
    /// The buttons B holds, set at each UI update.
    buttons: u16,
    stylus: Option<(u32, u32)>,
    /// The current press began off B's screen or while a menu was open.
    press_blocked: bool,
    presenter: Presenter,
    screen: Option<egui::TextureHandle>,
    /// Where B's screen was drawn last.
    rect: Option<egui::Rect>,
}

impl LocalLink {
    /// Console B as a twin of `a`, run [`PHASE_B`] cycles ahead so the two
    /// never share a frame phase, then plugged into it.
    pub(crate) fn start(a: &mut System) -> Result<Self, String> {
        let mut system = a
            .twin()
            .map_err(|e| format!("The second console could not start: {e}"))?;
        let reason = system.run_until(system.cycles() + PHASE_B);
        if reason != StopReason::Done {
            return Err(format!("The second console stopped as it started: {reason:?}"));
        }
        gc_host::colour_pack::install(&mut system, gc_host::colour_pack::installed(a).cloned());
        let mut link = LocalLink {
            clock: PairClock::plug_in([a, &system], SLICE),
            system,
            cable: Cable::new(0),
            a_cycles: 0,
            selected: Side::A,
            buttons: 0,
            stylus: None,
            press_blocked: false,
            presenter: Presenter::default(),
            screen: None,
            rect: None,
        };
        link.plug_in(a);
        Ok(link)
    }

    /// Plugs the cable into A and B as they are now: the first exchange.
    fn plug_in(&mut self, a: &mut System) {
        self.clock = PairClock::plug_in([a, &self.system], SLICE);
        self.cable = Cable::new(0);
        self.cable.exchange(0, [a.link_mut(), self.system.link_mut()]);
        self.a_cycles = a.cycles();
    }

    /// Runs one frame of both consoles, exchanging on the cable inside it.
    pub(crate) fn run_frame(&mut self, a: &mut System) -> StopReason {
        if a.cycles() != self.a_cycles {
            self.plug_in(a);
        }
        let input = self.system.input_mut();
        input.buttons = self.buttons;
        match self.stylus {
            Some((x, y)) => input.set_stylus_pixel(x, y),
            None => input.stylus = None,
        }
        let cable = &mut self.cable;
        let result = self.clock.run_frame([a, &mut self.system], |now, uarts| {
            cable.exchange(now, uarts);
            Ok::<(), Infallible>(())
        });
        // B is silent: one output plays A.
        self.system.audio_mut().clear_samples();
        self.a_cycles = a.cycles();
        match result {
            Ok(()) => StopReason::Done,
            Err(PairStop::Console { reason, .. }) => reason,
            Err(PairStop::Exchange(never)) => match never {},
        }
    }

    /// Splits the held buttons between the consoles: the keyboard goes to
    /// the selected one, the first controller to A and the second to B.
    /// Returns A's; B's are kept for its next frame.
    pub(crate) fn route_buttons(&mut self, keyboard: u16, pads: [u16; 2]) -> u16 {
        let (a, b) = match self.selected {
            Side::A => (keyboard, 0),
            Side::B => (0, keyboard),
        };
        self.buttons = b | pads[1];
        a | pads[0]
    }

    /// Touches B's screen where the mouse presses it, by the same rule as
    /// A's screen (`stylus::press_blocked`). `allowed` is false while a
    /// window over the screens has the pointer.
    pub(crate) fn update_stylus(&mut self, ctx: &egui::Context, allowed: bool) {
        self.stylus = None;
        let Some(rect) = self.rect.filter(|_| allowed) else {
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
            self.press_blocked = crate::stylus::press_blocked(ctx, rect, origin);
        }
        if down && !self.press_blocked {
            self.stylus = pos
                .filter(|&pos| crate::stylus::screen_on_top(ctx, rect, pos))
                .map(|pos| crate::stylus::screen_pixel(rect, pos));
        }
    }

    /// Whether `a` (A's machine) still has the BIOS and cartridges B was
    /// copied with.
    pub(crate) fn same_machine(&self, a: &System) -> bool {
        a.machine_id() == self.system.machine_id()
    }

    /// Draws B's screen in `area`, takes a click on either screen as a
    /// choice of keyboard player, and outlines the chosen screen. `a` is
    /// where A's screen was drawn.
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        area: egui::Rect,
        a: egui::Rect,
        style: &ScreenStyle,
        look: Look,
        bios_colour: bool,
    ) {
        let (rect, framed) = style.place(area);
        let scale = whole_device_scale(rect, style.pixels_per_point);
        let now = ui.ctx().input(|input| input.time);
        let rgba = self.system.framebuffer_rgba_with_bios_colour(bios_colour);
        if let Some((image, options)) = self.presenter.update(&rgba, look, scale, now) {
            match &mut self.screen {
                Some(texture) => texture.set(image, options),
                None => {
                    self.screen = Some(ui.ctx().load_texture("gamecom-screen-b", image, options));
                }
            }
        }
        if self.presenter.settling() {
            ui.ctx().request_repaint();
        }
        let Some(texture) = self.screen.as_ref().map(egui::TextureHandle::id) else {
            return;
        };
        let b = style.paint(ui, rect, framed, texture);
        self.rect = Some(b);
        let ctx = ui.ctx();
        let origin = ctx.input(|input| {
            input
                .pointer
                .primary_pressed()
                .then(|| input.pointer.press_origin())
                .flatten()
        });
        if let Some(pos) = origin.filter(|_| !crate::stylus::menu_open(ctx)) {
            if crate::stylus::screen_on_top(ctx, a, pos) {
                self.selected = Side::A;
            } else if crate::stylus::screen_on_top(ctx, b, pos) {
                self.selected = Side::B;
            }
        }
        let chosen = match self.selected {
            Side::A => a,
            Side::B => b,
        };
        let colour = ui.visuals().selection.stroke.color;
        ui.painter().rect_stroke(
            chosen.expand(3.0),
            2.0,
            egui::Stroke::new(2.0_f32, colour),
            egui::StrokeKind::Outside,
        );
    }

    /// Which console the keyboard plays.
    pub(crate) fn selected(&self) -> Side {
        self.selected
    }
}

/// The two halves of `area` for side-by-side screens, with a gap between.
pub(crate) fn split(area: egui::Rect) -> (egui::Rect, egui::Rect) {
    let half = (area.width() - GAP).max(0.0) / 2.0;
    let left = egui::Rect::from_min_size(area.min, egui::vec2(half, area.height()));
    let right = egui::Rect::from_min_size(
        egui::pos2(area.max.x - half, area.min.y),
        egui::vec2(half, area.height()),
    );
    (left, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zero_bios_system() -> System {
        System::new(
            gc_core::Bios::from_bytes(
                &[0; gc_core::bios::INTERNAL_SIZE],
                &[0; gc_core::bios::KERNEL_SIZE],
            )
            .unwrap(),
        )
    }

    #[test]
    fn both_consoles_run_a_frame_and_bytes_cross_the_cable() {
        let mut a = zero_bios_system();
        let mut link = LocalLink::start(&mut a).unwrap();
        a.link_mut().test_send(0x42);
        for frame in 1..=3 {
            assert_eq!(link.run_frame(&mut a), StopReason::Done);
            assert_eq!(a.frame(), frame);
            assert_eq!(link.system.frame(), frame);
        }
        assert_eq!(link.cable.bytes_sent(0), 1);
    }

    #[test]
    fn b_starts_out_of_phase_with_a() {
        let mut a = zero_bios_system();
        a.run_frame();
        let link = LocalLink::start(&mut a).unwrap();
        assert!(link.system.cycles() >= a.cycles() + PHASE_B);
        assert_eq!(link.clock.elapsed(1, &link.system), 0);
    }

    #[test]
    fn a_reset_plugs_the_cable_in_afresh() {
        let mut a = zero_bios_system();
        for _ in 0..5 {
            a.run_frame();
        }
        let mut link = LocalLink::start(&mut a).unwrap();
        link.run_frame(&mut a);
        a.power_on();
        // Without the new plug-in, A's frame would end before the old base.
        assert_eq!(link.run_frame(&mut a), StopReason::Done);
        assert_eq!(a.frame(), 1);
        assert_eq!(link.a_cycles, a.cycles());
        assert_eq!(link.clock.elapsed(0, &a), a.cycles());
    }

    #[test]
    fn a_new_cartridge_in_a_is_not_the_same_machine() {
        let mut a = zero_bios_system();
        let link = LocalLink::start(&mut a).unwrap();
        assert!(link.same_machine(&a));
        a.insert_cart(0, gc_core::Cart::from_bytes(&vec![0xA6; 0x8000]).unwrap());
        assert!(!link.same_machine(&a));
    }

    #[test]
    fn the_keyboard_plays_the_selected_console_and_pads_their_own() {
        let mut a = zero_bios_system();
        let mut link = LocalLink::start(&mut a).unwrap();
        assert_eq!(link.route_buttons(1, [2, 4]), 1 | 2);
        assert_eq!(link.buttons, 4);
        link.selected = Side::B;
        assert_eq!(link.route_buttons(1, [2, 4]), 2);
        assert_eq!(link.buttons, 1 | 4);
    }

    #[test]
    fn split_halves_sit_side_by_side() {
        let area = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(408.0, 100.0));
        let (left, right) = split(area);
        assert_eq!(left.width(), 200.0);
        assert_eq!(right.width(), 200.0);
        assert_eq!(left.min, area.min);
        assert_eq!(right.max, area.max);
    }
}
