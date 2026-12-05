//! Host-only debug state on the bus: write watches and logs, kernel-read
//! logs, graphics traces, colour provenance and the RAM undo log. None of it
//! is machine state or part of a save state.
//!
//! Everything lives in one [`Probes`] value whose `active` flag is kept in
//! step by its setters, so the bus's read and write paths check one flag
//! however many tools exist. Change a probe only through these methods.

use super::GameComBus;
use crate::graphics_trace::GraphicsTrace;
use crate::provenance::Provenance;
use crate::regs;

/// What a write watchpoint caught.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchHit {
    pub addr: u16,
    pub value: u8,
}

#[derive(Default)]
pub(crate) struct Probes {
    /// Whether any probe below is on; see [`Self::refresh`].
    active: bool,
    /// Write watchpoints (inclusive ranges); the first hit is latched in `watch_hit`.
    watches: Vec<(u16, u16)>,
    watch_hit: Option<WatchHit>,
    /// Every watched write, while logging.
    write_log: Option<Vec<WatchHit>>,
    /// Kernel ROM offset of every CPU read (fetches included) through the
    /// bank windows, while logging.
    kernel_reads: Option<Vec<u32>>,
    pub(super) graphics_trace: Option<GraphicsTrace>,
    /// Colour provenance; allocated only while tracking.
    pub(super) provenance: Option<Box<Provenance>>,
    /// Prior values of general RAM (on-chip `0x80`-`0x3FF` and extended RAM)
    /// written while set (see [`GameComBus::begin_undo`]), so an enhancement
    /// can undo a routine's state changes while keeping what it drew.
    undo_log: Option<Vec<(u16, u8)>>,
    /// Interrupt handlers' writes are not recorded in `undo_log`.
    pub(crate) undo_paused: bool,
}

impl Probes {
    /// Recomputes `active`; every setter that turns a probe on or off calls it.
    fn refresh(&mut self) {
        self.active = !self.watches.is_empty()
            || self.kernel_reads.is_some()
            || self.graphics_trace.is_some()
            || self.provenance.is_some()
            || self.undo_log.is_some();
    }

    /// Whether any probe is on.
    #[inline]
    pub(crate) fn active(&self) -> bool {
        self.active
    }

    pub(crate) fn watches(&self) -> &[(u16, u16)] {
        &self.watches
    }

    pub(crate) fn set_watches(&mut self, ranges: Vec<(u16, u16)>) {
        self.watches = ranges;
        self.refresh();
    }

    pub(crate) fn add_watch(&mut self, range: (u16, u16)) {
        self.watches.push(range);
        self.refresh();
    }

    /// The first watched write not yet taken.
    pub(crate) fn watch_hit(&self) -> Option<WatchHit> {
        self.watch_hit
    }

    pub(crate) fn take_watch_hit(&mut self) -> Option<WatchHit> {
        self.watch_hit.take()
    }

    /// Starts (empty) or stops the log of every watched write.
    pub(crate) fn set_write_log(&mut self, enabled: bool) {
        self.write_log = enabled.then(Vec::new);
    }

