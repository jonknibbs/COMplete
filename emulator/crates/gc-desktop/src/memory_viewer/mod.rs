//! The memory viewer window: hex view of each memory region, value search,
//! named watches, a VRAM graphics view and a write heat map.
//!
//! It owns its own state ([`MemoryViewer`]) and sees the rest of the app only
//! through a [`MemoryHost`]: the machine, whether it is running, and where
//! per-game files live.

pub(crate) mod heatmap;

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui;
use egui::{ColorImage, TextureHandle, TextureOptions, Vec2};
use gc_core::System;
use gc_core::bus::BankSource;
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

use crate::{game_state_key, settings};

/// What the memory viewer needs from the rest of the app.
pub(crate) struct MemoryHost<'a> {
    pub system: &'a mut Option<System>,
    pub running: bool,
    pub states_dir: &'a Result<PathBuf, String>,
}

pub(crate) fn memory_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("memory_visualizer")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum MemoryRegion {
    #[default]
    Cpu,
    Ram,
    Vram,
    ExtendedRam,
    InternalBios,
    KernelBios,
    Cart1,
    Cart2,
}

impl MemoryRegion {
    const ALL: [Self; 8] = [
        Self::Cpu,
        Self::Ram,
        Self::Vram,
        Self::ExtendedRam,
        Self::InternalBios,
        Self::KernelBios,
        Self::Cart1,
        Self::Cart2,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU-visible address space",
            Self::Ram => "RAM",
            Self::Vram => "VRAM",
            Self::ExtendedRam => "Extended RAM",
            Self::InternalBios => "Internal BIOS",
            Self::KernelBios => "Kernel BIOS",
            Self::Cart1 => "Cartridge slot 1",
            Self::Cart2 => "Cartridge slot 2",
        }
    }

    pub(crate) fn base_address(self) -> usize {
        match self {
            Self::Cpu | Self::Ram => 0x0000,
            Self::InternalBios => 0x1000,
            Self::Vram => 0xA000,
            Self::ExtendedRam => 0xE000,
            Self::KernelBios | Self::Cart1 | Self::Cart2 => 0,
        }
    }

    pub(crate) fn len(self, system: &System) -> usize {
        match self {
            Self::Cpu => 0x1_0000,
            Self::Ram => gc_core::bus::RAM_SIZE,
            Self::Vram => gc_core::bus::VRAM_SIZE,
            Self::ExtendedRam => gc_core::bus::EXT_RAM_SIZE,
            Self::InternalBios => system.bus().bios().internal.len(),
            Self::KernelBios => system.bus().bios().kernel.len(),
            Self::Cart1 => system.bus().carts()[0]
                .as_ref()
                .map_or(0, |cart| cart.rom.len()),
            Self::Cart2 => system.bus().carts()[1]
                .as_ref()
                .map_or(0, |cart| cart.rom.len()),
        }
    }

    pub(crate) fn read(self, system: &System, offset: usize) -> Option<u8> {
        match self {
            Self::Cpu => Some(system.peek(offset as u16)),
            Self::Ram => system.bus().ram().get(offset).copied(),
            Self::Vram => system.bus().vram().get(offset).copied(),
            Self::ExtendedRam => system.bus().ext_ram().get(offset).copied(),
            Self::InternalBios => system.bus().bios().internal.get(offset).copied(),
            Self::KernelBios => system.bus().bios().kernel.get(offset).copied(),
            Self::Cart1 => system.bus().carts()[0]
                .as_ref()
                .and_then(|cart| cart.rom.get(offset))
                .copied(),
            Self::Cart2 => system.bus().carts()[1]
                .as_ref()
                .and_then(|cart| cart.rom.get(offset))
                .copied(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum MemoryTab {
    #[default]
    Hex,
    HeatMap,
    Vram,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum MemorySearchFilter {
    #[default]
    Changed,
    Unchanged,
    Increased,
    Decreased,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum MemoryInterpretation {
    #[default]
    Byte,
    Word,
    Pointer,
}

impl MemorySearchFilter {
    const ALL: [Self; 4] = [
        Self::Changed,
        Self::Unchanged,
        Self::Increased,
        Self::Decreased,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Changed => "Changed",
            Self::Unchanged => "Unchanged",
            Self::Increased => "Increased",
            Self::Decreased => "Decreased",
        }
    }

    pub(crate) fn matches(self, previous: u16, current: u16) -> bool {
        match self {
            Self::Changed => previous != current,
            Self::Unchanged => previous == current,
            Self::Increased => current > previous,
            Self::Decreased => current < previous,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NamedMemoryWatch {
    pub(crate) address: u16,
    pub(crate) name: String,
}

pub(crate) fn memory_value(
    system: &System,
    region: MemoryRegion,
    offset: usize,
    word: bool,
) -> Option<u16> {
    let high = u16::from(region.read(system, offset)?);
    if word {
        Some((high << 8) | u16::from(region.read(system, offset + 1)?))
    } else {
        Some(high)
    }
}

pub(crate) fn find_memory_values(
    system: &System,
    region: MemoryRegion,
    target: u16,
    word: bool,
) -> Vec<(usize, u16)> {
    let len = region.len(system).saturating_sub(usize::from(word));
    (0..len)
        .filter_map(|offset| {
            let value = memory_value(system, region, offset, word)?;
            (value == target).then_some((offset, value))
        })
        .collect()
}

pub(crate) fn narrow_memory_values(
    system: &System,
    region: MemoryRegion,
    word: bool,
    filter: MemorySearchFilter,
    candidates: &mut Vec<(usize, u16)>,
) {
    candidates.retain_mut(|(offset, previous)| {
        let Some(current) = memory_value(system, region, *offset, word) else {
            return false;
        };
        let keep = filter.matches(*previous, current);
        *previous = current;
        keep
    });
}

pub(crate) fn vram_tile_image(
    system: &System,
    page: usize,
    start: usize,
    width: usize,
    height: usize,
    use_lcd_palette: bool,
) -> ColorImage {
    let width = width.clamp(1, SCREEN_WIDTH);
    let height = height.clamp(1, SCREEN_HEIGHT);
    let page_start = (page.min(1)) * 0x2000;
    let page_end = page_start + 0x2000;
    let lcdc = system.bus().reg(gc_core::regs::LCDC);
    let lcd_palette = gc_core::system::lcd_palette(lcdc);
    let grayscale = [0, 85, 170, 255];
    let mut image = ColorImage::new([width, height], egui::Color32::BLACK);
    for x in 0..width {
        for y in 0..height {
            let address = page_start + start + x * 40 + y / 4;
            if address >= page_end {
                continue;
            }
            let packed = system.bus().vram()[address];
            let value = usize::from((packed >> (6 - 2 * (y % 4))) & 3);
            let color = if use_lcd_palette {
                let [r, g, b] = gc_core::system::PENS[lcd_palette[value] as usize];
                egui::Color32::from_rgb(r, g, b)
            } else {
                let shade = grayscale[value];
                egui::Color32::from_gray(shade)
            };
            image.pixels[y * width + x] = color;
        }
    }
    image
}

pub(crate) fn memory_write_address(region: MemoryRegion, offset: usize) -> Option<u16> {
    let address = match region {
        MemoryRegion::Cpu if (0x80..0x400).contains(&offset) => offset,
        MemoryRegion::Cpu if (0xA000..0x1_0000).contains(&offset) => offset,
        MemoryRegion::Ram if (0x80..0x400).contains(&offset) => offset,
        MemoryRegion::Vram if offset < gc_core::bus::VRAM_SIZE => 0xA000 + offset,
        MemoryRegion::ExtendedRam if offset < gc_core::bus::EXT_RAM_SIZE => 0xE000 + offset,
        _ => return None,
    };
    Some(address as u16)
}

pub(crate) fn memory_watch_address(region: MemoryRegion, offset: usize) -> Option<u16> {
    let address = match region {
        MemoryRegion::Cpu if offset <= u16::MAX as usize => offset,
        MemoryRegion::Ram if offset < gc_core::bus::RAM_SIZE => offset,
        MemoryRegion::Vram if offset < gc_core::bus::VRAM_SIZE => 0xA000 + offset,
        MemoryRegion::ExtendedRam if offset < gc_core::bus::EXT_RAM_SIZE => 0xE000 + offset,
        _ => return None,
    };
    Some(address as u16)
}

pub(crate) struct MemoryViewer {
    pub(crate) open: bool,
    pub(crate) region: MemoryRegion,
    pub(crate) address: String,
    pub(crate) start: usize,
    pub(crate) error: Option<String>,
    pub(crate) tab: MemoryTab,
    pub(crate) graph_page: usize,
    pub(crate) graph_start: String,
    pub(crate) graph_width: usize,
    pub(crate) graph_height: usize,
    pub(crate) graph_use_lcd_palette: bool,
    pub(crate) graph_texture: Option<TextureHandle>,
    pub(crate) heatmap: heatmap::HeatMap,
    pub(crate) heatmap_mode: heatmap::HeatMapMode,
    pub(crate) hex_reset_scroll: bool,
    pub(crate) selected_offset: Option<usize>,
    pub(crate) interpretation: MemoryInterpretation,
    pub(crate) edit_value: String,
    pub(crate) pending_edit: Option<(u16, u8)>,
    pub(crate) pending_breakpoint: Option<u16>,
    pub(crate) search_value: String,
    pub(crate) search_word: bool,
    pub(crate) search_filter: MemorySearchFilter,
    pub(crate) search_candidates: Vec<(usize, u16)>,
    pub(crate) pending_search: Option<bool>,
    pub(crate) last_values: HashMap<(MemoryRegion, usize), u8>,
    pub(crate) changed_tick: HashMap<(MemoryRegion, usize), u64>,
    pub(crate) tick: u64,
    pub(crate) watch_name: String,
    pub(crate) watches: Vec<NamedMemoryWatch>,
    pub(crate) watch_game: Option<String>,
    pub(crate) pending_watch: Option<NamedMemoryWatch>,
    pub(crate) pending_watch_remove: Option<usize>,
}

impl Default for MemoryViewer {
    fn default() -> Self {
        Self {
            open: false,
            region: MemoryRegion::default(),
            address: "0000".to_owned(),
            start: 0,
            error: None,
            tab: MemoryTab::Hex,
            graph_page: 0,
            graph_start: "0000".to_owned(),
            graph_width: SCREEN_WIDTH,
            graph_height: SCREEN_HEIGHT,
            graph_use_lcd_palette: true,
            graph_texture: None,
            heatmap: heatmap::HeatMap::default(),
            heatmap_mode: heatmap::HeatMapMode::default(),
            hex_reset_scroll: false,
            selected_offset: None,
            interpretation: MemoryInterpretation::default(),
            edit_value: String::new(),
            pending_edit: None,
            pending_breakpoint: None,
            search_value: String::new(),
            search_word: false,
            search_filter: MemorySearchFilter::default(),
            search_candidates: Vec::new(),
            pending_search: None,
            last_values: HashMap::new(),
            changed_tick: HashMap::new(),
            tick: 0,
            watch_name: String::new(),
            watches: Vec::new(),
            watch_game: None,
            pending_watch: None,
            pending_watch_remove: None,
        }
    }
}

impl MemoryViewer {
    fn watches_path(&self, host: &MemoryHost) -> Result<PathBuf, String> {
        let system = host.system.as_ref().ok_or("Load a BIOS first")?;
        let dir = host.states_dir.as_ref().map_err(Clone::clone)?;
        Ok(dir.join(game_state_key(system)).join("memory-watches.txt"))
    }

    pub(crate) fn load_watches(&mut self, host: &mut MemoryHost) {
        let Some(system) = host.system.as_ref() else {
            return;
        };
        let game = game_state_key(system);
        if self.watch_game.as_deref() == Some(&game) {
            return;
        }
        self.watch_game = Some(game);
        self.watches.clear();
        self.error = None;
        if let Some(system) = &mut *host.system {
            system.set_write_watches(Vec::new());
        }
        let path = match self.watches_path(host) {
            Ok(path) => path,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        match std::fs::read_to_string(&path) {
            Ok(contents) => {
                let mut lines = contents.lines();
                if lines.next() != Some("version=1") {
                    self.error = Some(format!("Invalid memory watch list in {}.", path.display()));
                    return;
                }
                for (line_index, line) in lines.enumerate() {
                    let Some((address, name)) = line.split_once('\t') else {
                        self.error = Some(format!(
                            "Invalid memory watch on line {} in {}.",
                            line_index + 2,
                            path.display()
                        ));
                        self.watches.clear();
                        break;
                    };
                    let Ok(address) = u16::from_str_radix(address, 16) else {
                        self.error = Some(format!(
                            "Invalid address on line {} in {}.",
                            line_index + 2,
                            path.display()
                        ));
                        self.watches.clear();
                        break;
                    };
                    if name.trim().is_empty() {
                        self.error = Some(format!(
                            "Empty watch name on line {} in {}.",
                            line_index + 2,
                            path.display()
                        ));
                        self.watches.clear();
                        break;
                    }
                    self.watches.push(NamedMemoryWatch {
                        address,
                        name: name.to_owned(),
                    });
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                self.error = Some(format!(
                    "Could not read memory watches from {}: {error}",
                    path.display()
                ));
            }
        }
        if let Some(system) = &mut *host.system {
            system.set_write_watches(
                self.watches
                    .iter()
                    .map(|watch| (watch.address, watch.address))
                    .collect(),
            );
        }
    }

    pub(crate) fn save_watches(&self, host: &MemoryHost) -> Result<(), String> {
        let path = self.watches_path(host)?;
        let mut contents = String::from("version=1\n");
        for watch in &self.watches {
            if watch.name.contains(['\n', '\r', '\t']) {
                return Err("Watch names cannot contain tabs or line breaks.".into());
            }
            contents.push_str(&format!("{:04X}\t{}\n", watch.address, watch.name));
        }
        settings::write_atomic(&path, contents.as_bytes()).map_err(|error| {
            format!(
                "Could not save memory watches to {}: {error}",
                path.display()
            )
        })
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, host: &mut MemoryHost) {
        if !self.open {
            return;
        }
        self.load_watches(host);
        let Some(system) = host.system.as_ref() else {
            self.open = false;
            return;
        };

        self.tick = self.tick.wrapping_add(1);
        let mut open = self.open;
        let mut draw = |ui: &mut egui::Ui| {
            ui.horizontal(|ui| {
                ui.label("Region");
                let old_region = self.region;
                egui::ComboBox::from_label("")
                    .selected_text(self.region.label())
                    .show_ui(ui, |ui| {
                        for region in MemoryRegion::ALL {
                            let available = region.len(system) > 0;
                            ui.add_enabled_ui(available, |ui| {
                                ui.selectable_value(&mut self.region, region, region.label());
                            });
                        }
                    });
                if self.region != old_region {
                    self.start = 0;
                    self.address = format!("{:04X}", self.region.base_address());
                    self.selected_offset = None;
                    self.search_candidates.clear();
                    self.error = None;
                }

                ui.label("Address");
                let address = ui.add(
                    egui::TextEdit::singleline(&mut self.address)
                        .desired_width(80.0)
                        .font(egui::TextStyle::Monospace),
                );
                let mut jump = ui.button("Go").clicked();
                if address.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    jump = true;
                }
                if jump {
                    let text = self.address.trim();
                    let text = text
                        .strip_prefix("0x")
                        .or_else(|| text.strip_prefix("0X"))
                        .unwrap_or(text);
                    let parsed = usize::from_str_radix(text, 16);
                    let region = self.region;
                    let size = region.len(system);
                    match parsed {
                        Ok(address) => {
                            let offset = address.checked_sub(region.base_address());
                            if let Some(offset) = offset.filter(|offset| *offset < size) {
                                self.start = offset;
                                self.hex_reset_scroll = true;
                                self.error = None;
                            } else {
                                self.error = Some(format!(
                                    "Address is outside the {} region.",
                                    region.label()
                                ));
                            }
                        }
                        Err(_) => {
                            self.error =
                                Some("Enter a hexadecimal address (for example 2A40).".into());
                        }
                    }
                }
                if self.region == MemoryRegion::Cpu {
                    if ui.small_button("PC").clicked() {
                        self.start = usize::from(system.cpu().pc);
                        self.address = format!("{:04X}", system.cpu().pc);
                        self.hex_reset_scroll = true;
                        self.error = None;
                    }
                    if ui.small_button("SP").clicked() {
                        self.start = usize::from(system.cpu().sp);
                        self.address = format!("{:04X}", system.cpu().sp);
                        self.hex_reset_scroll = true;
                        self.error = None;
                    }
                    if ui.small_button("Regs").clicked() {
                        self.start = 0;
                        self.address = "0000".to_owned();
                        self.hex_reset_scroll = true;
                        self.error = None;
                    }
                }
            });

            if let Some(error) = &self.error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }

            let region = self.region;
            let size = region.len(system);
            if size == 0 {
                ui.label("This region is empty. Insert a cartridge to inspect it.");
                return;
            }
            self.start = self.start.min(size - 1);
            let first_row = self.start / 16;
            let row_count = (size - first_row * 16).div_ceil(16);

            if region == MemoryRegion::Cpu {
                ui.horizontal_wrapped(|ui| {
                    ui.label("MMU banks:");
                    for (index, bank) in system.bus().banks().iter().enumerate() {
                        let source = match bank.source {
                            BankSource::Kernel => "BIOS".to_owned(),
                            BankSource::Cart(slot) => format!("cart {}", slot + 1),
                        };
                        ui.monospace(format!(
                            "{:04X}-{:04X} {} @ {:05X}",
                            0x2000 + index * 0x2000,
                            0x3FFF + index * 0x2000,
                            source,
                            bank.offset
                        ));
                    }
                });
            } else {
                ui.label(format!(
                    "{} bytes  ·  base address {:04X}",
                    size,
                    region.base_address()
                ));
            }

            let previous_tab = self.tab;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, MemoryTab::Hex, "Hex");
                ui.selectable_value(&mut self.tab, MemoryTab::HeatMap, "Heat map");
                ui.selectable_value(&mut self.tab, MemoryTab::Vram, "VRAM pixels");
                ui.selectable_value(&mut self.tab, MemoryTab::Search, "Search");
            });
            if previous_tab == MemoryTab::HeatMap && self.tab != MemoryTab::HeatMap {
                self.heatmap.reset();
            }
            ui.separator();
            match self.tab {
                MemoryTab::Hex => {
                    ui.horizontal(|ui| {
                        ui.monospace("ADDRESS");
                        ui.add_space(18.0);
                        ui.monospace("00 01 02 03 04 05 06 07 08 09 0A 0B 0C 0D 0E 0F");
                        ui.add_space(12.0);
                        ui.monospace("ASCII");
                    });
                    let mut scroll = egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height((ui.available_height() - 115.0).max(40.0));
                    if self.hex_reset_scroll {
                        scroll = scroll.vertical_scroll_offset(0.0);
                        self.hex_reset_scroll = false;
                    }
                    scroll.show_rows(
                        ui,
                        ui.text_style_height(&egui::TextStyle::Monospace) + 4.0,
                        row_count,
                        |ui, rows| {
                            for row in rows {
                                let offset = (first_row + row) * 16;
                                ui.horizontal(|ui| {
                                    ui.monospace(format!("{:04X}", region.base_address() + offset));
                                    for column in 0..16 {
                                        let byte_offset = offset + column;
                                        if let Some(byte) = region.read(system, byte_offset) {
                                            let key = (region, byte_offset);
                                            if let Some(previous) =
                                                self.last_values.insert(key, byte)
                                                && previous != byte
                                            {
                                                self.changed_tick.insert(key, self.tick);
                                            }
                                            let changed =
                                                self.changed_tick.get(&key).is_some_and(|tick| {
                                                    self.tick.saturating_sub(*tick) < 4
                                                });
                                            let selected =
                                                self.selected_offset == Some(byte_offset);
                                            let color = if changed {
                                                egui::Color32::YELLOW
                                            } else {
                                                egui::Color32::from_rgb(130, 210, 220)
                                            };
                                            if ui
                                                .selectable_label(
                                                    selected,
                                                    egui::RichText::new(format!("{byte:02X}"))
                                                        .monospace()
                                                        .color(color),
                                                )
                                                .clicked()
                                            {
                                                self.selected_offset = Some(byte_offset);
                                                self.edit_value = format!("{byte:02X}");
                                            }
                                        } else {
                                            ui.add_sized([20.0, 18.0], egui::Label::new("  "));
                                        }
                                    }
                                    let ascii: String = (0..16)
                                        .map(|column| {
                                            region.read(system, offset + column).map_or(
                                                ' ',
                                                |byte| {
                                                    if byte.is_ascii_graphic() {
                                                        char::from(byte)
                                                    } else {
                                                        '.'
                                                    }
                                                },
                                            )
                                        })
                                        .collect();
                                    ui.monospace(ascii);
                                });
                            }
                        },
                    );

                    ui.separator();
                    if let Some(offset) = self.selected_offset {
                        let address = region.base_address() + offset;
                        ui.horizontal(|ui| {
                            ui.label(format!("Selected {:04X}", address));
                            egui::ComboBox::from_id_salt("memory_interpretation")
                                .selected_text(match self.interpretation {
                                    MemoryInterpretation::Byte => "Byte",
                                    MemoryInterpretation::Word => "Word",
                                    MemoryInterpretation::Pointer => "Pointer",
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut self.interpretation,
                                        MemoryInterpretation::Byte,
                                        "Byte",
                                    );
                                    ui.selectable_value(
                                        &mut self.interpretation,
                                        MemoryInterpretation::Word,
                                        "Word (big-endian)",
                                    );
                                    ui.selectable_value(
                                        &mut self.interpretation,
                                        MemoryInterpretation::Pointer,
                                        "Pointer",
                                    );
                                });
                            let displayed_value = match self.interpretation {
                                MemoryInterpretation::Byte => {
                                    memory_value(system, region, offset, false)
                                        .map_or_else(|| "--".into(), |value| format!("{value:02X}"))
                                }
                                MemoryInterpretation::Word => {
                                    memory_value(system, region, offset, true)
                                        .map_or_else(|| "--".into(), |value| format!("{value:04X}"))
                                }
                                MemoryInterpretation::Pointer => memory_value(
                                    system, region, offset, true,
                                )
                                .map_or_else(|| "--".into(), |value| format!("→ {value:04X}")),
                            };
                            ui.monospace(displayed_value);
                            ui.label("Edit");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.edit_value)
                                    .desired_width(44.0)
                                    .font(egui::TextStyle::Monospace),
                            );
                            let can_edit =
                                !host.running && memory_write_address(region, offset).is_some();
                            let write = ui
                                .add_enabled(can_edit, egui::Button::new("Write"))
                                .on_disabled_hover_text(
                                    "Pause first; ROM, BIOS, and hardware registers are read-only",
                                )
                                .clicked();
                            if write {
                                let Some(address) = memory_write_address(region, offset) else {
                                    self.error = Some("This address is read-only.".into());
                                    return;
                                };
                                match u8::from_str_radix(
                                    self.edit_value
                                        .trim()
                                        .trim_start_matches("0x")
                                        .trim_start_matches("0X"),
                                    16,
                                ) {
                                    Ok(value) => {
                                        self.pending_edit = Some((address, value));
                                    }
                                    Err(error) => {
                                        self.error = Some(format!("Invalid byte value: {error}"));
                                    }
                                }
                            }
                            ui.label("Watch name");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.watch_name)
                                    .desired_width(100.0),
                            );
                            if ui.button("Add write watch").clicked() {
                                if let Some(address) = memory_watch_address(region, offset) {
                                    let name = self.watch_name.trim();
                                    self.pending_watch = Some(NamedMemoryWatch {
                                        address,
                                        name: if name.is_empty() {
                                            format!("Watch {address:04X}")
                                        } else {
                                            name.to_owned()
                                        },
                                    });
                                } else {
                                    self.error =
                                        Some("Write watches require a CPU-visible address.".into());
                                }
                            }
                            if ui.button("Add breakpoint").clicked() {
                                if region == MemoryRegion::Cpu {
                                    self.pending_breakpoint = Some(address as u16);
                                } else {
                                    self.error =
                                        Some("Breakpoints require a CPU-visible address.".into());
                                }
                            }
                        });
                    } else {
                        ui.label("Select a byte to inspect, edit, or add a debugger watch.");
                    }
                    ui.collapsing("Named write watches", |ui| {
                        if self.watches.is_empty() {
                            ui.label("No named watches for this game.");
                        }
                        let mut remove = None;
                        for (index, watch) in self.watches.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.monospace(format!("{:04X}", watch.address));
                                ui.label(&watch.name);
                                ui.monospace(format!("{:02X}", system.peek(watch.address)));
                                if ui.small_button("Remove").clicked() {
                                    remove = Some(index);
                                }
                            });
                        }
                        if let Some(index) = remove {
                            self.pending_watch_remove = Some(index);
                        }
                    });
                }
                MemoryTab::HeatMap => {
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
                    self.heatmap.sample(system, region, start);
                    let byte_count = self.heatmap.len();
                    let rows = byte_count.div_ceil(heatmap::COLUMNS);
                    ui.label(format!(
                        "{:04X}–{:04X}  ·  64 bytes per row  ·  {} recently changed",
                        region.base_address() + start,
                        region.base_address() + start + byte_count - 1,
                        self.heatmap.active_count()
                    ));
                    ui.horizontal_wrapped(|ui| match self.heatmap_mode {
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
                    if self.heatmap_mode == heatmap::HeatMapMode::Changes {
                        if self.heatmap.active_count() == 0 {
                            ui.label(
                                "No changes yet. Run or step the emulator to compare snapshots.",
                            );
                        } else {
                            ui.label("Colors fade as emulation advances; they stay visible while paused.");
                        }
                    }
                    if region == MemoryRegion::Cpu && start < 0xE000 && start + byte_count > 0xA000
                    {
                        ui.label("CPU reads return 00 for write-only VRAM; select the VRAM region to inspect its contents.");
                    }
                    let image = self.heatmap.image(self.heatmap_mode);
                    let texture = self.graph_texture.get_or_insert_with(|| {
                        ui.ctx().load_texture(
                            "memory-heat-map",
                            image.clone(),
                            TextureOptions::NEAREST,
                        )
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
                        let response = ui.add(
                            egui::Image::new((texture.id(), map_size)).sense(egui::Sense::click()),
                        );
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
                        ui.label(
                            "Hover a cell for its address and value; click to inspect it in Hex.",
                        );
                    }
                }
                MemoryTab::Vram => {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.graph_page, 0, "VRAM page 0");
                        ui.selectable_value(&mut self.graph_page, 1, "VRAM page 1");
                        let displayed_page =
                            usize::from(system.bus().reg(gc_core::regs::LCDC) & 0x40 != 0);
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
                        ui.add(
                            egui::Slider::new(&mut self.graph_width, 1..=SCREEN_WIDTH)
                                .text("Width"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.graph_height, 1..=SCREEN_HEIGHT)
                                .text("Height"),
                        );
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
                                egui::Color32::LIGHT_RED,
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
                        ui.ctx().load_texture(
                            "memory-vram-page",
                            image.clone(),
                            TextureOptions::NEAREST,
                        )
                    });
                    texture.set(image, TextureOptions::NEAREST);
                    let scale = (ui.available_width() / self.graph_width as f32)
                        .min(ui.available_height() / self.graph_height as f32)
                        .max(1.0);
                    let size = Vec2::new(
                        self.graph_width as f32 * scale,
                        self.graph_height as f32 * scale,
                    );
                    let response =
                        ui.add(egui::Image::new((texture.id(), size)).sense(egui::Sense::click()));
                    if response.clicked()
                        && let Some(pointer) = response.interact_pointer_pos()
                    {
                        let x = (((pointer.x - response.rect.left()) / response.rect.width())
                            * self.graph_width as f32) as usize;
                        let y = (((pointer.y - response.rect.top()) / response.rect.height())
                            * self.graph_height as f32) as usize;
                        let offset = self.graph_page * 0x2000 + start + x * 40 + y / 4;
                        if offset < (self.graph_page + 1) * 0x2000 {
                            self.region = MemoryRegion::Vram;
                            self.selected_offset = Some(offset);
                            self.start = offset;
                            self.address = format!("{:04X}", 0xA000 + offset);
                            self.edit_value = format!("{:02X}", system.bus().vram()[offset]);
                            self.hex_reset_scroll = true;
                            self.tab = MemoryTab::Hex;
                        }
                    }
                    ui.label(
                        "Click a pixel to inspect its VRAM byte. Decoded as column-major 2-bit pixels.",
                    );
                }
                MemoryTab::Search => {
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
                                    ui.selectable_value(
                                        &mut self.search_filter,
                                        filter,
                                        filter.label(),
                                    );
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
            ui.separator();
            ui.label("Reads are side-effect-free. Editing is available only while paused.");
        };
        ctx.show_viewport_immediate(
            memory_viewport_id(),
            egui::ViewportBuilder::default()
                .with_title("Memory Visualizer")
                .with_inner_size([840.0, 560.0]),
            |child_ctx, class| {
                if class == egui::ViewportClass::Embedded {
                    egui::Window::new("Memory Visualizer")
                        .open(&mut open)
                        .default_size([840.0, 560.0])
                        .show(child_ctx, &mut draw);
                } else {
                    if child_ctx.input(|input| input.viewport().close_requested()) {
                        open = false;
                    }
                    egui::CentralPanel::default().show(child_ctx, &mut draw);
                }
            },
        );
        if !open {
            self.heatmap.reset();
            ctx.request_repaint();
        }
        self.open = open;
        if let Some((address, value)) = self.pending_edit.take() {
            if host.running {
                self.error = Some("Pause emulation before editing memory.".into());
            } else if let Some(system) = &mut *host.system {
                system.poke(address, value);
                self.error = None;
                ctx.request_repaint();
            }
        }
        if let Some(address) = self.pending_breakpoint.take()
            && let Some(system) = &mut *host.system
            && !system.breakpoints().contains(&address)
        {
            system.breakpoints_mut().push(address);
        }
        if let Some(index) = self.pending_watch_remove.take()
            && index < self.watches.len()
        {
            self.watches.remove(index);
            if let Err(error) = self.save_watches(host) {
                self.error = Some(error);
            }
            if let Some(system) = &mut *host.system {
                system.set_write_watches(
                    self.watches
                        .iter()
                        .map(|watch| (watch.address, watch.address))
                        .collect(),
                );
            }
        }
        if let Some(watch) = self.pending_watch.take()
            && !self
                .watches
                .iter()
                .any(|existing| existing.address == watch.address)
        {
            self.watches.push(watch.clone());
            if let Some(system) = &mut *host.system {
                system.add_write_watch((watch.address, watch.address));
            }
            if let Err(error) = self.save_watches(host) {
                self.error = Some(error);
            }
        }
        if let Some(start_search) = self.pending_search.take() {
            let Some(system) = host.system.as_ref() else {
                return;
            };
            let text = self.search_value.trim();
            let text = text
                .strip_prefix("0x")
                .or_else(|| text.strip_prefix("0X"))
                .unwrap_or(text);
            let parsed = u16::from_str_radix(text, 16);
            let max_value = if self.search_word {
                u16::MAX
            } else {
                u8::MAX.into()
            };
            match parsed {
                Ok(target) if target <= max_value => {
                    if start_search {
                        self.search_candidates =
                            find_memory_values(system, self.region, target, self.search_word);
                    } else {
                        narrow_memory_values(
                            system,
                            self.region,
                            self.search_word,
                            self.search_filter,
                            &mut self.search_candidates,
                        );
                    }
                    self.error = None;
                }
                Ok(_) => {
                    self.error = Some(if self.search_word {
                        "A word search value must be between 0000 and FFFF.".into()
                    } else {
                        "A byte search value must be between 00 and FF.".into()
                    });
                }
                Err(error) => self.error = Some(format!("Invalid search value: {error}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::zero_bios;

    #[test]
    fn memory_vram_decode_uses_column_major_pixels_and_palettes() {
        let mut system = System::with_registry(zero_bios(), gc_enhance::REGISTRY);
        system.bus_mut().vram_mut()[0] = 0b00_01_10_11;
        system.bus_mut().vram_mut()[0x2000] = 0b11_10_01_00;

        let lcd = vram_tile_image(&system, 0, 0, 1, 4, true);
        assert_eq!(lcd.size, [1, 4]);
        assert_eq!(lcd.pixels[0], egui::Color32::from_rgb(0xDF, 0xFF, 0x8F));
        assert_eq!(lcd.pixels[1], egui::Color32::from_rgb(0x8F, 0xCF, 0x8F));
        assert_eq!(lcd.pixels[2], egui::Color32::from_rgb(0x6F, 0x8F, 0x4F));
        assert_eq!(lcd.pixels[3], egui::Color32::BLACK);

        let gray = vram_tile_image(&system, 1, 0, 1, 4, false);
        assert_eq!(
            gray.pixels,
            [
                egui::Color32::from_gray(255),
                egui::Color32::from_gray(170),
                egui::Color32::from_gray(85),
                egui::Color32::BLACK
            ]
        );
    }

    #[test]
    fn memory_search_finds_and_narrows_values() {
        let mut system = System::with_registry(zero_bios(), gc_enhance::REGISTRY);
        system.bus_mut().ram_mut()[0x90] = 0x20;
        system.bus_mut().ram_mut()[0x91] = 0x12;
        system.bus_mut().ram_mut()[0x92] = 0x34;

        let mut candidates = find_memory_values(&system, MemoryRegion::Ram, 0x20, false);
        assert_eq!(candidates, [(0x90, 0x20)]);
        system.bus_mut().ram_mut()[0x90] = 0x25;
        narrow_memory_values(
            &system,
            MemoryRegion::Ram,
            false,
            MemorySearchFilter::Changed,
            &mut candidates,
        );
        assert_eq!(candidates, [(0x90, 0x25)]);
        system.bus_mut().ram_mut()[0x90] = 0x30;
        narrow_memory_values(
            &system,
            MemoryRegion::Ram,
            false,
            MemorySearchFilter::Increased,
            &mut candidates,
        );
        assert_eq!(candidates, [(0x90, 0x30)]);

        let words = find_memory_values(&system, MemoryRegion::Ram, 0x1234, true);
        assert_eq!(words, [(0x91, 0x1234)]);
    }

    #[test]
    fn memory_writes_exclude_rom_registers_and_unmapped_regions() {
        assert_eq!(memory_write_address(MemoryRegion::Cpu, 0x30), None);
        assert_eq!(memory_write_address(MemoryRegion::Cpu, 0x80), Some(0x80));
        assert_eq!(memory_write_address(MemoryRegion::Cpu, 0x2000), None);
        assert_eq!(
            memory_write_address(MemoryRegion::Cpu, 0xA000),
            Some(0xA000)
        );
        assert_eq!(memory_write_address(MemoryRegion::Vram, 0), Some(0xA000));
        assert_eq!(
            memory_write_address(MemoryRegion::ExtendedRam, 0x1FFF),
            Some(0xFFFF)
        );
        assert_eq!(memory_write_address(MemoryRegion::Cart1, 0), None);
        assert_eq!(
            memory_watch_address(MemoryRegion::Cpu, 0x2000),
            Some(0x2000)
        );
    }
}
