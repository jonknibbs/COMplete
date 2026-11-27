//! Optional per-game enhancements, kept out of the emulation core.
//!
//! Each enhancement implements [`gc_core::enhance::Enhancement`] and is
//! requested by a cartridge patch that names its id. Frontends call
//! [`install`] once at startup so `System` can build them.

pub mod lights_out;

use gc_core::enhance::Enhancement;

/// Every enhancement id this crate can build.
pub const IDS: &[&str] = &[lights_out::ID];

/// Builds the enhancement for `id`, or `None` if it is unknown.
pub fn create(id: &str) -> Option<Box<dyn Enhancement>> {
    match id {
        lights_out::ID => Some(Box::new(lights_out::LightsOutColour)),
        _ => None,
    }
}

/// Installs [`create`] as the core's enhancement factory. Idempotent.
pub fn install() {
    gc_core::enhance::set_factory(create);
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
