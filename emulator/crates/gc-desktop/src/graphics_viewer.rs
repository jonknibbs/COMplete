use std::collections::HashMap;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;

use eframe::egui;
use egui::{Color32, ColorImage, TextureHandle, TextureOptions};
use gc_core::graphics_trace::{
    CPU_WRITE, DMA_WRITE, DmaBlit, DmaRegion, GraphicsFrame, TRANSPARENT_PIXEL, VRAM_PAGE_SIZE,
};
use gc_core::presentation::LcdPens;
use gc_core::system::{PENS, SCREEN_HEIGHT, SCREEN_WIDTH, lcd_palette};
use gc_core::{System, regs};

use crate::MemoryRegion;

const ROM_BANK_SIZE: usize = 0x4000;
const MAX_DIMENSION: usize = 256;

fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("graphics_viewer")
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Pages,
    Browser,
    Blits,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Layout {
    #[default]
    ColumnMajor,
    RowMajor,
}

pub(crate) struct MemoryJump {
    pub(crate) region: MemoryRegion,
    pub(crate) offset: usize,
}

struct Browser {
    region: MemoryRegion,
    bank: usize,
    start: String,
    width: usize,
    height: usize,
    layout: Layout,
    auto_stride: bool,
    stride: usize,
    pixel_offset: u8,
    reverse_x: bool,
    reverse_y: bool,
    wrap: bool,
    wrap_mask: usize,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            region: MemoryRegion::Vram,
            bank: 0,
            start: "0000".to_owned(),
            width: SCREEN_WIDTH,
            height: SCREEN_HEIGHT,
            layout: Layout::ColumnMajor,
            auto_stride: true,
            stride: SCREEN_HEIGHT / 4,
            pixel_offset: 0,
            reverse_x: false,
            reverse_y: false,
            wrap: false,
            wrap_mask: VRAM_PAGE_SIZE - 1,
        }
    }
}

impl Browser {
    fn bank_size(&self) -> usize {
        match self.region {
            MemoryRegion::Vram | MemoryRegion::ExtendedRam => VRAM_PAGE_SIZE,
            MemoryRegion::KernelBios | MemoryRegion::Cart1 | MemoryRegion::Cart2 => ROM_BANK_SIZE,
            _ => unreachable!("unsupported graphics browser region"),
        }
    }

    fn change_region(&mut self, region: MemoryRegion) {
        self.region = region;
        self.bank = 0;
        self.start = "0000".to_owned();
        self.pixel_offset = 0;
        self.reverse_x = false;
        self.reverse_y = false;
        self.wrap = false;
        self.wrap_mask = self.bank_size() - 1;
    }

    fn open_blit(&mut self, blit: &DmaBlit) -> Result<(), String> {
        let region = match blit.source.region {
            DmaRegion::Vram => MemoryRegion::Vram,
            DmaRegion::ExtendedRam => MemoryRegion::ExtendedRam,
            DmaRegion::KernelRom => MemoryRegion::KernelBios,
            DmaRegion::CartridgeRom(0) => MemoryRegion::Cart1,
            DmaRegion::CartridgeRom(1) => MemoryRegion::Cart2,
            DmaRegion::CartridgeRom(slot) => {
                return Err(format!("Unsupported cartridge slot {}.", slot + 1));
            }
        };
        self.change_region(region);
        if !blit.source.base.is_multiple_of(self.bank_size()) {
            return Err("The DMA source is not aligned to a graphics bank.".to_owned());
        }
        self.bank = blit.source.base / self.bank_size();
        self.start = format!("{:04X}", blit.source.start);
        self.width = usize::from(blit.width);
        self.height = usize::from(blit.height);
        self.layout = Layout::RowMajor;
        self.auto_stride = false;
        self.stride = blit.source.stride;
        self.pixel_offset = blit.source_x & 3;
        self.reverse_x = blit.reverse_source_x;
        self.reverse_y = blit.reverse_source_y;
        self.wrap = true;
        self.wrap_mask = blit.source.mask;
        Ok(())
    }

    fn start_offset(&self, system: &System) -> Result<usize, String> {
        let size = self.region.len(system);
        if size == 0 {
            return Err(format!("{} is not available.", self.region.label()));
        }
        if self.bank >= size.div_ceil(self.bank_size()) {
            return Err("The selected bank is outside this region.".to_owned());
        }
        let text = self.start.trim();
        let text = text
            .strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))
            .unwrap_or(text);
        let start = usize::from_str_radix(text, 16)
            .map_err(|_| "Enter a hexadecimal offset within the selected bank.".to_owned())?;
        let limit = if self.wrap {
            self.wrap_mask
        } else {
            self.bank_size() - 1
        };
        if start > limit {
            return Err(format!(
                "Start offset must be between 0000 and {limit:04X}."
            ));
        }
        Ok(start)
    }

    fn pixel(&self, system: &System, start: usize, x: usize, y: usize) -> Option<(usize, u8)> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let x = if self.reverse_x {
            -(x as i64)
        } else {
            x as i64
        };
        let y = if self.reverse_y {
            -(y as i64)
        } else {
            y as i64
        };
        let (line, packed) = match self.layout {
            Layout::RowMajor => (y, i64::from(self.pixel_offset) + x),
            Layout::ColumnMajor => (x, i64::from(self.pixel_offset) + y),
        };
        let relative = start as i64 + line * self.stride as i64 + packed.div_euclid(4);
        let relative = if self.wrap {
            relative.rem_euclid((self.wrap_mask + 1) as i64)
        } else {
            relative
        };
        let absolute = (self.bank * self.bank_size()) as i64 + relative;
        let offset = usize::try_from(absolute).ok()?;
        let packed_byte = self.region.read(system, offset)?;
        let shift = 6 - 2 * packed.rem_euclid(4) as u8;
        Some((offset, (packed_byte >> shift) & 3))
    }

    fn step_address(&mut self, system: &System, delta: i32) {
        if let Ok(start) = self.start_offset(system) {
            let limit = if self.wrap {
                self.wrap_mask
            } else {
                self.bank_size() - 1
            };
            let next = (start as i64 + i64::from(delta)).clamp(0, limit as i64) as usize;
            self.start = format!("{next:04X}");
        }
    }

    fn step_width(&mut self, delta: i32) {
        self.width = (self.width as i32 + delta).clamp(1, MAX_DIMENSION as i32) as usize;
    }

    fn update_stride(&mut self) {
        if self.auto_stride {
            let (length, reverse) = match self.layout {
                Layout::ColumnMajor => (self.height, self.reverse_y),
                Layout::RowMajor => (self.width, self.reverse_x),
            };
            let first = i32::from(self.pixel_offset);
            let last = if reverse {
                first - (length as i32 - 1)
            } else {
                first + length as i32 - 1
            };
            self.stride =
                (first.max(last).div_euclid(4) - first.min(last).div_euclid(4) + 1) as usize;
        }
    }
}

