//! The Colourizer's sprite-sheet view: cartridge or kernel artwork shown as
//! 256x256 sheets, one per 16 KiB bank (64 bytes per row, the layout DMA
//! reads ROM artwork in). Painting a sheet pixel assigns a ramp to that source
//! pixel directly, so artwork can be coloured without the game drawing it.

use std::collections::HashSet;

use eframe::egui::{self, Color32, ColorImage, Sense, TextureOptions, Vec2};
use gc_core::system::{PENS, lcd_palette};
use gc_core::{System, regs};
use gc_host::colour_pack::{ColourPack, Origin, PackSource, ramp_char};

use super::{Colourizer, Tool, current_cart, flood, frames};

pub(super) const BANK: usize = 0x4000;
const STRIDE: usize = 64;
pub(super) const SIDE: usize = 256;

pub(super) struct Sheet {
    pub source: PackSource,
    pub bank: usize,
    /// Turn sheets to screen orientation (a sheet row is a screen column).
    pub rotate: bool,
    pub zoom: f32,
    /// Dim pixels that are not on the presented screen.
    pub on_screen: bool,
    /// Source pixel picked from the screen, outlined on the sheet.
    pub marker: Option<(PackSource, usize, u8)>,
    pub texture: Option<egui::TextureHandle>,
    /// What the texture was last built from, and its drawn and painted
    /// pixel counts.
    built: Option<(SheetKey, usize, usize)>,
}

/// Source, bank, orientation, pack revision, coverage and shade filter,
/// LCD palette, and the frame number while dimming what is off screen.
type SheetKey = (
    PackSource,
    usize,
    bool,
    u64,
    bool,
    [bool; 5],
    [u8; 4],
    Option<u64>,
);

impl Default for Sheet {
    fn default() -> Self {
        Self {
            source: PackSource::Cart,
            bank: 0,
            rotate: true,
            zoom: 2.0,
            on_screen: false,
            marker: None,
            texture: None,
            built: None,
        }
    }
}

/// The bytes pack offsets for `source` index.
pub(super) fn source_bytes(system: &System, source: PackSource) -> &[u8] {
    match source {
        PackSource::Cart => current_cart(system).map_or(&[], |cart| cart.file_bytes()),
        PackSource::Kernel => &system.bus().bios().kernel[..],
        PackSource::Internal => &[],
    }
}

fn value(bytes: &[u8], offset: usize, pixel: u8) -> Option<u8> {
    bytes.get(offset).map(|byte| (byte >> (6 - 2 * pixel)) & 3)
}

impl Sheet {
    /// Source byte offset and pixel within it of image pixel `(ix, iy)`.
    pub(super) fn locate(&self, ix: usize, iy: usize) -> (usize, u8) {
        let (x, y) = if self.rotate { (iy, ix) } else { (ix, iy) };
        (self.bank * BANK + y * STRIDE + x / 4, (x % 4) as u8)
    }

    /// Image position of a source pixel, if it is in the shown bank.
    fn position(&self, offset: usize, pixel: u8) -> Option<(usize, usize)> {
        if offset / BANK != self.bank {
            return None;
        }
        let x = (offset % STRIDE) * 4 + usize::from(pixel);
        let y = (offset % BANK) / STRIDE;
        Some(if self.rotate { (y, x) } else { (x, y) })
    }

    /// Shows the bank holding a source pixel and outlines it.
    pub(super) fn jump_to(&mut self, source: PackSource, offset: usize, pixel: u8) {
        self.source = source;
        self.bank = offset / BANK;
        self.marker = Some((source, offset, pixel));
    }
}

