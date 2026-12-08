//! Sonic Jam's save-state section: the fixed-point physics, pacing phase
//! and substep timing, then (layout 12) the high-refresh render state. The
//! section of a format 12-13 state uses layout 11, the one version 11 states
//! stored after the machine fields; states from versions 7-10 carry older
//! layouts of the same fields (see [`decode`]).

use gc_core::enhance::{LEGACY_TAG, StateSection};

use super::{DEATH_PERIOD, SonicDeath, SonicDispatch, SonicEnemyMotion, sonic_physics};
use crate::high_refresh::{DrawOnlyCall, TickClock};

/// Layout of the current section body.
const LAYOUT_VERSION: u32 = 12;
/// First state format whose section uses layout 12.
const RENDER_STATE_FORMAT: u32 = 14;
/// Most positions a dispatcher run or the enemy history may hold (the saved
/// count is a byte).
pub(super) const MAX_OBJECTS: usize = 255;

/// Everything Sonic Jam keeps in a save state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Saved {
    pub physics: sonic_physics::State,
    pub last_paced_frame: Option<u64>,
    pub timing: sonic_physics::Timing,
    pub render: Render,
}

/// High-refresh state that changes what is drawn, so that a loaded run
/// draws (and undoes) exactly what the uninterrupted one does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Render {
    pub dispatch: Option<SonicDispatch>,
    pub enemy_motion: SonicEnemyMotion,
    pub death: SonicDeath,
}

/// This enhancement's section: its own tag, or the untagged tail of a
/// version 7-11 state.
pub(super) fn find<'a>(sections: &'a [StateSection], tag: &str) -> Option<&'a StateSection> {
    sections
        .iter()
        .find(|s| s.tag == tag)
        .or_else(|| sections.iter().find(|s| s.tag == LEGACY_TAG))
}

pub(super) fn encode(saved: &Saved) -> Vec<u8> {
    let mut w = Vec::with_capacity(128);
    let physics = saved.physics;
    let last_paced_frame = saved.last_paced_frame;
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
    let timing = saved.timing;
    put_bool(&mut w, timing.last_update_cycles.is_some());
    put_u64(&mut w, timing.last_update_cycles.unwrap_or(0));
    put_i32(&mut w, timing.timestep);
    put_u64(&mut w, timing.timestep_remainder);
    put_bool(&mut w, timing.last_animation_frame.is_some());
    put_u64(&mut w, timing.last_animation_frame.unwrap_or(0));
    put_i32(&mut w, timing.horizontal_fraction);
    put_i32(&mut w, timing.vertical_fraction);
    put_bool(&mut w, timing.native_tick);
    encode_render(&mut w, &saved.render);
    w
}

fn encode_render(w: &mut Vec<u8>, render: &Render) {
    put_bool(w, render.dispatch.is_some());
    if let Some(dispatch) = &render.dispatch {
        put_bool(w, dispatch.call.draw_only);
        w.extend_from_slice(&dispatch.call.entry_sp.to_le_bytes());
        put_u64(w, dispatch.call.start_frame);
        put_u64(w, dispatch.call.start_cycle);
        put_positions(w, &dispatch.objects);
    }
    put_positions(w, &render.enemy_motion.drawn);
    put_option(w, render.enemy_motion.clock.tick_cycle);
    put_option(w, render.enemy_motion.clock.period);
    let death = render.death;
    put_bool(w, death.active);
    put_bool(w, death.rising);
    w.push(death.speed);
    w.push(death.position);
    put_u64(w, death.progress);
    put_u64(w, death.last_cycle);
    put_bool(w, death.exit_pending);
    put_bool(w, death.display_from.is_some());
    w.push(death.display_from.unwrap_or(0));
}

fn put_option(w: &mut Vec<u8>, value: Option<u64>) {
    put_bool(w, value.is_some());
    put_u64(w, value.unwrap_or(0));
}