struct FrozenCapture {
    frame: GraphicsFrame,
    vram: Box<[u8]>,
    lcdc: u8,
    in_progress: bool,
    revision: u64,
}

pub(crate) struct GraphicsViewer {
    open: bool,
    tab: Tab,
    zoom: usize,
    use_lcd_palette: bool,
    /// The display palette's colours, copied from the system each frame.
    pens: LcdPens,
    /// The palette the cached blit textures were drawn in.
    blit_palette: Option<LcdPens>,
    show_cpu_writes: bool,
    show_dma_writes: bool,
    in_progress: bool,
    frozen: Option<Arc<FrozenCapture>>,
    frame_key: Option<(u64, bool, u64)>,
    selected_blit: Option<usize>,
    embedded_rect: Option<egui::Rect>,
    browser: Browser,
    page_textures: [Option<TextureHandle>; 2],
    browser_texture: Option<TextureHandle>,
    blit_textures: HashMap<usize, TextureHandle>,
    notice: Option<String>,
    error: Option<String>,
}

impl Default for GraphicsViewer {
    fn default() -> Self {
        Self {
            open: false,
            tab: Tab::Pages,
            zoom: 2,
            use_lcd_palette: true,
            pens: PENS,
            blit_palette: None,
            show_cpu_writes: false,
            show_dma_writes: false,
            in_progress: false,
            frozen: None,
            frame_key: None,
            selected_blit: None,
            embedded_rect: None,
            browser: Browser::default(),
            page_textures: [None, None],
            browser_texture: None,
            blit_textures: HashMap::new(),
            notice: None,
            error: None,
        }
    }
}

impl GraphicsViewer {
    pub(crate) fn clear_capture(&mut self) {
        self.frozen = None;
        self.frame_key = None;
        self.selected_blit = None;
        self.blit_textures.clear();
    }