impl Colourizer {
    pub(super) fn sheet_controls(&mut self, ui: &mut egui::Ui, system: &System) {
        let len = source_bytes(system, self.sheet.source).len();
        let banks = len.div_ceil(BANK).max(1);
        ui.horizontal_wrapped(|ui| {
            let before = self.sheet.source;
            egui::ComboBox::from_id_salt("colourizer-sheet-source")
                .selected_text(match self.sheet.source {
                    PackSource::Kernel => "Kernel BIOS",
                    _ => "Cartridge",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.sheet.source, PackSource::Cart, "Cartridge");
                    ui.selectable_value(&mut self.sheet.source, PackSource::Kernel, "Kernel BIOS");
                });
            if self.sheet.source != before {
                self.sheet.bank = 0;
            }
            ui.label("Bank");
            if ui.button("<").clicked() {
                self.sheet.bank = self.sheet.bank.saturating_sub(1);
            }
            ui.add(
                egui::DragValue::new(&mut self.sheet.bank)
                    .range(0..=banks - 1)
                    .hexadecimal(2, false, true),
            );
            if ui.button(">").clicked() {
                self.sheet.bank += 1;
            }
            self.sheet.bank = self.sheet.bank.min(banks - 1);
            ui.label(format!(
                "of {banks:02X}  (offset {:06X})",
                self.sheet.bank * BANK
            ));
            ui.separator();
            ui.checkbox(&mut self.sheet.rotate, "Screen orientation")
                .on_hover_text(
                    "Artwork is stored sideways; this turns it the way the game shows it",
                );
            ui.checkbox(&mut self.sheet.on_screen, "Dim what's off screen")
                .on_hover_text("Highlights the artwork the current frame shows");
            ui.checkbox(&mut self.frames.outline, "Outline sprite frames")
                .on_hover_text("Boxes every sprite frame the game has drawn from this bank");
            ui.label("Zoom");
            ui.add(egui::Slider::new(&mut self.sheet.zoom, 1.0..=6.0).step_by(1.0));
        });
    }

    /// Source pixels of the shown bank that the presented frame displays.
    fn shown_pixels(&self, system: &System) -> HashSet<(usize, u8)> {
        let Some(tags) = system.screen_tags() else {
            return HashSet::new();
        };
        let probe = gc_host::colour_pack::origin_probe(system);
        let carts = system.bus().carts();
        tags.iter()
            .filter_map(|&tag| match probe.origin(tag, carts) {
                Origin::Pixel {
                    source,
                    offset,
                    pixel,
                } if source == self.sheet.source && offset / BANK == self.sheet.bank => {
                    Some((offset, pixel))
                }
                _ => None,
            })
            .collect()
    }

    /// The shown bank in LCD colours with painted pixels in their ramp
    /// colours, plus how many drawn (non-zero) pixels are painted.
    pub(super) fn sheet_image(&self, system: &System) -> (ColorImage, usize, usize) {
        let sheet = &self.sheet;
        let bytes = source_bytes(system, sheet.source);
        let palette = lcd_palette(system.bus().reg(regs::LCDC));
        let shown = sheet.on_screen.then(|| self.shown_pixels(system));
        let mut image = ColorImage::new([SIDE, SIDE], Color32::from_rgb(100, 20, 20));
        let (mut drawn, mut painted) = (0, 0);
        for iy in 0..SIDE {
            for ix in 0..SIDE {
                let (offset, pixel) = sheet.locate(ix, iy);
                let Some(v) = value(bytes, offset, pixel) else {
                    continue;
                };
                let pen = usize::from(palette[usize::from(v)]);
                let ramp = self
                    .pack
                    .as_ref()
                    .and_then(|pack| pack.ramp(pack.pixel_ramp(sheet.source, offset, pixel)?));
                let mut rgb = ramp.map_or(PENS[pen], |r| r.colours[pen]);
                if v != 0 {
                    drawn += 1;
                    painted += usize::from(ramp.is_some());
                }
                if self.show_coverage && ramp.is_none() && self.pens[pen] {
                    rgb = [
                        ((u16::from(rgb[0]) + 255) / 2) as u8,
                        rgb[1] / 2,
                        ((u16::from(rgb[2]) + 255) / 2) as u8,
                    ];
                }
                if shown
                    .as_ref()
                    .is_some_and(|set| !set.contains(&(offset, pixel)))
                {
                    rgb = rgb.map(|c| c / 4);
                }
                image.pixels[iy * SIDE + ix] = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            }
        }
        (image, drawn, painted)
    }

    /// Rebuilds the sheet's texture when anything it shows has changed; returns
    /// the bank's drawn and coloured pixel counts.
    fn sheet_texture(&mut self, ui: &egui::Ui, system: &System) -> (usize, usize) {
        let key = (
            self.sheet.source,
            self.sheet.bank,
            self.sheet.rotate,
            self.revision,
            self.show_coverage,
            self.pens,
            lcd_palette(system.bus().reg(regs::LCDC)),
            self.sheet.on_screen.then(|| system.frame()),
        );
        match self.sheet.built {
            Some((built, drawn, painted)) if built == key && self.sheet.texture.is_some() => {
                (drawn, painted)
            }
            _ => {
                let (image, drawn, painted) = self.sheet_image(system);
                match &mut self.sheet.texture {
                    Some(texture) => texture.set(image, TextureOptions::NEAREST),
                    None => {
                        self.sheet.texture = Some(ui.ctx().load_texture(
                            "colourizer-sheet",
                            image,
                            TextureOptions::NEAREST,
                        ))
                    }
                }
                self.sheet.built = Some((key, drawn, painted));
                (drawn, painted)
            }
        }
    }

    pub(super) fn sheet_view(&mut self, ui: &mut egui::Ui, system: &mut System) {
        let (drawn, painted) = self.sheet_texture(ui, system);
        if drawn > 0 {
            ui.label(format!(
                "This bank: {:.0}% of drawn pixels coloured",
                painted as f32 * 100.0 / drawn as f32
            ));
        }
        let zoom = self.sheet.zoom;
        let id = self
            .sheet
            .texture
            .as_ref()
            .expect("sheet texture was just made")
            .id();
        let mut hover = None;
        let mut target = None;
        egui::ScrollArea::both()
            .max_height(ui.available_height() - 24.0)
            .show(ui, |ui| {
                let size = Vec2::splat(SIDE as f32 * zoom);
                let response = ui.add(egui::Image::new((id, size)).sense(Sense::click_and_drag()));
                let to_pixel = |pos: egui::Pos2| -> Option<(usize, usize)> {
                    let local = (pos - response.rect.min) / zoom;
                    ((0.0..SIDE as f32).contains(&local.x) && (0.0..SIDE as f32).contains(&local.y))
                        .then_some((local.x as usize, local.y as usize))
                };
                let cell = |x: usize, y: usize, cells: usize| {
                    let half = (cells / 2) as f32;
                    egui::Rect::from_min_size(
                        response.rect.min
                            + (Vec2::new(x as f32, y as f32) - Vec2::splat(half)) * zoom,
                        Vec2::splat(cells as f32 * zoom),
                    )
                };
                if let Some((source, offset, pixel)) = self.sheet.marker
                    && source == self.sheet.source
                    && let Some((x, y)) = self.sheet.position(offset, pixel)
                {
                    ui.painter().rect_stroke(
                        cell(x, y, 1).expand(2.0),
                        0.0,
                        egui::Stroke::new(2.0_f32, Color32::YELLOW),
                        egui::StrokeKind::Outside,
                    );
                }
                self.outline_frames(ui.painter(), response.rect.min, zoom);
                if let Some((x, y)) = response.hover_pos().and_then(to_pixel) {
                    ui.painter().rect_stroke(
                        cell(x, y, self.brush.max(1)),
                        0.0,
                        egui::Stroke::new(1.0_f32, Color32::WHITE),
                        egui::StrokeKind::Outside,
                    );
                    hover = Some((x, y));
                }
                target = response
                    .interact_pointer_pos()
                    .filter(|_| response.dragged() || response.clicked() || response.drag_started())
                    .and_then(to_pixel)
                    .map(|p| (p, response.clicked() || response.drag_started()));
            });
        if self.stroke_open && !ui.ctx().input(|i| i.pointer.any_down()) {
            self.stroke_open = false;
        }
        if let Some(((x, y), start)) = target {
            self.apply_sheet_tool(system, x, y, start);
        }
        let text = hover.map_or_else(
            || "Paint artwork directly. Pick on the Screen view jumps here.".to_owned(),
            |(x, y)| self.describe_sheet(system, x, y),
        );
        ui.label(text);
    }

    fn describe_sheet(&self, system: &System, ix: usize, iy: usize) -> String {
        let (offset, pixel) = self.sheet.locate(ix, iy);
        let Some(v) = value(source_bytes(system, self.sheet.source), offset, pixel) else {
            return "outside the image".to_owned();
        };
        let colour = self
            .pack
            .as_ref()
            .and_then(|pack| {
                let r = pack.pixel_ramp(self.sheet.source, offset, pixel)?;
                Some(format!("colour {} {}", ramp_char(r), pack.ramp(r)?.name))
            })
            .unwrap_or_else(|| "uncoloured".to_owned());
        let source = format!("{:?}", self.sheet.source).to_lowercase();
        format!("({ix}, {iy}) {source} artwork {offset:06X}.{pixel} value {v}: {colour}")
    }

    /// Applies the current tool at image pixel `(ix, iy)` of the sheet.
    pub(super) fn apply_sheet_tool(
        &mut self,
        system: &mut System,
        ix: usize,
        iy: usize,
        stroke_start: bool,
    ) {
        let source = self.sheet.source;
        if self.brush == frames::SPRITE && self.tool != Tool::Fill {
            let (offset, pixel) = self.sheet.locate(ix, iy);
            match self.frame_at(source, offset, pixel) {
                Some(cel) => self.apply_sprite(system, cel, stroke_start),
                None if stroke_start => {
                    self.message = Some(
                        "No sprite frame seen here: play the game with the Colourizer open \
                         so it can see what is drawn from this artwork"
                            .to_owned(),
                    )
                }
                None => {}
            }
            if self.tool != Tool::Pick {
                return;
            }
        }
        let palette = lcd_palette(system.bus().reg(regs::LCDC));
        let bytes = source_bytes(system, source);
        let sheet = &self.sheet;
        let allowed = |ix: usize, iy: usize| {
            let (offset, pixel) = sheet.locate(ix, iy);
            value(bytes, offset, pixel)
                .is_some_and(|v| self.pens[usize::from(palette[usize::from(v)])])
        };
        if self.tool == Tool::Pick {
            let (offset, pixel) = sheet.locate(ix, iy);
            if let Some(ramp) = self
                .pack
                .as_ref()
                .and_then(|p| p.pixel_ramp(source, offset, pixel))
            {
                self.active_ramp = ramp;
            }
            return;
        }
        let pixels: Vec<(usize, u8)> = match self.tool {
            Tool::Fill if !stroke_start => return,
            Tool::Fill => flood(SIDE, SIDE, iy * SIDE + ix, |i| allowed(i % SIDE, i / SIDE))
                .into_iter()
                .map(|i| sheet.locate(i % SIDE, i / SIDE))
                .collect(),
            _ => {
                let half = self.brush as isize / 2;
                let mut list = Vec::new();
                for dy in -half..=half {
                    for dx in -half..=half {
                        let (x, y) = (ix as isize + dx, iy as isize + dy);
                        if (0..SIDE as isize).contains(&x)
                            && (0..SIDE as isize).contains(&y)
                            && allowed(x as usize, y as usize)
                        {
                            list.push(sheet.locate(x as usize, y as usize));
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
        self.edit(system, stroke_start, ramp, |pack: &mut ColourPack| {
            let mut changed = false;
            for (offset, pixel) in pixels {
                changed |= pack.pixel_ramp(source, offset, pixel) != ramp;
                pack.set_pixel(source, offset, pixel, ramp);
            }
            changed
        });
    }
}
