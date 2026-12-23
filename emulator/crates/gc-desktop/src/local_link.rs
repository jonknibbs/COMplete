//! Tools > Link play > Play here: up to three more consoles on this
//! computer, joined to the first by in-process Compete.com cables
//! (`gc_host::link::cable`), and drawn beside it (`docs/local-link-play.md`).
//! Two consoles are the original cable; three or four are a ring, for
//! homebrew made for it (`docs/link-play-research.md` section 7).
//!
//! Each other console starts as a twin of the first (same cartridges,
//! patches, colour pack and state), so all are at the same menu. Clicking a
//! screen gives it the keyboard; controller n plays console n. Only the first
//! console is heard, and only its battery RAM is saved.

use std::convert::Infallible;

use eframe::egui;
use gc_core::System;
use gc_core::system::StopReason;
use gc_host::link::cable::Cable;
use gc_host::link::clock::{LinkClock, LinkStop, PHASE};

use crate::presentation::{Look, Presenter};
use crate::ui::{ScreenStyle, whole_device_scale};

/// The most consoles linked on one computer: one controller each.
pub(crate) const MAX_CONSOLES: usize = 4;

/// CPU cycles between cable exchanges (about 0.09 ms, a fifth of a byte at
/// the fastest BIOS rate), as `gc-cli link` and network lockstep use.
const SLICE: u64 = 512;

/// The space between the screens, in points.
const GAP: f32 = 8.0;

/// A console after the first: its machine, what its player holds, and its
/// screen.
struct Guest {
    system: System,
    /// The buttons it holds, set at each UI update.
    buttons: u16,
    stylus: Option<(u32, u32)>,
    /// The current press began off its screen or while a menu was open.
    press_blocked: bool,
    presenter: Presenter,
    screen: Option<egui::TextureHandle>,
    /// Where its screen was drawn last.
    rect: Option<egui::Rect>,
}

impl Guest {
    /// Its input for the next frame.
    fn apply_input(&mut self) {
        let input = self.system.input_mut();
        input.buttons = self.buttons;
        match self.stylus {
            Some((x, y)) => input.set_stylus_pixel(x, y),
            None => input.stylus = None,
        }
    }

    /// Touches its screen where the mouse presses it, by the same rule as
    /// the first console's (`stylus::press_blocked`).
    fn update_stylus(&mut self, ctx: &egui::Context, allowed: bool) {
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

    /// Draws its screen in `area` (texture `name`); returns where.
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        area: egui::Rect,
        name: &str,
        style: &ScreenStyle,
        look: Look,
        bios_colour: bool,
    ) -> Option<egui::Rect> {
        let (rect, framed) = style.place(area);
        let scale = whole_device_scale(rect, style.pixels_per_point);
        let now = ui.ctx().input(|input| input.time);
        let rgba = self.system.framebuffer_rgba_with_bios_colour(bios_colour);
        if let Some((image, options)) = self.presenter.update(&rgba, look, scale, now) {
            match &mut self.screen {
                Some(texture) => texture.set(image, options),
                None => self.screen = Some(ui.ctx().load_texture(name, image, options)),
            }
        }
        if self.presenter.settling() {
            ui.ctx().request_repaint();
        }
        let texture = self.screen.as_ref().map(egui::TextureHandle::id)?;
        self.rect = Some(style.paint(ui, rect, framed, texture));
        self.rect
    }
}

pub(crate) struct LocalLink {
    /// Consoles 2 to 4.
    guests: Vec<Guest>,
    clock: LinkClock,
    cable: Cable,
    /// The first console's cycle count after the last linked frame. Any
    /// other count at the next frame means it was reset or loaded a state:
    /// the cable is then plugged in afresh, as if pulled out and back.
    a_cycles: u64,
    /// Which console the keyboard plays: 0 is the first.
    selected: usize,
}