fn put_positions(w: &mut Vec<u8>, positions: &[(u16, u16)]) {
    w.push(positions.len() as u8);
    for &(x, y) in positions {
        w.extend_from_slice(&x.to_le_bytes());
        w.extend_from_slice(&y.to_le_bytes());
    }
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
    } else if section.state_version >= RENDER_STATE_FORMAT {
        LAYOUT_VERSION
    } else {
        11
    };
    let mut r = Reader {
        data: &section.data,
        pos: 0,
    };
    let (sonic_physics, last_paced_frame) = decode_physics(&mut r, version, frame)?;
    let sonic_timing = decode_timing(&mut r, version, frame, cycles)?;
    let render = if version >= 12 {
        decode_render(&mut r, frame, cycles)?
    } else {
        Render::default()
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
        render,
    })
}

/// The fixed-point physics and the pacing phase (layout 7 on).
fn decode_physics(
    r: &mut Reader<'_>,
    version: u32,
    frame: u64,
) -> Result<(sonic_physics::State, Option<u64>), String> {
    Ok(if version >= 7 {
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
    })
}

/// The substep timing (layout 10 on).
fn decode_timing(
    r: &mut Reader<'_>,
    version: u32,
    frame: u64,
    cycles: u64,
) -> Result<sonic_physics::Timing, String> {
    Ok(if version >= 10 {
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
    })
}

