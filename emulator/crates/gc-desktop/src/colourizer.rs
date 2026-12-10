//! Tools -> Colourize...: paint colours onto the live game screen and save
//! them as a per-cartridge colour pack (see `docs/colour-pack-plan.md`).
//!
//! Painting a screen pixel assigns a ramp to the artwork pixel it was drawn
//! from (or, optionally, to the routine that drew it), so the colour follows
//! that artwork wherever the game draws it. The sprite-sheet view
//! ([`sheet`]) paints the artwork itself instead.

mod frames;
mod pack_file;
mod sheet;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ColorImage, Sense, TextureHandle, TextureOptions, Vec2};
use gc_core::{SCREEN_HEIGHT, SCREEN_WIDTH, System};
use gc_host::colour_pack::{ColourPack, Origin, PackSource, Ramp, ramp_char};

use crate::settings::{DesktopSettings, write_atomic};

mod canvas;

const DRAFT_INTERVAL: Duration = Duration::from_secs(30);
const MAX_UNDO: usize = 40;
/// Ramps a new pack starts with.
const STARTER_RAMPS: [(&str, [u8; 3]); 8] = [
    ("blue", [50, 100, 220]),
    ("red", [210, 50, 50]),
    ("green", [60, 160, 70]),
    ("yellow", [235, 190, 40]),
    ("skin", [230, 160, 110]),
    ("sky", [120, 180, 250]),
    ("brown", [140, 90, 50]),
    ("grey", [150, 150, 160]),
];

fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("gamecom-colourizer")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Brush,
    Fill,
    Erase,
    Pick,
}

/// What the Colourizer paints on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Screen,
    Sheet,
}

/// Frame number and owner, pack revision, installed state, coverage and
/// BIOS colour flags.
type ScreenKey = (
    u64,
    gc_core::presentation::FrameOwner,
    u64,
    Option<(u64, bool)>,
    bool,
    bool,
);

/// Frame number and installed pack state.
type CoverageKey = (u64, Option<(u64, bool)>);

/// What the main window must do after the colourizer ran.
#[derive(Default)]
pub(crate) struct Outcome {
    pub settings_changed: bool,
    pub toggle_pause: bool,
    pub status: Option<String>,
}

pub(crate) struct Colourizer {
    open: bool,
    embedded_rect: Option<egui::Rect>,
    /// Cartridge (original CRC32, size) the pack belongs to.
    key: Option<(u32, usize)>,
    title: String,
    /// The pack being edited; `None` until a file exists or the first edit.
    pack: Option<ColourPack>,
    path: Option<PathBuf>,
    dirty: bool,
    revision: u64,
    /// Revision installed in the system, and whether it was applied.
    installed: Option<(u64, bool)>,
    last_draft: Instant,
    undo: Vec<Option<ColourPack>>,
    redo: Vec<Option<ColourPack>>,
    stroke_open: bool,
    active_ramp: u8,
    tool: Tool,
    brush: usize,
    /// Which LCD pens (0 dark - 4 light) painting may touch.
    pens: [bool; 5],
    include_writers: bool,
    show_coverage: bool,
    zoom: f32,
    texture: Option<TextureHandle>,
    /// What the screen texture was last built from.
    screen_key: Option<ScreenKey>,
    /// Coverage of the presented frame, by frame number and pack state.
    coverage: Option<(CoverageKey, Option<gc_host::colour_pack::Coverage>)>,
    hover: Option<String>,
    message: Option<String>,
    view: View,
    sheet: sheet::Sheet,
    frames: frames::Frames,
}

impl Default for Colourizer {
    fn default() -> Self {
        Self {
            open: false,
            embedded_rect: None,
            key: None,
            title: String::new(),
            pack: None,
            path: None,
            dirty: false,
            revision: 0,
            installed: None,
            last_draft: Instant::now(),
            undo: Vec::new(),
            redo: Vec::new(),
            stroke_open: false,
            active_ramp: 1,
            tool: Tool::Brush,
            brush: 1,
            pens: [true, true, true, true, false],
            include_writers: false,
            show_coverage: false,
            zoom: 3.0,
            texture: None,
            screen_key: None,
            coverage: None,
            hover: None,
            message: None,
            view: View::Screen,
            sheet: sheet::Sheet::default(),
            frames: frames::Frames::default(),
        }
    }
}