    /// Watched writes logged since the last call, oldest first.
    pub(crate) fn take_write_log(&mut self) -> Vec<WatchHit> {
        self.write_log.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Starts (empty) or stops the log of kernel ROM reads.
    pub(crate) fn set_kernel_read_log(&mut self, enabled: bool) {
        self.kernel_reads = enabled.then(Vec::new);
        self.refresh();
    }

    /// Kernel ROM offsets read since the last call, oldest first.
    pub(crate) fn take_kernel_reads(&mut self) -> Vec<u32> {
        self.kernel_reads.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Forgets caught writes; logs and watch ranges stay on.
    pub(crate) fn clear_hits(&mut self) {
        self.watch_hit = None;
        if let Some(log) = &mut self.write_log {
            log.clear();
        }
    }

    pub(crate) fn graphics_trace_mut(&mut self) -> Option<&mut GraphicsTrace> {
        self.graphics_trace.as_mut()
    }

    pub(crate) fn set_graphics_trace(&mut self, trace: Option<GraphicsTrace>) {
        self.graphics_trace = trace;
        self.refresh();
    }

    pub(crate) fn provenance_mut(&mut self) -> Option<&mut Provenance> {
        self.provenance.as_deref_mut()
    }

    pub(crate) fn set_provenance(&mut self, provenance: Option<Box<Provenance>>) {
        self.provenance = provenance;
        self.refresh();
    }
}

impl GameComBus {
    /// Graphics diagnostics are allocated only while explicitly enabled.
    pub fn graphics_trace(&self) -> Option<&GraphicsTrace> {
        self.probes.graphics_trace.as_ref()
    }

    /// Colour provenance, while tracking is enabled.
    pub fn provenance(&self) -> Option<&Provenance> {
        self.probes.provenance.as_deref()
    }

    /// Probe work for a CPU read of `addr`. Called only while a probe is on.
    #[inline]
    pub(super) fn probe_read(&mut self, addr: u16) {
        if let Some(log) = &mut self.probes.kernel_reads
            && (0x2000..=0x9FFF).contains(&addr)
        {
            let bank = self.banks[((addr - 0x2000) >> 13) as usize];
            if bank.source == super::BankSource::Kernel {
                log.push(bank.offset + (addr & 0x1FFF) as u32);
            }
        }
    }

    /// Probe work for a CPU write of `value` to `addr`, before it lands.
    /// Called only while a probe is on.
    #[inline]
    pub(super) fn probe_write(&mut self, addr: u16, value: u8) {
        let probes = &mut self.probes;
        if probes
            .watches
            .iter()
            .any(|&(lo, hi)| (lo..=hi).contains(&addr))
        {
            let hit = WatchHit { addr, value };
            if probes.watch_hit.is_none() {
                probes.watch_hit = Some(hit);
            }
            if let Some(log) = &mut probes.write_log {
                log.push(hit);
            }
        }
        match addr {
            0x0080..=0x03FF => {
                if !probes.undo_paused
                    && let Some(log) = &mut probes.undo_log
                {
                    log.push((addr, self.ram[addr as usize]));
                }
            }
            0xA000..=0xDFFF => {
                let offset = (addr - 0xA000) as usize;
                if let Some(trace) = &mut probes.graphics_trace
                    && trace.in_cpu_step
                {
                    trace.current_mut().mark_cpu_write(offset);
                }
                if let Some(prov) = &mut probes.provenance {
                    prov.mark_cpu_vram(offset);
                }
            }
            0xE000..=0xFFFF => {
                let offset = (addr - 0xE000) as usize;
                if !probes.undo_paused
                    && let Some(log) = &mut probes.undo_log
                {
                    log.push((addr, self.ext_ram[offset]));
                }
                if let Some(prov) = &mut probes.provenance {
                    prov.mark_cpu_ext(offset);
                }
            }
            _ => {}
        }
        if addr == regs::DMC {
            if let Some(trace) = &mut probes.graphics_trace {
                trace.start_pc = None;
                trace.dmc_written = trace.in_cpu_step && value & 0x80 != 0;
            }
            if let Some(prov) = &mut probes.provenance {
                prov.dma_routine = prov.writer;
            }
        }
    }

    /// The undo log as save states keep it: the oldest value of each address
    /// written since [`Self::begin_undo`] (undoing restores exactly these),
    /// in address order. `None` while not recording.
    pub(crate) fn undo_snapshot(&self) -> Option<Vec<(u16, u8)>> {
        let log = self.probes.undo_log.as_ref()?;
        let mut oldest = std::collections::BTreeMap::new();
        for &(addr, old) in log {
            oldest.entry(addr).or_insert(old);
        }
        Some(oldest.into_iter().collect())
    }

    /// Resumes recording from a saved [`Self::undo_snapshot`].
    pub(crate) fn restore_undo(&mut self, log: Option<Vec<(u16, u8)>>) {
        self.probes.undo_log = log;
        self.probes.refresh();
    }

    /// Whether a draw-only call is recording writes to undo.
    pub fn undo_recording(&self) -> bool {
        self.probes.undo_log.is_some()
    }

    /// Starts recording general-RAM writes so they can be undone.
    pub fn begin_undo(&mut self) {
        self.probes.undo_log = Some(Vec::new());
        self.probes.refresh();
    }

    /// Stops recording and keeps every write made since [`Self::begin_undo`].
    pub fn discard_undo(&mut self) {
        self.probes.undo_log = None;
        self.probes.refresh();
    }

    /// Restores every recorded byte (newest first, so the oldest value wins)
    /// and stops recording.
    pub fn undo_writes(&mut self) {
        let Some(log) = self.probes.undo_log.take() else {
            return;
        };
        self.probes.refresh();
        for &(addr, old) in log.iter().rev() {
            match addr {
                0x0080..=0x03FF => self.ram[addr as usize] = old,
                0xE000..=0xFFFF => self.ext_ram[(addr - 0xE000) as usize] = old,
                _ => {}
            }
        }
    }
}