impl LocalLink {
    /// `consoles` - 1 twins of `a` (2 to [`MAX_CONSOLES`] consoles in all),
    /// each run [`PHASE`] cycles ahead of the one before, so no two share a
    /// frame phase, then plugged into it.
    pub(crate) fn start(a: &mut System, consoles: usize) -> Result<Self, String> {
        let consoles = consoles.clamp(2, MAX_CONSOLES);
        let mut guests = Vec::with_capacity(consoles - 1);
        for n in 1..consoles {
            let mut system = a
                .twin()
                .map_err(|e| format!("Console {} could not start: {e}", n + 1))?;
            let reason = system.run_until(system.cycles() + n as u64 * PHASE);
            if reason != StopReason::Done {
                return Err(format!("Console {} stopped as it started: {reason:?}", n + 1));
            }
            gc_host::colour_pack::install(&mut system, gc_host::colour_pack::installed(a).cloned());
            guests.push(Guest {
                system,
                buttons: 0,
                stylus: None,
                press_blocked: false,
                presenter: Presenter::default(),
                screen: None,
                rect: None,
            });
        }
        let mut link = LocalLink {
            clock: LinkClock::plug_in(&[&*a], SLICE),
            guests,
            cable: Cable::new(0),
            a_cycles: 0,
            selected: 0,
        };
        link.plug_in(a);
        Ok(link)
    }

    /// How many consoles are linked, the first included.
    pub(crate) fn consoles(&self) -> usize {
        1 + self.guests.len()
    }

    /// Plugs the cable into every console as it is now: the first exchange.
    fn plug_in(&mut self, a: &mut System) {
        let systems: Vec<&System> = std::iter::once(&*a)
            .chain(self.guests.iter().map(|g| &g.system))
            .collect();
        self.clock = LinkClock::plug_in(&systems, SLICE);
        self.cable = Cable::new(0);
        let mut uarts: Vec<_> = std::iter::once(a.link_mut())
            .chain(self.guests.iter_mut().map(|g| g.system.link_mut()))
            .collect();
        self.cable.exchange(0, &mut uarts);
        self.a_cycles = a.cycles();
    }

    /// Runs one frame of every console, exchanging on the cable inside it.
    pub(crate) fn run_frame(&mut self, a: &mut System) -> StopReason {
        if a.cycles() != self.a_cycles {
            self.plug_in(a);
        }
        for guest in &mut self.guests {
            guest.apply_input();
        }
        let cable = &mut self.cable;
        let mut systems: Vec<&mut System> = std::iter::once(&mut *a)
            .chain(self.guests.iter_mut().map(|g| &mut g.system))
            .collect();
        let result = self.clock.run_frame(&mut systems, |now, uarts| {
            cable.exchange(now, uarts);
            Ok::<(), Infallible>(())
        });
        // One output plays the first console.
        for guest in &mut self.guests {
            guest.system.audio_mut().clear_samples();
        }
        self.a_cycles = a.cycles();
        match result {
            Ok(()) => StopReason::Done,
            Err(LinkStop::Console { reason, .. }) => reason,
            Err(LinkStop::Exchange(never)) => match never {},
        }
    }

    /// Splits the held buttons between the consoles: the keyboard goes to
    /// the selected one, and controller n to console n, the last console
    /// taking any controllers past it. Returns the first console's; the
    /// others' are kept for their next frame.
    pub(crate) fn route_buttons(&mut self, keyboard: u16, pads: [u16; MAX_CONSOLES]) -> u16 {
        let last = self.consoles() - 1;
        let mut held = pads;
        held[last] = pads[last..].iter().fold(0, |all, &pad| all | pad);
        held[self.selected] |= keyboard;
        for (guest, &buttons) in self.guests.iter_mut().zip(&held[1..]) {
            guest.buttons = buttons;
        }
        held[0]
    }

