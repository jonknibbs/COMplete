//! Host-only diagnostics: graphics tracing, colour provenance, the
//! source-blit log and the profiler.

use super::*;

impl System {
    /// Enable or disable host-only DMA and VRAM-write diagnostics.
    pub fn set_graphics_tracing(&mut self, enabled: bool) {
        if enabled {
            if self.machine.bus.graphics_trace().is_none() {
                let partial = self.machine.cycles != vblank_cycle(self.machine.frame);
                let trace = GraphicsTrace::new(self.machine.frame + 1, partial);
                self.machine.bus.probes.set_graphics_trace(Some(trace));
            }
        } else {
            self.machine.bus.probes.set_graphics_trace(None);
        }
    }

    /// Enable or disable host-only colour provenance tracking. Pixels drawn
    /// before tracking starts have unknown origin until they are redrawn.
    pub fn set_colour_tracking(&mut self, enabled: bool) {
        if !enabled {
            self.machine.bus.probes.set_provenance(None);
        } else if self.machine.bus.provenance().is_none() {
            self.machine.bus.probes.set_provenance(Some(Box::default()));
        }
    }

    pub fn colour_tracking(&self) -> bool {
        self.machine.bus.provenance().is_some()
    }

    /// Records every ROM blit for [`Self::take_source_blits`] while colour
    /// tracking is on. Turning tracking off and on again stops the log.
    pub fn set_source_blit_log(&mut self, enabled: bool) {
        if let Some(prov) = self.machine.bus.probes.provenance_mut() {
            match (enabled, prov.blits.is_some()) {
                (true, false) => prov.blits = Some(Vec::new()),
                (false, true) => prov.blits = None,
                _ => {}
            }
        }
    }

    /// ROM blits logged since the last call, oldest first (at most
    /// [`crate::provenance::MAX_LOGGED_BLITS`]).
    pub fn take_source_blits(&mut self) -> Vec<crate::provenance::SourceBlit> {
        self.machine
            .bus
            .probes
            .provenance_mut()
            .and_then(|p| p.blits.as_mut())
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Provenance tags of the presented frame, while tracking.
    pub fn screen_tags(&self) -> Option<&[u32]> {
        self.machine.bus.provenance().map(|p| p.screen())
    }

    /// Installs or removes the colouriser (a colour pack). Installing one
    /// starts tracking; removing it leaves tracking as it was.
    pub fn set_colouriser(&mut self, colouriser: Option<Box<dyn crate::presentation::Colouriser>>) {
        if colouriser.is_some() {
            self.set_colour_tracking(true);
        }
        self.presenter.set_colouriser(colouriser);
    }

    /// Sets the colours plain (uncoloured) frames are presented in, darkest
    /// pen first. Enhancements and colour packs still colour what they claim.
    pub fn set_lcd_pens(&mut self, pens: crate::presentation::LcdPens) {
        self.presenter.set_lcd_pens(pens);
    }

    /// The colours plain frames are presented in.
    pub fn lcd_pens(&self) -> &crate::presentation::LcdPens {
        self.presenter.lcd_pens()
    }

    /// The installed colouriser (`gc_host::colour_pack::installed` gives it
    /// back as a pack).
    pub fn colouriser(&self) -> Option<&dyn crate::presentation::Colouriser> {
        self.presenter.colouriser()
    }

    pub(crate) fn clear_provenance(&mut self) {
        if let Some(prov) = self.machine.bus.probes.provenance_mut() {
            prov.clear();
        }
    }

    /// Writer tag for CPU writes made by the instruction at `pc`.
    pub(super) fn writer_tag_at(&self, pc: u16) -> u32 {
        use crate::provenance::{TAG_UNKNOWN, TagSource, writer_tag};
        match pc {
            0x1000..=0x1FFF => writer_tag(TagSource::Internal, usize::from(pc - 0x1000)),
            0x2000..=0x9FFF => {
                let bank = self.machine.bus.banks[usize::from((pc - 0x2000) >> 13)];
                let offset = bank.offset as usize + usize::from(pc & 0x1FFF);
                match bank.source {
                    BankSource::Kernel => writer_tag(TagSource::Kernel, offset),
                    BankSource::Cart(slot) => writer_tag(TagSource::Cart(slot), offset),
                }
            }
            _ => TAG_UNKNOWN,
        }
    }

    pub(crate) fn clear_graphics_trace(&mut self, partial: bool) {
        if let Some(trace) = self.machine.bus.probes.graphics_trace_mut() {
            trace.reset(self.machine.frame + 1, partial);
        }
    }

    /// Starts (with empty counts) or stops the CPU profiler.
    pub fn set_profiling(&mut self, enabled: bool) {
        if !enabled {
            self.profiler = None;
        } else if self.profiler.is_none() {
            self.profiler = Some(Box::default());
        }
    }

    pub fn profiler(&self) -> Option<&crate::profiler::Profiler> {
        self.profiler.as_deref()
    }

    pub fn profiler_mut(&mut self) -> Option<&mut crate::profiler::Profiler> {
        self.profiler.as_deref_mut()
    }

    /// The machine jumped (reset or state load): the profiler's call stack is stale.
    pub(crate) fn profiler_lost_stack(&mut self) {
        if let Some(profiler) = &mut self.profiler {
            profiler.reset_stack();
        }
    }
}
