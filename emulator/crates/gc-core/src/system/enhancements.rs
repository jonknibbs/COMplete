//! The enhancements a system builds for its carts' patches: which are
//! requested, rebuilding them when carts or patches change, their save
//! states, and what they ask of the rest of the machine (CPU speed, audio
//! mixing, overlapping samples, blit interrupt loss).

use super::System;

impl System {
    /// Enhancement ids the inserted carts' patches request, with their slot,
    /// in slot order.
    pub fn requested_enhancements(&self) -> impl Iterator<Item = (&'static str, usize)> + '_ {
        self.machine
            .bus
            .carts
            .iter()
            .enumerate()
            .filter_map(|(slot, cart)| Some((slot, cart.as_ref()?)))
            .flat_map(|(slot, cart)| {
                cart.patches
                    .iter()
                    .filter_map(move |patch| Some((patch.enhancement?, slot)))
            })
    }

    /// Ids of the enhancements currently built and active.
    pub fn active_enhancements(&self) -> Vec<&'static str> {
        self.enhancements.active().iter().map(|e| e.id()).collect()
    }

    /// Rebuilds the enhancement list after the carts or their patches
    /// change (see [`crate::enhance::set::Enhancements::refresh`]).
    pub(super) fn refresh_enhancements(&mut self) {
        let requested: Vec<_> = self.requested_enhancements().collect();
        self.enhancements
            .refresh(requested.into_iter(), &mut self.machine.bus);
        self.update_overclock();
        let mix = self.enhancements.mixes_dac_with_tones();
        self.machine.bus.audio.set_mix_dac_requested(mix);
        let overlap = self.enhancements.overlaps_samples();
        self.machine.bus.audio.set_overlap_requested(overlap);
        let loss = self.enhancements.blit_irq_loss();
        self.machine.bus.blit_mask.set_requested(loss);
    }

    pub(crate) fn enhancements(&self) -> &crate::enhance::set::Enhancements {
        &self.enhancements
    }

    /// Restores enhancement state from a loaded save state (already checked)
    /// and drops any render in progress on the bus.
    pub(crate) fn load_enhancement_states(
        &mut self,
        sections: &[crate::enhance::StateSection],
        frame: u64,
        cycles: u64,
    ) {
        self.enhancements
            .load_states(sections, frame, cycles, &mut self.machine.bus);
        self.update_overclock();
    }

    /// Power-on or reset: enhancements drop their run state and any render
    /// they had in progress on the bus.
    pub(super) fn reset_enhancements(&mut self) {
        self.enhancements.reset(&mut self.machine.bus);
        self.update_overclock();
    }
}