    /// Touches the other consoles' screens where the mouse presses them.
    /// `allowed` is false while a window over the screens has the pointer.
    pub(crate) fn update_stylus(&mut self, ctx: &egui::Context, allowed: bool) {
        for guest in &mut self.guests {
            guest.update_stylus(ctx, allowed);
        }
    }

    /// Whether `a` (the first console) still has the BIOS and cartridges
    /// the others were copied with.
    pub(crate) fn same_machine(&self, a: &System) -> bool {
        self.guests
            .iter()
            .all(|g| a.machine_id() == g.system.machine_id())
    }

    /// Draws the other consoles' screens in `areas` (from [`layout`], after
    /// the first's), takes a click on any screen as a choice of keyboard
    /// player, and outlines the chosen screen. `a` is where the first
    /// console's screen was drawn.
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        areas: &[egui::Rect],
        a: egui::Rect,
        style: &ScreenStyle,
        look: Look,
        bios_colour: bool,
    ) {
        let mut screens = vec![Some(a)];
        for (n, (guest, &area)) in self.guests.iter_mut().zip(areas).enumerate() {
            let name = format!("gamecom-screen-{}", n + 2);
            screens.push(guest.show(ui, area, &name, style, look, bios_colour));
        }
        let ctx = ui.ctx();
        let origin = ctx.input(|input| {
            input
                .pointer
                .primary_pressed()
                .then(|| input.pointer.press_origin())
                .flatten()
        });
        if let Some(pos) = origin.filter(|_| !crate::stylus::menu_open(ctx)) {
            let clicked = screens
                .iter()
                .position(|s| s.is_some_and(|rect| crate::stylus::screen_on_top(ctx, rect, pos)));
            if let Some(n) = clicked {
                self.selected = n;
            }
        }
        let Some(chosen) = screens.get(self.selected).copied().flatten() else {
            return;
        };
        let colour = ui.visuals().selection.stroke.color;
        ui.painter().rect_stroke(
            chosen.expand(3.0),
            2.0,
            egui::Stroke::new(2.0_f32, colour),
            egui::StrokeKind::Outside,
        );
    }

    /// Which console the keyboard plays: 0 is the first.
    pub(crate) fn selected(&self) -> usize {
        self.selected
    }
}

/// Where each of `consoles` screens goes in `area`, the first console's
/// first: two side by side, three or four in two rows of two (left to
/// right, then top to bottom), with a gap between.
pub(crate) fn layout(area: egui::Rect, consoles: usize) -> Vec<egui::Rect> {
    let columns = 2;
    let rows = if consoles > 2 { 2 } else { 1 };
    let width = (area.width() - GAP).max(0.0) / 2.0;
    let height = (area.height() - GAP * (rows - 1) as f32).max(0.0) / rows as f32;
    (0..consoles.min(columns * rows))
        .map(|n| {
            let (column, row) = (n % columns, n / columns);
            let min = egui::pos2(
                area.min.x + column as f32 * (width + GAP),
                area.min.y + row as f32 * (height + GAP),
            );
            egui::Rect::from_min_size(min, egui::vec2(width, height))
        })
        .collect()
}

