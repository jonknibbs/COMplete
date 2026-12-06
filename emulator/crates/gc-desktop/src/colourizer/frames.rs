//! The Colourizer's sprite-frame tools: the **Sprite** brush size paints a
//! whole sprite frame (the rectangle of artwork one blit drew, plus the
//! frames the game draws in the same place alongside it), and the Sprite
//! frames panel shows every frame linked to it as one animation
//! ([`gc_host::sprite_frames`]), which can be painted together, saved as a
//! group and coloured by shade.

use std::collections::{HashMap, HashSet};

use eframe::egui::{self, Color32, ColorImage, Sense, TextureHandle, TextureOptions, Vec2};
use gc_core::system::{PENS, lcd_palette};
use gc_core::{SCREEN_HEIGHT, SCREEN_WIDTH, System, regs};
use gc_host::colour_pack::{
    Cel, ColourPack, Group, Origin, PackSource, SHEET_ROW, ramp_char, source_value,
};
use gc_host::sprite_frames::FrameLog;

use super::sheet::{BANK, source_bytes};
use super::{Colourizer, Tool, View, colour, current_cart};

/// Brush size that paints whole sprite frames.
pub(super) const SPRITE: usize = 0;
/// Most frames the strip shows.
const MAX_SHOWN: usize = 64;

/// What a frame thumbnail depends on: pack revision, orientation and LCDC palette.
type ThumbKey = (u64, bool, [u8; 4]);

#[derive(Default)]
pub(super) struct Frames {
    pub log: FrameLog,
    /// The frame last clicked with the Sprite brush or Pick.
    pub selected: Option<Cel>,
    /// Frames picked in the strip for Paint selected.
    pub picked: HashSet<Cel>,
    /// Outline seen frames on the sprite sheet.
    pub outline: bool,
    /// Frame painted last in the current stroke, to skip repeats.
    last_painted: Option<Cel>,
    thumbs: HashMap<Cel, (ThumbKey, TextureHandle)>,
}

impl Frames {
    pub(super) fn forget(&mut self) {
        self.log.clear();
        self.selected = None;
        self.picked.clear();
        self.last_painted = None;
        self.thumbs.clear();
    }
}

/// The frames shown for the selection: a saved group, or the frames linked
/// automatically so far.
pub(super) struct Shown {
    pub saved: Option<usize>,
    pub cels: Vec<Cel>,
    /// Linked frames seen this session that the saved group lacks.
    pub new: Vec<Cel>,
}

/// Copies of the cartridge and kernel bytes, so the pack can be edited
/// while reading artwork values.
struct Bytes {
    cart: Vec<u8>,
    kernel: Vec<u8>,
}

impl Bytes {
    fn of(system: &System, cels: &[Cel]) -> Self {
        let copy = |source| {
            if cels.iter().any(|c| c.source == source) {
                source_bytes(system, source).to_vec()
            } else {
                Vec::new()
            }
        };
        Self {
            cart: copy(PackSource::Cart),
            kernel: copy(PackSource::Kernel),
        }
    }

    fn get(&self, source: PackSource) -> &[u8] {
        match source {
            PackSource::Kernel => &self.kernel,
            _ => &self.cart,
        }
    }
}

pub(super) fn describe_cel(cel: &Cel) -> String {
    format!(
        "{} {:06X}.{} {}x{}",
        format!("{:?}", cel.source).to_lowercase(),
        cel.start / 4,
        cel.start % 4,
        cel.width,
        cel.height
    )
}

impl Colourizer {
    /// Feeds the blits the game made since the last update to the frame log.
    pub(super) fn record_blits(&mut self, system: &mut System) {
        let blits = system.take_source_blits();
        let Some(cart) = current_cart(system) else {
            return;
        };
        let probe = ColourPack::for_cart(cart);
        for blit in &blits {
            self.frames.log.record(blit, &probe, system.bus().carts());
        }
    }

    /// The sprite frame holding a source pixel: one seen this session, else
    /// one in a saved group.
    pub(super) fn frame_at(&self, source: PackSource, offset: usize, pixel: u8) -> Option<Cel> {
        self.frames.log.cel_at(source, offset, pixel).or_else(|| {
            self.pack
                .as_ref()?
                .groups()
                .iter()
                .flat_map(|g| &g.cels)
                .filter(|c| c.contains(source, offset, pixel))
                .min_by_key(|c| c.area())
                .copied()
        })
    }

