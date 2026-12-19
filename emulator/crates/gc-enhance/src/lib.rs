//! Optional per-game enhancements, kept out of the emulation core.
//!
//! Each enhancement implements [`gc_core::enhance::Enhancement`]. BIOS colour
//! is built for every system (a host option switches it on); the others are
//! requested by a cartridge patch that names their id. Frontends build their
//! systems with `System::with_registry(bios, gc_enhance::REGISTRY)`.

pub mod batman;
pub mod bios_colour;
pub mod blit_irq_loss;
pub mod compat;
pub mod detect;
pub mod direct_launch;
pub mod duke;
pub mod high_refresh;
pub mod music_and_samples;
pub mod patches;
pub mod robotron;
pub mod sample_overlap;
pub mod sonic_jam;
mod state_io;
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
    duke::touch_aim::ID,
    duke::automap::ID,
    music_and_samples::ID,
    sample_overlap::ID,
    blit_irq_loss::ID,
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
        duke::touch_aim::ID => Some(Box::new(duke::touch_aim::TouchAim::default())),
        duke::automap::ID => Some(Box::new(duke::automap::AutoMap::default())),
        music_and_samples::ID => Some(Box::new(music_and_samples::MusicAndSamples)),
        sample_overlap::ID => Some(Box::new(sample_overlap::SampleOverlap)),
        blit_irq_loss::ID => Some(Box::new(blit_irq_loss::BlitIrqLoss)),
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

    /// Every enhancement keeps the save-state contract in
    /// [`Enhancement::check_state`] and [`Enhancement::load_state`]: a
    /// damaged section is rejected, and loading anything never panics.
    #[test]
    fn damaged_state_sections_are_rejected_and_never_panic() {
        use gc_core::enhance::StateSection;
        use gc_core::savestate::{MIN_VERSION, VERSION};

        let mut seed = 0x1234_5678u32;
        let mut random = |len: usize| -> Vec<u8> {
            (0..len)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed as u8
                })
                .collect()
        };
        for &id in IDS {
            let request = |id| Request { id, slot: Some(0), requested: &[] };
            let build = || create(&Request { requested: &[id], ..request(id) }).unwrap();
            let Some((tag, good)) = build().save_state() else {
                continue;
            };
            let section = |data: Vec<u8>, version| {
                vec![StateSection { tag: tag.to_owned(), state_version: version, data }]
            };
            assert_eq!(
                build().check_state(&section(good.clone(), VERSION), 0, 0),
                Ok(()),
                "{id}: its own section"
            );
            let mut damaged: Vec<Vec<u8>> = (0..good.len()).map(|n| good[..n].to_vec()).collect();
            for len in [1, 7, good.len(), good.len() + 1, 4096] {
                damaged.push(random(len));
            }
            let mut longer = good.clone();
            longer.push(0);
            damaged.push(longer);
            for version in [MIN_VERSION, 11, 13, VERSION] {
                for (n, data) in damaged.iter().enumerate() {
                    let sections = section(data.clone(), version);
                    let checked = build().check_state(&sections, 0, 0);
                    // Truncations (the first `good.len()` cases) must be
                    // refused; random bytes may happen to decode.
                    if n < good.len() && version == VERSION {
                        assert!(checked.is_err(), "{id}: truncated to {n} bytes was accepted");
                    }
                    let mut enhancement = build();
                    enhancement.load_state(&sections, 0, 0);
                    enhancement.load_state(&sections, u64::MAX, u64::MAX);
                }
            }
        }
    }
}
