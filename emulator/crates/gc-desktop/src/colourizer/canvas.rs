//! The screen canvas: its texture, hover description, and the paint tools.

use super::*;

impl Colourizer {
    pub(super) fn screen(&mut self, ui: &mut egui::Ui, system: &mut System, bios_colour: bool) {
        // Rebuild the image only when the frame or what colours it changed.
        let key = (
            system.frame(),
            system.frame_owner(),
            self.revision,
            self.installed,
            self.show_coverage,
            bios_colour,
        );
        if self.texture.is_none() || self.screen_key != Some(key) {
            self.screen_key = Some(key);
            self.update_screen_texture(ui.ctx(), system, bios_colour);
        }
        let texture = self.texture.as_ref().expect("screen texture was just made");
        self.screen_view(ui, system, texture.id());
    }

    pub(super) fn update_screen_texture(
        &mut self,
        ctx: &egui::Context,
        system: &System,
        bios_colour: bool,
    ) {
        let mut rgba = system.framebuffer_rgba_with_bios_colour(bios_colour);
        let probe = gc_host::colour_pack::origin_probe(system);
        if self.show_coverage
            && let Some(tags) = system.screen_tags()
        {
            for (i, &tag) in tags.iter().enumerate() {
                let tint = match probe.origin(tag, system.bus().carts()) {
                    Origin::Unknown | Origin::OtherCart => Some([90u8, 90, 90]),
                    origin if !self.origin_coloured(origin) => Some([255, 0, 255]),
                    _ => None,
                };
                if let Some(tint) = tint {
                    for c in 0..3 {
                        rgba[i * 4 + c] =
                            ((u16::from(rgba[i * 4 + c]) + u16::from(tint[c])) / 2) as u8;
                    }
                }
            }
        }
        let image = ColorImage::from_rgba_unmultiplied([SCREEN_WIDTH, SCREEN_HEIGHT], &rgba);
        match &mut self.texture {
            Some(texture) => texture.set(image, TextureOptions::NEAREST),
            None => {
                self.texture =
                    Some(ctx.load_texture("colourizer-screen", image, TextureOptions::NEAREST));
            }
        }
    }

    pub(super) fn screen_view(
        &mut self,
        ui: &mut egui::Ui,
        system: &mut System,
        texture: egui::TextureId,
    ) {
        let probe = gc_host::colour_pack::origin_probe(system);
        let size = Vec2::new(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32) * self.zoom;
        let response = ui.add(egui::Image::new((texture, size)).sense(Sense::click_and_drag()));
        let to_pixel = |pos: egui::Pos2| -> Option<(usize, usize)> {
            let local = (pos - response.rect.min) / self.zoom;
            ((0.0..SCREEN_WIDTH as f32).contains(&local.x)
                && (0.0..SCREEN_HEIGHT as f32).contains(&local.y))
            .then_some((local.x as usize, local.y as usize))
        };
        self.hover = response
            .hover_pos()
            .and_then(to_pixel)
            .map(|(x, y)| self.describe(system, &probe, x, y));
        let hovered_frame = (self.brush == frames::SPRITE)
            .then(|| response.hover_pos().and_then(to_pixel))
            .flatten()
            .and_then(|(x, y)| self.frame_on_screen(system, x, y));
        if let Some(cel) = hovered_frame {
            let cels = self.frames.log.twins(&cel);
            if let Some(bounds) = self.screen_bounds(system, &cels) {
                ui.painter().rect_stroke(
                    frames::screen_rect(response.rect.min, self.zoom, bounds),
                    0.0,
                    egui::Stroke::new(1.5_f32, Color32::YELLOW),
                    egui::StrokeKind::Outside,
                );
            }
            if let Some(text) = &mut self.hover {
                text.push_str(&format!(
                    "; sprite frame {} ({} linked)",
                    frames::describe_cel(&cel),
                    self.frames.log.group(&cel).len()
                ));
            }
        } else if let Some(pos) = response.hover_pos() {
            let half = (self.brush / 2) as f32 * self.zoom;
            let rect = egui::Rect::from_min_size(
                response.rect.min + ((pos - response.rect.min) / self.zoom).floor() * self.zoom
                    - Vec2::splat(half),
                Vec2::splat(self.brush.max(1) as f32 * self.zoom),
            );
            ui.painter().rect_stroke(
                rect,
                0.0,
                egui::Stroke::new(1.0_f32, Color32::WHITE),
                egui::StrokeKind::Outside,
            );
        }
        if self.stroke_open && !ui.ctx().input(|i| i.pointer.any_down()) {
            self.stroke_open = false;
        }
        let target = response
            .interact_pointer_pos()
            .filter(|_| response.dragged() || response.clicked() || response.drag_started())
            .and_then(to_pixel);
        if let Some((x, y)) = target {
            self.apply_tool(system, x, y, response.clicked() || response.drag_started());
        }
        ui.label(self.hover.as_deref().unwrap_or(
            "Hover over the screen to see where a pixel was drawn from. Pause for a still frame.",
        ));
    }

    pub(super) fn origin_coloured(&self, origin: Origin) -> bool {
        let Some(pack) = &self.pack else {
            return false;
        };
        let ramp = match origin {
            Origin::Pixel {
                source,
                offset,
                pixel,
            } => pack.pixel_ramp(source, offset, pixel),
            Origin::Writer { source, offset } => pack.writer_ramp(source, offset),
            _ => None,
        };
        ramp.is_some_and(|r| pack.ramp(r).is_some())
    }