    /// The frame drawn at a screen pixel.
    pub(super) fn frame_on_screen(&self, system: &System, x: usize, y: usize) -> Option<Cel> {
        let tag = *system.screen_tags()?.get(y * SCREEN_WIDTH + x)?;
        match gc_host::colour_pack::origin_probe(system).origin(tag, system.bus().carts()) {
            Origin::Pixel {
                source,
                offset,
                pixel,
            } => self.frame_at(source, offset, pixel),
            _ => None,
        }
    }

    /// Screen bounds (min x, min y, max x, max y) of the pixels drawn from
    /// `cels`.
    pub(super) fn screen_bounds(
        &self,
        system: &System,
        cels: &[Cel],
    ) -> Option<(usize, usize, usize, usize)> {
        let tags = system.screen_tags()?;
        let probe = gc_host::colour_pack::origin_probe(system);
        let carts = system.bus().carts();
        let mut bounds: Option<(usize, usize, usize, usize)> = None;
        let mut last = (u32::MAX, false);
        for (i, &tag) in tags.iter().enumerate() {
            if tag != last.0 {
                let inside = match probe.origin(tag, carts) {
                    Origin::Pixel {
                        source,
                        offset,
                        pixel,
                    } => cels.iter().any(|c| c.contains(source, offset, pixel)),
                    _ => false,
                };
                last = (tag, inside);
            }
            if last.1 {
                let (x, y) = (i % SCREEN_WIDTH, i / SCREEN_WIDTH);
                bounds = Some(match bounds {
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                    None => (x, y, x, y),
                });
            }
        }
        bounds
    }

    /// `cel` and the frames drawn in its place alongside it.
    fn with_twins(&self, cel: &Cel) -> Vec<Cel> {
        let mut cels = self.frames.log.twins(cel);
        if !cels.contains(cel) {
            cels.push(*cel);
        }
        cels
    }

    /// Applies the Sprite brush (Brush, Erase or Pick) to the frame `cel`.
    pub(super) fn apply_sprite(&mut self, system: &mut System, cel: Cel, stroke_start: bool) {
        self.frames.selected = Some(cel);
        if self.tool == Tool::Pick {
            return;
        }
        if !stroke_start && self.frames.last_painted == Some(cel) {
            return;
        }
        self.frames.last_painted = Some(cel);
        let ramp = (self.tool != Tool::Erase).then_some(self.active_ramp);
        let cels = self.with_twins(&cel);
        self.paint_frames(system, &cels, ramp, stroke_start);
    }

    /// Paints (`Some`) or erases (`None`) the allowed shades of `cels`.
    fn paint_frames(
        &mut self,
        system: &mut System,
        cels: &[Cel],
        ramp: Option<u8>,
        stroke_start: bool,
    ) {
        let palette = lcd_palette(system.bus().reg(regs::LCDC));
        let pens = self.pens;
        let bytes = Bytes::of(system, cels);
        self.edit(system, stroke_start, ramp, |pack| {
            let mut changed = false;
            for cel in cels {
                changed |= pack.paint_cel(cel, bytes.get(cel.source), ramp, |v| {
                    pens[usize::from(palette[usize::from(v)])]
                });
            }
            changed
        });
    }

    /// The frames to show for the selection, most recently drawn first;
    /// frames not drawn this session keep their order at the end.
    pub(super) fn shown(&self) -> Option<Shown> {
        let mut shown = self.shown_unsorted()?;
        shown
            .cels
            .sort_by_cached_key(|c| std::cmp::Reverse(self.frames.log.last_drawn(c)));
        Some(shown)
    }