    pub(crate) fn open(&mut self, ctx: &egui::Context) {
        if self.open {
            ctx.send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::Focus);
        }
        self.open = true;
    }

    /// Closes the window and drops its capture and textures; tracing is
    /// switched off on the next `show`.
    pub(crate) fn close(&mut self) {
        self.open = false;
        self.frozen = None;
        self.frame_key = None;
        self.selected_blit = None;
        self.page_textures = [None, None];
        self.browser_texture = None;
        self.blit_textures.clear();
    }

    #[cfg(test)]
    pub(crate) fn browser_texture_id(&self) -> Option<egui::TextureId> {
        self.browser_texture.as_ref().map(TextureHandle::id)
    }

    #[cfg(test)]
    pub(crate) fn browser_cursor(&self) -> (&str, usize) {
        (&self.browser.start, self.browser.width)
    }

    #[cfg(test)]
    pub(crate) fn frozen_vram_byte(&self, offset: usize) -> Option<u8> {
        self.frozen.as_ref()?.vram.get(offset).copied()
    }

    pub(crate) fn blocks_pointer(&self, ctx: &egui::Context) -> bool {
        self.open
            && self.embedded_rect.is_some_and(|rect| {
                ctx.input(|input| {
                    input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| rect.contains(pos))
                })
            })
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, system: &mut System) -> Option<MemoryJump> {
        if !self.open {
            system.set_graphics_tracing(false);
            return None;
        }
        system.set_graphics_tracing(true);
        let mut open = self.open;
        let mut jump = None;
        let mut embedded_rect = None;
        ctx.show_viewport_immediate(
            viewport_id(),
            egui::ViewportBuilder::default()
                .with_title("Graphics Viewer")
                .with_inner_size([1080.0, 760.0]),
            |child_ctx, class| {
                let mut draw = |ui: &mut egui::Ui| {
                    jump = self.ui(ui, system);
                };
                if class == egui::ViewportClass::Embedded {
                    embedded_rect = egui::Window::new("Graphics Viewer")
                        .open(&mut open)
                        .default_size([1080.0, 760.0])
                        .show(child_ctx, &mut draw)
                        .map(|response| response.response.rect);
                } else {
                    if child_ctx.input(|input| input.viewport().close_requested()) {
                        open = false;
                    }
                    egui::CentralPanel::default().show(child_ctx, &mut draw);
                }
            },
        );
        self.open = open;
        self.embedded_rect = embedded_rect;
        if !open {
            system.set_graphics_tracing(false);
            self.close();
            ctx.request_repaint();
        }
        jump
    }

    /// The colours to draw pixels in; `None` for plain grey levels.
    fn palette(&self) -> Option<&LcdPens> {
        self.use_lcd_palette.then_some(&self.pens)
    }

    fn ui(&mut self, ui: &mut egui::Ui, system: &System) -> Option<MemoryJump> {
        self.pens = *system.lcd_pens();
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Pages, "VRAM pages");
            ui.selectable_value(&mut self.tab, Tab::Browser, "Graphics browser");
            ui.selectable_value(&mut self.tab, Tab::Blits, "DMA blit log");
            ui.separator();
            ui.checkbox(&mut self.use_lcd_palette, "LCD palette");
            ui.add(egui::Slider::new(&mut self.zoom, 1..=4).text("Zoom"));
        });

        let trace = system
            .bus()
            .graphics_trace()
            .expect("graphics tracing enabled");
        if self
            .frozen
            .as_ref()
            .is_some_and(|capture| capture.revision != trace.revision())
        {
            self.clear_capture();
            self.notice = Some("Capture cleared after a reset or state load.".to_owned());
        }
        let mut freeze = false;
        let mut resume = false;
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(self.frozen.is_none(), |ui| {
                ui.selectable_value(&mut self.in_progress, false, "Last completed frame");
                ui.selectable_value(&mut self.in_progress, true, "In-progress frame");
            });
            if self.frozen.is_some() {
                resume = ui.button("Resume live").clicked();
            } else {
                freeze = ui.button("Freeze frame").clicked();
            }
        });
        if resume {
            self.frozen = None;
        }
        let (live_frame, live_is_current) = if self.in_progress {
            (trace.current(), true)
        } else if let Some(frame) = trace.completed() {
            (frame, false)
        } else {
            (trace.current(), true)
        };
        if freeze {
            self.frozen = Some(Arc::new(FrozenCapture {
                frame: live_frame.clone(),
                vram: system.bus().vram().to_vec().into_boxed_slice(),
                lcdc: system.bus().reg(regs::LCDC),
                in_progress: live_is_current,
                revision: trace.revision(),
            }));
        }
        let frozen = self.frozen.clone();
        let frame = frozen.as_ref().map_or(live_frame, |capture| &capture.frame);
        let using_current = frozen
            .as_ref()
            .map_or(live_is_current, |capture| capture.in_progress);
        let vram = frozen
            .as_ref()
            .map_or(&system.bus().vram()[..], |capture| &capture.vram[..]);
        let lcdc = frozen
            .as_ref()
            .map_or_else(|| system.bus().reg(regs::LCDC), |capture| capture.lcdc);
        let key = (frame.number, using_current, trace.revision());
        if self.frame_key != Some(key) {
            self.frame_key = Some(key);
            self.selected_blit = None;
            self.blit_textures.clear();
        }
        let palette = self.palette().copied();
        if self.blit_palette != palette {
            self.blit_palette = palette;
            self.blit_textures.clear();
        }
        ui.label(format!(
            "Frame {}{}{}{} · {} DMA transfers",
            frame.number,
            if frozen.is_some() { " (frozen)" } else { "" },
            if using_current && frozen.is_none() {
                " (in progress)"
            } else {
                ""
            },
            if frame.partial {
                " (partial capture)"
            } else {
                ""
            },
            frame.blits.len()
        ));
        if frame.omitted_previews != 0 {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!(
                    "{} blit previews omitted: the frame exceeded the preview memory limit; transfer details and overlays are retained.",
                    frame.omitted_previews
                ),
            );
        }
        if frozen.is_some() {
            ui.weak(
                "VRAM is shown as captured when frozen; the graphics browser reads live memory.",
            );
        }
        if let Some(notice) = &self.notice {
            ui.colored_label(crate::theme::tokens(ui).ok, notice);
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.separator();
        match self.tab {
            Tab::Pages => {
                self.show_pages(ui, vram, lcdc, frame);
                None
            }
            Tab::Browser => self.show_browser(ui, system),
            Tab::Blits => {
                self.show_blits(ui, lcdc, frame);
                None
            }
        }
    }

    fn show_pages(&mut self, ui: &mut egui::Ui, vram: &[u8], lcdc: u8, frame: &GraphicsFrame) {
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.show_dma_writes, "DMA writes");
            ui.checkbox(&mut self.show_cpu_writes, "CPU writes");
            ui.colored_label(Color32::from_rgb(50, 215, 255), "DMA");
            ui.colored_label(Color32::from_rgb(255, 115, 80), "CPU");
            ui.colored_label(Color32::from_rgb(245, 100, 235), "Both");
            for page in 0..2 {
                if ui.button(format!("Save page {page} PNG...")).clicked() {
                    let image = page_image(vram, lcdc, page, Some(&self.pens), None, false, false);
                    self.save_dialog(&image, &format!("vram-page-{page}.png"));
                }
            }
        });
        ui.weak("Select a blit in the DMA log to outline its written destination.");
        let selected = self.selected_blit.and_then(|index| frame.blits.get(index));
        egui::ScrollArea::both().show(ui, |ui| {
            ui.horizontal_top(|ui| {
                for page in 0..2 {
                    ui.vertical(|ui| {
                        let lcd_page = usize::from(lcdc & 0x40 != 0);
                        let label = if lcdc & 0x80 == 0 && lcd_page == page {
                            "Selected by LCD (disabled)"
                        } else if lcd_page == page {
                            "Displayed by LCD"
                        } else {
                            "Off-screen page"
                        };
                        ui.label(format!("VRAM page {page} — {label}"));
                        let image = page_image(
                            vram,
                            lcdc,
                            page,
                            self.palette(),
                            Some(frame),
                            self.show_cpu_writes,
                            self.show_dma_writes,
                        );
                        let texture = self.page_textures[page].get_or_insert_with(|| {
                            ui.ctx().load_texture(
                                format!("graphics-vram-{page}"),
                                image.clone(),
                                TextureOptions::NEAREST,
                            )
                        });
                        texture.set(image, TextureOptions::NEAREST);
                        let size = egui::vec2(
                            (SCREEN_WIDTH * self.zoom) as f32,
                            (SCREEN_HEIGHT * self.zoom) as f32,
                        );
                        let response = ui.image((texture.id(), size));
                        if let Some(bounds) =
                            selected.and_then(|blit| blit.destination_bounds[page])
                        {
                            let rect = egui::Rect::from_min_max(
                                response.rect.min
                                    + egui::vec2(
                                        (bounds.min_x * self.zoom) as f32,
                                        (bounds.min_y * self.zoom) as f32,
                                    ),
                                response.rect.min
                                    + egui::vec2(
                                        ((bounds.max_x + 1) * self.zoom) as f32,
                                        ((bounds.max_y + 1) * self.zoom) as f32,
                                    ),
                            );
                            ui.painter().rect_stroke(
                                rect,
                                0.0,
                                egui::Stroke::new(1.5_f32, Color32::YELLOW),
                                egui::StrokeKind::Inside,
                            );
                        }
                    });
                }
            });
        });
    }

    fn show_browser(&mut self, ui: &mut egui::Ui, system: &System) -> Option<MemoryJump> {
        const REGIONS: [MemoryRegion; 5] = [
            MemoryRegion::Vram,
            MemoryRegion::ExtendedRam,
            MemoryRegion::KernelBios,
            MemoryRegion::Cart1,
            MemoryRegion::Cart2,
        ];
        let old_region = self.browser.region;
        ui.horizontal_wrapped(|ui| {
            ui.label("Region");
            egui::ComboBox::from_id_salt("graphics-region")
                .selected_text(self.browser.region.label())
                .show_ui(ui, |ui| {
                    for region in REGIONS {
                        ui.add_enabled_ui(region.len(system) > 0, |ui| {
                            ui.selectable_value(&mut self.browser.region, region, region.label());
                        });
                    }
                });
            if self.browser.region != old_region {
                self.browser.change_region(self.browser.region);
            }
            let banks = self
                .browser
                .region
                .len(system)
                .div_ceil(self.browser.bank_size());
            ui.label(format!("Bank ({} KiB)", self.browser.bank_size() / 1024));
            let old_bank = self.browser.bank;
            ui.add_enabled(
                banks > 0,
                egui::DragValue::new(&mut self.browser.bank).range(0..=banks.saturating_sub(1)),
            );
            if self.browser.bank != old_bank {
                self.browser.wrap_mask = self.browser.bank_size() - 1;
            }
            ui.label("Start offset (hex)");
            ui.add(
                egui::TextEdit::singleline(&mut self.browser.start)
                    .desired_width(70.0)
                    .font(egui::TextStyle::Monospace),
            );
            if ui.button("Address -").clicked() {
                self.browser.step_address(system, -1);
            }
            if ui.button("Address +").clicked() {
                self.browser.step_address(system, 1);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::DragValue::new(&mut self.browser.width)
                    .range(1..=MAX_DIMENSION)
                    .prefix("Width "),
            );
            ui.add(
                egui::DragValue::new(&mut self.browser.height)
                    .range(1..=MAX_DIMENSION)
                    .prefix("Height "),
            );
            if ui.button("Width -").clicked() {
                self.browser.step_width(-1);
            }
            if ui.button("Width +").clicked() {
                self.browser.step_width(1);
            }
            ui.selectable_value(
                &mut self.browser.layout,
                Layout::ColumnMajor,
                "Column-major",
            );
            ui.selectable_value(&mut self.browser.layout, Layout::RowMajor, "Row-major");
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.browser.auto_stride, "Automatic stride");
            self.browser.update_stride();
            ui.add_enabled(
                !self.browser.auto_stride,
                egui::DragValue::new(&mut self.browser.stride)
                    .range(1..=ROM_BANK_SIZE)
                    .prefix("Stride bytes "),
            );
            ui.add(
                egui::DragValue::new(&mut self.browser.pixel_offset)
                    .range(0..=3)
                    .prefix("First pixel "),
            );
            ui.checkbox(&mut self.browser.reverse_x, "Reverse X");
            ui.checkbox(&mut self.browser.reverse_y, "Reverse Y");
            ui.checkbox(&mut self.browser.wrap, "Wrap at bank");
            if self.browser.wrap {
                ui.label(format!("Wrap: {:X} bytes", self.browser.wrap_mask + 1));
            }
        });
        let focus_image = ui.button("Focus image keys").clicked();
        ui.weak(
            "Click the image to inspect a byte in Memory. With the image focused, Left/Right step the address and Up/Down change width.",
        );
        let start = match self.browser.start_offset(system) {
            Ok(start) => start,
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
                return None;
            }
        };
        let (image, invalid) = browser_image(&self.browser, system, start, self.palette());
        if invalid > 0 {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("{invalid} pixels are outside the available region (shown in red)."),
            );
        }
        if ui
            .add_enabled(invalid == 0, egui::Button::new("Save browser PNG..."))
            .on_disabled_hover_text("Choose an image entirely within the available region.")
            .clicked()
        {
            let (export, _) = browser_image(&self.browser, system, start, Some(&self.pens));
            self.save_dialog(&export, "graphics-browser.png");
        }
        let texture = self.browser_texture.get_or_insert_with(|| {
            ui.ctx()
                .load_texture("graphics-browser", image.clone(), TextureOptions::NEAREST)
        });
        texture.set(image, TextureOptions::NEAREST);
        let texture_id = texture.id();
        let size = egui::vec2(
            (self.browser.width * self.zoom) as f32,
            (self.browser.height * self.zoom) as f32,
        );
        let mut jump = None;
        egui::ScrollArea::both().show(ui, |ui| {
            let response = ui.add(egui::Image::new((texture_id, size)).sense(egui::Sense::click()));
            if focus_image {
                response.request_focus();
                ui.ctx().request_repaint();
            }
            if response.clicked() {
                response.request_focus();
                ui.ctx().request_repaint();
                if let Some(pos) = response
                    .interact_pointer_pos()
                    .filter(|pos| response.rect.contains(*pos))
                {
                    let x = ((pos.x - response.rect.left()) / self.zoom as f32) as usize;
                    let y = ((pos.y - response.rect.top()) / self.zoom as f32) as usize;
                    if let Some((offset, _)) = self.browser.pixel(system, start, x, y) {
                        jump = Some(MemoryJump {
                            region: self.browser.region,
                            offset,
                        });
                    }
                }
            }
            if response.has_focus() {
                ui.memory_mut(|memory| {
                    memory.set_focus_lock_filter(
                        response.id,
                        egui::EventFilter {
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            ..Default::default()
                        },
                    );
                });
                let (left, right, up, down) = ui.input_mut(|input| {
                    (
                        input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft),
                        input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight),
                        input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                        input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                    )
                });
                if left {
                    self.browser.step_address(system, -1);
                }
                if right {
                    self.browser.step_address(system, 1);
                }
                if up {
                    self.browser.step_width(1);
                }
                if down {
                    self.browser.step_width(-1);
                }
                if left || right || up || down {
                    ui.ctx().request_repaint();
                }
            }
        });
        jump
    }

    fn show_blits(&mut self, ui: &mut egui::Ui, lcdc: u8, frame: &GraphicsFrame) {
        ui.weak(
            "Thumbnails show palette-mapped pixels captured at transfer time in DMA coordinates.",
        );
        let selected = self.selected_blit.and_then(|index| frame.blits.get(index));
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    selected.is_some(),
                    egui::Button::new("Open selected source"),
                )
                .clicked()
                && let Some(blit) = selected
            {
                match self.browser.open_blit(blit) {
                    Ok(()) => {
                        self.tab = Tab::Browser;
                        self.error = None;
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            if ui
                .add_enabled(
                    selected.is_some_and(|blit| blit.pixels.is_some()),
                    egui::Button::new("Save selected blit PNG..."),
                )
                .on_disabled_hover_text("Select a blit with a captured preview.")
                .clicked()
                && let Some(blit) = selected
                && let Some(image) = blit_image(blit, lcdc, Some(&self.pens))
            {
                self.save_dialog(&image, "dma-blit.png");
            }
        });
        if frame.blits.is_empty() {
            ui.label("No DMA transfers captured in this frame.");
            return;
        }
        egui::ScrollArea::both().show_rows(ui, 82.0, frame.blits.len(), |ui, rows| {
            ui.set_min_width(1000.0);
            for index in rows {
                let blit = &frame.blits[index];
                ui.horizontal(|ui| {
                    if let Some(image) = blit_image(blit, lcdc, self.palette()) {
                        let texture = self.blit_textures.entry(index).or_insert_with(|| {
                            ui.ctx().load_texture(
                                format!("dma-blit-{index}"),
                                image.clone(),
                                TextureOptions::NEAREST,
                            )
                        });
                        texture.set(image, TextureOptions::NEAREST);
                        let scale =
                            (72.0 / f32::from(blit.width)).min(72.0 / f32::from(blit.height));
                        let size = egui::vec2(
                            f32::from(blit.width) * scale,
                            f32::from(blit.height) * scale,
                        );
                        if ui
                            .add(egui::Image::new((texture.id(), size)).sense(egui::Sense::click()))
                            .clicked()
                        {
                            self.selected_blit = Some(index);
                        }
                    } else {
                        ui.label("No preview");
                    }
                    ui.vertical(|ui| {
                        if ui
                            .selectable_label(
                                self.selected_blit == Some(index),
                                format!(
                                    "#{index}  {}×{}  {} → {}",
                                    blit.width,
                                    blit.height,
                                    surface_label(blit.source),
                                    surface_label(blit.destination)
                                ),
                            )
                            .clicked()
                        {
                            self.selected_blit = Some(index);
                        }
                        ui.monospace(format!(
                            "PC {}  stride {}/{}  palette {:02X} [0..3→{}{}{}{}]  {}",
                            blit.start_pc.map_or_else(
                                || "not captured".to_owned(),
                                |pc| format!("{pc:04X}")
                            ),
                            blit.source.stride,
                            blit.destination.stride,
                            blit.palette,
                            blit.palette & 3,
                            (blit.palette >> 2) & 3,
                            (blit.palette >> 4) & 3,
                            (blit.palette >> 6) & 3,
                            if blit.transparent_zero {
                                "zero transparent"
                            } else {
                                "opaque"
                            }
                        ));
                        ui.monospace(format!(
                            "source ({}, {}) → destination ({}, {}){}{}",
                            blit.source_x,
                            blit.source_y,
                            blit.destination_x,
                            blit.destination_y,
                            if blit.reverse_source_x {
                                "  reverse X"
                            } else {
                                ""
                            },
                            if blit.reverse_source_y {
                                "  reverse Y"
                            } else {
                                ""
                            }
                        ));
                    });
                });
            }
        });
    }

    fn save_dialog(&mut self, image: &ColorImage, name: &str) {
        let Some(mut path) = rfd::FileDialog::new()
            .set_title("Export graphics as PNG")
            .add_filter("PNG image", &["png"])
            .set_file_name(name)
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("png");
        }
        match save_png(&path, image) {
            Ok(()) => {
                self.notice = Some(format!("Saved {}", path.display()));
                self.error = None;
            }
            Err(error) => {
                self.error = Some(format!("Could not save {}: {error}", path.display()));
                self.notice = None;
            }
        }
    }
}

