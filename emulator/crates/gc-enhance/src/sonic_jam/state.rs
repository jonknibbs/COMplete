//! Sonic Jam's save-state section: the fixed-point physics, pacing phase
//! and substep timing. The section body uses the layout version 11 states
//! stored after the machine fields; states from versions 7-10 carry older
//! layouts of the same fields (see [`decode`]).

use gc_core::enhance::{LEGACY_TAG, StateSection};

use super::sonic_physics;

/// Layout of the current section body.
const LAYOUT_VERSION: u32 = 11;

/// Everything Sonic Jam keeps in a save state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Saved {
    pub physics: sonic_physics::State,
    pub last_paced_frame: Option<u64>,
    pub timing: sonic_physics::Timing,
}

/// This enhancement's section: its own tag, or the untagged tail of a
/// version 7-11 state.
pub(super) fn find<'a>(sections: &'a [StateSection], tag: &str) -> Option<&'a StateSection> {
    sections
        .iter()
        .find(|s| s.tag == tag)
        .or_else(|| sections.iter().find(|s| s.tag == LEGACY_TAG))
}

pub(super) fn encode(
    physics: &sonic_physics::State,
    last_paced_frame: Option<u64>,
    timing: &sonic_physics::Timing,
) -> Vec<u8> {
    let mut w = Vec::with_capacity(76);
    let physics = *physics;
    put_bool(&mut w, physics.horizontal_initialized);
    put_i32(&mut w, physics.horizontal_velocity);
    put_i32(&mut w, physics.horizontal_velocity_remainder);
    put_i32(&mut w, physics.horizontal_position_fraction);
    w.push(physics.horizontal_last_emitted);
    put_bool(&mut w, physics.vertical_initialized);
    put_i32(&mut w, physics.vertical_velocity);
    put_i32(&mut w, physics.vertical_velocity_remainder);
    put_i32(&mut w, physics.vertical_position_fraction);
    w.push(physics.vertical_last_emitted);
    put_bool(&mut w, last_paced_frame.is_some());
    put_u64(&mut w, last_paced_frame.unwrap_or(0));
    let timing = *timing;
    put_bool(&mut w, timing.last_update_cycles.is_some());
    put_u64(&mut w, timing.last_update_cycles.unwrap_or(0));
    put_i32(&mut w, timing.timestep);
    put_u64(&mut w, timing.timestep_remainder);
    put_bool(&mut w, timing.last_animation_frame.is_some());
    put_u64(&mut w, timing.last_animation_frame.unwrap_or(0));
    put_i32(&mut w, timing.horizontal_fraction);
    put_i32(&mut w, timing.vertical_fraction);
    put_bool(&mut w, timing.native_tick);
    w
}

fn put_bool(w: &mut Vec<u8>, value: bool) {
    w.push(u8::from(value));
}

