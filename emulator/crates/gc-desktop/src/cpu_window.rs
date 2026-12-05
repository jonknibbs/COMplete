//! Tools > CPU Profiler: a live view of where the emulated CPU spends its
//! time (see `gc_core::profiler`). Profiling runs only while the window is
//! open.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use eframe::egui;
use gc_core::System;
use gc_core::cpu::disasm;
use gc_core::profiler::{FrameLoad, Key, Loc, RoutineStats, Symbols};

/// Emulated frames between table refreshes.
const REFRESH_FRAMES: u64 = 15;
/// "Last second" looks back this many frames.
const WINDOW_FRAMES: u64 = 60;
const GRAPH_FRAMES: usize = 240;
const ROWS: usize = 20;
const HOT_ROWS: usize = 10;
const RUNNING_COLOUR: egui::Color32 = egui::Color32::from_rgb(90, 140, 220);
const IRQ_COLOUR: egui::Color32 = egui::Color32::from_rgb(230, 150, 60);

/// What the routine table covers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Span {
    #[default]
    LastSecond,
    SinceReset,
}

struct Snapshot {
    frame: u64,
    routines: HashMap<Key, RoutineStats>,
    total: u64,
    idle: u64,
    irq: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    pub(crate) name: String,
    pub(crate) self_pct: f64,
    pub(crate) incl_pct: f64,
    pub(crate) calls: u64,
}

struct HotRow {
    location: String,
    instruction: String,
    routine: String,
    pct: f64,
}

#[derive(Default)]
pub(crate) struct CpuWindow {
    pub(crate) open: bool,
    pub(crate) span: Span,
    symbols: Symbols,
    /// The `.sym` beside the slot 1 cartridge that `symbols` was built with.
    auto_symbols: Option<PathBuf>,
    /// A symbol file the user picked.
    extra_symbols: Option<PathBuf>,
    symbols_dirty: bool,
    symbols_note: String,
    snapshots: VecDeque<Snapshot>,
    pub(crate) rows: Vec<Row>,
    /// Running, interrupt and halted shares of `rows`' span.
    pub(crate) shares: Option<(f64, f64, f64)>,
    hot: Vec<HotRow>,
    frames_seen: u64,
    reset_requested: bool,
    rect: Option<egui::Rect>,
}

impl CpuWindow {
    /// After an emulated frame: keeps profiling on exactly while the window
    /// is open and refreshes the tables now and then.
    pub(crate) fn frame_completed(&mut self, system: &mut System, cart: Option<&Path>) {
        if !self.open {
            if system.profiler().is_some() {
                system.set_profiling(false);
                self.forget();
            }
            return;
        }
        if system.profiler().is_none() {
            system.set_profiling(true);
            self.forget();
        }
        if std::mem::take(&mut self.reset_requested) {
            if let Some(profiler) = system.profiler_mut() {
                profiler.clear();
            }
            self.forget();
        }
        self.refresh_symbols(cart);
        self.frames_seen += 1;
        if self.frames_seen.is_multiple_of(REFRESH_FRAMES) {
            self.refresh(system);
        }
    }

    fn forget(&mut self) {
        self.snapshots.clear();
        self.rows.clear();
        self.hot.clear();
        self.shares = None;
        self.frames_seen = 0;
    }

    fn refresh_symbols(&mut self, cart: Option<&Path>) {
        let auto = cart
            .map(|p| p.with_extension("sym"))
            .filter(|p| p.is_file());
        if auto == self.auto_symbols && !self.symbols_dirty {
            return;
        }
        self.symbols_dirty = false;
        self.auto_symbols = auto;
        self.symbols = Symbols::default();
        let mut loaded = Vec::new();
        let mut errors = Vec::new();
        for path in self.auto_symbols.iter().chain(&self.extra_symbols) {
            match self.symbols.load_file(path) {
                Ok(()) => loaded.push(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                ),
                Err(e) => errors.push(e),
            }
        }
        self.symbols_note = match (loaded.is_empty(), errors.is_empty()) {
            (true, true) => "No symbols: routines show ROM locations".to_owned(),
            (false, true) => format!("Symbols: {}", loaded.join(", ")),
            _ => errors.join("; "),
        };
    }

