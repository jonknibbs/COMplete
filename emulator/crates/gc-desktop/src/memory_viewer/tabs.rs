//! The heat map, VRAM and search tabs.

use super::*;

impl MemoryViewer {
    /// Bytes as coloured cells: values or recent changes.
    pub(super) fn heatmap_tab(&mut self, ui: &mut egui::Ui, system: &System) {
        let region = self.region;
        let start = self.heatmap_pager(ui, region.len(system));
        self.heatmap.sample(system, region, start);
        let byte_count = self.heatmap.len();
        let rows = byte_count.div_ceil(heatmap::COLUMNS);
        ui.label(format!(
            "{:04X}–{:04X}  ·  64 bytes per row  ·  {} recently changed",
            region.base_address() + start,
            region.base_address() + start + byte_count - 1,
            self.heatmap.active_count()
        ));
        heatmap_legend(ui, self.heatmap_mode, self.heatmap.active_count());
        if region == MemoryRegion::Cpu && start < 0xE000 && start + byte_count > 0xA000 {
            ui.label("CPU reads return 00 for write-only VRAM; select the VRAM region to inspect its contents.");
        }
        self.heatmap_image(ui, start, byte_count, rows);
    }

    /// The page buttons and the mode switch; returns the page's start offset.
    fn heatmap_pager(&mut self, ui: &mut egui::Ui, size: usize) -> usize {
        let region = self.region;
        let mut start = self.start / heatmap::PAGE_BYTES * heatmap::PAGE_BYTES;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(start > 0, egui::Button::new("Previous page"))
                .clicked()
            {
                start -= heatmap::PAGE_BYTES;
                self.start = start;
                self.address = format!("{:04X}", region.base_address() + start);
            }
            if ui
                .add_enabled(
                    start + heatmap::PAGE_BYTES < size,
                    egui::Button::new("Next page"),
                )
                .clicked()
            {
                start += heatmap::PAGE_BYTES;
                self.start = start;
                self.address = format!("{:04X}", region.base_address() + start);
            }
            ui.selectable_value(
                &mut self.heatmap_mode,
                heatmap::HeatMapMode::Changes,
                "Recent changes",
            );
            ui.selectable_value(
                &mut self.heatmap_mode,
                heatmap::HeatMapMode::Values,
                "Byte values",
            );
        });
        start
    }

    /// The map itself with its address column; a click opens the byte in Hex.
    fn heatmap_image(&mut self, ui: &mut egui::Ui, start: usize, byte_count: usize, rows: usize) {
        let region = self.region;
        let image = self.heatmap.image(self.heatmap_mode);
        let texture = self.graph_texture.get_or_insert_with(|| {
            ui.ctx()
                .load_texture("memory-heat-map", image.clone(), TextureOptions::NEAREST)
        });
        texture.set(image, TextureOptions::NEAREST);
        let scale = ((ui.available_width() - 70.0) / heatmap::COLUMNS as f32)
            .min((ui.available_height() - 48.0) / rows as f32)
            .clamp(2.0, 8.0);
        let map_size = Vec2::new(heatmap::COLUMNS as f32 * scale, rows as f32 * scale);
        let mut hovered = None;
        ui.horizontal(|ui| {
            let (response, painter) =
                ui.allocate_painter(Vec2::new(64.0, map_size.y), egui::Sense::hover());
            for row in (0..rows).step_by(8) {
                let address = region.base_address() + start + row * heatmap::COLUMNS;
                painter.text(
                    egui::pos2(
                        response.rect.right() - 4.0,
                        response.rect.top() + row as f32 * scale,
                    ),
                    egui::Align2::RIGHT_TOP,
                    format!("{address:04X}"),
                    egui::FontId::monospace(10.0),
                    ui.visuals().text_color(),
                );
            }
            let response =
                ui.add(egui::Image::new((texture.id(), map_size)).sense(egui::Sense::click()));
            if let Some(pos) = response.hover_pos() {
                hovered = heatmap::index_at(response.rect, pos, byte_count);
            }
            if response.clicked()
                && let Some(index) = hovered
                && let Some(value) = self.heatmap.value(index)
            {
                let offset = start + index;
                self.selected_offset = Some(offset);
                self.start = offset;
                self.address = format!("{:04X}", region.base_address() + offset);
                self.edit_value = format!("{value:02X}");
                self.hex_reset_scroll = true;
                self.heatmap.reset();
                self.tab = MemoryTab::Hex;
            }
        });
        if let Some(index) = hovered {
            if let Some(value) = self.heatmap.value(index) {
                ui.monospace(format!(
                    "{:04X}  =  {value:02X}    ·  click to inspect in Hex",
                    region.base_address() + start + index
                ));
            }
        } else {
            ui.label("Hover a cell for its address and value; click to inspect it in Hex.");
        }
    }

    /// VRAM decoded as pixels.
    pub(super) fn vram_tab(&mut self, ui: &mut egui::Ui, system: &System) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.graph_page, 0, "VRAM page 0");
            ui.selectable_value(&mut self.graph_page, 1, "VRAM page 1");
            let displayed_page = usize::from(system.bus().reg(gc_core::regs::LCDC) & 0x40 != 0);
            ui.label(if displayed_page == self.graph_page {
                "Displayed by LCD"
            } else {
                "Off-screen page"
            });
            ui.checkbox(&mut self.graph_use_lcd_palette, "LCD palette");
        });
        ui.horizontal(|ui| {
            ui.label("Start offset");
            ui.add(
                egui::TextEdit::singleline(&mut self.graph_start)
                    .desired_width(72.0)
                    .font(egui::TextStyle::Monospace),
            );
            ui.add(egui::Slider::new(&mut self.graph_width, 1..=SCREEN_WIDTH).text("Width"));
            ui.add(egui::Slider::new(&mut self.graph_height, 1..=SCREEN_HEIGHT).text("Height"));
        });
        let start_text = self.graph_start.trim();
        let start_text = start_text
            .strip_prefix("0x")
            .or_else(|| start_text.strip_prefix("0X"))
            .unwrap_or(start_text);
        let start = match usize::from_str_radix(start_text, 16) {
            Ok(start) if start < 0x2000 => start,
            _ => {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    "Start offset must be within 0000-1FFF.",
                );
                0
            }
        };
        let image = vram_tile_image(
            system,
            self.graph_page,
            start,
            self.graph_width,
            self.graph_height,
            self.graph_use_lcd_palette,
        );
        let texture = self.graph_texture.get_or_insert_with(|| {
            ui.ctx()
                .load_texture("memory-vram-page", image.clone(), TextureOptions::NEAREST)
        });
        texture.set(image, TextureOptions::NEAREST);
        let scale = (ui.available_width() / self.graph_width as f32)
            .min(ui.available_height() / self.graph_height as f32)
            .max(1.0);
        let size = Vec2::new(
            self.graph_width as f32 * scale,
            self.graph_height as f32 * scale,
        );
        let response = ui.add(egui::Image::new((texture.id(), size)).sense(egui::Sense::click()));
        if response.clicked()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let x = (((pointer.x - response.rect.left()) / response.rect.width())
                * self.graph_width as f32) as usize;
            let y = (((pointer.y - response.rect.top()) / response.rect.height())
                * self.graph_height as f32) as usize;
            let offset = self.graph_page * 0x2000 + start + x * 40 + y / 4;
            if offset < (self.graph_page + 1) * 0x2000 {
                if self.region != MemoryRegion::Vram {
                    self.search_candidates.clear();
                }
                self.region = MemoryRegion::Vram;
                self.selected_offset = Some(offset);
                self.start = offset;
                self.address = format!("{:04X}", 0xA000 + offset);
                self.edit_value = format!("{:02X}", system.bus().vram()[offset]);
                self.hex_reset_scroll = true;
                self.tab = MemoryTab::Hex;
            }
        }
        ui.label("Click a pixel to inspect its VRAM byte. Decoded as column-major 2-bit pixels.");
    }

    /// Value search, narrowing the candidates step by step.
    pub(super) fn search_tab(&mut self, ui: &mut egui::Ui) {
        let region = self.region;
        ui.horizontal(|ui| {
            ui.label("Value");
            ui.add(
                egui::TextEdit::singleline(&mut self.search_value)
                    .desired_width(72.0)
                    .font(egui::TextStyle::Monospace),
            );
            ui.checkbox(&mut self.search_word, "16-bit big-endian");
            if ui.button("Find value").clicked() {
                self.pending_search = Some(true);
            }
        });
        ui.horizontal(|ui| {
            egui::ComboBox::from_label("Filter candidates")
                .selected_text(self.search_filter.label())
                .show_ui(ui, |ui| {
                    for filter in MemorySearchFilter::ALL {
                        ui.selectable_value(&mut self.search_filter, filter, filter.label());
                    }
                });
            if ui
                .add_enabled(
                    !self.search_candidates.is_empty(),
                    egui::Button::new("Narrow"),
                )
                .clicked()
            {
                self.pending_search = Some(false);
            }
            if ui.button("Clear").clicked() {
                self.search_candidates.clear();
            }
            ui.label(format!("{} candidates", self.search_candidates.len()));
        });
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (offset, value) in self.search_candidates.iter().take(100).copied() {
                if ui
                    .button(format!(
                        "{:04X}    {:0width$X}",
                        region.base_address() + offset,
                        value,
                        width = if self.search_word { 4 } else { 2 }
                    ))
                    .clicked()
                {
                    self.selected_offset = Some(offset);
                    self.start = offset;
                    self.address = format!("{:04X}", region.base_address() + offset);
                    self.hex_reset_scroll = true;
                    self.tab = MemoryTab::Hex;
                }
            }
        });
    }
}

/// The colour key and a note on what the current mode shows.
fn heatmap_legend(ui: &mut egui::Ui, mode: heatmap::HeatMapMode, active_count: usize) {
    ui.horizontal_wrapped(|ui| match mode {
        heatmap::HeatMapMode::Changes => {
            ui.label("Changes between samples:");
            ui.colored_label(egui::Color32::from_rgb(39, 81, 137), "older");
            ui.colored_label(egui::Color32::from_rgb(141, 75, 156), "→");
            ui.colored_label(egui::Color32::from_rgb(236, 112, 62), "→");
            ui.colored_label(egui::Color32::from_rgb(255, 239, 140), "newer");
            ui.label("(not a write trace)");
        }
        heatmap::HeatMapMode::Values => {
            ui.label("Byte value: black 00 → white FF");
        }
    });
    if mode == heatmap::HeatMapMode::Changes {
        if active_count == 0 {
            ui.label("No changes yet. Run or step the emulator to compare snapshots.");
        } else {
            ui.label("Colours fade as emulation advances; they stay visible while paused.");
        }
    }
}