fn surface_label(surface: gc_core::graphics_trace::DmaSurface) -> String {
    let region = match surface.region {
        DmaRegion::Vram => "VRAM".to_owned(),
        DmaRegion::ExtendedRam => "extended RAM".to_owned(),
        DmaRegion::KernelRom => "kernel ROM".to_owned(),
        DmaRegion::CartridgeRom(slot) => format!("cart {}", slot + 1),
    };
    format!("{region} {:05X}", surface.address())
}

fn pixel_colour(value: u8, lcdc: u8, palette: Option<&LcdPens>) -> Color32 {
    match palette {
        Some(pens) => {
            let pen = lcd_palette(lcdc)[usize::from(value)];
            let [r, g, b] = pens[usize::from(pen)];
            Color32::from_rgb(r, g, b)
        }
        None => Color32::from_gray(value * 85),
    }
}

fn overlay_colour(colour: Color32, flags: u8) -> Color32 {
    let overlay = match flags {
        CPU_WRITE => [255, 115, 80],
        DMA_WRITE => [50, 215, 255],
        _ => [245, 100, 235],
    };
    let [r, g, b, _] = colour.to_array();
    Color32::from_rgb(
        ((u16::from(r) + overlay[0]) / 2) as u8,
        ((u16::from(g) + overlay[1]) / 2) as u8,
        ((u16::from(b) + overlay[2]) / 2) as u8,
    )
}