    pub(crate) fn refresh(&mut self, system: &mut System) {
        let frame = system.frame();
        if self.snapshots.back().is_some_and(|s| s.frame > frame) {
            // Rewound or reset: the window's baseline is from another timeline.
            self.snapshots.clear();
        }
        let Some(profiler) = system.profiler() else {
            return;
        };
        let snap = Snapshot {
            frame,
            routines: profiler.routines(),
            total: profiler.total_cycles(),
            idle: profiler.idle_cycles(),
            irq: profiler.irq_cycles(),
        };
        let mut hot: Vec<(Loc, gc_core::profiler::HotSpot)> =
            profiler.hot_spots().map(|(loc, h)| (loc, *h)).collect();
        while self
            .snapshots
            .front()
            .is_some_and(|s| frame - s.frame > WINDOW_FRAMES)
        {
            self.snapshots.pop_front();
        }
        let base = match self.span {
            Span::LastSecond => self.snapshots.front(),
            Span::SinceReset => None,
        };
        let total = snap.total - base.map_or(0, |b| b.total);
        let pct = |n: u64| 100.0 * n as f64 / total.max(1) as f64;
        if total > 0 {
            let idle = snap.idle - base.map_or(0, |b| b.idle);
            let irq = snap.irq - base.map_or(0, |b| b.irq);
            self.shares = Some((pct(total - idle), pct(irq), pct(idle)));
        }
        let mut rows: Vec<(Key, RoutineStats)> = snap
            .routines
            .iter()
            .map(|(&key, now)| {
                let before = base
                    .and_then(|b| b.routines.get(&key))
                    .copied()
                    .unwrap_or_default();
                (
                    key,
                    RoutineStats {
                        self_cycles: now.self_cycles - before.self_cycles,
                        incl_cycles: now.incl_cycles - before.incl_cycles,
                        calls: now.calls - before.calls,
                    },
                )
            })
            .filter(|(_, r)| r.self_cycles > 0)
            .collect();
        rows.sort_by(|a, b| {
            b.1.self_cycles
                .cmp(&a.1.self_cycles)
                .then(b.1.incl_cycles.cmp(&a.1.incl_cycles))
        });
        self.rows = rows
            .into_iter()
            .take(ROWS)
            .map(|(key, r)| Row {
                name: self.symbols.key(key),
                self_pct: pct(r.self_cycles),
                incl_pct: pct(r.incl_cycles),
                calls: r.calls,
            })
            .collect();
        self.snapshots.push_back(snap);

        hot.sort_by_key(|(_, h)| std::cmp::Reverse(h.cycles));
        hot.truncate(HOT_ROWS);
        let all = system.profiler().map_or(1, |p| p.total_cycles().max(1));
        self.hot = hot
            .into_iter()
            .map(|(loc, h)| HotRow {
                location: format!("{} {:04X}", loc.label(), h.pc),
                instruction: disasm(&system.decode_with_banks(h.pc, h.banks)),
                routine: self
                    .symbols
                    .named(loc)
                    .unwrap_or_else(|| self.symbols.key(h.routine)),
                pct: 100.0 * h.cycles as f64 / all as f64,
            })
            .collect();
    }