/// The name of console `n` (0 is the first) for its player: its place on
/// the screen.
pub(crate) fn place_name(n: usize, consoles: usize) -> &'static str {
    match (consoles, n) {
        (2, 0) => "left",
        (2, _) => "right",
        (_, 0) => "top left",
        (_, 1) => "top right",
        (_, 2) => "bottom left",
        _ => "bottom right",
    }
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
    fn every_console_runs_a_frame_and_bytes_cross_the_cable() {
        for consoles in 2..=MAX_CONSOLES {
            let mut a = zero_bios_system();
            let mut link = LocalLink::start(&mut a, consoles).unwrap();
            assert_eq!(link.consoles(), consoles);
            a.link_mut().test_send(0x42);
            // The fourth starts 1.2 frames ahead, so count from each start.
            let starts: Vec<u64> = link.guests.iter().map(|g| g.system.frame()).collect();
            for frame in 1..=3 {
                assert_eq!(link.run_frame(&mut a), StopReason::Done);
                assert_eq!(a.frame(), frame);
                for (guest, start) in link.guests.iter().zip(&starts) {
                    assert_eq!(guest.system.frame(), start + frame);
                }
            }
            assert_eq!(link.cable.bytes_sent(0), 1);
        }
    }

    #[test]
    fn each_console_starts_a_phase_after_the_one_before() {
        let mut a = zero_bios_system();
        a.run_frame();
        let link = LocalLink::start(&mut a, 4).unwrap();
        for (n, guest) in link.guests.iter().enumerate() {
            assert!(guest.system.cycles() >= a.cycles() + (n as u64 + 1) * PHASE);
            assert_eq!(link.clock.elapsed(n + 1, &guest.system), 0);
        }
    }

    #[test]
    fn a_reset_plugs_the_cable_in_afresh() {
        let mut a = zero_bios_system();
        for _ in 0..5 {
            a.run_frame();
        }
        let mut link = LocalLink::start(&mut a, 3).unwrap();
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
        let link = LocalLink::start(&mut a, 2).unwrap();
        assert!(link.same_machine(&a));
        a.insert_cart(0, gc_core::Cart::from_bytes(&vec![0xA6; 0x8000]).unwrap());
        assert!(!link.same_machine(&a));
    }

    #[test]
    fn the_keyboard_plays_the_selected_console_and_pads_their_own() {
        let mut a = zero_bios_system();
        let mut link = LocalLink::start(&mut a, 4).unwrap();
        let pads = [2, 4, 8, 16];
        assert_eq!(link.route_buttons(1, pads), 1 | 2);
        let held: Vec<u16> = link.guests.iter().map(|g| g.buttons).collect();
        assert_eq!(held, [4, 8, 16]);
        link.selected = 2;
        assert_eq!(link.route_buttons(1, pads), 2);
        let held: Vec<u16> = link.guests.iter().map(|g| g.buttons).collect();
        assert_eq!(held, [4, 8 | 1, 16]);
    }

    #[test]
    fn the_last_console_takes_the_controllers_past_it() {
        let mut a = zero_bios_system();
        let mut link = LocalLink::start(&mut a, 2).unwrap();
        assert_eq!(link.route_buttons(0, [1, 2, 4, 8]), 1);
        assert_eq!(link.guests[0].buttons, 2 | 4 | 8);
        let mut link = LocalLink::start(&mut a, 3).unwrap();
        link.route_buttons(0, [1, 2, 4, 8]);
        let held: Vec<u16> = link.guests.iter().map(|g| g.buttons).collect();
        assert_eq!(held, [2, 4 | 8]);
    }

    #[test]
    fn the_console_count_is_kept_between_two_and_four() {
        let mut a = zero_bios_system();
        assert_eq!(LocalLink::start(&mut a, 1).unwrap().consoles(), 2);
        assert_eq!(LocalLink::start(&mut a, 9).unwrap().consoles(), 4);
    }

    #[test]
    fn two_screens_sit_side_by_side_and_four_in_a_grid() {
        let area = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(408.0, 108.0));
        let two = layout(area, 2);
        assert_eq!(two.len(), 2);
        assert_eq!((two[0].width(), two[1].width()), (200.0, 200.0));
        assert_eq!(two[0].min, area.min);
        assert_eq!(two[1].max, area.max);
        let four = layout(area, 4);
        assert_eq!(four.len(), 4);
        assert!(four.iter().all(|r| r.size() == egui::vec2(200.0, 50.0)));
        assert_eq!(four[0].min, area.min);
        assert_eq!(four[3].max, area.max);
        assert_eq!(four[1].min.y, four[0].min.y);
        assert_eq!(four[2].min.x, four[0].min.x);
        assert_eq!(layout(area, 3).len(), 3);
    }
}