fn page_image(
    vram: &[u8],
    lcdc: u8,
    page: usize,
    palette: Option<&LcdPens>,
    frame: Option<&GraphicsFrame>,
    show_cpu: bool,
    show_dma: bool,
) -> ColorImage {
    let mut image = ColorImage::new([SCREEN_WIDTH, SCREEN_HEIGHT], Color32::BLACK);
    for x in 0..SCREEN_WIDTH {
        for y in 0..SCREEN_HEIGHT {
            let byte = page * VRAM_PAGE_SIZE + x * (SCREEN_HEIGHT / 4) + y / 4;
            let pixel = y % 4;
            let value = (vram[byte] >> (6 - 2 * pixel)) & 3;
            let mut colour = pixel_colour(value, lcdc, palette);
            if let Some(frame) = frame {
                let mask =
                    if show_cpu { CPU_WRITE } else { 0 } | if show_dma { DMA_WRITE } else { 0 };
                let flags = frame
                    .vram_write_flags(byte, pixel)
                    .expect("display pixels are within VRAM")
                    & mask;
                if flags != 0 {
                    colour = overlay_colour(colour, flags);
                }
            }
            image.pixels[y * SCREEN_WIDTH + x] = colour;
        }
    }
    image
}

fn browser_image(
    browser: &Browser,
    system: &System,
    start: usize,
    palette: Option<&LcdPens>,
) -> (ColorImage, usize) {
    let lcdc = system.bus().reg(regs::LCDC);
    let mut image = ColorImage::new(
        [browser.width, browser.height],
        Color32::from_rgb(100, 20, 20),
    );
    let mut invalid = 0;
    for y in 0..browser.height {
        for x in 0..browser.width {
            if let Some((_, value)) = browser.pixel(system, start, x, y) {
                image.pixels[y * browser.width + x] = pixel_colour(value, lcdc, palette);
            } else {
                invalid += 1;
            }
        }
    }
    (image, invalid)
}