    pub(crate) fn blocks_pointer(&self, ctx: &egui::Context) -> bool {
        self.open
            && self.rect.is_some_and(|rect| {
                ctx.input(|input| {
                    input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| rect.contains(pos))
                })
            })
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, system: Option<&System>) {
        if !self.open {
            self.rect = None;
            return;
        }
        let frames: Vec<FrameLoad> = system
            .and_then(System::profiler)
            .map(|p| {
                let skip = p.frames().len().saturating_sub(GRAPH_FRAMES);
                p.frames().iter().skip(skip).copied().collect()
            })
            .unwrap_or_default();
        let mut open = true;
        self.rect = egui::Window::new("CPU Profiler")
            .open(&mut open)
            .default_width(480.0)
            .show(ctx, |ui| self.ui(ui, &frames))
            .map(|response| response.response.rect);
        if !open {
            self.open = false;
            self.rect = None;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frames: &[FrameLoad]) {
        match self.shares {
            Some((running, irq, halted)) => ui.label(format!(
                "Running {running:.1}%  ·  in interrupts {irq:.1}%  ·  halted {halted:.1}%"
            )),
            None => ui.label("Waiting for the machine to run…"),
        };
        load_graph(ui, frames);
        ui.horizontal(|ui| {
            ui.colored_label(RUNNING_COLOUR, "■");
            ui.small("running");
            ui.colored_label(IRQ_COLOUR, "■");
            ui.small("in interrupts");
            ui.small(
                "· one bar per frame; a full bar never halted (a busy-wait loop counts as running)",
            );
        });
        ui.separator();
        ui.horizontal(|ui| {
            let before = self.span;
            ui.radio_value(&mut self.span, Span::LastSecond, "Last second");
            ui.radio_value(&mut self.span, Span::SinceReset, "Since reset");
            if self.span != before {
                self.frames_seen = REFRESH_FRAMES - 1;
            }
            if ui.button("Reset").on_hover_text("Clear every count").clicked() {
                self.reset_requested = true;
            }
            if ui
                .button("Load symbols…")
                .on_hover_text("Name routines from a symbol file (gcs asm writes <cart>.sym, loaded automatically)")
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Symbols", &["sym", "txt"])
                    .pick_file()
            {
                self.extra_symbols = Some(path);
                self.symbols_dirty = true;
            }
        });
        if !self.symbols_note.is_empty() {
            ui.small(&self.symbols_note);
        }
        egui::ScrollArea::vertical()
            .max_height(320.0)
            .id_salt("cpu-routines")
            .show(ui, |ui| {
                egui::Grid::new("cpu-routines-grid")
                    .striped(true)
                    .num_columns(4)
                    .show(ui, |ui| {
                        ui.strong("Self %")
                            .on_hover_text("Cycles in the routine's own code");
                        ui.strong("Incl %")
                            .on_hover_text("Cycles in the routine and what it called");
                        ui.strong("Calls");
                        ui.strong("Routine");
                        ui.end_row();
                        for row in &self.rows {
                            ui.monospace(format!("{:5.1}", row.self_pct));
                            ui.monospace(format!("{:5.1}", row.incl_pct));
                            ui.monospace(row.calls.to_string());
                            ui.monospace(&row.name);
                            ui.end_row();
                        }
                    });
            });
        egui::CollapsingHeader::new("Hot instructions (since reset)")
            .id_salt("cpu-hot")
            .show(ui, |ui| {
                egui::Grid::new("cpu-hot-grid")
                    .striped(true)
                    .num_columns(4)
                    .show(ui, |ui| {
                        for hot in &self.hot {
                            ui.monospace(format!("{:5.1}", hot.pct));
                            ui.monospace(&hot.location);
                            ui.monospace(&hot.instruction);
                            ui.monospace(&hot.routine);
                            ui.end_row();
                        }
                    });
            });
    }
}

/// One bar per frame: running share, with the interrupt share at its foot.
fn load_graph(ui: &mut egui::Ui, frames: &[FrameLoad]) {
    let width = ui.available_width().max(GRAPH_FRAMES as f32);
    let (response, painter) = ui.allocate_painter(egui::vec2(width, 72.0), egui::Sense::hover());
    let rect = response.rect;
    painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
    let bar = rect.width() / GRAPH_FRAMES as f32;
    let start = GRAPH_FRAMES - frames.len().min(GRAPH_FRAMES);
    for (i, frame) in frames.iter().enumerate() {
        let x = rect.left() + (start + i) as f32 * bar;
        let total = frame.total.max(1) as f32;
        let running = rect.height() * frame.running() as f32;
        let irq = rect.height() * frame.irq as f32 / total;
        let column = |height: f32| {
            egui::Rect::from_min_max(
                egui::pos2(x, rect.bottom() - height),
                egui::pos2(x + bar.max(1.0), rect.bottom()),
            )
        };
        painter.rect_filled(column(running), 0.0, RUNNING_COLOUR);
        painter.rect_filled(column(irq.min(running)), 0.0, IRQ_COLOUR);
    }
    if let Some(last) = frames.last() {
        response.on_hover_text(format!(
            "Last frame: running {:.1}%, in interrupts {:.1}%",
            100.0 * last.running(),
            100.0 * last.irq as f64 / last.total.max(1) as f64
        ));
    }
}
