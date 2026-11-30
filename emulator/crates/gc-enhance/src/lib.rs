//! Optional per-game enhancements, kept out of the emulation core.
//!
//! Each enhancement implements [`gc_core::enhance::Enhancement`]. BIOS colour
//! is built for every system (a host option switches it on); the others are
//! requested by a cartridge patch that names their id. Frontends call
//! [`install`] once at startup so `System` can build them.

pub mod batman;
pub mod bios_colour;
pub mod detect;
pub mod lights_out;
pub mod sonic_jam;

use gc_core::enhance::{Enhancement, Registry, Request};

/// Every enhancement id this crate can build.
pub const IDS: &[&str] = &[
    bios_colour::ID,
    batman::ID,
    lights_out::ID,
    sonic_jam::PHYSICS_ID,
    sonic_jam::HIGH_REFRESH_ID,
];

/// Ids built for every system.
pub const ALWAYS_ON: &[&str] = &[bios_colour::ID];

/// Builds the requested enhancement, or `None` if its id is unknown or
/// superseded (Sonic Jam physics, when high refresh is also requested).
pub fn create(request: &Request) -> Option<Box<dyn Enhancement>> {
    let slot = request.slot.unwrap_or(0);
    match request.id {
        bios_colour::ID => Some(Box::new(bios_colour::BiosColour)),
        lights_out::ID => Some(Box::new(lights_out::LightsOutColour)),
        batman::ID => Some(Box::new(batman::BatmanHighRefresh::new(slot))),
        sonic_jam::PHYSICS_ID if request.requested.contains(&sonic_jam::HIGH_REFRESH_ID) => None,
        sonic_jam::PHYSICS_ID => Some(Box::new(sonic_jam::SonicJam::new(false, slot))),
        sonic_jam::HIGH_REFRESH_ID => Some(Box::new(sonic_jam::SonicJam::new(true, slot))),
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
        let build = |id| {
            create(&Request {
                id,
                slot: Some(0),
                requested: &[id],
            })
        };
        for &id in IDS {
            assert_eq!(build(id).map(|e| e.id()), Some(id));
        }
        assert!(build("no-such/enhancement").is_none());
        let both = [sonic_jam::PHYSICS_ID, sonic_jam::HIGH_REFRESH_ID];
        for id in both {
            let built = create(&Request {
                id,
                slot: Some(0),
                requested: &both,
            });
            assert_eq!(built.is_some(), id == sonic_jam::HIGH_REFRESH_ID);
        }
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