    fn shown_unsorted(&self) -> Option<Shown> {
        let cel = self.frames.selected?;
        let linked = self.frames.log.group(&cel);
        let saved = self.pack.as_ref().and_then(|pack| {
            pack.group_of(&cel)
                .or_else(|| linked.iter().find_map(|c| pack.group_of(c)))
        });
        Some(match (saved, self.pack.as_ref()) {
            (Some(index), Some(pack)) => {
                let cels = pack.groups()[index].cels.clone();
                let new = linked.into_iter().filter(|c| !cels.contains(c)).collect();
                Shown {
                    saved: Some(index),
                    cels,
                    new,
                }
            }
            _ => Shown {
                saved: None,
                cels: if linked.iter().any(|c| c.contains_cel(&cel)) {
                    linked
                } else {
                    vec![cel]
                },
                new: Vec::new(),
            },
        })
    }

    /// Runs `change` on the shown group, saving it as a new group first if
    /// needed; one undo step.
    fn edit_group(
        &mut self,
        system: &mut System,
        shown: &Shown,
        change: impl FnOnce(&mut ColourPack, usize, &Bytes) -> bool,
    ) {
        let mut all = shown.cels.clone();
        all.extend(&shown.new);
        let bytes = Bytes::of(system, &all);
        let saved = shown.saved;
        let cels = shown.cels.clone();
        self.edit(system, true, None, |pack| {
            let index = match saved {
                Some(index) => index,
                None => {
                    let name = format!("sprite{}", pack.groups().len() + 1);
                    pack.groups_mut().push(Group {
                        name,
                        shades: [None; 4],
                        cels,
                    });
                    pack.groups().len() - 1
                }
            };
            change(pack, index, &bytes) || saved.is_none()
        });
    }

    fn thumbnail(&mut self, ctx: &egui::Context, system: &System, cel: &Cel) -> egui::TextureId {
        let key = (self.revision, self.sheet.rotate, lcd_palette(system.bus().reg(regs::LCDC)));
        if let Some((cached, texture)) = self.frames.thumbs.get(cel)
            && *cached == key
        {
            return texture.id();
        }
        let image = self.cel_image(system, cel);
        let texture = match self.frames.thumbs.remove(cel) {
            Some((_, mut texture)) => {
                texture.set(image, TextureOptions::NEAREST);
                texture
            }
            None => ctx.load_texture(
                format!("colourizer-frame-{}", describe_cel(cel)),
                image,
                TextureOptions::NEAREST,
            ),
        };
        let id = texture.id();
        self.frames.thumbs.insert(*cel, (key, texture));
        id
    }

    /// A frame in LCD colours with painted pixels in their ramp colours,
    /// turned like the sheet.
    fn cel_image(&self, system: &System, cel: &Cel) -> ColorImage {
        let bytes = source_bytes(system, cel.source);
        let palette = lcd_palette(system.bus().reg(regs::LCDC));
        let (w, h) = (usize::from(cel.width), usize::from(cel.height));
        let rotate = self.sheet.rotate;
        let size = if rotate { [h, w] } else { [w, h] };
        let mut image = ColorImage::new(size, Color32::from_rgb(100, 20, 20));
        for y in 0..h {
            for x in 0..w {
                let (offset, pixel) = cel.pixel_at(x, y);
                let Some(v) = source_value(bytes, offset, pixel) else {
                    continue;
                };
                let pen = usize::from(palette[usize::from(v)]);
                let ramp = self
                    .pack
                    .as_ref()
                    .and_then(|pack| pack.ramp(pack.pixel_ramp(cel.source, offset, pixel)?));
                let rgb = ramp.map_or(PENS[pen], |r| r.colours[pen]);
                let (ix, iy) = if rotate { (y, x) } else { (x, y) };
                image.pixels[iy * size[0] + ix] = colour(rgb);
            }
        }
        image
    }

    pub(super) fn frames_panel(&mut self, ui: &mut egui::Ui, system: &mut System) {
        ui.heading("Sprite frames");
        ui.label(format!(
            "{} frames seen since the Colourizer opened.",
            self.frames.log.cels().len()
        ));
        let Some(shown) = self.shown() else {
            ui.label(
                "Pick Size \"Sprite\" and click a character to paint a whole frame and see \
                 all of its animation frames here. Frames are found as the game draws them, \
                 so play for a while with this window open.",
            );
            return;
        };
        self.group_name_row(ui, system, &shown);
        if self.frame_grid(ui, system, &shown) {
            return;
        }
        self.selection_buttons(ui, system, &shown);
        self.whole_set_buttons(ui, system, &shown);
        ui.separator();
        self.shade_rows(ui, system, &shown);
    }