fn blit_image(blit: &DmaBlit, lcdc: u8, palette: Option<&LcdPens>) -> Option<ColorImage> {
    let pixels = blit.pixels.as_ref()?;
    let mut image = ColorImage::new(
        [usize::from(blit.width), usize::from(blit.height)],
        Color32::TRANSPARENT,
    );
    for (out, &pixel) in image.pixels.iter_mut().zip(pixels) {
        if pixel != TRANSPARENT_PIXEL {
            *out = pixel_colour(pixel, lcdc, palette);
        }
    }
    Some(image)
}

fn save_png(path: &Path, image: &ColorImage) -> Result<(), String> {
    let file = File::create(path).map_err(|error| error.to_string())?;
    let mut encoder = png::Encoder::new(
        BufWriter::new(file),
        image.size[0] as u32,
        image.size[1] as u32,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    let mut pixels = Vec::with_capacity(image.pixels.len() * 4);
    for colour in &image.pixels {
        pixels.extend_from_slice(&colour.to_array());
    }
    writer
        .write_image_data(&pixels)
        .and_then(|()| writer.finish())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::Cart;
    use gc_core::bios::{Bios, INTERNAL_SIZE, KERNEL_SIZE};
    use gc_core::cpu::Bus;
    use gc_core::graphics_trace::DmaSurface;
    use std::io::BufReader;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn system() -> System {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        System::with_registry(bios, gc_enhance::REGISTRY)
    }

    #[test]
    fn both_vram_pages_decode_in_lcd_order_and_match_the_renderer() {
        let mut system = system();
        system.bus_mut().vram_mut()[0] = 0x1B;
        system.bus_mut().vram_mut()[VRAM_PAGE_SIZE] = 0xE4;
        system.bus_mut().vram_mut()[VRAM_PAGE_SIZE + 7999] = 0x03;
        system.bus_mut().ram_mut()[regs::LCDC as usize] = 0xF0;

        let first = page_image(
            &system.bus().vram()[..],
            0xF0,
            0,
            Some(&PENS),
            None,
            false,
            false,
        );
        let second = page_image(
            &system.bus().vram()[..],
            0xF0,
            1,
            Some(&PENS),
            None,
            false,
            false,
        );
        for y in 0..4 {
            assert_eq!(
                first.pixels[y * SCREEN_WIDTH],
                pixel_colour(y as u8, 0xF0, Some(&PENS))
            );
            assert_eq!(
                second.pixels[y * SCREEN_WIDTH],
                pixel_colour(3 - y as u8, 0xF0, Some(&PENS))
            );
        }
        assert_eq!(
            second.pixels[SCREEN_WIDTH * SCREEN_HEIGHT - 1],
            Color32::BLACK
        );
        system.render();
        for (colour, &pen) in second.pixels.iter().zip(system.framebuffer().iter()) {
            let [r, g, b] = PENS[usize::from(pen)];
            assert_eq!(*colour, Color32::from_rgb(r, g, b));
        }
        let gray = page_image(&system.bus().vram()[..], 0xF0, 1, None, None, false, false);
        assert_eq!(gray.pixels[0], Color32::WHITE);
        assert_eq!(gray.pixels[SCREEN_WIDTH], Color32::from_gray(170));
    }

    #[test]
    fn pixels_follow_the_display_palette() {
        let pens = [[10, 0, 0], [20, 0, 0], [30, 0, 0], [40, 0, 0], [50, 0, 0]];
        // LCDC 0x00 maps values 0..3 to pens 4, 3, 2, 0.
        let colours: Vec<_> = (0..4).map(|v| pixel_colour(v, 0x00, Some(&pens))).collect();
        assert_eq!(
            colours,
            [50, 40, 30, 10].map(|r| Color32::from_rgb(r, 0, 0))
        );
        assert_eq!(pixel_colour(1, 0x00, None), Color32::from_gray(85));
    }

    #[test]
    fn browser_decodes_rom_banks_and_both_packing_orders() {
        let mut system = system();
        system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
        let rom = &mut system.bus_mut().carts_mut()[0].as_mut().unwrap().rom;
        rom[0x40003] = 0x1B;
        rom[0x40005] = 0xE4;
        let mut browser = Browser::default();
        browser.change_region(MemoryRegion::Cart1);
        browser.bank = 0x10;
        browser.start = "0003".to_owned();
        browser.width = 4;
        browser.height = 2;
        browser.layout = Layout::RowMajor;
        browser.auto_stride = false;
        browser.stride = 2;

        let start = browser.start_offset(&system).unwrap();
        let (image, invalid) = browser_image(&browser, &system, start, None);
        assert_eq!(invalid, 0);
        assert_eq!(
            image.pixels,
            [0, 85, 170, 255, 255, 170, 85, 0].map(Color32::from_gray)
        );
        assert_eq!(browser.pixel(&system, start, 3, 0), Some((0x40003, 3)));
        assert_eq!(browser.pixel(&system, start, 0, 1), Some((0x40005, 3)));

        browser.width = 2;
        browser.height = 4;
        browser.layout = Layout::ColumnMajor;
        let (image, invalid) = browser_image(&browser, &system, start, None);
        assert_eq!(invalid, 0);
        assert_eq!(
            image.pixels,
            [0, 255, 85, 170, 170, 85, 255, 0].map(Color32::from_gray)
        );
        assert_eq!(browser.pixel(&system, start, 1, 3), Some((0x40005, 0)));
        browser.start = "4000".to_owned();
        assert!(browser.start_offset(&system).is_err());
        browser.change_region(MemoryRegion::Cart2);
        assert!(browser.start_offset(&system).is_err());
    }

    #[test]
    fn browser_reports_pixels_outside_physical_memory() {
        let system = system();
        let browser = Browser {
            bank: 1,
            start: "1FFF".to_owned(),
            width: 2,
            height: 4,
            ..Browser::default()
        };
        let start = browser.start_offset(&system).unwrap();
        let (image, invalid) = browser_image(&browser, &system, start, Some(&PENS));
        assert_eq!(invalid, 4);
        assert_eq!(browser.pixel(&system, start, 0, 0), Some((0x3FFF, 0)));
        assert_eq!(browser.pixel(&system, start, 1, 0), None);
        assert_eq!(image.pixels[1], Color32::from_rgb(100, 20, 20));
    }

    #[test]
    fn opening_a_blit_preserves_its_alignment_directions_stride_and_bank_wrap() {
        let mut system = system();
        system.insert_cart(1, Cart::from_bytes(&[0; 0x8000]).unwrap());
        let rom = &mut system.bus_mut().carts_mut()[1].as_mut().unwrap().rom;
        rom[0x40000] = 0x1B;
        rom[0x43FFF] = 0x03;
        rom[0x43FC0] = 0xE4;
        rom[0x43FBF] = 0x03;
        let blit = DmaBlit {
            source: DmaSurface {
                region: DmaRegion::CartridgeRom(1),
                base: 0x40000,
                start: 0,
                mask: 0x3FFF,
                stride: 64,
            },
            destination: DmaSurface {
                region: DmaRegion::Vram,
                base: 0,
                start: 0,
                mask: 0x1FFF,
                stride: 40,
            },
            source_x: 1,
            source_y: 0,
            destination_x: 0,
            destination_y: 0,
            width: 4,
            height: 2,
            reverse_source_x: true,
            reverse_source_y: true,
            palette: 0xE4,
            transparent_zero: false,
            start_pc: Some(0x1234),
            pixels: None,
            destination_bounds: [None, None],
        };
        let mut browser = Browser::default();
        browser.open_blit(&blit).unwrap();
        assert_eq!(browser.region, MemoryRegion::Cart2);
        assert_eq!(browser.bank, 0x10);
        let start = browser.start_offset(&system).unwrap();
        assert_eq!(browser.pixel(&system, start, 0, 0), Some((0x40000, 1)));
        assert_eq!(browser.pixel(&system, start, 1, 0), Some((0x40000, 0)));
        assert_eq!(browser.pixel(&system, start, 2, 0), Some((0x43FFF, 3)));
        assert_eq!(browser.pixel(&system, start, 0, 1), Some((0x43FC0, 2)));
        assert_eq!(browser.pixel(&system, start, 2, 1), Some((0x43FBF, 3)));
    }

    #[test]
    fn automatic_stride_accounts_for_unaligned_and_reversed_pixels() {
        let mut browser = Browser {
            layout: Layout::RowMajor,
            width: 4,
            pixel_offset: 3,
            ..Browser::default()
        };
        browser.update_stride();
        assert_eq!(browser.stride, 2);
        browser.reverse_x = true;
        browser.update_stride();
        assert_eq!(browser.stride, 1);
        browser.width = 5;
        browser.update_stride();
        assert_eq!(browser.stride, 2);
    }

    #[test]
    fn write_overlays_distinguish_cpu_and_dma_without_changing_vram() {
        let mut system = system();
        system.bus_mut().bios_mut().internal[0x20..0x27]
            .copy_from_slice(&[0x7A, 0x00, 0x01, 0x39, 0x8A, 0xA0, 0x00]);
        system.bus_mut().vram_mut()[0] = 0x1B;
        system.set_graphics_tracing(true);
        system.step();
        system.step();
        for (reg, value) in [
            (regs::DMDX, 3),
            (regs::DMDY, 0),
            (regs::DMX2, 8),
            (regs::DMVP, 2),
            (regs::DMPL, 0xE4),
            (regs::DMC, 0x81),
        ] {
            system.bus_mut().write(reg, value);
        }
        system.bus_mut().handle_dma();
        let before = system.bus().vram().to_vec();
        let frame = system.bus().graphics_trace().unwrap().current();
        let plain0 = page_image(&before, 0x80, 0, Some(&PENS), None, false, false);
        let cpu0 = page_image(&before, 0x80, 0, Some(&PENS), Some(frame), true, false);
        let dma0 = page_image(&before, 0x80, 0, Some(&PENS), Some(frame), false, true);
        assert_ne!(
            cpu0.pixels[4 * SCREEN_WIDTH],
            plain0.pixels[4 * SCREEN_WIDTH]
        );
        assert_eq!(
            dma0.pixels[4 * SCREEN_WIDTH],
            plain0.pixels[4 * SCREEN_WIDTH]
        );
        assert_eq!(cpu0.pixels[0], plain0.pixels[0]);

        let plain1 = page_image(&before, 0x80, 1, Some(&PENS), None, false, false);
        let dma1 = page_image(&before, 0x80, 1, Some(&PENS), Some(frame), false, true);
        let cpu1 = page_image(&before, 0x80, 1, Some(&PENS), Some(frame), true, false);
        assert_ne!(
            dma1.pixels[8 * SCREEN_WIDTH],
            plain1.pixels[8 * SCREEN_WIDTH]
        );
        assert_eq!(
            cpu1.pixels[8 * SCREEN_WIDTH],
            plain1.pixels[8 * SCREEN_WIDTH]
        );
        assert_eq!(system.bus().vram()[..], before);
    }

    #[test]
    fn png_export_preserves_lcd_colours_dimensions_and_transparency() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "gamecom-graphics-{}-{unique}.png",
            std::process::id()
        ));
        let mut image = ColorImage::new([2, 2], Color32::TRANSPARENT);
        image.pixels[0] = pixel_colour(0, 0x80, Some(&PENS));
        image.pixels[1] = pixel_colour(1, 0x80, Some(&PENS));
        image.pixels[2] = pixel_colour(3, 0x80, Some(&PENS));
        save_png(&path, &image).unwrap();

        let decoder = png::Decoder::new(BufReader::new(File::open(&path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut bytes).unwrap();
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        let expected: Vec<u8> = image
            .pixels
            .iter()
            .flat_map(|colour| colour.to_array())
            .collect();
        assert_eq!(&bytes[..info.buffer_size()], expected);
        std::fs::remove_file(path).unwrap();
        let missing = std::env::temp_dir()
            .join(format!("gamecom-missing-{}-{unique}", std::process::id()))
            .join("image.png");
        assert!(save_png(&missing, &image).is_err());
    }
}