fn put_i32(w: &mut Vec<u8>, value: i32) {
    w.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(w: &mut Vec<u8>, value: u64) {
    w.extend_from_slice(&value.to_le_bytes());
}

/// Parses and validates a section for a state at `frame`/`cycles`.
pub(super) fn decode(section: &StateSection, frame: u64, cycles: u64) -> Result<Saved, String> {
    let version = if section.tag == LEGACY_TAG {
        section.state_version
    } else {
        LAYOUT_VERSION
    };
    let mut r = Reader {
        data: &section.data,
        pos: 0,
    };
    let (sonic_physics, last_paced_frame) = if version >= 7 {
        let mut physics = sonic_physics::State {
            horizontal_initialized: r.flag("Sonic horizontal physics")?,
            horizontal_velocity: r.i32()?,
            horizontal_velocity_remainder: if version >= 9 { r.i32()? } else { 0 },
            horizontal_position_fraction: r.i32()?,
            horizontal_last_emitted: r.u8()?,
            vertical_initialized: r.flag("Sonic vertical physics")?,
            vertical_velocity: r.i32()?,
            vertical_velocity_remainder: if version >= 9 { r.i32()? } else { 0 },
            vertical_position_fraction: r.i32()?,
            vertical_last_emitted: if version >= 8 { r.u8()? } else { 0 },
        };
        // Version 7 had no fall-speed cap or arc ownership, so its vertical
        // state may be unbounded; drop it and let the game own the arc.
        if version < 8 {
            sonic_physics::release_vertical(&mut physics);
        }
        if !(0..256).contains(&physics.horizontal_position_fraction)
            || !(0..256).contains(&physics.vertical_position_fraction)
            || !(0..256).contains(&physics.horizontal_velocity_remainder)
            || !(0..256).contains(&physics.vertical_velocity_remainder)
            || physics.horizontal_velocity.unsigned_abs() > 31 * 256
            || !(-sonic_physics::MAX_RISE_SPEED..=sonic_physics::MAX_FALL_SPEED)
                .contains(&physics.vertical_velocity)
            || physics.horizontal_last_emitted & !0x9F != 0
            || physics.vertical_last_emitted > 0x64
            || !physics.horizontal_initialized
                && (physics.horizontal_velocity != 0
                    || physics.horizontal_velocity_remainder != 0
                    || physics.horizontal_position_fraction != 0
                    || physics.horizontal_last_emitted != 0)
            || !physics.vertical_initialized
                && (physics.vertical_velocity != 0
                    || physics.vertical_velocity_remainder != 0
                    || physics.vertical_position_fraction != 0
                    || physics.vertical_last_emitted != 0)
        {
            return Err(fail("Sonic physics accumulator state is invalid"));
        }
        let has_paced_frame = r.flag("Sonic pacing phase")?;
        let paced_frame = r.u64()?;
        let last_paced_frame = if has_paced_frame {
            if paced_frame > frame {
                return Err(fail("Sonic pacing phase is ahead of the current frame"));
            }
            Some(paced_frame)
        } else {
            if paced_frame != 0 {
                return Err(fail("empty Sonic pacing phase has a nonzero frame"));
            }
            None
        };
        (physics, last_paced_frame)
    } else {
        (sonic_physics::State::default(), None)
    };
    let sonic_timing = if version >= 10 {
        let has_update = r.flag("Sonic substep clock")?;
        let last_update = r.u64()?;
        let timestep = r.i32()?;
        let timestep_remainder = r.u64()?;
        let has_animation = r.flag("Sonic animation clock")?;
        let last_animation = r.u64()?;
        let horizontal_fraction = r.i32()?;
        let vertical_fraction = r.i32()?;
        if last_update > cycles
            || !has_update && last_update != 0
            || last_animation > frame
            || !has_animation && last_animation != 0
            || !(0..=sonic_physics::MAX_TIMESTEP).contains(&timestep)
            || timestep_remainder >= sonic_physics::TIMESTEP_DENOMINATOR
            || !(0..256).contains(&horizontal_fraction)
            || !(0..256).contains(&vertical_fraction)
        {
            return Err(fail("Sonic substep timing state is invalid"));
        }
        sonic_physics::Timing {
            last_update_cycles: has_update.then_some(last_update),
            timestep,
            timestep_remainder,
            last_animation_frame: has_animation.then_some(last_animation),
            horizontal_fraction,
            vertical_fraction,
            native_tick: if version >= 11 {
                r.flag("Sonic native logic tick")?
            } else {
                true
            },
        }
    } else {
        sonic_physics::Timing::default()
    };
    if r.pos != r.data.len() {
        return Err(format!(
            "{} unexpected bytes after the Sonic Jam state",
            r.data.len() - r.pos
        ));
    }
    Ok(Saved {
        physics: sonic_physics,
        last_paced_frame,
        timing: sonic_timing,
    })
}

fn fail(why: impl Into<String>) -> String {
    why.into()
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let end = self.pos + N;
        let out = self
            .data
            .get(self.pos..end)
            .ok_or("Sonic Jam state is truncated")?;
        self.pos = end;
        Ok(out.try_into().expect("length checked"))
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.bytes::<1>()?[0])
    }
    fn flag(&mut self, what: &str) -> Result<bool, String> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            v => Err(format!("{what} flag has value {v}")),
        }
    }
    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.bytes()?))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.bytes()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::bios::{INTERNAL_SIZE, KERNEL_SIZE};
    use gc_core::crc32::crc32;
    use gc_core::{Bios, Cart, StateError, System};

    /// Bytes of each block in the version 11 layout.
    const PHYSICS_LEN: usize = 28;
    const PACED_LEN: usize = 9;
    const TIMING_LEN: usize = 39;
    const SECTION_LEN: usize = PHYSICS_LEN + PACED_LEN + TIMING_LEN;

    fn sample() -> Saved {
        Saved {
            physics: sonic_physics::State {
                horizontal_velocity: 2 * sonic_physics::SCALE,
                horizontal_velocity_remainder: 123,
                horizontal_position_fraction: 17,
                horizontal_initialized: true,
                horizontal_last_emitted: 2,
                vertical_velocity: -sonic_physics::SCALE,
                vertical_velocity_remainder: 87,
                vertical_position_fraction: 31,
                vertical_initialized: true,
                vertical_last_emitted: 0x1A,
            },
            last_paced_frame: Some(40),
            timing: sonic_physics::Timing {
                last_update_cycles: Some(990),
                timestep: 37,
                timestep_remainder: 123_456,
                last_animation_frame: Some(41),
                native_tick: false,
                horizontal_fraction: 123,
                vertical_fraction: 87,
            },
        }
    }

    fn bytes(saved: &Saved) -> Vec<u8> {
        encode(&saved.physics, saved.last_paced_frame, &saved.timing)
    }

    fn tagged(data: Vec<u8>) -> StateSection {
        StateSection {
            tag: "sonic-jam".to_owned(),
            state_version: 12,
            data,
        }
    }

    fn legacy(version: u32, data: Vec<u8>) -> StateSection {
        StateSection {
            tag: LEGACY_TAG.to_owned(),
            state_version: version,
            data,
        }
    }

    /// Version 8 lacks both velocity remainders.
    fn as_version_8(v11: &[u8]) -> Vec<u8> {
        [&v11[0..5], &v11[9..19], &v11[23..PHYSICS_LEN + PACED_LEN]].concat()
    }

    fn decode_at(section: &StateSection) -> Result<Saved, String> {
        decode(section, 50, 1000)
    }

    #[test]
    fn section_round_trips_with_the_version_11_layout() {
        let data = bytes(&sample());
        assert_eq!(data.len(), SECTION_LEN);
        assert_eq!(decode_at(&tagged(data.clone())).unwrap(), sample());
        assert_eq!(decode_at(&legacy(11, data)).unwrap(), sample());
    }

    #[test]
    fn tagged_sections_win_over_the_legacy_tail() {
        let sections = [legacy(11, vec![]), tagged(vec![1])];
        assert_eq!(find(&sections, "sonic-jam").unwrap().data, [1]);
        assert_eq!(find(&sections[..1], "sonic-jam").unwrap().tag, LEGACY_TAG);
        assert!(find(&[], "sonic-jam").is_none());
    }

    #[test]
    fn version_10_defaults_the_native_tick_and_version_9_the_timing() {
        let data = bytes(&sample());
        let version_10 = decode_at(&legacy(10, data[..SECTION_LEN - 1].to_vec())).unwrap();
        assert!(version_10.timing.native_tick);
        assert_eq!(version_10.timing.timestep, sample().timing.timestep);
        let version_9 = decode_at(&legacy(9, data[..PHYSICS_LEN + PACED_LEN].to_vec())).unwrap();
        assert_eq!(version_9.timing, sonic_physics::Timing::default());
        assert_eq!(version_9.physics, sample().physics);
    }

    #[test]
    fn version_8_defaults_the_velocity_remainders() {
        let restored = decode_at(&legacy(8, as_version_8(&bytes(&sample())))).unwrap();
        assert_eq!(restored.physics.horizontal_velocity_remainder, 0);
        assert_eq!(restored.physics.vertical_velocity_remainder, 0);
        assert_eq!(
            restored.physics.horizontal_velocity,
            sample().physics.horizontal_velocity
        );
        assert_eq!(
            restored.physics.vertical_velocity,
            sample().physics.vertical_velocity
        );
        assert_eq!(restored.last_paced_frame, sample().last_paced_frame);
    }

    #[test]
    fn version_7_drops_unbounded_vertical_physics() {
        let mut saved = sample();
        saved.physics.vertical_velocity = 0;
        saved.physics.vertical_velocity_remainder = 0;
        saved.physics.vertical_position_fraction = 0;
        saved.physics.vertical_last_emitted = 0x64;
        let version_8 = as_version_8(&bytes(&saved));
        // Version 7 has no last-emitted byte, and its fall speed was uncapped.
        let version_7 = [
            &version_8[..11],
            &90_340i32.to_le_bytes()[..],
            &0i32.to_le_bytes()[..],
            &version_8[20..],
        ]
        .concat();
        let restored = decode_at(&legacy(7, version_7)).unwrap();
        assert_eq!(
            restored.physics,
            sonic_physics::State {
                vertical_initialized: false,
                vertical_last_emitted: 0,
                horizontal_velocity_remainder: 0,
                ..saved.physics
            }
        );
        assert_eq!(restored.last_paced_frame, saved.last_paced_frame);
    }

    #[test]
    fn invalid_physics_and_timing_are_rejected() {
        let good = bytes(&sample());
        let mut cases = Vec::new();
        let mut put = |at: usize, value: &[u8]| {
            let mut bad = good.clone();
            bad[at..at + value.len()].copy_from_slice(value);
            cases.push(bad);
        };
        put(9, &256i32.to_le_bytes()); // horizontal position fraction
        let timing = PHYSICS_LEN + PACED_LEN;
        put(timing + 38, &[2]); // native tick flag
        put(timing + 1, &1001u64.to_le_bytes()); // update after the state cycle
        put(timing + 9, &(sonic_physics::MAX_TIMESTEP + 1).to_le_bytes());
        put(
            timing + 13,
            &sonic_physics::TIMESTEP_DENOMINATOR.to_le_bytes(),
        );
        put(timing + 22, &51u64.to_le_bytes()); // animation after the state frame
        put(timing + 30, &256i32.to_le_bytes());
        put(timing + 34, &256i32.to_le_bytes());
        put(PHYSICS_LEN + 1, &51u64.to_le_bytes()); // paced after the state frame
        for bad in cases {
            assert!(decode_at(&tagged(bad)).is_err());
        }
        assert!(decode_at(&tagged(good[..SECTION_LEN - 1].to_vec())).is_err());
        assert!(decode_at(&tagged([good.as_slice(), &[0]].concat())).is_err());
    }

    /// A blank machine with a Sonic Jam-sized cart that has the high-refresh
    /// patch, so the enhancement (and its state section) is active.
    fn sonic_system() -> System {
        let patch = gc_core::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let mut cart = Cart::from_bytes(&vec![0; patch.cart_size]).unwrap();
        cart.original_crc = patch.cart_crc;
        cart.patches.push(patch);
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::with_registry(bios, crate::REGISTRY);
        system.insert_cart(0, cart);
        system.run_frame();
        system
    }

    /// Replaces the state's Sonic section body (the last section) and reseals it.
    fn with_section(state: &[u8], data: &[u8]) -> Vec<u8> {
        let end = state.len() - 4;
        let mut out = [&state[..end - SECTION_LEN], data, &state[end..]].concat();
        let body = out.len() - 4;
        let crc = crc32(&out[..body]);
        out[body..].copy_from_slice(&crc.to_le_bytes());
        out
    }

    #[test]
    fn system_saves_and_restores_the_section() {
        let mut system = sonic_system();
        assert_eq!(system.overclock(), super::super::HIGH_REFRESH_OVERCLOCK);
        let state = system.save_state();
        let mut saved = sample();
        saved.last_paced_frame = Some(system.frame());
        saved.timing.last_update_cycles = Some(system.cycles() - 10);
        saved.timing.last_animation_frame = Some(system.frame());
        let custom = with_section(&state, &bytes(&saved));
        system.load_state(&custom).unwrap();
        assert!(system.save_state() == custom, "the section must round-trip");
        system.load_state(&state).unwrap();
        assert!(system.save_state() == state);
    }

    #[test]
    fn system_rejects_an_invalid_section_without_mutation() {
        let mut system = sonic_system();
        let before = system.save_state();
        let mut data = bytes(&Saved::default());
        data[9..13].copy_from_slice(&256i32.to_le_bytes());
        assert!(matches!(
            system.load_state(&with_section(&before, &data)),
            Err(StateError::Invalid(_))
        ));
        assert!(system.save_state() == before);
    }
}
