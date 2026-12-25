//! The enhancements a [`System`](crate::System) runs: built from its registry
//! for the inserted carts' patches, kept across cart and patch changes, saved
//! and restored with save states, and finishing a render after their patch is
//! switched off. [`System`](crate::System) owns one [`Enhancements`] and calls
//! into it; this keeps the lifecycle out of the machine itself.

use crate::bus::{GameComBus, InputMap};
use crate::cpu::{Cpu, StepInfo};
use crate::enhance::{
    Enhancement, PresentCtx, Registry, Request, StateSection, StepAction, StepCtx, VblankCtx,
};

/// The id and cart slot an enhancement was built for.
type EnhancementKey = (&'static str, Option<usize>);

/// Section tag prefix for an enhancement finishing a render after its patch
/// was switched off: `retiring:<slot or ->:<id>`.
const RETIRING_PREFIX: &str = "retiring:";

fn retiring_tag((id, slot): EnhancementKey) -> String {
    match slot {
        Some(slot) => format!("{RETIRING_PREFIX}{slot}:{id}"),
        None => format!("{RETIRING_PREFIX}-:{id}"),
    }
}

/// The key a `retiring:` section was saved for, if `tag` is one and names a
/// known id.
fn parse_retiring_tag(tag: &str, ids: &[&'static str]) -> Option<EnhancementKey> {
    let (slot, id) = tag.strip_prefix(RETIRING_PREFIX)?.split_once(':')?;
    let slot = match slot {
        "-" => None,
        slot => Some(slot.parse().ok()?),
    };
    let id = ids.iter().copied().find(|&known| known == id)?;
    Some((id, slot))
}

pub(crate) struct Enhancements {
    /// Builds the enhancements; [`Registry::NONE`] unless the system was made
    /// with [`System::with_registry`](crate::System::with_registry).
    registry: Registry,
    /// Always-on enhancements, then those the inserted carts' patches request,
    /// built by `registry`. Rebuilt by [`Self::refresh`].
    active: Vec<Box<dyn Enhancement>>,
    /// `(id, slot)` each entry of `active` was built for.
    keys: Vec<EnhancementKey>,
    /// Enhancements no longer wanted that are finishing a render (see
    /// [`Enhancement::detach`]); their step hooks still run.
    retiring: Vec<(EnhancementKey, Box<dyn Enhancement>)>,
    /// Whether any enhancement (or a retiring one) uses the CPU-step hooks,
    /// and which of `active` do.
    cpu_hooks: bool,
    cpu_hook_indices: Vec<usize>,
}

impl Enhancements {
    pub(crate) fn new(registry: Registry) -> Self {
        Enhancements {
            registry,
            active: Vec::new(),
            keys: Vec::new(),
            retiring: Vec::new(),
            cpu_hooks: false,
            cpu_hook_indices: Vec::new(),
        }
    }

    /// What builds the enhancements.
    pub(crate) fn registry(&self) -> Registry {
        self.registry
    }

    /// The enhancements currently built and active.
    pub(crate) fn active(&self) -> &[Box<dyn Enhancement>] {
        &self.active
    }

    /// Whether the step and DMA hooks must run (checked on every CPU step).
    #[inline(always)]
    pub(crate) fn cpu_hooks(&self) -> bool {
        self.cpu_hooks
    }

    /// Rebuilds the enhancement list after the carts or their patches
    /// change; `requested` is the `(id, slot)` each inserted cart's patches
    /// ask for, in slot order. An enhancement still wanted for the same id
    /// and slot keeps its state; new ones start fresh.
    pub(crate) fn refresh(
        &mut self,
        requested: impl Iterator<Item = (&'static str, usize)>,
        bus: &mut GameComBus,
    ) {
        let mut wanted: Vec<(&'static str, Option<usize>)> = self
            .registry
            .always_on
            .iter()
            .map(|&id| (id, None))
            .collect();
        for (id, slot) in requested {
            if !wanted.iter().any(|&(w, _)| w == id) {
                wanted.push((id, Some(slot)));
            }
        }
        let ids: Vec<&'static str> = wanted.iter().map(|&(id, _)| id).collect();
        let mut old: Vec<_> = std::mem::take(&mut self.keys)
            .into_iter()
            .zip(std::mem::take(&mut self.active))
            .collect();
        for (id, slot) in wanted {
            let request = Request {
                id,
                slot,
                requested: &ids,
            };
            let Some(fresh) = (self.registry.create)(&request) else {
                continue;
            };
            let kept = old
                .iter()
                .position(|(key, _)| *key == (id, slot))
                .map(|i| old.swap_remove(i).1);
            // Switched back on mid-render: the finishing instance owns the
            // bus's undo log, so it carries on instead of a fresh one. Matched
            // by id: an id is built at most once.
            let resumed = || {
                let i = self.retiring.iter().position(|((key, _), _)| *key == id)?;
                let mut resumed = self.retiring.swap_remove(i).1;
                resumed.reattach();
                Some(resumed)
            };
            let kept = kept.or_else(resumed);
            self.active.push(kept.unwrap_or(fresh));
            self.keys.push((id, slot));
        }
        // One dropped mid-render finishes that render first, so that what it
        // changed in game RAM is put back.
        for (key, mut dropped) in old {
            if dropped.busy() {
                dropped.detach();
                self.retiring.push((key, dropped));
            }
        }
        // A render nobody finishes leaves nothing to undo or shift.
        if !self.resumes_draw_only() {
            bus.discard_undo();
            bus.shift_next_blit(None);
        }
        self.cpu_hook_indices = (0..self.active.len())
            .filter(|&i| self.active[i].uses_cpu_hooks())
            .collect();
        self.update_cpu_hooks();
        self.apply_input_map(bus);
    }

    fn update_cpu_hooks(&mut self) {
        self.cpu_hooks = !self.cpu_hook_indices.is_empty() || !self.retiring.is_empty();
    }

    /// Drops retiring enhancements whose render has ended.
    fn drop_finished_retiring(&mut self) {
        let before = self.retiring.len();
        self.retiring.retain(|(_, e)| e.busy());
        if self.retiring.len() != before {
            self.update_cpu_hooks();
        }
    }

    /// After a load: a section from an enhancement that is not active here
    /// (its patch is off) may hold a render in progress, either because the
    /// enhancement was finishing one when the state was saved (a `retiring:`
    /// section) or because its patch was on then. Build that enhancement
    /// just to finish the render, so the game RAM it changed is put back as
    /// in the run that saved the state.
    fn retire_inactive_sections(&mut self, sections: &[StateSection], frame: u64, cycles: u64) {
        let mut claimed: Vec<&str> = self
            .active
            .iter()
            .filter_map(|e| e.state_tag())
            .collect();
        let mut candidates: Vec<(EnhancementKey, Option<&StateSection>)> = Vec::new();
        for section in sections {
            if let Some(key) = parse_retiring_tag(&section.tag, self.registry.ids)
                && !self.keys.iter().any(|&(id, _)| id == key.0)
            {
                candidates.push((key, Some(section)));
            }
        }
        // Later ids first: one that shares an earlier id's tag supersedes it
        // (Sonic Jam high refresh writes the section physics would).
        for &id in self.registry.ids.iter().rev() {
            if !self.keys.iter().any(|&(key, _)| key == id) {
                candidates.push(((id, None), None));
            }
        }
        for ((id, slot), retiring_section) in candidates {
            if self.retiring.iter().any(|((key, _), _)| *key == id) {
                continue;
            }
            let request = Request {
                id,
                slot,
                requested: &[id],
            };
            let Some(mut built) = (self.registry.create)(&request) else {
                continue;
            };
            let Some(tag) = built.state_tag() else {
                continue;
            };
            let renamed;
            let own: &[StateSection] = match retiring_section {
                Some(section) => {
                    renamed = [StateSection {
                        tag: tag.to_owned(),
                        ..section.clone()
                    }];
                    &renamed
                }
                None => {
                    if claimed.contains(&tag) || !sections.iter().any(|s| s.tag == tag) {
                        continue;
                    }
                    claimed.push(tag);
                    sections
                }
            };
            if built.check_state(own, frame, cycles).is_err() {
                continue;
            }
            built.load_state(own, frame, cycles);
            if built.busy() {
                built.detach();
                self.retiring.push(((id, slot), built));
            }
        }
        self.update_cpu_hooks();
    }

    /// The sections an active enhancement loads from: a `retiring:` section
    /// saved for the same id (whatever its slot) replaces the one under its own tag,
    /// so the render that instance was finishing carries on (as when the
    /// patch is switched back on mid-render).
    pub(crate) fn sections_for_active(&self, sections: &[StateSection]) -> Vec<StateSection> {
        let mut out = sections.to_vec();
        for (key, enhancement) in self.keys.iter().zip(&self.active) {
            let Some(tag) = enhancement.state_tag() else {
                continue;
            };
            let Some(i) = out.iter().position(|s| {
                parse_retiring_tag(&s.tag, self.registry.ids).is_some_and(|(id, _)| id == key.0)
            }) else {
                continue;
            };
            let mut section = out.remove(i);
            out.retain(|s| s.tag != tag);
            section.tag = tag.to_owned();
            out.push(section);
        }
        out
    }

    /// Sections to save: each active enhancement's, then each finishing
    /// one's under a `retiring:` tag (it may share its tag with an active
    /// one, as Sonic Jam's physics and high refresh do).
    pub(crate) fn sections(&self) -> Vec<(String, Vec<u8>)> {
        let active = self
            .active
            .iter()
            .filter_map(|e| {
                let saved = e.save_state();
                debug_assert_eq!(saved.as_ref().map(|(tag, _)| *tag), e.state_tag());
                saved
            })
            .map(|(tag, data)| (tag.to_owned(), data));
        let retiring = self
            .retiring
            .iter()
            .filter_map(|(key, e)| e.save_state().map(|(_, data)| (retiring_tag(*key), data)));
        active.chain(retiring).collect()
    }

    /// Restores enhancement state from a loaded save state (already checked)
    /// and drops any render in progress on the bus.
    pub(crate) fn load_states(
        &mut self,
        sections: &[StateSection],
        frame: u64,
        cycles: u64,
        bus: &mut GameComBus,
    ) {
        self.retiring.clear();
        for enhancement in &mut self.active {
            enhancement.load_state(sections, frame, cycles);
        }
        bus.discard_undo();
        bus.shift_next_blit(None);
        self.retire_inactive_sections(sections, frame, cycles);
        self.apply_input_map(bus);
    }

    /// Whether an active or retiring enhancement resumed a draw-only call
    /// from the loaded state.
    pub(crate) fn resumes_draw_only(&self) -> bool {
        self.active
            .iter()
            .chain(self.retiring.iter().map(|(_, e)| e))
            .any(|e| e.resumes_draw_only())
    }

    /// Power-on or reset: enhancements drop their run state and any render
    /// they had in progress on the bus.
    pub(crate) fn reset(&mut self, bus: &mut GameComBus) {
        self.retiring.clear();
        self.update_cpu_hooks();
        for enhancement in &mut self.active {
            enhancement.reset();
        }
        bus.discard_undo();
        bus.shift_next_blit(None);
        self.apply_input_map(bus);
    }

    /// At a vblank: the enhancements see game RAM, the player's input and
    /// their cart's ROM, and update the map the game's input goes through.
    pub(crate) fn at_vblank(&mut self, bus: &mut GameComBus) {
        for (&(_, slot), enhancement) in self.keys.iter().zip(&mut self.active) {
            let rom = slot
                .and_then(|slot| bus.carts.get(slot)?.as_ref())
                .map(|cart| &cart.rom[..]);
            enhancement.at_vblank(&VblankCtx {
                ram: &bus.ram,
                input: &bus.input,
                rom,
            });
        }
        self.apply_input_map(bus);
    }

    /// Puts the active enhancements' combined [`InputMap`] on the bus.
    fn apply_input_map(&self, bus: &mut GameComBus) {
        bus.input_map = self
            .active
            .iter()
            .fold(InputMap::default(), |map, e| map.and(e.input_map()));
    }

    /// The first CPU speed an active enhancement requires, if any.
    pub(crate) fn overclock(&self) -> Option<u32> {
        self.active.iter().find_map(|e| e.overclock())
    }

    /// Whether an active enhancement asks to hear the DAC under the tone
    /// channels (see [`Enhancement::mixes_dac_with_tones`]).
    pub(crate) fn mixes_dac_with_tones(&self) -> bool {
        self.active.iter().any(|e| e.mixes_dac_with_tones())
    }

    /// Whether an active enhancement asks for blit interrupt loss (see
    /// [`Enhancement::blit_irq_loss`]).
    pub(crate) fn blit_irq_loss(&self) -> bool {
        self.active.iter().any(|e| e.blit_irq_loss())
    }

    /// Whether an active enhancement asks for overlapping samples (see
    /// [`Enhancement::overlaps_samples`]).
    pub(crate) fn overlaps_samples(&self) -> bool {
        self.active.iter().any(|e| e.overlaps_samples())
    }

    /// Before a pending DMA transfer runs (the CPU halted with DMC bit 7 set).
    pub(crate) fn before_dma(&mut self, ctx: &mut StepCtx) {
        for &index in &self.cpu_hook_indices {
            self.active[index].before_dma(ctx);
        }
        for (_, retiring) in &mut self.retiring {
            retiring.before_dma(ctx);
        }
    }

    /// One CPU step with the enhancements' step hooks around it.
    #[inline(always)]
    pub(crate) fn step(
        &mut self,
        cpu: &mut Cpu,
        bus: &mut GameComBus,
        cycles: u64,
        frame: u64,
    ) -> StepInfo {
        let mut ctx = StepCtx::new(cpu, bus, cycles, frame);
        let mut action = (StepAction::Run, 0);
        for &index in &self.cpu_hook_indices {
            let wanted = self.active[index].before_step(&mut ctx);
            if action.0 == StepAction::Run {
                action = (wanted, index);
            }
        }
        // Detached: they only watch for their render's return.
        for (_, retiring) in &mut self.retiring {
            let wanted = retiring.before_step(&mut ctx);
            debug_assert_eq!(wanted, StepAction::Run, "a detached enhancement only watches");
        }
        let info = match action {
            (StepAction::Run, _) => cpu.step(bus),
            (StepAction::Wait, _) => cpu.step_waiting(bus),
            (StepAction::Replace(opcode), index) => {
                let enhancement = &mut self.active[index];
                cpu.step_with_opcode(bus, opcode, |cpu, bus| {
                    enhancement.execute(&mut StepCtx::new(cpu, bus, cycles, frame));
                })
            }
        };
        let mut ctx = StepCtx::new(cpu, bus, cycles, frame);
        for &index in &self.cpu_hook_indices {
            self.active[index].after_step(&mut ctx, &info);
        }
        if !self.retiring.is_empty() {
            for (_, retiring) in &mut self.retiring {
                retiring.after_step(&mut ctx, &info);
            }
            self.drop_finished_retiring();
        }
        info
    }

    /// Lets the active enhancements recolour a presented frame. Returns
    /// whether one claimed it (then no colour pack applies).
    pub(crate) fn present(&self, ctx: &PresentCtx, rgba: &mut [u8]) -> bool {
        let claimed = self.active.iter().any(|e| e.present(ctx, rgba));
        for enhancement in &self.active {
            enhancement.finish(ctx, rgba);
        }
        claimed
    }

    /// Lets the active enhancements draw over the finished frame.
    pub(crate) fn overlay(&self, ctx: &PresentCtx, rgba: &mut [u8]) {
        for enhancement in &self.active {
            enhancement.overlay(ctx, rgba);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retiring_tags_round_trip() {
        let ids = ["batman-and-robin/high-refresh", "a:b"];
        for key in [(ids[0], Some(1)), (ids[0], None), (ids[1], Some(0))] {
            assert_eq!(parse_retiring_tag(&retiring_tag(key), &ids), Some(key));
        }
        for tag in [
            "batman-and-robin",
            "retiring:batman-and-robin/high-refresh",
            "retiring:x:batman-and-robin/high-refresh",
            "retiring:-:unknown",
        ] {
            assert_eq!(parse_retiring_tag(tag, &ids), None, "{tag}");
        }
    }
}
