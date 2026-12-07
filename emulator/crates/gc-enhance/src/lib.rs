//! Optional per-game enhancements, kept out of the emulation core.
//!
//! Each enhancement implements [`gc_core::enhance::Enhancement`]. BIOS colour
//! is built for every system (a host option switches it on); the others are
//! requested by a cartridge patch that names their id. Frontends build their
//! systems with `System::with_registry(bios, gc_enhance::REGISTRY)`.

pub mod batman;
pub mod bios_colour;
pub mod compat;
pub mod detect;
pub mod high_refresh;
pub mod patches;
pub mod robotron;
pub mod sonic_jam;
pub mod williams;

use gc_core::enhance::{Enhancement, Registry, Request};

/// Every enhancement id this crate can build.
pub const IDS: &[&str] = &[
    bios_colour::ID,
    batman::ID,
    sonic_jam::PHYSICS_ID,
    sonic_jam::HIGH_REFRESH_ID,
    williams::DEFENDER_ID,
    williams::JOUST_ID,
    williams::SINISTAR_ID,
    robotron::ID,
    robotron::HUD_ID,
];

/// Ids built for every system.
pub const ALWAYS_ON: &[&str] = &[bios_colour::ID];

/// Builds the requested enhancement, or `None` if its id is unknown or
/// superseded (Sonic Jam physics, when high refresh is also requested; the
/// Robotron HUD skip, when Robotron high refresh, which includes it, is).
pub fn create(request: &Request) -> Option<Box<dyn Enhancement>> {
    let slot = request.slot.unwrap_or(0);
    match request.id {
        bios_colour::ID => Some(Box::new(bios_colour::BiosColour)),
        batman::ID => Some(Box::new(batman::BatmanHighRefresh::new(slot))),
        sonic_jam::PHYSICS_ID if request.requested.contains(&sonic_jam::HIGH_REFRESH_ID) => None,
        sonic_jam::PHYSICS_ID => Some(Box::new(sonic_jam::SonicJam::new(false, slot))),
        sonic_jam::HIGH_REFRESH_ID => Some(Box::new(sonic_jam::SonicJam::new(true, slot))),
        williams::DEFENDER_ID => Some(Box::new(williams::WilliamsHighRefresh::new(
            &williams::DEFENDER,
            slot,
        ))),
        williams::JOUST_ID => Some(Box::new(williams::WilliamsHighRefresh::new(
            &williams::JOUST,
            slot,
        ))),
        williams::SINISTAR_ID => Some(Box::new(williams::WilliamsHighRefresh::new(
            &williams::SINISTAR,
            slot,
        ))),
        robotron::ID => Some(Box::new(robotron::RobotronHighRefresh::new(slot))),
        robotron::HUD_ID if request.requested.contains(&robotron::ID) => None,
        robotron::HUD_ID => Some(Box::new(robotron::RobotronHighRefresh::hud_only(slot))),
        _ => None,
    }
}

/// This crate's enhancements, for [`gc_core::System::with_registry`].
pub const REGISTRY: Registry = Registry {
    create,
    always_on: ALWAYS_ON,
    ids: IDS,
};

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
        let pairs = [
            [sonic_jam::PHYSICS_ID, sonic_jam::HIGH_REFRESH_ID],
            [robotron::HUD_ID, robotron::ID],
        ];
        for both in pairs {
            for id in both {
                let built = create(&Request {
                    id,
                    slot: Some(0),
                    requested: &both,
                });
                assert_eq!(built.is_some(), id == both[1], "{id}");
            }
        }
    }

    /// The core matches save-state sections to enhancements by
    /// `state_tag`, so it must name the tag `save_state` writes.
    #[test]
    fn state_tag_matches_save_state() {
        for &id in IDS {
            let built = create(&Request {
                id,
                slot: Some(0),
                requested: &[id],
            })
            .unwrap();
            assert_eq!(
                built.state_tag(),
                built.save_state().map(|(tag, _)| tag),
                "{id}"
            );
        }
    }

    #[test]
    fn every_patch_enhancement_is_known() {
        for patch in patches::PATCHES {
            if let Some(id) = patch.enhancement {
                assert!(IDS.contains(&id), "{} names unknown {id}", patch.id);
            }
        }
    }
}
