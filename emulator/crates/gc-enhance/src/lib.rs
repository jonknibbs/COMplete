//! Optional per-game enhancements, kept out of the emulation core.
//!
//! Each enhancement implements [`gc_core::enhance::Enhancement`]. BIOS colour
//! is built for every system (a host option switches it on); the others are
//! requested by a cartridge patch that names their id. Frontends call
//! [`install`] once at startup so `System` can build them.

pub mod bios_colour;
pub mod detect;
pub mod lights_out;

use gc_core::enhance::{Enhancement, Registry};

/// Every enhancement id this crate can build.
pub const IDS: &[&str] = &[bios_colour::ID, lights_out::ID];

/// Ids built for every system.
pub const ALWAYS_ON: &[&str] = &[bios_colour::ID];

/// Builds the enhancement for `id`, or `None` if it is unknown.
pub fn create(id: &str) -> Option<Box<dyn Enhancement>> {
    match id {
        bios_colour::ID => Some(Box::new(bios_colour::BiosColour)),
        lights_out::ID => Some(Box::new(lights_out::LightsOutColour)),
        _ => None,
    }
}

/// Installs this crate's registry in the core. Idempotent.
pub fn install() {
    gc_core::enhance::set_registry(Registry {
        create,
        always_on: ALWAYS_ON,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_id_builds_and_reports_itself() {
        for &id in IDS {
            assert_eq!(create(id).map(|e| e.id()), Some(id));
        }
        assert!(create("no-such/enhancement").is_none());
    }

    #[test]
    fn every_patch_enhancement_is_known() {
        for patch in gc_core::patches::PATCHES {
            if let Some(id) = patch.enhancement {
                assert!(IDS.contains(&id), "{} names unknown {id}", patch.id);
            }
        }
    }
}