    /// The saved group's editable name, or a note that the frames were found
    /// automatically.
    fn group_name_row(&mut self, ui: &mut egui::Ui, system: &mut System, shown: &Shown) {
        match shown.saved {
            Some(index) => {
                let mut name = self
                    .pack
                    .as_ref()
                    .map_or(String::new(), |p| p.groups()[index].name.clone());
                ui.horizontal(|ui| {
                    ui.label("Group");
                    if ui.text_edit_singleline(&mut name).lost_focus() {
                        let name = name.split_whitespace().collect::<Vec<_>>().join("-");
                        if !name.is_empty()
                            && self
                                .pack
                                .as_ref()
                                .is_some_and(|p| p.groups()[index].name != name)
                        {
                            self.edit_group(system, shown, |pack, i, _| {
                                pack.groups_mut()[i].name = name;
                                true
                            });
                        }
                    }
                });
            }
            None => {
                ui.label("Found automatically; not saved as a group yet.");
            }
        }
    }

    /// The shown frames as thumbnails: click picks, double-click jumps to the
    /// sprite sheet, right-click removes from the group. Returns whether a
    /// frame was removed, after which the rest of the panel waits a frame.
    fn frame_grid(&mut self, ui: &mut egui::Ui, system: &mut System, shown: &Shown) -> bool {
        ui.label(format!(
            "{} frames. Click to select frames for Paint selected; double-click shows one \
             on the sprite sheet{}.",
            shown.cels.len(),
            if shown.saved.is_some() {
                "; right-click removes it from the group"
            } else {
                ""
            }
        ));
        // Picks only apply to the frames shown now.
        self.frames.picked.retain(|c| shown.cels.contains(c));
        let mut jump = None;
        let mut toggle = None;
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            for cel in shown.cels.iter().take(MAX_SHOWN) {
                let id = self.thumbnail(ui.ctx(), system, cel);
                let (w, h) = (f32::from(cel.width), f32::from(cel.height));
                let size = if self.sheet.rotate {
                    Vec2::new(h, w)
                } else {
                    Vec2::new(w, h)
                } * 2.0;
                let response = ui
                    .add(egui::Image::new((id, size)).sense(Sense::click()))
                    .on_hover_text(describe_cel(cel));
                if self.frames.picked.contains(cel) {
                    ui.painter().rect_stroke(
                        response.rect.expand(3.0),
                        0.0,
                        egui::Stroke::new(2.0_f32, Color32::from_rgb(0, 200, 255)),
                        egui::StrokeKind::Outside,
                    );
                }
                if self.frames.selected == Some(*cel) {
                    ui.painter().rect_stroke(
                        response.rect.expand(1.0),
                        0.0,
                        egui::Stroke::new(2.0_f32, Color32::YELLOW),
                        egui::StrokeKind::Outside,
                    );
                }
                if response.double_clicked() {
                    jump = Some(*cel);
                } else if response.clicked() {
                    toggle = Some(*cel);
                }
                if response.secondary_clicked() && shown.saved.is_some() {
                    remove = Some(*cel);
                }
            }
        });
        if shown.cels.len() > MAX_SHOWN {
            ui.label(format!("...and {} more", shown.cels.len() - MAX_SHOWN));
        }
        if let Some(cel) = toggle
            && !self.frames.picked.remove(&cel)
        {
            self.frames.picked.insert(cel);
        }
        if let Some(cel) = jump {
            // A double-click's first click toggled the frame; undo that.
            if !self.frames.picked.remove(&cel) {
                self.frames.picked.insert(cel);
            }
            self.frames.selected = Some(cel);
            self.sheet
                .jump_to(cel.source, cel.start / 4, (cel.start % 4) as u8);
            self.view = View::Sheet;
        }
        if let Some(cel) = remove {
            self.edit_group(system, shown, |pack, i, _| {
                pack.groups_mut()[i].cels.retain(|c| *c != cel);
                true
            });
            if self.frames.selected == Some(cel) {
                self.frames.selected = shown.cels.iter().find(|c| **c != cel).copied();
            }
            return true;
        }
        false
    }

    /// Paint, erase and pick buttons for the picked frames.
    fn selection_buttons(&mut self, ui: &mut egui::Ui, system: &mut System, shown: &Shown) {
        let picked: Vec<Cel> = shown
            .cels
            .iter()
            .filter(|c| self.frames.picked.contains(c))
            .copied()
            .collect();
        ui.horizontal_wrapped(|ui| {
            let ramp = self.active_ramp;
            let any = !picked.is_empty();
            if ui
                .add_enabled(
                    any,
                    egui::Button::new(format!(
                        "Paint {} selected with {}",
                        picked.len(),
                        ramp_char(ramp)
                    )),
                )
                .on_hover_text("Paints the allowed shades of the selected frames")
                .on_disabled_hover_text("Click frames above to select them")
                .clicked()
            {
                self.paint_frames(system, &picked, Some(ramp), true);
            }
            if ui
                .add_enabled(any, egui::Button::new("Erase selected"))
                .on_hover_text("Removes colour from the allowed shades of the selected frames")
                .clicked()
            {
                self.paint_frames(system, &picked, None, true);
            }
            if ui.button("Select all").clicked() {
                self.frames.picked.extend(shown.cels.iter().copied());
            }
            if ui
                .add_enabled(any, egui::Button::new("Select none"))
                .clicked()
            {
                self.frames.picked.clear();
            }
        });
    }

    /// Paint and erase buttons for every shown frame, and saving, extending
    /// or deleting the group.
    fn whole_set_buttons(&mut self, ui: &mut egui::Ui, system: &mut System, shown: &Shown) {
        ui.horizontal_wrapped(|ui| {
            let ramp = self.active_ramp;
            if ui
                .button(format!("Paint all with {}", ramp_char(ramp)))
                .on_hover_text("Paints the allowed shades of every frame with the selected colour")
                .clicked()
            {
                self.paint_frames(system, &shown.cels, Some(ramp), true);
            }
            if ui
                .button("Erase all")
                .on_hover_text("Removes colour from the allowed shades of every frame")
                .clicked()
            {
                self.paint_frames(system, &shown.cels, None, true);
            }
            match shown.saved {
                None => {
                    if ui
                        .button("Save as group")
                        .on_hover_text("Keeps these frames together in the pack")
                        .clicked()
                    {
                        self.edit_group(system, shown, |_, _, _| true);
                    }
                }
                Some(_) => {
                    if !shown.new.is_empty()
                        && ui
                            .button(format!("Add {} newly seen frames", shown.new.len()))
                            .clicked()
                    {
                        let new = shown.new.clone();
                        self.edit_group(system, shown, |pack, i, bytes| {
                            let shades = pack.groups()[i].shades;
                            for cel in &new {
                                pack.apply_shades(cel, bytes.get(cel.source), [None; 4], shades);
                            }
                            pack.groups_mut()[i].cels.extend(new);
                            true
                        });
                    }
                    if ui
                        .button("Delete group")
                        .on_hover_text("Forgets the group; its colours stay painted")
                        .clicked()
                    {
                        self.edit_group(system, shown, |pack, i, _| {
                            pack.groups_mut().remove(i);
                            true
                        });
                    }
                }
            }
        });
    }

    /// One row per artwork value, choosing the ramp that colours that value in
    /// every shown frame.
    fn shade_rows(&mut self, ui: &mut egui::Ui, system: &mut System, shown: &Shown) {
        ui.strong("Colour by shade");
        ui.label("Gives each shade of the artwork a colour in every frame at once.");
        let shades = shown
            .saved
            .and_then(|i| Some(self.pack.as_ref()?.groups().get(i)?.shades))
            .unwrap_or([None; 4]);
        let palette = lcd_palette(system.bus().reg(regs::LCDC));
        let ramps: Vec<(u8, String, [u8; 3])> = self
            .pack
            .as_ref()
            .map(|p| {
                p.ramps()
                    .map(|(i, r)| (i, format!("{} {}", ramp_char(i), r.name), r.colours[2]))
                    .collect()
            })
            .unwrap_or_default();
        let mut changed = None;
        for value in 0..4u8 {
            ui.horizontal(|ui| {
                let pen = usize::from(palette[usize::from(value)]);
                let (rect, _) = ui.allocate_exact_size(Vec2::new(18.0, 14.0), Sense::hover());
                ui.painter().rect_filled(rect, 0.0, colour(PENS[pen]));
                ui.label(format!("value {value}"))
                    .on_hover_text("Artwork value; value 0 is usually transparent");
                let current = shades[usize::from(value)];
                let text = current
                    .and_then(|r| ramps.iter().find(|(i, ..)| *i == r))
                    .map_or("none".to_owned(), |(_, name, _)| name.clone());
                egui::ComboBox::from_id_salt(("colourizer-shade", value))
                    .selected_text(text)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(current.is_none(), "none").clicked() {
                            changed = Some((value, None));
                        }
                        for (index, name, rgb) in &ramps {
                            let label = egui::RichText::new(name).color(colour(*rgb));
                            if ui
                                .selectable_label(current == Some(*index), label)
                                .clicked()
                            {
                                changed = Some((value, Some(*index)));
                            }
                        }
                    });
            });
        }
        if let Some((value, ramp)) = changed {
            self.set_shade(system, shown, value, ramp);
        }
    }

    /// Colours source `value` of every shown frame with `ramp` (or stops
    /// colouring it), saving the frames as a group if needed.
    pub(super) fn set_shade(
        &mut self,
        system: &mut System,
        shown: &Shown,
        value: u8,
        ramp: Option<u8>,
    ) {
        let old = shown
            .saved
            .and_then(|i| Some(self.pack.as_ref()?.groups().get(i)?.shades))
            .unwrap_or([None; 4]);
        if old[usize::from(value)] == ramp && shown.saved.is_some() {
            return;
        }
        let mut new = old;
        new[usize::from(value)] = ramp;
        self.edit_group(system, shown, |pack, i, bytes| {
            for cel in &pack.groups()[i].cels.clone() {
                pack.apply_shades(cel, bytes.get(cel.source), old, new);
            }
            pack.groups_mut()[i].shades = new;
            true
        });
    }

    /// Outlines seen frames in the shown sheet bank, the selected group's
    /// in yellow.
    pub(super) fn outline_frames(&self, painter: &egui::Painter, origin: egui::Pos2, zoom: f32) {
        let sheet = &self.sheet;
        let shown = self.shown().map(|s| s.cels).unwrap_or_default();
        let rect = |cel: &Cel| {
            let x = (cel.start % SHEET_ROW) as f32;
            let y = ((cel.start / 4) % BANK / 64) as f32;
            let (w, h) = (f32::from(cel.width), f32::from(cel.height));
            let (x, y, w, h) = if sheet.rotate {
                (y, x, h, w)
            } else {
                (x, y, w, h)
            };
            egui::Rect::from_min_size(origin + Vec2::new(x, y) * zoom, Vec2::new(w, h) * zoom)
        };
        let in_bank = |cel: &&Cel| cel.source == sheet.source && cel.start / 4 / BANK == sheet.bank;
        if self.frames.outline {
            for cel in self.frames.log.cels().iter().filter(in_bank) {
                painter.rect_stroke(
                    rect(cel),
                    0.0,
                    egui::Stroke::new(1.0_f32, Color32::from_rgb(0, 200, 255)),
                    egui::StrokeKind::Inside,
                );
            }
        }
        for cel in shown.iter().filter(in_bank) {
            painter.rect_stroke(
                rect(cel),
                0.0,
                egui::Stroke::new(1.5_f32, Color32::YELLOW),
                egui::StrokeKind::Inside,
            );
        }
    }
}

/// Screen size helper for outlines drawn on the zoomed screen image.
pub(super) fn screen_rect(
    origin: egui::Pos2,
    zoom: f32,
    (x0, y0, x1, y1): (usize, usize, usize, usize),
) -> egui::Rect {
    debug_assert!(x1 < SCREEN_WIDTH && y1 < SCREEN_HEIGHT);
    egui::Rect::from_min_max(
        origin + Vec2::new(x0 as f32, y0 as f32) * zoom,
        origin + Vec2::new((x1 + 1) as f32, (y1 + 1) as f32) * zoom,
    )
}