fn decode_render(r: &mut Reader, frame: u64, cycles: u64) -> Result<Render, String> {
    let dispatch = if r.flag("Sonic dispatcher run")? {
        let draw_only = r.flag("Sonic draw-only run")?;
        let entry_sp = u16::from_le_bytes(r.bytes()?);
        let start_frame = r.u64()?;
        let start_cycle = r.u64()?;
        let objects = r.positions()?;
        if start_frame > frame || start_cycle > cycles {
            return Err(fail("Sonic dispatcher run starts after the state"));
        }
        Some(SonicDispatch {
            call: DrawOnlyCall {
                entry_sp,
                start_frame,
                start_cycle,
                draw_only,
            },
            objects,
        })
    } else {
        None
    };
    let drawn = r.positions()?;
    let clock = TickClock {
        tick_cycle: r.option("Sonic enemy clock")?,
        period: r.option("Sonic enemy period")?,
    };
    if clock.tick_cycle.is_some_and(|tick| tick > cycles) {
        return Err(fail("Sonic enemy clock is ahead of the state"));
    }
    let death = SonicDeath {
        active: r.flag("Sonic death arc")?,
        rising: r.flag("Sonic death rise")?,
        speed: r.u8()?,
        position: r.u8()?,
        progress: r.u64()?,
        last_cycle: r.u64()?,
        exit_pending: r.flag("Sonic death exit")?,
        display_from: {
            let present = r.flag("Sonic death slide")?;
            let from = r.u8()?;
            match (present, from) {
                (true, from) => Some(from),
                (false, 0) => None,
                (false, _) => return Err(fail("empty Sonic death slide has a value")),
            }
        },
    };
    // An ended arc keeps whatever progress was left; only a running one is
    // bounded (it drains a period per whole step).
    if death.last_cycle > cycles || death.active && death.progress > 4 * DEATH_PERIOD {
        return Err(fail("Sonic death arc state is invalid"));
    }
    Ok(Render {
        dispatch,
        enemy_motion: SonicEnemyMotion { drawn, clock },
        death,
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
    fn option(&mut self, what: &str) -> Result<Option<u64>, String> {
        let present = self.flag(what)?;
        match (present, self.u64()?) {
            (true, value) => Ok(Some(value)),
            (false, 0) => Ok(None),
            (false, _) => Err(format!("empty {what} has a nonzero value")),
        }
    }
    fn positions(&mut self) -> Result<Vec<(u16, u16)>, String> {
        let count = usize::from(self.u8()?);
        if count > MAX_OBJECTS {
            return Err("too many Sonic object positions".to_owned());
        }
        (0..count)
            .map(|_| {
                let x = u16::from_le_bytes(self.bytes()?);
                let y = u16::from_le_bytes(self.bytes()?);
                Ok((x, y))
            })
            .collect()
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
    /// Layout 12's render block with nothing in progress.
    const RENDER_LEN: usize = 43;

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
            render: Render::default(),
        }
    }

    /// A sample with a draw-only dispatcher run, enemy history and death arc.
    fn sample_rendering() -> Saved {
        Saved {
            render: Render {
                dispatch: Some(SonicDispatch {
                    call: DrawOnlyCall {
                        entry_sp: 0x01E8,
                        start_frame: 49,
                        start_cycle: 900,
                        draw_only: true,
                    },
                    objects: vec![(0x0120, 0x0040), (0x0180, 0x0044)],
                }),
                enemy_motion: SonicEnemyMotion {
                    drawn: vec![(0x011E, 0x0040)],
                    clock: TickClock {
                        tick_cycle: Some(800),
                        period: Some(150),
                    },
                },
                death: SonicDeath {
                    active: true,
                    rising: false,
                    speed: 0x14,
                    position: 0x30,
                    progress: 77,
                    last_cycle: 990,
                    exit_pending: false,
                    display_from: Some(0x15),
                },
            },
            ..sample()
        }
    }

    fn bytes(saved: &Saved) -> Vec<u8> {
        encode(saved)
    }

    fn tagged(data: Vec<u8>) -> StateSection {
        StateSection {
            tag: "sonic-jam".to_owned(),
            state_version: RENDER_STATE_FORMAT,
            data,
        }
    }

    /// A section from a format 12-13 state (layout 11).
    fn tagged_layout_11(data: Vec<u8>) -> StateSection {
        StateSection {
            state_version: 12,
            ..tagged(data)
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
    fn section_round_trips_and_reads_the_version_11_layout() {
        let data = bytes(&sample());
        assert_eq!(data.len(), SECTION_LEN + RENDER_LEN);
        assert_eq!(decode_at(&tagged(data.clone())).unwrap(), sample());
        let layout_11 = data[..SECTION_LEN].to_vec();
        assert_eq!(
            decode_at(&tagged_layout_11(layout_11.clone())).unwrap(),
            sample()
        );
        assert_eq!(decode_at(&legacy(11, layout_11)).unwrap(), sample());
        assert!(decode_at(&tagged_layout_11(data)).is_err());
    }

    #[test]
    fn render_state_round_trips() {
        let saved = sample_rendering();
        let data = bytes(&saved);
        assert_eq!(decode_at(&tagged(data)).unwrap(), saved);
    }

    #[test]
    fn an_ended_death_arc_keeps_any_leftover_progress() {
        let mut saved = sample_rendering();
        saved.render.death.active = false;
        saved.render.death.progress = 10 * DEATH_PERIOD;
        assert_eq!(decode_at(&tagged(bytes(&saved))).unwrap(), saved);
    }

    #[test]
    fn invalid_render_state_is_rejected() {
        let good = bytes(&sample_rendering());
        assert!(decode_at(&tagged(good.clone())).is_ok());
        let render = SECTION_LEN;
        let mut cases = Vec::new();
        let mut put = |at: usize, value: &[u8]| {
            let mut bad = good.clone();
            bad[at..at + value.len()].copy_from_slice(value);
            cases.push(bad);
        };
        put(render, &[2]); // dispatch flag
        put(render + 1, &[2]); // draw-only flag
        put(render + 4, &51u64.to_le_bytes()); // dispatch starts after the frame
        put(render + 12, &1001u64.to_le_bytes()); // ... or the cycle
        let drawn = render + 20 + 1 + 2 * 4;
        let clock = drawn + 1 + 4;
        put(clock + 1, &1001u64.to_le_bytes()); // enemy tick after the cycle
        put(clock + 9, &[2]); // period flag
        let death = clock + 18;
        put(death + 12, &1001u64.to_le_bytes()); // death clock after the cycle
        put(death + 4, &(4 * DEATH_PERIOD + 1).to_le_bytes()); // progress while active
        put(death + 21, &[0]); // empty slide with a value
        for (i, bad) in cases.iter().enumerate() {
            assert!(decode_at(&tagged(bad.clone())).is_err(), "case {i}");
        }
        assert!(decode_at(&tagged(good[..good.len() - 1].to_vec())).is_err());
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
        let patch = crate::patches::find("sonic-jam/high-refresh-movement").unwrap();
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
        let mut out = [
            &state[..end - SECTION_LEN - RENDER_LEN],
            data,
            &state[end..],
        ]
        .concat();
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