/// The cartridge a pack applies to: slot 1, else slot 2.
fn current_cart(system: &System) -> Option<&gc_core::Cart> {
    system.bus().carts().iter().flatten().next()
}

fn draft_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".draft");
    PathBuf::from(name)
}

fn colour(rgb: [u8; 3]) -> Color32 {
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

impl Colourizer {
    pub(crate) fn open(&mut self, ctx: &egui::Context) {
        if self.open {
            ctx.send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::Focus);
        }
        self.open = true;
    }

    #[cfg(test)]
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    #[cfg(test)]
    pub(crate) fn close(&mut self) {
        self.open = false;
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

    /// Keeps the loaded pack in step with the inserted cartridge and the
    /// settings, and installs it in `system`. Call once per UI update.
    pub(crate) fn sync(
        &mut self,
        system: &mut System,
        settings: &DesktopSettings,
        settings_path: Option<&Path>,
    ) {
        let cart = current_cart(system);
        let key = cart.map(|c| (c.original_crc, c.file_size));
        if key != self.key {
            self.write_draft();
            let title = cart
                .map(|c| c.title().trim().to_owned())
                .unwrap_or_default();
            self.load_for(key, title, settings, settings_path);
        }
        let apply = match self.key {
            Some((crc, _)) => settings.colour_packs && settings.colour_pack_enabled(crc),
            None => false,
        } && self.pack.is_some();
        let state = (self.revision, apply);
        // A new System (BIOS change) has no pack even if we installed one.
        let lost = apply && gc_host::colour_pack::installed(system).is_none();
        if self.installed != Some(state) || lost {
            gc_host::colour_pack::install(system, if apply { self.pack.clone() } else { None });
            self.installed = Some(state);
        }
        system.set_colour_tracking(apply || self.open);
        system.set_source_blit_log(self.open);
        if self.open {
            self.record_blits(system);
        }
        if self.dirty && self.last_draft.elapsed() >= DRAFT_INTERVAL {
            self.write_draft();
        }
    }

    fn load_for(
        &mut self,
        key: Option<(u32, usize)>,
        title: String,
        settings: &DesktopSettings,
        settings_path: Option<&Path>,
    ) {
        self.key = key;
        self.title = title;
        self.pack = None;
        self.path = None;
        self.dirty = false;
        self.undo.clear();
        self.redo.clear();
        self.message = None;
        self.active_ramp = 1;
        self.revision += 1;
        self.frames.forget();
        let (Some((crc, size)), Some(settings_path)) = (key, settings_path) else {
            return;
        };
        let path = settings.colour_pack_file(settings_path, crc);
        self.path = Some(path.clone());
        let draft = draft_path(&path);
        let mut notes = Vec::new();
        if draft.exists() {
            match read_pack(&draft, crc, size) {
                Ok(Some(pack)) => {
                    self.active_ramp = pack.ramps().next().map_or(1, |(i, _)| i);
                    self.pack = Some(pack);
                    self.dirty = true;
                    self.message = Some(format!(
                        "Recovered unsaved edits from {}; Save keeps them, Revert discards them",
                        draft.display()
                    ));
                    return;
                }
                // A draft that will not load must neither hide the saved pack
                // nor be overwritten by the next draft: move it aside.
                Ok(None) => {}
                Err(error) => {
                    let bad = draft.with_extension("draft.bad");
                    let kept = std::fs::rename(&draft, &bad)
                        .map_or_else(|e| format!(" (could not move it aside: {e})"), |()| {
                            format!("; kept as {}", bad.display())
                        });
                    notes.push(format!("{error}{kept}"));
                }
            }
        }
        match read_pack(&path, crc, self.key.map_or(0, |(_, size)| size)) {
            Ok(Some(pack)) => {
                self.active_ramp = pack.ramps().next().map_or(1, |(i, _)| i);
                self.pack = Some(pack);
            }
            Ok(None) => {}
            Err(error) => notes.push(error),
        }
        if !notes.is_empty() {
            self.message = Some(notes.join("; "));
        }
    }

    fn write_draft(&mut self) {
        self.last_draft = Instant::now();
        if !self.dirty {
            return;
        }
        if let (Some(pack), Some(path)) = (&self.pack, &self.path)
            && let Err(error) = write_atomic(&draft_path(path), pack.to_text().as_bytes())
        {
            self.message = Some(format!("Could not write draft: {error}"));
        }
    }

    fn remove_draft(&self) {
        if let Some(path) = &self.path {
            let _ = std::fs::remove_file(draft_path(path));
        }
    }

    fn save_to(&mut self, path: &Path) -> Result<(), String> {
        let pack = self.pack.as_ref().ok_or("Nothing to save yet")?;
        write_atomic(path, pack.to_text().as_bytes())
            .map_err(|error| format!("Could not save {}: {error}", path.display()))?;
        self.remove_draft();
        self.path = Some(path.to_owned());
        self.dirty = false;
        Ok(())
    }

    fn revert(&mut self, settings: &DesktopSettings, settings_path: Option<&Path>) {
        self.remove_draft();
        self.dirty = false;
        let title = std::mem::take(&mut self.title);
        self.load_for(self.key, title, settings, settings_path);
    }

    /// The pack, created with starter ramps on first use.
    fn pack_mut(&mut self, system: &System) -> Option<&mut ColourPack> {
        if self.pack.is_none() {
            let cart = current_cart(system)?;
            let mut pack = ColourPack::for_cart(cart);
            for (index, (name, base)) in STARTER_RAMPS.iter().enumerate() {
                pack.set_ramp(index as u8 + 1, Ramp::from_base(name, *base))
                    .expect("starter ramp indices are valid");
            }
            self.pack = Some(pack);
        }
        self.pack.as_mut()
    }

    fn begin_edit(&mut self) {
        self.undo.push(self.pack.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn changed(&mut self, system: &mut System) {
        self.dirty = true;
        self.revision += 1;
        // Show the edit on the very next presented frame.
        if self.installed.is_some_and(|(_, apply)| apply) {
            gc_host::colour_pack::install(system, self.pack.clone());
            self.installed = Some((self.revision, true));
        }
    }

    fn undo(&mut self, system: &mut System) {
        if let Some(previous) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.pack, previous));
            self.changed(system);
        }
    }

    fn redo(&mut self, system: &mut System) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.pack, next));
            self.changed(system);
        }
    }

    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        system: &mut System,
        settings: &mut DesktopSettings,
        settings_path: Option<&Path>,
        running: bool,
    ) -> Outcome {
        let mut outcome = Outcome::default();
        if !self.open {
            return outcome;
        }
        let mut open = self.open;
        let mut embedded_rect = None;
        ctx.show_viewport_immediate(
            viewport_id(),
            egui::ViewportBuilder::default()
                .with_title("Colourizer")
                .with_inner_size([1000.0, 720.0]),
            |child_ctx, class| {
                let mut draw = |ui: &mut egui::Ui| {
                    self.ui(ui, system, settings, settings_path, running, &mut outcome);
                };
                if class == egui::ViewportClass::Embedded {
                    embedded_rect = egui::Window::new("Colourizer")
                        .open(&mut open)
                        .default_size([1000.0, 720.0])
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
            self.texture = None;
            self.sheet.texture = None;
            self.write_draft();
            ctx.request_repaint();
        }
        outcome
    }

    fn ui(
        &mut self,
        ui: &mut egui::Ui,
        system: &mut System,
        settings: &mut DesktopSettings,
        settings_path: Option<&Path>,
        running: bool,
        outcome: &mut Outcome,
    ) {
        let Some((crc, _)) = self.key else {
            ui.label("Insert a cartridge to colourize it.");
            return;
        };
        self.header(ui, system, settings, settings_path, crc, running, outcome);
        ui.separator();
        egui::SidePanel::left("colourizer-ramps")
            .resizable(true)
            .default_width(260.0)
            .show_inside(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.ramp_panel(ui, system);
                    ui.separator();
                    self.writer_panel(ui, system);
                });
            });
        egui::SidePanel::right("colourizer-frames")
            .resizable(true)
            .default_width(300.0)
            .show_inside(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.frames_panel(ui, system));
            });
        egui::CentralPanel::default().show_inside(ui, |ui| {
            self.tool_bar(ui, system);
            match self.view {
                View::Screen => self.screen(ui, system, settings.bios_colour),
                View::Sheet => self.sheet_view(ui, system),
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn header(
        &mut self,
        ui: &mut egui::Ui,
        system: &mut System,
        settings: &mut DesktopSettings,
        settings_path: Option<&Path>,
        crc: u32,
        running: bool,
        outcome: &mut Outcome,
    ) {
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} ({crc:08X})", self.title));
            let path = self
                .path
                .as_ref()
                .map_or("not saved".to_owned(), |p| p.display().to_string());
            ui.label(format!(
                "Pack: {path}{}",
                if self.dirty { "  [*]" } else { "" }
            ));
        });
        ui.horizontal_wrapped(|ui| {
            let mut enabled = settings.colour_pack_enabled(crc);
            if ui
                .checkbox(&mut enabled, "Colourize this cartridge")
                .on_hover_text(
                    "Saved in the desktop settings and used every time this cartridge runs",
                )
                .changed()
            {
                settings.set_colour_pack_enabled(crc, enabled);
                outcome.settings_changed = true;
            }
            if !settings.colour_packs {
                ui.colored_label(ui.visuals().warn_fg_color, "Video > Colour packs is off");
            }
            ui.separator();
            self.file_buttons(ui, settings, settings_path, crc, outcome);
            ui.separator();
            if ui
                .button(if running { "Pause game" } else { "Resume game" })
                .on_hover_text("Pausing gives a still frame to paint on")
                .clicked()
            {
                outcome.toggle_pause = true;
            }
            if ui
                .add_enabled(!self.undo.is_empty(), egui::Button::new("Undo"))
                .clicked()
            {
                self.undo(system);
            }
            if ui
                .add_enabled(!self.redo.is_empty(), egui::Button::new("Redo"))
                .clicked()
            {
                self.redo(system);
            }
        });
        if let Some(message) = &self.message {
            ui.label(message);
        }
    }

    fn ramp_panel(&mut self, ui: &mut egui::Ui, system: &mut System) {
        ui.heading("Colours");
        ui.label("Each colour set has five shades, darkest to lightest, matching the LCD.");
        let Some(pack) = self.pack.as_ref() else {
            ui.label("Paint on the screen to create this cartridge's pack with starter colours.");
            if ui.button("Create pack").clicked() && self.pack_mut(system).is_some() {
                self.changed(system);
            }
            return;
        };
        let mut select = None;
        for (index, ramp) in pack.ramps() {
            ui.horizontal(|ui| {
                let selected = index == self.active_ramp;
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(80.0, 16.0), Sense::click());
                for (i, rgb) in ramp.colours.iter().enumerate() {
                    let mut cell = rect;
                    cell.min.x = rect.min.x + rect.width() * i as f32 / 5.0;
                    cell.max.x = rect.min.x + rect.width() * (i + 1) as f32 / 5.0;
                    ui.painter().rect_filled(cell, 0.0, colour(*rgb));
                }
                if selected {
                    ui.painter().rect_stroke(
                        rect.expand(2.0),
                        2.0,
                        egui::Stroke::new(2.0_f32, Color32::WHITE),
                        egui::StrokeKind::Outside,
                    );
                }
                let label = format!("{} {}", ramp_char(index), ramp.name);
                if response.clicked() || ui.selectable_label(selected, label).clicked() {
                    select = Some(index);
                }
            });
        }
        if let Some(index) = select {
            self.active_ramp = index;
        }
        ui.horizontal(|ui| {
            if ui.button("+ New colour").clicked() {
                self.begin_edit();
                let pack = self.pack.as_mut().expect("pack exists");
                if let Some(index) = pack.free_ramp() {
                    let base = STARTER_RAMPS[usize::from(index) % STARTER_RAMPS.len()].1;
                    pack.set_ramp(index, Ramp::from_base("new", base))
                        .expect("free index is valid");
                    self.active_ramp = index;
                    self.changed(system);
                }
            }
        });
        ui.separator();
        self.ramp_editor(ui, system);
    }

    fn ramp_editor(&mut self, ui: &mut egui::Ui, system: &mut System) {
        let index = self.active_ramp;
        let Some(original) = self.pack.as_ref().and_then(|p| p.ramp(index)).cloned() else {
            return;
        };
        let (pixels, writers) = self.pack.as_ref().map_or((0, 0), |p| p.ramp_usage(index));
        ui.strong(format!("Edit colour {}", ramp_char(index)));
        let mut ramp = original.clone();
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut ramp.name);
        });
        ui.horizontal(|ui| {
            ui.label("Shades");
            for rgb in &mut ramp.colours {
                egui::color_picker::color_edit_button_srgb(ui, rgb);
            }
        });
        ui.horizontal(|ui| {
            let mut base = ramp.colours[2];
            ui.label("From one colour");
            if egui::color_picker::color_edit_button_srgb(ui, &mut base).changed() {
                let name = ramp.name.clone();
                ramp = Ramp::from_base(&name, base);
            }
        });
        ui.label(format!(
            "Used by {pixels} artwork pixels and {writers} routines"
        ));
        let delete = ui
            .button("Delete colour")
            .on_hover_text("Also removes everything painted with it")
            .clicked();
        if delete {
            self.begin_edit();
            if let Some(pack) = &mut self.pack {
                pack.remove_ramp(index);
                self.active_ramp = pack.ramps().next().map_or(1, |(i, _)| i);
            }
            self.changed(system);
        } else if ramp != original {
            // Colour edits are continuous drags; one undo step per drag start.
            if !self.stroke_open {
                self.begin_edit();
                self.stroke_open = true;
            }
            if let Some(pack) = &mut self.pack {
                pack.set_ramp(index, ramp).expect("existing index is valid");
            }
            self.changed(system);
        } else if !ui.ctx().input(|i| i.pointer.any_down()) {
            self.stroke_open = false;
        }
    }

    fn writer_panel(&mut self, ui: &mut egui::Ui, system: &mut System) {
        let rules = self
            .pack
            .as_ref()
            .map(ColourPack::writers)
            .unwrap_or_default();
        ui.heading("Routine rules");
        ui.label(
            "Pixels the CPU draws (text, HUD digits) can be coloured by the routine that drew \
             them. Enable \"Paint CPU-drawn pixels\" to add rules.",
        );
        let mut remove = None;
        for (source, offset, ramp) in rules {
            ui.horizontal(|ui| {
                ui.label(format!("{source:?} {offset:06X} -> {}", ramp_char(ramp)).to_lowercase());
                if ui.small_button("x").clicked() {
                    remove = Some((source, offset));
                }
            });
        }
        if let Some((source, offset)) = remove {
            self.begin_edit();
            if let Some(pack) = &mut self.pack {
                pack.set_writer(source, offset, None);
            }
            self.changed(system);
        }
    }

    fn tool_bar(&mut self, ui: &mut egui::Ui, system: &System) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Paint on:");
            ui.selectable_value(&mut self.view, View::Screen, "Screen")
                .on_hover_text("Paint what the game is showing");
            ui.selectable_value(&mut self.view, View::Sheet, "Sprite sheet")
                .on_hover_text("Paint the cartridge's artwork directly, bank by bank");
        });
        if self.view == View::Sheet {
            self.sheet_controls(ui, system);
        }
        ui.horizontal_wrapped(|ui| {
            for (tool, label, hint) in [
                (Tool::Brush, "Brush", "Paint the artwork under the cursor"),
                (
                    Tool::Fill,
                    "Fill",
                    "Paint the connected area of allowed shades",
                ),
                (
                    Tool::Erase,
                    "Erase",
                    "Remove colour from the artwork under the cursor",
                ),
                (
                    Tool::Pick,
                    "Pick",
                    "Select the colour of the artwork under the cursor",
                ),
            ] {
                ui.selectable_value(&mut self.tool, tool, label)
                    .on_hover_text(hint);
            }
            ui.separator();
            ui.label("Size");
            for size in [1, 3, 5, 9] {
                ui.selectable_value(&mut self.brush, size, size.to_string());
            }
            ui.selectable_value(&mut self.brush, frames::SPRITE, "Sprite")
                .on_hover_text(
                    "Brush and Erase work on the whole sprite frame under the cursor; \
                     its animation frames appear under Sprite frames",
                );
            if self.view == View::Screen {
                ui.separator();
                ui.label("Zoom");
                ui.add(egui::Slider::new(&mut self.zoom, 1.0..=6.0).step_by(1.0));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Paint shades:");
            let names = ["darkest", "dark", "mid", "light", "lightest"];
            for (pen, name) in names.iter().enumerate() {
                ui.checkbox(&mut self.pens[pen], *name);
            }
            ui.separator();
            if self.view == View::Screen {
                ui.checkbox(&mut self.include_writers, "Paint CPU-drawn pixels")
                    .on_hover_text(
                        "Colours everything the drawing routine draws, e.g. all HUD text",
                    );
            }
            ui.checkbox(&mut self.show_coverage, "Show uncoloured")
                .on_hover_text("Magenta: known artwork not yet coloured. Grey: unknown origin.");
        });
        let key = (system.frame(), self.installed);
        let coverage = match self.coverage {
            Some((built, coverage)) if built == key => coverage,
            _ => {
                let coverage = gc_host::colour_pack::coverage(system);
                self.coverage = Some((key, coverage));
                coverage
            }
        };
        if let Some(coverage) = coverage {
            let total = (SCREEN_WIDTH * SCREEN_HEIGHT) as f32 / 100.0;
            ui.label(format!(
                "This frame: {:.0}% coloured, {:.0}% not yet coloured, {:.0}% unknown origin",
                coverage.coloured as f32 / total,
                coverage.uncoloured as f32 / total,
                coverage.unknown as f32 / total
            ));
        }
    }

    /// Saves pending edits to the draft file, e.g. on exit.
    pub(crate) fn flush_draft(&mut self) {
        self.write_draft();
    }
}

