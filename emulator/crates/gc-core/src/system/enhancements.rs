//! The inserted carts' enhancements: which ones their patches request, and
//! the calls into [`Enhancements`](crate::enhance::set::Enhancements) that
//! rebuild, reset and restore them.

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
    }

    /// Power-on or reset: enhancements drop their run state and any render
    /// they had in progress on the bus.
    pub(super) fn reset_enhancements(&mut self) {
        self.enhancements.reset(&mut self.machine.bus);
    }
}