    pub(super) fn describe(
        &self,
        system: &System,
        probe: &ColourPack,
        x: usize,
        y: usize,
    ) -> String {
        let Some(tags) = system.screen_tags() else {
            return String::new();
        };
        let i = y * SCREEN_WIDTH + x;
        let pen = system.framebuffer()[i];
        let ramp_name = |ramp: Option<u8>| {
            ramp.and_then(|r| self.pack.as_ref()?.ramp(r).map(|p| (r, p)))
                .map_or("uncoloured".to_owned(), |(r, p)| {
                    format!("colour {} {}", ramp_char(r), p.name)
                })
        };
        let source_name = |source: PackSource| format!("{source:?}").to_lowercase();
        let what = match probe.origin(tags[i], system.bus().carts()) {
            Origin::Unknown => "unknown origin (drawn before colour tracking started?)".to_owned(),
            Origin::OtherCart => "drawn from another cartridge".to_owned(),
            Origin::Pixel {
                source,
                offset,
                pixel,
            } => format!(
                "{} artwork {offset:06X}.{pixel}: {}",
                source_name(source),
                ramp_name(
                    self.pack
                        .as_ref()
                        .and_then(|p| p.pixel_ramp(source, offset, pixel))
                )
            ),
            Origin::Writer { source, offset } => format!(
                "CPU-drawn by {} routine {offset:06X}: {}",
                source_name(source),
                ramp_name(
                    self.pack
                        .as_ref()
                        .and_then(|p| p.writer_ramp(source, offset))
                )
            ),
        };
        format!("({x}, {y}) shade {pen}: {what}")
    }

    pub(super) fn apply_tool(
        &mut self,
        system: &mut System,
        x: usize,
        y: usize,
        stroke_start: bool,
    ) {
        let Some(tags) = system.screen_tags().map(<[u32]>::to_vec) else {
            return;
        };
        let pens = system.framebuffer().to_vec();
        if self.brush == frames::SPRITE && self.tool != Tool::Fill {
            match self.frame_on_screen(system, x, y) {
                Some(cel) => self.apply_sprite(system, cel, stroke_start),
                None if stroke_start => {
                    self.message = Some(
                        "No sprite frame here yet: only artwork drawn while the Colourizer is \
                         open is known"
                            .to_owned(),
                    )
                }
                None => {}
            }
            if self.tool != Tool::Pick {
                return;
            }
        }
        if self.tool == Tool::Pick {
            let tag = tags[y * SCREEN_WIDTH + x];
            if let Some(ramp) = self
                .pack
                .as_ref()
                .and_then(|p| p.tag_ramp(tag, system.bus().carts()))
            {
                self.active_ramp = ramp;
            }
            // Remember where the artwork lives so the sheet view opens there.
            if let Origin::Pixel {
                source,
                offset,
                pixel,
            } = gc_host::colour_pack::origin_probe(system).origin(tag, system.bus().carts())
            {
                self.sheet.jump_to(source, offset, pixel);
            }
            return;
        }
        let allowed = |i: usize| self.pens[usize::from(pens[i].min(4))];
        let pixels: Vec<usize> = match self.tool {
            Tool::Fill => {
                if !stroke_start {
                    return;
                }
                flood(SCREEN_WIDTH, SCREEN_HEIGHT, y * SCREEN_WIDTH + x, allowed)
            }
            _ => {
                let half = self.brush as isize / 2;
                let mut list = Vec::new();
                for dy in -half..=half {
                    for dx in -half..=half {
                        let (px, py) = (x as isize + dx, y as isize + dy);
                        if (0..SCREEN_WIDTH as isize).contains(&px)
                            && (0..SCREEN_HEIGHT as isize).contains(&py)
                        {
                            let i = py as usize * SCREEN_WIDTH + px as usize;
                            if allowed(i) {
                                list.push(i);
                            }
                        }
                    }
                }
                list
            }
        };
        if pixels.is_empty() {
            return;
        }
        let ramp = (self.tool != Tool::Erase).then_some(self.active_ramp);
        let carts = system.bus().carts().clone();
        let include_writers = self.include_writers;
        self.edit(system, stroke_start, ramp, |pack| {
            let mut changed = false;
            for i in pixels {
                changed |= pack.paint_tag(tags[i], &carts, ramp, include_writers);
            }
            changed
        });
    }

    /// Runs `paint` on the pack (created on first use) with `ramp`, or
    /// erases with `None`, recording one undo step per stroke. `paint`
    /// returns whether it changed anything.
    pub(super) fn edit(
        &mut self,
        system: &mut System,
        stroke_start: bool,
        ramp: Option<u8>,
        paint: impl FnOnce(&mut ColourPack) -> bool,
    ) {
        // Only the first change of a stroke needs the state before it, and
        // copying a large pack on every drag step is slow.
        let new_step = !self.stroke_open || stroke_start;
        let existed = self.pack.is_some();
        let snapshot = if new_step { self.pack.clone() } else { None };
        let Some(pack) = self.pack_mut(system) else {
            return;
        };
        // Checked against the pack as it will be (a new one has only the
        // starter ramps), so a stale `active_ramp` cannot paint an undefined
        // ramp that would make the saved file unreadable.
        if ramp.is_some_and(|index| pack.ramp(index).is_none()) {
            if !existed {
                self.pack = None;
            }
            self.message = Some("Choose a colour first".to_owned());
            return;
        }
        let changed = paint(pack);
        if changed || !existed {
            if new_step {
                self.undo.push(snapshot);
                if self.undo.len() > MAX_UNDO {
                    self.undo.remove(0);
                }
                self.redo.clear();
                self.stroke_open = true;
            }
            self.changed(system);
        }
    }
}