/// Indices of a `width` x `height` grid 4-connected to `start` for which
/// `allowed` holds (empty if `start` itself is not allowed).
fn flood(width: usize, height: usize, start: usize, allowed: impl Fn(usize) -> bool) -> Vec<usize> {
    if !allowed(start) {
        return Vec::new();
    }
    let mut seen = vec![false; width * height];
    let mut stack = vec![start];
    let mut out = Vec::new();
    seen[start] = true;
    while let Some(i) = stack.pop() {
        out.push(i);
        let (px, py) = (i % width, i / width);
        let mut visit = |j: usize| {
            if !seen[j] && allowed(j) {
                seen[j] = true;
                stack.push(j);
            }
        };
        if px > 0 {
            visit(i - 1);
        }
        if px + 1 < width {
            visit(i + 1);
        }
        if py > 0 {
            visit(i - width);
        }
        if py + 1 < height {
            visit(i + width);
        }
    }
    out
}

/// Reads a pack file for the cart `(crc, size)`: `Ok(None)` when there is no
/// file, `Err` when it cannot be read, does not parse or is for another cart.
fn read_pack(path: &Path, crc: u32, size: usize) -> Result<Option<ColourPack>, String> {
    let pack = match ColourPack::read_file(path) {
        Ok(pack) => pack,
        Err(gc_core::file::ReadError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    if pack.cart_crc != crc || pack.cart_size != size {
        return Err(format!(
            "{} is for cartridge {:08X} ({:X} bytes), not {crc:08X} ({size:X} bytes); not loaded",
            path.display(),
            pack.cart_crc,
            pack.cart_size
        ));
    }
    Ok(Some(pack))
}

#[cfg(test)]
mod tests;
